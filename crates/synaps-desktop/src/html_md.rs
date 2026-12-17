//! The HTML reader's converter (file-viewer DESIGN §7.2, option A, slice
//! 2): the counting tree ([`Arena`]) written as GFM, which then takes P0's
//! Markdown path whole (the allowlist, the pre-pass and scratch estimate,
//! the measured tree, the image and link handlers). No recursion: one loop
//! over an explicit stack of frames, a table's captions, rows and cells
//! among them; a code element's or `pre`'s text is gathered by a loop of
//! its own.
//!
//! - **Text** (outside code) opens nothing: whitespace runs a space, none
//!   at a line's ends; C0 controls and DEL dropped; every ASCII punctuation
//!   character after a backslash.
//! - **Emphasis** (`b`/`strong` `**`, `i`/`em` `*`) is written only where
//!   both its runs flank by CommonMark's rules, however the parser classes
//!   their neighbours; its edge whitespace falls outside. Same-kind spans
//!   that nest or touch merge, a strong directly around an em is `***`,
//!   and any other touching runs leave the later span plain.
//! - **Code** (`code`, `kbd`, `samp`, `tt`) is a code span and `pre` a
//!   fence; **links** and **images** keep their destination, escaped;
//!   **blocks** are separated by a blank line, a container's lines carry
//!   its prefix; **tables** are pipe tables.
//! - **Dropped,** with their content: scripts, styles, templates, embeds,
//!   media, SVG, MathML, form controls, the head; comments and doctypes.
//! - **Bounded:** at most [`HTML_MD_MAX`] bytes are written; past that
//!   the file shows as Source ([`Refused::Long`]). Each step's room is
//!   checked before its line grows or a value is copied; what a
//!   conversion holds beyond its arena is at most [`reserve`].

#![cfg_attr(not(test), expect(dead_code, reason = "option A's slice 3 wires the converter (DESIGN §7.2); the survival entry converts"))]

use std::collections::HashMap;

use html5ever::{LocalName, local_name, namespace_url, ns};

use crate::html_tree::{ALLOC, Arena, Data, Elem, HTML_NODES_MAX, NONE, Over};

/// The most Markdown written (bytes). P0's assessment of it reserves 80
/// bytes a byte and 16 KiB (`filemd::assess_scratch`): at this cap 40 MiB
/// and 16 KiB, which the window's 64 MiB work budget takes alone (Shady,
/// #189 implementation round 2, item 3); at `RENDER_MAX` it couldn't.
pub const HTML_MD_MAX: usize = 512 << 10;

/// The highest ordered-list number CommonMark reads (nine digits).
const NUMBER_MAX: u64 = 999_999_999;

/// Why a tree isn't written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The tree is over a cap of its own.
    Over(Over),
    /// Past [`HTML_MD_MAX`].
    Long,
}

/// Past [`HTML_MD_MAX`]: the walk stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Long;

/// The heap a conversion holds beyond its arena, at most. M is
/// [`HTML_MD_MAX`], n the nodes (≤ [`HTML_NODES_MAX`] + 1). A string or
/// vector that doubles holds at most three times the most it has held (a
/// block twice that, and its old block while it is copied); one made to
/// size, what it holds; every block costs [`ALLOC`] more.
/// - **Text:** a step writes only what [`Conv::room`] admitted (the
///   output, the held cells and the lines ≤ M together), but for a few
///   bytes a node (an opener and its closer, a break, a space, a cell's
///   separator: ≤ 4), so the lines hold ≤ L = M + 4·n. Then the output
///   (≤ M, doubling: 3·M), the held cells (made to size: M), the lines
///   (3·L; a line ended, its block ≤ 2·L and its text rendered, made to
///   size, ≤ L) and the most of the values copied, which never overlap:
///   a code span's value (made to size, ≤ M) with the span before it that
///   it joins (≤ L); a `pre`'s text (≤ M); a link's or an image's
///   preprocessed values (≤ M).
/// - **Per node,** the walk's frames (one a node at most: an element's or
///   a table part's start, then its end; doubling) and one stack of ids
///   at a time (a table's captions found, a code's or `pre`'s text
///   gathered; doubling); then the most a node is besides, as no node is
///   two of these: a span (the line's spans and openers, doubling; at
///   once, either the touching pass's two runs, doubling, or the render's
///   cut runs, doubling, their sums and each span's places twice; each
///   span's partner, and the em index while partners are found, a hash
///   table ≤ 7/8 full and doubling), a cell (its text's block, and an
///   entry in its row's texts and models and the alignments, doubling) or
///   a row (an entry in the table's rows, doubling, and its two vectors'
///   blocks).
/// - **The writer:** containers and lists (≤ depth each, doubling, a
///   marker each), and a few dozen blocks at once.
pub fn reserve() -> usize {
    let n = HTML_NODES_MAX + 1;
    let m = HTML_MD_MAX;
    let l = m + 4 * n;
    let text = 3 * m + m + 3 * l + (m + l);
    let frames = 3 * size_of::<Frame>() + 3 * size_of::<u32>();
    let span = 3 * (size_of::<Span>() + size_of::<Opening>())
        + size_of::<usize>()
        + (2 * 3 * size_of::<(u32, usize, usize)>())
            .max(2 * 3 * size_of::<(usize, usize)>() + 2 * size_of::<usize>() + 2 * size_of::<(usize, usize)>())
            .max(2 * 2 * (size_of::<(u32, usize)>() + 1));
    let cell = ALLOC + 3 * (2 * size_of::<String>() + size_of::<&str>());
    let row = 3 * size_of::<Row>() + 2 * ALLOC;
    let depth = crate::html_tree::HTML_DEPTH_MAX + 1;
    let writer = depth * 3 * (size_of::<Container>() + size_of::<List>() + 2 * ALLOC);
    text + n * (frames + span.max(cell).max(row)) + writer + 64 * ALLOC
}

/// `a` written as GFM, at most [`HTML_MD_MAX`] bytes.
pub fn convert(a: &Arena) -> Result<String, Refused> {
    convert_with(a, false).map(|(md, _)| md)
}

/// [`convert`], and (`model`) the blocks it meant, a line each: a block's
/// kind and nesting, a leaf's text as it should read back with its inline
/// kinds (the round-trip gate's side of the comparison).
pub(crate) fn convert_with(a: &Arena, model: bool) -> Result<(String, Vec<String>), Refused> {
    run(&mut Conv::new(a, model))
}

fn run(c: &mut Conv) -> Result<(String, Vec<String>), Refused> {
    if let Some(o) = c.a.over() {
        return Err(Refused::Over(o));
    }
    c.walk().and_then(|()| c.end_leaf()).map_err(|Long| Refused::Long)?;
    #[cfg(test)]
    c.observe();
    Ok((std::mem::take(&mut c.w.out), c.w.model.take().unwrap_or_default()))
}

/// What a conversion did, for the tests: the most walks under way at once,
/// and the most the output, the held cells and the lines came to after a
/// step.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Probe {
    pub walks: usize,
    pub most: usize,
}

/// [`convert`], and its [`Probe`].
#[cfg(test)]
pub(crate) fn probe(a: &Arena) -> (Result<String, Refused>, Probe) {
    let mut c = Conv::new(a, false);
    let out = run(&mut c).map(|(md, _)| md);
    (out, c.probe)
}

// ── what an element is ─────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Dropped with its content.
    Drop,
    /// A paragraph boundary.
    Block,
    Heading(usize),
    Quote,
    List(bool),
    Item,
    Pre,
    Rule,
    Table,
    /// `dt`, `summary`: a bold line.
    Term,
    Strong,
    Em,
    Code,
    Link,
    Image,
    Break,
    /// Its content, as if it weren't there.
    Inline,
}

