//! The safety bound on a Markdown source (file-viewer DESIGN §7.2): the
//! tree the kit would build from it, measured, before the kit sees it.
//!
//! The kit parses with `markdown` (vendored, D14) and turns the tree into
//! its own by recursion, a frame or more a level, on whatever thread it
//! parses on: the UI thread, or an executor thread as small as 512 KiB
//! (GCD's). With `panic = "abort"` an overflow ends the desk and no hook
//! runs. So a source is rendered only if its tree, parsed here with the
//! kit's options, is at most [`TREE_DEPTH_MAX`] deep and
//! [`RENDER_NODES_MAX`] nodes, counted with an explicit stack (no
//! recursion) and dropped the same way. The parser itself builds the tree
//! with no recursion a level (tested to 65,536 levels on 512 KiB); only
//! the tree's drop recurses, which [`measure`] does by hand.
//!
//! The pre-pass ([`crate::md_prepass::assess`]) runs first, as a cheap
//! early-out: a source it refuses is never parsed here (a deep one costs
//! the parser time quadratic in its depth). It is not the bound: what it
//! passes is measured.
//!
//! Lone carriage returns are line endings to the parser; [`normalize`]
//! makes them `\n` for the pre-pass, byte for byte (find's ranges and the
//! allowlist's map stay as they are).
//!
//! Memory: while it parses a block's text the parser holds up to about
//! 600 bytes a word of it, and a pair of events for each byte of it that
//! may start an inline construct, which neither cap bounds. So before
//! each parse here, and so before the kit's of the same text (it is
//! handed only what is measured here), what the parse would hold at once
//! is estimated from the text's bytes, the pre-pass's nodes and the
//! pieces of its largest block ([`scratch`], [`block_pieces`]); over [`PARSE_SCRATCH_MAX`] the
//! source is refused, unparsed ([`Refusal::Scratch`]).
//!
//! No dependency on the rest of the desk but the pre-pass: the fuzz target
//! (`fuzz/markdown/`) builds this file as it is.

use std::borrow::Cow;

use markdown::ParseOptions;
use markdown::mdast::Node;

use crate::md_prepass::{self, Refusal};

/// The deepest tree rendered, in tree levels (the root one, each node one
/// below its parent). The kit's parse and conversion of each shape survive
/// at least a quarter past it on the smallest stack in the release build
/// (`scripts/md-survival.py`, which measures each shape's limit in these
/// levels with [`measure`]).
pub const TREE_DEPTH_MAX: usize = 56;
/// The most nodes a tree rendered has.
pub const RENDER_NODES_MAX: usize = md_prepass::RENDER_NODES_MAX;

/// The most a parse of a source rendered holds at once, estimated
/// ([`scratch`]): the transcript parses at most two long sources at a time
/// in a window (`render_policy::Turns`), 64 MiB with both.
pub const PARSE_SCRATCH_MAX: usize = 32 << 20;

/// What a parse of a `len`-byte source of at most `nodes` nodes (the
/// pre-pass's estimate), `pieces` pieces in its largest block
/// ([`block_pieces`]), holds at once, at most: the parser's events, the
/// tree, and the kit's tree made of it (the plan's parse here and the
/// kit's of the same text each hold no more). Measured
/// (`render_policy_tests`).
pub fn scratch(len: usize, nodes: usize, pieces: usize) -> usize {
    SCRATCH_PER_BYTE * len + SCRATCH_PER_NODE * nodes + SCRATCH_PER_PIECE * pieces + SCRATCH_BASE
}

pub const SCRATCH_PER_BYTE: usize = 32;
pub const SCRATCH_PER_NODE: usize = 1536;
pub const SCRATCH_PER_PIECE: usize = 768;
pub const SCRATCH_BASE: usize = 64 << 10;

/// The bytes that may start an inline construct (the vendored parser's
/// text markers, `construct/text.rs`): its text's data ends at each, and
/// one that starts nothing (`{` with MDX off, an `h` that starts no
/// literal) is data of its own, its events held with the rest.
const MARKERS: &[u8] = b"!$&*<HW[\\]_`hw{~";

/// The most pieces a block of `text` has: its words (runs of bytes that
/// aren't ASCII whitespace) and its bytes that may start an inline
/// construct ([`MARKERS`], each a piece of its own), counted
/// between blank lines (only spaces and tabs before the line's end, the
/// parser's blank line: no paragraph, heading or table spans one, so no
/// block has more). The parser holds its events for a block's text while
/// it parses that block, then lets them go; the pre-pass counts no node
/// for most of them.
pub fn block_pieces(text: &str) -> usize {
    let (mut most, mut now, mut blank, mut gap) = (0, 0, true, true);
    for &c in text.as_bytes() {
        match c {
            b'\n' => {
                if blank {
                    now = 0;
                }
                (blank, gap) = (true, true);
            }
            b' ' | b'\t' | b'\r' => gap = true,
            // A form feed parts words, but makes no line blank.
            b'\x0c' => (blank, gap) = (false, true),
            _ => {
                now += usize::from(gap) + usize::from(MARKERS.contains(&c));
                most = most.max(now);
                (blank, gap) = (false, false);
            }
        }
    }
    most
}

