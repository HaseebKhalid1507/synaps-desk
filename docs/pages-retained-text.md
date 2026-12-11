# Agent pages: retained shaped text (R3 optimisation step B)

SPEC §8.4's retained-text row, recorded with the code that enforces it (`crates/synaps-desktop/src/page_text.rs`). The SPEC itself (`agent-pages/SPEC.md`) carries the same row. No other §8.4 number changes.

**Approval:** Haseeb, 2026-12-10 15:48 EST, card `cdo0paz` ("Approve the extra memory"). This is route 2 of Shady's B preconditions (`review-pr-desk159-shady.md`, "Diagnostic and experiment C", §5), at exactly his proposed numbers.

## The row

| Part | Steady | Peak | Enforced, or an estimate |
|---|---|---|---|
| **Retained shaped text** (step B), a page's block rows' line layouts, kept by the page | ≤ 256 KiB a loaded page. ≤ 3.25 MiB a window for all its 13 loaded pages (9 shown, 4 hidden): the hidden pages' text is inside that, not on top | ≤ 512 KiB a page while it replaces its text (the old and the new). ≤ 3.5 MiB a window: one extra replacement allocation of ≤ 256 KiB at a time | Enforced, by refusal (`PageText::admit`). The charge is each kept row's whole graph (below). Over the envelope, a row is refused, or a hidden page is evicted (the one shown longest ago first), and the row is shaped GPUI's normal way. Text is never truncated, and there is no exemption |

## The totals it revises

With retained text on, these sums replace the ones in §8.4's table. The rows above them in §8.4 are unchanged.

| Total | Steady | Peak |
|---|---|---|
| A loaded page, its own | ≤ 1.25 MiB (1 + 0.25) | ≤ 2.5 MiB (2 + 0.5) |
| One page alone in a window, with the window's jobs | ≤ 1.25 MiB | ≤ 5.7 MiB (5.2 + 0.5) |
| Pages loaded in a window (9 shown, 4 hidden) | ≤ 16.25 MiB (13 + 3.25) | ≤ 24.7 MiB (21.2 + 3.5) |

The window's peak assumes the single replacement allowance is really enforced. It is: `WindowText::token` gives it to one page at a time. These are allocation limits, not measured usage, and they don't guarantee that a full page's text fits. When it doesn't, the misses are reported, and the budget doesn't grow.

## What is charged

The ledger (`page_text.rs`) is every allocation B makes or holds alive, each at the allocator's block. Nothing B owns or pins is outside it (Shady's B-P2-1, `review-pr-desk159-shady.md`, "Experiment B (#173 e797df4)").

