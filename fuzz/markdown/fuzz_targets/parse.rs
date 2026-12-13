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

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data).into_owned();
    let run = std::thread::Builder::new().stack_size(STACK).spawn(move || check(&text));
    if let Err(e) = run.expect("a thread").join() {
        std::panic::resume_unwind(e);
    }
});
