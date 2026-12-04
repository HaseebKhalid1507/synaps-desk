//! Usage's motion on the beat layer (Ledger animated,
//! `usage-animated/NOTES.md`): the page is drawn once at rest, exactly as
//! the static one; what moves is painted over that frame by the layer, on
//! the layer's own frames, and only while it moves. The pane records where
//! things are as it paints (its bands, its charts, its figures, its
//! header's rule); a change it draws starts an effect, a pure function of
//! the motion clock from then on.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::*;

use crate::motion::Level;
use crate::usage::Band;

/// A figure's place on the page: its band, the band folded or open, and
/// its order among the band's figures as they paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FigKey {
    pub band: Band,
    pub shut: bool,
    pub ord: u16,
}

/// What the board the pane draws is, against the one it drew before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Landed {
    /// The same board.
    Same,
    /// The first board drawn (none before): the arrival.
    Arrival,
    /// Another range or host.
    Regrow,
    /// A read of the same range and host.
    Refresh,
}

/// Tests: what one layer paint painted of Usage's (logged only when it
/// painted something).
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct FxPaint {
    pub at: Option<Instant>,
    /// A band's curtain: its left edge (px into the band).
    pub curtains: Vec<(Band, f32)>,
    /// A band of a sweep's head: its right edge (px into the band), its colour.
    pub heads: Vec<(Band, f32, Hsla)>,
    /// A curtain's or a print's lip: where, its colour.
    pub lips: Vec<(Band, f32, Hsla)>,
    /// A chart painted growing: its band, its least grown column (0..1).
    pub charts: Vec<(Band, f32)>,
    /// A band printing: its cover's top (px into the band), its lip's colour.
    pub prints: Vec<(Band, f32, Hsla)>,
    /// A lit figure: its key, its text, its light (k), its wash, its text's colour.
    pub lights: Vec<(FigKey, SharedString, f32, Hsla, Hsla)>,
    /// A band of the refresh comet: its left (px along the column), width, colour.
    pub comet: Vec<(f32, f32, Hsla)>,
    /// Every cover's colour.
    pub covers: Vec<Hsla>,
}

/// Usage's effects and what they are painted over.
#[derive(Default)]
pub(crate) struct UsageFx {
    /// What a figure showed when it was last drawn.
    seen: RefCell<HashMap<FigKey, SharedString>>,
    shown: Cell<bool>,
    /// Lit figures' layouts made (tests: one a figure, not a frame).
    pub(crate) layouts: Cell<u64>,
    /// Frames asked at the display's rate, and timers (tests, the bench).
    pub(crate) asked_frames: Cell<u64>,
    pub(crate) asked_ticks: Cell<u64>,
    #[cfg(test)]
    pub(crate) log: RefCell<Option<Vec<FxPaint>>>,
}

impl UsageFx {
    /// The pane begins to draw: `landed` says what its board is against
    /// the last drawn; `loading`, the store is being read.
    pub(crate) fn pane_render(&self, landed: Landed, loading: bool, now: Instant, level: Level) {
        let _ = (landed, loading, now, level, &self.seen);
    }

    /// A band folded (`open`: opened) by hand.
    pub(crate) fn folded(&self, band: Band, open: bool, now: Instant, level: Level) {
        let _ = (band, open, now, level);
    }

    /// Usage is on screen (its pane drawn in this window).
    pub(crate) fn set_shown(&self, on: bool) {
        self.shown.set(on);
    }

    /// The layer's paint of Usage's effects at `now`, and when it next
    /// changes (`now` or earlier: the next frame).
    pub(crate) fn paint(&self, window: &mut Window, cx: &mut App, now: Instant, level: Level) -> Option<Instant> {
        let _ = (window, cx, now, level);
        None
    }
}

/// A figure on the page (`text`, drawn by `el`): recorded where it paints,
/// so a change to it is lit.
pub(crate) fn lit(fx: &std::rc::Rc<crate::motion::Motion>, band: Band, shut: bool, text: impl Into<SharedString>, el: Div) -> Div {
    let _ = (fx, band, shut, text.into());
    el
}