fn kind(e: &Elem) -> Kind {
    if e.name.ns != ns!(html) {
        return Kind::Drop;
    }
    match e.name.local {
        local_name!("script")
        | local_name!("style")
        | local_name!("template")
        | local_name!("noscript")
        | local_name!("head")
        | local_name!("title")
        | local_name!("iframe")
        | local_name!("frame")
        | local_name!("frameset")
        | local_name!("noframes")
        | local_name!("noembed")
        | local_name!("object")
        | local_name!("embed")
        | local_name!("applet")
        | local_name!("param")
        | local_name!("video")
        | local_name!("audio")
        | local_name!("source")
        | local_name!("track")
        | local_name!("canvas")
        | local_name!("map")
        | local_name!("input")
        | local_name!("select")
        | local_name!("option")
        | local_name!("optgroup")
        | local_name!("datalist")
        | local_name!("textarea") => Kind::Drop,
        local_name!("h1") => Kind::Heading(1),
        local_name!("h2") => Kind::Heading(2),
        local_name!("h3") => Kind::Heading(3),
        local_name!("h4") => Kind::Heading(4),
        local_name!("h5") => Kind::Heading(5),
        local_name!("h6") => Kind::Heading(6),
        local_name!("blockquote") => Kind::Quote,
        local_name!("ul") | local_name!("menu") | local_name!("dir") => Kind::List(false),
        local_name!("ol") => Kind::List(true),
        local_name!("li") => Kind::Item,
        local_name!("pre") | local_name!("listing") | local_name!("xmp") | local_name!("plaintext") => Kind::Pre,
        local_name!("hr") => Kind::Rule,
        local_name!("table") => Kind::Table,
        local_name!("dt") | local_name!("summary") => Kind::Term,
        local_name!("b") | local_name!("strong") => Kind::Strong,
        local_name!("i") | local_name!("em") => Kind::Em,
        local_name!("code") | local_name!("kbd") | local_name!("samp") | local_name!("tt") => Kind::Code,
        local_name!("a") => Kind::Link,
        local_name!("img") => Kind::Image,
        local_name!("br") => Kind::Break,
        local_name!("html")
        | local_name!("body")
        | local_name!("p")
        | local_name!("div")
        | local_name!("address")
        | local_name!("article")
        | local_name!("aside")
        | local_name!("center")
        | local_name!("dd")
        | local_name!("details")
        | local_name!("dialog")
        | local_name!("dl")
        | local_name!("fieldset")
        | local_name!("figcaption")
        | local_name!("figure")
        | local_name!("footer")
        | local_name!("form")
        | local_name!("header")
        | local_name!("hgroup")
        | local_name!("legend")
        | local_name!("main")
        | local_name!("nav")
        | local_name!("section")
        | local_name!("caption")
        | local_name!("thead")
        | local_name!("tbody")
        | local_name!("tfoot")
        | local_name!("tr")
        | local_name!("td")
        | local_name!("th") => Kind::Block,
        _ => Kind::Inline,
    }
}

/// An attribute's kept value.
fn attr<'a>(e: &'a Elem, name: &LocalName) -> Option<&'a str> {
    e.attrs.iter().find(|a| a.name.ns == ns!() && a.name.local == *name).and_then(|a| a.value.as_deref())
}

// ── escaping ───────────────────────────────────────────────────────

/// HTML's whitespace (what a run collapses to a space).
fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// `s` with every ASCII punctuation character after a backslash.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
}

/// A destination after the URL parser's own preprocessing: leading and
/// trailing C0 controls and spaces stripped, tabs and newlines removed.
fn preprocess(v: &str) -> String {
    let v = v.trim_matches(|c: char| c <= ' ');
    let mut out = String::with_capacity(v.len());
    out.extend(v.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')));
    out
}

/// `s`'s bytes escaped ([`escape`]).
fn escaped_len(s: &str) -> usize {
    s.len() + s.bytes().filter(u8::is_ascii_punctuation).count()
}

/// Whether `dest` (preprocessed) can be a destination: no control left,
/// and not a `<…>` P0's allowlist reads as a tag (`<details open>`).
fn writable(dest: &str) -> bool {
    if dest.chars().any(|c| c.is_ascii_control()) {
        return false;
    }
    let mut words = dest.split(' ').filter(|w| !w.is_empty());
    !(dest.contains(' ')
        && words.next().is_some_and(|w| w.eq_ignore_ascii_case("details"))
        && words.next().is_some_and(|w| w.eq_ignore_ascii_case("open"))
        && words.next().is_none())
}

/// The bytes [`write_dest`] writes.
fn dest_len(dest: &str) -> usize {
    escaped_len(dest) + if dest.contains(' ') || dest.is_empty() { 2 } else { 0 }
}

/// `dest` (preprocessed, [`writable`]) as a link's destination: every
/// ASCII punctuation character escaped (so no character reference decodes
/// twice), raw, or `<dest>` with a space, `<>` if empty.
fn write_dest(dest: &str, out: &mut String) {
    if dest.contains(' ') {
        out.push('<');
        escape(dest, out);
        out.push('>');
    } else if dest.is_empty() {
        out.push_str("<>");
    } else {
        escape(dest, out);
    }
}

/// `s` whitespace-collapsed, controls dropped, its ends trimmed.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if space(c) {
            gap = !out.is_empty();
        } else if !c.is_ascii_control() {
            if gap {
                out.push(' ');
                gap = false;
            }
            out.push(c);
        }
    }
    out
}

// ── emphasis ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Emph {
    Strong,
    Em,
}

impl Emph {
    fn run(self) -> &'static str {
        match self {
            Emph::Strong => "**",
            Emph::Em => "*",
        }
    }
}

/// The most passes over a line's touching runs ([`Line::finish`]).
const TOUCH_PASSES: usize = 64;

/// Unwritten: a span's run not in the text.
const NO: u32 = u32::MAX;

#[cfg(test)]
thread_local! {
    /// The most passes that changed a line's touching runs (the tests').
    pub(crate) static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug)]
struct Span {
    kind: Emph,
    /// Where its runs start in the line's text.
    open: u32,
    close: u32,
    /// Written plain: its runs dropped.
    plain: bool,
    /// Merged into this span (one of its kind it touched), or [`NO`].
    into: u32,
    /// Where its closer's placeholder starts in the model.
    model_close: u32,
}

impl Span {
    fn live(&self) -> bool {
        !self.plain && self.into == NO && self.open != NO && self.close != NO
    }

    fn len(&self) -> usize {
        self.kind.run().len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Space,
    Punct,
    Other,
}

/// What a character may be to CommonMark's flanking rules: none (a line's
/// start or end) is a space; a character the parser might class either
/// way counts as each (Unicode symbols, which CommonMark 0.31 calls
/// punctuation, and whitespace outside its definition).
fn classes(c: Option<char>) -> &'static [Class] {
    match c {
        None => &[Class::Space],
        Some(c) if c.is_ascii_whitespace() => &[Class::Space],
        Some(c) if c.is_ascii_punctuation() => &[Class::Punct],
        Some(c) if c.is_ascii() || c.is_alphanumeric() => &[Class::Other],
        Some(c) if c.is_whitespace() => &[Class::Space, Class::Punct, Class::Other],
        Some(_) => &[Class::Punct, Class::Other],
    }
}

/// A run between `before` and `after` is left-flanking (it can open),
/// however they are classed.
fn left(before: Option<char>, after: Option<char>) -> bool {
    classes(before)
        .iter()
        .all(|&b| classes(after).iter().all(|&a| a != Class::Space && (a != Class::Punct || matches!(b, Class::Space | Class::Punct))))
}

/// …right-flanking (it can close).
fn right(before: Option<char>, after: Option<char>) -> bool {
    classes(before)
        .iter()
        .all(|&b| classes(after).iter().all(|&a| b != Class::Space && (b != Class::Punct || matches!(a, Class::Space | Class::Punct))))
}

// ── a leaf's inline content ────────────────────────────────────────

