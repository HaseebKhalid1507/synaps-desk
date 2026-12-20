//! D2's 6b-3 (Shady's plan-6b3 review): the pointer's buttons from the
//! watch's start, end to end in a window with Any on and a waiting call.
//!
//! - **One already-parked request**, held for buttons not known, then the
//!   platform's readiness (X11: the server's answer, handed over in
//!   order; Wayland: a leave; macOS: a move with none held), then any
//!   ordinary lease left: exactly one commit, its receipt, the note gone.
//! - **The handoff** (X11): admission held across the whole of it, an
//!   event GPUI dispatches between the probe's ask and its answer's turn
//!   drops the answer (counted late), a stale generation's answer is
//!   nobody's, a failed or partial probe or a broken order leaves the
//!   buttons not known, and the probe is asked again only while a call is
//!   held on it, from a still pointer, a bounded number of times.
//! - **The note** says buttons not known and nothing else (a known press
//!   is a press), and goes with readiness, the call's commit, its
//!   deadline, its cancel and STOP, each on its own.

use std::rc::Rc;
use std::time::{Duration, Instant};

use cards_spec::control::frame::{DeskCancel, EntryState};
use cards_spec::control::{Code, Fault, GrantId, Why};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, MouseExitEvent, NavigationDirection, PlatformInput, TestAppContext,
    VisualTestContext, point, px,
};
use serde_json::json;
use synaps_client::control::{Reply, ToDesk};

use super::control_lane_ui_tests::{call, drawn, turn};
use super::control_route_ui_tests::{panes, split_on, window};
use super::settle;
use crate::app::AppView;
use crate::buttons::{Buttons, Known, PROBE_QUIET, PROBE_TRIES, PROBE_WITHIN, Platform, Probed, Saw, Scope};
use crate::control::{Barrier, Lane, Pointer, Ready};
use crate::control_ui::note_words;

/// Any on as the user switches it, on `platform`, X11's order barrier
/// `ordered`: the watch starts, and the frames after draw it (readiness).
fn any_on(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, platform: Platform, ordered: bool) -> GrantId {
    any_with(cx, w, view, platform, Barrier(Rc::new(move |_| ordered)))
}

/// [`any_on`], X11's order barrier `barrier` (each ask takes the one set
/// as it's asked).
fn any_with(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, platform: Platform, barrier: Barrier) -> GrantId {
    view.update(cx, |v, _| {
        v.lane.watch.platform_is = Some(platform);
        v.lane.watch.barrier = Some(barrier);
    });
    let g = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).unwrap().expect("Any");
    settle(cx, w, 8);
    g
}

/// `pane.split --side right` as call `n`, `--wait` `wait_ms`, its
/// deadline 10 s past it.
fn split(g: GrantId, n: u8, wait_ms: u64) -> ToDesk {
    let mut m = call("pane.split", json!({ "side": "right" }), g, n);
    let ToDesk::Call { call: c, .. } = &mut m else { unreachable!("a call") };
    (c.wait_ms, c.deadline_ms) = (wait_ms, wait_ms + 10_000);
    m
}

/// The pump, by hand, until it has nothing to do: what the desk answered.
fn pumped(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Vec<Reply> {
    let mut turns = 0;
    while cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap() {
        turns += 1;
        assert!(turns < 64, "the pump never ran dry");
        settle(cx, w, 2);
    }
    view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("Any's state").kept))
}

/// Probe `i`'s answer, `got`, given; the window's turns after it.
fn answer(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, i: usize, got: Probed) {
    let tx = view.read_with(cx, |v, _| v.lane.watch.asked.get(i).cloned()).unwrap_or_else(|| panic!("probe {i} never asked"));
    tx.try_send(got).expect("the probe's answer, taken");
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// The note: the window's flag, and drawn.
fn note(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (bool, bool) {
    let flag = view.read_with(cx, |v, _| v.ctl.as_ref().is_some_and(|c| c.note));
    (flag, drawn(cx, w, "control-note"))
}

fn asked(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.lane.watch.asked.len())
}

fn ready(cx: &mut TestAppContext, view: &Entity<AppView>) -> Ready {
    view.read_with(cx, |v, _| v.lane.watch.ready)
}

fn buttons(cx: &mut TestAppContext, view: &Entity<AppView>) -> Known {
    view.read_with(cx, |v, _| v.lane.buttons)
}

/// The waiting call's entry at the desk.
fn entry(cx: &mut TestAppContext, view: &Entity<AppView>, m: &ToDesk) -> Option<EntryState> {
    let ToDesk::Call { call: c, .. } = m else { unreachable!("a call") };
    view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.table().held(&c.request_id).map(|h| h.is))
}

/// The desk's next wake, reached on the test's clock; the pump's turns.
fn to_wake(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Vec<Reply> {
    let wake = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.next_wake()).expect("a wake");
    cx.executor().advance_clock(wake.saturating_duration_since(cx.executor().now()));
    cx.run_until_parked();
    pumped(cx, w, view)
}

/// The test's clock moved on by `d`, nothing run: GPUI's own
/// `advance_clock` runs what's ready first, at the old time
/// (`gpui-pre-scheduler 0.3.12 test_scheduler.rs:451-480`), so an answer
/// already in would be taken before the clock moved.
fn clock_only(ex: &gpui_kit::BackgroundExecutor, d: Duration) {
    ex.dispatcher().as_test().expect("the test's dispatcher").scheduler().clock().advance(d);
}

