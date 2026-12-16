//! The HTML pre-pass (DESIGN §7.2, §12 P2c): html5ever's tokenizer alone,
//! streamed a piece at a time, no tree. It bounds what the kit's HTML
//! path makes of a source (an RcDom built twice, the minifier's and the
//! parse's, each walked recursively) before any of it runs, against the
//! render policy's caps.
//!
//! - **Depth** is the open elements of a model of html5ever's tree
//!   builder that closes an element only where the builder certainly does:
//!   an end tag naming the element on top, or a start tag of the same
//!   name where one of the few that close their sibling (`p`, `li`, …)
//!   is on top. Every other close the builder may make (implied ends, a
//!   misnested `</span>`, which closes nothing inside a `div`) the model
//!   doesn't, so it never holds fewer: repeating `<div></span>` deepens it
//!   as it deepens the tree. To that it adds what the builder inserts by
//!   itself: `html`, `head` and `body`, a table's implied rows, the
//!   formatting elements it may reconstruct (those unclosed the model
//!   doesn't have open), and up to 8 levels each time the adoption agency
//!   runs.
//! - **Nodes**: `html`, `head` and `body`, each tag (with a table's
//!   implied body and row, a `col`'s `colgroup`, a template's contents),
//!   comment and doctype, each run of text (two where the builder may
//!   split its leading whitespace off), the reconstructions (at each start
//!   tag and run of text, one for each unclosed formatting element), and
//!   up to 32 for each adoption agency run.
//! - **Unclosed formatting elements** (`b`, `i`, `a`, …): starts less the
//!   ends of each name. They bound the builder's reconstruction at every
//!   token.
//! - **Attributes per tag**, and those `html` and `body` tags merge.
//!   The tokenizer checks each new attribute against the tag's others, so
//!   a tag of many costs their square: the text fed since the tokenizer
//!   last made a token (a tag held open) is bounded too, before more is
//!   fed ([`PENDING_MAX`], [`PENDING_WORK_MAX`]).
//!
//! Foreign content (`svg`, `math`): a self-closing element there closes at
//! once, as the builder closes it, but only while the model is sure where
//! it is: once it ignores an end tag with a foreign element open, it treats
//! every later one as HTML (open). Script, style, title and textarea read
//! their text as the builder makes the tokenizer read it, unless the model
//! has a foreign element, a `select` or a `frameset` open (where the
//! builder may not): read as markup, their text only counts more.

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use html5ever::{LocalName, local_name};

use crate::md_prepass::{RENDER_DEPTH_MAX, RENDER_MAX, RENDER_NODES_MAX, Refusal};

/// The most levels the estimate may reach.
pub const HTML_DEPTH_MAX: usize = RENDER_DEPTH_MAX;

/// The most attributes a tag may have, and those `html` or `body` tags
/// merge into one.
pub const ATTRS_MAX: usize = 256;

/// The most formatting elements unclosed at once.
pub const FORMATTING_MAX: usize = 32;

/// Fed a piece of this many bytes at a time (at a character boundary).
pub const PIECE: usize = 4 << 10;

/// The most bytes that may start an attribute (whitespace, `/`, `"`,
/// `'`) fed since the tokenizer last made a token: a bound on the
/// attributes of a tag it holds open.
pub const PENDING_MAX: usize = 8 << 10;

/// The most those bytes times the bytes fed since the last token: a bound
/// on the tokenizer's work comparing a held tag's attributes.
pub const PENDING_WORK_MAX: usize = 1 << 31;

/// Levels the builder inserts by itself: `html`, `body` and a margin.
const IMPLIED: usize = 3;

/// What the pre-pass counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Assessment {
    /// Start and end tags.
    pub tags: usize,
    /// The most levels, estimated.
    pub depth: usize,
    /// The tree's nodes, estimated.
    pub nodes: usize,
    /// The most formatting elements unclosed at once.
    pub formatting: usize,
    /// The most attributes of a tag (or merged into `html` or `body`).
    pub attrs: usize,
}

