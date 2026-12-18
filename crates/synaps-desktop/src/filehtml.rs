//! An HTML file tab, Rendered (file-viewer DESIGN §7.2 option A, slice 3;
//! §7.4): its counting tree, written as Markdown, then P0's Markdown path
//! as a Markdown file's ([`crate::filemd`]: its assessment, its plan, the
//! kit's parse), and nothing else. Never the kit's HTML path.
//!
//! - **Three phases, one job,** holding its turn throughout, each phase's
//!   reservation admitted before it allocates, and a phase that doesn't
//!   fit shows the Source, saying so (no smaller or skipped step):
//!   1. **Tree and conversion** ([`Convert`], [`scratch`]): the arena and
//!      the converter at once. The arena dies, then what's kept is only
//!      the Markdown written ([`kept`]).
//!   2. **Assessment:** exchanged for P0's ([`assessment`]) as its
//!      landing is handed on ([`crate::filemd`]'s `md_converted`).
//!   3. **Parse:** exchanged for its plan's (`filemd::Job::scratch`), as
//!      a Markdown file's.
//! - **Release is ownership:** each phase's reservation is a
//!   [`Guard`] its memory owns, dropped after it, on whatever thread that
//!   is: a refusal's on the worker; a landing the tab no longer waits for
//!   on the UI thread, with what it carries. Never when the UI stops
//!   wanting it.

use std::sync::Arc;

use synaps_client::transcript::reads::ReadLines;

use crate::filemd;
use crate::html_md::{self, HTML_MD_MAX, Refused};
use crate::html_tree::{self, ALLOC, HTML_ATTRS_MAX, HTML_DEPTH_MAX, HTML_NODES_MAX, HTML_TAG_ATTRS_MAX, HTML_TREE_MAX, Over};
use crate::md_prepass::RENDER_MAX;
use crate::wirefiles;
use crate::work::Guard;

/// The extensions of an HTML file.
pub(crate) const EXTENSIONS: [&str; 2] = ["html", "htm"];

/// Whether `path` names an HTML file (by its extension).
pub(crate) fn html(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && EXTENSIONS.iter().any(|m| ext.eq_ignore_ascii_case(m)))
}

/// The first phase's reservation for a `len`-byte file (≤ [`RENDER_MAX`]):
/// its tree ([`html_tree::reserve`]) and its conversion
/// ([`html_md::reserve`]) at once, as the arena lives while the converter
/// writes; and a read's document, its lines one after another (≤ its
/// result's bytes), which the tree is made from.
pub(crate) fn scratch(len: usize, read: bool) -> usize {
    let len = len.min(RENDER_MAX);
    let tree = html_tree::reserve(len);
    debug_assert!(tree <= HTML_TREE_MAX, "the tree phase's ceiling");
    tree + html_md::reserve() + if read { len + ALLOC } else { 0 }
}

/// What the Markdown written holds, kept from the first phase to the
/// assessment: `len` bytes behind an `Arc`'s two counts, a block.
pub(crate) fn kept(len: usize) -> usize {
    len + 2 * size_of::<usize>() + ALLOC
}

/// The second phase's reservation, for `len` bytes of Markdown: what's
/// kept, and P0's assessment of it ([`filemd::assess_scratch`]).
pub(crate) fn assessment(len: usize) -> usize {
    kept(len) + filemd::assess_scratch(len)
}

/// A tab's job, first: its version's text (a read's lines made a
/// document), and its reservation.
pub(crate) struct Convert {
    pub(crate) text: Arc<str>,
    pub(crate) lines: Option<ReadLines>,
    pub(crate) guard: Guard,
}

/// What a [`Convert`] made.
#[derive(Debug)]
pub(crate) enum Converted {
    /// The Markdown written, and its reservation, now only what it keeps
    /// ([`kept`]); the arena and the converter's scratch are gone.
    Markdown { text: Arc<str>, guard: Guard },
    /// Not written: why. Its tree and its reservation are gone, on the
    /// thread that made them.
    Refused(Refused),
}

impl Convert {
    /// The tree, then the Markdown (on whatever thread runs it), within
    /// its reservation; the tree dropped, then the reservation exchanged
    /// for what's kept, or dropped with it.
    pub(crate) fn run(self) -> Converted {
        let Convert { text, lines, mut guard } = self;
        let written = {
            let doc = lines.map(|l| filemd::document(&text, Some(&l)));
            let arena = html_tree::parse(doc.as_deref().unwrap_or(&text));
            html_md::convert(&arena)
        };
        drop(text);
        match written {
            Ok(md) => {
                let md: Arc<str> = md.into();
                let less = guard.exchange(kept(md.len()));
                debug_assert!(less, "less always fits");
                Converted::Markdown { text: md, guard }
            }
            Err(r) => {
                drop(guard);
                Converted::Refused(r)
            }
        }
    }
}

/// The line an HTML file shows over its Source when its tree or its
/// conversion refuses it: which cap (D10).
pub(crate) fn words(r: Refused) -> String {
    let cap = match r {
        Refused::Over(Over::Large(_)) => format!("over {}", wirefiles::size(RENDER_MAX)),
        Refused::Over(Over::Nul) => "a NUL byte (binary)".into(),
        Refused::Over(Over::Nodes) => format!("over {HTML_NODES_MAX} elements"),
        Refused::Over(Over::Depth) => format!("nested over {HTML_DEPTH_MAX} deep"),
        Refused::Over(Over::Attrs) => format!("over {} of attributes", wirefiles::size(HTML_ATTRS_MAX)),
        Refused::Over(Over::TagAttrs(_)) => format!("a tag of over {HTML_TAG_ATTRS_MAX} attributes"),
        Refused::Over(Over::Pending(_)) => "a tag too long to read".into(),
        Refused::Over(Over::Cmp) => "too much work comparing attributes".into(),
        Refused::Over(Over::Runs(_)) => "too many runs of text in a table".into(),
        Refused::Over(Over::Broken) => "markup the reader can't follow".into(),
        Refused::Long => format!("over {} as Markdown", wirefiles::size(HTML_MD_MAX)),
    };
    format!("not rendered: {cap}; showing the source")
}

#[cfg(test)]
#[path = "filehtml_tests.rs"]
pub(crate) mod tests;