/// What a line is part of: how a `br` and a code span's `|` are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// A paragraph or a bold line: `br` a hard break.
    Flow,
    /// A heading of its level: `br` a space.
    Heading(usize),
    /// A table cell: `br` a space, `|` in code `\|`.
    Cell,
}

/// What waits for content: written just before it, so an empty span is
/// never written and edge whitespace falls outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    Span(usize),
    Link,
}

/// A hard break's place in a line's text: `\`, a newline and the next
/// line's prefix when the line is written.
const BREAK: char = '\n';

/// A code span in a line's text: where it starts and ends, where its
/// value's bytes are, where it starts in the model.
#[derive(Clone, Copy, Debug)]
struct CodeAt {
    start: usize,
    end: usize,
    value: (usize, usize),
    model_at: usize,
}

/// A code span's value from its bytes: in a cell `\|` is `|` (a value
/// with a `\|` of its own is written as text, [`Line::code`]).
fn decoded(bytes: &str, cell: bool) -> impl Iterator<Item = char> + '_ {
    let mut chars = bytes.chars().peekable();
    std::iter::from_fn(move || {
        let c = chars.next()?;
        if cell && c == '\\' && chars.peek() == Some(&'|') { chars.next() } else { Some(c) }
    })
}

/// What a code span's value needs: its longest backtick run, whether it
/// is all spaces, its bytes, `|`s and ASCII punctuation, and whether a
/// `\` comes right before a `|`.
#[derive(Clone, Copy, Debug)]
struct Shape {
    run: usize,
    spaces: bool,
    len: usize,
    pipes: usize,
    punct: usize,
    backslash_pipe: bool,
}

impl Shape {
    fn of(chars: impl Iterator<Item = char>) -> Shape {
        let mut s = Shape { run: 0, spaces: true, len: 0, pipes: 0, punct: 0, backslash_pipe: false };
        let (mut run, mut prev) = (0, None);
        for c in chars {
            run = if c == '`' { run + 1 } else { 0 };
            s.run = s.run.max(run);
            s.spaces &= c == ' ';
            s.len += c.len_utf8();
            s.pipes += usize::from(c == '|');
            s.punct += usize::from(c.is_ascii_punctuation());
            s.backslash_pipe |= prev == Some('\\') && c == '|';
            prev = Some(c);
        }
        s
    }

    /// Whether a cell writes it as text: a `\` before a `|` has no
    /// encoding there.
    fn as_text(&self, cell: bool) -> bool {
        cell && self.backslash_pipe
    }

    /// Its bytes written: a span (its fences a backtick longer than its
    /// longest run, a space inside each unless all spaces; in a cell `|`
    /// as `\|`), or as text (each punctuation character escaped).
    fn written(&self, cell: bool) -> usize {
        if self.as_text(cell) {
            return self.len + self.punct;
        }
        2 * (self.run + 1) + if self.spaces { 0 } else { 2 } + self.len + if cell { self.pipes } else { 0 }
    }
}

/// A leaf's inline content, written as it comes, its emphasis decided at
/// its end ([`Line::finish`]).
struct Line {
    mode: Mode,
    text: String,
    spans: Vec<Span>,
    /// Pending: a space, hard breaks, openers.
    space: bool,
    breaks: usize,
    opening: Vec<Opening>,
    /// A link open: none until its `[` is written.
    link: Option<Option<usize>>,
    /// The span closed last: if its closer ends the text, one of its kind
    /// opened next reopens it.
    closed: Option<usize>,
    /// The code span written last: one written right after it joins it
    /// (their fences would touch and read as one run).
    last_code: Option<CodeAt>,
    /// What it meant ([`convert_with`]): text as it reads, inline kinds, a
    /// span's runs as placeholders until it is decided.
    model: Option<String>,
}

impl Line {
    fn new(mode: Mode, model: bool) -> Self {
        Line {
            mode,
            text: String::new(),
            spans: Vec::new(),
            space: false,
            breaks: 0,
            opening: Vec::new(),
            link: None,
            closed: None,
            last_code: None,
            model: model.then(String::new),
        }
    }

    fn model(&mut self, s: &str) {
        if let Some(m) = &mut self.model {
            m.push_str(s);
        }
    }

    /// The model's `write` (none made without one).
    fn model_with(&mut self, write: impl FnOnce(&mut String)) {
        if let Some(m) = &mut self.model {
            write(m);
        }
    }

    /// The most [`Line::content`] writes now: hard breaks or the space
    /// (none at the start), and the openers.
    fn pending(&self) -> usize {
        let lead = if self.text.is_empty() {
            0
        } else if self.breaks > 0 {
            self.breaks
        } else {
            usize::from(self.space)
        };
        let opening: usize = self
            .opening
            .iter()
            .map(|o| match o {
                Opening::Link => 1,
                Opening::Span(id) => self.spans[*id].len(),
            })
            .sum();
        lead + opening
    }

    fn pos(&self) -> u32 {
        // ≤ HTML_MD_MAX ([`Conv::room`]).
        self.text.len() as u32
    }

    /// What waits, written before content: hard breaks (none at the
    /// start), the space (none at a line's start), then the openers.
    fn content(&mut self) {
        if self.text.is_empty() {
            self.breaks = 0;
        }
        if self.breaks > 0 {
            for _ in 0..std::mem::take(&mut self.breaks) {
                self.text.push(BREAK);
                self.model("↵");
            }
            self.space = false;
        }
        if std::mem::take(&mut self.space) && !self.text.is_empty() {
            self.text.push(' ');
            self.model(" ");
        }
        for o in std::mem::take(&mut self.opening) {
            match o {
                Opening::Link => {
                    self.text.push('[');
                    self.link = Some(Some(self.text.len()));
                    self.model("⟨a⟩");
                }
                Opening::Span(id) => self.write_open(id),
            }
        }
    }

    /// A span's opener; touching a closer of its kind, that span reopened.
    fn write_open(&mut self, id: usize) {
        let kind = self.spans[id].kind;
        if let Some(prev) = self.closed
            && self.spans[prev].kind == kind
            && self.spans[prev].close != NO
            && self.spans[prev].close as usize + kind.run().len() == self.text.len()
        {
            self.text.truncate(self.spans[prev].close as usize);
            if let Some(m) = &mut self.model {
                m.truncate(self.spans[prev].model_close as usize);
            }
            self.spans[prev].close = NO;
            self.spans[id].into = prev as u32;
            return;
        }
        self.spans[id].open = self.pos();
        self.text.push_str(kind.run());
        self.model_with(|m| m.push_str(&format!("\u{1}{id}\u{2}")));
    }

    fn open(&mut self, kind: Emph) -> usize {
        let id = self.spans.len();
        self.spans.push(Span { kind, open: NO, close: NO, plain: false, into: NO, model_close: 0 });
        self.opening.push(Opening::Span(id));
        id
    }

    fn close(&mut self, mut id: usize) {
        while self.spans[id].into != NO {
            id = self.spans[id].into as usize;
        }
        if let Some(i) = self.opening.iter().position(|&o| o == Opening::Span(id)) {
            // Nothing in it: never written.
            self.opening.remove(i);
            return;
        }
        let close = self.pos();
        let model_close = self.model.as_ref().map_or(0, |m| m.len() as u32);
        let s = &mut self.spans[id];
        (s.close, s.model_close) = (close, model_close);
        self.text.push_str(s.kind.run());
        self.model_with(|m| m.push_str(&format!("\u{3}{id}\u{2}")));
        self.closed = Some(id);
    }

    /// A space, written before the next content if the line has any.
    fn space(&mut self) {
        self.space = true;
    }

    fn brk(&mut self) {
        if self.mode == Mode::Flow {
            self.breaks += 1;
            self.space = false;
        } else {
            self.space();
        }
    }