/// X11's seed's lease, out: as LEASE after it.
fn seed_out(cx: &mut TestAppContext, view: &Entity<AppView>) {
    let past = Instant::now() - crate::lease::LEASE - Duration::from_millis(1);
    view.update(cx, |v, _| v.lane.watch.seeded = Some(past));
}

/// All five, as GPUI names them.
const FIVE: [MouseButton; 5] = [
    MouseButton::Left,
    MouseButton::Right,
    MouseButton::Middle,
    MouseButton::Navigate(NavigationDirection::Back),
    MouseButton::Navigate(NavigationDirection::Forward),
];

/// The user's every button, pressed and released in turn, between moves
/// with none held: as far as any event goes, all five known released.
fn every_button(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    for b in FIVE {
        vcx.simulate_mouse_down(on_the_bar(), b, Modifiers::none());
        vcx.simulate_mouse_up(on_the_bar(), b, Modifiers::none());
    }
    vcx.simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    settle(cx, w, 8);
}

/// A fence that holds, counting its calls.
fn counted() -> (Barrier, Rc<std::cell::Cell<u32>>) {
    let n = Rc::new(std::cell::Cell::new(0));
    let m = n.clone();
    (
        Barrier(Rc::new(move |_| {
            m.set(m.get() + 1);
            true
        })),
        n,
    )
}

fn scope(cx: &mut TestAppContext, view: &Entity<AppView>) -> Scope {
    view.read_with(cx, |v, _| v.lane.watch.scope)
}

/// Over the top bar: no pane's, and no side's.
fn on_the_bar() -> gpui_kit::Point<gpui_kit::Pixels> {
    point(px(700.), px(12.))
}

fn committed(rs: &[Reply], id: u64) {
    assert_eq!(rs.len(), 1, "one answer: {rs:?}");
    let r = rs[0].outcome.as_ref().expect("committed");
    assert_eq!((&r["result"], r.get("replayed"), rs[0].id), (&json!({ "pane": "p2" }), None, id), "{r}");
}

/// The case Shady asked for, on X11: one already-parked request, held for
/// buttons not known (the note says so); the server's answer, handed over
/// in order, nothing held; then the seed's lease (where the pointer is
/// isn't asked: G5 everywhere, LEASE, renewed by nothing) holds it, the
/// note gone (that's G5's, not the buttons'); its end, and exactly one
/// commit and its receipt. No fresh id: the same call, once.
#[gpui_kit::test]
fn one_parked_call_then_x11s_answer_commits_once(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, true);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (1, Ready::Asked { epoch: 0 }), "readiness: the server asked, once");
    let m = split(g, 1, 5_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    assert!(pumped(cx, w, &view).is_empty(), "the probe out: nothing runs");
    assert_eq!((entry(cx, &view, &m), panes(cx, &view)), (Some(EntryState::Waiting), 1));
    assert_eq!(note(cx, w, &view), (true, true), "the note: buttons not known");
    let words = view.read_with(cx, |v, _| note_words(v.lane.watch.platform, v.lane.may_ask()));
    assert_eq!(words, "Waiting for pointer state — release buttons and hold the pointer still a moment.");
    // Under the top bar, over the panes: the chip and STOP stay in reach.
    let top = view.read_with(cx, |v, _| crate::chrome::top_h(v.top_short));
    let at = VisualTestContext::from_window(w, cx).debug_bounds("control-note").expect("drawn");
    assert_eq!(at.origin.y, px(top + 6.), "under the top bar");
    answer(cx, w, &view, 0, Probed::Known(Buttons::NONE));
    assert_eq!(buttons(cx, &view), Known::default(), "the server's: none held, all known");
    let seeded = view.read_with(cx, |v, _| v.lane.watch.seeded).expect("seeded");
    assert!(pumped(cx, w, &view).is_empty(), "the seed's lease holds it");
    assert_eq!((entry(cx, &view, &m), note(cx, w, &view)), (Some(EntryState::Waiting), (false, false)), "held by G5: no note");
    assert_eq!(
        view.read_with(cx, |v, _| (v.lane.watch.seeded, v.aims.is_empty())),
        (Some(seeded), true),
        "renewed by nothing, nothing re-aimed"
    );
    seed_out(cx, &view);
    let rs = to_wake(cx, w, &view);
    committed(&rs, 1);
    assert_eq!((entry(cx, &view, &m), panes(cx, &view)), (Some(EntryState::Committed), 2));
    assert!(pumped(cx, w, &view).is_empty(), "once");
    assert_eq!(note(cx, w, &view), (false, false));
    assert_eq!(asked(cx, &view), 1, "asked once");
}

