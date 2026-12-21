//! app-control G1's side rule (DESIGN v4.1 §4.4 G1: "no side may close
//! while it holds the focus holder"; Shady #258): a side holds the keys
//! when what has them is drawn in it, by GPUI's dispatch tree
//! ([`crate::views::owned`]), whatever took them. An agent's plan that
//! closes that side, asked or yielding to a split, is refused
//! `not_allowed: focused_pane`, and the user's keys, D, read book and fold
//! are where they were, after the call and after the next frame. The
//! owners come with the lane's watch, never before (§1.7; Shady #261 R1),
//! and no close is admitted before a frame has drawn them.
//!
//! And G1's rows rule (I4; Shady's ruling on the I4 plan, option B): while
//! the keys are in the focused pane's message list, by that pane's own
//! owner, any plan that changes that pane's width or height is refused the
//! same way, whatever it names. A row the resize leaves undrawn would take
//! them with it (the ignored traces this closes: `control_trace_tests`).

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, FocusHandle, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point,
};

use super::oracle_tests::d;
use super::ui_tests::{P0, P1, agent, poll, world};
use super::*;
use crate::split_motion_tests::{A, B, Conn, frame, on_a_listing, pointer_seen, rest};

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
pub(super) fn keys(cx: &mut TestAppContext, w: AnyWindowHandle) -> Option<FocusHandle> {
    cx.update_window(w, |_, window, cx| window.focused(cx)).expect("the window")
}

/// `verb`, the agent's, refused as G1's, and nothing of the user's moved:
/// the keys (`held`), D, read book and fold, and the layout, after the
/// call and after the next frame.
pub(super) fn refused_keeping(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, verb: &Verb, held: &FocusHandle) {
    let (before, rev) = (d(cx, w, view), view.read_with(cx, |v, _| v.rev()));
    assert_eq!(agent(cx, w, view, verb), Err(FOCUSED_PANE), "{verb:?}: G1's");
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
    pointer_seen(cx, w, &view);
    let held = view.read_with(cx, |v, _| v.lane.owners.as_ref().expect("made with the watch").sides[1].clone());
    cx.update_window(w, |_, window, cx| window.focus(&held, cx)).expect("the window");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(held.clone()), "the keys in the right panel, drawn");
    assert_eq!(world(cx, w, &view).focus_in, [false, true], "the right side holds them, the rail none");
    refused_keeping(cx, w, &view, &Verb::PanelSet { rail: None, right: Some(false) }, &held);
    // A split the right panel would yield to (`a_split_that_yields_a_side_cuts_it`).
    let split = Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) };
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

// ── G1's rows rule (I4) ───────────────────────────────────────────────

/// The pointer out of the window: no lease on any region.
fn away(cx: &mut TestAppContext, w: AnyWindowHandle) {
    VisualTestContext::from_window(w, cx).simulate_mouse_move(point(px(-8.), px(-8.)), None, Modifiers::none());
}

/// The user's click on the latest text row drawn in pane `p`'s list, once
/// nothing moves ([`rest`]), at the middle of its text's drawn part, clear
/// of the list's top and foot and of what the list draws over its rows
/// there (the blocks-above pill, whose click walks; the find bar). A pane
/// an agent's change touched takes no press until it is re-aimed (I7,
/// `control_reaim_tests`): the pointer moves there first, after a still
/// frame, and the press comes `JUST_MOVED` after that frame (a press
/// without, in every pane an agent had split, reached nothing). Its text
/// view has the keys (the kit's `track_focus` and selection; the pane's
/// own press leaves them to the click's target). The row's item and the
/// view's handle.
pub(super) fn click_a_row(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, p: PaneId) -> (u64, FocusHandle) {
    /// How far from the list's top and foot the click stays.
    const CLEAR: f32 = 48.;
    rest(cx, w, view);
    let mut vcx = VisualTestContext::from_window(w, cx);
    let list = vcx.debug_bounds(String::leak(format!("pane-list {}", p.index()))).expect("the pane's list, drawn");
    let over: Vec<_> = [format!("blocks-above {}", p.index()), format!("find-bar {}", p.index())]
        .into_iter()
        .filter_map(|s| vcx.debug_bounds(String::leak(s)))
        .collect();
    let (id, at, text) = view
        .read_with(cx, |v, cx| {
            let pane = v.panes.get(p).expect("the pane");
            let texts = pane.texts.borrow();
            pane.disp.iter().enumerate().rev().find_map(|(ix, d)| {
                let row = pane.list.bounds_for_item(ix)?;
                let text = texts.view_of(d.id)?.read(cx).bounds();
                // The text as the row has it now (a kept view's bounds are
                // its last paint's), within the list, clear of its ends.
                let top = text.top().max(row.top()).max(list.top() + px(CLEAR));
                let bottom = text.bottom().min(row.bottom()).min(list.bottom() - px(CLEAR));
                let at = point(text.center().x, (top + bottom) / 2.);
                let clear = bottom - top > px(8.) && list.contains(&at) && !over.iter().any(|b| b.contains(&at));
                clear.then_some((d.id, at, text))
            })
        })
        .expect("a text row drawn clear in the pane's list");
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
    let aim = view.read_with(cx, |v, _| v.aims.aim(crate::mark::Region::Pane(p)).map(|a| a.aimed));
    if let Some(aimed) = aim {
        let aimed = aimed.expect("the pane re-aimed by the move, after a still frame");
        cx.executor().advance_clock((aimed + crate::lease::JUST_MOVED).saturating_duration_since(cx.executor().now()));
    }
    VisualTestContext::from_window(w, cx).simulate_click(at, Modifiers::none());
    frame(cx, w);
    let (held, composer, root) = view.read_with(cx, |v, cx| {
        let q = v.panes.get(p).expect("the pane");
        let t = q.texts.borrow().view_of(id).expect("the row's view, kept");
        (t.read(cx).focus_handle().clone(), q.composer.read(cx).focus_handle(cx), v.focus.clone())
    });
    let now = keys(cx, w);
    assert_eq!(
        now,
        Some(held.clone()),
        "the user's click at {at:?} (row {id}'s text {text:?}, the list {list:?}, over it {over:?}): row {id}'s text view has the \
         keys, not the pane's composer ({}) or the root ({})",
        now.as_ref() == Some(&composer),
        now.as_ref() == Some(&root)
    );
    (id, held)
}