    /// Text: a whitespace run a space, controls dropped, punctuation
    /// escaped.
    fn text(&mut self, s: &str) {
        for c in s.chars() {
            if space(c) {
                self.space();
            } else if !c.is_ascii_control() {
                self.content();
                if c.is_ascii_punctuation() {
                    self.text.push('\\');
                }
                self.text.push(c);
                if let Some(m) = &mut self.model {
                    m.push(c);
                }
            }
        }
    }

    /// The code span a code span written now joins: the last, if nothing
    /// has been written since or waits.
    fn joins(&self) -> Option<CodeAt> {
        self.last_code.filter(|c| c.end == self.text.len() && self.pending() == 0)
    }

    /// The most [`Line::code`] of `value` grows the text by: what waits, a
    /// space and the span, or (joined) the two spans as one less the one
    /// written.
    fn code_need(&self, value: &str) -> usize {
        let cell = self.mode == Mode::Cell;
        if value.is_empty() {
            return 0;
        }
        match self.joins() {
            Some(c) => {
                let both = Shape::of(decoded(&self.text[c.value.0..c.value.1], cell).chain(value.chars()));
                (both.written(cell) + 1).saturating_sub(c.end - c.start)
            }
            None => self.pending() + 1 + Shape::of(value.chars()).written(cell),
        }
    }

    /// A code span of `value` (collapsed), its room checked
    /// ([`Line::code_need`]): its fence a backtick longer than any run in
    /// it, padded with a space each side unless all spaces; one right after
    /// another, the two joined. In a cell `|` is `\|`; a `\` before a `|`
    /// has no encoding there, so that value is written as text.
    fn code(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        let cell = self.mode == Mode::Cell;
        let prev = match self.joins() {
            // Its value copied out, as its bytes are written again.
            Some(c) => {
                let mut prev = String::with_capacity(c.value.1 - c.value.0);
                prev.extend(decoded(&self.text[c.value.0..c.value.1], cell));
                self.text.truncate(c.start);
                if let Some(m) = &mut self.model {
                    m.truncate(c.model_at);
                }
                prev
            }
            None => {
                // After a code span with only emphasis runs since (closers
                // written, openers waiting), a space after the closers: a
                // run cut later would leave the two fences touching, one
                // run.
                if let Some(c) = self.last_code
                    && self.text[c.end..].bytes().all(|b| b == b'*')
                    && self.breaks == 0
                    && !self.space
                    && !self.opening.contains(&Opening::Link)
                    && (c.end < self.text.len() || !self.opening.is_empty())
                {
                    self.text.push(' ');
                    self.model(" ");
                }
                self.content();
                String::new()
            }
        };
        self.last_code = None;
        let shape = Shape::of(prev.chars().chain(value.chars()));
        if shape.as_text(cell) {
            self.text(&prev);
            return self.text(value);
        }
        let (start, model_at) = (self.text.len(), self.model.as_ref().map_or(0, String::len));
        let pad = if shape.spaces { "" } else { " " };
        self.text.extend(std::iter::repeat_n('`', shape.run + 1));
        self.text.push_str(pad);
        let at = self.text.len();
        for c in prev.chars().chain(value.chars()) {
            if c == '|' && cell {
                self.text.push('\\');
            }
            self.text.push(c);
        }
        let value_at = (at, self.text.len());
        self.text.push_str(pad);
        self.text.extend(std::iter::repeat_n('`', shape.run + 1));
        self.model_with(|m| {
            m.push_str("⟨c⟩");
            m.push_str(&prev);
            m.push_str(value);
            m.push_str("⟨/c⟩");
        });
        self.last_code = Some(CodeAt { start, end: self.text.len(), value: value_at, model_at });
    }

    fn link_open(&mut self) {
        self.link = Some(None);
        self.opening.push(Opening::Link);
    }

    /// The most [`Line::link_close`] of `dest` grows the text by.
    fn link_need(&self, dest: &str) -> usize {
        let text = if self.link == Some(None) { self.pending() + escaped_len(dest) } else { 0 };
        text + dest_len(dest) + 3
    }

    /// A link's end, `](dest)`: one with no text, its destination's.
    fn link_close(&mut self, dest: &str) {
        if self.link == Some(None) {
            self.content();
            self.text(dest);
        }
        self.text.push_str("](");
        write_dest(dest, &mut self.text);
        self.text.push(')');
        self.model_with(|m| m.push_str(&format!("⟨/a {dest}⟩")));
        self.link = None;
    }

    /// The most an image of `alt` (collapsed) and `dest` grows the text
    /// by: written as one, or (no destination) its `alt` as text.
    fn image_need(&self, alt: &str, dest: Option<&str>) -> usize {
        self.pending() + escaped_len(alt) + dest.map_or(0, |d| dest_len(d) + 5)
    }

    fn image(&mut self, alt: &str, dest: &str) {
        self.content();
        self.text.push_str("![");
        escape(alt, &mut self.text);
        self.text.push_str("](");
        write_dest(dest, &mut self.text);
        self.text.push(')');
        self.model_with(|m| m.push_str(&format!("⟨img {dest}⟩{alt}⟨/img⟩")));
    }

    /// Each strong's em directly inside it, and each such em's strong
    /// (written `***…***`): their runs touch both ways.
    fn pairs(&self) -> Vec<usize> {
        let mut partner = vec![usize::MAX; self.spans.len()];
        let ems: HashMap<u32, usize> =
            self.spans.iter().enumerate().filter(|(_, s)| s.live() && s.kind == Emph::Em).map(|(i, s)| (s.open, i)).collect();
        for (i, s) in self.spans.iter().enumerate().filter(|(_, s)| s.live() && s.kind == Emph::Strong) {
            if let Some(&e) = ems.get(&(s.open + 2))
                && self.spans[e].close + 1 == s.close
            {
                (partner[i], partner[e]) = (e, i);
            }
        }
        partner
    }

    /// Touching runs, other than a strong's directly around an em: the
    /// later span plain, a plain run taking no room. Whether one changed.
    fn touching(&mut self) -> bool {
        let partner = self.pairs();
        let mut runs: Vec<(u32, usize, usize)> = Vec::new();
        for (id, s) in self.spans.iter().enumerate().filter(|(_, s)| s.live()) {
            runs.extend([(s.open, s.len(), id), (s.close, s.len(), id)]);
        }
        runs.sort_unstable();
        let (mut prev, mut changed): (Option<(usize, usize)>, bool) = (None, false);
        for (at, len, id) in runs {
            let at = at as usize;
            if self.spans[id].plain {
                if let Some(p) = &mut prev
                    && p.0 == at
                {
                    p.0 = at + len;
                }
                continue;
            }
            if let Some((end, p)) = prev
                && end == at
                && p != id
                && partner[p] != id
            {
                let later = p.max(id);
                self.spans[later].plain = true;
                changed = true;
                if later == id {
                    prev = Some((at + len, p));
                    continue;
                }
            }
            prev = Some((at + len, id));
        }
        changed
    }

    /// The text without its plain spans' runs, and where each live span's
    /// runs are in it.
    fn render(&self) -> (String, Vec<(usize, usize)>) {
        // A run of a span not live: cut (a span never closed has none,
        // but its opener would be).
        let mut cut: Vec<(usize, usize)> = Vec::new();
        for s in self.spans.iter().filter(|s| s.into == NO && !s.live()) {
            cut.extend([s.open, s.close].into_iter().filter(|&p| p != NO).map(|p| (p as usize, s.len())));
        }
        cut.sort_unstable();
        let mut sums = Vec::with_capacity(cut.len() + 1);
        sums.push(0);
        let mut out = String::with_capacity(self.text.len().saturating_sub(cut.iter().map(|&(_, n)| n).sum()));
        let mut at = 0;
        for &(p, n) in &cut {
            out.push_str(&self.text[at..p]);
            at = p + n;
            sums.push(sums[sums.len() - 1] + n);
        }
        out.push_str(&self.text[at..]);
        let shift = |p: u32| p as usize - sums[cut.partition_point(|&(q, _)| q < p as usize)];
        let places = self.spans.iter().map(|s| if s.live() { (shift(s.open), shift(s.close)) } else { (usize::MAX, usize::MAX) }).collect();
        (out, places)
    }

