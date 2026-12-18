//! The HTML reader's counting tree (file-viewer DESIGN §7.2, option A):
//! html5ever 0.27's own tokenizer and tree builder, configured as
//! `parse_document(_, ParseOpts::default())` is (the kit's), building into
//! the desk's [`Arena`] behind a per-token [`Gate`]. No recursion; every
//! cap is checked as the tree is built, and over one the arena is
//! poisoned ([`Over`]) and the source shows as Source.
//!
//! - **The arena** answers html5ever as RcDom does (markup5ever_rcdom
//!   0.3.0), with ids for handles, never reused. Where RcDom panics, it
//!   answers inertly and poisons. It keeps every attribute's name and
//!   value length, the values the converter reads, and text.
//! - **Three kinds of count:** [`Charges`], cumulative (every node and
//!   attribute made, every text append kept); the [`Live`] tree, measured once at the end; and
//!   per-node height bounds, only growing, checked on every append and move
//!   against [`HTML_DEPTH_MAX`].
//! - **The gate** forwards a token to the builder only while the arena is
//!   unpoisoned. Characters it holds and forwards as one run, before the
//!   next other token (and before the tokenizer's CDATA question), so the
//!   builder's pending table text is an entry a run (one run, leaving a
//!   column group, two), not a line; over [`HTML_RUNS_MAX`] runs since its
//!   last tag or comment, it poisons.
//!   Before a start tag it refuses one of more than [`HTML_TAG_ATTRS_MAX`]
//!   attributes, and debits the attribute comparisons a formatting tag
//!   costs ([`HTML_CMP_MAX`]). The feed ([`parse`]) refuses a NUL, unread
//!   (binary, as the desk reads text), and checks the tokenizer's held tag
//!   between pieces ([`PENDING_MAX`], [`PENDING_WORK_MAX`]); an error
//!   notification never resets them.
//! - **Memory:** [`reserve`], what a parse may hold, is at most
//!   [`HTML_TREE_MAX`] for any source it reads.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts, TokenizerResult};
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, Tracer, TreeBuilder, TreeBuilderOpts, TreeSink};
use html5ever::{Attribute, ExpandedName, LocalName, QualName, local_name, namespace_url, ns};

use crate::md_prepass::RENDER_MAX;

/// The most nodes made (charged: detached ones and template contents too).
pub const HTML_NODES_MAX: usize = 16_384;

/// The most levels (the document at 0): a high-water bound, checked on
/// every append, move and reparent.
pub const HTML_DEPTH_MAX: usize = 128;

/// The most attribute bytes charged: names, values and [`ATTR_COST`] each,
/// a formatting element's twice (its active-formatting copy), merges too.
pub const HTML_ATTRS_MAX: usize = 2 << 20;

/// The most attributes a start tag forwarded to the builder may have.
pub const HTML_TAG_ATTRS_MAX: usize = 256;

/// The most attribute-comparison work debited before formatting tags
/// (DESIGN §7.2 *Work*), set by the timing gate (`scripts/html-survival.py`).
pub const HTML_CMP_MAX: u64 = 1 << 28;

/// The most runs of text the gate forwards since it last forwarded a tag
/// or comment: a bound on the builder's pending table text, ≤ one entry
/// more than its runs (a tag or comment flushes it; an error, a NUL
/// character or a doctype ends a run without flushing it). The one more:
/// a run that ends a column group is split, its first non-whitespace
/// segment and the rest two entries sharing its buffer (html5ever's
/// `InColumnGroup`); once in table text a run is not split again.
pub const HTML_RUNS_MAX: usize = 16_384;

/// The most nodes an arena makes, its poisoned token's tail included
/// (DESIGN §7.2): ≤ 2·[`HTML_NODES_MAX`] + 32 + c.
pub const NODES_ENVELOPE: usize = 2 * HTML_NODES_MAX + 64;

/// The tree phase's admission ceiling, inside the window's work budget
/// (Shady, #189 implementation round 2): [`reserve`] at [`RENDER_MAX`].
pub const HTML_TREE_MAX: usize = 48 << 20;

/// Fed a piece of this many bytes at a time (at a character boundary).
pub const PIECE: usize = 4 << 10;

/// The most bytes that may start an attribute (whitespace, `/`, `"`, `'`)
/// fed since the tokenizer last completed a token: a bound on the
/// attributes of a tag it holds.
pub const PENDING_MAX: usize = 8 << 10;

/// The most those bytes times the bytes fed since: a bound on the
/// tokenizer's work de-duplicating a held tag's attributes.
pub const PENDING_WORK_MAX: usize = 1 << 31;

/// An attribute's charge beyond its name and value bytes: its records.
pub const ATTR_COST: usize = 64;

/// Comparisons std's stable sort makes per n·⌈log₂(n + 1)⌉ (n ≤
/// [`HTML_TAG_ATTRS_MAX`]): a calibration, not a proof. The most measured
/// at toolchain 1.100.0 on html5ever's `Attribute`, doubled
/// (`html_tree_tests::the_sort_constant_covers_what_std_compares`); a
/// toolchain upgrade measures it again.
pub const SORT_K: u64 = 4;

/// No node.
pub(crate) const NONE: u32 = u32::MAX;

/// The cap a source is over: why it shows as Source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// Over [`RENDER_MAX`] bytes, unread.
    Large(usize),
    Nodes,
    Depth,
    Attrs,
    /// A start tag of this many attributes.
    TagAttrs(usize),
    Cmp,
    /// A tag held this many attribute starts, or their work.
    Pending(usize),
    /// This many runs of text since the last tag or comment.
    Runs(usize),
    /// A NUL byte: binary, unread (the desk draws no text with one).
    Nul,
    /// A call RcDom would panic on (no panic here: inert, then this).
    Broken,
}