/// Pane `p`'s width and height before and after `verb`'s plan, as the
/// gates read the layout.
pub(super) fn sizes(cx: &mut TestAppContext, view: &Entity<AppView>, verb: &Verb, p: PaneId) -> ((f32, f32), (f32, f32)) {
    view.read_with(cx, |v, _| {
        let plan = v.plan(verb, 1.).expect("planned");
        let of = |l: &crate::layout::Layout| l.panes.iter().find(|q| q.id == p).map(|q| (q.rect.w, q.rect.h)).expect("the pane, in both");
        (of(&plan.before), of(&plan.after))
    })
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

/// G1's rows rule (I4): the user's click gives a row of P0's transcript
/// the keys, P0 the only pane. Every plan of the agent's that changes P0's
/// width or height is refused `not_allowed: focused_pane`, whatever it
/// names: a split of P0 down or right, `session.open --split` either way,
/// either side's close. Each shrinks or grows P0 on one axis, as checked
/// before it's asked. The keys, D, read book, fold and layout stay as
/// they were, after the call and after its frame, and P0 is still the
/// only pane.
#[gpui_kit::test]
fn an_agents_resize_of_the_focused_pane_whose_rows_have_the_keys_is_refused(cx: &mut TestAppContext) {
    use crate::split::Side::{Down, Right};
    let (w, view, _client, _a, _attaches) = both_open(cx, "i4-rows", (1600., 900.));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0)]);
    pointer_seen(cx, w, &view);
    let (_, held) = click_a_row(cx, w, &view, P0);
    let now = world(cx, w, &view);
    assert_eq!((now.focused, now.in_rows, now.focus_in), (P0, true, [false; 2]), "P0's rows have the keys, no side does");
    let session = |side| Verb::SessionSplit { session: B.into(), pane: P0, side: Some(side) };
    for (verb, change) in [
        (Verb::PaneSplit { pane: P0, side: Some(Down) }, (0, -1)),
        (Verb::PaneSplit { pane: P0, side: Some(Right) }, (-1, 0)),
        (session(Down), (0, -1)),
        (session(Right), (-1, 0)),
        (Verb::PanelSet { rail: None, right: Some(false) }, (1, 0)),
        (Verb::PanelSet { rail: Some(false), right: None }, (1, 0)),
    ] {
        let (was, after) = sizes(cx, &view, &verb, P0);
        assert_eq!((sign(after.0 - was.0), sign(after.1 - was.1)), change, "{verb:?}: P0 from {was:?} to {after:?}");
        refused_keeping(cx, w, &view, &verb, &held);
        assert_eq!(view.read_with(cx, |v, _| v.panes.iter().count()), 1, "{verb:?}: one pane");
    }
}