    /// The line ended: its spans decided (touching, then flanking), and
    /// its lines (split at its hard breaks) and model.
    fn finish(mut self) -> (String, Option<String>) {
        // Each pass settles a cluster's runs left to right; one made plain
        // at its closer may free its opener's neighbours for the next.
        // Past [`TOUCH_PASSES`] every span is plain (fidelity, not safety).
        let mut passes = 0;
        while self.touching() {
            passes += 1;
            if passes == TOUCH_PASSES {
                self.spans.iter_mut().for_each(|s| s.plain = true);
            }
        }
        #[cfg(test)]
        PASSES.with(|p| p.set(p.get().max(passes)));
        let partner = self.pairs();
        let (text, at) = self.render();
        let before = |p: usize| text[..p].chars().next_back().filter(|&c| c != BREAK);
        let after = |p: usize| text[p..].chars().next().map(|c| if c == BREAK { '\\' } else { c });
        let mut drop = Vec::new();
        for (id, s) in self.spans.iter().enumerate().filter(|(_, s)| s.live()) {
            let (o, c) = at[id];
            let ok = match (s.kind, partner[id]) {
                // A strong around an em: one run of three each side.
                (Emph::Strong, e) if e != usize::MAX => {
                    let (eo, ec) = at[e];
                    left(before(o), after(eo + 1)) && right(before(ec), after(c + 2))
                }
                (Emph::Em, s) if s != usize::MAX => continue,
                _ => left(before(o), after(o + s.len())) && right(before(c), after(c + s.len())),
            };
            if !ok {
                drop.push(id);
                if partner[id] != usize::MAX {
                    drop.push(partner[id]);
                }
            }
        }
        drop.into_iter().for_each(|id| self.spans[id].plain = true);
        std::mem::drop(text);
        let text = self.render().0;
        let model = self.model.take().map(|m| self.resolve(&m));
        (text, model)
    }

    /// The model with each span's placeholders its kind, or nothing if it
    /// is plain.
    fn resolve(&self, m: &str) -> String {
        let mut out = String::with_capacity(m.len());
        let mut rest = m;
        while let Some(i) = rest.find(['\u{1}', '\u{3}']) {
            out.push_str(&rest[..i]);
            let close = rest.as_bytes()[i] == 3;
            let end = rest[i..].find('\u{2}').map_or(rest.len(), |j| i + j);
            if let Some(s) = rest[i + 1..end].parse::<usize>().ok().and_then(|id| self.spans.get(id)).filter(|s| s.live()) {
                out.push_str(match (s.kind, close) {
                    (Emph::Strong, false) => "⟨s⟩",
                    (Emph::Strong, true) => "⟨/s⟩",
                    (Emph::Em, false) => "⟨e⟩",
                    (Emph::Em, true) => "⟨/e⟩",
                });
            }
            rest = &rest[(end + 1).min(rest.len())..];
        }
        out.push_str(rest);
        normal(&out)
    }
}

/// A model's directly nested strong and em in one order (the parser reads
/// `***x***` as an em around a strong).
pub(crate) fn normal(m: &str) -> String {
    m.replace("⟨e⟩⟨s⟩", "⟨s⟩⟨e⟩").replace("⟨/s⟩⟨/e⟩", "⟨/e⟩⟨/s⟩")
}

// ── blocks ─────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
enum Container {
    /// `meant`: its model line written (once something in it is).
    Quote { started: bool, meant: bool },
    /// Its marker (`- `, `12. `), written on its first line.
    Item { marker: String, started: bool },
}

impl Container {
    fn started(&self) -> bool {
        match self {
            Container::Quote { started, .. } | Container::Item { started, .. } => *started,
        }
    }

    /// Its prefix on a line after its first.
    fn rest(&self, out: &mut String) {
        match self {
            Container::Quote { .. } => out.push_str("> "),
            Container::Item { marker, .. } => out.extend(std::iter::repeat_n(' ', marker.len())),
        }
    }
}

/// A list's marker: consecutive lists alternate, so two never merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Style {
    Bullet(char),
    Number(char),
}

struct List {
    style: Style,
    /// The containers it is in: an item is its own only there.
    at: usize,
    /// Where it starts, if numbered (its model's line, [`convert_with`]).
    start: Option<u64>,
    next: u64,
    /// Whether it wrote an item: one that didn't is no block.
    wrote: bool,
}

/// The output and its containers.
struct Writer {
    out: String,
    boxes: Vec<Container>,
    lists: Vec<List>,
    /// A blank line owed before the next block.
    blank: bool,
    /// The last block, if a list, and its container depth: the next list
    /// there takes the other marker.
    prev_list: Option<(usize, Style)>,
    /// Bytes held outside the output (a table's cells).
    held: usize,
    model: Option<Vec<String>>,
}

impl Writer {
    fn new(model: bool) -> Self {
        Writer {
            out: String::new(),
            boxes: Vec::new(),
            lists: Vec::new(),
            blank: false,
            prev_list: None,
            held: 0,
            model: model.then(Vec::new),
        }
    }

    /// A model line at the containers' depth (a quote one, an item two:
    /// its list and itself), after the line of each quote it is the first
    /// thing in (a quote with nothing in it writes nothing). None is made
    /// without a model.
    fn model(&mut self, line: impl FnOnce() -> String) {
        let Some(m) = &mut self.model else { return };
        let mut depth = 0;
        for b in &mut self.boxes {
            match b {
                Container::Quote { meant, .. } => {
                    if !std::mem::replace(meant, true) {
                        m.push(format!("{}quote", "  ".repeat(depth)));
                    }
                    depth += 1;
                }
                Container::Item { .. } => depth += 2,
            }
        }
        m.push(format!("{}{}", "  ".repeat(depth), line()));
    }

    /// Room for `n` bytes more within [`HTML_MD_MAX`].
    fn room(&self, n: usize) -> Result<(), Long> {
        if self.out.len() + self.held + n > HTML_MD_MAX { Err(Long) } else { Ok(()) }
    }

    fn line(&mut self, content: &str) -> Result<(), Long> {
        self.line_of(content.len(), |out| out.push_str(content))
    }

    /// A line of a block: each container's prefix (its marker on its
    /// first), then the `len` bytes `write` writes; one with none, its
    /// prefix's trailing spaces dropped.
    fn line_of(&mut self, len: usize, write: impl FnOnce(&mut String)) -> Result<(), Long> {
        let prefix: usize = self.boxes.iter().map(|b| if let Container::Item { marker, .. } = b { marker.len() } else { 2 }).sum();
        self.room(prefix + len + 1)?;
        for b in &mut self.boxes {
            match b {
                Container::Item { marker, started: started @ false } => {
                    self.out.push_str(marker);
                    *started = true;
                }
                b => {
                    b.rest(&mut self.out);
                    if let Container::Quote { started, .. } = b {
                        *started = true;
                    }
                }
            }
        }
        if len == 0 {
            self.out.truncate(self.out.trim_end_matches(' ').len());
        }
        let at = self.out.len();
        write(&mut self.out);
        debug_assert_eq!(self.out.len() - at, len, "a line's length");
        self.out.push('\n');
        Ok(())
    }

    /// A block begins: the blank line owed, its prefix the started
    /// containers'.
    fn begin(&mut self) -> Result<(), Long> {
        if std::mem::take(&mut self.blank) {
            let mut prefix = String::new();
            for b in self.boxes.iter().filter(|b| b.started()) {
                b.rest(&mut prefix);
            }
            self.room(prefix.len() + 1)?;
            self.out.push_str(prefix.trim_end_matches(' '));
            self.out.push('\n');
        }
        self.prev_list = None;
        Ok(())
    }

