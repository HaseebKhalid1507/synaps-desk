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
#[cfg_attr(not(test), expect(dead_code, reason = "app-control D2: the lane's admission plans from it"))]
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
    #[cfg_attr(not(test), expect(dead_code, reason = "app-control D2: the lane's admission plans from it"))]
    pub right_drawn: bool,
    /// The split doesn't fit: [`LayoutIn::alone`] fills the centre.
    pub folded: bool,
    /// What [`crate::app::AppView::pane_yield`] becomes (`None`: one pane).
    pub yields: Option<Yields>,
    pub clamp: Clamp,
    /// Every pane in the tree, in tree order (the adopted one's, if any).
    #[cfg_attr(not(test), expect(dead_code, reason = "app-control D2: the lane's admission plans from it"))]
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
    let (l, r, folded, yields, clamp) = if !i.split {
        (rail, right, false, None, Clamp::Keep)
    } else if let Some((yl, yr, f)) = i.held {
        (if yl { Side::Strip } else { rail }, if yr { Side::Strip } else { right }, f, i.held, Clamp::Keep)
    } else {
        let (l, r, folded, clamp) = yield_to(i, rail, right);
        (l, r, folded, Some((l == Side::Strip && rail != Side::Strip, r == Side::Strip && right != Side::Strip, folded)), clamp)
    };
    let tree = match &clamp {
        Clamp::Adopt(c) => c,
        _ => i.tree,
    };
    let panes = place(i, tree, l, r, folded);
    Layout { rail: l, right: r, right_drawn: !i.view || i.split, folded, yields, clamp, panes }
}

/// The panels with the split judged now (not held), the fold, and what
/// becomes of the clamp.
fn yield_to(i: &LayoutIn, rail: Side, right: Side) -> (Side, Side, bool, Clamp) {
    let h = i.height - i.top;
    let tree = i.tree;
    let (wide, _) = tree.min_size(CENTRE_MIN, PANE_MIN_H);
    let centre = |l: Side, r: Side| i.width - crate::chrome::MARK - l.width() - r.width();
    // Every pane of `t` at its minimum in a centre `w` wide, as laid out.
    let fits = |t: &Node, w: f32| t.rects(Rect { x: 0., y: 0., w, h }).iter().all(|(_, r)| at_least_min(r));
    let right = if centre(rail, right) + 0.5 >= wide { right } else { Side::Strip };
    // A restored layout's ratios, re-clamped to this window first
    // (split/architecture.md §5): every pane at its minimum if it can be.
    // Tried until it fits (Shady #55 L3), while the tree is still the one
    // restored: any change of the user's (a split, a close, a divider,
    // Equalise, Join) ends it.
    let mut clamp = Clamp::Keep;
    match i.clamp {
        Some(restored) if restored == tree => {
            for (l, r) in [(rail, right), (Side::Strip, right)] {
                let w = centre(l, r);
                let c = tree.clamped(Rect { x: 0., y: 0., w, h });
                if fits(&c, w) {
                    return (l, r, false, Clamp::Adopt(c));
                }
            }
        }
        Some(_) => clamp = Clamp::Drop,
        None => {}
    }
    for (l, r) in [(rail, right), (Side::Strip, right)] {
        if fits(tree, centre(l, r)) {
            return (l, r, false, clamp);
        }
    }
    (rail, right, true, clamp)
}

/// A pane no smaller than [`PANE_MIN_W`] × [`PANE_MIN_H`] (to half a
/// pixel: a split's rounding).
fn at_least_min(r: &Rect) -> bool {
    r.w + 0.5 >= PANE_MIN_W && r.h + 0.5 >= PANE_MIN_H
}

/// Each pane's rectangle in the window at rest, as render draws it: the
/// centre's width cut on device pixels, its left edge where the rail
/// lands ([`crate::motion::Motion::snap`]), under the top bar.
fn place(i: &LayoutIn, tree: &Node, rail: Side, right: Side, folded: bool) -> Vec<Placed> {
    let s = i.scale;
    let dp = |v: f32| (v * s).round();
    let column_of = |less: &[f32]| ((dp(i.width) - less.iter().map(|&v| dp(v)).sum::<f32>()) / s).max(0.);
    let mark = crate::chrome::MARK;
    let origin = (mark + dp(rail.width()) / s, i.top);
    let h = i.height - i.top;
    // A view alone takes the right panel's width too.
    let w = if i.view && !i.split { column_of(&[mark, rail.width()]) } else { column_of(&[mark, rail.width(), right.width()]) };
    let whole = Rect { x: origin.0, y: origin.1, w, h };
    if !i.split {
        return vec![Placed { id: i.alone, rect: whole, drawn: true }];
    }
    tree.rects_in(Rect { x: 0., y: 0., w, h }, origin)
        .into_iter()
        .map(|(id, r)| match folded {
            true if id == i.alone => Placed { id, rect: whole, drawn: true },
            _ => Placed { id, rect: Rect { x: origin.0 + r.x, y: origin.1 + r.y, ..r }, drawn: !folded },
        })
        .collect()
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