/// What the arena was charged, cumulatively.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Charges {
    /// Nodes made, template contents and detached ones included.
    pub nodes: usize,
    /// Attribute bytes ([`HTML_ATTRS_MAX`]).
    pub attrs: usize,
    /// Text kept, bytes (none once poisoned, none refused).
    pub text: usize,
    /// Parse errors the builder reported.
    pub errors: usize,
}

/// The tree reachable from the document, measured at the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Live {
    /// Nodes, the document not counted.
    pub nodes: usize,
    /// The deepest node's level (the document at 0).
    pub depth: usize,
    pub attrs: usize,
}

#[derive(Debug)]
pub(crate) enum Data {
    Document,
    /// Its name, public and system ids (kept only when keeping all).
    #[cfg_attr(not(test), expect(dead_code, reason = "the differential gate's dump reads it, as RcDom's"))]
    Doctype([StrTendril; 3]),
    Text(StrTendril),
    #[cfg_attr(not(test), expect(dead_code, reason = "the differential gate's dump reads it, as RcDom's"))]
    Comment(StrTendril),
    #[cfg_attr(not(test), expect(dead_code, reason = "the differential gate's dump reads it, as RcDom's"))]
    Pi(StrTendril, StrTendril),
    Element(Box<Elem>),
}

#[derive(Debug)]
pub(crate) struct Elem {
    pub(crate) name: QualName,
    pub(crate) attrs: Vec<Attr>,
    /// Its template contents, or [`NONE`].
    pub(crate) contents: u32,
    pub(crate) axml: bool,
    /// A merge target's names (`html`, `body`), made at its first merge.
    names: Option<HashSet<QualName>>,
}

/// An attribute: its name and value length always, its value if the
/// converter reads it (or when keeping all).
#[derive(Debug)]
pub(crate) struct Attr {
    pub(crate) name: QualName,
    #[cfg_attr(not(test), expect(dead_code, reason = "the differential gate's projection reads it"))]
    pub(crate) len: usize,
    pub(crate) value: Option<StrTendril>,
}

#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) data: Data,
    pub(crate) parent: u32,
    pub(crate) first: u32,
    pub(crate) last: u32,
    pub(crate) prev: u32,
    pub(crate) next: u32,
    /// Template contents → their template: what depth walks up when there
    /// is no parent (contents are parentless, as in RcDom).
    owner: u32,
    /// A bound on its subtree's height, only growing.
    pub(crate) height: u32,
}

/// The counting tree: a bounded arena, ids for handles.
pub struct Arena {
    pub(crate) nodes: Vec<Node>,
    pub charges: Charges,
    /// Comparison work debited by the gate ([`HTML_CMP_MAX`]).
    pub cmp: u64,
    over: Cell<Option<Over>>,
    /// Keep every value (the differential's oracle side), not only the
    /// converter's.
    keep_all: bool,
    /// The inert answer to a template query on a non-template.
    void: u32,
    empty: QualName,
    pub quirks: QuirksMode,
    /// The most runs of text the gate forwarded between two tags or
    /// comments ([`HTML_RUNS_MAX`]).
    pub runs: usize,
    /// Tests: text appends made (a run of table text is one).
    #[cfg(test)]
    pub(crate) appends: usize,
    /// Tests: after every call, each height bound is checked against the
    /// live heights, and the depth cap against the live depth.
    #[cfg(test)]
    pub(crate) checked: Option<Vec<String>>,
}

/// Formatting elements: their start tags clone and sort attributes.
fn formatting(name: &LocalName) -> bool {
    matches!(
        *name,
        local_name!("a")
            | local_name!("b")
            | local_name!("big")
            | local_name!("code")
            | local_name!("em")
            | local_name!("font")
            | local_name!("i")
            | local_name!("nobr")
            | local_name!("s")
            | local_name!("small")
            | local_name!("strike")
            | local_name!("strong")
            | local_name!("tt")
            | local_name!("u")
    )
}

/// The values the converter reads.
fn kept(element: &QualName, attr: &QualName) -> bool {
    matches!(attr.local, local_name!("href") | local_name!("src") | local_name!("alt") | local_name!("start") | local_name!("align"))
        || (attr.local == local_name!("class") && element.local == local_name!("code"))
}

/// An attribute's charge.
fn charge(a: &Attribute) -> usize {
    ATTR_COST + a.name.local.len() + a.value.len()
}

impl Arena {
    pub(crate) fn new(keep_all: bool) -> Self {
        let mut a = Arena {
            // The envelope at once: no growth, so no copy (DESIGN §7.2).
            nodes: Vec::with_capacity(NODES_ENVELOPE),
            charges: Charges::default(),
            cmp: 0,
            over: Cell::new(None),
            keep_all,
            void: NONE,
            empty: QualName::new(None, ns!(), LocalName::from("")),
            quirks: QuirksMode::NoQuirks,
            runs: 0,
            #[cfg(test)]
            appends: 0,
            #[cfg(test)]
            checked: None,
        };
        a.push(Data::Document);
        a
    }

    /// The cap it is over, if any.
    pub fn over(&self) -> Option<Over> {
        self.over.get()
    }

    pub(crate) fn poison(&self, o: Over) {
        if self.over.get().is_none() {
            self.over.set(Some(o));
        }
    }

    fn push(&mut self, data: Data) -> u32 {
        let Ok(id) = u32::try_from(self.nodes.len()) else {
            self.poison(Over::Nodes);
            return 0;
        };
        self.nodes.push(Node { data, parent: NONE, first: NONE, last: NONE, prev: NONE, next: NONE, owner: NONE, height: 0 });
        id
    }

