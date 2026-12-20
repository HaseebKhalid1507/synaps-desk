//! app-control D2b-3's activation (DESIGN v4.1 §4.4; Shady #229 B1): a
//! window as the app builds it (`AppView::new`), Any on, its verbs routed
//! from the lane, and every safeguard holding on that path, at Full,
//! Reduced and Off:
//! - G1 the focused pane is the user's, G3 text the user hasn't sent,
//!   G4 a press held, G5 the pointer over what it would change;
//! - re-aim: the press fence, a later change taking the aim back, two
//!   commits before one frame;
//! - STOP before the change is presented, and STOP operable while
//!   regions are unpointed (the top bar is no region);
//! - the change marks, inert and started by the first frame drawn.
//!
//! G2 (a card's pane frozen) needs a daemon's prompt: `control_ui_tests`
//! covers it on `AppView::agent`, the path this one ends in.
//!
//! Turns are taken by hand (`control_inject`, `control_turn`): the test
//! scheduler takes no wake from the lane's thread. The real pump is the
//! platform smoke's (the activation checklist).

use cards_spec::control::{Code, Fault, Why};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};
use serde_json::json;
use synaps_client::control::ToDesk;

use super::control_lane_ui_tests::{any, call, turn};
use super::control_route_ui_tests::{built, err, ok, panes, split_on};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::lease::JUST_MOVED;
use crate::mark::Region;
use crate::motion::Level;
use crate::pane::PaneId;

const P0: PaneId = PaneId::FIRST;
const P1: PaneId = PaneId::nth(1);

/// The centre of region `r` as the window lays it out now.
fn drawn_at(cx: &mut TestAppContext, view: &Entity<AppView>, r: Region) -> Point<Pixels> {
    view.read_with(cx, |v, _| {
        let l = crate::layout::effective(&v.layout_in(v.fx.scale()));
        let window = (v.width, v.height, crate::chrome::top_h(v.top_short));
        let (rect, _) = crate::mark::region_at(&l, window, r).expect("drawn");
        point(px(rect.x + rect.w / 2.), px(rect.y + rect.h / 2.))
    })
}

fn hover(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>) {
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
}

/// A press and release at `at`: whether it reached the window's targets,
/// and the aims before it (a failing assertion's message).
fn press(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Point<Pixels>) -> (bool, String) {
    let now = cx.executor().now();
    let was = view.read_with(cx, |v, _| format!("pressed at {at:?}, now {now:?}, aims {:?}", v.aims));
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    (view.read_with(cx, |v, _| v.aims.note.is_none()), was)
}

fn acts(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Point<Pixels>, what: &str) {
    let (acted, was) = press(cx, w, view, at);
    assert!(acted, "{what}: refused, {was}");
}

fn refused(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Point<Pixels>, what: &str) {
    let (acted, was) = press(cx, w, view, at);
    assert!(!acted, "{what}: acted, {was}");
}

/// The pointer leaves: G5's lease ends (it would refuse the next turn).
fn pointer_gone(cx: &mut TestAppContext, view: &Entity<AppView>) {
    view.update(cx, |v, _| v.lane.pointer = None);
}

/// A window as the app builds it, split panes on, Any on, at `lvl`.
fn live(cx: &mut TestAppContext, lvl: Level) -> (AnyWindowHandle, Entity<AppView>, cards_spec::control::GrantId) {
    let (w, view) = built(cx);
    // D2b-3's flip makes this the default; until then the test turns it on.
    view.update(cx, |v, _| v.verbs_live = true);
    motion_level(cx, &view, lvl);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    (w, view, g)
}

#[gpui_kit::test]
fn a_built_window_with_any_routes_the_verbs_and_the_press_fence_holds_at_full(cx: &mut TestAppContext) {
    routed_and_fenced(cx, Level::Full);
}

