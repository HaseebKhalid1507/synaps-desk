//! The counting tree ([`super`]) against RcDom (markup5ever_rcdom 0.3.0,
//! the kit's), like with like, same tokenizer, options and feed (DESIGN
//! §7.2, *A's gates*): the final tree exactly (every value kept, then the
//! desk's projection), the charges exactly (an RcDom wrapper counting the
//! same calls), the height bounds one-sided after every call. Inputs: the
//! corpus, the hostile shapes, every reproducer of Shady's #184 review and
//! a soup generator, each fed whole, a byte at a time and at random
//! boundaries. Then the caps' boundaries, the tokenizer's accounting, the
//! sort constant and the memory witnesses.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use html5ever::driver::ParseOpts;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{BufferQueue, Tokenizer, TokenizerResult};
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeBuilder, TreeSink};
use html5ever::{Attribute, ExpandedName, QualName};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use super::*;

/// RcDom, charged as the arena charges, call for call.
#[derive(Default)]
struct Oracle {
    dom: RcDom,
    charges: Charges,
}

fn is_text(h: &Handle) -> bool {
    matches!(h.data, NodeData::Text { .. })
}

impl Oracle {
    fn node(&mut self) {
        self.charges.nodes += 1;
    }
}

impl TreeSink for Oracle {
    type Handle = Handle;
    type Output = Self;

    fn finish(self) -> Self {
        self
    }
    fn parse_error(&mut self, msg: std::borrow::Cow<'static, str>) {
        self.charges.errors += 1;
        self.dom.parse_error(msg);
    }
    fn get_document(&mut self) -> Handle {
        self.dom.get_document()
    }
    fn elem_name<'a>(&'a self, target: &'a Handle) -> ExpandedName<'a> {
        self.dom.elem_name(target)
    }
    fn create_element(&mut self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        let twice = if name.ns == ns!(html) && formatting(&name.local) { 2 } else { 1 };
        self.charges.attrs += twice * attrs.iter().map(charge).sum::<usize>();
        self.node();
        if flags.template {
            self.node();
        }
        self.dom.create_element(name, attrs, flags)
    }
    fn create_comment(&mut self, text: StrTendril) -> Handle {
        self.node();
        self.dom.create_comment(text)
    }
    fn create_pi(&mut self, target: StrTendril, data: StrTendril) -> Handle {
        self.node();
        self.dom.create_pi(target, data)
    }
    fn append(&mut self, parent: &Handle, child: NodeOrText<Handle>) {
        if let NodeOrText::AppendText(t) = &child {
            self.charges.text += t.len();
            if !parent.children.borrow().last().is_some_and(is_text) {
                self.node();
            }
        }
        self.dom.append(parent, child)
    }
    fn append_based_on_parent_node(&mut self, element: &Handle, prev_element: &Handle, child: NodeOrText<Handle>) {
        let parent = element.parent.take();
        let has = parent.is_some();
        element.parent.set(parent);
        if has { self.append_before_sibling(element, child) } else { self.append(prev_element, child) }
    }
    fn append_doctype_to_document(&mut self, name: StrTendril, public_id: StrTendril, system_id: StrTendril) {
        self.node();
        self.dom.append_doctype_to_document(name, public_id, system_id)
    }
    fn get_template_contents(&mut self, target: &Handle) -> Handle {
        self.dom.get_template_contents(target)
    }
    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        self.dom.same_node(x, y)
    }
    fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.dom.set_quirks_mode(mode)
    }
    fn append_before_sibling(&mut self, sibling: &Handle, new_node: NodeOrText<Handle>) {
        if let NodeOrText::AppendText(t) = &new_node {
            self.charges.text += t.len();
            let parent = sibling.parent.take();
            sibling.parent.set(parent.clone());
            let parent = parent.and_then(|w| w.upgrade()).expect("a parent");
            let kids = parent.children.borrow();
            let i = kids.iter().position(|c| Rc::ptr_eq(c, sibling)).expect("its child");
            if i == 0 || !is_text(&kids[i - 1]) {
                self.charges.nodes += 1;
            }
        }
        self.dom.append_before_sibling(sibling, new_node)
    }
    fn add_attrs_if_missing(&mut self, target: &Handle, attrs: Vec<Attribute>) {
        if let NodeData::Element { attrs: have, .. } = &target.data {
            let names: HashSet<QualName> = have.borrow().iter().map(|a| a.name.clone()).collect();
            self.charges.attrs += attrs.iter().filter(|a| !names.contains(&a.name)).map(charge).sum::<usize>();
        }
        self.dom.add_attrs_if_missing(target, attrs)
    }
    fn remove_from_parent(&mut self, target: &Handle) {
        self.dom.remove_from_parent(target)
    }
    fn reparent_children(&mut self, node: &Handle, new_parent: &Handle) {
        self.dom.reparent_children(node, new_parent)
    }
    fn is_mathml_annotation_xml_integration_point(&self, handle: &Handle) -> bool {
        self.dom.is_mathml_annotation_xml_integration_point(handle)
    }
}

/// Piece sizes: `whole`, a byte at a time, or seeded random (1–64).
#[derive(Clone, Copy, Debug)]
enum Feed {
    Whole,
    Bytes,
    Random(u64),
    Pieces(usize),
}

impl Feed {
    fn sizes(self) -> impl FnMut() -> usize {
        let mut seed = match self {
            Feed::Random(s) => s | 1,
            _ => 0,
        };
        move || match self {
            Feed::Whole => usize::MAX / 2,
            Feed::Bytes => 1,
            Feed::Pieces(n) => n,
            Feed::Random(_) => {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                1 + ((seed >> 33) % 64) as usize
            }
        }
    }
}

/// RcDom, built from `text` fed as `feed` feeds the arena (no gate).
fn oracle(text: &str, feed: Feed) -> Oracle {
    let (tok_opts, tb_opts) = opts();
    let mut tok = Tokenizer::new(TreeBuilder::new(Oracle::default(), tb_opts), tok_opts);
    let mut queue = BufferQueue::default();
    let mut size = feed.sizes();
    let mut at = 0;
    while at < text.len() {
        let end = piece_end(text, at, size());
        queue.push_back(StrTendril::from_slice(&text[at..end]));
        while let TokenizerResult::Script(_) = tok.feed(&mut queue) {}
        at = end;
    }
    while let TokenizerResult::Script(_) = tok.feed(&mut queue) {}
    tok.end();
    tok.sink.sink
}

fn qual(q: &QualName) -> String {
    format!("{}:{}:{}", q.prefix.as_deref().unwrap_or(""), &*q.ns, &*q.local)
}

/// RcDom's tree written out, node per line: its level, then what it is
/// (every value), template contents after its children.
fn dump_dom(doc: &Handle) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(doc.clone(), 0usize)];
    while let Some((n, d)) = stack.pop() {
        out.push(format!(
            "{d} {}",
            match &n.data {
                NodeData::Document => "#document".into(),
                NodeData::Doctype { name, public_id, system_id } => format!("<!{name} {public_id} {system_id}>"),
                NodeData::Text { contents } => format!("{:?}", &**contents.borrow()),
                NodeData::Comment { contents } => format!("<!--{contents}-->"),
                NodeData::ProcessingInstruction { target, contents } => format!("<?{target} {contents}>"),
                NodeData::Element { name, attrs, mathml_annotation_xml_integration_point: x, .. } => format!(
                    "<{} {x}{}>",
                    qual(name),
                    attrs.borrow().iter().map(|a| format!(" {}={:?}", qual(&a.name), &*a.value)).collect::<String>()
                ),
            }
        ));
        let mut kids: Vec<_> = n.children.borrow().iter().map(|c| (c.clone(), d + 1)).collect();
        if let NodeData::Element { template_contents, .. } = &n.data
            && let Some(t) = template_contents.borrow().as_ref()
        {
            kids.push((t.clone(), d + 1));
        }
        stack.extend(kids.into_iter().rev());
    }
    out
}

