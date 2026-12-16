//! The HTML pre-pass ([`super`]): what it counts, where it refuses, and a
//! witness that its estimate is never below the tree html5ever builds
//! (and builds again from that tree written out, as the kit's minifier
//! does), over the hostile shapes and over random tag soup.

use std::rc::Rc;

use html5ever::driver::ParseOpts;
use html5ever::tendril::TendrilSink as _;
use html5ever::{parse_document, serialize};
use markup5ever_rcdom::{Handle, NodeData, RcDom, SerializableHandle};

use super::*;

/// The tree html5ever builds of `text`: its deepest node (the document
/// at 0) and its nodes, template contents included.
pub(crate) fn tree(text: &str) -> (usize, usize) {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(text);
    shape(&dom.document)
}

fn shape(root: &Handle) -> (usize, usize) {
    let (mut deepest, mut nodes) = (0, 0);
    let mut stack: Vec<(Handle, usize)> = vec![(root.clone(), 0)];
    while let Some((n, d)) = stack.pop() {
        nodes += 1;
        deepest = deepest.max(d);
        for c in n.children.borrow().iter() {
            stack.push((Rc::clone(c), d + 1));
        }
        if let NodeData::Element { template_contents, .. } = &n.data
            && let Some(t) = template_contents.borrow().as_ref()
        {
            stack.push((Rc::clone(t), d + 1));
        }
    }
    (deepest, nodes - 1)
}

/// `text`'s tree written out and built again (the kit parses its
/// minifier's output, not the source).
pub(crate) fn rebuilt(text: &str) -> (usize, usize) {
    let dom = parse_document(RcDom::default(), ParseOpts::default()).one(text);
    let mut out = Vec::new();
    let doc: SerializableHandle = dom.document.clone().into();
    serialize(&mut out, &doc, Default::default()).expect("written out");
    tree(&String::from_utf8_lossy(&out))
}

/// The estimate covers both trees of `text`, if it admits it.
pub(crate) fn covers(name: &str, text: &str) -> bool {
    let Ok(a) = assess(text) else { return false };
    for (what, (depth, nodes)) in [("built", tree(text)), ("rebuilt", rebuilt(text))] {
        assert!(a.depth >= depth, "{name}: {what} {depth} deep, estimated {}: {text:.300}", a.depth);
        assert!(a.nodes >= nodes, "{name}: {what} {nodes} nodes, estimated {}: {text:.300}", a.nodes);
    }
    true
}

/// Hostile shapes, each a unit repeated (DESIGN §7.2, §12 P2), with
/// what's before and after the units.
pub(crate) fn shapes() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    vec![
        // Shady's mismatched-tag family: opens minus closes stays near
        // zero while the tree deepens.
        ("div-span", "", "<div></span>", ""),
        ("div-span-inline", "x ", "<div></span>", ""),
        ("span-div", "", "<span></div>", ""),
        ("p-div", "", "<p><div></p>", ""),
        ("nested-divs", "", "<div>", "x"),
        ("unclosed-formatting", "", "<b><i><u><s><em><strong>", "x"),
        ("formatting-paragraphs", "<b><i><u>", "<p>x</p>", ""),
        ("misnested-formatting", "", "<b><div></b>", "x"),
        ("anchors", "", "<a href=x><div><a href=y>", ""),
        ("tables", "", "<table><tr><td>", "x"),
        ("lists", "<ul>", "<li>x", "</ul>"),
        ("paragraphs", "", "<p>x", ""),
        ("svg-paths", "<svg>", "<path d='x'/>", "</svg>"),
        ("svg-breakout", "<svg><b>", "<path d='x'/>", ""),
        ("svg-integration", "<svg><foreignObject>", "<div/>", ""),
        ("math-text", "<math><mi>", "<span/>", ""),
        ("select-xmp", "<select><xmp></select>", "<div>", ""),
        ("script-markup", "<script>", "<div>", "</script>"),
        ("svg-script", "<svg><script>", "<g>", ""),
        ("cdata", "<svg><![CDATA[", "<div>", "]]>"),
        ("comments", "", "<!-- <div> -->", ""),
        ("attributes", "<div ", "a=1 ", ">"),
        ("bodies", "", "<body a=1 b=2>", ""),
        ("text", "", "words and words ", ""),
    ]
}

/// The largest repetition of shape `unit` `admit` admits (none: not even
/// one), up to `most`.
pub(crate) fn largest(before: &str, unit: &str, after: &str, most: usize, admit: impl Fn(&str) -> bool) -> Option<usize> {
    let text = |n: usize| format!("{before}{}{after}", unit.repeat(n));
    if !admit(&text(1)) {
        return None;
    }
    let (mut lo, mut hi) = (1, most);
    if admit(&text(hi)) {
        return Some(hi);
    }
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if admit(&text(mid)) { lo = mid } else { hi = mid }
    }
    Some(lo)
}

