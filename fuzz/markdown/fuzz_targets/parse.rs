//! The desk's Markdown entry (file-viewer DESIGN §7.2), through the kit:
//! lone CRs made line endings, the raw-HTML allowlist, and the bound
//! (`crates/synaps-desktop/src/md_tree.rs`: the pre-pass as an early-out,
//! then the tree parsed and measured); then, for what it renders, the
//! kit's own parse and conversion (`editor_host::parse_markdown`, with the
//! desk's extensions), on a thread of the smallest stack a desk parse runs
//! on (an executor thread of GCD's, 512 KiB). The oracle is the bound's
//! claim: a rendered tree is at most `TREE_DEPTH_MAX` levels and
//! `RENDER_NODES_MAX` nodes (asserted), and the kit converts it there
//! (a stack overflow is a crash, as in the desk). Built without a
//! sanitizer (`-s none`): frames as the release build has them.
//!
//! Then the text streamed (Shady's review of #176, round 2, P1-R2-1): cut
//! after each byte equal to its first (at most 16 cuts) and handed a piece
//! at a time to a view, as the transcript hands it (`md_tree::Stream`,
//! the transcript's policy: an append only once the last has parsed). The
//! kit is modelled apart (`Kit`: gpui-base 0.12.0 `parse_content`, an
//! append parsed from its document's last block), the first append parsed
//! whole with the text before it when the input's length is odd. For each
//! piece the desk renders, every parse the kit makes is within the caps
//! (asserted) and the kit converts it.
#![no_main]

use std::sync::Arc;

use gpui_base::text::{MarkdownExtensions, editor_host};
use libfuzzer_sys::fuzz_target;

#[path = "../../../crates/synaps-desktop/src/md_prepass.rs"]
#[allow(dead_code)]
mod md_prepass;
#[path = "../../../crates/synaps-desktop/src/md_tree.rs"]
#[allow(dead_code)]
mod md_tree;

const STACK: usize = 512 << 10;

/// The kit's view as it is handed a stream: its document's block starts.
/// An append parses from the last one's start to the end (with none,
/// what came after); that block becomes the parse's blocks.
struct Kit {
    starts: Vec<usize>,
    len: usize,
}

fn roots(text: &str) -> Vec<usize> {
    md_tree::parse(text).1.iter().map(|b| b.start).collect()
}

impl Kit {
    fn whole(text: &str) -> Kit {
        Kit { starts: roots(text), len: text.len() }
    }

    fn append<'a>(&mut self, text: &'a str) -> &'a str {
        let from = self.starts.pop().unwrap_or(self.len);
        self.starts.extend(roots(&text[from..]).into_iter().map(|s| from + s));
        self.len = text.len();
        &text[from..]
    }
}

/// What the kit parses, as the desk would have it rendered: within the
/// caps, and converted.
fn kit_parses(parsed: &str) {
    let t = md_tree::measure(parsed);
    assert!(t.depth <= md_tree::TREE_DEPTH_MAX && t.nodes <= md_tree::RENDER_NODES_MAX, "the kit parses {t:?}");
    let ext = Arc::new(MarkdownExtensions::default().raw_html(false));
    let blocks = editor_host::parse_markdown(parsed, ext);
    assert!(blocks.is_ok(), "{:?}", blocks.err());
}

/// `text` streamed, cut after each byte equal to its first.
fn stream(text: &str, whole_first: bool) {
    let Some(&cut) = text.as_bytes().first() else { return };
    let mut cuts: Vec<usize> = (1..text.len()).filter(|&i| text.as_bytes()[i - 1] == cut && text.is_char_boundary(i)).take(16).collect();
    cuts.push(text.len());
    let mut fed: Option<(String, md_tree::Stream, Kit, bool)> = None;
    for c in cuts {
        // What is measured (lone CRs made line endings, the allowlist
        // applied), and what the view is handed: the text as written, or
        // its rewrite (the kit reads a lone CR as the line ending it is).
        let piece = md_tree::normalize(&text[..c]);
        let rw = md_prepass::rewrite(&piece);
        let measured = rw.as_ref().map_or(piece.to_string(), |r| r.text.clone());
        let source = rw.as_ref().map_or(text[..c].to_string(), |r| r.text.clone());
        let Ok(st) = md_tree::Stream::hand(fed.as_ref().map(|(old, s, _, _)| (old.as_str(), s)), &source, &measured) else {
            fed = None;
            continue;
        };
        let (kit, whole) = match fed.take() {
            Some((old, _, kit, whole)) if old == source => (kit, whole),
            Some((old, _, mut kit, whole)) if md_tree::appends(&old, &source) => {
                if whole && whole_first {
                    kit_parses(&source);
                    (Kit::whole(&source), false)
                } else {
                    kit_parses(kit.append(&source));
                    (kit, false)
                }
            }
            _ => {
                kit_parses(&source);
                (Kit::whole(&source), true)
            }
        };
        fed = Some((source, st, kit, whole));
    }
}

fn check(text: &str) {
    let text = md_tree::normalize(text);
    let rw = md_prepass::rewrite(&text);
    if let Some(r) = &rw {
        // Every range of the source maps inside the rewrite, in order.
        let n = text.len();
        for (a, b) in [(0, n), (0, n / 2), (n / 3, n), (n / 4, n / 2)] {
            let m = r.map(a..b);
            assert!(m.start <= m.end && m.end <= r.text.len(), "{a}..{b} -> {m:?}");
        }
    }
    let source = rw.as_ref().map_or(&*text, |r| r.text.as_str());
    let Ok((tree, _)) = md_tree::check(source) else { return };
    assert!(tree.depth <= md_tree::TREE_DEPTH_MAX && tree.nodes <= md_tree::RENDER_NODES_MAX, "{tree:?}");
    let ext = Arc::new(MarkdownExtensions::default().raw_html(false));
    let blocks = editor_host::parse_markdown(source, ext);
    assert!(blocks.is_ok(), "{:?}", blocks.err());
    drop(blocks);
}

fn run(text: &str) {
    check(text);
    stream(text, text.len() % 2 == 1);
}

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data).into_owned();
    let run = std::thread::Builder::new().stack_size(STACK).spawn(move || run(&text));
    if let Err(e) = run.expect("a thread").join() {
        std::panic::resume_unwind(e);
    }
});
