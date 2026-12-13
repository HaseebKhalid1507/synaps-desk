//! The desk's Markdown entry up to the parser (file-viewer DESIGN §7.2):
//! the raw-HTML allowlist and the complexity pre-pass
//! (`crates/synaps-desktop/src/md_prepass.rs`), then, for what they pass,
//! `markdown::to_mdast` with the options the kit uses for the desk's views
//! (GFM, math, raw HTML off, MDX off) and, as the kit re-parses an unclaimed
//! math span, without math. On a thread of the smallest stack a desk parse
//! runs on (an executor thread of GCD's, 512 KiB): a stack overflow is a
//! crash, as in the desk.
#![no_main]

use libfuzzer_sys::fuzz_target;
use markdown::{ParseOptions, to_mdast};

#[path = "../../../crates/synaps-desktop/src/md_prepass.rs"]
#[allow(dead_code)]
mod md_prepass;

const STACK: usize = 512 << 10;

fn desk() -> ParseOptions {
    let mut o = ParseOptions::gfm();
    o.constructs.math_text = true;
    o.constructs.math_flow = true;
    o.constructs.html_flow = false;
    o.constructs.html_text = false;
    o
}

fn prose() -> ParseOptions {
    let mut o = desk();
    o.constructs.math_text = false;
    o.constructs.math_flow = false;
    o
}

fn check(text: &str) {
    let rw = md_prepass::rewrite(text);
    if let Some(r) = &rw {
        // Every range of the source maps inside the rewrite, in order.
        let n = text.len();
        for (a, b) in [(0, n), (0, n / 2), (n / 3, n), (n / 4, n / 2)] {
            let m = r.map(a..b);
            assert!(m.start <= m.end && m.end <= r.text.len(), "{a}..{b} -> {m:?}");
        }
    }
    let source = rw.as_ref().map_or(text, |r| r.text.as_str());
    if md_prepass::assess(source).is_err() {
        return;
    }
    for opts in [desk(), prose()] {
        let tree = to_mdast(source, &opts);
        assert!(tree.is_ok(), "{tree:?}");
        drop(tree);
    }
}

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data).into_owned();
    let run = std::thread::Builder::new().stack_size(STACK).spawn(move || check(&text));
    if let Err(e) = run.expect("a thread").join() {
        std::panic::resume_unwind(e);
    }
});