/// Whether `source` may be parsed: the pre-pass ([`md_prepass::assess`]),
/// then what its parse would hold ([`scratch`]). Nothing is parsed.
pub fn admit(source: &str) -> Result<md_prepass::Assessment, Refusal> {
    let a = md_prepass::assess(source)?;
    let s = scratch(source.len(), a.nodes, block_pieces(source));
    if s > PARSE_SCRATCH_MAX {
        return Err(Refusal::Scratch(s));
    }
    Ok(a)
}

/// What [`measure`] counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    /// Levels, the root one.
    pub depth: usize,
    pub nodes: usize,
}

/// The options the kit parses the desk's views with: GFM, math, no raw
/// HTML, no front matter, no MDX. A `<`-free source parses alike with raw
/// HTML on (the kit's defaults, a tagless view's).
pub fn options() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o.constructs.html_flow = false;
    o.constructs.html_text = false;
    o
}

/// The kit's options for an inline math span it re-parses as prose (one no
/// plugin claims): math off.
pub fn prose_options() -> ParseOptions {
    let mut o = options();
    o.constructs.math_text = false;
    o.constructs.math_flow = false;
    o
}

/// `text` with each lone `\r` (not before `\n`) a `\n`, as the parser reads
/// it; borrowed if it has none.
pub fn normalize(text: &str) -> Cow<'_, str> {
    let b = text.as_bytes();
    let lone = |i: usize| b[i] == b'\r' && b.get(i + 1) != Some(&b'\n');
    if !(0..b.len()).any(lone) {
        return Cow::Borrowed(text);
    }
    let mut out = b.to_vec();
    for (i, c) in out.iter_mut().enumerate() {
        if lone(i) {
            *c = b'\n';
        }
    }
    // Only ASCII bytes changed: still UTF-8 (else as written, which the
    // parser reads alike: it takes a lone CR for a line ending too).
    Cow::Owned(String::from_utf8(out).unwrap_or_else(|_| text.to_owned()))
}

/// The tree the kit builds from `source`: parsed with [`options`], each
/// inline math span also parsed as prose (as the kit does with one no
/// plugin claims), its levels and nodes added where it is. Counted and
/// dropped with an explicit stack. A parse error is a tree of one node.
pub fn measure(source: &str) -> Tree {
    parse(source).0
}

/// A top-level block of a parse, as the kit's document keeps it: where it
/// starts and its nodes (its own and all below it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub start: usize,
    pub nodes: usize,
}

/// [`measure`], and the tree's top-level blocks: the kit's document's
/// blocks, one a child of the root.
pub fn parse(source: &str) -> (Tree, Vec<Block>) {
    let one = Tree { depth: 1, nodes: 1 };
    let Ok(mut root) = markdown::to_mdast(source, &options()) else { return (one, Vec::new()) };
    let children = root.children_mut().map(std::mem::take).unwrap_or_default();
    let mut blocks: Vec<Block> = children.iter().map(|c| Block { start: c.position().map_or(0, |p| p.start.offset), nodes: 0 }).collect();
    let mut t = one;
    let mut stack: Vec<(Node, usize, usize)> = children.into_iter().enumerate().map(|(i, c)| (c, 2, i)).collect();
    while let Some((mut node, depth, block)) = stack.pop() {
        t.nodes += 1;
        t.depth = t.depth.max(depth);
        blocks[block].nodes += 1;
        if let Node::InlineMath(m) = &node
            && let Some(p) = m.position.as_ref()
            && let Some(literal) = source.get(p.start.offset..p.end.offset)
            && let Ok(prose) = markdown::to_mdast(literal, &prose_options())
        {
            stack.push((prose, depth + 1, block));
        }
        if let Some(children) = node.children_mut() {
            stack.extend(std::mem::take(children).into_iter().map(|c| (c, depth + 1, block)));
        }
    }
    (t, blocks)
}

/// Whether a tree is over a cap: more than [`TREE_DEPTH_MAX`] levels or
/// [`RENDER_NODES_MAX`] nodes.
pub fn over(t: Tree) -> bool {
    t.depth > TREE_DEPTH_MAX || t.nodes > RENDER_NODES_MAX
}

/// Whether `source` (what the parser is handed: normalized, the allowlist
/// applied) is rendered whole: the pre-pass and what its parse would hold
/// first ([`admit`]), then its tree measured. Its tree and top-level
/// blocks.
pub fn check(source: &str) -> Result<(Tree, Vec<Block>), Refusal> {
    admit(source)?;
    let (t, blocks) = parse(source);
    if over(t) {
        return Err(Refusal::Tree { depth: t.depth, nodes: t.nodes });
    }
    Ok((t, blocks))
}

/// Whether a view of the kit's with the text `old` appends `new`
/// (`TextViewState::set_text`): `new` extends a text that is not empty.
pub fn appends(old: &str, new: &str) -> bool {
    !old.is_empty() && new.len() > old.len() && new.starts_with(old)
}

