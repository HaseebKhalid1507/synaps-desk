# `markdown` 1.0.0, vendored with its panic fixes

synaps-desk renders Markdown through the GPUI kit, which parses with
`markdown` (markdown-rs) 1.0.0, the newest release (2025-04-23); upstream
has had no commit since. The desk's release build has `panic = "abort"`, so
the kit's `catch_unwind` around the parser does nothing there: a parser
panic ends the desk. This copy is upstream 1.0.0 (crates.io, checksum
`a5cab8f2…1deb`) plus a fix for every open upstream panic report that
reproduces under the desk's options (GFM, math, raw HTML off, MDX off).
Nothing else goes in. It is patched in by path from the workspace
`Cargo.toml` (`[patch.crates-io]`), keeps the version 1.0.0 and the MIT
licence (`license`), and goes once a release carries every fix
(file-viewer DESIGN §7.2, D14).

Left out of the crates.io package: its dev-dependencies (none is built
here).

## Fixes

| # | Upstream | Panic (1.0.0, release) | Fix | Source |
|---|---|---|---|---|
| 1 | #22, #31, #208, #210, #275 (the mechanism DESIGN §7.2 cites); Shady's R2-01 input | `Cannot push to non-parent` (`to_mdast.rs:193`), `at least one buffer should exist` (`to_html.rs:197`): an underline that follows no paragraph moves into the next one, whose own underline then makes a heading from the `Enter:Paragraph` the move removed | `construct/heading_setext.rs`: the heading takes the moved underline's start | PR #287, as proposed (8 lines) |
| 2 | #263 | `called Option::unwrap() on a None value` (`subtokenize.rs:218`) on an email address in an image title that spans lines, with GFM | `construct/gfm_autolink_literal.rs`: linked data (string content, such as a title) is not searched for literals | PR #263, as proposed |
| 3 | #79, #207, #209, #211 | `expected link` (`subtokenize.rs:149`): a title or label with a space before a line ending | `subtokenize.rs` (`divide_events`): a link's new index is computed from the event's own index, not from the previous link's plus 2. The whitespace resolver puts a `SpaceOrTab` between the two (`a ␊`), so the chain pointed at it | Ours, to offer upstream |
| 4 | #23 | `mismatched (non-jsx): ListUnordered / ListOrdered` (`to_mdast.rs:1817`) on `*\t~~~\n1.` | `construct/list_item.rs`: a list item ends at its own exit. `skip::opt` went on over the next item when nothing was between them (unclosed fenced code keeps the line ending), so two lists with other markers overlapped | Ours, to offer upstream |

## Checked and left alone

These open reports don't reproduce under the desk's options, or aren't a
panic:

- **MDX only** (MDX is off): #139, #219, #225, #265, #289.
- **Raw HTML only** (raw HTML is off in every desk Markdown view, D13):
  #206 (`<![C&#;`).
- **Not a panic in release:** #213 (`---` then a list): no panic in
  release or with overflow checks, before or after these fixes. #205
  (positions that don't envelop) returns `Ok`; the desk's corpus run
  covers what the kit does with it.
- **Stack depth:** #226 (deep trees overflow the stack when dropped,
  cloned or compared) and #280 (deeply formatted image labels): bounded by
  the desk, not the parser. The desk parses a source itself before the kit
  does and measures its tree with an explicit stack, dropping it the same
  way (`crates/synaps-desktop/src/md_tree.rs`); over `TREE_DEPTH_MAX`
  levels it is text. The parser builds the tree with no recursion a level
  (65,536 levels on 512 KiB). `scripts/md-survival.py` bisects how deep
  each shape's tree may be, with no pre-pass, on the smallest stack in the
  release build, and requires 1.25 x `TREE_DEPTH_MAX`. #280's shape is in
  the corpus at the cap, at twice the cap and as reported (1000 runs).
- **Time, not a panic:** #227 (blank lines parse in quadratic time: 128 KB
  in 4 s). Deep containers and long delimiter runs do as well (16 KiB of
  `>` in 2 s). The pre-pass refuses deep markup and over `RENDER_NODES_MAX`
  nodes before anything is parsed, lone CRs counted as the line endings
  they are; what it lets through is parsed twice (the bound's and the
  kit's), at most `RENDER_MAX` bytes.
- **In the corpus, no panic with these fixes:** #286 and #288 (their
  inputs are `gh286-*.md` and `gh288-*.md`; the release-profile run parses
  them).
- **Not used by the desk:** #271 (`mdast_util_to_markdown`).

## Proof

- Every input of these reports is in `fuzz/markdown/corpus/` (desk repo).
  The release-profile survival run (`scripts/md-survival.py`) parses each in
  the shipped desk binary (`panic = "abort"`) and requires a clean exit and
  a tree.
- Upstream's own test suite at 1.0.0, with these fixes and the reports'
  inputs as tests (`upstream-tests.diff`, against upstream's
  `tests/fuzz.rs`), passes: 127 passed, 0 failed, 11 ignored. Its MDX and
  serde tests are left out: they need `swc_core`, which no longer builds
  against today's `serde`, and the desk has MDX off.
- The desk's fuzz target (`fuzz/markdown/`) runs `to_mdast` with the desk's
  options.