/// The handoff keeps admission held across all of it, and an event GPUI
/// dispatches in it drops the answer: the barrier's turn plays the
/// server's events read in by its round trip and dispatched (a move, no
/// button) and looks: the buttons still not known, G4 still holding.
/// The answer counts for nothing (late); the move said left, middle and
/// right, not back or forward: still held, the note still up. Asked again
/// only once the pointer has been still `PROBE_QUIET` (the call's own
/// wake), the next answer, in order, says all; then the seed's lease, and
/// the call commits once.
#[gpui_kit::test]
fn an_event_in_the_handoff_drops_the_answer_and_the_next_still_one_says(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let looked = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, v2) = (looked.clone(), view.clone());
    let barrier = move |cx: &mut gpui_kit::App| {
        let first = seen.borrow().is_empty();
        if first {
            let ev = gpui_kit::MouseMoveEvent { position: on_the_bar(), pressed_button: None, modifiers: Modifiers::default() };
            w.update(cx, |_, window, cx| window.dispatch_event(PlatformInput::MouseMove(ev), cx)).unwrap();
        }
        let held = w.update(cx, |_, window, cx| v2.update(cx, |v, cx| (v.lane.blind(), v.world(window, cx).under_way))).unwrap();
        seen.borrow_mut().push(held);
        true
    };
    let g = any_with(cx, w, &view, Platform::X11, Barrier(Rc::new(barrier)));
    let m = split(g, 1, 5_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    answer(cx, w, &view, 0, Probed::Known(Buttons::NONE));
    let unknown = Some(crate::control::policy::UNKNOWN);
    assert_eq!(*looked.borrow(), [(true, unknown)], "in the handoff: not known, held");
    let navs = Buttons::BACK.or(Buttons::FORWARD);
    assert_eq!(buttons(cx, &view), Known { held: Buttons::NONE, unknown: navs }, "the move's alone");
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watch.late, v.lane.watch.ready, v.lane.watch.seeded)), (1, Ready::Idle, None));
    assert!(pumped(cx, w, &view).is_empty(), "still held");
    assert_eq!(note(cx, w, &view), (true, true), "still the note");
    // Not asked again until the pointer has been still: its wake is then.
    let quiet = view.read_with(cx, |v, _| v.lane.watch.quiet).expect("the answer's time");
    let at = view.read_with(cx, |v, _| v.lane.reask_at()).expect("asked again then");
    assert_eq!(at, quiet + PROBE_QUIET);
    view.update(cx, |v, _| v.lane.watch.quiet = Some(Instant::now() - PROBE_QUIET));
    assert!(to_wake(cx, w, &view).is_empty(), "its wake: refused again, the probe asked again");
    assert_eq!((asked(cx, &view), ready(cx, &view)), (2, Ready::Asked { epoch: 1 }));
    answer(cx, w, &view, 1, Probed::Known(Buttons::NONE));
    assert_eq!(looked.borrow().len(), 2, "the second handoff, no event in it");
    assert_eq!(buttons(cx, &view), Known::default());
    assert!(pumped(cx, w, &view).is_empty(), "the seed's lease");
    seed_out(cx, &view);
    committed(&to_wake(cx, w, &view), 1);
    assert_eq!(panes(cx, &view), 2);
}

/// An event before the answer comes: the answer is stale, whatever it
/// says (left held, here), and dropped; the buttons are what the events
/// said.
#[gpui_kit::test]
fn an_event_before_the_answer_makes_it_stale(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let _g = any_on(cx, w, &view, Platform::X11, true);
    VisualTestContext::from_window(w, cx).simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    answer(cx, w, &view, 0, Probed::Known(Buttons::LEFT));
    let navs = Buttons::BACK.or(Buttons::FORWARD);
    assert_eq!(buttons(cx, &view), Known { held: Buttons::NONE, unknown: navs });
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watch.late, v.lane.watch.seeded)), (1, None));
}

/// A watch that ends and starts again: what the first asked is nobody's.
/// Its task went with it (its answer finds no one); an answer of its
/// generation given the new watch counts for nothing (late); the new
/// watch's own says.
#[gpui_kit::test]
fn an_answer_of_another_watch_is_nobodys(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, true);
    let first = view.read_with(cx, |v, _| v.lane.watch.generation);
    view.update(cx, |v, _| v.lane_unwatch());
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watching, v.lane.watch.probe.is_none())), (false, true));
    view.update(cx, |v, cx| v.lane_watch(cx));
    settle(cx, w, 8);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (2, Ready::Asked { epoch: 0 }), "the new watch asked");
    let old = view.read_with(cx, |v, _| v.lane.watch.asked.first().cloned()).expect("the first watch asked");
    assert!(old.try_send(Probed::Known(Buttons::NONE)).is_err(), "the first's task is gone");
    view.update(cx, |v, cx| v.lane_answer(first, Probed::Known(Buttons::NONE), true, cx));
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watch.late, v.lane.watch.seeded, v.lane.blind())), (1, None, true), "nobody's");
    let m = split(g, 1, 0);
    let f = turn(cx, w, &view, m).expect("answered").outcome.expect_err("held");
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Gesture), "still: busy: gesture");
    answer(cx, w, &view, 1, Probed::Known(Buttons::NONE));
    assert_eq!((buttons(cx, &view), view.read_with(cx, |v, _| v.lane.watch.late)), (Known::default(), 1), "its own says");
}

/// Readiness is the drawn frame's, once (`lane_ready`'s first guard on
/// its own, Shady #256): the same frame's again, the probe already out,
/// asks nothing more; the one asked then says.
#[gpui_kit::test]
fn readiness_of_the_same_frame_again_asks_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let _g = any_on(cx, w, &view, Platform::X11, true);
    let now = view.read_with(cx, |v, _| v.lane.watch.generation);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (1, Ready::Asked { epoch: 0 }));
    view.update(cx, |v, cx| v.lane_ready(now, cx));
    settle(cx, w, 8);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (1, Ready::Asked { epoch: 0 }), "the same frame again: nothing");
    assert_eq!(view.read_with(cx, |v, _| v.lane.watch.tries), 1);
    answer(cx, w, &view, 0, Probed::Known(Buttons::NONE));
    assert_eq!(buttons(cx, &view), Known::default(), "the one asked says");
}

