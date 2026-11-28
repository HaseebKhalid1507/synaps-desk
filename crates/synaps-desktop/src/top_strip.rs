//! The top strip (synaps-cards `docs/blocks.md` v1.3 §6.4, §8.2's D9 row,
//! with B7's `blocks/2`): the one block the agent put `at:"top"`, a note
//! or a status, drawn as a fixed two-line strip over the list in the
//! sticky layer ([`crate::sticky`]). It is a layer, so it reflows nothing:
//! the rows under it keep their places and scroll under it, as they do
//! under the inline band.
//!
//! - **Where.** Across the column, from the list's top. The labels pinned
//!   inline (F8) pin under it; hanging ones keep the gutter beside it.
//!   [`AppView::sticky_inset`] counts it, so a row brought into view (the
//!   walk, a card, a prompt) clears it.
//! - **What.** Two lines, each one line high whatever its content
//!   ([`strip_h`]). Line 1 has the life glyph, the title, the kind and
//!   `rN`, and a status's state word. Line 2 has a status's text, its
//!   detail and its meter, or a note's text. Both ellipsize.
//! - **Look.** The cards-D language (§6.1): square, borderless, read by
//!   its `card_d` fill. The accent spine marks it as living, and a 1 px
//!   `hair` rule sits under it, as under the band, so a block scrolled up
//!   against it doesn't merge with it.
//! - **The pointer.** It takes the pointer but not the wheel, as the inline
//!   band does: nothing hidden under it is clicked or hovered, and the
//!   wheel still scrolls the list. Hovering it shows `unpin · ×` over line
//!   1's end. Each is a painted target, as a header's hover actions are.
//! - **Keys.** The walk reaches it first, in reading order. `p` unpins it,
//!   `x` dismisses it, `u` shows it again (from its tombstone). `e` says
//!   where it's edited: in the transcript, once `p` puts it there.
//! - **Unpinned or dismissed.** `p` is local, a pin of this desk's
//!   presentation ([`crate::presentation`]): the block then draws as a
//!   transcript block at its `Place::Top` anchor's row, and `p` again pins
//!   it back. Dismissed, it draws as its tombstone there, as any block does
//!   ([`AppView::pinned_in`]). Either way the board still holds the strip
//!   for it: unpinning is presentation, never a move.
//! - **The cap of 1** is the board's (B7): a second put on top draws at its
//!   call, marked `op skipped`, and a move there is skipped and logged.
//! - **Motion.** Placement, not motion: it asks for no frame. Its values
//!   glow once when bound, as the row's do (the same keys). Its glyph beats
//!   on the beat layer, which the band's cover leaves it
//!   ([`crate::sticky::Layer`]).

use crate::blocks::Geo;
use crate::theme::Metrics;

/// The strip's lines: two, whatever it holds.
pub(crate) const STRIP_LINES: usize = 2;

/// Its padding above and below its lines.
fn pad_y(m: &Metrics) -> f32 {
    (6. * m.r).round()
}

/// The strip's height at metrics `m`: its two lines and their padding
/// (the rule under it is 1 px more).
pub(crate) fn strip_h(m: &Metrics) -> f32 {
    Geo::of(m).line * STRIP_LINES as f32 + 2. * pad_y(m)
}

// STUB (fail-first): nothing draws it yet.

#[cfg(test)]
mod tests {
    // Not `super::*`: that brings in gpui's `test` attribute through `gpui_kit::*`.
    use super::{Geo, strip_h};
    use crate::theme::Metrics;

    /// Fixed: two lines and their padding, at every text step.
    #[test]
    fn the_strip_is_two_lines_high_at_every_text_step() {
        for step in crate::theme::TEXT_STEPS {
            let m = Metrics::at(step);
            let g = Geo::of(&m);
            assert_eq!(strip_h(&m), 2. * g.line + 2. * (6. * m.r).round(), "{step}");
            assert!(strip_h(&m) <= 2. * g.head, "{step}: under two headers");
        }
    }
}
