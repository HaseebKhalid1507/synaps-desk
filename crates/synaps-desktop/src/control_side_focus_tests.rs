//! app-control G1's side rule (DESIGN v4.1 §4.4 G1: "no side may close
//! while it holds the focus holder"; Shady #258): a side holds the keys
//! when what has them is drawn in it, by GPUI's dispatch tree
//! ([`crate::views::owned`]), whatever took them. An agent's plan that
//! closes that side, asked or yielding to a split, is refused
//! `not_allowed: focused_pane`, and the user's keys, D, read book and fold
//! are where they were, after the call and after the next frame. The
//! owners come with the lane's watch, never before (§1.7; Shady #261 R1),
//! and no close is admitted before a frame has drawn them.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, FocusHandle, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point,
};

use super::oracle_tests::d;
use super::ui_tests::agent;
use super::*;
use crate::split_motion_tests::{Conn, frame, on_a_listing};

/// A window `size` on A, both sides open and drawn, and the daemon's
/// ends kept.
#[allow(clippy::type_complexity)]
fn both_open(
    cx: &mut TestAppContext,
    name: &str,
    size: (f32, f32),
) -> (AnyWindowHandle, Entity<AppView>, synaps_client::Client, Conn, std::sync::mpsc::Receiver<Conn>) {
    let (w, view, client, a, attaches, _events) = on_a_listing(cx, name, size, false);
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    (w, view, client, a, attaches)
}

/// What has the keys now.
fn keys(cx: &mut TestAppContext, w: AnyWindowHandle) -> Option<FocusHandle> {
    cx.update_window(w, |_, window, cx| window.focused(cx)).expect("the window")
}

/// `verb`, the agent's, refused as G1's, and nothing of the user's moved:
/// the keys (`held`), D, read book and fold, and the layout, after the
/// call and after the next frame.
fn refused_keeping(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb, held: &FocusHandle) {
    let (before, rev) = (d(cx, w, view), view.read_with(cx, |v, _| v.rev()));
    assert_eq!(agent(cx, w, view, verb), Err(FOCUSED_PANE), "{verb:?}: G1, the side holding the keys");
    for when in ["after the call", "after its frame"] {
        assert_eq!(keys(cx, w).as_ref(), Some(held), "{verb:?}: the keys where they were, {when}");
        assert_eq!(d(cx, w, view), before, "{verb:?}: the user's D, read book and fold, {when}");
        assert_eq!(view.read_with(cx, |v, _| v.rev()), rev, "{verb:?}: the layout, {when}");
        frame(cx, w);
    }
}

/// The left side: the user's click on the rail's find gives it the keys.
/// On main the world said no side holds them (`focus_in: [false; 2]`), so
/// the rail's close was admitted and the keys fell to the window's root.
/// The agent's close of the rail is refused, the keys in the find; the
/// right panel holds none, so its close is admitted, the keys still in
/// the find. (The agent's first turn starts the watch, and the owners
/// with it: `agent`, `pointer_seen`.)
#[gpui_kit::test]
fn an_agents_close_of_the_rail_whose_find_has_the_keys_is_refused(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches) = both_open(cx, "g1-rail-find", (1400., 900.));
    let at = VisualTestContext::from_window(w, cx).debug_bounds("rail-find").expect("the rail's find, drawn").center();
    VisualTestContext::from_window(w, cx).simulate_click(at, Modifiers::none());
    frame(cx, w);
    let find = view.read_with(cx, |v, cx| v.find_input.read(cx).focus_handle(cx));
    assert_eq!(keys(cx, w), Some(find.clone()), "the user's click: the rail's find has the keys");
    refused_keeping(cx, w, &view, &Verb::PanelSet { rail: Some(false), right: None }, &find);
    assert!(view.read_with(cx, |v, _| !v.panels.rail_collapsed), "the rail open");
    let r = agent(cx, w, &view, &Verb::PanelSet { rail: None, right: Some(false) });
    assert!(r.is_ok(), "the right panel holds no keys: its close admitted ({r:?})");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(find), "the keys in the rail's find");
}

