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
    assert_eq!(NotRendered::SafeHtml.words(), "HTML is shown as its source after a renderer crash");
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

/// The pre-pass's estimate of the nodes of `doc`'s tree, as its
/// assessment makes it (lone CRs, the allowlist).
fn nodes(doc: &str) -> usize {
    let normal = md_tree::normalize(doc);
    let rw = md_prepass::rewrite(&normal);
    md_prepass::assess(rw.as_ref().map_or(&*normal, |r| r.text.as_str())).expect("assessed").nodes
}

/// A plan's reservation is what the transcript's parse is estimated to
/// hold, by the same rule ([`md_tree::scratch`]): the bytes, the nodes,
/// and the pieces of the largest block ([`md_tree::block_pieces`]: its
/// words and its bytes that may start an inline construct, each a piece:
/// `two` is two, `three` is two, `{x}` is two), not the words of the
/// whole file (Shady's round 4, R179-R4-01).
#[test]
fn a_plans_reservation_is_its_parses_estimate() {
    for (doc, pieces) in [("one two\nthree\n", 5), ("ab cd\n\nef {x}\n", 3), ("{{{{", 5), ("h w x\n\nab", 5), ("a\x0cb\n\x0c\nc", 3)] {
        assert_eq!(md_tree::block_pieces(doc), pieces, "{doc:?}");
        let Assessed::Plan { parse, .. } = (Assess { text: doc.into(), lines: None, safe: false }).run() else { panic!("planned") };
        assert_eq!(parse, md_tree::scratch(doc.len(), nodes(doc), pieces), "{doc:?}");
    }
}

/// What is estimated is what the parser is handed (Shady's condition on
/// the shared rule): the file's text with its lone CRs made line endings
/// and the allowlist applied ([`md_tree::normalize`],
/// [`md_prepass::rewrite`]), not the file as written.
#[test]
fn a_plans_estimate_is_of_the_source_its_parser_is_handed() {
    for doc in ["one\r\rtwo three\n", "a<br>b <kbd>k</kbd> {x}\n", "a\rb<br>c\n"] {
        let normal = md_tree::normalize(doc);
        let rw = md_prepass::rewrite(&normal);
        let handed = rw.as_ref().map_or(&*normal, |r| r.text.as_str());
        assert_ne!(handed, doc, "{doc:?}: not as written");
        let est = md_tree::scratch(handed.len(), nodes(doc), md_tree::block_pieces(handed));
        let Assessed::Plan { parse, .. } = (Assess { text: doc.into(), lines: None, safe: false }).run() else { panic!("planned") };
        assert_eq!(parse, est, "{doc:?}");
    }
    // Its lone CRs' blank line parts its blocks: 4 pieces, not 5 as written.
    assert_eq!((md_tree::block_pieces("one\r\rtwo three\n"), md_tree::block_pieces("one\n\ntwo three\n")), (5, 4));
    // With no rewrite, its job is handed the document and the text its
    // parser measures (its lone CRs made line endings): both held, both
    // charged (Shady's round 5 on #179).
    let doc = "one\r\rtwo three\n";
    let Assessed::Plan { job, parse } = (Assess { text: doc.into(), lines: None, safe: false }).run() else { panic!("planned") };
    assert_eq!((job.source.as_str(), job.normal.as_deref()), (doc, Some("one\n\ntwo three\n")));
    assert_eq!((job.held(), job.scratch(parse)), (2 * doc.len(), parse + 2 * doc.len()));
}

