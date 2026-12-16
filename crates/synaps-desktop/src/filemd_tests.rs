//! A Markdown file tab's rendering, off the window ([`super`]): which
//! paths are Markdown and the mode they open in; which versions may
//! render; a read's document; the plan made off the UI thread; and the
//! budgets' estimates, measured against the heap.

use core::prelude::v1::test;

use synaps_client::transcript::reads::{ReadLines, Span};

use super::*;
use crate::wirefiles::{Kind, Status};

fn version(completeness: Completeness, content: Content, len: usize) -> Version {
    Version {
        kind: Kind::WritePayload,
        completeness,
        status: Status::Latest,
        chain: Vec::new(),
        at: None,
        content,
        lines: None,
        len,
        confirmed: None,
        seeds: false,
        edit: None,
    }
}

/// A read's result of `lines` from line `first`, and its lines.
fn read(first: u64, lines: &[&str], total: Option<u64>) -> (String, ReadLines) {
    let text: String = lines.iter().zip(first..).map(|(l, n)| format!("{n}\t{l}\n")).collect();
    let span = Span { first, count: lines.len() as u64, bytes: 0..text.len() };
    (text, ReadLines { spans: vec![span], total, gap: None, stopped: false, cut: false })
}

#[test]
fn markdown_is_known_by_its_extension() {
    for p in ["/w/README.md", "docs/a.markdown", "C:\\w\\NOTES.MD", "x.mdown", "x.mkd", "x.mkdn", "x.mdwn"] {
        assert!(markdown(p), "{p}");
    }
    for p in ["/w/a.rs", "/w/md", "/w/.md", "/w/a.md.txt", "/w/a.mdx", "/w/a.md/", "README"] {
        assert!(!markdown(p), "{p}");
    }
    assert_eq!(mode_for("/w/a.md", None), FileMode::Rendered);
    assert_eq!(mode_for("/w/a.md", Some(FileMode::Source)), FileMode::Source, "the mode last chosen (D10)");
    assert_eq!(mode_for("/w/a.rs", Some(FileMode::Rendered)), FileMode::Source);
}

/// Only a whole, kept, complete version within the cap renders (§7.3,
/// D10); a partial, an excerpt or one over the cap says why; one with
/// nothing kept says nothing (its own line does).
#[test]
fn only_a_complete_version_within_the_cap_renders() {
    let id = SourceId::of(4);
    assert_eq!(renderable(&version(Completeness::Complete, Content::Kept(id), 10)), Ok(id));
    assert_eq!(renderable(&version(Completeness::Complete, Content::Kept(id), RENDER_MAX)), Ok(id), "at the cap");
    assert_eq!(renderable(&version(Completeness::Complete, Content::Kept(id), RENDER_MAX + 1)), Err(Some(NotRendered::Large)));
    assert_eq!(renderable(&version(Completeness::Partial, Content::Kept(id), 10)), Err(Some(NotRendered::Partial)));
    assert_eq!(renderable(&version(Completeness::Excerpt, Content::Kept(id), 10)), Err(Some(NotRendered::Excerpt)));
    for c in [Content::Empty, Content::Gone, Content::Lost] {
        assert_eq!(renderable(&version(Completeness::Complete, c, 10)), Err(None), "{c:?}");
    }
    // What each says.
    assert_eq!(NotRendered::Policy(Why::Safe).words(), Why::Safe.words().unwrap());
    assert!(NotRendered::Large.words().contains("over 1 MiB"), "{}", NotRendered::Large.words());
    for w in [NotRendered::Partial, NotRendered::Excerpt, NotRendered::Large, NotRendered::NoRoom] {
        assert!(w.words().starts_with("not rendered: ") && w.words().ends_with("showing the source"), "{w:?}");
    }
}