/// The arena written out as [`dump_dom`] writes RcDom's (`all`), or as
/// the desk keeps it: the converter's values, every other as its length
/// (`#N`), comments, doctypes and instructions empty.
fn dump(a: &Arena, all: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(0u32, 0usize)];
    while let Some((id, d)) = stack.pop() {
        if out.len() > a.nodes.len() {
            out.push("a node met twice: a cycle".into());
            break;
        }
        out.push(format!(
            "{d} {}",
            match &a.nodes[id as usize].data {
                Data::Document => "#document".into(),
                Data::Doctype(_) if !all => "<!  >".into(),
                Data::Comment(_) if !all => "<!---->".into(),
                Data::Pi(..) if !all => "<? >".into(),
                Data::Doctype([n, p, s]) => format!("<!{n} {p} {s}>"),
                Data::Text(t) => format!("{:?}", &**t),
                Data::Comment(c) => format!("<!--{c}-->"),
                Data::Pi(t, c) => format!("<?{t} {c}>"),
                Data::Element(e) => format!(
                    "<{} {}{}>",
                    qual(&e.name),
                    e.axml,
                    e.attrs
                        .iter()
                        .map(|x| match &x.value {
                            Some(v) if all || kept(&e.name, &x.name) => format!(" {}={:?}", qual(&x.name), &**v),
                            _ => format!(" {}=#{}", qual(&x.name), x.len),
                        })
                        .collect::<String>()
                ),
            }
        ));
        let kids: Vec<_> = a.children(id).map(|c| (c, d + 1)).collect();
        stack.extend(kids.into_iter().rev());
    }
    out
}

/// The tree's shape: its deepest level and its nodes (the document not
/// counted), from RcDom.
fn shape(doc: &Handle) -> Live {
    let mut l = Live::default();
    let mut stack = vec![(doc.clone(), 0usize)];
    while let Some((n, d)) = stack.pop() {
        l.nodes += 1;
        l.depth = l.depth.max(d);
        if let NodeData::Element { attrs, template_contents, .. } = &n.data {
            l.attrs += attrs.borrow().len();
            if let Some(t) = template_contents.borrow().as_ref() {
                stack.push((t.clone(), d + 1));
            }
        }
        stack.extend(n.children.borrow().iter().map(|c| (c.clone(), d + 1)));
    }
    l.nodes -= 1;
    l
}

/// What a differential run found.
#[derive(Debug, Default)]
struct Found {
    /// Built under the caps, equal to RcDom.
    built: usize,
    /// Refused, RcDom's tree over that cap too (or the gate's own).
    refused: usize,
    /// Refused where RcDom's tree is under every cap (listed).
    conservative: Vec<String>,
}

/// Height checks after every call only for sources this small (each is a
/// walk of the tree).
const CHECKED_MAX: usize = 16 << 10;

/// `text` through the arena (every value kept, then the desk's) and
/// RcDom, fed as `feed`: equal below the caps; refused only where RcDom's
/// tree is over the same cap, else listed as conservative.
fn differ(name: &str, text: &str, feed: Feed, found: &mut Found) -> Result<(), String> {
    let mut full = Arena::new(true);
    if text.len() <= CHECKED_MAX {
        full.checked = Some(Vec::new());
    }
    let full = parse_into(full, text, feed.sizes());
    if let Some(bad) = full.checked.as_ref().filter(|b| !b.is_empty()) {
        return Err(format!("{name} {feed:?}: heights {bad:?}"));
    }
    let desk = parse_with(text, false, feed.sizes());
    if desk.over() != full.over() || desk.charges != full.charges {
        return Err(format!(
            "{name} {feed:?}: the desk's {:?} {:?}, every value's {:?} {:?}",
            desk.over(),
            desk.charges,
            full.over(),
            full.charges
        ));
    }
    let o = oracle(text, feed);
    let live = shape(&o.dom.document);
    match full.over() {
        None => {
            let (a, b) = (dump(&full, true), dump_dom(&o.dom.document));
            if a != b {
                let i = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
                return Err(format!("{name} {feed:?}: line {i}: {:?} vs RcDom {:?}", a.get(i), b.get(i)));
            }
            // Errors: the builder reports some per character token, and the
            // gate forwards a run as one, so no more than RcDom's.
            let no_errors = |c: Charges| Charges { errors: 0, ..c };
            if no_errors(full.charges) != no_errors(o.charges) || full.charges.errors > o.charges.errors {
                return Err(format!("{name} {feed:?}: charged {:?}, RcDom's {:?}", full.charges, o.charges));
            }
            if full.live() != live || desk.live() != live {
                return Err(format!("{name} {feed:?}: live {:?} / {:?}, RcDom's {live:?}", full.live(), desk.live()));
            }
            // The desk's projection: every name, each value's length, the
            // values it keeps.
            if dump(&desk, false) != dump(&full, false) {
                return Err(format!("{name} {feed:?}: the desk's projection differs"));
            }
            found.built += 1;
        }
        Some(over) => {
            let past = match over {
                Over::Nodes => o.charges.nodes > HTML_NODES_MAX,
                Over::Attrs => o.charges.attrs > HTML_ATTRS_MAX,
                Over::Depth => live.depth > HTML_DEPTH_MAX,
                Over::TagAttrs(_) | Over::Cmp | Over::Pending(_) | Over::Runs(_) | Over::Nul | Over::Large(_) => true,
                Over::Broken => return Err(format!("{name} {feed:?}: a call RcDom would panic on")),
            };
            if past {
                found.refused += 1;
            } else {
                found.conservative.push(format!("{name} {feed:?}: {over:?}, RcDom {live:?} {:?}", o.charges));
            }
        }
    }
    Ok(())
}

/// `text` fed whole, a byte at a time (in pieces of `bytes` for a long
/// one) and at seeded random boundaries: each equal to RcDom, and the
/// three alike.
fn differs(name: &str, text: &str, found: &mut Found, bad: &mut Vec<String>) {
    let small = if text.len() <= 32 << 10 { Feed::Bytes } else { Feed::Pieces(7) };
    let mut overs = Vec::new();
    for feed in [Feed::Whole, small, Feed::Random(name.len() as u64 * 7919 + text.len() as u64), Feed::Pieces(PIECE)] {
        if let Err(e) = differ(name, text, feed, found) {
            bad.push(e);
        }
        overs.push(parse_with(text, false, feed.sizes()).over());
    }
    // A byte at a time: the tokenizer's pending checks see other pieces,
    // so only the tree caps must agree.
    let tree = |o: &Option<Over>| o.filter(|o| !matches!(o, Over::Pending(_)));
    if overs.iter().any(|o| tree(o) != tree(&overs[0])) {
        bad.push(format!("{name}: the feeds differ: {overs:?}"));
    }
}

fn report(what: &str, found: &Found, bad: &[String]) {
    eprintln!("{what}: {} built equal, {} refused over a cap, {} conservative", found.built, found.refused, found.conservative.len());
    assert!(bad.is_empty(), "{what}: {bad:#?}");
}

#[test]
fn the_options_are_the_kits() {
    let (t, b) = opts();
    let kit = ParseOpts::default();
    let (kt, kb) = (kit.tokenizer, kit.tree_builder);
    assert_eq!(
        (t.exact_errors, t.discard_bom, t.profile, t.initial_state.is_none(), t.last_start_tag_name),
        (kt.exact_errors, kt.discard_bom, kt.profile, kt.initial_state.is_none(), kt.last_start_tag_name)
    );
    assert_eq!(
        (b.exact_errors, b.scripting_enabled, b.iframe_srcdoc, b.drop_doctype, b.ignore_missing_rules, b.quirks_mode),
        (kb.exact_errors, kb.scripting_enabled, kb.iframe_srcdoc, kb.drop_doctype, kb.ignore_missing_rules, kb.quirks_mode)
    );
}

/// Hostile shapes, each a unit repeated (#184's, DESIGN §7.2), with what's
/// before and after the units.
fn shapes() -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
    vec![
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
        // Runs (the gate holds characters and forwards each run as one):
        // ended by an error, a doctype or a tag, in table text and out.
        ("table-lines", "<table>", "x\n", ""),
        ("table-spaces", "<table><tr>", "\n  ", "<td>"),
        ("table-errors", "<table>", "x<1 ", ""),
        ("table-doctypes", "<table>", "x<!doctype a>", ""),
        ("table-references", "<table>", "x&amp;&nGt;&nosuch;\n", ""),
        ("table-comments", "<table>", " x<!--c--> ", ""),
        ("pre-lines", "<pre>", "\n<1x\n", "</pre>"),
        ("pre-first", "", "<pre>\nx", ""),
        ("pre-error-first", "", "<pre>&nosuch;\nx", ""),
        ("textarea-first", "", "<textarea>\n&lt;\n</textarea>", ""),
        ("listing-first", "", "<listing>\n\nx</listing>", ""),
        ("rawtext-runs", "<style>", "a<1\n</x>", "</style>"),
        ("script-runs", "<script>", "a<!--<script>\n", ""),
        ("plaintext-runs", "<plaintext>", "a<b>\n&amp;", ""),
        ("cdata-reconstructed", "<svg><foreignObject>", "<p><b></p>x<![CDATA[y]]>", ""),
        ("cdata-implied", "", "x<svg><![CDATA[y]]></svg>", ""),
        ("aa-chain", "", "<a><b><p></a>", "x"),
        ("markers", "<b>", "<td><b></b>", ""),
        ("fosters", "<table>", "<b>x", ""),
        ("templates", "", "<template><div>", ""),
        ("captions", "<table><caption><b>", "<object><b>", ""),
        ("menuitems", "", "<menuitem></menuitem>", ""),
    ]
}