| What | Whose ledger | When |
|---|---|---|
| The window's own `WindowText` (its counters, the retiring counters, in its `Rc`) | the window's | from the window's start (the one term not admitted: one a window) |
| The window's list of its pages, at its capacity | the window's | admitted as it grows (doubling, with the old list beside the new in the peak); freed when its last page closes |
| A page's own `PageText` (its counts and retiring counters in it, in its `Rc`) | its page's, in the window's sum | admitted when the page is made; a page with no room for it keeps nothing. Freed as the page closes (it takes itself out of the window's list) |
| A page's block list, at its capacity | its page's | admitted with its first kept row, made at once at the page's block count; freed when the page lets all its text go |
| A block's row list, at its capacity | its page's | admitted with the row that makes it; a list too short is released and made again at the new count (never grown beside its old self); a trimmed list keeps its room (charged) until the block is emptied |
| A block's style: the font's family (in an `Arc`), its features' and fallbacks' lists in their `Arc`s at their capacity, and each name at its capacity | its page's | admitted with the block's first row under it; a style only asked about is never kept; freed when the block is emptied |
| A kept row: GPUI's `LineLayout` in its `Arc`, its run and glyph arrays at their capacity, GPUI's line-cache key and its map slots (which a held layout keeps alive, `line_layout.rs:478-487`), the text twice (ours and the key's) | its page's | admitted before it is kept |
| A released row | the window's retiring sum, and its page's while the page lives | for exactly two draws (the turnover), freed or not. Two counters a page and two a window hold it: there is no per-row bookkeeping to grow |

- **Shared storage** (a style's lists, a row's text) is charged to every holder, so every sum is an upper bound.
- **Admitted before it is made.** A page's steady room (256 KiB) counts its own block, lists, styles and rows. The window's (3.25 MiB) counts its own block, its list, and every page's. The peaks (512 KiB a page, 3.5 MiB a window, one replacement allowance) count the retiring rows and, while the window's list grows, its old list too.
- **The allocator.** Each block is glibc's on 64-bit Linux: an 8-byte header, 16-byte steps, 32 bytes at least (`page_text::block`). That is a model of glibc's malloc, not a proof for every allocator; other platforms' allocators round differently. The tests witness the ledger with what the allocator was asked for (requested bytes, which any allocator holds at least), not with the model.
- **Inline fields** added to existing structures are the owners' and not in B's ledger: a pointer in the app's view (`page_text`), one in each page and each block (`Option<Rc<PageText>>`), the gate's `retain` flag. On the stand-in page that is 8 + 24 × 8 bytes, inside the page's own row.
- **GPUI's frame caches** keep the capacity their busiest frame needed. A held row's map slots are charged while B holds it. After release, the maps' capacity is GPUI's own, sized by the lines in a frame, as it is with B off (where the same rows fill the wrapped-line maps instead).

### The ledger's witnesses

The test binary's counting allocator (`crate::heap`), never the charge's formula, checks the ledger (`page_text_tests::b_witness_*`; each row's text and layout are made just before they are handed over, and the test keeps no other hold of them):

| Witness | Held (requested) | Ledger |
|---|---|---|
| A window and a page that keeps nothing | 384 B | 416 B |
| 64 pages, then 63 closed, then the turnover | ≤ the ledger at every step | |
| A row under a style whose fallbacks' list has 384 KiB of room | 384 B (the row and its style refused) | 416 B |
| A style only asked about, then let go of by its caller | ≤ the ledger | |
| A row kept under a style that owns its heap (its family's own text, a fallbacks' list with room for 256 names), the caller's copy let go of | 6,985 B | 7,504 B |
| 256 rows replaced 8 times, then released and the turnover | 384 B | 416 B |
| The most held at once while a block grows 4 → 3000 rows and is trimmed, a page replaces its text, 13 pages fill the window and a hidden one is evicted for a 14th | 3,275,216 B | the ledger's peak 3,533,968 B |

On `e797df4` (before this ledger) the first five failed: 416 held against 0 charged, 394,089 against 752, 8,692 against 0 after the turnover.

In a real window, the cycles of edits, hides, shows, page swaps and closes leave the window's ledger at its own block with nothing retiring after every cycle, every kept layout freed, and the heap grows by 536 bytes over three cycles once the app's and GPUI's maps have grown (`b_cycles_return_to_baseline`, at most 4 KiB allowed).

### What fits under the whole ledger

The envelope doesn't grow; what doesn't fit is refused and shaped GPUI's way.

| Page | Kept | Its ledger |
|---|---|---|
| The stand-in page at the caps (24 blocks, 264 rows; the test kit's fonts and the platform's alike) | 264 of 264 | 258,464 B of 262,144 (98.6%) |
| Pages whose values run to five digits (9 + 4 in one window) | 252 of 264 each (12 refused) | 262,112 B |
| A page of 576 long rows | 19 of 576 | 261,616 B |
| Nine shown and four hidden pages in one window | | the window 3,371,488 B of 3,407,872 |

## Lifetime and invalidation

- **Lazy, and only during a draw:** a row is shaped and kept in the draw that lays it out. A page never drawn keeps no text (only its own block, charged). Nothing is shaped in the background.
- **Page-owned:** the text belongs to the page incarnation (`Page::text`). A page made again starts empty.
- **Released when:**
  - a row's text or its key changes;
  - a block has fewer rows;
  - a block's rows stop being plain (an underline, a strikethrough, a background, an alignment other than left);
  - the page closes (drops);
  - a hidden page is evicted;
  - for every page, the font database's generation changes (`fonts::generation`, counted at the app's only add, `fonts::register`), or the window's scale changes.
- **The key:**
  - the font (family, features, fallbacks, weight and style);
  - the font size in pixels, after rem;
  - the font generation;
  - the window's scale;
  - each row's text.

  The rows don't wrap and aren't truncated, so wrap width, line clamp and forced width aren't inputs (GPUI's key has them as none).
- **Paint state** is read fresh at every layout, never kept: the colour, the line height and baseline, the row's place and its clip.

## What B claims, and what it doesn't

B claims less shaping on a **retained `page:switch`**: the kept page shown again after other draws. With B off, the page shown again shapes all 264 of its block rows; with B on it shapes none (`page_text_tests::b_the_kept_page_shown_again_shapes_no_block_row`).

B doesn't claim less repeated shaping of unchanged rows during fresh updates. The test kit shows none to save: while the page is on screen, GPUI carries a laid-out view's line layouts from frame to frame, so a fresh layout of unchanged rows shapes none of them with B off either (`b_a_fresh_layout_of_unchanged_rows_shapes_none`). B only replaces GPUI's cache lookups there.

B claims nothing for `first_new`, `first_same` or `first_cold`, which are new pages and start empty by design, and nothing for I6 (replay).