#[gpui_kit::test]
fn a_built_window_with_any_routes_the_verbs_and_the_press_fence_holds_at_reduced(cx: &mut TestAppContext) {
    routed_and_fenced(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_built_window_with_any_routes_the_verbs_and_the_press_fence_holds_at_off(cx: &mut TestAppContext) {
    routed_and_fenced(cx, Level::Off);
}

fn routed_and_fenced(cx: &mut TestAppContext, lvl: Level) {
    {
        let (w, view, g) = live(cx, lvl);
        let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
        assert_eq!(r["result"], json!({ "pane": "p2" }), "{lvl:?}: routed and run");
        assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P0, "{lvl:?}: the focus stays (G1, I4)");
        let (regions, marked) = view.read_with(cx, |v, _| (v.aims.regions(), v.marks.shown().collect::<Vec<_>>()));
        assert!(regions.contains(&Region::Pane(P1)), "{lvl:?}: the new pane unpointed: {regions:?}");
        assert!(marked.contains(&Region::Pane(P1)), "{lvl:?}: and marked from its first frame: {marked:?}");
        let unplanned = view.read_with(cx, |v, _| v.aims.unplanned.clone());
        assert_eq!(unplanned, vec![], "{lvl:?}: the oracle (§4.4): nothing moved that the plan didn't list");
        let at = drawn_at(cx, &view, Region::Pane(P1));
        refused(cx, w, &view, at, &format!("{lvl:?}: a parked press"));
        assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P0, "{lvl:?}: reached nothing");
        hover(cx, w, at);
        let aimed = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).and_then(|a| a.aimed)).expect("re-aimed");
        refused(cx, w, &view, at, &format!("{lvl:?}: under 600 ms after its frame"));
        cx.executor().advance_clock((aimed + JUST_MOVED).saturating_duration_since(cx.executor().now()));
        acts(cx, w, &view, at, &format!("{lvl:?}: re-aimed and 600 ms on"));
        assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "{lvl:?}: the user's press selected P1");
        // The marks are paint: a press on one is a press on what is under it.
        assert_eq!(panes(cx, &view), 2);
    }
}

/// B1 (Shady #253), at the boundary, on the lane's path: Any starts the
/// watch, and until it sees the pointer the button is unknown, so the
/// relay's verb is `busy: gesture`: in Any's own turn's wake, before a
/// frame drew the watch; and after frames drew it, the pointer still. The
/// first move (outside every region: no lease) ends it, and the verb runs.
#[gpui_kit::test]
fn any_starts_the_watch_and_a_verb_waits_for_its_first_sight_of_the_pointer(cx: &mut TestAppContext) {
    let (w, view) = built(cx);
    view.update(cx, |v, _| v.verbs_live = true);
    motion_level(cx, &view, Level::Off);
    split_on(cx, &view, true);
    let g = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).unwrap().expect("Any");
    let f = err(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Gesture), "the first call: nothing seen");
    settle(cx, w, 8);
    let f = err(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 2)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Gesture), "the watch drawn, the pointer still");
    assert_eq!(panes(cx, &view), 1, "nothing refused changed anything");
    hover(cx, w, point(px(-8.), px(-8.)));
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 3)));
    assert_eq!(r["result"], json!({ "pane": "p2" }), "seen, no button, outside every region: run");
}