#[test]
fn a_document_over_render_max_is_refused_unread() {
    let text = "x".repeat(RENDER_MAX + 1);
    assert_eq!(assess(&text), Err(Refusal::Large(RENDER_MAX + 1)));
    assert!(assess(&text[1..]).is_ok());
}

/// Red (Shady's review of #184): an element the builder reads as raw text
/// but the model doesn't (`xmp`, `iframe`, `noembed`, `noframes`,
/// `noscript`) holds a `<script>` the model reads as a start tag: its
/// tokenizer switched to script data, the model reads every later tag as
/// text, while the builder ends the raw text at its end tag and nests
/// what follows. Refused, or covered.
#[test]
fn a_script_in_raw_text_the_model_doesnt_know_hides_nothing() {
    for raw in ["xmp", "iframe", "noembed", "noframes", "noscript"] {
        let text = format!("<{raw}><script></{raw}>{}x", "<div>".repeat(1000));
        assert!(assess(&text).is_err() || covers(raw, &text), "{raw}");
    }
}

#[test]
fn a_mismatched_end_tag_closes_nothing() {
    let a = assess(&"<div></span>".repeat(20)).expect("admitted");
    assert!(a.depth >= 20, "{a:?}");
    assert_eq!(tree(&"<div></span>".repeat(20)).0, 20 + 2, "the tree it estimates: html, body, 20 divs");
    assert!(matches!(assess(&"<div></span>".repeat(200)), Err(Refusal::Deep { .. })));
    assert!(matches!(assess(&"<span></div>".repeat(200)), Err(Refusal::Deep { .. })), "inline in block, the same");
}

#[test]
fn closed_elements_are_as_deep_as_they_nest() {
    let k = 20;
    let a = assess(&format!("{}x{}", "<div>".repeat(k), "</div>".repeat(k))).expect("admitted");
    assert_eq!(a.depth, k + IMPLIED + 1, "{a:?}");
    let a = assess(&"<div>a</div>".repeat(5000)).expect("admitted");
    assert_eq!(a.depth, 1 + IMPLIED + 1, "siblings: {a:?}");
    assert_eq!(a.tags, 10_000);
}

#[test]
fn siblings_that_close_each_other_stay_shallow() {
    for text in
        ["<p>x".repeat(3000), format!("<ul>{}</ul>", "<li>x".repeat(3000)), format!("<table>{}</table>", "<tr><td>x<td>y".repeat(1000))]
    {
        let a = assess(&text).expect("admitted");
        assert!(a.depth <= 10, "{a:?}: {text:.40}");
    }
}

#[test]
fn unclosed_formatting_elements_are_counted_and_capped() {
    let a = assess(&"<b>x</b>".repeat(3000)).expect("admitted");
    assert_eq!(a.formatting, 1);
    let text = format!("{}x", "<b>".repeat(FORMATTING_MAX));
    let a = assess(&text).expect("admitted");
    assert_eq!(a.formatting, FORMATTING_MAX);
    assert!(covers("nested", &text));
    assert_eq!(assess(&"<i>".repeat(FORMATTING_MAX + 1)), Err(Refusal::Formatting(FORMATTING_MAX + 1)));
    // Reconstructed at each paragraph: nodes for each.
    let text = format!("<p><b><i><u></p>{}", "<p>x</p>".repeat(100));
    assert!(covers("reconstructed", &text));
    assert!(assess(&text).expect("admitted").nodes >= 3 * 100, "three clones a paragraph");
}

#[test]
fn attributes_per_tag_are_capped() {
    let tag = |n: usize| format!("<div {}>x</div>", (0..n).map(|i| format!("a{i}=1")).collect::<Vec<_>>().join(" "));
    assert_eq!(assess(&tag(ATTRS_MAX)).map(|a| a.attrs), Ok(ATTRS_MAX));
    assert_eq!(assess(&tag(ATTRS_MAX + 1)), Err(Refusal::Attrs(ATTRS_MAX + 1)));
    // `body` tags merge theirs into one.
    let bodies = (0..ATTRS_MAX / 2 + 1).map(|i| format!("<body b{i}=1 c{i}=2>")).collect::<String>();
    assert!(matches!(assess(&bodies), Err(Refusal::Attrs(n)) if n > ATTRS_MAX));
}

/// One tag of a hundred thousand attributes: the tokenizer would compare
/// each with all before it. Refused while it is fed, before the tag ends.
#[test]
fn a_tag_held_open_is_refused_before_its_attributes_cost_their_square() {
    let text = format!("<div {}>", (0..100_000).map(|i| format!("a{i}")).collect::<Vec<_>>().join(" "));
    let at = std::time::Instant::now();
    assert!(matches!(assess(&text), Err(Refusal::Attrs(n)) if n > PENDING_MAX));
    eprintln!("HELD-TAG: {} bytes refused in {:?}", text.len(), at.elapsed());
    // One long value (an inline image) is no such tag.
    let img = format!("<img src=\"data:image/png;base64,{}\">", "A".repeat(600_000));
    assert!(assess(&img).is_ok());
}