    /// A node made and charged.
    fn make(&mut self, data: Data) -> u32 {
        self.charges.nodes += 1;
        if self.charges.nodes > HTML_NODES_MAX {
            self.poison(Over::Nodes);
        }
        self.push(data)
    }

    fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.get(id as usize)
    }

    pub(crate) fn element(&self, id: u32) -> Option<&Elem> {
        match self.node(id).map(|n| &n.data) {
            Some(Data::Element(e)) => Some(e),
            _ => None,
        }
    }

    fn valid(&self, id: u32) -> bool {
        let ok = (id as usize) < self.nodes.len();
        if !ok {
            self.poison(Over::Broken);
        }
        ok
    }

    fn charge_attrs(&mut self, bytes: usize) {
        self.charges.attrs = self.charges.attrs.saturating_add(bytes);
        if self.charges.attrs > HTML_ATTRS_MAX {
            self.poison(Over::Attrs);
        }
    }

    /// What's above `id`, walked up its parents (its owner where it has
    /// none): its level from its root, or none if `child` is among them
    /// (a cycle) or the walk passes the cap.
    fn depth_of(&self, id: u32, child: u32) -> Result<usize, Over> {
        let (mut at, mut d) = (id, 0usize);
        loop {
            if at == child {
                return Err(Over::Broken);
            }
            let n = &self.nodes[at as usize];
            let up = if n.parent != NONE { n.parent } else { n.owner };
            if up == NONE {
                return Ok(d);
            }
            d += 1;
            // Defensive: no link passes the cap ([`Arena::admit`]), so no
            // walk reaches this; its exact bound is moot.
            if d > HTML_DEPTH_MAX + 1 {
                return Err(Over::Depth);
            }
            at = up;
        }
    }

    /// `child`'s subtree (height `h`) may go under `parent`: no cycle, and
    /// within the depth cap. Else poisoned, and the link isn't made: no
    /// tree passes the cap, so no walk is longer than it.
    fn admit(&self, parent: u32, child: u32, h: usize) -> bool {
        match self.depth_of(parent, child) {
            Ok(d) if d + 1 + h <= HTML_DEPTH_MAX => true,
            Ok(_) => {
                self.poison(Over::Depth);
                false
            }
            Err(o) => {
                self.poison(o);
                false
            }
        }
    }

    /// Heights above `parent` raised for a child subtree of height `h`.
    fn raise(&mut self, parent: u32, h: usize) {
        let (mut at, mut want) = (parent, h + 1);
        // Defensive, as in `depth_of`: a walk up ends at a root first.
        for _ in 0..HTML_DEPTH_MAX + 2 {
            let n = &mut self.nodes[at as usize];
            let w = u32::try_from(want).unwrap_or(u32::MAX);
            if n.height >= w {
                return;
            }
            n.height = w;
            let up = if n.parent != NONE { n.parent } else { n.owner };
            if up == NONE {
                return;
            }
            at = up;
            want += 1;
        }
    }

    fn unlink(&mut self, c: u32) {
        let Node { parent, prev, next, .. } = self.nodes[c as usize];
        if parent == NONE {
            return;
        }
        if prev != NONE {
            self.nodes[prev as usize].next = next;
        } else {
            self.nodes[parent as usize].first = next;
        }
        if next != NONE {
            self.nodes[next as usize].prev = prev;
        } else {
            self.nodes[parent as usize].last = prev;
        }
        let n = &mut self.nodes[c as usize];
        (n.parent, n.prev, n.next) = (NONE, NONE, NONE);
    }

    /// `c` (parentless) linked under `p`, before `before` (else last).
    fn link(&mut self, p: u32, c: u32, before: u32) {
        let prev = if before == NONE { self.nodes[p as usize].last } else { self.nodes[before as usize].prev };
        {
            let n = &mut self.nodes[c as usize];
            (n.parent, n.prev, n.next) = (p, prev, before);
        }
        if prev != NONE {
            self.nodes[prev as usize].next = c;
        } else {
            self.nodes[p as usize].first = c;
        }
        if before != NONE {
            self.nodes[before as usize].prev = c;
        } else {
            self.nodes[p as usize].last = c;
        }
    }

    /// `c` under `p` before `before`, its depth checked and heights raised.
    fn attach(&mut self, p: u32, c: u32, before: u32) {
        let h = self.nodes[c as usize].height as usize;
        if self.admit(p, c, h) {
            self.link(p, c, before);
            self.raise(p, h);
        }
        #[cfg(test)]
        self.check();
    }

    /// Text under `p`, before `before` (else last): onto the text node
    /// there, else a new one, made only once its link is admitted. Once
    /// poisoned none is kept, no node and no growth: a table text flush is
    /// a loop inside one token (`tree_builder/rules.rs:861–885`), an
    /// append per buffered entry, which the gate can't stop.
    fn append_text(&mut self, p: u32, before: u32, t: StrTendril) {
        #[cfg(test)]
        {
            self.appends += 1;
        }
        if self.over().is_some() {
            return;
        }
        let at = if before == NONE { self.nodes[p as usize].last } else { self.nodes[before as usize].prev };
        if self.is_text(at) {
            self.charges.text += t.len();
            self.push_text(at, &t);
            return;
        }
        if self.admit(p, NONE, 0) {
            self.charges.text += t.len();
            let c = self.make(Data::Text(t));
            self.link(p, c, before);
            self.raise(p, 0);
        }
        #[cfg(test)]
        self.check();
    }

    fn is_text(&self, id: u32) -> bool {
        id != NONE && matches!(self.nodes[id as usize].data, Data::Text(_))
    }

    fn push_text(&mut self, id: u32, t: &StrTendril) {
        if let Data::Text(s) = &mut self.nodes[id as usize].data {
            s.push_tendril(t);
        }
    }

    /// Whether `a` comes before `b` among one parent's children.
    fn before(&self, a: u32, b: u32) -> bool {
        let mut at = self.nodes[a as usize].next;
        while at != NONE {
            if at == b {
                return true;
            }
            at = self.nodes[at as usize].next;
        }
        false
    }

    /// The inert answer: a detached document node, made once, uncharged.
    fn void(&mut self) -> u32 {
        if self.void == NONE {
            self.void = self.push(Data::Document);
        }
        self.void
    }

    /// Children of `id`, in order, then its template contents (defensive:
    /// no more than there are nodes, as links make no cycle).
    pub(crate) fn children(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        let mut at = self.nodes[id as usize].first;
        let contents = self.element(id).map_or(NONE, |e| e.contents);
        std::iter::from_fn(move || {
            if at == NONE {
                return None;
            }
            let c = at;
            at = self.nodes[c as usize].next;
            Some(c)
        })
        .chain((contents != NONE).then_some(contents))
        .take(self.nodes.len())
    }

    /// The tree reachable from the document, walked once.
    pub fn live(&self) -> Live {
        let mut l = Live::default();
        let mut stack = vec![(0u32, 0usize)];
        while let Some((id, d)) = stack.pop() {
            // Defensive: links make no cycle, so no node is met twice.
            if l.nodes > self.nodes.len() {
                break;
            }
            l.nodes += 1;
            l.depth = l.depth.max(d);
            l.attrs += self.element(id).map_or(0, |e| e.attrs.len());
            stack.extend(self.children(id).map(|c| (c, d + 1)));
        }
        l.nodes -= 1;
        l
    }

    /// Tests: each height bound ≥ the live height, and poisoned once the
    /// live depth passes the cap.
    #[cfg(test)]
    fn check(&mut self) {
        // A few violations say it (and keep a broken bound from filling
        // the heap with one per node per call).
        let Some(mut bad) = self.checked.take() else { return };
        if bad.len() >= 8 {
            self.checked = Some(bad);
            return;
        }
        // Live heights, children before parents (ids aren't ordered).
        let n = self.nodes.len();
        let mut height = vec![0usize; n];
        let mut order = Vec::with_capacity(n);
        let mut stack: Vec<u32> =
            (0..n as u32).filter(|&i| self.nodes[i as usize].parent == NONE && self.nodes[i as usize].owner == NONE).collect();
        while let Some(id) = stack.pop() {
            if order.len() > 2 * n {
                bad.push("a node met twice: a cycle".into());
                self.checked = Some(bad);
                return;
            }
            order.push(id);
            stack.extend(self.children(id));
        }
        for &id in order.iter().rev() {
            height[id as usize] = self.children(id).map(|c| height[c as usize] + 1).max().unwrap_or(0);
        }
        for &id in &order {
            if (self.nodes[id as usize].height as usize) < height[id as usize] {
                bad.push(format!("node {id}: bound {} < live {}", self.nodes[id as usize].height, height[id as usize]));
            }
        }
        if height[0] > HTML_DEPTH_MAX && self.over().is_none() {
            bad.push(format!("live depth {} unpoisoned", height[0]));
        }
        self.checked = Some(bad);
    }
}