/// `<p>`, 32 distinct `b`s of `k` attributes, `</p>`, then `n` paragraphs
/// of text: each reconstructs the 32 (Shady's S1).
fn s1(k: usize, n: usize) -> String {
    let bs: String = (0..32).map(|j| format!("<b{}>", (0..k).map(|i| format!(" a{i}={j}")).collect::<String>())).collect();
    format!("<p>{bs}</p>{}", "<p>x</p>".repeat(n))
}

/// Every reproducer of Shady's #184 review (B1–B3, S1) and the rest of
/// the gate's list (DESIGN §7.2): each as he gave it, at `n` units.
pub(crate) fn reproducers(n: usize) -> Vec<(String, String)> {
    let divs = "<div>".repeat(n);
    let mut out = Vec::new();
    for p in
        ["<xmp><!--</xmp>", "<iframe><!--</iframe>", "<noembed><!--</noembed>", "<noframes><!--</noframes>", "<noscript><!--</noscript>"]
    {
        out.push((format!("B1 {p}"), format!("{p}{divs}")));
    }
    for p in [
        "<select><script><!--</script></select>",
        "x<frameset><script><!--</script>",
        "<svg></x></svg><style><!--</style>",
        "<svg><![CDATA[><!--]]>",
        "<xmp><a title=\"</xmp>",
        "<xmp><script></xmp>",
    ] {
        out.push((format!("B1 {p}"), format!("{p}{divs}")));
    }
    out.push(("B2 svg".into(), format!("<svg/>{}", "<g/>".repeat(n))));
    out.push(("B2 math".into(), format!("<math/>{}", "<mi/>".repeat(n))));
    out.push(("B3 unquoted".into(), format!("<span title=\"x>{divs}\">")));
    out.push(("B3 menuitem".into(), "<menuitem></menuitem>".repeat(n)));
    out.push(("B3 command".into(), "<command></command>".repeat(n)));
    out.push(("B3 foreign style".into(), format!("<svg><style>{}</style></svg>", "&lt;div&gt;".repeat(n))));
    // S1: 32 formatting elements closed off the stack by `</p>`, then
    // reconstructed by each paragraph's text (distinct: equal ones the
    // builder keeps three of).
    out.push(("S1".into(), s1(HTML_TAG_ATTRS_MAX, n.min(200))));
    out.push(("S1 small".into(), s1(8, n.min(200))));
    out.push(("div-span family".into(), "<div></span>".repeat(n)));
    // The CDATA question after held text: a reconstruction makes the
    // current node `b`, not `foreignObject` (Shady, #189 round 2).
    out.push(("cdata after a reconstruction".into(), format!("<svg><foreignObject><p><b></p>x<![CDATA[{divs}]]>")));
    out.push(("span-div family".into(), "<span></div>".repeat(n)));
    out
}

#[test]
fn the_tree_is_rcdoms_on_every_reproducer() {
    let (mut found, mut bad) = (Found::default(), Vec::new());
    for n in [1, 3, 60, 1000] {
        for (name, text) in reproducers(n) {
            differs(&format!("{name} ×{n}"), &text, &mut found, &mut bad);
        }
    }
    report("reproducers", &found, &bad);
    assert!(found.conservative.is_empty(), "{:#?}", found.conservative);
}

#[test]
fn the_tree_is_rcdoms_on_every_hostile_shape() {
    let (mut found, mut bad) = (Found::default(), Vec::new());
    for (name, before, unit, after) in shapes() {
        for n in [1, 2, 40, 200] {
            let text = format!("{before}{}{after}", unit.repeat(n));
            differs(&format!("{name} ×{n}"), &text, &mut found, &mut bad);
        }
    }
    report("shapes", &found, &bad);
    eprintln!("conservative: {:#?}", found.conservative);
}

#[test]
fn the_tree_is_rcdoms_on_the_corpus() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("the corpus").map(|e| e.expect("an entry").path()).collect();
    files.sort();
    assert!(files.len() >= 700, "{} files", files.len());
    let (mut found, mut bad) = (Found::default(), Vec::new());
    for f in &files {
        let text = String::from_utf8_lossy(&std::fs::read(f).expect("read")).into_owned();
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        differs(&name, &text, &mut found, &mut bad);
    }
    report("corpus", &found, &bad);
    assert!(found.conservative.is_empty(), "the corpus has none: {:#?}", found.conservative);
}

/// Shady's vocabulary (the #184 soup's and his additions: raw text
/// elements, an unclosed comment, CDATA holding `>`, self-closing foreign
/// roots, the minifier's voids), random, seeded.
#[test]
fn the_tree_is_rcdoms_on_random_soup() {
    const WORDS: &[&str] = &[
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
        "<xmp>",
        "</xmp>",
        "<iframe>",
        "</iframe>",
        "<noembed>",
        "</noembed>",
        "<noframes>",
        "</noframes>",
        "<noscript>",
        "</noscript>",
        "<plaintext>",
        "<!--",
        "<![CDATA[>]]>",
        "<svg/>",
        "<math/>",
        "<menuitem>",
        "</menuitem>",
        "<command>",
        "<caption>",
        "<object>",
        "</object>",
        "<html b=2>",
        "<annotation-xml encoding=text/html>",
        "<mtext>",
        "<a href=y>",
        "<code class=rust>",
        "<b c=1>",
        "\n",
        "<pre>",
        "<listing>",
        "x<1",
        "&nosuch;",
        "&nGt;",
        "<!doctype a>",
        "  ",
    ];
    let mut seed: u64 = 0x5eed;
    let mut next = |m: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % m
    };
    let (mut found, mut bad) = (Found::default(), Vec::new());
    for run in 0..1500 {
        let len = 1 + next(160) as usize;
        let text: String = (0..len).map(|_| WORDS[next(WORDS.len() as u64) as usize]).collect();
        differs(&format!("soup {run}"), &text, &mut found, &mut bad);
    }
    report("soup", &found, &bad);
    assert!(found.conservative.is_empty(), "{:#?}", found.conservative);
}

/// The depth cap is exact on nested `div`s: 126 under `html` and `body`
/// reach level 128 and are built; one more poisons, at the call that
/// passes it.
#[test]
fn the_depth_cap_is_exact() {
    for (n, ok) in [(126, true), (127, false)] {
        let text = "<div>".repeat(n);
        assert_eq!(shape(&oracle(&text, Feed::Whole).dom.document).depth, n + 2);
        let a = parse(&text);
        assert_eq!(a.over().is_none(), ok, "{n}: {:?}", a.over());
        if !ok {
            assert_eq!(a.over(), Some(Over::Depth));
        }
    }
    // 1 MiB of them: refused, in its first pieces.
    let a = parse(&"<div>".repeat((RENDER_MAX - 16) / 5));
    assert_eq!(a.over(), Some(Over::Depth));
    assert!(a.charges.nodes < 200, "{:?}", a.charges);
}

/// The node cap: `<p>x` makes two nodes each.
#[test]
fn the_node_cap_is_exact() {
    let at = |n: usize| parse(&"<p>x".repeat(n));
    // html, head, body: 3.
    let most = (HTML_NODES_MAX - 3) / 2;
    assert_eq!(at(most).over(), None);
    assert_eq!(at(most).charges.nodes, 3 + 2 * most);
    assert_eq!(at(most + 1).over(), Some(Over::Nodes));
    // The cap itself: one node more than `most`'s, built.
    let full = parse(&format!("{}<br>", "<p>x".repeat(most)));
    assert_eq!((full.charges.nodes, full.over()), (HTML_NODES_MAX, None));
}

/// Tags of 255, 256 and 257 attributes: the last is refused before it is
/// forwarded; the others built as RcDom builds them.
#[test]
fn a_tag_over_its_attributes_is_refused_before_the_builder() {
    let (mut found, mut bad) = (Found::default(), Vec::new());
    for n in [255, 256, 257] {
        for tag in ["b", "div", "body"] {
            let text = format!("<{tag}{}>x", (0..n).map(|i| format!(" a{i}={i}")).collect::<String>());
            differs(&format!("{tag} of {n}"), &text, &mut found, &mut bad);
            let a = parse(&text);
            if n > HTML_TAG_ATTRS_MAX {
                assert_eq!(a.over(), Some(Over::TagAttrs(n)));
                // Refused before the builder saw it: its implied html, head
                // and body only.
                assert!(a.charges.attrs == 0, "{tag}: {:?}", a.charges);
            } else {
                assert_eq!(a.over(), None);
            }
        }
    }
    report("tag attributes", &found, &bad);
}

