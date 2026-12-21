//! app-control G1 at admission (Shady's ruling on #268, "G1 ruling" (b)):
//! G1 protects the pane the keys are in, as the window's focus holder is
//! drawn, read in the admission's own turn, as well as the pane the model
//! has selected (`panes.focused`). The model follows the keys only in a
//! frame's focus phase, an active window's (an inactive window's never:
//! gpui-pre 0.3.15 `window.rs:3946–3990`), and an agent's turn can come
//! first. The rows rule reads the rows of that same pane. Nothing is moved
//! to make the model agree: no focus, selection, tab or scroll of the
//! user's.
//!
//! Each case asserts the race it is about: the keys' actual holder and
//! the model's stale pane, at the boundary.

use std::sync::mpsc::Receiver;

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Entity, FocusHandle, Focusable as _, Modifiers, TestAppContext, VisualTestContext, Window, point,
};

use super::side_focus_tests::{click_a_row, keys, sizes};
use super::ui_tests::{P0, P1, a_and_b_with, agent};
use super::*;
use crate::split_motion_tests::{B, Conn, attached, frame, rest};

const P2: PaneId = PaneId::nth(2);

/// The window with A in P0 and B in P1 side by side, both sides open, and
/// P2 (empty) under P1, the agent's split; nothing moving, the pointer
/// away; the keys in P0's composer, P0 the user's. Its view, the daemon's
/// later attaches, the panes' composers, and what keeps the daemon's ends.
struct Desk {
    w: AnyWindowHandle,
    view: Entity<AppView>,
    attaches: Receiver<Conn>,
    composers: [FocusHandle; 3],
    _keep: (synaps_client::Client, Conn, Conn, async_channel::Receiver<synaps_client::Event>),
}

fn three(cx: &mut TestAppContext, name: &str) -> Desk {
    let ((w, view, client, a, b, events), attaches) = a_and_b_with(cx, name, attached(B, None), (1600., 900.));
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    let r = agent(cx, w, &view, &Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) });
    assert_eq!(r.map(|r| r.pane), Ok(Some(P2)), "P2, under P1");
    rest(cx, w, &view);
    let composers = view.read_with(cx, |v, cx| [P0, P1, P2].map(|p| v.panes.get(p).expect("open").composer.read(cx).focus_handle(cx)));
    focus(cx, w, &composers[0]);
    away(cx, w);
    assert_eq!(
        (keys(cx, w), view.read_with(cx, |v, _| v.panes.focused)),
        (Some(composers[0].clone()), P0),
        "P0's composer has the keys, P0 the user's"
    );
    Desk { w, view, attaches, composers, _keep: (client, a, b, events) }
}

/// The user gives `h` the keys, and a frame draws it (its focus event: in
/// an active window, the model's pane follows).
fn focus(cx: &mut TestAppContext, w: AnyWindowHandle, h: &FocusHandle) {
    cx.update_window(w, |_, window, cx| window.focus(h, cx)).expect("the window");
    frame(cx, w);
}

/// The window made the platform's active one (a test's window isn't until
/// asked): its frames' focus events reach the panes, so the model's pane
/// follows the keys a frame after they move.
fn activate(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.update_window(w, |_, window, _| window.activate_window()).expect("the window");
    frame(cx, w);
}

/// The pointer out of the window: no lease on any region.
fn away(cx: &mut TestAppContext, w: AnyWindowHandle) {
    VisualTestContext::from_window(w, cx).simulate_mouse_move(point(px(-8.), px(-8.)), None, Modifiers::none());
}

fn tab_key(cx: &mut TestAppContext) -> gpui_kit::Keystroke {
    gpui_kit::Keystroke::parse_with_os("tab", cx.update(|cx| cx.platform_info().os)).expect("a keystroke")
}

/// What the keys' move and the agent's `verb` came to, in one update of
/// the window: what has the keys at the call, the pane the model has
/// selected then, the answer, and the user's panes and `rev` just after
/// it. No frame between them, so no focus event either. The update's end
/// is one: a test build draws a dirty window as an update ends (gpui's
/// `flush_effects`), and an active window's frame runs the focus event,
/// so what the call moved is read before it.
type Boundary = (Option<FocusHandle>, PaneId, Result<Receipt, Refusal>, (Vec<PaneNow>, u64));

/// The agent's `verb` now, and the user's state just after it, in the
/// same update ([`Boundary`]).
fn call_in(keys: Option<FocusHandle>, verb: &Verb, view: &Entity<AppView>, window: &mut Window, cx: &mut App) -> Boundary {
    view.update(cx, |v, cx| {
        let (selected, r) = (v.panes.focused, v.agent(verb.clone(), window, cx));
        (keys, selected, r, (panes_of(v, cx), v.rev()))
    })
}

