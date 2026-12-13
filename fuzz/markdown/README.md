# Markdown parser survival (file-viewer DESIGN §7.2)

The desk renders Markdown through the GPUI kit, which parses with the
vendored `markdown` 1.0.0 (`vendor/markdown/`, its fixes in `PATCHES.md`).
The release build has `panic = "abort"`: a parser panic or a stack overflow
ends the desk. Two harnesses run the corpus here.

## `corpus/`

- `spec-NNN.md`: the 652 CommonMark spec examples (markdown-rs
  `tests/commonmark.rs`).
- `shady-r2-01.md`: Shady's R2-01 input (`a\n===\n---\nb\n===`).
- `gh*.md`, `pr287-*.md`: the inputs of the upstream panic reports and test
  PRs (#22, #23, #31, #79, #205–#211, #213, #263, #275, #286, #288, and
  PR #287's ten).
- `gh280-*.md` and `deep-*.md`, `bound-*.md`, `nodes-over-cap.md`: the deep
  shapes (#280's image label, block quotes, lists, brackets, emphasis,
  footnotes, the shape that fools the pre-pass's model) at the caps and at
  twice them.
- `html-*.md`, `allowlist*.md`: raw HTML (shown as text, D13), the
  `<div></span>` family, and the allowlist's tags.
- `images.md`, `links.md`: what the render policy refuses.

`corpus.py` writes the hand-made ones.

## The release-profile run

    cargo build --release -p synaps-desktop
    scripts/md-survival.py target/release/synaps-desktop

Each file in a child process of the shipped binary
(`synaps-desktop --md-survival`): the allowlist, the pre-pass, the kit's
parse and tree, on a 512 KiB thread (an executor thread of GCD's, the
smallest a parse runs on). Each must exit cleanly with a tree, or, over a
cap, as text.

Safe mode end to end: build the desk in release without the
`[patch.crates-io]` (the unpatched 1.0.0), then

    scripts/md-survival.py target/release/synaps-desktop --safe-gate UNPATCHED_BIN

Shady's input aborts the unpatched build and leaves the marker; the next
launch draws Markdown as text.

## The fuzz target

    cargo +nightly fuzz run --fuzz-dir fuzz/markdown parse corpus-run -- -max_len=16384

`fuzz_targets/parse.rs`: the allowlist and the pre-pass
(`crates/synaps-desktop/src/md_prepass.rs`), then `to_mdast` with the
desk's options (GFM, math, raw HTML off) and without math, for what the
pre-pass passes, on a 512 KiB thread. A crash found joins `corpus/`, with
its fix in `vendor/markdown/`.