/// Readiness is its own watch's (`lane_ready`'s second guard on its own):
/// a frame of a watch since ended, the new watch's frame drawn, asks
/// nothing for it; the new frame's own readiness asks.
#[gpui_kit::test]
fn readiness_of_another_watchs_frame_asks_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let _g = any_on(cx, w, &view, Platform::X11, true);
    let first = view.read_with(cx, |v, _| v.lane.watch.generation);
    let now = view.update(cx, |v, cx| {
        v.lane_unwatch();
        v.lane_watch(cx);
        let now = v.lane_draws().expect("the new watch's frame");
        v.lane_ready(first, cx);
        now
    });
    assert_ne!(now, first);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (1, Ready::Drawn), "an old frame's: nothing");
    view.update(cx, |v, cx| v.lane_ready(now, cx));
    assert_eq!((asked(cx, &view), ready(cx, &view)), (2, Ready::Asked { epoch: 0 }), "its own: asked");
}

/// What leaves the buttons not known: a failed probe, a partial one (a
/// button GPUI doesn't report held), an answer whose order couldn't be
/// made. Each is asked again only while a call is held on it, once the
/// pointer is still, `PROBE_TRIES` times a watch at most; then the note
/// says the window can't read them.
#[gpui_kit::test]
fn a_probe_that_says_nothing_leaves_them_unknown_and_is_asked_a_few_times(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, false);
    let m = split(g, 1, 30_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    let outcomes = [Probed::Known(Buttons::NONE), Probed::Partial, Probed::Failed, Probed::Failed];
    assert_eq!(outcomes.len(), PROBE_TRIES as usize);
    for (i, got) in outcomes.into_iter().enumerate() {
        assert_eq!(asked(cx, &view), i + 1, "ask {i}");
        answer(cx, w, &view, i, got);
        assert!(view.read_with(cx, |v, _| v.lane.blind() && v.lane.watch.seeded.is_none()), "{got:?}: not known");
        assert!(pumped(cx, w, &view).is_empty(), "{got:?}: held");
        assert_eq!(note(cx, w, &view), (true, true), "{got:?}: the note");
        if i + 1 == PROBE_TRIES as usize {
            break;
        }
        assert!(view.read_with(cx, |v, _| v.lane.may_ask()), "{got:?}: it may be asked again: the note says so");
        // Not before the pointer has been still: the held call's wake is
        // then (the answer set it).
        view.update(cx, |v, cx| v.lane_reask(cx));
        settle(cx, w, 8);
        assert_eq!(asked(cx, &view), i + 1, "{got:?}: not at once");
        let wake = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.next_wake()).expect("a wake");
        // (PROBE_QUIET from the answer, on the real clock: a little less.)
        let left = wake.saturating_duration_since(cx.executor().now());
        assert!(left <= PROBE_QUIET && left > PROBE_QUIET / 2, "{got:?}: the call's wake, when it may be asked: {left:?}");
        view.update(cx, |v, _| v.lane.watch.quiet = Some(Instant::now() - PROBE_QUIET));
        let rs = to_wake(cx, w, &view);
        assert!(rs.is_empty(), "{got:?}: refused again, the probe asked again: {rs:?}");
    }
    assert_eq!(view.read_with(cx, |v, _| v.lane.watch.late), 1, "the answer with no order: late");
    assert_eq!(asked(cx, &view), PROBE_TRIES as usize, "no more");
    assert_eq!(view.read_with(cx, |v, _| (v.lane.reask_at(), v.lane.may_ask())), (None, false));
    let words = view.read_with(cx, |v, _| note_words(v.lane.watch.platform, v.lane.may_ask()));
    assert_eq!(words, "Waiting for pointer state — this window can't read the pointer's buttons. STOP ends control.");
    assert_eq!((panes(cx, &view), entry(cx, &view, &m)), (1, Some(EntryState::Waiting)));
}

/// A probe not answered within PROBE_WITHIN failed (its thread held up
/// where its own bound doesn't reach: a TCP display's name resolved, a
/// full backlog, the authority file read): its answer, if it comes, finds
/// no one; the buttons stay unknown, the call held, and the probe may be
/// asked again.
#[gpui_kit::test]
fn a_probe_past_its_bound_failed_and_its_answer_finds_no_one(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, true);
    let m = split(g, 1, 30_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    assert_eq!(ready(cx, &view), Ready::Asked { epoch: 0 });
    cx.executor().advance_clock(PROBE_WITHIN - Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(ready(cx, &view), Ready::Asked { epoch: 0 }, "not yet");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(ready(cx, &view), Ready::Idle, "failed at its bound");
    let tx = view.read_with(cx, |v, _| v.lane.watch.asked.first().cloned()).expect("probe 0 asked");
    assert!(tx.try_send(Probed::Known(Buttons::NONE)).is_err(), "its answer, late, finds no one");
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| (v.lane.blind(), v.lane.watch.seeded, v.lane.watch.late)), (true, None, 0), "nothing handed over");
    assert!(pumped(cx, w, &view).is_empty(), "still held");
    assert_eq!((entry(cx, &view, &m), panes(cx, &view), note(cx, w, &view)), (Some(EntryState::Waiting), 1, (true, true)));
    assert!(view.read_with(cx, |v, _| v.lane.reask_at()).is_some(), "it may be asked again");
}

