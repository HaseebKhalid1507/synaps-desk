//! app-control family 2: the pointer cases (DESIGN v4.1 §6, "Effects and
//! input, segmented differential"), each with the change mark painted
//! and compiled out, to identical outcomes and hit-region bounds:
//! - a parked press in a changed region does nothing, at any delay;
//! - a move handled before the change's frame was drawn, then a press
//!   600 ms later, does nothing;
//! - a move after that frame, then a press 600 ms later, acts.
//!
//! Each press lands on the mark's own top-left bracket, so a mark that
//! took the pointer (a hitbox, D-C says none) would change the outcome.

use gpui_kit::{AppContext as _, Pixels, Point, TestAppContext, point, px};

use super::reaim_tests::{drawn_rect, hover, press};
use super::ui_tests::{P0, P1, a_and_b_with};
use super::*;
use crate::lease::JUST_MOVED;
use crate::split_motion_tests::{B, attached, frame};

/// The three cases.
#[derive(Clone, Copy, Debug)]
enum Case {
    Parked,
    MovedBeforeItsFrame,
    MovedAfterItsFrame,
}

/// What a case came to: each press (acted, the focused pane after it),
/// and the regions as the last frame drew them (the panes' rectangles
/// and re-aim's records of them).
#[derive(Debug, PartialEq)]
struct Outcome {
    presses: Vec<(bool, PaneId)>,
    panes: crate::app::RectsDrawn,
    fenced: Vec<(Region, crate::split::Rect)>,
}

/// Inside P1's top-left bracket, as the window lays P1 out now.
fn on_the_bracket(cx: &mut TestAppContext, view: &gpui_kit::Entity<AppView>) -> Point<Pixels> {
    let r = drawn_rect(cx, view, Region::Pane(P1));
    point(px(r.x + crate::mark::INSET + 1.), px(r.y + crate::mark::INSET + 1.))
}

fn run(cx: &mut TestAppContext, case: Case, compiled_out: bool) -> Outcome {
    let name = format!("f2-pointer-{case:?}-{compiled_out}");
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, &name, attached(B, None), (1600., 900.));
    // Compiled out: none of the harness's own marks either.
    view.update(cx, |v, _| {
        if compiled_out {
            v.marks = crate::mark::Marks::default();
            v.marks.compiled_out = true;
        }
    });
    // Where P1 will be once split down: its top-left bracket then.
    let r = drawn_rect(cx, &view, Region::Pane(P1));
    let at = point(px(r.x + crate::mark::INSET + 1.), px(r.y + crate::mark::INSET + 1.));
    let verb = Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) };
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.agent(verb, window, cx).expect("admitted");
            if matches!(case, Case::MovedBeforeItsFrame) {
                v.aim_moved(at, cx);
            }
        })
    })
    .expect("the window");
    frame(cx, w);
    assert_eq!(on_the_bracket(cx, &view), at, "P1's top-left corner stayed where it was");
    assert_eq!(view.read_with(cx, |v, _| v.marks.shown().next().is_some()), !compiled_out, "the mark painted, or not");
    let mut presses = Vec::new();
    let focused = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panes.focused);
    match case {
        Case::Parked => {
            presses.push((press(cx, w, &view, at).0, focused(cx)));
            cx.executor().advance_clock(JUST_MOVED * 10);
            frame(cx, w);
            presses.push((press(cx, w, &view, at).0, focused(cx)));
        }
        Case::MovedBeforeItsFrame => {
            cx.executor().advance_clock(JUST_MOVED);
            presses.push((press(cx, w, &view, at).0, focused(cx)));
        }
        Case::MovedAfterItsFrame => {
            hover(cx, w, at);
            cx.executor().advance_clock(JUST_MOVED);
            presses.push((press(cx, w, &view, at).0, focused(cx)));
        }
    }
    frame(cx, w);
    view.read_with(cx, |v, _| Outcome {
        presses,
        panes: v.rects_drawn.borrow().clone(),
        fenced: v.aims.recorder().borrow().iter().map(|d| (d.region, d.rect)).collect(),
    })
}

#[gpui_kit::test]
fn each_pointer_case_ends_the_same_with_the_mark_painted_and_compiled_out(cx: &mut TestAppContext) {
    let want = [
        (Case::Parked, vec![(false, P0), (false, P0)]),
        (Case::MovedBeforeItsFrame, vec![(false, P0)]),
        (Case::MovedAfterItsFrame, vec![(true, P1)]),
    ];
    for (case, presses) in want {
        let painted = run(cx, case, false);
        assert_eq!(painted.presses, presses, "{case:?}, the mark painted");
        let out = run(cx, case, true);
        assert_eq!(out, painted, "{case:?}: the mark compiled out, the same outcome and bounds");
    }
}