impl TreeSink for Arena {
    type Handle = u32;
    type Output = Self;

    fn finish(self) -> Self {
        self
    }

    fn parse_error(&mut self, _msg: Cow<'static, str>) {
        self.charges.errors += 1;
    }

    fn get_document(&mut self) -> u32 {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a u32) -> ExpandedName<'a> {
        match self.element(*target) {
            Some(e) => e.name.expanded(),
            None => {
                self.poison(Over::Broken);
                self.empty.expanded()
            }
        }
    }

    fn create_element(&mut self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> u32 {
        let twice = if name.ns == ns!(html) && formatting(&name.local) { 2 } else { 1 };
        let bytes = attrs.iter().map(charge).fold(0usize, usize::saturating_add);
        self.charge_attrs(bytes.saturating_mul(twice));
        let keep_all = self.keep_all;
        let attrs = attrs
            .into_iter()
            .map(|a| {
                let keep = keep_all || kept(&name, &a.name);
                Attr { len: a.value.len(), value: keep.then_some(a.value), name: a.name }
            })
            .collect();
        let contents = if flags.template { self.make(Data::Document) } else { NONE };
        let id = self.make(Data::Element(Box::new(Elem {
            name,
            attrs,
            contents,
            axml: flags.mathml_annotation_xml_integration_point,
            names: None,
        })));
        if contents != NONE {
            self.nodes[contents as usize].owner = id;
            self.nodes[id as usize].height = 1;
        }
        id
    }

    fn create_comment(&mut self, text: StrTendril) -> u32 {
        let t = if self.keep_all { text } else { StrTendril::new() };
        self.make(Data::Comment(t))
    }

    fn create_pi(&mut self, target: StrTendril, data: StrTendril) -> u32 {
        let d = if self.keep_all { Data::Pi(target, data) } else { Data::Pi(StrTendril::new(), StrTendril::new()) };
        self.make(d)
    }

    fn append(&mut self, parent: &u32, child: NodeOrText<u32>) {
        let p = *parent;
        if !self.valid(p) {
            return;
        }
        match child {
            NodeOrText::AppendText(t) => self.append_text(p, NONE, t),
            NodeOrText::AppendNode(c) => {
                if !self.valid(c) {
                    return;
                }
                // RcDom asserts the child has no parent.
                if self.nodes[c as usize].parent != NONE {
                    self.poison(Over::Broken);
                    return;
                }
                self.attach(p, c, NONE);
            }
        }
    }

    fn append_based_on_parent_node(&mut self, element: &u32, prev_element: &u32, child: NodeOrText<u32>) {
        if !self.valid(*element) {
            return;
        }
        if self.nodes[*element as usize].parent != NONE {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&mut self, name: StrTendril, public_id: StrTendril, system_id: StrTendril) {
        let ids = if self.keep_all { [name, public_id, system_id] } else { Default::default() };
        let c = self.make(Data::Doctype(ids));
        self.attach(0, c, NONE);
    }

    fn get_template_contents(&mut self, target: &u32) -> u32 {
        match self.element(*target).map(|e| e.contents) {
            Some(c) if c != NONE => c,
            _ => {
                self.poison(Over::Broken);
                self.void()
            }
        }
    }

    fn same_node(&self, x: &u32, y: &u32) -> bool {
        x == y
    }

    fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.quirks = mode;
    }

    fn append_before_sibling(&mut self, sibling: &u32, new_node: NodeOrText<u32>) {
        let s = *sibling;
        if !self.valid(s) {
            return;
        }
        let p = self.nodes[s as usize].parent;
        if p == NONE {
            // RcDom expects a parent.
            self.poison(Over::Broken);
            return;
        }
        match new_node {
            NodeOrText::AppendText(t) => self.append_text(p, s, t),
            NodeOrText::AppendNode(c) => {
                if !self.valid(c) || c == s {
                    return;
                }
                // RcDom finds the sibling's index, then removes the child
                // and inserts it there: a child before it in the same
                // parent lands after it.
                let after = self.nodes[c as usize].parent == p && self.before(c, s);
                self.unlink(c);
                let at = if after { self.nodes[s as usize].next } else { s };
                self.attach(p, c, at);
            }
        }
    }

    fn add_attrs_if_missing(&mut self, target: &u32, attrs: Vec<Attribute>) {
        let keep_all = self.keep_all;
        let Some(Node { data: Data::Element(e), .. }) = self.nodes.get_mut(*target as usize) else {
            self.poison(Over::Broken);
            return;
        };
        let names = e.names.get_or_insert_with(|| e.attrs.iter().map(|a| a.name.clone()).collect());
        let added: Vec<Attribute> = attrs.into_iter().filter(|a| !names.contains(&a.name)).collect();
        names.extend(added.iter().map(|a| a.name.clone()));
        let bytes = added.iter().map(charge).fold(0usize, usize::saturating_add);
        for a in added {
            let keep = keep_all || kept(&e.name, &a.name);
            e.attrs.push(Attr { len: a.value.len(), value: keep.then_some(a.value), name: a.name });
        }
        self.charge_attrs(bytes);
    }

    fn remove_from_parent(&mut self, target: &u32) {
        if self.valid(*target) {
            self.unlink(*target);
        }
    }

    fn reparent_children(&mut self, node: &u32, new_parent: &u32) {
        let (n, p) = (*node, *new_parent);
        if !self.valid(n) || !self.valid(p) || self.nodes[n as usize].first == NONE {
            return;
        }
        let h = self
            .children(n)
            .filter(|&c| self.nodes[c as usize].parent == n)
            .map(|c| self.nodes[c as usize].height as usize)
            .max()
            .unwrap_or(0);
        // A walk up from the new parent through the node is a cycle (RcDom
        // panics on the node itself: its children borrowed twice).
        if !self.admit(p, n, h) {
            return;
        }
        let mut at = self.nodes[n as usize].first;
        while at != NONE {
            let next = self.nodes[at as usize].next;
            self.unlink(at);
            self.link(p, at, NONE);
            at = next;
        }
        self.raise(p, h);
        #[cfg(test)]
        self.check();
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &u32) -> bool {
        match self.element(*handle) {
            Some(e) => e.axml,
            None => {
                self.poison(Over::Broken);
                false
            }
        }
    }
}

