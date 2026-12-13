//! Markdown before its parser (file-viewer DESIGN §7.2, D13), with no
//! parser: one pass over the bytes a block at a time, no recursion, and no
//! allocation but the answer's.
//!
//! - **[`assess`]**, the complexity pre-pass. A source the parser would
//!   build too big or too deep a tree from opens as text instead
//!   ([`Refusal`]): with `panic = "abort"` a stack overflow in the parser,
//!   its drop, or the kit's recursive conversion ends the desk, and no
//!   handler catches one. It counts lines, container depth in tree levels
//!   (a block quote or footnote definition one, a list item two: its list
//!   and itself, and two more each two columns of indentation before it),
//!   and bracket and emphasis-delimiter nesting per block, a
//!   delimiter run of n characters as n levels (`![` `**`×n `x` `**`×n
//!   `](y)` nests 2n deep: upstream #280's shape). Two measures, each with
//!   its cap:
//!   - **depth**, [`RENDER_DEPTH_MAX`]: the nesting as the parser would see
//!     it, closers closing (code spans and escapes skipped, flanking as
//!     CommonMark says). Close to the tree, but a model of the parser.
//!   - **bound**, [`NEST_MAX`]: an upper bound that needs no model of how
//!     the parser pairs. Nothing is skipped (code spans and escapes count),
//!     and the nesting at a place is at most what opened before it and can
//!     close after it, per kind, summed. All it takes from CommonMark is
//!     what no pairing reads otherwise: a delimiter run followed by
//!     whitespace opens nothing, one preceded by whitespace closes nothing,
//!     `_` between letters or digits does neither, and `]` closes a link
//!     only before `(` unless the text has a definition (`]:`). Whatever
//!     the parser does, its tree is no deeper. The kit's parse and tree
//!     survive a quarter past [`NEST_MAX`] on the smallest stack in the
//!     release build, each shape that reaches it (`scripts/md-survival.py`
//!     finds each one's limit: emphasis, the dearest a level, 160 on Linux
//!     x86-64 and 142 on Windows; 256 overflowed). The bound is loose on a
//!     long block: a paragraph of more than about 70 bold and italic pairs,
//!     or a table of more than about 100 bold cells, is over it, and shows
//!     as text.
//! - **[`rewrite`]**, the raw-HTML allowlist (D13). Raw HTML is off in the
//!   desk's Markdown, so a tag shows as the text it is. A few that agents
//!   write become their Markdown: `<br>` a hard break, `<kbd>x</kbd>` code,
//!   `<b>`/`<strong>` and `<i>`/`<em>` emphasis, `<summary>x</summary>` a
//!   bold line, and `<details>`, `<u>`, `<sub>` and `<sup>` go, their text
//!   kept. A pair is on one line; one without its other half stays as
//!   written. Nothing else is touched: code (fenced, indented, spans),
//!   escaped tags, and every other tag stay as written. Unsure, it leaves the tag:
//!   showing `<br>` is the safe way to be wrong.
//!
//! No dependency on the rest of the desk: the fuzz target
//! (`fuzz/markdown/`) builds this file as it is.

use std::ops::Range;

/// The largest Markdown source rendered (bytes).
pub const RENDER_MAX: usize = 1 << 20;
/// The most nodes the tree may have, by an upper estimate.
pub const RENDER_NODES_MAX: usize = 50_000;
/// The deepest the tree may be, by the parser's model ([`Assessment::depth`]).
pub const RENDER_DEPTH_MAX: usize = 64;
/// The deepest the tree may be, by the upper bound ([`Assessment::bound`]).
pub const NEST_MAX: usize = 112;

/// Why a source is shown as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Over [`RENDER_MAX`] bytes.
    Large(usize),
    /// Over [`RENDER_NODES_MAX`] nodes (the estimate).
    Nodes(usize),
    /// Over [`RENDER_DEPTH_MAX`] ([`Assessment::depth`]) or [`NEST_MAX`]
    /// ([`Assessment::bound`]).
    Deep { depth: usize, bound: usize },
}

/// What [`assess`] counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Assessment {
    pub lines: usize,
    /// The tree's nodes, an upper estimate.
    pub nodes: usize,
    /// Its depth, as the parser would nest it.
    pub depth: usize,
    /// Its depth, an upper bound.
    pub bound: usize,
}

/// What is added to a block's nesting for the nodes round it: the root, a
/// paragraph or heading, a table's row and cell, a text leaf.
const FRAME: usize = 4;

/// Not yet counted (red).
pub fn assess(text: &str) -> Result<Assessment, Refusal> {
    Ok(count(text.as_bytes()))
}

/// Not yet counted (red).
pub fn count(_b: &[u8]) -> Assessment {
    Assessment::default()
}

/// Not yet (red).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    Item,
    Heading,
    Fence,
}

/// Not yet (red).
fn starts(_line: &[u8]) -> Option<Start> {
    None
}

/// Not yet (red).
#[derive(Debug, Default, PartialEq, Eq)]
struct Prefix {
    markers: usize,
    indent: usize,
    end: usize,
    list: bool,
    levels: usize,
}

/// Not yet (red).
fn prefix(_line: &[u8]) -> Prefix {
    Prefix::default()
}

/// Not yet (red).
fn info_ok(_content: &[u8], _fence: (u8, usize)) -> bool {
    true
}

/// Not yet (red).
fn specials(_b: &[u8]) -> usize {
    0
}

/// Not yet (red).
fn kind(_c: u8) -> Option<usize> {
    None
}

/// Not yet (red).
fn bounded(_b: &[u8], _defs: bool) -> usize {
    0
}

/// Not yet (red).
fn modelled(_b: &[u8]) -> usize {
    0
}

/// Not yet (red).
fn code_spans(_b: &[u8]) -> Vec<Range<usize>> {
    Vec::new()
}

/// `text` with its allowlisted tags made Markdown, and where each change is
/// (to map a range of `text` into it: [`Rewritten::map`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewritten {
    pub text: String,
    /// Each change: its bytes in `text`, and in the rewritten text.
    pub edits: Vec<(Range<usize>, Range<usize>)>,
}

impl Rewritten {
    /// Not yet mapped (red).
    pub fn map(&self, r: Range<usize>) -> Range<usize> {
        r
    }
}

/// Not yet rewritten (red).
pub fn rewrite(_text: &str) -> Option<Rewritten> {
    None
}

#[cfg(test)]
#[path = "md_prepass_tests.rs"]
mod tests;