    /// A block ended: a blank line owed.
    fn end(&mut self) {
        self.blank = true;
    }

    fn block(&mut self, line: &str) -> Result<(), Long> {
        self.begin()?;
        self.line(line)?;
        self.end();
        Ok(())
    }

    /// A container begun: inside an item not yet started, that item's
    /// marker on a line of its own first (`- - -` would be a thematic
    /// break), with no blank line after it.
    fn push(&mut self, c: Container) -> Result<(), Long> {
        if matches!(self.boxes.last(), Some(Container::Item { started: false, .. })) {
            self.begin()?;
            self.line("")?;
        }
        self.boxes.push(c);
        Ok(())
    }

    /// A container ended: an item that wrote nothing, its marker alone.
    fn pop(&mut self) -> Result<(), Long> {
        if matches!(self.boxes.last(), Some(Container::Item { started: false, .. })) {
            self.block("")?;
        }
        self.boxes.pop();
        Ok(())
    }
}

// ── the walk ───────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
enum Frame {
    Enter(u32),
    /// An element's end, and what its start did.
    Exit(u32, Undo),
    /// A table's rows, after its captions.
    Rows(u32),
    /// A table's part: a row group or a row.
    Part(u32),
    Cell(u32),
    CellEnd,
    RowEnd,
    TableEnd,
}

/// A row's cells: their text, and their models ([`convert_with`]).
type Row = (Vec<String>, Vec<String>);

/// A table while its rows are walked (one at a time: in a cell a table is
/// text).
#[derive(Default)]
struct Table {
    rows: Vec<Row>,
    row: Row,
    /// Whether its first row has a `th`; that row's alignments.
    th: bool,
    aligns: Vec<&'static str>,
    /// What the writer held before it.
    held: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Undo {
    Nothing,
    /// A block in a line: a space after it too.
    Space,
    /// A paragraph boundary.
    Leaf,
    Quote,
    List,
    Item {
        orphan: bool,
    },
    Heading,
    /// A bold line's span (none if a strong is open already).
    Term(Option<usize>),
    Strong(Option<usize>),
    Em(Option<usize>),
    Link,
}

struct Conv<'a> {
    a: &'a Arena,
    w: Writer,
    /// The leaf's line, and a cell's while a table's cells are written.
    lead: Line,
    cell: Option<Line>,
    /// Open elements of each kind: only the outermost writes a span.
    strong: u32,
    em: u32,
    link: bool,
    /// Inside a heading, link, emphasis, bold line or cell: a block is a
    /// space, not a paragraph boundary.
    flat: u32,
    table: Option<Table>,
    #[cfg(test)]
    probe: Probe,
    #[cfg(test)]
    walking: usize,
}

impl<'a> Conv<'a> {
    fn new(a: &'a Arena, model: bool) -> Self {
        Conv {
            a,
            w: Writer::new(model),
            lead: Line::new(Mode::Flow, model),
            cell: None,
            strong: 0,
            em: 0,
            link: false,
            flat: 0,
            table: None,
            #[cfg(test)]
            probe: Probe::default(),
            #[cfg(test)]
            walking: 0,
        }
    }

    #[cfg(test)]
    fn observe(&mut self) {
        let total = self.w.out.len() + self.w.held + self.lead.text.len() + self.cell.as_ref().map_or(0, |c| c.text.len());
        self.probe.most = self.probe.most.max(total);
    }

    fn line(&mut self) -> &mut Line {
        match &mut self.cell {
            Some(c) => c,
            None => &mut self.lead,
        }
    }

    /// Room for `n` bytes more within [`HTML_MD_MAX`], lines included.
    fn room(&self, n: usize) -> Result<(), Long> {
        self.w.room(self.lead.text.len() + self.cell.as_ref().map_or(0, |c| c.text.len()) + n)
    }