/// `html` and `body` merge attributes from repeated tags, overlapping
/// names: built as RcDom builds them, each merge charging only what it
/// adds, up to the attribute cap.
#[test]
fn merges_are_charged_what_they_add() {
    let (mut found, mut bad) = (Found::default(), Vec::new());
    let tag = |t: &str, from: usize| format!("<{t}{}>", (from..from + 200).map(|i| format!(" m{i}=v")).collect::<String>());
    let text: String = (0..40).map(|k| tag(if k % 2 == 0 { "body" } else { "html" }, k * 100)).collect();
    differs("merges", &text, &mut found, &mut bad);
    let a = parse(&text);
    assert_eq!(a.over(), None);
    let live = a.live();
    // html: 0..200 then 100s; body likewise: each name once.
    assert!(live.attrs >= 4000, "{live:?}");
    report("merges", &found, &bad);
}

/// DESIGN §7.2, Shady round 3: an error notification completes no token.
/// Tags with a recoverable error at every attribute reach `PENDING_MAX` at
/// the same piece as a tag of the same bytes and separators without
/// errors (Shady round 4: matched counts, the same feeds), whatever the
/// pieces. #184 reset the count on any token, errors too: fed in pieces,
/// the first never reached it.
#[test]
fn an_error_notification_never_resets_the_pending_count() {
    // More attribute starts than the cap, each pair's alike.
    let n = PENDING_MAX + 1000;
    let pairs: Vec<(&str, String, String)> = vec![
        (
            "a solidus between attributes",
            format!("<a{}", (0..n).map(|i| format!("/b{i:05}=\"1\"")).collect::<String>()),
            format!("<a{}", (0..n).map(|i| format!(" b{i:05}=\"1\"")).collect::<String>()),
        ),
        (
            "repeated names",
            format!("<a{}", " aaaa".repeat(n)),
            format!("<a{}", (0..n).map(|i| format!(" {:04x}", i + 0xa000)).collect::<String>()),
        ),
    ];
    for (name, errs, clean) in pairs {
        assert_eq!((errs.len(), starts(&errs)), (clean.len(), starts(&clean)), "{name}: matched bytes and separators");
        for feed in [Feed::Pieces(PIECE), Feed::Pieces(1000), Feed::Random(7), Feed::Bytes] {
            let (e, c) = (parse_with(&errs, false, feed.sizes()), parse_with(&clean, false, feed.sizes()));
            assert!(e.charges.errors > 0, "{name}: errors reported");
            assert_eq!(c.charges.errors, 0, "{name}: none");
            assert!(matches!(c.over(), Some(Over::Pending(_))), "{name} {feed:?}: {:?}", c.over());
            assert_eq!(e.over(), c.over(), "{name} {feed:?}: with errors, at the same piece as without");
        }
    }
}

thread_local! {
    static COMPARED: Cell<u64> = const { Cell::new(0) };
}

/// html5ever's `Attribute`, its comparisons counted: the same layout and
/// auto traits, so std's sort takes the same path. Every comparison std
/// may call counts: `cmp`, `partial_cmp`, `lt`, `le`, `gt`, `ge` (Shady
/// round 4: the sort calls `lt`).
#[repr(transparent)]
#[derive(PartialEq, Eq)]
struct Counted(Attribute);

fn counted<T>(t: T) -> T {
    COMPARED.with(|c| c.set(c.get() + 1));
    t
}

impl Ord for Counted {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        counted(self.0.cmp(&o.0))
    }
}

impl PartialOrd for Counted {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
    fn lt(&self, o: &Self) -> bool {
        counted(self.0 < o.0)
    }
    fn le(&self, o: &Self) -> bool {
        counted(self.0 <= o.0)
    }
    fn gt(&self, o: &Self) -> bool {
        counted(self.0 > o.0)
    }
    fn ge(&self, o: &Self) -> bool {
        counted(self.0 >= o.0)
    }
}

/// [`SORT_K`] is at least twice the most comparisons std's stable sort
/// makes per n·⌈log₂(n + 1)⌉ on html5ever's `Attribute` for every n ≤ 256,
/// over sorted, reversed, sawtooth, organ-pipe, random and nearly sorted
/// orders (DESIGN §7.2: a calibration at the pinned toolchain).
#[test]
fn the_sort_constant_covers_what_std_compares() {
    assert_eq!(std::mem::size_of::<Counted>(), std::mem::size_of::<Attribute>());
    let attr = |i: usize| Attribute {
        name: QualName::new(None, ns!(), html5ever::LocalName::from(format!("n{i:04}"))),
        value: StrTendril::from_slice("v"),
    };
    let mut seed: u64 = 0xa77;
    let mut worst = (0f64, 0, "");
    for n in 1..=HTML_TAG_ATTRS_MAX {
        let mut orders: Vec<(&str, Vec<usize>)> = vec![
            ("sorted", (0..n).collect()),
            ("reversed", (0..n).rev().collect()),
            ("sawtooth", (0..n).map(|i| (i * 7) % n).collect()),
            ("organ pipe", (0..n).map(|i| if i % 2 == 0 { i / 2 } else { n - 1 - i / 2 }).collect()),
            ("nearly", (0..n).map(|i| if i + 1 == n { 0 } else { i + 1 }).collect()),
            ("halves", (0..n).map(|i| (i + n / 2) % n).collect()),
        ];
        for _ in 0..12 {
            let mut v: Vec<usize> = (0..n).collect();
            for i in (1..n).rev() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                v.swap(i, (seed >> 33) as usize % (i + 1));
            }
            orders.push(("random", v));
        }
        for (what, order) in orders {
            let mut v: Vec<Counted> = order.iter().map(|&i| Counted(attr(i))).collect();
            COMPARED.with(|c| c.set(0));
            v.sort();
            let made = COMPARED.with(Cell::get);
            let per = made as f64 / (n as f64 * log(n as u64) as f64);
            if per > worst.0 {
                worst = (per, n, what);
            }
        }
    }
    eprintln!("SORT: at most {:.3} comparisons per n·⌈log₂(n + 1)⌉ ({} of {}); SORT_K {SORT_K}", worst.0, worst.2, worst.1);
    assert!(2. * worst.0 <= SORT_K as f64, "{worst:?}");
}

/// Formatting tags of the same name with distinct long attributes: the
/// comparisons are debited before each is forwarded, and the cap refuses
/// the tag that would pass it, not one after.
#[test]
fn comparisons_are_debited_before_their_tag() {
    let text: String = (0..120).map(same_name).collect();
    assert!(text.len() < RENDER_MAX);
    let a = parse(&text);
    assert_eq!(a.over(), Some(Over::Cmp), "{} debited", a.cmp);
    assert!(a.cmp > HTML_CMP_MAX);
    // Refused before the builder saw it: the tags before it, each a `b`
    // open and charged.
    let bs = a.nodes.iter().filter(|n| matches!(&n.data, Data::Element(e) if &*e.name.local == "b")).count();
    let before = parse(&(0..bs).map(same_name).collect::<String>());
    assert_eq!(before.over(), None, "{bs} tags fit");
    assert!(before.cmp <= HTML_CMP_MAX);
}

/// A `b` of [`HTML_TAG_ATTRS_MAX`] distinct attributes of 24-byte names,
/// its own (`k`).
fn same_name(k: usize) -> String {
    format!("<b{}>", (0..HTML_TAG_ATTRS_MAX).map(|i| format!(" {}{i:03}x{k:04}=1", "n".repeat(16))).collect::<String>())
}

