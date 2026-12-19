//! [`effective`]'s gates (app-control DESIGN v4.1 §6, D1; Shady Round 4):
//! one calculation over inputs it can only read; a restore's clamp as a
//! transition it returns; equivalence with what render did before it
//! (`AppView::pane_sides`, `pane_yields` at `99973a98`, kept below as the
//! oracle, word for word but for `self`) over restores and clamps, fold
//! boundaries, yields, absolute pane rectangles and the drag hold.

use super::*;
use crate::pane::PaneId;
use crate::split::{Axis, Node, Rect};
use crate::theme::Panels;

const MARK: f32 = crate::chrome::MARK;

/// What the old `pane_sides` read and wrote of `AppView`.
#[derive(Clone, Debug, PartialEq)]
struct Old {
    width: f32,
    height: f32,
    top: f32,
    split: bool,
    moved: bool,
    tree: Node,
    drawn: Node,
    layout_clamp: Option<Node>,
    folded: bool,
    pane_yield: Option<(bool, bool, bool)>,
}

impl Old {
    /// `AppView::pane_sides` at `99973a98`.
    fn pane_sides(&mut self, rail: Side, right: Side) -> (Side, Side) {
        self.folded = false;
        if !self.split {
            self.pane_yield = None;
            return (rail, right);
        }
        if self.moved
            && let Some((l, r, folded)) = self.pane_yield
        {
            self.folded = folded;
            return (if l { Side::Strip } else { rail }, if r { Side::Strip } else { right });
        }
        let (l, r) = self.pane_yields(rail, right);
        self.pane_yield = Some((l == Side::Strip && rail != Side::Strip, r == Side::Strip && right != Side::Strip, self.folded));
        (l, r)
    }

    /// `AppView::pane_yields` at `99973a98`.
    fn pane_yields(&mut self, rail: Side, right: Side) -> (Side, Side) {
        use crate::split::{PANE_MIN_H, PANE_MIN_W, Rect};
        let h = self.height - self.top;
        let tree = &self.tree;
        let (wide, _) = tree.min_size(CENTRE_MIN, PANE_MIN_H);
        let centre = |l: Side, r: Side| self.width - MARK - l.width() - r.width();
        let fits = |w: f32| tree.rects(Rect { x: 0., y: 0., w, h }).iter().all(|(_, r)| r.w + 0.5 >= PANE_MIN_W && r.h + 0.5 >= PANE_MIN_H);
        let right = if centre(rail, right) + 0.5 >= wide { right } else { Side::Strip };
        if let Some(restored) = self.layout_clamp.take()
            && restored == *tree
        {
            for (l, r) in [(rail, right), (Side::Strip, right)] {
                let area = Rect { x: 0., y: 0., w: centre(l, r), h };
                let c = tree.clamped(area);
                if c.rects(area).iter().all(|(_, r)| r.w + 0.5 >= PANE_MIN_W && r.h + 0.5 >= PANE_MIN_H) {
                    self.drawn = c.clone();
                    self.tree = c;
                    return (l, r);
                }
            }
            self.layout_clamp = Some(restored);
        }
        for (l, r) in [(rail, right), (Side::Strip, right)] {
            if fits(centre(l, r)) {
                return (l, r);
            }
        }
        self.folded = true;
        (rail, right)
    }
}

/// Render's rectangles at rest at `99973a98` (`AppView::render`): the
/// centre's width cut on device pixels (`column_of`), its origin where the
/// rail lands (`centre_at`, the panel at `snap(width)`); split and not
/// folded, the tree's `rects_in` there; else the pane acted on fills it.
fn old_rects(i: &LayoutIn, rail: Side, right: Side, folded: bool, tree: &Node) -> Vec<(PaneId, Rect)> {
    let s = i.scale;
    let dp = |v: f32| (v * s).round();
    let column_of = |less: &[f32]| ((dp(i.width) - less.iter().map(|&v| dp(v)).sum::<f32>()) / s).max(0.);
    let snap = |v: f32| (v * s).round() / s;
    let (rail_w, right_w) = (snap(rail.width()), snap(right.width()));
    let pane = column_of(&[MARK, rail_w, right_w]);
    let view_pane = column_of(&[MARK, rail_w]);
    let centre = if i.view && !i.split { view_pane } else { pane };
    let centre_h = i.height - i.top;
    let origin = (MARK + rail_w, i.top);
    if i.split && !folded {
        let area = Rect { x: 0., y: 0., w: centre, h: centre_h };
        tree.rects_in(area, origin).into_iter().map(|(id, r)| (id, Rect { x: r.x + origin.0, y: r.y + origin.1, ..r })).collect()
    } else {
        vec![(i.alone, Rect { x: origin.0, y: origin.1, w: centre, h: centre_h })]
    }
}