/// The ask's deadline, enforced where the answer is taken (Shady #256 B2):
/// an answer in as the deadline passes, both ready when the probe's task
/// next runs (GPUI's `with_timeout` takes the answer first), is late: no
/// seed, nothing counted, the buttons unknown, the call held, the probe
/// may be asked again. Already expired, it isn't fenced either (Shady #256
/// B1's tightening): no round trip on GPUI's connection for an answer
/// that acceptance would refuse.
#[gpui_kit::test]
fn an_answer_ready_with_its_deadline_passed_is_late(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let (fence, fenced) = counted();
    let g = any_with(cx, w, &view, Platform::X11, fence);
    let m = split(g, 1, 30_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    let tx = view.read_with(cx, |v, _| v.lane.watch.asked.first().cloned()).expect("probe 0 asked");
    tx.try_send(Probed::Known(Buttons::NONE)).expect("in its channel");
    clock_only(&cx.executor(), PROBE_WITHIN + Duration::from_millis(1));
    cx.run_until_parked();
    settle(cx, w, 8);
    let state = view.read_with(cx, |v, _| (v.lane.blind(), v.lane.watch.seeded, v.lane.watch.late, v.lane.watch.ready));
    assert_eq!(state, (true, None, 1, Ready::Idle), "late, whatever it says: nothing taken");
    assert_eq!(fenced.get(), 0, "expired: not fenced");
    assert_eq!((scope(cx, &view), view.read_with(cx, |v, _| v.lane.watch.tries)), (Scope::Uncounted, 1), "nothing counted; one asked");
    assert!(pumped(cx, w, &view).is_empty(), "still held");
    assert_eq!((entry(cx, &view, &m), panes(cx, &view)), (Some(EntryState::Waiting), 1));
    assert!(view.read_with(cx, |v, _| v.lane.reask_at()).is_some(), "it may be asked again");
}

/// One in at the deadline itself, the timer ready with it, is taken: the
/// deadline is the ask's and PROBE_WITHIN, inclusive, fenced and accepted.
#[gpui_kit::test]
fn an_answer_at_its_deadline_is_taken(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let (fence, fenced) = counted();
    let _g = any_with(cx, w, &view, Platform::X11, fence);
    let tx = view.read_with(cx, |v, _| v.lane.watch.asked.first().cloned()).expect("probe 0 asked");
    tx.try_send(Probed::Known(Buttons::NONE)).expect("in its channel");
    clock_only(&cx.executor(), PROBE_WITHIN);
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(buttons(cx, &view), Known::default(), "taken");
    assert_eq!(view.read_with(cx, |v, _| (v.lane.watch.seeded.is_some(), v.lane.watch.late)), (true, 0));
    assert_eq!((fenced.get(), scope(cx, &view)), (1, Scope::One), "fenced once; one master pointer counted");
}

/// The deadline runs from the ask, not from when the probe's task first
/// runs: a task first run past it fails at once, without waiting again,
/// and its answer then finds no one.
#[gpui_kit::test]
fn a_probe_first_run_past_its_deadline_fails_at_once(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let _g = any_on(cx, w, &view, Platform::X11, true);
    // A new watch, its readiness by hand: asked, its task not yet run.
    view.update(cx, |v, cx| {
        v.lane_unwatch();
        v.lane_watch(cx);
        let now = v.lane_draws().expect("the new watch's frame");
        v.lane_ready(now, cx);
    });
    assert_eq!((asked(cx, &view), ready(cx, &view)), (2, Ready::Asked { epoch: 0 }));
    clock_only(&cx.executor(), PROBE_WITHIN + Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(ready(cx, &view), Ready::Idle, "failed at once");
    let tx = view.read_with(cx, |v, _| v.lane.watch.asked.get(1).cloned()).expect("probe 1 asked");
    assert!(tx.try_send(Probed::Known(Buttons::NONE)).is_err(), "its answer finds no one");
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| (v.lane.blind(), v.lane.watch.seeded)), (true, None), "nothing taken");
}

/// The handoff's time counts toward the deadline: an answer in time whose
/// fence (GPUI's round trip; the test's here) comes back past it is late,
/// ordered or not.
#[gpui_kit::test]
fn an_answer_handed_over_past_its_deadline_is_late(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let slow = Barrier(Rc::new(|cx: &mut gpui_kit::App| {
        clock_only(cx.background_executor(), PROBE_WITHIN + Duration::from_millis(1));
        true
    }));
    let _g = any_with(cx, w, &view, Platform::X11, slow);
    answer(cx, w, &view, 0, Probed::Known(Buttons::NONE));
    assert_eq!(view.read_with(cx, |v, _| (v.lane.blind(), v.lane.watch.seeded, v.lane.watch.late)), (true, None, 1), "late");
}

/// The fence follows only an answer that could say the buttons (Shady
/// #256 B1): a failed, a partial or a many-pointers answer asks nothing of
/// GPUI's connection; a known one asks once. A fence that fails (no reply:
/// the ordering stage itself) leaves that answer late, nothing seeded;
/// one that holds lets it say the buttons. Each a watch of its own.
#[gpui_kit::test]
fn only_a_known_answer_is_fenced(cx: &mut TestAppContext) {
    use std::cell::Cell;
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let (fenced, holds) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (n, ok) = (fenced.clone(), holds.clone());
    let b = Barrier(Rc::new(move |_| {
        n.set(n.get() + 1);
        ok.get()
    }));
    let _g = any_with(cx, w, &view, Platform::X11, b);
    let known = Probed::Known(Buttons::NONE);
    let cases =
        [(Probed::Failed, false, 0), (Probed::Partial, false, 0), (Probed::ManyPointers, false, 0), (known, false, 1), (known, true, 1)];
    for (i, (got, fence_holds, fences)) in cases.into_iter().enumerate() {
        if i > 0 {
            view.update(cx, |v, cx| {
                v.lane_unwatch();
                v.lane_watch(cx);
            });
            settle(cx, w, 8);
        }
        fenced.set(0);
        holds.set(fence_holds);
        answer(cx, w, &view, i, got);
        assert_eq!(fenced.get(), fences, "{got:?}, the fence holding {fence_holds}: fenced");
        let seeded = view.read_with(cx, |v, _| (v.lane.watch.seeded.is_some(), v.lane.blind()));
        assert_eq!(seeded, (fence_holds, !fence_holds), "{got:?}, the fence holding {fence_holds}: seeded, known");
    }
    assert_eq!(view.read_with(cx, |v, _| v.lane.watch.late), 1, "the known answer whose fence failed: late");
}