/// The tokenizer's sink: the tree builder behind a per-token gate. The
/// builder is in a cell: the tokenizer's CDATA question (`&self`) forwards
/// the run held first.
pub struct Gate {
    tb: RefCell<TreeBuilder<u32, Arena>>,
    /// A lexical token completed (not an error notification) since this
    /// was last cleared.
    made: bool,
    /// Characters held since the last other token, with the first's line:
    /// forwarded as one token, a run.
    run: RefCell<Option<(StrTendril, u64)>>,
    /// Runs forwarded since the last tag or comment, and the most.
    runs: Cell<usize>,
    most: Cell<usize>,
}

/// ⌈log₂(n + 1)⌉: n's bit length.
fn log(n: u64) -> u64 {
    u64::from(u64::BITS - n.leading_zeros())
}

/// The comparison work of sorting `n` attributes whose longest name is `m`
/// bytes.
pub(crate) fn sort_cost(n: usize, m: usize) -> u64 {
    let n = n as u64;
    SORT_K.saturating_mul(n).saturating_mul(log(n)).saturating_add(1).saturating_mul((m as u64).saturating_add(1))
}

/// Same-name elements the builder lists, each costing its comparison with
/// the tag.
struct Same<'a> {
    arena: &'a Arena,
    name: &'a LocalName,
    tag: u64,
    n: u64,
    bytes: u64,
    cost: Cell<u64>,
}