/// Shady's round 4 on #179 (R179-R4-01): a byte that may start an inline
/// construct and starts none (`{` with MDX off, a literal's `h`, `w`) is
/// data of its own in the parser's events while it parses its block,
/// which no node or word counts. A complete file of 512 KiB of them,
/// under every other cap: what its parse would hold
/// ([`md_tree::scratch`]) is over what a parse may
/// ([`md_tree::PARSE_SCRATCH_MAX`]), and its assessment refuses it, saying
/// so: no plan is reserved or made, nothing parses it.
#[test]
fn a_file_of_markers_is_refused_by_its_assessment() {
    // Markers alone: the pre-pass counts none of them (no node is made).
    for unit in ["{", "hHwW{", "h", "W", "{h}W"] {
        let text = unit.repeat((512 << 10) / unit.len());
        let a = md_prepass::assess(&text).expect("under the pre-pass's caps");
        let est = md_tree::scratch(text.len(), a.nodes, md_tree::block_pieces(&text));
        assert!(est > md_tree::PARSE_SCRATCH_MAX, "{unit}: {est} B");
        let refused = Assessed::Refused(Why::Complex(md_prepass::Refusal::Scratch(est)));
        assert_eq!((Assess { text: text.as_str().into(), lines: None, safe: false }).run(), refused, "{unit}");
    }
    // The review's file: 512 KiB of `{`, 2 nodes, a piece a byte (and its
    // first): 400 MiB estimated, where its words made it 16 MiB.
    let text = "{".repeat(512 << 10);
    assert_eq!((md_prepass::assess(&text).map(|a| a.nodes), md_tree::block_pieces(&text)), (Ok(2), (512 << 10) + 1));
    assert_eq!(md_tree::scratch(text.len(), 2, (512 << 10) + 1), 419_499_776);
}