/// A read's document is its lines, without their numbers, one after
/// another; a write's is its text as written.
#[test]
fn a_reads_document_is_its_lines() {
    let (text, lines) = read(1, &["# Title", "", "body\twith a tab"], Some(3));
    assert_eq!(document(&text, Some(&lines)), "# Title\n\nbody\twith a tab\n");
    assert_eq!(document("# a\r\nb", None), "# a\r\nb");
    assert_eq!(document("", Some(&ReadLines { spans: Vec::new(), total: Some(0), gap: None, stopped: false, cut: false })), "");
}

/// At the window's work budget a file over 819 KiB is never assessed: its
/// assessment's reservation is over the budget, refused before it starts
/// (a 1 MiB file's is 84 MB).
#[test]
fn a_file_over_819_kib_is_refused_before_its_assessment() {
    let budget = crate::work::FILE_WORK_BYTES;
    assert!(assess_scratch(838_656) <= budget && assess_scratch(838_657) > budget);
    assert_eq!(assess_scratch(1_048_295), 83_879_984);
}

/// A document's words, what the parser's events for plain text go by.
#[test]
fn words_are_runs_between_whitespace() {
    for (doc, n) in [("", 0), ("a", 1), ("a b", 2), ("  a\tb\n", 2), ("ab  cd ", 2), ("\n\n", 0), ("**x** y", 2)] {
        assert_eq!(words(doc), n, "{doc:?}");
    }
    let Assessed::Plan { words: w, .. } = (Assess { text: "one two\nthree\n".into(), lines: None, safe: false }).run() else {
        panic!("planned")
    };
    assert_eq!(w, 3);
}

/// What a tab's job makes of `text`: its assessment, then its plan.
fn plan(text: &str, lines: Option<ReadLines>, safe: bool) -> Made {
    match (Assess { text: text.into(), lines, safe }).run() {
        Assessed::Plan { doc, nodes, .. } => {
            let made = Job { doc }.run();
            if let Made::Render { nodes: n, .. } = &made {
                assert!(*n <= nodes, "the estimate is an upper one: {n} > {nodes}");
            }
            made
        }
        Assessed::Refused(why) => Made::Refused(why),
    }
}

/// The job plans the document as the transcript's Markdown is planned:
/// the allowlist's rewrite handed on, a cap's refusal (the pre-pass's, in
/// its assessment), safe mode.
#[test]
fn the_job_plans_the_document_by_the_render_policy() {
    let Made::Render { source, nodes } = plan("# A\n\nsome *b* text\n", None, false) else { panic!("rendered") };
    assert_eq!(source, "# A\n\nsome *b* text\n");
    assert!(nodes >= 4, "{nodes}");
    let Made::Render { source, .. } = plan("a<br>b <x>\n", None, false) else { panic!("rendered") };
    assert!(!source.contains("<br>") && source.contains("<x>"), "the allowlist's rewrite: {source:?}");
    let (text, lines) = read(1, &["# T", "line *two*"], Some(2));
    let Made::Render { source, .. } = plan(&text, Some(lines), false) else { panic!("rendered") };
    assert_eq!(source, "# T\nline *two*\n", "its lines, not the result");
    let deep = format!("{} x\n", ">".repeat(300));
    assert!(matches!((Assess { text: deep.as_str().into(), lines: None, safe: false }).run(), Assessed::Refused(Why::Complex(_))));
    assert!(matches!(Job { doc: deep }.run(), Made::Refused(Why::Complex(_))), "the plan refuses it too");
    assert_eq!((Assess { text: "# A\n".into(), lines: None, safe: true }).run(), Assessed::Refused(Why::Safe));
}