/// `text`, assessed: what it counted, or the cap it is over.
pub fn assess(text: &str) -> Result<Assessment, Refusal> {
    if text.len() > RENDER_MAX {
        return Err(Refusal::Large(text.len()));
    }
    // The builder's own: `html`, `head` and `body`, and their levels.
    let count = Count { a: Assessment { depth: IMPLIED, nodes: 3, ..Default::default() }, ..Default::default() };
    let mut tok = Tokenizer::new(count, TokenizerOpts::default());
    let mut queue = BufferQueue::default();
    let (mut pending, mut pending_bytes) = (0usize, 0usize);
    let mut at = 0;
    while at < text.len() {
        let mut end = (at + PIECE).min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        let piece = &text[at..end];
        tok.sink.made = false;
        queue.push_back(StrTendril::from_slice(piece));
        let _ = tok.feed(&mut queue);
        if let Some(r) = tok.sink.refused {
            return Err(r);
        }
        // A tag held open across pieces: what may start its attributes.
        let starts = piece.bytes().filter(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'/' | b'"' | b'\'')).count();
        if tok.sink.made {
            (pending, pending_bytes) = (0, 0);
        }
        pending += starts;
        pending_bytes += piece.len();
        if pending > PENDING_MAX || pending.saturating_mul(pending_bytes) > PENDING_WORK_MAX {
            return Err(Refusal::Attrs(pending));
        }
        at = end;
    }
    tok.end();
    let sink = tok.sink;
    match sink.refused {
        Some(r) => Err(r),
        None => Ok(sink.a),
    }
}

/// An open element of the model.
struct Open {
    name: LocalName,
    /// In `svg` or `math`.
    foreign: bool,
    /// Where foreign content's children are HTML again (`foreignObject`,
    /// `desc`, `title`, MathML's text elements, `annotation-xml`).
    point: bool,
    /// Levels it stands for (a table's implied rows: 3).
    levels: usize,
}

#[derive(Default)]
struct Count {
    a: Assessment,
    open: Vec<Open>,
    /// Levels of `open`.
    levels: usize,
    /// Unclosed formatting elements of each name, and their sum.
    unclosed: Vec<(LocalName, usize)>,
    formatting: usize,
    /// Levels the adoption agency may have added.
    adopted: usize,
    /// Attributes merged into `html`, and `body`.
    merged: [usize; 2],
    /// An end tag ignored with a foreign element open: where the builder
    /// stands is no longer certain.
    unsure: bool,
    /// A token made in the piece being fed.
    made: bool,
    /// Whether the last token was text: the builder merges a run of them
    /// into one node (and reconstructs nothing between them).
    text: bool,
    /// The run so far is whitespace only: the builder may put its leading
    /// whitespace in one node (in `head`, a table) and the rest in
    /// another; `lead`: it has some.
    white: bool,
    lead: bool,
    refused: Option<Refusal>,
}

/// Elements with no end tag.
fn void(n: &LocalName) -> bool {
    matches!(
        *n,
        local_name!("area")
            | local_name!("base")
            | local_name!("basefont")
            | local_name!("bgsound")
            | local_name!("br")
            | local_name!("col")
            | local_name!("embed")
            | local_name!("frame")
            | local_name!("hr")
            | local_name!("image")
            | local_name!("img")
            | local_name!("input")
            | local_name!("keygen")
            | local_name!("link")
            | local_name!("meta")
            | local_name!("param")
            | local_name!("source")
            | local_name!("track")
            | local_name!("wbr")
    )
}