impl Tracer for Same<'_> {
    type Handle = u32;

    fn trace_handle(&self, node: &u32) {
        let Some(e) = self.arena.element(*node) else { return };
        if e.name.ns != ns!(html) || e.name.local != *self.name {
            return;
        }
        let m = e.attrs.iter().map(|a| a.name.local.len()).max().unwrap_or(0);
        let one = self
            .tag
            .saturating_add(sort_cost(e.attrs.len(), m))
            .saturating_add(self.n)
            .saturating_add(e.attrs.len() as u64)
            .saturating_add(self.bytes);
        self.cost.set(self.cost.get().saturating_add(one));
    }
}

impl Gate {
    pub(crate) fn new(arena: Arena, opts: TreeBuilderOpts) -> Self {
        Gate {
            tb: RefCell::new(TreeBuilder::new(arena, opts)),
            made: false,
            run: RefCell::new(None),
            runs: Cell::new(0),
            most: Cell::new(0),
        }
    }

    pub(crate) fn arena(&mut self) -> &mut Arena {
        &mut self.tb.get_mut().sink
    }

    /// The arena built, with the most runs it was fed between tags.
    pub(crate) fn into_arena(self) -> Arena {
        let mut a = self.tb.into_inner().sink;
        a.runs = self.most.get();
        a
    }

    /// Characters, held: onto the run (its buffer extended in place when
    /// they follow it in the same piece, else copied, doubling), or a run
    /// begun.
    fn hold(&mut self, t: StrTendril, line: u64) {
        match self.run.get_mut() {
            Some((held, _)) => held.push_tendril(&t),
            run => *run = Some((t, line)),
        }
    }

    /// The run held, forwarded as one character token, unless it is past
    /// [`HTML_RUNS_MAX`] since the last tag or comment (poisoned instead).
    /// Characters change no tokenizer state (only tags do), so the
    /// builder's answer is `Continue`.
    fn flush(&self) {
        let Some((text, line)) = self.run.borrow_mut().take() else { return };
        let mut tb = self.tb.borrow_mut();
        let runs = self.runs.get() + 1;
        self.runs.set(runs);
        self.most.set(self.most.get().max(runs));
        if runs > HTML_RUNS_MAX {
            tb.sink.poison(Over::Runs(runs));
            return;
        }
        let _ = tb.process_token(Token::CharacterTokens(text), line);
    }

    /// The comparisons formatting tag `t` may cost, debited before it is
    /// forwarded: false (poisoned) if over [`HTML_CMP_MAX`].
    fn debit(&mut self, t: &Tag) -> bool {
        let tb = self.tb.get_mut();
        let arena = &tb.sink;
        // The listing, before it is made: the document, open elements,
        // active formatting entries (markers too) and three more.
        let mut cmp = arena.cmp.saturating_add(4 + 3 * arena.charges.nodes as u64);
        if cmp <= HTML_CMP_MAX {
            let m = t.attrs.iter().map(|a| a.name.local.len()).max().unwrap_or(0);
            let bytes = t.attrs.iter().map(|a| (a.name.local.len() + a.value.len()) as u64).sum();
            let same = Same { arena, name: &t.name, tag: sort_cost(t.attrs.len(), m), n: t.attrs.len() as u64, bytes, cost: Cell::new(0) };
            tb.trace_handles(&same);
            cmp = cmp.saturating_add(same.cost.get());
        }
        let arena = &mut tb.sink;
        arena.cmp = cmp;
        if cmp > HTML_CMP_MAX {
            arena.poison(Over::Cmp);
            return false;
        }
        true
    }
}

impl TokenSink for Gate {
    type Handle = u32;

    fn process_token(&mut self, token: Token, line_number: u64) -> TokenSinkResult<u32> {
        if self.arena().over().is_some() {
            return TokenSinkResult::Continue;
        }
        if !matches!(token, Token::ParseError(_)) {
            self.made = true;
        }
        // Characters wait for the next other token: every token, an error
        // too, reaches the builder in the order it was made.
        let token = match token {
            Token::CharacterTokens(t) => {
                self.hold(t, line_number);
                return TokenSinkResult::Continue;
            }
            t => t,
        };
        self.flush();
        if self.arena().over().is_some() {
            return TokenSinkResult::Continue;
        }
        if matches!(token, Token::TagToken(_) | Token::CommentToken(_)) {
            self.runs.set(0);
        }
        if let Token::TagToken(t) = &token
            && t.kind == TagKind::StartTag
        {
            if t.attrs.len() > HTML_TAG_ATTRS_MAX {
                self.arena().poison(Over::TagAttrs(t.attrs.len()));
                return TokenSinkResult::Continue;
            }
            if formatting(&t.name) && !self.debit(t) {
                return TokenSinkResult::Continue;
            }
        }
        self.tb.get_mut().process_token(token, line_number)
    }

    /// The builder's end pops its open elements, each a `pop` the arena
    /// ignores (as RcDom does): forwarded while unpoisoned all the same,
    /// so no other sink's end is ever skipped (no test can tell). The run
    /// is gone by now: the tokenizer's end sends its EOF token first.
    fn end(&mut self) {
        let tb = self.tb.get_mut();
        if tb.sink.over().is_none() {
            tb.end();
        }
    }

    /// The run held first: characters may make or pop elements (a
    /// reconstruction, implied elements), and the answer is the builder's
    /// after them.
    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.flush();
        self.tb.borrow().adjusted_current_node_present_but_not_in_html_namespace()
    }
}

/// The kit's options: `ParseOpts::default()`'s.
pub(crate) fn opts() -> (TokenizerOpts, TreeBuilderOpts) {
    (TokenizerOpts::default(), TreeBuilderOpts::default())
}