fn p(n: u8) -> PaneId {
    PaneId::nth(n)
}

fn split(axis: Axis, kids: Vec<Node>, ratios: &[f32]) -> Node {
    Node::Split { axis, kids, ratios: ratios.to_vec() }
}

/// Layouts: two across (even and lopsided, as a restore leaves them),
/// two down, three across, a 2 × 2 grid, four across, and a row with a
/// column in it.
fn trees() -> Vec<Node> {
    let leaf = |n| Node::Leaf(p(n));
    vec![
        split(Axis::Row, vec![leaf(0), leaf(1)], &[0.5, 0.5]),
        split(Axis::Row, vec![leaf(0), leaf(1)], &[0.1, 0.9]),
        split(Axis::Row, vec![leaf(0), leaf(1)], &[0.85, 0.15]),
        split(Axis::Column, vec![leaf(0), leaf(1)], &[0.5, 0.5]),
        split(Axis::Column, vec![leaf(0), leaf(1)], &[0.2, 0.8]),
        split(Axis::Row, vec![leaf(0), leaf(1), leaf(2)], &[0.3, 0.3, 0.4]),
        split(
            Axis::Row,
            vec![split(Axis::Column, vec![leaf(0), leaf(1)], &[0.5, 0.5]), split(Axis::Column, vec![leaf(2), leaf(3)], &[0.6, 0.4])],
            &[0.5, 0.5],
        ),
        split(Axis::Row, vec![leaf(0), leaf(1), leaf(2), leaf(3)], &[0.25, 0.25, 0.25, 0.25]),
        split(Axis::Row, vec![leaf(0), split(Axis::Column, vec![leaf(1), leaf(2)], &[0.5, 0.5])], &[0.05, 0.95]),
    ]
}

/// The panels: both open at their auto widths, dragged wide, dragged to
/// their floors, folded one way and the other, and both folded.
fn panelses() -> Vec<Panels> {
    let base = Panels::default();
    vec![
        base,
        Panels { rail_width: Some(420), right_width: Some(460), ..base },
        Panels { rail_width: Some(240), right_width: Some(280), ..base },
        Panels { rail_collapsed: true, ..base },
        Panels { right_collapsed: true, ..base },
        Panels { rail_collapsed: true, right_collapsed: true, ..base },
    ]
}

/// Window widths: every whole and half pixel from 300 to 2600 is too many
/// for a debug build; every 7th, and every quarter pixel within 3 px of a
/// boundary any layout here has (the rail's 760, and each sum of the
/// sides, `wide`, and the panes' minimums the yields and the fold turn on).
fn widths(tree: &Node, panels: Panels) -> Vec<f32> {
    let mut out: Vec<f32> = (300..2600).step_by(7).map(|w| w as f32).collect();
    let (wide, _) = tree.min_size(CENTRE_MIN, crate::split::PANE_MIN_H);
    let (across, _) = tree.min_size(crate::split::PANE_MIN_W, crate::split::PANE_MIN_H);
    let mut edges = vec![760.];
    for &w in &[300., 600., 900., 1200., 1600., 2000., 2400.] {
        let (l, r) = sides(w, panels, MARK);
        for need in [wide, across] {
            for (a, b) in [(l, r), (Side::Strip, r), (l, Side::Strip), (Side::Strip, Side::Strip)] {
                edges.push(MARK + a.width() + b.width() + need);
            }
        }
    }
    for e in edges {
        for k in -12..=12 {
            out.push(e + k as f32 * 0.25);
        }
    }
    out.retain(|w| *w > 0.);
    out
}

/// Window heights and the bar over them: tall, short, and under two panes.
const HEIGHTS: [(f32, f32); 4] = [(800., crate::chrome::TOP), (560., 40.), (520., crate::chrome::TOP), (300., 40.)];

/// Every input the old code and [`effective`] are compared on, with the
/// old state it stands for.
fn cases(each: impl FnMut(&LayoutIn, &Old)) {
    cases_over(widths, &HEIGHTS, each)
}

