//! The kit's HTML reader on what the pre-pass admits (DESIGN §7.2, §12
//! P2c): every hostile shape at its largest admitted size (at most
//! [`RENDER_MAX`]) parses on the smallest stack an executor has, as a
//! file tab hands it (an append to a view made empty); what its parse
//! holds at once is within [`html_scratch`] and what its view keeps
//! within [`html_view_bytes`]; script and style are dropped.

use gpui_kit::base::TextViewState;
use gpui_kit::{AppContext as _, Entity, TestAppContext};

use super::{Assessed, HTML_PER_BYTE, HtmlAssess, html_scratch, html_view_bytes};
use crate::html_prepass::{self, tests::covers, tests::largest, tests::shapes};
use crate::md_prepass::RENDER_MAX;
use crate::md_prepass::Refusal;
use crate::md_tree::PARSE_SCRATCH_MAX;
use crate::render_policy::SMALLEST_STACK_KIB;
use crate::render_policy::Why;

/// `text` handed to an HTML view made empty (as a file tab's is) and
/// parsed: the view.
fn parsed(cx: &mut TestAppContext, text: &str) -> Entity<TextViewState> {
    let view = cx.new(|cx| TextViewState::html("", cx));
    view.update(cx, |s, cx| s.push_str(text, cx));
    cx.run_until_parked();
    view
}

/// Whether a file tab's job admits `text` (its pre-pass, and what its
/// parse would hold): its nodes, estimated.
fn admitted(text: &str) -> Option<usize> {
    match (HtmlAssess { text: text.into(), lines: None, safe: false }).run() {
        Assessed::Html { nodes, .. } => Some(nodes),
        _ => None,
    }
}

/// Each hostile shape at its largest size a file tab's job admits (at
/// most [`RENDER_MAX`]): its name, its text and its nodes (estimated).
fn at_caps() -> Vec<(&'static str, String, usize)> {
    let mut out = Vec::new();
    for (name, before, unit, after) in shapes() {
        let most = (RENDER_MAX - before.len() - after.len()) / unit.len();
        let Some(n) = largest(before, unit, after, most, |t| admitted(t).is_some()) else { continue };
        let text = format!("{before}{}{after}", unit.repeat(n));
        let nodes = admitted(&text).expect("admitted");
        assert_eq!(nodes, html_prepass::assess(&text).expect("admitted").nodes);
        out.push((name, text, nodes));
    }
    out
}

/// A source whose parse is estimated at [`PARSE_SCRATCH_MAX`] exactly is
/// admitted; a byte more is refused before any parse, with its estimate.
#[test]
fn a_parse_estimated_at_the_cap_is_admitted_and_a_byte_more_refused() {
    // 15,106 comments and a run of 242 bytes: 3 + 15,106 + 1 nodes.
    let text = |m: usize| format!("{}{}", "<!---->".repeat(15_106), "x".repeat(m));
    let nodes = html_prepass::assess(&text(242)).expect("admitted").nodes;
    assert_eq!((nodes, html_scratch(text(242).len(), nodes)), (15_110, PARSE_SCRATCH_MAX));
    assert!(matches!(admitted(&text(242)), Some(15_110)));
    let over = (HtmlAssess { text: text(243).into(), lines: None, safe: false }).run();
    assert_eq!(over, Assessed::Refused(Why::Complex(Refusal::Scratch(PARSE_SCRATCH_MAX + HTML_PER_BYTE))));
    let safe = (HtmlAssess { text: text(1).into(), lines: None, safe: true }).run();
    assert_eq!(safe, Assessed::Refused(Why::Safe), "safe mode parses no HTML");
}

