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

`page_text::row_charge` is an upper bound, checked against the heap (`page_text_tests::b_the_charge_covers_the_heap`). Each kept row's charge is:

- GPUI's `LineLayout` in its `Arc`;
- its run and glyph arrays at their capacity;
- GPUI's line-cache key and the key's map slots, which a held layout keeps alive (`line_layout.rs:478-487`);
- the text, counted twice: our key's copy and the cache key's;
- each allocation at glibc's block size (an 8-byte header, 16-byte steps, 32 bytes at least).

Each block's row container is charged too. Storage shared between pages is charged to every page that holds it, so every sum is an upper bound.

A released row stays charged as *retiring* until GPUI's cache lets it go: until its layout is freed, or for two draws, after which anything still holding it is GPUI's own per-frame use or another page's kept row, charged there.

## Lifetime and invalidation

- **Lazy, and only during a draw:** a row is shaped and kept in the draw that lays it out. A page never drawn keeps nothing. Nothing is shaped in the background.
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