/// More than one master pointer (Shady #256 B3): GPUI's events don't say
/// whose they are, so none could keep one master's buttons apart from
/// another's. Admission stays held for the watch, whatever comes after
/// the answer: every button pressed and released and moves (all five
/// known, as far as events go), the pointer's lease long out. Asked no
/// more; the note says the window can't read them. The call's deadline,
/// its cancel and STOP still answer it, nothing run.
#[gpui_kit::test]
fn many_master_pointers_hold_admission_for_the_watch_whatever_the_events_say(cx: &mut TestAppContext) {
    for how in ["deadline", "cancel", "stop"] {
        let (w, view) = window(cx);
        split_on(cx, &view, true);
        let g = any_on(cx, w, &view, Platform::X11, true);
        let m = split(g, 1, 2_000);
        assert_eq!(turn(cx, w, &view, m.clone()), None, "{how}: held");
        answer(cx, w, &view, 0, Probed::ManyPointers);
        let after =
            |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.lane.blind(), v.lane.watch.seeded, v.lane.may_ask(), v.lane.reask_at()));
        assert_eq!((after(cx), scope(cx, &view)), ((true, None, false, None), Scope::Many), "{how}: not known, asked no more");
        every_button(cx, w);
        assert_eq!(buttons(cx, &view), Known::default(), "{how}: all five known, as far as events go");
        let long_ago = Instant::now() - crate::lease::LEASE - Duration::from_millis(1);
        view.update(cx, |v, _| v.lane.pointer = v.lane.pointer.map(|p| Pointer { moved: long_ago, ..p }));
        let why = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.world(window, cx).under_way)).unwrap();
        assert_eq!(why, Some(crate::control::policy::UNKNOWN), "{how}: G4's, for the buttons not known");
        assert_eq!(view.read_with(cx, |v, _| v.lane.lease_left(Instant::now())), None, "{how}: no lease left");
        assert_eq!((after(cx), scope(cx, &view)), ((true, None, false, None), Scope::Many), "{how}: still: no event says whose");
        assert!(pumped(cx, w, &view).is_empty(), "{how}: held");
        assert_eq!((entry(cx, &view, &m), panes(cx, &view), note(cx, w, &view)), (Some(EntryState::Waiting), 1, (true, true)));
        let words = view.read_with(cx, |v, _| note_words(v.lane.watch.platform, v.lane.may_ask()));
        assert_eq!(words, "Waiting for pointer state — this window can't read the pointer's buttons. STOP ends control.");
        let rs = match how {
            "deadline" => to_wake(cx, w, &view),
            "cancel" => {
                let ToDesk::Call { call: c, .. } = &m else { unreachable!() };
                let tx = view.update(cx, |v, _| v.control_inject());
                tx.send(ToDesk::Cancel { conn: 1, cancel: DeskCancel { request_id: c.request_id.clone(), call: 1 } }).unwrap();
                pumped(cx, w, &view)
            }
            _ => {
                view.update(cx, |v, cx| v.control_stop(cx));
                settle(cx, w, 8);
                view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("its entry lingers").kept))
            }
        };
        assert_eq!(rs.len(), 1, "{how}: answered: {rs:?}");
        let f = rs[0].outcome.as_ref().expect_err("not run");
        if how == "deadline" {
            assert_eq!(f.fault, Fault::with(Code::Busy, Why::Gesture), "its deadline: busy: gesture");
        }
        assert_eq!((note(cx, w, &view), panes(cx, &view), asked(cx, &view)), ((false, false), 1, 1), "{how}: nothing ran; asked once");
    }
}

/// Both sides of the probe's handoff (Shady #256 B3): every button said
/// by events before the answer counts for nothing while X11's master
/// pointers aren't counted (the call held); the answer, more than one,
/// holds after the same again. Only a new watch counts again: its one
/// master pointer's answer seeds, and the call commits once.
#[gpui_kit::test]
fn events_before_the_count_say_nothing_and_only_a_new_watch_counts_again(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, true);
    let m = split(g, 1, 30_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    every_button(cx, w);
    assert_eq!((buttons(cx, &view), scope(cx, &view)), (Known::default(), Scope::Uncounted), "all five, by events; not counted");
    assert!(view.read_with(cx, |v, _| v.lane.blind()), "not counted: not known");
    assert!(pumped(cx, w, &view).is_empty(), "held before the answer");
    assert_eq!(note(cx, w, &view), (true, true));
    answer(cx, w, &view, 0, Probed::ManyPointers);
    assert_eq!(scope(cx, &view), Scope::Many, "taken, though events came after the ask");
    every_button(cx, w);
    assert!(view.read_with(cx, |v, _| v.lane.blind()), "still not known");
    assert!(pumped(cx, w, &view).is_empty(), "held after the answer");
    assert_eq!((entry(cx, &view, &m), panes(cx, &view), asked(cx, &view)), (Some(EntryState::Waiting), 1, 1));
    // A new watch: counted anew, and its own answer says.
    view.update(cx, |v, cx| {
        v.lane_unwatch();
        v.lane_watch(cx);
    });
    settle(cx, w, 8);
    assert_eq!((scope(cx, &view), asked(cx, &view)), (Scope::Uncounted, 2), "the new watch: not counted, asked");
    answer(cx, w, &view, 1, Probed::Known(Buttons::NONE));
    assert_eq!((scope(cx, &view), buttons(cx, &view)), (Scope::One, Known::default()), "one master pointer, none held");
    assert!(pumped(cx, w, &view).is_empty(), "the seed's lease");
    seed_out(cx, &view);
    committed(&to_wake(cx, w, &view), 1);
    assert_eq!(panes(cx, &view), 2);
}