/// B1 with #244's wake: a verb sent with `--wait`, held on the blind
/// start's `busy: gesture`, runs at the pump's next look after the watch's
/// first sight of the pointer, long before its wait is up. The move
/// nudges the pump (nothing notifies: `pointer_watch`), and the look
/// finds its verdict changed (`control_turn`: judged again, as the window
/// is now). With the pointer still, an update nudges it and the look runs
/// nothing.
#[gpui_kit::test]
fn a_call_held_on_the_blind_start_runs_at_the_first_sight_of_the_pointer(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (w, view) = built(cx);
    view.update(cx, |v, _| v.verbs_live = true);
    motion_level(cx, &view, Level::Off);
    split_on(cx, &view, true);
    let g = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).unwrap().expect("Any");
    settle(cx, w, 8);
    let mut msg = call("pane.split", json!({ "side": "right" }), g, 1);
    let ToDesk::Call { call: c, .. } = &mut msg else { unreachable!("a call") };
    (c.wait_ms, c.deadline_ms) = (5_000, 15_000);
    let t0 = cx.executor().now();
    assert!(turn(cx, w, &view, msg).is_none(), "held, not answered");
    // The pump's looks, by hand, until it has nothing to do.
    let looks = |cx: &mut TestAppContext| {
        let mut n = 0;
        while cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap() {
            n += 1;
            assert!(n < 16, "the pump never ran dry");
            settle(cx, w, 8);
        }
        n
    };
    looks(cx);
    let held = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.lane.blind(), v.ctl.as_ref().expect("Any's state").kept.len()));
    assert_eq!((held(cx), panes(cx, &view)), ((true, 0), 1), "blind: held, nothing run");
    let nudged = Arc::new(AtomicUsize::new(0));
    let k = nudged.clone();
    view.update(cx, |v, _| v.ctl.as_mut().expect("Any's state").wake = Some(Arc::new(move || _ = k.fetch_add(1, Ordering::SeqCst))));
    // An update, the pointer still: a nudge, and the look runs nothing.
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(nudged.load(Ordering::SeqCst) > 0, "an update nudges the pump");
    assert_eq!(looks(cx), 0, "nothing it waits on changed: no run");
    assert_eq!(held(cx), (true, 0), "still blind, still held");
    // The watch's first sight: a move outside every region, no button.
    let was = nudged.load(Ordering::SeqCst);
    hover(cx, w, point(px(-8.), px(-8.)));
    assert!(!view.read_with(cx, |v, _| v.lane.blind()), "seen");
    assert!(nudged.load(Ordering::SeqCst) > was, "the first sight nudged the pump");
    assert!(looks(cx) > 0, "the next look runs it");
    let r = view.update(cx, |v, _| v.ctl.as_mut().expect("Any's state").kept.pop());
    assert_eq!(ok(r)["result"], json!({ "pane": "p2" }), "run once the pointer was seen");
    assert_eq!(panes(cx, &view), 2);
    assert!(cx.executor().now() < t0 + std::time::Duration::from_millis(5_000), "before its wait was up");
    assert_eq!(looks(cx), 0, "drained: once");
    assert_eq!(view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any's state").kept.len()), 0, "one answer");
}

#[gpui_kit::test]
fn on_the_lanes_path_g1_g3_g4_and_g5_refuse(cx: &mut TestAppContext) {
    let (w, view, g) = live(cx, Level::Off);
    ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    // G1: no --pane is the focused pane, the user's.
    let f = err(turn(cx, w, &view, call("scroll.to", json!({ "_": ["bottom"] }), g, 2)));
    assert_eq!(f.fault, Fault::with(Code::NotAllowed, Why::FocusedPane), "G1");
    // G5: the pointer over p2.
    let over = drawn_at(cx, &view, Region::Pane(P1));
    hover(cx, w, over);
    let f = err(turn(cx, w, &view, call("pane.close", json!({ "_": ["p2"] }), g, 3)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Pointer), "G5");
    pointer_gone(cx, &view);
    // G4: a press held, anywhere.
    let corner = point(px(700.), px(880.));
    VisualTestContext::from_window(w, cx).simulate_mouse_down(corner, MouseButton::Left, Modifiers::none());
    let f = err(turn(cx, w, &view, call("pane.close", json!({ "_": ["p2"] }), g, 4)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Gesture), "G4");
    VisualTestContext::from_window(w, cx).simulate_mouse_up(corner, MouseButton::Left, Modifiers::none());
    pointer_gone(cx, &view);
    // G3: text in p2's composer the user hasn't sent.
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| v.in_pane(P1, |v| v.panes.cur.composer.update(cx, |s, cx| s.set_value("not sent", window, cx))))
    })
    .expect("the window");
    settle(cx, w, 8);
    let f = err(turn(cx, w, &view, call("pane.close", json!({ "_": ["p2"] }), g, 5)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::UnsentText), "G3");
    assert_eq!(panes(cx, &view), 2, "nothing refused changed anything");
}