    fn children(&self, id: u32) -> impl Iterator<Item = u32> + use<'_> {
        let nodes = &self.a.nodes;
        let mut at = nodes[id as usize].first;
        std::iter::from_fn(move || {
            (at != NONE).then(|| {
                let c = at;
                at = nodes[c as usize].next;
                c
            })
        })
    }

    /// `id`'s children as frames (`frame` of each, if any), the first on
    /// top.
    fn push_children(&self, stack: &mut Vec<Frame>, id: u32, frame: impl Fn(u32) -> Option<Frame>) {
        let at = stack.len();
        stack.extend(self.children(id).filter_map(frame));
        stack[at..].reverse();
    }

    /// The tree, walked: blocks and leaves into the writer, a cell's
    /// content into its line. One loop: a frame's step pushes the frames
    /// of what it contains.
    fn walk(&mut self) -> Result<(), Long> {
        #[cfg(test)]
        {
            self.walking += 1;
            self.probe.walks = self.probe.walks.max(self.walking);
        }
        let a = self.a;
        let mut stack: Vec<Frame> = Vec::new();
        self.push_children(&mut stack, 0, |c| Some(Frame::Enter(c)));
        while let Some(f) = stack.pop() {
            match f {
                Frame::Enter(id) => match &a.nodes[id as usize].data {
                    Data::Text(t) => {
                        // As written: each byte, a punctuation one escaped
                        // (whitespace runs only shrink).
                        self.room(escaped_len(t))?;
                        self.line().text(t);
                    }
                    Data::Element(e) => {
                        if let Some(undo) = self.enter(id, e, &mut stack)? {
                            stack.push(Frame::Exit(id, undo));
                            self.push_children(&mut stack, id, |c| Some(Frame::Enter(c)));
                        }
                    }
                    _ => {}
                },
                Frame::Exit(id, undo) => self.exit(id, undo)?,
                Frame::Rows(id) => {
                    debug_assert!(self.table.is_none(), "a table in a table's rows");
                    self.table = Some(Table { held: self.w.held, ..Table::default() });
                    stack.push(Frame::TableEnd);
                    self.push_children(&mut stack, id, |c| Some(Frame::Part(c)));
                }
                Frame::Part(id) => {
                    let Data::Element(e) = &a.nodes[id as usize].data else { continue };
                    match e.name.local {
                        local_name!("thead") | local_name!("tbody") | local_name!("tfoot") => {
                            self.push_children(&mut stack, id, |c| Some(Frame::Part(c)));
                        }
                        local_name!("tr") => {
                            stack.push(Frame::RowEnd);
                            self.push_children(&mut stack, id, |c| match &a.nodes[c as usize].data {
                                Data::Element(e) if matches!(e.name.local, local_name!("td") | local_name!("th")) => Some(Frame::Cell(c)),
                                _ => None,
                            });
                        }
                        _ => {}
                    }
                }
                Frame::Cell(id) => self.cell(id, &mut stack),
                Frame::CellEnd => self.cell_end(),
                Frame::RowEnd => {
                    if let Some(t) = &mut self.table {
                        let row = std::mem::take(&mut t.row);
                        t.rows.push(row);
                    }
                }
                Frame::TableEnd => self.table_end()?,
            }
            #[cfg(test)]
            self.observe();
        }
        #[cfg(test)]
        {
            self.walking -= 1;
        }
        Ok(())
    }

    /// An element's start: what its end undoes, or none (its content
    /// written already, or dropped).
    fn enter(&mut self, id: u32, e: &Elem, stack: &mut Vec<Frame>) -> Result<Option<Undo>, Long> {
        let k = kind(e);
        let flat = self.flat > 0;
        Ok(Some(match k {
            Kind::Drop => return Ok(None),
            Kind::Inline => Undo::Nothing,
            Kind::Break => {
                self.line().brk();
                return Ok(None);
            }
            Kind::Strong => Undo::Strong(self.strong()),
            Kind::Term if flat => Undo::Strong(self.strong()),
            Kind::Term => {
                self.end_leaf()?;
                Undo::Term(self.strong())
            }
            Kind::Em => {
                let span = (self.em == 0).then(|| self.line().open(Emph::Em));
                self.em += 1;
                self.flat += 1;
                Undo::Em(span)
            }
            Kind::Code => {
                let v = self.gather(id, false)?;
                let need = self.line().code_need(&v);
                self.room(need)?;
                let line = self.line();
                let before = line.text.len();
                line.code(&v);
                debug_assert!(line.text.len() <= before + need, "a code span over its room");
                return Ok(None);
            }
            Kind::Link if self.link => Undo::Nothing,
            Kind::Link => {
                // Its value copied only once its room is checked.
                let href = attr(e, &local_name!("href"));
                self.room(href.map_or(0, str::len))?;
                if href.map(preprocess).is_some_and(|d| writable(&d)) {
                    self.link = true;
                    self.flat += 1;
                    self.line().link_open();
                    Undo::Link
                } else {
                    Undo::Nothing
                }
            }
            Kind::Image => {
                // Its values copied only once their room is checked.
                let (alt, src) = (attr(e, &local_name!("alt")), attr(e, &local_name!("src")));
                self.room(alt.map_or(0, str::len) + src.map_or(0, str::len))?;
                let alt = collapse(alt.unwrap_or(""));
                let dest = src.map(preprocess).filter(|d| writable(d));
                let need = self.line().image_need(&alt, dest.as_deref());
                self.room(need)?;
                let line = self.line();
                let before = line.text.len();
                match &dest {
                    Some(d) => line.image(&alt, d),
                    None => line.text(&alt),
                }
                debug_assert!(line.text.len() <= before + need, "an image over its room");
                return Ok(None);
            }
            _ if flat => {
                self.line().space();
                Undo::Space
            }
            Kind::Block => {
                self.end_leaf()?;
                Undo::Leaf
            }
            Kind::Heading(n) => {
                self.end_leaf()?;
                self.lead.mode = Mode::Heading(n);
                self.flat += 1;
                Undo::Heading
            }
            Kind::Quote => {
                self.end_leaf()?;
                self.w.push(Container::Quote { started: false, meant: false })?;
                Undo::Quote
            }
            Kind::List(ordered) => {
                self.end_leaf()?;
                self.list(e, ordered);
                Undo::List
            }
            Kind::Item => {
                self.end_leaf()?;
                // An item outside a list (or in a container inside its
                // list's item): a list of its own.
                let orphan = self.w.lists.last().is_none_or(|l| l.at != self.w.boxes.len());
                if orphan {
                    self.list(e, false);
                }
                let (marker, first) = match self.w.lists.last_mut() {
                    Some(list) => {
                        let marker = match list.style {
                            Style::Number(d) => format!("{}{d} ", list.next),
                            Style::Bullet(b) => format!("{b} "),
                        };
                        list.next = (list.next + 1).min(NUMBER_MAX);
                        let first = !std::mem::replace(&mut list.wrote, true);
                        (marker, first.then_some(list.start))
                    }
                    None => ("- ".into(), None),
                };
                if let Some(start) = first {
                    self.w.model(|| start.map_or_else(|| "list".into(), |n| format!("list {n}")));
                }
                self.w.model(|| "  item".into());
                self.w.push(Container::Item { marker, started: false })?;
                Undo::Item { orphan }
            }
            Kind::Pre => {
                self.end_leaf()?;
                self.pre(id)?;
                return Ok(None);
            }
            Kind::Rule => {
                self.end_leaf()?;
                self.w.model(|| "hr".into());
                self.w.block("***")?;
                return Ok(None);
            }
            Kind::Table => {
                self.end_leaf()?;
                self.table(id, stack);
                return Ok(None);
            }
        }))
    }

    /// A strong's start: its span if it is the outermost.
    fn strong(&mut self) -> Option<usize> {
        let span = (self.strong == 0).then(|| self.line().open(Emph::Strong));
        self.strong += 1;
        self.flat += 1;
        span
    }

    /// A list begun: its marker the other one if a list of its own is the
    /// block before it; numbered from `start` (to [`NUMBER_MAX`]), else 1.
    fn list(&mut self, e: &Elem, ordered: bool) {
        let mut style = if ordered { Style::Number('.') } else { Style::Bullet('-') };
        if self.w.prev_list == Some((self.w.boxes.len(), style)) {
            style = match style {
                Style::Bullet(_) => Style::Bullet('+'),
                Style::Number(_) => Style::Number(')'),
            };
        }
        let start = if ordered {
            attr(e, &local_name!("start")).and_then(|s| s.trim().parse::<u64>().ok()).filter(|&n| n <= NUMBER_MAX).unwrap_or(1)
        } else {
            1
        };
        self.w.lists.push(List { style, at: self.w.boxes.len(), start: ordered.then_some(start), next: start, wrote: false });
    }

    /// A list ended: if it wrote an item, the next list here alternates.
    fn end_list(&mut self) {
        if let Some(l) = self.w.lists.pop()
            && l.wrote
        {
            self.w.prev_list = Some((self.w.boxes.len(), l.style));
        }
    }

    fn exit(&mut self, id: u32, undo: Undo) -> Result<(), Long> {
        match undo {
            Undo::Nothing => {}
            Undo::Space => self.line().space(),
            Undo::Leaf => self.end_leaf()?,
            Undo::Quote => {
                self.end_leaf()?;
                self.w.pop()?;
            }
            Undo::List => {
                self.end_leaf()?;
                self.end_list();
            }
            Undo::Item { orphan } => {
                self.end_leaf()?;
                self.w.pop()?;
                if orphan {
                    self.end_list();
                }
            }
            Undo::Heading => {
                self.flat -= 1;
                self.end_leaf()?;
            }
            Undo::Term(span) | Undo::Strong(span) => {
                if let Some(s) = span {
                    self.line().close(s);
                }
                self.strong -= 1;
                self.flat -= 1;
                if matches!(undo, Undo::Term(_)) {
                    self.end_leaf()?;
                }
            }
            Undo::Em(span) => {
                if let Some(s) = span {
                    self.line().close(s);
                }
                self.em -= 1;
                self.flat -= 1;
            }
            Undo::Link => {
                // Its value's room checked at its start.
                let dest = match &self.a.nodes[id as usize].data {
                    Data::Element(e) => attr(e, &local_name!("href")).map(preprocess).unwrap_or_default(),
                    _ => String::new(),
                };
                let need = self.line().link_need(&dest);
                self.room(need)?;
                let line = self.line();
                let before = line.text.len();
                line.link_close(&dest);
                debug_assert!(line.text.len() <= before + need, "a link over its room");
                self.link = false;
                self.flat -= 1;
            }
        }
        Ok(())
    }

    /// The leaf ended: its line written as a block (a paragraph, a bold
    /// line, a heading), if it has anything; a heading even if not.
    fn end_leaf(&mut self) -> Result<(), Long> {
        let model = self.w.model.is_some();
        let line = std::mem::replace(&mut self.lead, Line::new(Mode::Flow, model));
        let mode = line.mode;
        let (text, m) = line.finish();
        let m = m.unwrap_or_default();
        if let Mode::Heading(n) = mode {
            self.w.model(|| format!("h{n}: {m}"));
            self.w.begin()?;
            let len = if text.is_empty() { n } else { n + 1 + text.len() };
            self.w.line_of(len, |out| {
                out.extend(std::iter::repeat_n('#', n));
                if !text.is_empty() {
                    out.push(' ');
                    out.push_str(&text);
                }
            })?;
            self.w.end();
            return Ok(());
        }
        if text.is_empty() {
            return Ok(());
        }
        self.w.model(|| format!("p: {m}"));
        self.w.begin()?;
        let mut lines = text.split(BREAK).peekable();
        while let Some(l) = lines.next() {
            if lines.peek().is_some() {
                self.w.line_of(l.len() + 1, |out| {
                    out.push_str(l);
                    out.push('\\');
                })?;
            } else {
                self.w.line(l)?;
            }
        }
        self.w.end();
        Ok(())
    }

    /// The text of `id`'s subtree (none of a dropped element's) into `g`.
    fn gather_into(&self, id: u32, g: &mut Gather) {
        let mut stack: Vec<u32> = self.children(id).collect();
        stack.reverse();
        while let Some(n) = stack.pop() {
            match &self.a.nodes[n as usize].data {
                Data::Text(t) => t.chars().for_each(|c| g.push(c)),
                Data::Element(e) => match kind(e) {
                    Kind::Drop => {}
                    Kind::Break => g.push(if g.pre { '\n' } else { ' ' }),
                    _ => {
                        let at = stack.len();
                        stack.extend(self.children(n));
                        stack[at..].reverse();
                    }
                },
                _ => {}
            }
        }
    }

    /// The text of `id`'s subtree ([`Gather`]): measured, its room
    /// checked, then made to size.
    fn gather(&self, id: u32, pre: bool) -> Result<String, Long> {
        let mut g = Gather { pre, len: 0, gap: false, out: None };
        self.gather_into(id, &mut g);
        self.room(g.len)?;
        let mut out = String::with_capacity(g.len);
        self.gather_into(id, &mut Gather { pre, len: 0, gap: false, out: Some(&mut out) });
        Ok(out)
    }

    /// `pre`: a fenced block of its text, verbatim, its fence a backtick
    /// run longer than any in it (three at least), its info string `x`
    /// from a `code` child's `language-x` class.
    fn pre(&mut self, id: u32) -> Result<(), Long> {
        let text = self.gather(id, true)?;
        let body = text.strip_suffix('\n').unwrap_or(&text);
        let run = body.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1;
        let lang = self.info(id).unwrap_or_default();
        self.w.model(|| format!("code {lang}: {}", body.replace('\n', "⏎")));
        self.w.begin()?;
        self.w.line_of(run + lang.len(), |out| {
            out.extend(std::iter::repeat_n('`', run));
            out.push_str(&lang);
        })?;
        if !text.is_empty() {
            for l in body.split('\n') {
                self.w.line(l)?;
            }
        }
        self.w.line_of(run, |out| out.extend(std::iter::repeat_n('`', run)))?;
        self.w.end();
        Ok(())
    }

    /// A `pre`'s info string: `x` of its first element's (a `code`'s)
    /// `language-x` class, if `x` is 1–32 of `[A-Za-z0-9_+.-]`.
    fn info(&self, id: u32) -> Option<String> {
        let first = self.children(id).find(|&c| match &self.a.nodes[c as usize].data {
            Data::Text(t) => !t.chars().all(space),
            _ => true,
        })?;
        let Data::Element(e) = &self.a.nodes[first as usize].data else { return None };
        if e.name.local != local_name!("code") {
            return None;
        }
        attr(e, &local_name!("class"))?
            .split(space)
            .find_map(|c| c.strip_prefix("language-"))
            .filter(|x| {
                (1..=32).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'.' | b'-'))
            })
            .map(str::to_string)
    }

    /// A table: its captions, each a paragraph, then a pipe table of its
    /// rows (its own, through `thead`, `tbody` and `tfoot`): frames, its
    /// rows' under its captions'.
    fn table(&self, id: u32, stack: &mut Vec<Frame>) {
        stack.push(Frame::Rows(id));
        // Its captions, found last first, so the first is on top.
        let mut parts: Vec<u32> = self.children(id).collect();
        while let Some(n) = parts.pop() {
            let Data::Element(e) = &self.a.nodes[n as usize].data else { continue };
            match e.name.local {
                local_name!("caption") => stack.push(Frame::Enter(n)),
                local_name!("thead") | local_name!("tbody") | local_name!("tfoot") => parts.extend(self.children(n)),
                _ => {}
            }
        }
    }

    /// A cell's start: its content into a line of its own (blocks spaces,
    /// `br` a space, `|` in code `\|`); a first row's cell, its alignment.
    fn cell(&mut self, id: u32, stack: &mut Vec<Frame>) {
        if let Data::Element(e) = &self.a.nodes[id as usize].data
            && let Some(t) = &mut self.table
            && t.rows.is_empty()
        {
            t.th |= e.name.local == local_name!("th");
            let align = attr(e, &local_name!("align")).map_or("", str::trim);
            t.aligns.push(match align {
                a if a.eq_ignore_ascii_case("left") => ":---",
                a if a.eq_ignore_ascii_case("center") => ":---:",
                a if a.eq_ignore_ascii_case("right") => "---:",
                _ => "---",
            });
        }
        self.cell = Some(Line::new(Mode::Cell, self.w.model.is_some()));
        self.flat += 1;
        stack.push(Frame::CellEnd);
        self.push_children(stack, id, |c| Some(Frame::Enter(c)));
    }

    /// A cell's end: its line held, with its separator, until the table's.
    fn cell_end(&mut self) {
        self.flat -= 1;
        let (text, m) = self.cell.take().map(Line::finish).unwrap_or_default();
        self.w.held += text.len() + 3;
        if let Some(t) = &mut self.table {
            t.row.0.push(text);
            t.row.1.push(m.unwrap_or_default());
        }
    }

    /// A table's end: its rows written, each padded to the widest, the
    /// first the header if it has a `th` (else an empty one), the first
    /// row's `align`s the delimiter row's.
    fn table_end(&mut self) -> Result<(), Long> {
        let Some(Table { rows, th, mut aligns, held, .. }) = self.table.take() else { return Ok(()) };
        self.w.held = held;
        let cols = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
        if cols == 0 {
            return Ok(());
        }
        aligns.resize(cols, "---");
        self.w.model(|| format!("table: {}", aligns.join(" ")));
        self.w.begin()?;
        let header = (!th).then(Row::default);
        for (i, (cells, models)) in header.into_iter().chain(rows).enumerate() {
            self.w.model(|| "  row".into());
            for k in 0..cols {
                self.w.model(|| format!("    cell: {}", models.get(k).map_or("", String::as_str)));
            }
            write_row(&mut self.w, cols, |k| cells.get(k).map_or("", String::as_str))?;
            if i == 0 {
                write_row(&mut self.w, cols, |k| aligns[k])?;
            }
        }
        self.w.end();
        Ok(())
    }
}