/// A probe that failed counts nothing: every button said by events still
/// says nothing (the call held, the probe may be asked again). An answer
/// that counts one master pointer, partial or not, lets what the events
/// said count: with all five known released, the call commits once (no
/// mask taken, so no seed's lease).
#[gpui_kit::test]
fn uncounted_events_say_nothing_until_an_answer_counts_one(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, true);
    let m = split(g, 1, 30_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    answer(cx, w, &view, 0, Probed::Failed);
    every_button(cx, w);
    assert_eq!((buttons(cx, &view), scope(cx, &view)), (Known::default(), Scope::Uncounted));
    assert!(pumped(cx, w, &view).is_empty(), "held: not counted");
    assert!(view.read_with(cx, |v, _| v.lane.reask_at()).is_some(), "it may be asked again, once the pointer is still");
    view.update(cx, |v, _| v.lane.watch.quiet = Some(Instant::now() - PROBE_QUIET));
    assert!(to_wake(cx, w, &view).is_empty(), "its wake: refused again, the probe asked again");
    assert_eq!(asked(cx, &view), 2);
    answer(cx, w, &view, 1, Probed::Partial);
    assert_eq!((scope(cx, &view), view.read_with(cx, |v, _| v.lane.watch.seeded)), (Scope::One, None), "counted; no mask");
    let rs = pumped(cx, w, &view);
    committed(&rs, 1);
    assert_eq!((entry(cx, &view, &m), panes(cx, &view)), (Some(EntryState::Committed), 2));
}

/// The rule itself, on X11's reports (Shady #256 B3): every button's
/// press and release and a move with none held leave all five known, and
/// admission still held unless one pointer's events said them.
#[test]
fn admission_needs_one_pointers_events_and_every_button_known() {
    let at = point(px(1.), px(1.));
    for (scope, blind) in [(Scope::Uncounted, true), (Scope::One, false), (Scope::Many, true)] {
        let mut lane = Lane::default();
        (lane.buttons, lane.watch.platform, lane.watch.scope) = (Known::START, Platform::X11, scope);
        assert!(lane.blind(), "{scope:?}: none known yet");
        lane.saw(at, Saw::Move(None));
        for b in FIVE {
            lane.saw(at, Saw::Down(b));
            lane.saw(at, Saw::Up(b));
        }
        assert_eq!(lane.buttons, Known::default(), "{scope:?}: all five known, none held");
        assert_eq!((lane.blind(), lane.watch.scope), (blind, scope), "{scope:?}: the events' word alone");
    }
}

/// X11's answer with a chord held: a press known is G4's press, not the
/// note's; one release isn't all released; the second is, then the seed's
/// lease, then the call.
#[gpui_kit::test]
fn a_chord_the_server_says_is_held_ends_with_its_last_release(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::X11, true);
    let m = split(g, 1, 5_000);
    assert_eq!(turn(cx, w, &view, m), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    answer(cx, w, &view, 0, Probed::Known(Buttons::LEFT.or(Buttons::RIGHT)));
    assert!(pumped(cx, w, &view).is_empty(), "a chord held");
    assert_eq!(note(cx, w, &view), (false, false), "a press known: no note");
    let under_way = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.world(window, cx).under_way)).unwrap();
    assert_eq!(under_way, Some(crate::control::policy::GESTURE), "G4: a press");
    VisualTestContext::from_window(w, cx).simulate_mouse_up(on_the_bar(), MouseButton::Right, Modifiers::none());
    assert!(pumped(cx, w, &view).is_empty(), "left still held");
    assert_eq!(buttons(cx, &view).held, Buttons::LEFT);
    VisualTestContext::from_window(w, cx).simulate_mouse_up(on_the_bar(), MouseButton::Left, Modifiers::none());
    assert_eq!(buttons(cx, &view), Known::default());
    assert!(pumped(cx, w, &view).is_empty(), "the seed's lease");
    seed_out(cx, &view);
    view.update(cx, |v, _| v.lane.pointer = None);
    committed(&to_wake(cx, w, &view), 1);
}