/// The user's Tab, then the agent's `verb`, in one update ([`Boundary`]).
fn tab_then(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb) -> Boundary {
    let tab = tab_key(cx);
    cx.update_window(w, |_, window, cx| {
        window.dispatch_keystroke(tab, cx);
        let keys = window.focused(cx);
        call_in(keys, verb, view, window, cx)
    })
    .expect("the window")
}

/// The keys to `h` (none: nothing has them), then the agent's `verb`, in
/// one update ([`Boundary`]).
fn keys_then(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, h: Option<&FocusHandle>, verb: &Verb) -> Boundary {
    cx.update_window(w, |_, window, cx| {
        match h {
            Some(h) => window.focus(h, cx),
            None => window.blur(cx),
        }
        let keys = window.focused(cx);
        call_in(keys, verb, view, window, cx)
    })
    .expect("the window")
}

/// One open pane as the user has it: its id, current tab, tabs, view,
/// scroll anchor (following its tail, its top item), find, composer text.
type PaneNow = (PaneId, Option<u64>, Vec<u64>, Option<crate::tabs::Kind>, (bool, usize), bool, String);

/// Every open pane as the user has it ([`PaneNow`]), by id.
fn panes(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<PaneNow> {
    view.read_with(cx, panes_of)
}

/// [`panes`], read from `v`.
fn panes_of(v: &AppView, cx: &App) -> Vec<PaneNow> {
    let mut out: Vec<PaneNow> = v
        .panes
        .iter()
        .map(|p| {
            let t = v.tabs_of(p);
            (
                p.id,
                t.current().map(|t| t.id),
                t.iter().map(|t| t.id).collect(),
                t.view(),
                (p.list.is_following_tail(), p.list.logical_scroll_top().item_ix),
                p.search.open,
                p.composer.read(cx).value().to_string(),
            )
        })
        .collect();
    out.sort_by_key(|p| p.0.index());
    out
}

fn rev(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.rev())
}

/// The plans G1 must refuse on P1 once the keys are in it: a scroll, a
/// show (Settings), its tab's removal, its close; and on P0, the pane the
/// model still has selected (Shady: protect both during a mismatch).
fn on_p1_and_p0(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<Verb> {
    let tab = view.read_with(cx, |v, _| v.tabs_of(v.panes.get(P1).expect("P1")).current().map(|t| t.id)).expect("B's tab in P1");
    vec![
        Verb::ScrollTo { pane: P1, to: To::Top },
        Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P1 },
        Verb::TabClose { pane: P1, tab },
        Verb::PaneClose { pane: P1 },
        Verb::ScrollTo { pane: P0, to: To::Top },
    ]
}

/// An active window. The user's Tab moves the keys from P0's composer to
/// P1's; the model still has P0 until the next frame's focus event. The
/// agent's call comes in the same update, before it: G1 refuses each plan
/// on P1 (scroll, show, tab removal, close) and on P0, `not_allowed:
/// focused_pane`, and nothing of the user's moves at the call: no pane's
/// tab, view, scroll, find or text, no layout, no `rev`, no attach. The
/// frame the update ends with runs the focus event: P1 the user's, the
/// keys still in its composer, and that (the user's Tab) alone moves
/// `rev`, once. P2, no one's, is admitted at the same boundary.
#[gpui_kit::test]
fn a_tab_into_another_panes_composer_has_g1_protect_that_pane_before_its_focus_event(cx: &mut TestAppContext) {
    let desk = three(cx, "g1-keys-active");
    let (w, view) = (desk.w, &desk.view);
    let [c0, c1, _] = desk.composers.clone();
    activate(cx, w);
    assert!(cx.update_window(w, |_, window, _| window.is_window_active()).expect("the window"), "an active window");
    for verb in on_p1_and_p0(cx, view) {
        let (before, r0) = (panes(cx, view), rev(cx, view));
        let (now, selected, r, at_call) = tab_then(cx, w, view, &verb);
        assert_eq!((now.as_ref(), selected), (Some(&c1), P0), "{verb:?}: the Tab gave P1's composer the keys; the model still has P0");
        assert_eq!(r.map(|r| r.cmd), Err(FOCUSED_PANE), "{verb:?}: G1's");
        assert_eq!(at_call, (before.clone(), r0), "{verb:?}: nothing of the user's moved at the call");
        assert!(desk.attaches.try_recv().is_err(), "{verb:?}: no attach");
        for when in ["the update's frame", "the next frame"] {
            assert_eq!(
                (keys(cx, w), view.read_with(cx, |v, _| v.panes.focused)),
                (Some(c1.clone()), P1),
                "{verb:?}, {when}: its focus event, the user's Tab: P1 theirs, the keys in its composer"
            );
            assert_eq!((panes(cx, view), rev(cx, view)), (before.clone(), r0 + 1), "{verb:?}, {when}: the user's Tab alone moved rev");
            assert!(desk.attaches.try_recv().is_err(), "{verb:?}, {when}: no attach");
            frame(cx, w);
        }
        focus(cx, w, &c0);
        assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P0, "the user back in P0");
    }
    let (now, selected, r, _) = tab_then(cx, w, view, &Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P2 });
    assert_eq!((now.as_ref(), selected), (Some(&c1), P0), "the same boundary");
    assert!(r.is_ok(), "P2, no one's: admitted ({r:?})");
}