/// What a view of the kit's parses as it is handed a source a piece at a
/// time (a streamed reply), and so what is measured for it.
///
/// Handed a text that extends its own, the kit's view appends
/// (`TextViewState::set_text`, then `push_str`): on an executor thread it
/// parses only its document's last block and what came after, from that
/// block's start to the end, alone, a document of its own; that block
/// becomes the blocks the parse made (gpui-base 0.12.0 `text/state.rs`
/// `parse_content`). That parse is not the whole text's tree. A link or
/// footnote definition above the block is not in it, and the delimiters
/// it confined nest (Shady's review of #176, round 2, P1-R2-1). Its first
/// block need not be one of the whole text's at all: one a later line
/// unmakes (a fence whose info string gains a backtick) stays where the
/// kit split. So each append is measured as the kit will parse it, from
/// its last block as the kit has it, the blocks before it as they were
/// parsed (their nodes counted with it). Two appends the kit parses as
/// one would start where neither was measured from: a view is handed an
/// append only once it has parsed the last one (the transcript waits for
/// it, `turns::Views::plan`). A text handed whole is parsed whole: on the
/// UI thread up to 4 KiB, and then again in the background, which may not
/// have done so when the first append comes and then parses the two
/// whole. Both parses are measured and both states the view may be in are
/// kept (one, once they agree). Each parse has the early-out first
/// ([`md_prepass::assess`]): an append's is what the kit parses of it, so
/// the UI thread scans and parses what the kit does, not the whole text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stream {
    /// The view's document's blocks, in each state it may be in.
    states: Vec<Vec<Block>>,
    /// A text was handed whole last: the first append may be parsed with
    /// it, whole.
    whole: bool,
}

impl Stream {
    /// A view handed a source whole (made with it, or handed one that does
    /// not extend its own): its tree's top-level `blocks` ([`check`]).
    pub fn whole(blocks: Vec<Block>) -> Stream {
        Stream { states: vec![blocks], whole: true }
    }

    /// `source` handed to a view that has its first `fed` bytes (and
    /// parsed them): each parse the kit may make of it measured, and the
    /// states the view may be in after. An append's parse over a cap (the
    /// early-out's or the tree's) is `Streamed`; the whole text's, as
    /// [`check`] refuses it; over [`md_prepass::RENDER_MAX`] bytes, `Large`.
    pub fn append(&self, fed: usize, source: &str) -> Result<Stream, Refusal> {
        if source.len() > md_prepass::RENDER_MAX {
            return Err(Refusal::Large(source.len()));
        }
        let mut states: Vec<Vec<Block>> = Vec::with_capacity(self.states.len() + 1);
        for blocks in &self.states {
            // From its last block; with none, what came after.
            let (kept, from) = match blocks.split_last() {
                Some((last, kept)) => (kept, last.start),
                None => (&blocks[..], fed),
            };
            let Some(part) = source.get(from..) else {
                return Err(Refusal::Streamed { depth: 0, nodes: 0 });
            };
            admit(part).map_err(|r| match r {
                Refusal::Deep { depth, bound } => Refusal::Streamed { depth: depth.max(bound), nodes: 0 },
                Refusal::Nodes(nodes) => Refusal::Streamed { depth: 0, nodes },
                r => r,
            })?;
            let (t, new) = parse(part);
            let nodes = t.nodes + kept.iter().map(|b| b.nodes).sum::<usize>();
            if over(Tree { depth: t.depth, nodes }) {
                return Err(Refusal::Streamed { depth: t.depth, nodes });
            }
            let mut next = kept.to_vec();
            next.extend(new.into_iter().map(|b| Block { start: from + b.start, nodes: b.nodes }));
            if !states.contains(&next) {
                states.push(next);
            }
        }
        if self.whole {
            let (_, blocks) = check(source)?;
            if !states.contains(&blocks) {
                states.push(blocks);
            }
        }
        Ok(Stream { states, whole: false })
    }

    /// A view handed `source`, having been handed `prev` (the source it
    /// was handed and what it made of it), or none: what it makes of it,
    /// each parse it makes measured on `measured` (`source` with its lone
    /// CRs made line endings, [`normalize`]: the same bytes but those, the
    /// same tree). The same text is nothing; one that extends its own an
    /// append ([`appends`]); any other, whole. Whether it appends is the
    /// view's call on what it is handed, so it is made on `source`.
    pub fn hand(prev: Option<(&str, &Stream)>, source: &str, measured: &str) -> Result<Stream, Refusal> {
        match prev {
            Some((old, s)) if old == source => Ok(s.clone()),
            Some((old, s)) if appends(old, source) => s.append(old.len(), measured),
            _ => check(measured).map(|(_, blocks)| Stream::whole(blocks)),
        }
    }

    /// The nodes of its tree: its first state's (a source handed whole:
    /// its tree's).
    pub fn nodes(&self) -> usize {
        self.states.first().map_or(0, |b| b.iter().map(|b| b.nodes).sum())
    }

    /// Where the kit's next append parses from, in each state the view may
    /// be in (none: what comes after).
    pub fn from(&self) -> Vec<Option<usize>> {
        self.states.iter().map(|b| b.last().map(|b| b.start)).collect()
    }
}