/// A malformed sink call (RcDom panics) answers inertly and poisons.
#[test]
fn a_call_rcdom_panics_on_poisons_instead() {
    let mut a = Arena::new(false);
    let doc = a.get_document();
    let text = a.create_comment(StrTendril::from_slice("c"));
    assert!(a.elem_name(&text).local.is_empty());
    assert_eq!(a.over(), Some(Over::Broken));
    let mut a = Arena::new(false);
    let void = a.get_template_contents(&doc);
    assert_ne!(void, doc);
    assert_eq!(a.over(), Some(Over::Broken));
    let a = Arena::new(false);
    assert!(!a.is_mathml_annotation_xml_integration_point(&doc));
    assert_eq!(a.over(), Some(Over::Broken));
    let mut a = Arena::new(false);
    a.add_attrs_if_missing(&doc, vec![]);
    assert_eq!(a.over(), Some(Over::Broken));
    // A child with a parent appended again, a sibling with none, a handle
    // never made, a node under itself.
    let mut a = Arena::new(false);
    let div = a.create_element(QualName::new(None, ns!(html), local_name!("div")), vec![], ElementFlags::default());
    a.append(&doc, NodeOrText::AppendNode(div));
    assert_eq!(a.over(), None);
    a.append(&doc, NodeOrText::AppendNode(div));
    assert_eq!(a.over(), Some(Over::Broken));
    let mut a = Arena::new(false);
    let div = a.create_element(QualName::new(None, ns!(html), local_name!("div")), vec![], ElementFlags::default());
    a.append_before_sibling(&div, NodeOrText::AppendText(StrTendril::from_slice("x")));
    assert_eq!(a.over(), Some(Over::Broken));
    let mut a = Arena::new(false);
    a.append(&99, NodeOrText::AppendText(StrTendril::from_slice("x")));
    assert_eq!(a.over(), Some(Over::Broken));
    // The first id never made.
    let mut a = Arena::new(false);
    let next = a.nodes.len() as u32;
    a.append(&next, NodeOrText::AppendText(StrTendril::from_slice("x")));
    assert_eq!(a.over(), Some(Over::Broken));
    let mut a = Arena::new(false);
    let div = a.create_element(QualName::new(None, ns!(html), local_name!("div")), vec![], ElementFlags::default());
    let span = a.create_element(QualName::new(None, ns!(html), local_name!("span")), vec![], ElementFlags::default());
    a.append(&div, NodeOrText::AppendNode(span));
    a.append(&span, NodeOrText::AppendText(StrTendril::from_slice("x")));
    a.reparent_children(&div, &span);
    assert_eq!(a.over(), Some(Over::Broken), "a cycle");
    assert_eq!(a.live().nodes, 0);
}

/// The gate forwards the CDATA question: CDATA in `svg` is text to `]]>`
/// (B1's last case), and `end` only while unpoisoned.
#[test]
fn the_gate_forwards_the_cdata_question() {
    let a = parse("<svg><![CDATA[a>b<div>]]></svg>x");
    assert_eq!(a.over(), None);
    assert!(dump(&a, false).iter().any(|l| l.ends_with("\"a>b<div>\"")), "{:#?}", dump(&a, false));
}