/// The rule's other side. With P0's composer holding the keys, the agent's
/// split of P0 down commits (P0 halved, the keys still in the composer).
/// With a row of P0's holding them, a plan that keeps P0's size is
/// admitted (Settings in P1), and one that names only P1 but makes P0
/// taller (P1's close) is refused, the keys, D and layout kept.
#[gpui_kit::test]
fn the_composers_keys_let_the_split_commit_and_the_rows_keys_let_a_kept_size(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _attaches) = both_open(cx, "i4-rows-not", (1600., 900.));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0)]);
    pointer_seen(cx, w, &view);
    let composer = view.read_with(cx, |v, cx| v.panes.cur.composer.read(cx).focus_handle(cx));
    cx.update_window(w, |_, window, cx| window.focus(&composer, cx)).expect("the window");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(composer.clone()), "the composer has the keys");
    assert!(!world(cx, w, &view).in_rows, "not P0's rows");
    let down = Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Down) };
    let (was, after) = sizes(cx, &view, &down, P0);
    assert!(after.0 == was.0 && after.1 < was.1, "P0 shorter: {was:?} to {after:?}");
    assert_eq!(agent(cx, w, &view, &down).map(|r| r.pane), Ok(Some(P1)), "admitted, the keys in the composer");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(composer), "the keys still in the composer");
    let (_, held) = click_a_row(cx, w, &view, P0);
    away(cx, w);
    assert!(world(cx, w, &view).in_rows, "P0's rows have the keys");
    let settings = Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P1 };
    let (was, after) = sizes(cx, &view, &settings, P0);
    assert_eq!(was, after, "P0's size kept");
    let r = agent(cx, w, &view, &settings);
    assert!(r.is_ok(), "P0's size kept: admitted ({r:?})");
    frame(cx, w);
    assert_eq!(keys(cx, w), Some(held.clone()), "the keys in P0's row");
    let close = Verb::PaneClose { pane: P1 };
    let (was, after) = sizes(cx, &view, &close, P0);
    assert!(after.0 == was.0 && after.1 > was.1, "P0 taller: {was:?} to {after:?}");
    refused_keeping(cx, w, &view, &close, &held);
    assert_eq!(view.read_with(cx, |v, _| v.panes.iter().count()), 2, "P1 kept");
}

/// Each pane's rows have their own owner, by the pane's id, and the world
/// reads the focused pane's, whichever pane the frame drew last (A in P0,
/// B in P1). The user's click on a row of P1's makes P1 the focused pane:
/// its owner alone holds the keys. A click on a row of P0's: P0's alone,
/// through frames with nothing new and P1's list giving way to a view
/// (Settings, the agent's: P0's size kept). With the keys in P0's
/// composer, the window's root or the rail's find, no rows have them (the
/// find: the rail does).
#[gpui_kit::test]
fn each_panes_rows_have_their_own_owner_and_the_world_reads_the_focused_panes(cx: &mut TestAppContext) {
    let (w, view, _client, _a, _b, _events) = super::ui_tests::a_and_b(cx, "i4-owners", None);
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    let owners = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| {
            let o = view.read(cx).lane.owners.as_ref().expect("made with the watch");
            [P0, P1].map(|p| o.lists[p.index()].contains_focused(window, cx))
        })
        .expect("the window")
    };
    let read = |cx: &mut TestAppContext| {
        let now = world(cx, w, &view);
        (now.focused, now.in_rows, now.focus_in, owners(cx))
    };
    let (_, in_p1) = click_a_row(cx, w, &view, P1);
    assert_eq!(read(cx), (P1, true, [false; 2], [false, true]), "a row of P1's: P1's owner, P1 focused");
    let (_, in_p0) = click_a_row(cx, w, &view, P0);
    assert_ne!(in_p0, in_p1);
    assert_eq!(read(cx), (P0, true, [false; 2], [true, false]), "a row of P0's: P0's owner, P0 focused");
    for _ in 0..4 {
        frame(cx, w);
    }
    assert_eq!((read(cx), keys(cx, w)), ((P0, true, [false; 2], [true, false]), Some(in_p0.clone())), "frames with nothing new");
    away(cx, w);
    let r = agent(cx, w, &view, &Verb::ViewOpen { kind: crate::tabs::Kind::Settings, pane: P1 });
    assert!(r.is_ok(), "Settings in P1, P0's size kept ({r:?})");
    frame(cx, w);
    assert_eq!((read(cx), keys(cx, w)), ((P0, true, [false; 2], [true, false]), Some(in_p0)), "P1's list gone, P0's rows still");
    let (composer, root, find) = view.read_with(cx, |v, cx| {
        (v.panes.get(P0).expect("P0").composer.read(cx).focus_handle(cx), v.focus.clone(), v.find_input.read(cx).focus_handle(cx))
    });
    for (what, h, sides) in
        [("P0's composer", composer, [false; 2]), ("the window's root", root, [false; 2]), ("the rail's find", find, [true, false])]
    {
        cx.update_window(w, |_, window, cx| window.focus(&h, cx)).expect("the window");
        frame(cx, w);
        assert_eq!(keys(cx, w), Some(h), "{what} has the keys");
        assert_eq!(read(cx), (P0, false, sides, [false; 2]), "{what}: no rows have them");
    }
}