/// Bytes that may start an attribute.
fn starts(piece: &str) -> usize {
    piece.bytes().filter(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'"' | b'\'')).count()
}

/// The end of the piece of `text` from `at` of about `n` bytes (at least
/// one character).
pub(crate) fn piece_end(text: &str, at: usize, n: usize) -> usize {
    let mut end = (at + n.max(1)).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    end
}

/// `text` built into an arena, fed in pieces of the sizes `piece` gives
/// ([`PIECE`] in the desk), stopping at a poison. `keep_all`: every value
/// kept (the differential's).
pub(crate) fn parse_with(text: &str, keep_all: bool, piece: impl FnMut() -> usize) -> Arena {
    parse_into(Arena::new(keep_all), text, piece)
}

/// `text` built into `arena` (fresh), fed as [`parse_with`] feeds it.
pub(crate) fn parse_into(arena: Arena, text: &str, mut piece: impl FnMut() -> usize) -> Arena {
    if text.len() > RENDER_MAX {
        arena.poison(Over::Large(text.len()));
        return arena;
    }
    if text.as_bytes().contains(&0) {
        arena.poison(Over::Nul);
        return arena;
    }
    let (tok_opts, tb_opts) = opts();
    let mut tok = Tokenizer::new(Gate::new(arena, tb_opts), tok_opts);
    let mut queue = BufferQueue::default();
    let (mut pending, mut pending_bytes) = (0usize, 0usize);
    let mut at = 0;
    while at < text.len() {
        let end = piece_end(text, at, piece());
        let p = &text[at..end];
        tok.sink.made = false;
        queue.push_back(StrTendril::from_slice(p));
        while let TokenizerResult::Script(_) = tok.feed(&mut queue) {}
        if tok.sink.arena().over().is_some() {
            return tok.sink.into_arena();
        }
        // A tag held across pieces: what may start its attributes, since
        // a completed token (an error notification completes nothing).
        if tok.sink.made {
            (pending, pending_bytes) = (0, 0);
        }
        pending += starts(p);
        pending_bytes += p.len();
        if pending > PENDING_MAX || pending.saturating_mul(pending_bytes) > PENDING_WORK_MAX {
            tok.sink.arena().poison(Over::Pending(pending));
            return tok.sink.into_arena();
        }
        at = end;
    }
    while let TokenizerResult::Script(_) = tok.feed(&mut queue) {}
    tok.end();
    tok.sink.into_arena()
}

/// `text` built into an arena, [`PIECE`] at a time.
pub fn parse(text: &str) -> Arena {
    parse_with(text, false, || PIECE)
}

/// A block's cost beyond its bytes, at most: an allocator's header and
/// rounding (glibc: an 8-byte header, 16-byte granularity, 32 bytes at
/// least; Windows' heaps alike). The witness charges each block so
/// (`heap::cost`).
pub const ALLOC: usize = 32;

/// A tendril's buffer beyond its bytes: its header (a count and its
/// capacity) and its rounding to that header's size.
const TENDRIL: usize = 32;

/// An interned name's entry (string_cache 0.8.9 `dynamic_set::Entry`: its
/// string's box, hash, count and next), its string a block of its own.
const ATOM: usize = 40;

/// The builder's and tokenizer's own structures, the queue and the atom
/// set's buckets (made at the first name interned).
const BASE: usize = 128 << 10;

/// The decoded bytes of a source of `len` bytes, at most: a NUL refused,
/// only character references grow what they decode to, the most 6 bytes
/// from 5 (`&nGt;`, `&nLt;`; every named and numeric reference is tested).
pub fn decoded(len: usize) -> usize {
    len + len.div_ceil(5)
}

