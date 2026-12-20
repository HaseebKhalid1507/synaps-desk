//! app-control's scoped cut (DESIGN v4.1 §4.4 "Cuts (R3-4)", §6 D1): the
//! regions of a window an agent change cuts. A change arms its regions
//! ([`AppView::cut`]); the next frame drawn takes them, and each region's
//! site draws them under [`crate::motion::Motion::cut_scope`]:
//! - the panes' layout ([`Cut::layout`]): a split's, a close's or a
//!   layout's flight lands (`AppView::pane_flight_frame`);
//! - a side panel ([`Cut::panels`]): its flight lands, and a panel tied
//!   to it lands with it (`AppView::panel_frame`, `tied_frame`);
//! - a pane's tabs ([`Cut::tabs`]): no tab opens from 0 or closes as a
//!   ghost, the indicator and the tracer are where they go
//!   (`AppView::render_tabs`), and its column arrives as no layer
//!   (`AppView::column_layer`, `layer_now`): the tabs `session.open` and
//!   `view.open` make;
//! - a pane's scroll ([`Cut::scroll`]): its glide lands where it was
//!   going (`AppView::scroll_frame`).
//!
//! That frame's other regions are drawn as ever, and the level (the
//! user's setting) never changes. The next frame has no cut, and nothing
//! the cut drew moves in it: every spring is at rest at its target. A cut
//! armed while a region isn't drawn (a view over its pane) goes with that
//! frame. Nothing arms one until D2's handlers do.

use crate::app::AppView;
use crate::pane::PaneId;

/// The regions one change cuts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cut {
    /// The panes' layout: a split's, a close's or a layout's flight, and
    /// a yield's ride.
    pub(crate) layout: bool,
    /// The side panels, the rail's and the right one's: their flights,
    /// and the ties of those that yield to them.
    pub(crate) panels: [bool; 2],
    /// Panes whose tab strip and column are cut.
    pub(crate) tabs: Vec<PaneId>,
    /// Panes whose list's scroll is cut.
    pub(crate) scroll: Vec<PaneId>,
}

impl Cut {
    /// `other`'s regions too (two changes before one frame).
    #[cfg_attr(not(test), allow(dead_code, reason = "app-control D2: reached from AppView::cut"))]
    pub(crate) fn add(&mut self, other: Cut) {
        self.layout |= other.layout;
        for (mine, theirs) in self.panels.iter_mut().zip(other.panels) {
            *mine |= theirs;
        }
        for p in other.tabs {
            if !self.tabs.contains(&p) {
                self.tabs.push(p);
            }
        }
        for p in other.scroll {
            if !self.scroll.contains(&p) {
                self.scroll.push(p);
            }
        }
    }

    /// Pane `p`'s tab strip and column are cut.
    pub(crate) fn tabs_of(&self, p: PaneId) -> bool {
        self.tabs.contains(&p)
    }

    /// Pane `p`'s scroll is cut.
    pub(crate) fn scroll_of(&self, p: PaneId) -> bool {
        self.scroll.contains(&p)
    }
}

/// A window's cuts: armed by changes, taken by the next frame drawn.
#[derive(Debug, Default)]
pub(crate) struct Cuts {
    armed: Cut,
    /// This frame's.
    pub(crate) now: Cut,
}

impl Cuts {
    /// `cut` in the next frame drawn, with any armed since the last.
    #[cfg_attr(not(test), allow(dead_code, reason = "app-control D2: reached from AppView::cut"))]
    pub(crate) fn arm(&mut self, cut: Cut) {
        self.armed.add(cut);
    }

    /// Tests: what is armed for the next frame.
    #[cfg(test)]
    pub(crate) fn armed(&self) -> &Cut {
        &self.armed
    }

    /// A frame begins: what was armed is its cut, and no later frame's.
    pub(crate) fn frame(&mut self) {
        // RED (throwaway): one allocation on the Off path, every frame.
        std::hint::black_box(Vec::<u8>::with_capacity(16));
        self.now = std::mem::take(&mut self.armed);
    }
}

impl AppView {
    /// `cut`'s regions are drawn as cuts in the next frame (the module's
    /// doc): D2's agent handlers, around the change they make.
    #[cfg_attr(not(test), allow(dead_code, reason = "app-control D2a: the lane's calls reach the handlers that arm it"))]
    pub(crate) fn cut(&mut self, cut: Cut) {
        self.cuts.arm(cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_add_up_and_last_one_frame() {
        let (a, b) = (PaneId::FIRST, PaneId::nth(1));
        let mut cut = Cut { layout: false, panels: [true, false], tabs: vec![a], scroll: vec![] };
        cut.add(Cut { layout: true, panels: [false, true], tabs: vec![a, b], scroll: vec![b] });
        assert_eq!(cut, Cut { layout: true, panels: [true, true], tabs: vec![a, b], scroll: vec![b] }, "a union, each pane once");
        cut.add(Cut::default());
        assert_eq!(cut, Cut { layout: true, panels: [true, true], tabs: vec![a, b], scroll: vec![b] }, "nothing added");
        cut.add(Cut { layout: true, panels: [true, true], ..Cut::default() });
        assert!(cut.layout && cut.panels == [true, true], "cut twice is cut");
        assert!(cut.tabs_of(a) && cut.tabs_of(b) && cut.scroll_of(b) && !cut.scroll_of(a));
        let mut none = Cut::default();
        none.add(Cut { panels: [false, true], ..Cut::default() });
        assert_eq!(none.panels, [false, true], "a side added, the other kept");

        let mut cuts = Cuts::default();
        cuts.arm(Cut { layout: true, ..Cut::default() });
        cuts.arm(Cut { scroll: vec![a], ..Cut::default() });
        assert_eq!(cuts.now, Cut::default(), "armed, not yet drawn");
        cuts.frame();
        assert_eq!(cuts.now, Cut { layout: true, scroll: vec![a], ..Cut::default() }, "two changes, one frame");
        cuts.frame();
        assert_eq!(cuts.now, Cut::default(), "the next frame: none");
    }
}