/// A run of text is a node, and one more where the builder splits its
/// leading whitespace off (after `head`, in a table).
#[test]
fn a_run_of_text_is_a_node_or_two() {
    for text in ["<script>x</script>\nokay\n", "<table> x</table>", "<table>\n<tr>\n<td> a\n</table>"] {
        assert!(covers("split", text), "{text:?}");
    }
    assert_eq!(assess("plain words").map(|a| a.nodes), Ok(3 + 1));
    assert_eq!(assess(" plain words").map(|a| a.nodes), Ok(3 + 2));
}

#[test]
fn script_and_style_are_text_unless_foreign() {
    let a = assess(&format!("<script>{}</script><style>{}</style>", "<div>".repeat(500), "<b>".repeat(500))).expect("admitted");
    assert_eq!(a.tags, 4, "{a:?}");
    assert!(a.nodes <= 3 + 4, "a script's text one node: {a:?}");
    // In `svg` a `script` is an element and its content markup.
    assert!(assess(&format!("<svg><script>{}", "<g>".repeat(500))).is_err());
    // In a `select` the builder may ignore the `xmp`: read as markup.
    assert!(assess(&format!("<select><xmp></select>{}", "<div>".repeat(500))).is_err());
}

#[test]
fn self_closing_foreign_elements_close_unless_html_again() {
    let a = assess(&format!("<svg>{}</svg>", "<path d='x'/>".repeat(5000))).expect("admitted");
    assert!(a.depth <= 6, "{a:?}");
    // A breakout closes the `svg`: what follows is HTML, and nests.
    assert!(assess(&format!("<svg><b>{}", "<path d='x'/>".repeat(500))).is_err());
    // So does an integration point's content.
    assert!(assess(&format!("<svg><foreignObject>{}", "<div/>".repeat(500))).is_err());
    // An end tag the model can't place: every later one stays open.
    assert!(assess(&format!("<div><span><svg><g></div>{}", "<path/>".repeat(500))).is_err());
}

#[test]
fn every_hostile_shape_is_refused_or_covered_at_its_largest() {
    for (name, before, unit, after) in shapes() {
        let n = largest(before, unit, after, 1 << 16, |t| assess(t).is_ok());
        let Some(n) = n else {
            eprintln!("SHAPE {name}: none admitted");
            continue;
        };
        let text = format!("{before}{}{after}", unit.repeat(n));
        let a = assess(&text).expect("admitted");
        let (b, r) = (tree(&text), rebuilt(&text));
        eprintln!("SHAPE {name}: {n} units, {} B: {a:?}; built {b:?}, rebuilt {r:?}", text.len());
        assert!(covers(name, &text));
        assert!(assess(&format!("{before}{}{after}", unit.repeat(n + 1))).is_err() || n == 1 << 16, "{name}: {n} is the largest");
    }
}

/// Random tag soup, seeded: wherever the pre-pass admits it, its estimate
/// covers both trees.
#[test]
fn random_tag_soup_is_covered() {
    const WORDS: [&str; 64] = [
        "<div>",
        "</div>",
        "<span>",
        "</span>",
        "<p>",
        "</p>",
        "<li>",
        "</li>",
        "<ul>",
        "</ul>",
        "<table>",
        "</table>",
        "<tr>",
        "<td>",
        "</td>",
        "<th>",
        "<b>",
        "</b>",
        "<i>",
        "</i>",
        "<a href=x>",
        "</a>",
        "<nobr>",
        "</nobr>",
        "<font color=red>",
        "</font>",
        "<svg>",
        "</svg>",
        "<path/>",
        "<g>",
        "</g>",
        "<foreignObject>",
        "</foreignObject>",
        "<desc>",
        "<math>",
        "</math>",
        "<mi>",
        "</mi>",
        "<select>",
        "</select>",
        "<option>",
        "<script>",
        "</script>",
        "<style>",
        "</style>",
        "<title>",
        "</title>",
        "<textarea>",
        "</textarea>",
        "<template>",
        "</template>",
        "<frameset>",
        "<br>",
        "</br>",
        "<img>",
        "<button>",
        "</button>",
        "<h1>",
        "</h1>",
        "x",
        "<!--c-->",
        "<![CDATA[y]]>",
        "<div/>",
        "<body a=1>",
    ];
    let mut seed: u64 = 0x5eed;
    let mut next = |m: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % m
    };
    let (mut admitted, mut runs) = (0, 0);
    for _ in 0..4000 {
        let len = 1 + next(160) as usize;
        let text: String = (0..len).map(|_| WORDS[next(WORDS.len() as u64) as usize]).collect();
        runs += 1;
        admitted += usize::from(covers("soup", &text));
    }
    eprintln!("SOUP: {admitted} of {runs} admitted, each covered");
    assert!(admitted > runs / 2, "{admitted} of {runs}");
}