/// An inactive window (a test's, as it starts; made so again to say it):
/// its frames run no focus event, so after the user's
/// Tab the model keeps P0 frame after frame while P1's composer has the
/// keys. G1 refuses the same plans on P1 and on P0, and nothing of the
/// user's moves, after the call and after its frame. P2 is admitted.
#[gpui_kit::test]
fn in_an_inactive_window_g1_protects_the_pane_a_tab_gave_the_keys_frame_after_frame(cx: &mut TestAppContext) {
    let desk = three(cx, "g1-keys-inactive");
    let (w, view) = (desk.w, &desk.view);
    let c1 = desk.composers[1].clone();
    VisualTestContext::from_window(w, cx).deactivate_window();
    frame(cx, w);
    assert!(!cx.update_window(w, |_, window, _| window.is_window_active()).expect("the window"), "an inactive window");
    let tab = tab_key(cx);
    cx.update_window(w, |_, window, cx| {
        window.dispatch_keystroke(tab, cx);
    })
    .expect("the window");
    let stale = |cx: &mut TestAppContext, what: &str| {
        assert_eq!(
            (keys(cx, w), view.read_with(cx, |v, _| v.panes.focused)),
            (Some(c1.clone()), P0),
            "{what}: P1's composer has the keys, the model still has P0 (no focus event while inactive)"
        );
    };
    for n in 0..3 {
        frame(cx, w);
        stale(cx, &format!("frame {n}"));
    }
    for verb in on_p1_and_p0(cx, view) {
        let (before, r0) = (panes(cx, view), rev(cx, view));
        assert_eq!(agent(cx, w, view, &verb).map(|r| r.cmd), Err(FOCUSED_PANE), "{verb:?}: G1's");
        for when in ["after the call", "after its frame"] {
            stale(cx, &format!("{verb:?}, {when}"));
            assert_eq!((panes(cx, view), rev(cx, view)), (before.clone(), r0), "{verb:?}: nothing of the user's moved, {when}");
            assert!(desk.attaches.try_recv().is_err(), "{verb:?}: no attach, {when}");
            frame(cx, w);
        }
    }
    let r = agent(cx, w, view, &Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P2 });
    assert!(r.is_ok(), "P2, no one's: admitted ({r:?})");
}

/// -1, 0 or 1: a size's change.
fn sign(d: f32) -> i8 {
    if d > 0. {
        1
    } else if d < 0. {
        -1
    } else {
        0
    }
}