/// What a tab's job makes of `text`: its assessment, then its plan.
fn plan(text: &str, lines: Option<ReadLines>, safe: bool) -> Made {
    let nodes = nodes(&document(text, lines.as_ref()));
    match (Assess { text: text.into(), lines, safe }).run() {
        Assessed::Plan { job, .. } => {
            let made = job.run();
            if let Made::Render { nodes: n, .. } = &made {
                assert!(*n <= nodes, "the estimate is an upper one: {n} > {nodes}");
            }
            made
        }
        Assessed::Html { .. } => panic!("a Markdown file's job"),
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
    assert!(matches!(Job { source: deep, normal: None }.run(), Made::Refused(Why::Complex(_))), "the plan refuses it too");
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

/// Files of markers (Shady's round 4 on #179, R179-R4-01, after #181's
/// R181-01): bytes that may start an inline construct and start none,
/// which split the parser's text where no node is, and a line the parser
/// doesn't take for blank (a form feed's). Each its name and its unit.
const MARKER_SHAPES: [(&str, &str); 10] = [
    ("braces", "{"),
    ("h", "h"),
    ("H", "H"),
    ("w", "w"),
    ("W", "W"),
    ("mixed markers", "hHwW{"),
    ("markers and specials", "hHwW{~$&"),
    ("marker words", "h{w}H[W]x"),
    ("all markers", "!$&*<HW[\\]_`hw{~ "),
    ("form feeds", "words and words\n\x0c\n"),
];

/// [`MARKER_SHAPES`] of `len` bytes or so.
fn markers(len: usize) -> Vec<(&'static str, String)> {
    MARKER_SHAPES.iter().map(|&(name, unit)| (name, unit.repeat(len / unit.len() + 1))).collect()
}

/// Files the allowlist rewrites (Shady's round 5 on #179, R179-R5-01), of
/// `len` bytes or so: tags it takes away (`<u></u>`, nothing left), the
/// same with a paragraph after them (a parse of what is left), and tags it
/// makes Markdown of (strong, emphasis, code, a break and an escape: more
/// to parse than the file as written). None is made longer: what the
/// allowlist writes for a tag is never longer than the tag.
pub(crate) fn rewrites(len: usize) -> Vec<(&'static str, String)> {
    let fill = |unit: &str, len: usize| unit.repeat(len / unit.len() + 1);
    let prose = "Some words in a paragraph, and **bold** and `code`.\n\n";
    vec![
        ("tags taken away", fill("<u></u>", len)),
        ("tags taken away, then prose", format!("{}\n\n{}", fill("<u></u>", len / 2), fill(prose, len / 2))),
        ("tags made markup", fill("a <b>bold</b> and <i>it</i>, <kbd>k</kbd><br>- next\n\n", len)),
    ]
}

/// Shady's round 5 on #179 (R179-R5-01): the job is handed the source its
/// assessment made (the allowlist applied once, there), not the file, and
/// what its plan reserves is what it is handed as well as its parse's
/// estimate (parser scratch is not the job's). Her file: 448 KiB of
/// `<u></u>`, which the rewrite empties: its parse is estimated at
/// 68,608 B, where a plan made again from the file held over 5 MB (the
/// rewrite's edits alone: 131,072 of 40 B). Measured with an allocator,
/// its assessment and its job apart, what the job is handed counted as
/// held; and [`rewrites`] up to 512 KiB.
#[test]
fn a_rewrite_is_made_once_and_its_job_reserves_what_it_is_handed() {
    crate::heap::mine();
    let assess = |text: &str| crate::heap::rise(|| (Assess { text: text.into(), lines: None, safe: false }).run());
    let text = "<u></u>".repeat(65_536);
    assert_eq!((text.len(), assess_scratch(text.len())), (458_752, 36_716_544));
    let (assessed, first) = assess(&text);
    assert!(first as usize <= assess_scratch(text.len()), "assessed in {first} B");
    let Assessed::Plan { job, parse } = assessed else { panic!("planned") };
    assert_eq!((job.source.as_str(), parse), ("", 68_608), "its parse's estimate: the empty rewrite's");
    let (handed, reserved) = (job.held(), job.scratch(parse));
    assert_eq!(reserved, parse + handed, "the job's: its parse's and what it is handed");
    let (made, planned) = crate::heap::rise(|| job.run());
    assert!(matches!(&made, Made::Render { source, .. } if source.is_empty()), "{made:?}");
    eprintln!("REWRITE Shady's {} B: assess {first} B, handed {handed} B, plan {planned} B, reserved {reserved} B", text.len());
    assert!(handed as isize + planned <= reserved as isize, "{handed} B handed, {planned} B planned, {reserved} B reserved");
    let mut over = Vec::new();
    for len in [16 << 10, 256 << 10, 512 << 10] {
        for (name, text) in rewrites(len) {
            let once = md_prepass::rewrite(&text).expect("rewritten").text;
            assert!(once.len() < text.len(), "{name}: rewritten shorter");
            let (assessed, first) = assess(&text);
            over.extend((first as usize > assess_scratch(text.len())).then(|| format!("{name} at {len}: assessed in {first} B")));
            let Assessed::Plan { job, parse } = assessed else { continue };
            assert_eq!(job.source, once, "{name}: the rewrite, made once");
            let (handed, reserved) = (job.held(), job.scratch(parse));
            let (made, planned) = crate::heap::rise(|| job.run());
            assert!(matches!(&made, Made::Render { source, .. } if *source == once), "{name}: {made:?}");
            eprintln!("REWRITE {name} {} B: assess {first} B, handed {handed} B, plan {planned} B, reserved {reserved} B", text.len());
            over.extend(
                (handed as isize + planned > reserved as isize)
                    .then(|| format!("{name} at {len}: {handed} + {planned} B held, {reserved} B")),
            );
        }
    }
    assert!(over.is_empty(), "{over:#?}");
    // Made Markdown, its parse is more than the file's as written.
    let text = &rewrites(16 << 10)[2].1;
    assert!(nodes(text) > md_prepass::assess(text).expect("assessed").nodes, "more to parse");
    // Applied once: what a tag taken away leaves is not rewritten again.
    let Made::Render { source, .. } = plan("a <<u></u>br> b\n", None, false) else { panic!("rendered") };
    assert_eq!(source, "a <br> b\n");
}

/// What the job reserves is never below what it holds at once: its
/// assessment, by the file's length; its plan, and then the kit's parse of
/// its source (the job holds its turn until that lands), by the parse's
/// estimate (the length, the nodes, the largest block's pieces). Measured
/// at sizes up to a quarter of the cap's, and of one unit each (what a
/// tiny file holds is the base), files of markers too. Nor is it loose:
/// the worst is over half of it.
#[test]
fn the_jobs_scratch_is_never_below_what_it_holds() {
    crate::heap::mine();
    let ext = Arc::new(render_policy::extensions());
    let (mut worst, mut over, mut planned) = ([0f64; 2], Vec::new(), 0);
    for len in [1, 1 << 10, 16 << 10, 64 << 10, 256 << 10] {
        for (name, text) in shapes(len).into_iter().chain(markers(len)).chain(rewrites(len)) {
            let text: Arc<str> = text.into();
            let (assessed, first) = crate::heap::rise(|| (Assess { text: text.clone(), lines: None, safe: false }).run());
            let est = assess_scratch(text.len());
            eprintln!("ASSESS {name} {} B: {first} B, {est} B reserved", text.len());
            worst[0] = worst[0].max(first as f64 / est as f64);
            over.extend((first as usize > est).then(|| format!("{name} at {len}: assessed in {first} B, {est} B reserved")));
            let Assessed::Plan { job, parse } = assessed else { continue };
            // What it is handed is held while it runs: counted with what it
            // allocates (Shady's round 5 on #179).
            let (handed, reserved) = (job.held(), job.scratch(parse));
            let (made, plan) = crate::heap::rise(|| job.run());
            let parse = match made {
                Made::Render { source, .. } => {
                    planned += 1;
                    let (parsed, parse) = crate::heap::rise(|| gpui_kit::base::text::editor_host::parse_markdown(&source, ext.clone()));
                    assert!(parsed.is_ok(), "{name}");
                    parse
                }
                Made::Refused(_) => 0,
            };
            let most = (handed as isize + plan).max(parse) as usize;
            eprintln!(
                "SCRATCH {name} {} B: assess {first} B, handed {handed} B, plan {plan} B, parse {parse} B, reserved {reserved} B",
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

/// An admitted file of markers holds no more than its reservation (an
/// allocator's witness, Shady's round 4 on #179): the longest of each of
/// [`MARKER_SHAPES`] its assessment admits, to a byte, and files over the
/// octave below it (what a parse holds steps up as its vectors double,
/// its estimate grows with the text): its plan, then the kit's parse of
/// its source, each measured. What the assessment admits its plan
/// renders: none is reserved for and then refused.
#[test]
fn an_admitted_file_of_markers_holds_no_more_than_its_reservation() {
    crate::heap::mine();
    let ext = Arc::new(render_policy::extensions());
    let assess = |text: &str| (Assess { text: text.into(), lines: None, safe: false }).run();
    let (mut over, mut measured, mut worst) = (Vec::new(), 0, 0f64);
    for (name, unit) in MARKER_SHAPES {
        let at = |n: usize| unit.repeat(n / unit.len() + 1);
        let (mut lo, mut hi) = (1, RENDER_MAX);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if matches!(assess(&at(mid)), Assessed::Plan { .. }) { lo = mid } else { hi = mid - 1 }
        }
        for step in 0..=4 {
            let text = at((lo as f64 * 2f64.powf(-f64::from(step) / 4.)) as usize);
            let Assessed::Plan { job, parse } = assess(&text) else { panic!("{name} at {} B: refused", text.len()) };
            let (handed, scratch) = (job.held(), job.scratch(parse));
            let (made, plan) = crate::heap::rise(|| job.run());
            let Made::Render { source, .. } = made else {
                panic!("{name} at {} B: admitted, then refused by its plan: {made:?}", text.len())
            };
            let (parsed, parse) = crate::heap::rise(|| gpui_kit::base::text::editor_host::parse_markdown(&source, ext.clone()));
            assert!(parsed.is_ok(), "{name}");
            measured += 1;
            let most = (handed as isize + plan).max(parse).max(0) as usize;
            eprintln!("CAP {name} {} B: handed {handed} B, plan {plan} B, parse {parse} B, reserved {scratch} B", text.len());
            worst = worst.max(most as f64 / scratch as f64);
            over.extend((most > scratch).then(|| format!("{name} at {} B: {most} B held, {scratch} B reserved", text.len())));
        }
    }
    eprintln!("CAP worst {:.0}% of its reservation", worst * 100.);
    assert!(over.is_empty(), "{over:#?}");
    assert_eq!(measured, 5 * MARKER_SHAPES.len());
}