/// Allocator witnesses (DESIGN §7.2 *Memory*): the parse's peak, counted
/// strictly (each block as the system holds it, each reallocation a copy:
/// `heap::rise_strict`), stays within its reservation at each cap, at all
/// together, and in poisoned runs with the largest tails.
#[test]
fn the_parse_holds_within_its_reservation() {
    crate::heap::mine();
    let mib = |unit: &str, before: &str| format!("{before}{}", unit.repeat((RENDER_MAX - before.len() - 16) / unit.len()));
    let attrs = |k: usize, v: &str| (0..k).map(|i| format!(" a{i}={v}")).collect::<String>();
    // Names html5ever doesn't know, 8 bytes or more: each interned.
    let long = |k: usize, at: usize| (0..k).map(|i| format!(" n{:07}={i}", at + i)).collect::<String>();
    let inputs: Vec<(&str, String)> = vec![
        ("nodes", "<p>x".repeat((HTML_NODES_MAX - 3) / 2)),
        ("depth", format!("{}x", "<div>".repeat(125))),
        ("attributes", mib(&format!("<br{}>", attrs(100, &"v".repeat(60))), "")),
        ("attribute cap, the AFE reconstructed", s1(HTML_TAG_ATTRS_MAX, 40)),
        ("comparisons", (0..120).map(same_name).collect()),
        // Attributes, comparisons, depth and nodes near their caps at
        // once: the cell's marker stops reconstruction inside it.
        ("all caps", format!("{}<table><tr><td>{}{}", s1(HTML_TAG_ATTRS_MAX, 6), "<div>".repeat(120), "<br>".repeat(15_900))),
        ("adoption early", format!("{}{}", "<a><b><p></a>".repeat(2000), "x")),
        ("adoption at the cap", format!("{}{}", "<a><b><p></a>".repeat(5460), "x")),
        ("adoption at the cap +1", format!("<br>{}{}", "<a><b><p></a>".repeat(5460), "x")),
        ("adoption at the cap +2", format!("<br><br>{}{}", "<a><b><p></a>".repeat(5460), "x")),
        ("adoption at the cap +3", format!("<br><br><br>{}{}", "<a><b><p></a>".repeat(5460), "x")),
        ("table text", mib("x\n", "<table>")),
        ("table newlines", mib("\n", "<table>")),
        ("depth, then table newlines", mib("\n", &deep_table(Tail::Appended))),
        ("depth, then fostered table text", mib("x\n", &deep_table(Tail::Fostered))),
        ("text", mib("words and words ", "")),
        ("a long value", format!("<a b=\"{}\">", "v".repeat(RENDER_MAX - 16))),
        ("a long comment", format!("<!--{}-->", "c".repeat(RENDER_MAX - 16))),
        ("one-letter attributes", format!("<a{}>", " b".repeat(12_000))),
        ("nul text", mib("\0", "")),
        // Interned names to the attribute cap, held ones, elements'.
        ("interned names", (0..2_000).map(|t| format!("<br{}>", long(16, 16 * t))).collect()),
        ("interned names held", format!("<a{}", long(PENDING_MAX, 0))),
        ("interned elements", (0..HTML_NODES_MAX).map(|i| format!("<x{i:07}></x{i:07}>")).collect()),
        // Merges at the cap: `html` and `body` gathering every name.
        ("merges", (0..400).map(|t| format!("<html{}><body{}>", long(40, 80 * t), long(40, 80 * t + 40))).collect()),
        // Runs: interrupted in table text up to the cap; one run of a
        // megabyte copied across pieces; a long name and value held.
        ("interrupted table text", format!("<table>{}", "x<1 ".repeat(HTML_RUNS_MAX))),
        // A run split as a column group ends (Shady, #193): at the cap,
        // one pending entry more than its runs.
        ("a column group's run, split", column_group_runs(HTML_RUNS_MAX)),
        ("one run across pieces", mib("x\n", "<table>")),
        ("references", mib("&nGt;", "<table>")),
        ("a long tag name", format!("<{}", "n".repeat(RENDER_MAX - 16))),
        ("a long attribute name", format!("<a {}", "n".repeat(RENDER_MAX - 16))),
    ];
    let mut bad = Vec::new();
    for (name, text) in &inputs {
        assert!(text.len() <= RENDER_MAX, "{name}: {}", text.len());
        let (a, held) = crate::heap::rise_strict(|| parse(text));
        let r = reserve(text.len());
        eprintln!(
            "{name}: {} B source, {held} B held of {r} reserved ({:.0}%), {:?} {:?}",
            text.len(),
            held as f64 * 100. / r as f64,
            a.over(),
            a.charges
        );
        if held < 0 || held as usize > r {
            bad.push(format!("{name}: {held} B held, {r} reserved"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The desk keeps only the converter's values: `href`, `src`, `alt`,
/// `start`, `align`, and a `code`'s `class`; every other as its length.
#[test]
fn the_desk_keeps_only_the_converters_values() {
    let a = parse("<a href=h title=tt><img src=s alt=al width=9><ol start=3 type=a><td align=left><code class=rust id=c><p class=x>");
    let mut seen = Vec::new();
    for n in &a.nodes {
        if let Data::Element(e) = &n.data {
            for x in &e.attrs {
                seen.push(format!(
                    "{}.{}={}",
                    &*e.name.local,
                    &*x.name.local,
                    x.value.as_deref().map_or(format!("#{}", x.len), str::to_string)
                ));
            }
        }
    }
    assert_eq!(
        seen,
        [
            "a.href=h",
            "a.title=#2",
            "img.src=s",
            "img.alt=al",
            "img.width=#1",
            "ol.start=3",
            "ol.type=#1",
            "code.class=rust",
            "code.id=#1",
            "p.class=#1"
        ]
    );
}

/// A charge is ATTR_COST and the name and value bytes, a formatting
/// element's twice; the attribute cap is passed only past its last byte.
#[test]
fn attributes_are_charged_their_bytes_and_capped_exactly() {
    assert_eq!(parse("<div ab=cde>").charges.attrs, ATTR_COST + 5);
    assert_eq!(parse("<b ab=cde>").charges.attrs, 2 * (ATTR_COST + 5));
    let div = || QualName::new(None, ns!(html), local_name!("div"));
    let with = |len: usize| {
        vec![Attribute { name: QualName::new(None, ns!(), local_name!("id")), value: StrTendril::from_slice(&"v".repeat(len)) }]
    };
    let at = HTML_ATTRS_MAX - ATTR_COST - 2;
    let mut a = Arena::new(false);
    a.create_element(div(), with(at), ElementFlags::default());
    assert_eq!((a.charges.attrs, a.over()), (HTML_ATTRS_MAX, None));
    let mut a = Arena::new(false);
    a.create_element(div(), with(at + 1), ElementFlags::default());
    assert_eq!(a.over(), Some(Over::Attrs));
    // Merged: what's added is charged, at the cap the same.
    let mut a = Arena::new(false);
    let body = a.create_element(QualName::new(None, ns!(html), local_name!("body")), vec![], ElementFlags::default());
    a.add_attrs_if_missing(&body, with(at));
    assert_eq!((a.charges.attrs, a.over()), (HTML_ATTRS_MAX, None));
    a.add_attrs_if_missing(&body, with(9));
    assert_eq!((a.charges.attrs, a.over()), (HTML_ATTRS_MAX, None), "a name it has: nothing added");
}

/// RcDom's index quirk: `append_before_sibling` with a child earlier
/// under the same parent puts it after the sibling (the index is taken
/// before the child is removed). The arena does as RcDom does.
#[test]
fn a_child_moved_before_a_later_sibling_lands_as_rcdoms_does() {
    let name = |s: &str| QualName::new(None, ns!(html), LocalName::from(s));
    let mut dom = Oracle::default();
    let mut a = Arena::new(true);
    let (dd, ad) = (dom.get_document(), a.get_document());
    let mut dh = Vec::new();
    let mut ah = Vec::new();
    for t in ["c", "x", "s"] {
        let h = dom.create_element(name(t), vec![], ElementFlags::default());
        dom.append(&dd, NodeOrText::AppendNode(h.clone()));
        dh.push(h);
        let h = a.create_element(name(t), vec![], ElementFlags::default());
        a.append(&ad, NodeOrText::AppendNode(h));
        ah.push(h);
    }
    // `c` before `s`, then `s` before `c` (each earlier: lands after),
    // `s` before `x` (later: lands before), then onto itself.
    for (child, sib) in [(0, 2), (2, 0), (2, 1), (1, 1)] {
        dom.append_before_sibling(&dh[sib], NodeOrText::AppendNode(dh[child].clone()));
        a.append_before_sibling(&ah[sib], NodeOrText::AppendNode(ah[child]));
        assert_eq!(dump(&a, true), dump_dom(&dom.dom.document), "{child} before {sib}");
    }
    assert_eq!(a.over(), None);
}

/// A held tag whose attribute starts times its bytes pass
/// `PENDING_WORK_MAX` is refused while it's fed; a few starts fewer is
/// not.
#[test]
fn a_held_tags_work_is_capped() {
    let tag = |k: usize| format!("<a{}=\"{}", (0..k).map(|i| format!(" x{i:04}")).collect::<String>(), "v".repeat(1_030_000));
    let over = parse(&tag(2100));
    assert!(matches!(over.over(), Some(Over::Pending(n)) if n < PENDING_MAX), "{:?}", over.over());
    assert_eq!(parse(&tag(1900)).over(), None);
}

/// `--html-survival`: the answer and 0; a bad argument or a missing file,
/// 2.
#[test]
fn the_survival_entry_answers() {
    let f = std::env::temp_dir().join(format!("html-survival-{}.html", std::process::id()));
    std::fs::write(&f, "<p>x").expect("written");
    let path = f.to_string_lossy().into_owned();
    assert_eq!(survival_main([path.clone()].into_iter()), 0);
    assert_eq!(survival_main(["--piece".into(), "1".into(), path.clone()].into_iter()), 0);
    assert_eq!(survival_main(["--piece".into(), "0".into(), path.clone()].into_iter()), 2);
    assert_eq!(survival_main(["--nope".to_string()].into_iter()), 2);
    assert_eq!(survival_main([path.clone(), path].into_iter()), 2, "one file, last");
    assert_eq!(survival_main(std::iter::empty()), 2);
    let _ = std::fs::remove_file(&f);
    assert_eq!(survival_main([f.to_string_lossy().into_owned()].into_iter()), 2);
}

/// ⌈log₂(n + 1)⌉ and a sort's cost, exactly.
#[test]
fn a_sorts_cost_is_its_formula() {
    assert_eq!([0, 1, 2, 3, 4, 7, 8, 255, 256].map(log), [0, 1, 2, 2, 3, 3, 4, 8, 9]);
    assert_eq!(sort_cost(0, 0), 1);
    assert_eq!(sort_cost(1, 0), SORT_K + 1);
    assert_eq!(sort_cost(256, 4), (SORT_K * 256 * 9 + 1) * 5);
    assert_eq!(sort_cost(usize::MAX, usize::MAX), u64::MAX, "saturating");
}

/// The debit, exactly: `<b x=1><b y=2>`. The first is listed before the
/// builder made anything (4); the second after 4 nodes (4 + 3·4), and
/// compared with the first `b` twice (open, and in the active formatting
/// list): each sort(1 of 1 byte) twice, 1 + 1 attributes, 2 bytes.
#[test]
fn the_comparison_debit_is_exact() {
    let one = 2 * sort_cost(1, 1) + 1 + 1 + 2;
    assert_eq!(parse("<b x=1><b y=2>").cmp, 4 + (4 + 3 * 4) + 2 * one);
    // Other names cost the listing only.
    assert_eq!(parse("<b x=1><i y=2>").cmp, 4 + (4 + 3 * 4));
}

/// The comparison cap at its last unit: a tag that brings the debit to
/// the cap is forwarded; one unit more is refused before the builder.
#[test]
fn the_comparison_cap_is_exact() {
    let tag = || html5ever::tokenizer::Tag { kind: TagKind::StartTag, name: local_name!("b"), self_closing: false, attrs: vec![] };
    for (before, ok) in [(HTML_CMP_MAX - 4, true), (HTML_CMP_MAX - 3, false), (HTML_CMP_MAX + 1, false)] {
        let (_, tb_opts) = opts();
        let mut g = Gate::new(Arena::new(false), tb_opts);
        g.arena().cmp = before;
        assert_eq!(g.debit(&tag()), ok, "{before}");
        assert_eq!(g.arena().over().is_none(), ok);
    }
}

/// The reservation is its stated envelope, pinned (64-bit layouts), and
/// within the tree phase's ceiling for every source it reads: a byte of
/// source costs the byte and its piece's share, and 7·6/5 decoded (8.4,
/// with rounding), over a base of the caps' terms. The witnesses above
/// show the peak under it; this shows it is the sum §7.2 states.
#[cfg(target_pointer_width = "64")]
#[test]
fn the_reservation_is_its_stated_envelope() {
    let base = reserve(0) - (TENDRIL + ALLOC);
    eprintln!("reserve: {base} B + about 9.4 B a byte; {} B at RENDER_MAX", reserve(RENDER_MAX));
    assert_eq!(base, 34_594_555);
    assert_eq!(reserve(5 * PIECE), base + 5 * PIECE + 6 * (TENDRIL + ALLOC) + 7 * 6 * PIECE);
    assert_eq!(reserve(RENDER_MAX), base + RENDER_MAX + (RENDER_MAX / PIECE + 1) * (TENDRIL + ALLOC) + 7 * decoded(RENDER_MAX));
    assert!(reserve(RENDER_MAX) <= HTML_TREE_MAX, "{} > {HTML_TREE_MAX}", reserve(RENDER_MAX));
    assert_eq!(decoded(5), 6);
    assert_eq!(decoded(6), 8);
}

/// Calls no HTML source makes, or whose effect no tree shows: a
/// processing instruction is a node; a non-template's contents are the
/// inert node; the quirks mode is RcDom's; reparenting an empty node
/// raises no height; an unknown handle poisons without a panic.
#[test]
fn the_sinks_quiet_calls_answer_as_rcdoms() {
    let mut a = Arena::new(false);
    let pi = a.create_pi(StrTendril::from_slice("t"), StrTendril::from_slice("d"));
    assert!(matches!(a.nodes[pi as usize].data, Data::Pi(..)) && pi != 0);
    assert_eq!(a.charges.nodes, 1);
    let div = a.create_element(QualName::new(None, ns!(html), local_name!("div")), vec![], ElementFlags::default());
    let void = a.get_template_contents(&div);
    let n = &a.nodes[void as usize];
    assert!(matches!(n.data, Data::Document) && n.parent == NONE && void != 0, "a detached node of its own");
    assert_eq!(a.over(), Some(Over::Broken));
    assert_eq!(parse("<p>x").quirks, QuirksMode::Quirks);
    assert_eq!(parse("<!DOCTYPE html><p>x").quirks, QuirksMode::NoQuirks);
    let mut a = Arena::new(false);
    let div = a.create_element(QualName::new(None, ns!(html), local_name!("div")), vec![], ElementFlags::default());
    let span = a.create_element(QualName::new(None, ns!(html), local_name!("span")), vec![], ElementFlags::default());
    a.reparent_children(&div, &span);
    assert_eq!((a.nodes[span as usize].height, a.over()), (0, None));
    a.reparent_children(&99, &span);
    assert_eq!(a.over(), Some(Over::Broken));
    let mut a = Arena::new(false);
    a.reparent_children(&0, &99);
    assert_eq!(a.over(), Some(Over::Broken));
}

/// The feed's caps at their last unit: a source of `RENDER_MAX` bytes is
/// read, one more isn't; a held tag of `PENDING_MAX` attribute starts is
/// fed on, one more is refused; a held tag whose starts times its bytes
/// is exactly `PENDING_WORK_MAX` (2048 × 1 MiB) is fed on, one start more
/// is refused.
#[test]
fn the_feeds_caps_are_exact() {
    assert_eq!(parse(&"x".repeat(RENDER_MAX)).over(), None);
    assert_eq!(parse(&"x".repeat(RENDER_MAX + 1)).over(), Some(Over::Large(RENDER_MAX + 1)));
    assert_eq!(parse(&format!("<a{}", " x".repeat(PENDING_MAX))).over(), None);
    assert_eq!(parse(&format!("<a{}", " x".repeat(PENDING_MAX + 1))).over(), Some(Over::Pending(PENDING_MAX + 1)));
    let held = |k: usize| {
        let head = format!("<a{}=\"", (0..k - 1).map(|i| format!(" x{i:04}")).collect::<String>());
        format!("{head}{}", "v".repeat(RENDER_MAX - head.len()))
    };
    let at = held(2048);
    assert_eq!((at.len(), starts(&at)), (RENDER_MAX, 2048));
    assert_eq!(2048 * RENDER_MAX, PENDING_WORK_MAX);
    assert_eq!(parse(&at).over(), None);
    assert!(matches!(parse(&held(2049)).over(), Some(Over::Pending(2049))));
}

/// Where a table text flush is refused at the depth cap: its text appended
/// to a table at level 128, or fostered into an `a` reconstructed before
/// one (its parent at 127), the `a` at 128.
#[derive(Clone, Copy, Debug)]
enum Tail {
    Appended,
    Fostered,
}

fn deep_table(t: Tail) -> String {
    match t {
        // `html` and `body`, 125 `div`s (3–127), the table at 128.
        Tail::Appended => format!("{}<table>", "<div>".repeat(HTML_DEPTH_MAX - 3)),
        // `p` at 127, its `a` at 128 closed with it (still listed), a
        // `div` at 127, the table at 128.
        Tail::Fostered => format!("{}<p><a></p><div><table>", "<div>".repeat(HTML_DEPTH_MAX - 4)),
    }
}

/// A text append the depth cap refuses makes no node (admitted before
/// it is made), and once poisoned no text is kept: no node, appended or
/// before a sibling, and no growth of one there.
#[test]
fn refused_and_poisoned_text_is_not_kept() {
    let div = || QualName::new(None, ns!(html), local_name!("div"));
    let mut a = Arena::new(false);
    let (top, mut at) = (a.create_element(div(), vec![], ElementFlags::default()), 0);
    a.append(&0, NodeOrText::AppendNode(top));
    a.append(&top, NodeOrText::AppendText(StrTendril::from_slice("t")));
    for _ in 0..HTML_DEPTH_MAX {
        let e = a.create_element(div(), vec![], ElementFlags::default());
        a.append(&at, NodeOrText::AppendNode(e));
        at = e;
    }
    // `top` and the chain's first are both at 1; the chain ends at 128.
    assert_eq!((a.over(), a.live().depth), (None, HTML_DEPTH_MAX));
    let (made, text) = (a.nodes.len(), a.charges);
    a.append(&at, NodeOrText::AppendText(StrTendril::from_slice("x")));
    assert_eq!((a.over(), a.nodes.len(), a.charges), (Some(Over::Depth), made, text), "refused: none made");
    // Poisoned: under `top` (onto its text), before the chain's first,
    // at the top of the chain.
    let first = a.nodes[0].last;
    a.append(&top, NodeOrText::AppendText(StrTendril::from_slice("y")));
    a.append_before_sibling(&first, NodeOrText::AppendText(StrTendril::from_slice("z")));
    a.append(&first, NodeOrText::AppendText(StrTendril::from_slice("w")));
    assert_eq!((a.nodes.len(), a.charges), (made, text), "poisoned: none kept");
    assert!(matches!(&a.nodes[a.nodes[top as usize].first as usize].data, Data::Text(t) if &**t == "t"));
}

/// The poisoned token's tail keeps no text (Shady, #189's implementation
/// round 1): a table text flush is a loop inside one token, an append per
/// buffered entry, which the gate can't stop. Refused at the depth cap,
/// a megabyte of entries (one a line) leaves what one entry leaves, fed
/// as the desk feeds it, and within the node envelope.
#[test]
fn a_refused_table_text_flush_keeps_nothing() {
    for (t, unit) in [(Tail::Appended, "\n"), (Tail::Fostered, "x\n")] {
        let head = deep_table(t);
        let one = parse(&format!("{head}{unit}"));
        let text = format!("{head}{}", unit.repeat((RENDER_MAX - head.len()) / unit.len()));
        let all = parse(&text);
        assert_eq!(one.over(), Some(Over::Depth), "{t:?}");
        assert_eq!((all.over(), all.nodes.len(), all.charges), (one.over(), one.nodes.len(), one.charges), "{t:?}");
        assert!(all.nodes.len() < 2 * HTML_NODES_MAX + 64, "{t:?}: {}", all.nodes.len());
        // RcDom's tree passes the cap too.
        assert!(shape(&oracle(&format!("{head}{unit}"), Feed::Whole).dom.document).depth > HTML_DEPTH_MAX, "{t:?}");
    }
}

/// The gate forwards a run of characters as one token: a megabyte of
/// lines in table text is one pending entry, one append (Shady, #189
/// implementation round 2, item 1), and the tree is RcDom's (the shapes'
/// `table-lines`).
#[test]
fn a_run_of_table_text_is_one_entry() {
    for (head, unit) in [("<table>", "x\n"), ("<table><tr>", "\n"), ("<p>", "x\n")] {
        let n = (RENDER_MAX - 64) / unit.len();
        let a = parse(&format!("{head}{}", unit.repeat(n)));
        assert_eq!((a.over(), a.appends, a.runs), (None, 1, 1), "{head}");
        assert_eq!(a.charges.text, n * unit.len(), "{head}");
    }
    // Ended by an error, a NUL character's replacement, a doctype: a run
    // each; by a tag or a comment: counted again from one.
    assert_eq!(parse("<table>a<1 b").runs, 2);
    assert_eq!(parse("<table>a<!doctype x>b<!doctype x>c").runs, 3);
    assert_eq!(parse("<table>a<!---->b<td>c").runs, 1);
}

/// `k` runs of table text after a column group: the first, `x y`, ends it
/// and is split (html5ever's `InColumnGroup` takes its first
/// non-whitespace segment, `x`, then queues the rest), so pending table
/// text holds k + 1 entries; doctypes end the others.
fn column_group_runs(k: usize) -> String {
    format!("<table><colgroup>x y{}", "<!doctype a>z".repeat(k - 1))
}

/// A column group's split run is one run to the gate, and its two pending
/// entries are the one over the runs the reservation's table term allows
/// (Shady, #193: ≤ R + 1, its 3·R slots as the vector doubles); at the cap
/// the parse holds within its reservation (`the_parse_holds_within_its_reservation`)
/// and its text is fostered as RcDom's.
#[test]
fn a_column_groups_run_is_split_once() {
    let a = parse(&column_group_runs(HTML_RUNS_MAX));
    assert_eq!((a.over(), a.runs), (None, HTML_RUNS_MAX));
    let a = parse(&column_group_runs(HTML_RUNS_MAX + 1));
    assert_eq!(a.over(), Some(Over::Runs(HTML_RUNS_MAX + 1)));
    let text = "<table><colgroup>x y<!doctype a>z</table>";
    let a = parse(text);
    assert_eq!((a.over(), a.runs), (None, 2));
    assert_eq!(dump(&a, true), dump_dom(&oracle(text, Feed::Whole).dom.document));
}

/// Runs since the last tag or comment are capped at their last: the gate
/// forwards [`HTML_RUNS_MAX`] of them, and refuses the next before the
/// builder sees it; a tag or a comment counts from none again.
#[test]
fn runs_are_capped_since_the_last_tag_or_comment() {
    let runs = |k: usize| format!("x{}", "<!doctype a>x".repeat(k - 1));
    for (head, k, over) in [
        ("<table>", HTML_RUNS_MAX, None),
        ("<table>", HTML_RUNS_MAX + 1, Some(Over::Runs(HTML_RUNS_MAX + 1))),
        ("<pre>", HTML_RUNS_MAX + 1, Some(Over::Runs(HTML_RUNS_MAX + 1))),
    ] {
        let a = parse(&format!("{head}{}", runs(k)));
        assert_eq!(a.over(), over, "{head} {k}");
        // In a `pre` the runs before it were kept, a byte each: refused
        // before it was forwarded. (Table text waits for its flush, which
        // the poison stops.)
        if head == "<pre>" {
            assert_eq!(a.charges.text, HTML_RUNS_MAX, "{head} {k}");
        }
    }
    let k = HTML_RUNS_MAX;
    for reset in ["<i>", "</i>", "<!--c-->"] {
        let a = parse(&format!("<table>{}{reset}{}", runs(k), runs(k)));
        assert_eq!((a.over(), a.runs), (None, k), "{reset}");
    }
    // An error ends a run as a doctype does.
    let a = parse(&format!("<table>{}", "x<1 ".repeat(HTML_RUNS_MAX + 1)));
    assert_eq!(a.over(), Some(Over::Runs(HTML_RUNS_MAX + 1)));
}

/// A NUL is refused before anything is read: binary, as the desk reads
/// text (`filetext::BINARY`), and the decoding bound's premise.
#[test]
fn a_nul_is_refused_unread() {
    let a = parse("<p>a\0b");
    assert_eq!((a.over(), a.nodes.len(), a.charges), (Some(Over::Nul), 1, Charges::default()));
    assert_eq!(parse("<p>a\u{1}b").over(), None);
}

/// Decoding grows a NUL-free source by at most 6/5 ([`decoded`]): every
/// named reference, with its semicolon and without, and the numeric ones
/// that decode longest (windows-1252's remaps, the replacement character,
/// the highest planes), in text and in an attribute value, through the
/// tokenizer.
#[test]
fn decoding_grows_a_source_by_at_most_six_fifths() {
    let mut refs: Vec<String> = html5ever::data::NAMED_ENTITIES.keys().map(|k| format!("&{k}")).collect();
    for n in [0u32, 0x80, 0x85, 0x99, 0x9f, 0xd800, 0xfffd, 0x10000, 0x10ffff, 0x110000] {
        refs.extend([format!("&#{n};"), format!("&#{n}"), format!("&#x{n:x};"), format!("&#x{n:x}")]);
    }
    let (mut most, mut worst) = (0.0f64, String::new());
    for r in &refs {
        // Each alone, and followed by a letter (a reference without its
        // semicolon may take it).
        for unit in [format!("{r} "), format!("{r}a")] {
            let text = format!("<p>{}", unit.repeat(64));
            let a = parse(&text);
            let ratio = a.charges.text as f64 / (text.len() - 3) as f64;
            assert!(a.charges.text <= decoded(text.len() - 3), "{unit:?}: {} from {}", a.charges.text, text.len() - 3);
            let value = format!("<div id=\"{}\">", unit.repeat(64));
            let len = parse(&value).nodes.iter().find_map(|n| match &n.data {
                Data::Element(e) if &*e.name.local == "div" => Some(e.attrs[0].len),
                _ => None,
            });
            assert!(len.is_some_and(|l| l <= decoded(unit.len() * 64)), "{unit:?} in a value: {len:?}");
            if ratio > most {
                (most, worst) = (ratio, unit);
            }
        }
    }
    eprintln!("decoded at most {most:.3} a byte ({worst:?})");
    assert!(most > 1.0, "the references were decoded");
}

/// The CDATA question is answered after the text held before it: here a
/// reconstruction makes `b` the current node, so `<![CDATA[` starts a
/// bogus comment, as RcDom's tree has it, not CDATA text.
#[test]
fn the_cdata_question_sees_the_text_before_it() {
    let text = "<svg><foreignObject><p><b></p>x<![CDATA[y]]>";
    let a = parse_with(text, true, || PIECE);
    assert_eq!(dump(&a, true), dump_dom(&oracle(text, Feed::Whole).dom.document));
    assert!(dump(&a, true).iter().any(|l| l.contains("[CDATA[y]]")), "{:#?}", dump(&a, true));
}

/// Real pages (DESIGN §7.2, Shady #189 round 2: the attribute cap's
/// refusals measured before wiring): every `.html` under `HTML_PAGES`, by
/// its first directory, with what the parse made, why it refused, its peak
/// against [`reserve`] and its time (a debug build: times are relative).
/// `HTML_PAGES=DIR cargo test -p synaps-desktop -- --ignored real_pages`.
#[test]
#[ignore = "measures a directory of pages (HTML_PAGES)"]
fn real_pages() {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    crate::heap::mine();
    let root = PathBuf::from(std::env::var("HTML_PAGES").expect("HTML_PAGES: a directory of pages"));
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        let mut es: Vec<_> = std::fs::read_dir(d).expect("a directory").map(|e| e.expect("an entry").path()).collect();
        es.sort();
        for p in es {
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "html" || x == "htm") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk(&root, &mut files);
    #[derive(Default)]
    struct Kind {
        pages: usize,
        bytes: usize,
        trees: usize,
        over: BTreeMap<String, usize>,
        attrs: Vec<usize>,
        nodes: usize,
        depth: usize,
        peak: f64,
        ms: u128,
        lossy: usize,
    }
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    let mut near = Vec::new();
    let mut refused = Vec::new();
    for f in &files {
        let kind = f.strip_prefix(&root).ok().and_then(|p| p.iter().next()).map_or("-".into(), |c| c.to_string_lossy().into_owned());
        let bytes = std::fs::read(f).expect("read");
        let k = kinds.entry(kind).or_default();
        k.pages += 1;
        k.bytes = k.bytes.max(bytes.len());
        let text = match String::from_utf8(bytes) {
            Ok(t) => t,
            Err(e) => {
                k.lossy += 1;
                String::from_utf8_lossy(e.as_bytes()).into_owned()
            }
        };
        let t0 = std::time::Instant::now();
        let (a, held) = crate::heap::rise_strict(|| parse(&text));
        k.ms = k.ms.max(t0.elapsed().as_millis());
        if text.len() <= RENDER_MAX {
            k.peak = k.peak.max(held as f64 / reserve(text.len()) as f64);
            assert!(held >= 0 && held as usize <= reserve(text.len()), "{}: {held} B held", f.display());
        }
        k.attrs.push(a.charges.attrs);
        if a.charges.attrs > HTML_ATTRS_MAX / 2 {
            near.push(format!("{}: {} B charged, {:?}", f.display(), a.charges.attrs, a.over()));
        }
        match a.over() {
            None => {
                k.trees += 1;
                k.nodes = k.nodes.max(a.charges.nodes);
                k.depth = k.depth.max(a.live().depth);
            }
            Some(o) => {
                let name = format!("{o:?}");
                *k.over.entry(name.split('(').next().unwrap_or(&name).to_string()).or_default() += 1;
                // What RcDom makes of it, uncapped: whether only this cap
                // refused it.
                if text.len() <= RENDER_MAX {
                    let all = oracle(&text, Feed::Pieces(PIECE)).charges;
                    refused.push(format!(
                        "{}: {} B, {o:?}; uncapped {} nodes, {} B attributes charged",
                        f.display(),
                        text.len(),
                        all.nodes,
                        all.attrs
                    ));
                }
            }
        }
    }
    eprintln!(
        "| Pages | n | largest | trees | refused | attrs charged, p50 / p99 / max | nodes max | depth max | peak / reserve | ms max | not UTF-8 |"
    );
    eprintln!("|---|---|---|---|---|---|---|---|---|---|---|");
    for (name, k) in &mut kinds {
        k.attrs.sort();
        let at = |q: f64| k.attrs[((k.attrs.len() - 1) as f64 * q) as usize];
        eprintln!(
            "| {name} | {} | {} KiB | {} | {:?} | {} / {} / {} | {} | {} | {:.0}% | {} | {} |",
            k.pages,
            k.bytes >> 10,
            k.trees,
            k.over,
            at(0.5),
            at(0.99),
            at(1.0),
            k.nodes,
            k.depth,
            k.peak * 100.,
            k.ms,
            k.lossy
        );
    }
    eprintln!("charged over half the attribute cap ({} B): {near:#?}", HTML_ATTRS_MAX / 2);
    eprintln!("refused: {refused:#?}");
}