/// A table's row of `cols` cells, `cell` of each: `| a | b |`.
fn write_row<'c>(w: &mut Writer, cols: usize, cell: impl Fn(usize) -> &'c str) -> Result<(), Long> {
    let len = (0..cols).map(|k| cell(k).len()).sum::<usize>() + 3 * cols + 1;
    w.line_of(len, |out| {
        out.push('|');
        for k in 0..cols {
            out.push(' ');
            out.push_str(cell(k));
            out.push_str(" |");
        }
    })
}

/// A subtree's text as gathered ([`Conv::gather`]): for a `pre` as
/// written (a `br` a newline; C0 controls but tabs and newlines dropped,
/// and DEL), else collapsed (a `br` a space; whitespace runs a space, none
/// at the ends; controls dropped). Measured (no `out`) or written.
struct Gather<'s> {
    pre: bool,
    len: usize,
    gap: bool,
    out: Option<&'s mut String>,
}

impl Gather<'_> {
    fn put(&mut self, c: char) {
        self.len += c.len_utf8();
        if let Some(out) = &mut self.out {
            out.push(c);
        }
    }

    fn push(&mut self, c: char) {
        if self.pre {
            if !c.is_ascii_control() || matches!(c, '\n' | '\t') {
                self.put(c);
            }
        } else if space(c) {
            self.gap = self.len > 0;
        } else if !c.is_ascii_control() {
            if std::mem::take(&mut self.gap) {
                self.put(' ');
            }
            self.put(c);
        }
    }
}

#[cfg(test)]
#[path = "html_md_tests.rs"]
mod tests;