/// Sources of `len` bytes or so, each a shape a file has: prose, lists, a
/// table, code, links, and dense inline markup (near the node cap).
pub(crate) fn shapes(len: usize) -> Vec<(&'static str, String)> {
    let fill = |unit: &str| unit.repeat(len / unit.len() + 1);
    vec![
        ("prose", fill("Some words in a paragraph, and **bold** and `code`.\n\n")),
        ("headings", fill("## A heading\n\nA line.\n\n")),
        ("list", fill("- an item with [a link](https://example.com/a)\n  - nested *one*\n")),
        ("table", format!("| a | b | c |\n|---|---|---|\n{}", fill("| x *y* | `z` | w |\n"))),
        ("code", fill("```rust\nfn f() { let x = 1; }\n```\n\n")),
        ("fence", format!("```rust\n{}```\n", fill("    let x = f(a, \"b\", 3) + y.z(); // c\n"))),
        ("quotes", fill("> a quote with *one* word\n> - and a list\n\n")),
        ("dense", fill("*a* ")),
        ("lines", fill("x\n")),
        ("line", fill("word ")),
        ("letters", fill("a ")),
        ("long words", fill("abcdefghijklmnopqrstuvwxyz ")),
        ("runs", fill("*_")),
        ("brackets", fill("[")),
    ]
}

/// What the job reserves is never below what it holds at once: its
/// assessment, by the file's length; its plan, and then the kit's parse of
/// its source (the job holds its turn until that lands), by the length
/// and the assessment's estimate of nodes. Measured at sizes up to a
/// quarter of the cap's, and of one unit each (what a tiny file holds is
/// the base). Nor is it loose: the worst is over half of it.
#[test]
fn the_jobs_scratch_is_never_below_what_it_holds() {
    crate::heap::mine();
    let ext = Arc::new(render_policy::extensions());
    let (mut worst, mut over, mut planned) = ([0f64; 2], Vec::new(), 0);
    for len in [1, 1 << 10, 16 << 10, 64 << 10, 256 << 10] {
        for (name, text) in shapes(len) {
            let text: Arc<str> = text.into();
            let (assessed, first) = crate::heap::rise(|| (Assess { text: text.clone(), lines: None, safe: false }).run());
            let est = assess_scratch(text.len());
            eprintln!("ASSESS {name} {} B: {first} B, {est} B reserved", text.len());
            worst[0] = worst[0].max(first as f64 / est as f64);
            over.extend((first as usize > est).then(|| format!("{name} at {len}: assessed in {first} B, {est} B reserved")));
            let Assessed::Plan { doc, nodes, words } = assessed else { continue };
            let reserved = scratch(doc.len(), nodes, words);
            let (made, plan) = crate::heap::rise(|| Job { doc }.run());
            let parse = match made {
                Made::Render { source, .. } => {
                    planned += 1;
                    let (parsed, parse) = crate::heap::rise(|| gpui_kit::base::text::editor_host::parse_markdown(&source, ext.clone()));
                    assert!(parsed.is_ok(), "{name}");
                    parse
                }
                Made::Refused(_) => 0,
            };
            let most = plan.max(parse) as usize;
            eprintln!(
                "SCRATCH {name} {} B, {nodes} nodes: assess {first} B, plan {plan} B, parse {parse} B, reserved {reserved} B",
                text.len()
            );
            worst[1] = worst[1].max(most as f64 / reserved as f64);
            over.extend((most > reserved).then(|| format!("{name} at {len}: {most} B held, {reserved} B reserved")));
        }
    }
    eprintln!("SCRATCH worst: assessment {:.0}%, plan and parse {:.0}% of their reservations", worst[0] * 100., worst[1] * 100.);
    assert!(over.is_empty(), "{over:#?}");
    assert!(planned >= 20, "measured on {planned} plans");
    // One byte that opens a unit: the pre-pass's vector of them holds more
    // than its byte's share (a vector's first room is for four), which the
    // base covers.
    let (_, one) = crate::heap::rise(|| (Assess { text: "[".into(), lines: None, safe: false }).run());
    eprintln!("ASSESS one bracket: {one} B, {} B reserved", assess_scratch(1));
    assert!(one as usize > ASSESS_PER_BYTE && one as usize <= assess_scratch(1), "{one} B");
    assert!(worst.iter().all(|w| *w > 0.5), "an estimate twice what is held: {worst:?}");
}