/// [`cases`] over the widths `widths_of` gives each tree and panels, and
/// `heights`.
fn cases_over(widths_of: impl Fn(&Node, Panels) -> Vec<f32>, heights: &[(f32, f32)], mut each: impl FnMut(&LayoutIn, &Old)) {
    let other = Node::Leaf(p(5));
    for tree in trees() {
        let clamps = [None, Some(tree.clone()), Some(other.clone())];
        for panels in panelses() {
            for width in widths_of(&tree, panels) {
                for &(height, top) in heights {
                    for clamp in &clamps {
                        // Held: none, or each yield a moved divider can hold.
                        let mut helds: Vec<Option<Yields>> = vec![None];
                        if clamp.is_none() && width as i32 % 3 == 0 {
                            for b in 0..8u8 {
                                helds.push(Some((b & 1 != 0, b & 2 != 0, b & 4 != 0)));
                            }
                        }
                        for held in helds {
                            for split in [true, false] {
                                let view = !split && width as i32 % 2 == 0;
                                let i = LayoutIn {
                                    width,
                                    height,
                                    top,
                                    scale: [1., 1.25, 1.5, 2.][width as usize % 4],
                                    panels,
                                    tree: &tree,
                                    split,
                                    alone: p(1),
                                    clamp: clamp.as_ref(),
                                    held,
                                    view,
                                };
                                let old = Old {
                                    width,
                                    height,
                                    top,
                                    split,
                                    moved: held.is_some(),
                                    tree: tree.clone(),
                                    drawn: Node::Leaf(p(6)),
                                    layout_clamp: clamp.clone(),
                                    folded: !split,
                                    pane_yield: held.or(Some((true, false, true))),
                                };
                                each(&i, &old);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Gate 3: over every case, [`effective`] gives exactly what the old
/// render did: the panels, the fold, the yields, the clamp (kept, dropped
/// or adopted with the same tree, drawn too) and each drawn pane's
/// rectangle in the window.
#[test]
fn effective_is_what_render_did_over_restores_folds_yields_rects_and_the_drag_hold() {
    let (mut n, mut adopted, mut dropped, mut folded, mut held, mut yielded) = (0, 0, 0, 0, 0, 0);
    cases(|i, old| {
        let got = same_as_render(i, old);
        n += 1;
        adopted += usize::from(matches!(got.clamp, Clamp::Adopt(_)));
        dropped += usize::from(got.clamp == Clamp::Drop);
        folded += usize::from(got.folded);
        held += usize::from(i.held.is_some());
        yielded += usize::from(got.yields.is_some_and(|y| y.0 || y.1));
    });
    // Every branch was reached, many times.
    for (what, k) in [("adopted", adopted), ("dropped", dropped), ("folded", folded), ("held", held), ("yielded", yielded)] {
        assert!(k > 100, "{what}: {k} of {n}");
    }
}

/// Gate 3 at the heights the panes' 240 px minimum turns on: every
/// quarter pixel within 3 px of one, two, three and four panes' minimums
/// down the centre, under either bar, at five widths (each scale). Panes
/// stand exactly at the minimum, so a fit judged half a pixel off shows.
#[test]
fn effective_is_what_render_did_at_the_heights_a_panes_minimum_turns_on() {
    use crate::split::PANE_MIN_H;
    let mut heights = Vec::new();
    for top in [crate::chrome::TOP, 40.] {
        for m in 1..=4 {
            for k in -12..=12 {
                heights.push((m as f32 * PANE_MIN_H + k as f32 * 0.25 + top, top));
            }
        }
    }
    let (mut n, mut at, mut folded) = (0, 0, 0);
    let five = |_: &Node, _: Panels| vec![700., 1001., 1282., 1603., 2000.];
    cases_over(five, &heights, |i, old| {
        let got = same_as_render(i, old);
        n += 1;
        at += usize::from(got.panes.iter().any(|q| q.rect.h == PANE_MIN_H));
        folded += usize::from(got.folded);
    });
    for (what, k) in [("a pane at the minimum", at), ("folded", folded), ("not folded", n - folded)] {
        assert!(k > 100, "{what}: {k} of {n}");
    }
}

/// [`effective`] for `i` is what the old render did from `old`: the
/// panels, the fold, the yields, the clamp (kept, dropped or adopted with
/// the same tree, drawn too) and each drawn pane's rectangle in the
/// window. What it gave.
fn same_as_render(i: &LayoutIn, old: &Old) -> Layout {
    let mut was = old.clone();
    let (rail, right) = sides(i.width, i.panels, MARK);
    let want = was.pane_sides(rail, right);
    let got = effective(i);
    let ctx = || format!("{i:?}");
    assert_eq!((got.rail, got.right), want, "the panels: {}", ctx());
    assert_eq!(got.folded, was.folded, "the fold: {}", ctx());
    // `pane_yield`: none with one pane; kept while held (the old code
    // returned before writing it); else as judged.
    assert_eq!(got.yields, was.pane_yield, "pane_yield: {}", ctx());
    // The clamp: what the old code left, and the tree it left.
    let mut now = old.clone();
    match &got.clamp {
        Clamp::Keep => {}
        Clamp::Drop => now.layout_clamp = None,
        Clamp::Adopt(c) => {
            now.layout_clamp = None;
            now.tree = c.clone();
            now.drawn = c.clone();
        }
    }
    assert_eq!((&now.layout_clamp, &now.tree, &now.drawn), (&was.layout_clamp, &was.tree, &was.drawn), "the clamp: {}", ctx());
    // The rectangles render drew at rest, from the tree it drew.
    let drawn: Vec<(PaneId, Rect)> = got.panes.iter().filter(|p| p.drawn).map(|p| (p.id, p.rect)).collect();
    assert_eq!(drawn, old_rects(i, want.0, want.1, was.folded, &was.tree), "the rectangles: {}", ctx());
    assert_eq!(got.right_drawn, !i.view || i.split, "{}", ctx());
    got
}

/// Gate 1: working it out changes nothing it reads (borrowed, so it
/// can't), and twice gives the same: planning can't consume a clamp or
/// normalise the tree by accident.
#[test]
fn effective_reads_its_inputs_and_answers_the_same_twice() {
    let tree = trees()[1].clone();
    let clamp = tree.clone();
    let i = LayoutIn {
        width: 1280.,
        height: 800.,
        top: crate::chrome::TOP,
        scale: 1.,
        panels: Panels::default(),
        tree: &tree,
        split: true,
        alone: p(0),
        clamp: Some(&clamp),
        held: None,
        view: false,
    };
    let (a, b) = (effective(&i), effective(&i));
    assert_eq!(a, b);
    assert!(matches!(a.clamp, Clamp::Adopt(_)), "a restore fits 1280: adopted, as a transition");
    assert_eq!((i.tree, i.clamp), (&trees()[1], Some(&trees()[1])), "the tree and the clamp as they were");
}

/// Gate 2: a restore that needs a new tree returns it, and every pane is
/// laid out from it; one that can't fit yet keeps its clamp; a tree the
/// user changed drops it. Folded: only the pane drawn alone is drawn,
/// filling the centre; the others keep their places in the tree.
#[test]
fn a_restore_is_a_transition_and_a_fold_draws_the_one_pane() {
    let tree = trees()[1].clone();
    let at = |width: f32, clamp: Option<&Node>, tree: &Node| {
        effective(&LayoutIn {
            width,
            height: 800.,
            top: crate::chrome::TOP,
            scale: 1.,
            panels: Panels::default(),
            tree,
            split: true,
            alone: p(1),
            clamp,
            held: None,
            view: false,
        })
    };
    let l = at(1280., Some(&tree), &tree);
    let Clamp::Adopt(c) = &l.clamp else { panic!("adopted: {:?}", l.clamp) };
    assert_ne!(c, &tree, "re-clamped: new ratios");
    let first = l.panes.iter().find(|q| q.id == p(0)).expect("pane 0");
    assert!((first.rect.w - crate::split::PANE_MIN_W).abs() <= 1., "laid out from the adopted tree: {first:?}");
    let small = at(700., Some(&tree), &tree);
    assert_eq!(small.clamp, Clamp::Keep, "700 px: nothing fits; kept for a wider frame");
    assert!(small.folded);
    let alone: Vec<_> = small.panes.iter().filter(|p| p.drawn).collect();
    assert_eq!(alone.len(), 1, "folded: one pane drawn");
    assert_eq!(alone[0].id, p(1));
    assert_eq!(alone[0].rect.x, MARK + small.rail.width());
    assert_eq!(alone[0].rect.w, 700. - MARK - small.rail.width() - small.right.width());
    assert_eq!(small.panes.len(), 2, "the hidden pane is still laid out");
    let changed = trees()[0].clone();
    assert_eq!(at(1280., Some(&tree), &changed).clamp, Clamp::Drop, "the user's own tree: dropped");
    assert_eq!(at(1280., None, &tree).clamp, Clamp::Keep);
}
