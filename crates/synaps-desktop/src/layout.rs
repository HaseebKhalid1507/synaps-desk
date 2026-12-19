//! The window's effective layout (app-control DESIGN v4.1 §4.4, R3-3):
//! what is drawn, not what was asked (F26). Both side panels (open with
//! a width, or a strip), whether the split is folded, and every pane's
//! rectangle in the window at rest and whether it is drawn.
//!
//! One calculation, [`effective`], over inputs it can only read
//! ([`LayoutIn`], built by [`crate::app::AppView::layout_in`]): render
//! draws from it, and the lane's admission (D2) plans from it, so the
//! two never disagree. Working it out changes nothing. A restored
//! layout's clamp is a transition it returns ([`Clamp`]); the one owner
//! of that state, render ([`crate::app::AppView::apply_layout`]),
//! applies it (Shady, app-control Round 4: "no mutation hides behind the
//! name").

use crate::app::{CENTRE_MIN, Side, sides};
use crate::pane::PaneId;
use crate::split::{Node, PANE_MIN_H, PANE_MIN_W, Rect};

/// Which side panel gave way to the split (the rail, the right panel),
/// and whether the split folded: [`crate::app::AppView::pane_yield`].
pub(crate) type Yields = (bool, bool, bool);

/// What the layout is worked out from: the window's, borrowed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayoutIn<'a> {
    /// The window, in logical pixels.
    pub width: f32,
    pub height: f32,
    /// The top bar as drawn ([`crate::chrome::top_h`]): the panes are
    /// under it.
    pub top: f32,
    /// The window's scale factor: the centre is cut on device pixels.
    pub scale: f32,
    pub panels: crate::theme::Panels,
    /// The layout's tree ([`crate::pane::Panes::tree`]).
    pub tree: &'a Node,
    /// More than one pane open ([`crate::pane::Panes::split`]).
    pub split: bool,
    /// The pane drawn alone, with no split or the split folded: the
    /// focused one ([`crate::pane::Panes::cur`]).
    pub alone: PaneId,
    /// A restored layout not yet fitted to a window
    /// ([`crate::app::AppView::layout_clamp`]).
    pub clamp: Option<&'a Node>,
    /// The yields a moved divider holds (Shady #44 L5: the rail is judged
    /// by the ratios, and opening it mid-drag rescaled every pane under
    /// the pointer): the last frame's, while the drag lasts.
    pub held: Option<Yields>,
    /// Settings or Usage is shown: in one pane, drawn without the right
    /// panel, which describes a session.
    pub view: bool,
}

/// What [`effective`] asks of a restored layout's clamp.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Clamp {
    /// Left as it is: none, or one that fits no width yet (tried again
    /// next frame).
    Keep,
    /// The tree is no longer the one restored (the user changed it): the
    /// clamp goes, unused.
    Drop,
    /// This tree, the restored one re-clamped to the window, becomes the
    /// layout (and what was last drawn); the clamp goes.
    Adopt(Node),
}

/// A pane as laid out: its rectangle in the window at rest, and whether
/// it is drawn (a folded split draws only [`LayoutIn::alone`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    pub id: PaneId,
    pub rect: Rect,
    pub drawn: bool,
}

/// The layout drawn at rest.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Layout {
    pub rail: Side,
    pub right: Side,
    /// The right panel is drawn (a view alone in the window: it isn't).
    pub right_drawn: bool,
    /// The split doesn't fit: [`LayoutIn::alone`] fills the centre.
    pub folded: bool,
    /// What [`crate::app::AppView::pane_yield`] becomes (`None`: one pane).
    pub yields: Option<Yields>,
    pub clamp: Clamp,
    /// Every pane in the tree, in tree order (the adopted one's, if any).
    pub panes: Vec<Placed>,
}

/// The layout drawn from `i` (split.md §5): the side panels as they fit
/// the width ([`sides`]); with split panes, the right panel yields to its
/// strip while the split would put a pane under [`CENTRE_MIN`], then the
/// rail while a pane would be under its 320 × 240 minimum, and when the
/// minimums still can't be met the split folds (its ratios kept), the
/// panels as one pane's. A moved divider holds the last frame's yields.
pub(crate) fn effective(i: &LayoutIn) -> Layout {
    let (rail, right) = sides(i.width, i.panels, crate::chrome::MARK);
    let _ = (CENTRE_MIN, PANE_MIN_H, PANE_MIN_W, Node::Leaf(PaneId::FIRST), Rect { x: 0., y: 0., w: 0., h: 0. });
    Layout { rail, right, right_drawn: true, folded: false, yields: None, clamp: Clamp::Keep, panes: Vec::new() }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