/// Wayland: nothing to ask, so readiness says nothing; a move (with none
/// or with a button), a press and a release say nothing of the rest, the
/// pointer inside, however long (no time-based amnesty). The note says
/// what to do. The leave ends it (the no-remaining-grab rule): one commit.
/// Re-entry's move changes nothing; a press after it is a press.
#[gpui_kit::test]
fn on_wayland_a_parked_call_waits_for_the_leave(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::Wayland, true);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (0, Ready::Settled), "nothing to ask");
    // A wait of WAIT_MAX_MS, the most the desk holds one.
    let m = split(g, 1, 30_000);
    assert_eq!(turn(cx, w, &view, m.clone()), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    let words = view.read_with(cx, |v, _| note_words(v.lane.watch.platform, v.lane.may_ask()));
    assert_eq!(words, "Waiting for pointer state — release buttons, then move the pointer out of this window and back.");
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    vcx.simulate_mouse_move(on_the_bar(), Some(MouseButton::Right), Modifiers::none());
    vcx.simulate_mouse_up(on_the_bar(), MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    assert!(pumped(cx, w, &view).is_empty(), "moves, a press and its release: still not known");
    cx.executor().advance_clock(Duration::from_secs(25));
    cx.run_until_parked();
    let rs = pumped(cx, w, &view);
    assert!(rs.is_empty(), "however long: {rs:?}");
    assert_eq!(note(cx, w, &view), (true, true));
    let exit = MouseExitEvent { position: on_the_bar(), pressed_button: None, modifiers: Modifiers::default() };
    cx.update_window(w, |_, window, cx| window.dispatch_event(PlatformInput::MouseExited(exit), cx)).unwrap();
    assert_eq!(buttons(cx, &view), Known::default(), "the leave: all known");
    committed(&pumped(cx, w, &view), 1);
    assert_eq!((panes(cx, &view), note(cx, w, &view)), (2, (false, false)));
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    assert_eq!(buttons(cx, &view), Known::default(), "re-entry: nothing");
    VisualTestContext::from_window(w, cx).simulate_mouse_down(on_the_bar(), MouseButton::Left, Modifiers::none());
    assert_eq!(buttons(cx, &view).held, Buttons::LEFT, "a press after it");
}

/// macOS: no probe (6b-3-mac); a move with no button held says all.
#[gpui_kit::test]
fn on_macos_a_move_with_none_held_says_all(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::Mac, true);
    assert_eq!((asked(cx, &view), ready(cx, &view)), (0, Ready::Settled));
    let m = split(g, 1, 5_000);
    assert_eq!(turn(cx, w, &view, m), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    let exit = MouseExitEvent { position: on_the_bar(), pressed_button: None, modifiers: Modifiers::default() };
    cx.update_window(w, |_, window, cx| window.dispatch_event(PlatformInput::MouseExited(exit), cx)).unwrap();
    assert!(pumped(cx, w, &view).is_empty(), "its leave says nothing");
    VisualTestContext::from_window(w, cx).simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    committed(&pumped(cx, w, &view), 1);
}

/// The note goes with each way a held call ends, each on its own: its
/// deadline, its cancel, STOP. Never on its own clock.
#[gpui_kit::test]
fn the_note_goes_with_the_deadline_the_cancel_and_stop(cx: &mut TestAppContext) {
    for how in ["deadline", "cancel", "stop"] {
        let (w, view) = window(cx);
        split_on(cx, &view, true);
        let g = any_on(cx, w, &view, Platform::Wayland, true);
        let m = split(g, 1, 2_000);
        assert_eq!(turn(cx, w, &view, m.clone()), None, "{how}: held");
        assert!(pumped(cx, w, &view).is_empty());
        assert_eq!(note(cx, w, &view), (true, true), "{how}: the note");
        let rs = match how {
            "deadline" => to_wake(cx, w, &view),
            "cancel" => {
                let ToDesk::Call { call: c, .. } = &m else { unreachable!() };
                let tx = view.update(cx, |v, _| v.control_inject());
                tx.send(ToDesk::Cancel { conn: 1, cancel: DeskCancel { request_id: c.request_id.clone(), call: 1 } }).unwrap();
                pumped(cx, w, &view)
            }
            _ => {
                view.update(cx, |v, cx| v.control_stop(cx));
                settle(cx, w, 8);
                view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("its entry lingers").kept))
            }
        };
        assert_eq!(rs.len(), 1, "{how}: answered: {rs:?}");
        assert!(rs[0].outcome.is_err(), "{how}: not run");
        assert_eq!((note(cx, w, &view), panes(cx, &view)), ((false, false), 1), "{how}: the note gone, nothing ran");
    }
}

/// The note never notifies on its own: a move that changes no verdict
/// runs nothing and redraws nothing.
#[gpui_kit::test]
fn a_move_that_changes_no_verdict_runs_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any_on(cx, w, &view, Platform::Wayland, true);
    assert_eq!(turn(cx, w, &view, split(g, 1, 30_000)), None, "held");
    assert!(pumped(cx, w, &view).is_empty());
    VisualTestContext::from_window(w, cx).simulate_mouse_move(on_the_bar(), None, Modifiers::none());
    let looked = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
    assert!(!looked, "nothing to do");
    assert_eq!(note(cx, w, &view), (true, true));
}

/// The note's words, each platform's: what it waits for and what the user
/// can do there (Shady's, for Wayland).
#[test]
fn the_notes_words_say_what_to_do() {
    let wait = "Waiting for pointer state — ";
    let cases = [
        (Platform::X11, true, "release buttons and hold the pointer still a moment."),
        (Platform::X11, false, "this window can't read the pointer's buttons. STOP ends control."),
        (Platform::Wayland, true, "release buttons, then move the pointer out of this window and back."),
        (Platform::Mac, false, "release buttons, then move the pointer."),
        (Platform::Synthetic, true, "release buttons, then move the pointer."),
    ];
    for (platform, asks, words) in cases {
        assert_eq!(note_words(platform, asks), format!("{wait}{words}"), "{platform:?} {asks}");
    }
}

/// X11's seed holds G5 everywhere for LEASE from its answer, not a moment
/// past it.
#[test]
fn the_seeds_lease_ends_at_lease() {
    let t = Instant::now();
    let mut lane = crate::control::Lane::default();
    lane.watch.seeded = Some(t);
    let lease = crate::lease::LEASE;
    assert!(lane.lease_all(t) && lane.lease_all(t + lease - Duration::from_nanos(1)), "within it");
    assert!(!lane.lease_all(t + lease), "at LEASE: gone");
    assert_eq!(lane.lease_left(t + lease - Duration::from_millis(1)), Some(Duration::from_millis(1)));
    assert_eq!(lane.lease_left(t + lease), None);
}