#[gpui_kit::test]
fn a_later_change_and_two_commits_before_a_frame_on_the_lanes_path(cx: &mut TestAppContext) {
    let (w, view, g) = live(cx, Level::Full);
    ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    let at = drawn_at(cx, &view, Region::Pane(P1));
    hover(cx, w, at);
    let first = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).cloned()).expect("p2 unpointed by the split");
    assert!(first.aimed.is_some(), "re-aimed");
    pointer_gone(cx, &view);
    // Two calls taken in one UI turn, one frame after both. Scrolls: a
    // layout verb's flight is under way until a frame lands it, so a
    // second layout verb before that frame is busy (G4).
    let tx = view.update(cx, |v, _| v.control_inject());
    tx.send(call("scroll.to", json!({ "_": ["top"], "pane": "p2" }), g, 2)).unwrap();
    tx.send(call("scroll.to", json!({ "_": ["bottom"], "pane": "p2" }), g, 3)).unwrap();
    let took = cx
        .update_window(w, |_, window, cx| view.update(cx, |v, cx| (v.control_turn(window, cx), v.control_turn(window, cx))))
        .expect("the window");
    assert_eq!(took, (true, true), "both in one turn");
    let kept = view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("Any").kept));
    assert!(kept.iter().all(|r| r.outcome.is_ok()), "both ran: {kept:?}");
    let again = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).cloned()).expect("unpointed again");
    assert!(again.generation >= first.generation + 2 && again.aimed.is_none(), "{first:?} then {again:?}");
    settle(cx, w, 8);
    let drawn = view.read_with(cx, |v, _| v.aims.recorder().borrow().iter().find(|d| d.region == Region::Pane(P1)).map(|d| d.generation));
    assert_eq!(drawn, Some(again.generation), "the frame after both drew the latest");
    cx.executor().advance_clock(JUST_MOVED * 2);
    let at = drawn_at(cx, &view, Region::Pane(P1));
    refused(cx, w, &view, at, "the old aim counts for nothing");
    hover(cx, w, at);
    cx.executor().advance_clock(JUST_MOVED);
    acts(cx, w, &view, at, "re-aimed at the frame after both");
}

#[gpui_kit::test]
fn stop_in_the_commits_own_turn_before_any_frame_presents_it(cx: &mut TestAppContext) {
    let (w, view, g) = live(cx, Level::Off);
    let tx = view.update(cx, |v, _| v.control_inject());
    tx.send(call("pane.split", json!({ "side": "right" }), g, 1)).unwrap();
    let fences = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any").desk.fences().clone());
    let epoch = fences.epoch();
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            assert!(v.control_turn(window, cx), "the split");
            v.control_stop(cx);
        })
    })
    .expect("the window");
    settle(cx, w, 8);
    assert_eq!(fences.epoch(), epoch + 1, "STOP, before the split was presented");
    assert_eq!(panes(cx, &view), 2, "what committed stays");
}

#[gpui_kit::test]
fn stop_clicked_while_regions_are_unpointed_acts(cx: &mut TestAppContext) {
    let (w, view, g) = live(cx, Level::Off);
    ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert!(!view.read_with(cx, |v, _| v.aims.regions().is_empty()), "a region unpointed");
    let fences = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any").desk.fences().clone());
    let epoch = fences.epoch();
    let stop = VisualTestContext::from_window(w, cx).debug_bounds("control-stop").expect("STOP drawn").center();
    acts(cx, w, &view, stop, "STOP is never unpointed");
    settle(cx, w, 8);
    assert_eq!(fences.epoch(), epoch + 1, "STOP acted");
}