/// The heap [`parse`] may hold for a source of `len` bytes (≤
/// [`RENDER_MAX`]), reserved before it starts (DESIGN §7.2 *Memory*).
/// Each holder at the most it holds at once: a block [`ALLOC`] more, a
/// vector that doubles three times its entries (a block twice what it
/// holds, and its old block while it is copied). c is the attribute
/// records charged, ≤ [`HTML_ATTRS_MAX`] / [`ATTR_COST`].
/// - **Nodes:** the arena's vector, made at [`NODES_ENVELOPE`]; each
///   element boxed, with its attribute vector's block; a text node's
///   buffer's block (no text node is made once poisoned, so ≤
///   [`HTML_NODES_MAX`] + 1).
/// - **Attribute records,** ≤ 3c + 64·[`HTML_TAG_ATTRS_MAX`], at the
///   larger of the arena's and html5ever's: the arena's and the active
///   formatting list's copies (each charged: ≤ c), the poisoned tail's
///   clones (two copies each of the list's, ≤ c/2 of them, and of the
///   adoption agency's 32), and a merge target's vector doubling (two more
///   per merged one, merged ones ≤ c less the list's pairs).
/// - **Merge name sets:** a name per attribute merged or begun with (two
///   targets, ≤ 256 each), in hash tables at most 7/8 full and doubling,
///   the old table with the new: 24/7 entries a name.
/// - **Interned names:** a name of 8 bytes or more that html5ever doesn't
///   know is an entry and a string, two blocks: one per attribute charged
///   (≥ [`ATTR_COST`] + 8 bytes each), held ([`PENDING_MAX`] + [`PIECE`])
///   or element (one per node charged; clones share theirs).
/// - **Value buffers:** a block each, per attribute charged or held.
/// - **The builder:** the active formatting list (an entry per formatting
///   element or marker made: ≤ [`HTML_NODES_MAX`] + 64, the tail's
///   replacing theirs), each with its tag's attribute vector's block; the
///   open elements (≤ the list and 2·[`HTML_DEPTH_MAX`] + 64), an id each.
/// - **The tokenizer's held tag:** ≤ [`PENDING_MAX`] + [`PIECE`]
///   attributes (a piece's overshoot past the check).
/// - **Pending table text:** ≤ [`HTML_RUNS_MAX`] + 1 entries (a run
///   split as a column group ends: its two share a buffer), so ≤ 3·R
///   slots as the vector doubles (its old R and new 2R as the R + 1st is
///   pushed) and a block a run.
/// - **A comparison:** two cloned vectors of ≤ [`HTML_TAG_ATTRS_MAX`]
///   attributes and the sort's scratch.
/// - **The source:** the queue's pieces, a buffer each.
/// - **Decoded bytes,** D = [`decoded`]: each is in its first buffer (a
///   token's, a run's, a value's, an interned name), in at most one copy
///   (a text node's, as text merges into it) and in at most one of the
///   tokenizer's reused buffers (a tag's or an attribute's name, its
///   temporary buffer), so 3·D held, in buffers ≤ twice that, and one
///   buffer's old block while it grows (≤ D): 7·D.
pub fn reserve(len: usize) -> usize {
    let c = HTML_ATTRS_MAX / ATTR_COST;
    let held = PENDING_MAX + PIECE;
    let afe = HTML_NODES_MAX + 64;
    let nodes = NODES_ENVELOPE * size_of::<Node>()
        + ALLOC
        + NODES_ENVELOPE * (size_of::<Elem>() + 2 * ALLOC)
        + (HTML_NODES_MAX + 1) * (TENDRIL + ALLOC);
    let records = (3 * c + 64 * HTML_TAG_ATTRS_MAX) * size_of::<Attr>().max(size_of::<Attribute>());
    let names = (c + 2 * HTML_TAG_ATTRS_MAX) * (size_of::<QualName>() + 1) * 24 / 7 + 4 * ALLOC;
    let atoms = (HTML_ATTRS_MAX / (ATTR_COST + 8) + held + HTML_NODES_MAX + 1) * (ATOM + 2 * ALLOC);
    let values = (c + held) * (TENDRIL + ALLOC);
    let builder = afe * (3 * (size_of::<Tag>() + 8) + ALLOC) + 3 * (afe + 2 * HTML_DEPTH_MAX + 64) * size_of::<u32>();
    let tag = 3 * held * size_of::<Attribute>();
    let table = HTML_RUNS_MAX * (3 * (size_of::<StrTendril>() + 8) + TENDRIL + ALLOC);
    let compare = 4 * HTML_TAG_ATTRS_MAX * size_of::<Attribute>();
    let source = len + (len / PIECE + 1) * (TENDRIL + ALLOC);
    let text = 7 * decoded(len);
    nodes + records + names + atoms + values + builder + tag + table + compare + source + text + BASE
}

/// `synaps-desktop --html-survival [--piece N] FILE`: `FILE` built into
/// the counting tree in this build (`panic = "abort"`), fed `N` bytes a
/// piece (else [`PIECE`]), then converted to Markdown
/// ([`crate::html_md`]), both on a thread of the smallest stack a parse
/// runs on ([`crate::render_policy::SMALLEST_STACK_KIB`]). Prints `tree
/// NODES depth D attrs A made M runs R charged C ms T md W md_ms U` (W:
/// the Markdown's bytes, or `Long`) or `source OVER made M runs R charged
/// C ms T` (M: the nodes the arena made; R: the most runs between tags; C:
/// the attribute bytes charged) and exits 0; an error is 2; a crash is
/// the process's (`scripts/html-survival.py`).
pub(crate) fn survival_main(args: impl Iterator<Item = String>) -> i32 {
    const USAGE: &str = "usage: synaps-desktop --html-survival [--piece N] FILE";
    let (mut piece, mut file) = (PIECE, None);
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--piece" => match args.next().map(|v| v.parse::<usize>()) {
                Some(Ok(n)) if n > 0 => piece = n,
                _ => {
                    eprintln!("{USAGE}");
                    return 2;
                }
            },
            f if !f.starts_with("--") && args.peek().is_none() => file = Some(std::path::PathBuf::from(f)),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let Some(file) = file else {
        eprintln!("{USAGE}");
        return 2;
    };
    let text = match std::fs::read(&file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => {
            eprintln!("{}: {e}", file.display());
            return 2;
        }
    };
    let work = move || {
        let t = std::time::Instant::now();
        let arena = parse_with(&text, false, || piece);
        let ms = t.elapsed().as_millis();
        let tail = format!("made {} runs {} charged {} ms {ms}", arena.nodes.len(), arena.runs, arena.charges.attrs);
        if let Some(o) = arena.over() {
            return format!("source {o:?} {tail}");
        }
        let l = arena.live();
        let t = std::time::Instant::now();
        let md = match crate::html_md::convert(&arena) {
            Ok(md) => md.len().to_string(),
            Err(e) => format!("{e:?}"),
        };
        format!("tree {} depth {} attrs {} {tail} md {md} md_ms {}", l.nodes, l.depth, l.attrs, t.elapsed().as_millis())
    };
    let stack = crate::render_policy::SMALLEST_STACK_KIB << 10;
    match std::thread::Builder::new().name("html-survival".into()).stack_size(stack).spawn(work).map(|t| t.join()) {
        Ok(Ok(line)) => {
            println!("{line}");
            0
        }
        _ => 2,
    }
}

#[cfg(test)]
#[path = "html_tree_tests.rs"]
pub(crate) mod tests;