/// The builder's formatting elements.
fn formatting(n: &LocalName) -> bool {
    matches!(
        *n,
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

/// Start tags that close foreign content (HTML §13.2.6.5).
fn breakout(t: &Tag) -> bool {
    matches!(
        t.name,
        local_name!("b")
            | local_name!("big")
            | local_name!("blockquote")
            | local_name!("body")
            | local_name!("br")
            | local_name!("center")
            | local_name!("code")
            | local_name!("dd")
            | local_name!("div")
            | local_name!("dl")
            | local_name!("dt")
            | local_name!("em")
            | local_name!("embed")
            | local_name!("h1")
            | local_name!("h2")
            | local_name!("h3")
            | local_name!("h4")
            | local_name!("h5")
            | local_name!("h6")
            | local_name!("head")
            | local_name!("hr")
            | local_name!("i")
            | local_name!("img")
            | local_name!("li")
            | local_name!("listing")
            | local_name!("menu")
            | local_name!("meta")
            | local_name!("nobr")
            | local_name!("ol")
            | local_name!("p")
            | local_name!("pre")
            | local_name!("ruby")
            | local_name!("s")
            | local_name!("small")
            | local_name!("span")
            | local_name!("strong")
            | local_name!("strike")
            | local_name!("sub")
            | local_name!("sup")
            | local_name!("table")
            | local_name!("tt")
            | local_name!("u")
            | local_name!("ul")
            | local_name!("var")
    ) || t.name == local_name!("font")
        && t.attrs.iter().any(|a| matches!(a.name.local, local_name!("color") | local_name!("face") | local_name!("size")))
}

/// Where foreign content's children are HTML again (marked generously:
/// one marked that isn't only keeps more open).
fn point(n: &LocalName) -> bool {
    matches!(
        *n,
        local_name!("foreignObject")
            | local_name!("desc")
            | local_name!("title")
            | local_name!("mi")
            | local_name!("mo")
            | local_name!("mn")
            | local_name!("ms")
            | local_name!("mtext")
            | local_name!("annotation-xml")
    ) || &**n == "foreignobject"
}

/// Two siblings of which a start of one closes the other on top.
fn siblings(a: &LocalName, b: &LocalName) -> bool {
    a == b && matches!(*a, local_name!("p") | local_name!("li") | local_name!("option") | local_name!("tr"))
        || matches!(*a, local_name!("dt") | local_name!("dd")) && matches!(*b, local_name!("dt") | local_name!("dd"))
        || matches!(*a, local_name!("td") | local_name!("th")) && matches!(*b, local_name!("td") | local_name!("th"))
        || matches!(*a, local_name!("thead") | local_name!("tbody") | local_name!("tfoot"))
            && matches!(*b, local_name!("thead") | local_name!("tbody") | local_name!("tfoot"))
}

impl Count {
    fn refuse(&mut self, r: Refusal) {
        self.refused.get_or_insert(r);
    }

    /// The formatting elements the builder may reconstruct: those
    /// unclosed less those the model has open (a name's open ones count up
    /// to its unclosed). The builder clones only entries it doesn't have
    /// open; one the model has open stands for itself whether the builder
    /// still has it open (one level) or will clone it (one level).
    fn rebuilt(&self) -> usize {
        let open = |name: &LocalName| self.open.iter().filter(|o| !o.foreign && o.name == *name).count();
        self.unclosed.iter().map(|(name, n)| n - open(name).min(*n)).sum()
    }

    /// `n` nodes more (and each reconstruction's), at a depth of `extra`
    /// levels over the open ones.
    fn grow(&mut self, n: usize, extra: usize) {
        // Nodes: a reconstruction makes new ones each time, so all the
        // unclosed (one the model has open may be closed in the builder,
        // and cloned at every token).
        let rebuilt = self.rebuilt();
        self.a.nodes += n + self.formatting;
        let depth = self.levels + rebuilt + self.adopted + IMPLIED + extra;
        self.a.depth = self.a.depth.max(depth);
        if self.a.nodes > RENDER_NODES_MAX {
            self.refuse(Refusal::Nodes(self.a.nodes));
        } else if self.a.depth > HTML_DEPTH_MAX {
            self.refuse(Refusal::Deep { depth: self.a.depth, bound: HTML_DEPTH_MAX });
        }
    }

    fn top_foreign(&self) -> bool {
        self.open.last().is_some_and(|o| o.foreign && !o.point)
    }

    fn any(&self, f: impl Fn(&Open) -> bool) -> bool {
        self.open.iter().any(f)
    }

    fn pop(&mut self) {
        if let Some(o) = self.open.pop() {
            self.levels -= o.levels;
        }
    }

    fn push(&mut self, name: LocalName, foreign: bool, point: bool) {
        // A table's implied body and row; a template's contents.
        let levels = match name {
            _ if foreign => 1,
            local_name!("table") => 3,
            local_name!("template") => 2,
            _ => 1,
        };
        self.levels += levels;
        self.open.push(Open { name, foreign, point, levels });
    }

    fn unclosed(&mut self, name: &LocalName) -> &mut usize {
        let i = match self.unclosed.iter().position(|(n, _)| n == name) {
            Some(i) => i,
            None => {
                self.unclosed.push((name.clone(), 0));
                self.unclosed.len() - 1
            }
        };
        &mut self.unclosed[i].1
    }

    /// A run of text's chunk: where its first byte that isn't whitespace
    /// is, and whether it has any. A run is a node, and one more if the
    /// builder may split its leading whitespace off.
    fn chars(&mut self, first: Option<usize>, any: bool) {
        if !self.text {
            self.grow(1, 1);
            (self.text, self.white, self.lead) = (true, true, false);
        }
        if self.white {
            match first {
                None => self.lead |= any,
                Some(i) => {
                    if self.lead || i > 0 {
                        self.grow(1, 1);
                    }
                    self.white = false;
                }
            }
        }
    }

    /// The adoption agency may run: up to 8 levels and 32 nodes.
    fn adopt(&mut self) {
        self.adopted += 8;
        self.a.nodes += 32;
        self.grow(0, 0);
    }

    fn start(&mut self, t: Tag) -> TokenSinkResult<()> {
        self.a.attrs = self.a.attrs.max(t.attrs.len());
        if t.attrs.len() > ATTRS_MAX {
            self.refuse(Refusal::Attrs(t.attrs.len()));
            return TokenSinkResult::Continue;
        }
        if self.top_foreign() {
            if !breakout(&t) {
                // Foreign content: a self-closing element closes at once.
                if t.self_closing && !self.unsure {
                    self.grow(1, 1);
                } else {
                    let p = point(&t.name);
                    self.push(t.name, true, p);
                    self.grow(1, 0);
                }
                return TokenSinkResult::Continue;
            }
            // A breakout: the builder closes foreign elements down to
            // HTML (unsure, the model keeps them), then reads it as HTML.
            while self.top_foreign() && !self.unsure {
                self.pop();
            }
        }
        let name = t.name;
        match name {
            local_name!("html") | local_name!("body") => {
                let i = usize::from(name == local_name!("body"));
                self.merged[i] += t.attrs.len();
                self.a.attrs = self.a.attrs.max(self.merged[i]);
                if self.merged[i] > ATTRS_MAX {
                    self.refuse(Refusal::Attrs(self.merged[i]));
                }
                return TokenSinkResult::Continue;
            }
            local_name!("head") => return TokenSinkResult::Continue,
            _ => {}
        }
        // A row closes the cell and the row open (the builder closes the
        // cell, then the row).
        if name == local_name!("tr") {
            while self.open.last().is_some_and(|o| !o.foreign && matches!(o.name, local_name!("td") | local_name!("th"))) {
                self.pop();
            }
        }
        if self.open.last().is_some_and(|o| !o.foreign && siblings(&name, &o.name)) {
            self.pop();
        }
        if formatting(&name) {
            // An `a` (or `nobr`) while one is unclosed runs the adoption
            // agency first.
            if matches!(name, local_name!("a") | local_name!("nobr")) && *self.unclosed(&name) > 0 {
                self.adopt();
            }
            *self.unclosed(&name) += 1;
            self.formatting += 1;
            self.a.formatting = self.a.formatting.max(self.formatting);
            if self.formatting > FORMATTING_MAX {
                self.refuse(Refusal::Formatting(self.formatting));
            }
        }
        // With what the builder implies: a `col`'s `colgroup`, a table's
        // body and row, a template's contents.
        let nodes = match name {
            local_name!("col") | local_name!("template") => 2,
            local_name!("table") => 3,
            _ => 1,
        };
        if void(&name) {
            // A `col`'s implied `colgroup`, a level.
            self.grow(nodes, if name == local_name!("col") { 2 } else { 1 });
            return TokenSinkResult::Continue;
        }
        let foreign = matches!(name, local_name!("svg") | local_name!("math"));
        let raw = match name {
            local_name!("script") => Some(RawKind::ScriptData),
            local_name!("style") => Some(RawKind::Rawtext),
            local_name!("title") | local_name!("textarea") => Some(RawKind::Rcdata),
            _ => None,
        }
        .filter(|_| !self.unsure && !self.any(|o| o.foreign || matches!(o.name, local_name!("select") | local_name!("frameset"))));
        self.push(name, foreign, false);
        self.grow(nodes, 0);
        raw.map_or(TokenSinkResult::Continue, TokenSinkResult::RawData)
    }

    fn end(&mut self, t: Tag) {
        let name = t.name;
        if formatting(&name) {
            let on_top = self.open.last().is_some_and(|o| !o.foreign && o.name == name);
            let n = self.unclosed(&name);
            if *n > 0 {
                *n -= 1;
                self.formatting -= 1;
                if !on_top {
                    self.adopt();
                }
            }
        }
        match name {
            // A `</p>` with no `p` open makes one; `</br>` is a `<br>`.
            local_name!("p") | local_name!("br") => self.grow(1, 1),
            local_name!("html") | local_name!("body") | local_name!("head") => return,
            _ => {}
        }
        if self.top_foreign() {
            // The builder closes the nearest foreign element of the name
            // (any case) down to the first HTML one.
            let mut i = self.open.len();
            while i > 0 && self.open[i - 1].foreign {
                i -= 1;
                if self.open[i].name.eq_ignore_ascii_case(&name) {
                    while self.open.len() > i {
                        self.pop();
                    }
                    return;
                }
            }
            if i > 0 && self.open[i - 1].name == name {
                while self.open.len() >= i {
                    self.pop();
                }
                return;
            }
        } else if self.open.last().is_some_and(|o| o.name == name) {
            self.pop();
            return;
        }
        if self.any(|o| o.foreign) {
            self.unsure = true;
        }
    }
}

impl TokenSink for Count {
    type Handle = ();

    fn process_token(&mut self, token: Token, _line: u64) -> TokenSinkResult<()> {
        self.made = true;
        if self.refused.is_some() {
            return TokenSinkResult::Continue;
        }
        match token {
            Token::TagToken(t) => {
                self.text = false;
                self.a.tags += 1;
                if self.a.tags > RENDER_NODES_MAX {
                    self.refuse(Refusal::Nodes(self.a.tags));
                    return TokenSinkResult::Continue;
                }
                match t.kind {
                    TagKind::StartTag => return self.start(t),
                    TagKind::EndTag => self.end(t),
                }
            }
            Token::CharacterTokens(t) => {
                self.chars(t.bytes().position(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')), !t.is_empty());
                return TokenSinkResult::Continue;
            }
            Token::NullCharacterToken => {
                self.chars(Some(0), true);
                return TokenSinkResult::Continue;
            }
            Token::CommentToken(_) | Token::DoctypeToken(_) => self.grow(1, 1),
            Token::ParseError(_) => return TokenSinkResult::Continue,
            Token::EOFToken => {}
        }
        self.text = false;
        TokenSinkResult::Continue
    }
}

#[cfg(test)]
#[path = "html_prepass_tests.rs"]
pub(crate) mod tests;