/// On the smallest stack (in a debug build, four times it, as
/// `render_policy`'s corpus runs): each shape at the caps parses whole.
#[test]
fn every_hostile_shape_at_the_caps_parses_on_the_smallest_stack() {
    let kib = if cfg!(debug_assertions) { 4 * SMALLEST_STACK_KIB } else { SMALLEST_STACK_KIB };
    for (name, text, _) in at_caps() {
        let len = text.len();
        let run = std::thread::Builder::new().name(name.into()).stack_size(kib << 10).spawn(move || {
            let mut cx = TestAppContext::single();
            let view = parsed(&mut cx, &text);
            view.read_with(&cx, |s, _| s.rendered_text().source().len())
        });
        let parsed = run.expect("a thread").join();
        assert!(matches!(parsed, Ok(n) if n == len), "{name}: {len} B on {kib} KiB: {parsed:?}");
        eprintln!("HTML-STACK {name}: {len} B parsed on {kib} KiB");
    }
}

/// The hostile corpus (`fuzz/markdown/corpus`, its `html-*` files
/// Shady's family and the raw HTML shapes) read as HTML: what the
/// pre-pass admits, its estimate covers the tree html5ever builds, and it
/// parses whole on the smallest stack.
#[test]
fn the_corpus_read_as_html_is_refused_or_parses_on_the_smallest_stack() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("the corpus").map(|e| e.expect("an entry").path()).collect();
    files.sort();
    assert!(files.len() > 650, "{}", files.len());
    let kib = if cfg!(debug_assertions) { 4 * SMALLEST_STACK_KIB } else { SMALLEST_STACK_KIB };
    let (mut admitted, mut refused) = (0, 0);
    for f in files {
        let text = String::from_utf8_lossy(&std::fs::read(&f).expect("read")).into_owned();
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !covers(&name, &text) {
            refused += 1;
            continue;
        }
        admitted += 1;
        let len = text.len();
        let run = std::thread::Builder::new().name(name.clone()).stack_size(kib << 10).spawn(move || {
            let mut cx = TestAppContext::single();
            let view = parsed(&mut cx, &text);
            view.read_with(&cx, |s, _| s.rendered_text().source().len())
        });
        let parsed = run.expect("a thread").join();
        assert!(matches!(parsed, Ok(n) if n == len), "{name}: {len} B on {kib} KiB: {parsed:?}");
    }
    eprintln!("HTML-CORPUS: {admitted} parsed on {kib} KiB, {refused} refused");
}

/// What the kit's parse holds at once, and its view keeps, at the caps:
/// within their estimates.
#[gpui_kit::test]
fn the_kits_parse_and_view_hold_within_their_estimates(cx: &mut TestAppContext) {
    crate::heap::mine();
    let (mut worst, mut worst_view, mut over) = (0f64, 0f64, Vec::new());
    for (name, text, nodes) in at_caps() {
        let before = crate::heap::held();
        let (view, peak) = crate::heap::rise(|| parsed(cx, &text));
        let kept = crate::heap::held() - before;
        let (est, vest) = (html_scratch(text.len(), nodes) as isize, html_view_bytes(text.len(), nodes) as isize);
        eprintln!("HTML-KIT {name}: {} B, {nodes} nodes: parse {peak} B of {est}; view {kept} B of {vest}", text.len());
        if peak > est || kept > vest {
            over.push(name);
        }
        worst = worst.max(peak as f64 / est as f64);
        worst_view = worst_view.max(kept as f64 / vest as f64);
        drop(view);
        cx.run_until_parked();
    }
    eprintln!("HTML-KIT worst: parse {:.0}% of its estimate, view {:.0}%", worst * 100., worst_view * 100.);
    assert!(over.is_empty(), "over their estimates: {over:?}");
}

/// Script and style are dropped; a link's and an image's targets aren't
/// text (they go to P0's handler and resolver, as the view draws them).
#[gpui_kit::test]
fn script_and_style_are_dropped(cx: &mut TestAppContext) {
    let html = "<h1>Title</h1><script>alert('x')</script><style>p { color: red }</style>\
        <p>body <a href=\"javascript:alert(1)\">link</a> <img src=\"http://example.com/a.png\" alt=\"pic\"></p>";
    let view = parsed(cx, html);
    let text = view.read_with(cx, |s, _| s.rendered_text().as_str().to_string());
    assert!(text.contains("Title") && text.contains("body") && text.contains("link"), "{text:?}");
    assert!(!text.contains("alert") && !text.contains("color") && !text.contains("<h1>"), "{text:?}");
}
