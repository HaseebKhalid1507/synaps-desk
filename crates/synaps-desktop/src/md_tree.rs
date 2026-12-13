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
//! No dependency on the rest of the desk but the pre-pass: the fuzz target
//! (`fuzz/markdown/`) builds this file as it is.

use std::borrow::Cow;

use markdown::ParseOptions;
use markdown::mdast::Node;

use crate::md_prepass::{self, Assessment, Refusal};

/// The deepest tree rendered, in tree levels (the root one, each node one
/// below its parent). The kit's parse and conversion of each shape survive
/// at least a quarter past it on the smallest stack in the release build
/// (`scripts/md-survival.py`, which measures each shape's limit in these
/// levels with [`measure`]).
pub const TREE_DEPTH_MAX: usize = 56;
/// The most nodes a tree rendered has.
pub const RENDER_NODES_MAX: usize = md_prepass::RENDER_NODES_MAX;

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
    // Only ASCII bytes changed: still UTF-8.
    Cow::Owned(String::from_utf8(out).unwrap_or_default())
}

/// The tree the kit builds from `source`: parsed with [`options`], each
/// inline math span also parsed as prose (as the kit does with one no
/// plugin claims), its levels and nodes added where it is. Counted and
/// dropped with an explicit stack. A parse error is a tree of one node.
pub fn measure(source: &str) -> Tree {
    let Ok(root) = markdown::to_mdast(source, &options()) else { return Tree { depth: 1, nodes: 1 } };
    let mut t = Tree::default();
    let mut stack = vec![(root, 1usize)];
    while let Some((mut node, depth)) = stack.pop() {
        t.nodes += 1;
        t.depth = t.depth.max(depth);
        if let Node::InlineMath(m) = &node
            && let Some(p) = m.position.as_ref()
            && let Some(literal) = source.get(p.start.offset..p.end.offset)
            && let Ok(prose) = markdown::to_mdast(literal, &prose_options())
        {
            stack.push((prose, depth + 1));
        }
        if let Some(children) = node.children_mut() {
            stack.extend(std::mem::take(children).into_iter().map(|c| (c, depth + 1)));
        }
    }
    t
}

/// Whether `source` (what the parser is handed: normalized, the allowlist
/// applied) is rendered: the pre-pass first, then its tree measured.
pub fn check(source: &str) -> Result<(Assessment, Tree), Refusal> {
    let a = md_prepass::assess(source)?;
    let t = measure(source);
    if t.depth > TREE_DEPTH_MAX || t.nodes > RENDER_NODES_MAX {
        return Err(Refusal::Tree { depth: t.depth, nodes: t.nodes });
    }
    Ok((a, t))
}