/// The right side, explicit and by yielding. Nothing drawn in the right
/// panel takes the keys today (no field, text view or focus tracker in
/// `render_right`, nor in its strip); its owner, the one handle drawn at
/// its root once the lane watches, stands in for one. The rail holds
/// none: its close is admitted, the keys where they were.
#[gpui_kit::test]
fn an_agents_close_of_the_right_panel_holding_the_keys_is_refused_and_so_is_its_yield(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches) = both_open(cx, "g1-right", (1400., 900.));
    crate::split_motion_tests::pointer_seen(cx, w, &view);
    let held = view.read_with(cx, |v, _| v.lane.owners.as_ref().expect("made with the watch").sides[1].clone());
    cx.update_window(w, |_, window, cx| window.focus(&held, cx)).expect("the window");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(held.clone()), "the keys in the right panel, drawn");
    assert_eq!(super::ui_tests::world(cx, w, &view).focus_in, [false, true], "the right side holds them, the rail none");
    refused_keeping(cx, w, &view, &Verb::PanelSet { rail: None, right: Some(false) }, &held);
    // A split the right panel would yield to (`a_split_that_yields_a_side_cuts_it`).
    let split = Verb::PaneSplit { pane: crate::pane::PaneId::nth(0), side: Some(crate::split::Side::Right) };
    let closes = view.read_with(cx, |v, _| {
        let p = v.plan(&split, 1.).expect("planned");
        policy::delta(&p.before, &p.after).closes
    });
    assert_eq!(closes, [false, true], "the right panel yields to it");
    refused_keeping(cx, w, &view, &split, &held);
    assert!(view.read_with(cx, |v, _| !v.panels.right_collapsed && v.panes.iter().count() == 1), "the right panel open, one pane");
    let r = agent(cx, w, &view, &Verb::PanelSet { rail: Some(false), right: None });
    assert!(r.is_ok(), "the rail holds no keys: its close admitted ({r:?})");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(held), "the keys in the right panel");
}

/// G1's owners come with the watch (Any's first switch on), never before
/// (§1.7), and no close slips in before a frame has drawn them (Shady
/// #261 R1). The rail's find has the keys with Any off: no owner made.
/// Any, and in its turn the agent's close of the rail: the owners made,
/// no frame has drawn them, and the close held by the watch's blind start
/// (G4), never judged on an owner no frame has drawn. Once a frame has
/// drawn them, G1's, blind or not. STOP, and Any again: the same owners
/// and the watch kept, G1's at once. The keys in the find throughout.
#[gpui_kit::test]
fn the_sides_owners_come_with_the_watch_and_no_close_slips_in_before_a_frame_draws_them(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches) = both_open(cx, "g1-owners", (1400., 900.));
    let at = VisualTestContext::from_window(w, cx).debug_bounds("rail-find").expect("the rail's find, drawn").center();
    VisualTestContext::from_window(w, cx).simulate_click(at, Modifiers::none());
    frame(cx, w);
    let find = view.read_with(cx, |v, cx| v.find_input.read(cx).focus_handle(cx));
    assert_eq!(keys(cx, w), Some(find.clone()), "the user's click: the rail's find has the keys");
    assert!(view.read_with(cx, |v, _| !v.lane.watching && v.lane.owners.is_none()), "Any off: no watch, no owner made");
    let close = Verb::PanelSet { rail: Some(false), right: None };
    // Any, and the close in the same turn: before any frame.
    let (drawn, r) = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.control_any(window, cx).expect("Any");
                let drawn = v.lane.owners.as_ref().map(|o| o.sides.each_ref().map(|h| h.is_rendered(window)));
                (drawn, v.agent(close.clone(), window, cx))
            })
        })
        .expect("the window");
    assert_eq!(drawn, Some([false; 2]), "made with the watch, and no frame has drawn them");
    assert_eq!(r, Err(policy::UNKNOWN_INPUT), "held by the watch's blind start (6b-3: no button known yet)");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(find.clone()), "the keys in the find");
    let drawn = cx
        .update_window(w, |_, window, cx| view.read(cx).lane.owners.as_ref().map(|o| o.sides[0].is_rendered(window)))
        .expect("the window");
    assert_eq!(drawn, Some(true), "a frame drew the rail's owner");
    assert!(view.read_with(cx, |v, _| v.lane.blind()), "the pointer not seen yet");
    refused_keeping(cx, w, &view, &close, &find);
    VisualTestContext::from_window(w, cx).simulate_mouse_move(point(px(-8.), px(-8.)), None, Modifiers::none());
    assert!(view.read_with(cx, |v, _| !v.lane.blind()), "the pointer seen");
    refused_keeping(cx, w, &view, &close, &find);
    // STOP, and Any again.
    let owners = view.read_with(cx, |v, _| v.lane.owners.as_ref().map(|o| o.sides.clone()));
    view.update(cx, |v, cx| v.control_stop(cx));
    frame(cx, w);
    assert!(view.read_with(cx, |v, _| !v.control_on() && v.lane.watching), "stopped, the watch kept");
    assert_eq!(keys(cx, w), Some(find.clone()), "STOP: the keys where they were");
    let (same, r) = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.control_any(window, cx).expect("Any again");
                (v.lane.owners.as_ref().map(|o| o.sides.clone()) == owners, v.agent(close.clone(), window, cx))
            })
        })
        .expect("the window");
    assert!(same, "the same owners: made once a run, as the watch is");
    assert_eq!(r, Err(FOCUSED_PANE), "Any again: G1's at once, its owners drawn all along");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(find), "the keys in the find");
    assert!(view.read_with(cx, |v, _| !v.panels.rail_collapsed), "the rail open");
}