/// G1's rows rule reads the rows that have the keys, by their own pane's
/// owner, whichever pane the model has selected (I4 option B, paired with
/// the actual owner). A drawn row of P1's (the user's click on it, a real
/// descendant of P1's list) gets the keys back while the model has P0;
/// the agent's call in the same update: a plan that resizes P1 without
/// naming it is refused, width only (the right panel's close) or height
/// only (P2's close), and nothing of the user's moves. With the keys in
/// P1's composer instead, P1 growing is admitted: only rows make a resize
/// the user's to refuse.
#[gpui_kit::test]
fn g1s_rows_rule_reads_the_rows_that_have_the_keys_whichever_pane_the_model_selected(cx: &mut TestAppContext) {
    let desk = three(cx, "g1-keys-rows");
    let (w, view) = (desk.w, &desk.view);
    let [c0, c1, _] = desk.composers.clone();
    // Active, so the user's way back to P0's composer makes P0 theirs.
    activate(cx, w);
    let (_, in_p1) = click_a_row(cx, w, view, P1);
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "the click: P1 the user's");
    focus(cx, w, &c0);
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P0, "P0's composer: P0 the user's again");
    away(cx, w);
    for (verb, change) in [(Verb::PanelSet { rail: None, right: Some(false) }, (1, 0)), (Verb::PaneClose { pane: P2 }, (0, 1))] {
        let (was, after) = sizes(cx, view, &verb, P1);
        assert_eq!((sign(after.0 - was.0), sign(after.1 - was.1)), change, "{verb:?}: P1 from {was:?} to {after:?}");
        let (before, r0) = (panes(cx, view), rev(cx, view));
        let (now, selected, r, at_call) = keys_then(cx, w, view, Some(&in_p1), &verb);
        assert_eq!((now.as_ref(), selected), (Some(&in_p1), P0), "{verb:?}: P1's row has the keys; the model still has P0");
        assert_eq!(r.map(|r| r.cmd), Err(FOCUSED_PANE), "{verb:?}: P1 resized, its rows holding the keys");
        assert_eq!(at_call, (before.clone(), r0), "{verb:?}: nothing of the user's moved at the call");
        // A row's keys don't make its pane the user's (a click does): the
        // update's frame moves nothing either.
        assert_eq!((panes(cx, view), rev(cx, view)), (before, r0), "{verb:?}: nothing moved by its frame");
        focus(cx, w, &c0);
    }
    let close = Verb::PaneClose { pane: P2 };
    let (now, selected, r, _) = keys_then(cx, w, view, Some(&c1), &close);
    assert_eq!((now.as_ref(), selected), (Some(&c1), P0), "P1's composer has the keys; the model still has P0");
    assert_eq!(r.map(|r| r.cmd), Ok("pane.close"), "P1 taller, its composer holding the keys: admitted");
}

/// The keys' holder not drawn in the frame last drawn (a field given the
/// keys before its first frame): which pane it is in isn't known, and G1
/// can't say whose a pane is. A plan on any pane is held, `busy:
/// gesture` (retried after a frame), never admitted on an unknown.
#[gpui_kit::test]
fn a_holder_no_frame_has_drawn_holds_a_plan_on_any_pane(cx: &mut TestAppContext) {
    let desk = three(cx, "g1-keys-undrawn");
    let (w, view) = (desk.w, &desk.view);
    let c0 = desk.composers[0].clone();
    let fresh = cx.update(|cx| cx.focus_handle());
    for verb in [
        Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P2 },
        Verb::ScrollTo { pane: P1, to: To::Top },
        Verb::PaneClose { pane: P2 },
    ] {
        let (before, r0) = (panes(cx, view), rev(cx, view));
        let (now, selected, r, at_call) = keys_then(cx, w, view, Some(&fresh), &verb);
        assert_eq!((now.as_ref(), selected), (Some(&fresh), P0), "{verb:?}: the keys in a field no frame has drawn");
        assert_eq!(r.map(|r| r.cmd).map_err(|e| (e.code, e.why.wire())), Err((Code::Busy, "gesture")), "{verb:?}: held");
        assert_eq!(at_call, (before.clone(), r0), "{verb:?}: nothing moved at the call");
        assert_eq!((panes(cx, view), rev(cx, view)), (before, r0), "{verb:?}: nothing moved by its frame");
        focus(cx, w, &c0);
    }
}

/// The keys in no pane: the window's root, the rail's find, or nothing.
/// G1 protects the pane the model has selected (P0) alone: P1's scroll is
/// admitted, P0's refused.
#[gpui_kit::test]
fn with_the_keys_in_no_pane_g1_protects_the_selected_one(cx: &mut TestAppContext) {
    let desk = three(cx, "g1-keys-none");
    let (w, view) = (desk.w, &desk.view);
    let c0 = desk.composers[0].clone();
    let (root, find) = view.read_with(cx, |v, cx| (v.focus.clone(), v.find_input.read(cx).focus_handle(cx)));
    for (what, h) in [("the window's root", Some(root)), ("the rail's find", Some(find)), ("nothing", None)] {
        let (now, selected, r, _) = keys_then(cx, w, view, h.as_ref(), &Verb::ScrollTo { pane: P1, to: To::Top });
        assert_eq!((now, selected), (h.clone(), P0), "{what} has the keys");
        assert_eq!(r.map(|r| r.cmd), Ok("scroll.to"), "{what}: P1's scroll admitted");
        let (_, _, r, _) = keys_then(cx, w, view, h.as_ref(), &Verb::ScrollTo { pane: P0, to: To::Top });
        assert_eq!(r.map(|r| r.cmd), Err(FOCUSED_PANE), "{what}: P0's, the selected pane's, refused");
        focus(cx, w, &c0);
    }
}
