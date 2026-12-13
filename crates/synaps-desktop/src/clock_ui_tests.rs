//! The top bar's clock (BRIEF-clock): where it is and what it reads, its
//! three modes and their timers, the window hidden and the bar too narrow,
//! Settings' Clock row, and the at-rest carve-out: at rest the clock's
//! one timer, once a second on the second, is the only thing that wakes
//! the window, and its frame draws the clock alone.
//!
//! The clock reads a pinned wall time in tests ([`TEST_EPOCH_MS`],
//! 17:43:07.250 UTC when the window opens) that moves with the executor's
//! clock, the one its timer runs on.

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, TestAppContext, VisualTestContext, WindowVisibility, px, size};

use super::settings_continuity_tests::{NARROW, click, drawn, find, page, saved};
use super::{motion_level, open_at, settle, wait};
use crate::app::AppView;
use crate::clock::Mode;
use crate::clock_view::{Clock, Setting, TEST_EPOCH_MS};

fn clock_of(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<Clock> {
    cx.update_window(w, |root, _, cx| {
        let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
        let shell = root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the app's shell"));
        shell.read(cx).clock()
    })
    .expect("the window")
}

fn text(cx: &mut TestAppContext, clock: &Entity<Clock>) -> String {
    clock.read_with(cx, |c, _| c.text().to_string())
}

/// The clock's wall time now (its pinned source).
fn wall(cx: &mut TestAppContext, clock: &Entity<Clock>) -> crate::clock::Wall {
    cx.update(|cx| clock.read(cx).source.wall(cx))
}

fn set_mode(cx: &mut TestAppContext, m: Mode) {
    cx.update(|cx| cx.set_global(Setting(m)));
    cx.run_until_parked();
}

fn bounds(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string()))
}

/// The demo's window at rest, `size`: every session at rest, the
/// synthetic transport's idle session shown, the focus on the window's
/// root (no caret blinks), at Full, past every arrival and glow.
fn at_rest(
    cx: &mut TestAppContext,
    (wd, ht): (f32, f32),
) -> (AnyWindowHandle, Entity<AppView>, async_channel::Receiver<synaps_client::Event>) {
    let (w, view, events) = open_at(cx, (wd, ht), crate::theme::Panels::default().text_size);
    motion_level(cx, &view, crate::motion::Level::Full);
    view.update(cx, |v, cx| {
        for s in &mut v.model.sessions {
            (s.busy, s.awaiting_input, s.subagents_running, s.workers) = (false, 0, 0, Default::default());
        }
        let live = v.panes.cur.live;
        v.model.lives[live].transcript.set_busy(false);
        v.model.rail_gen += 1;
        v.client = None;
        let other = crate::app::Open::Attach { session_id: crate::demo::IDLE_CPU.into(), fallback: None, open: false };
        v.open_tab(other, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    settle(cx, w, 8);
    wait(cx, w, &view, 5_000);
    (w, view, events)
}

/// Window paints, the app's frames, the beat layer's paints, view pane
/// renders; the clock's wakes and renders; the window draws the clock made
/// alone (`fx.clock_alone`, what the other suites set apart).
fn meters(cx: &mut TestAppContext, view: &Entity<AppView>, clock: &Entity<Clock>) -> [u64; 7] {
    let (t, r) = clock.read_with(cx, |c, _| (c.ticks, c.renders));
    view.read_with(cx, |v, _| {
        let fx = &v.fx;
        [fx.window_paints.get(), fx.frames(), fx.layer_paints.get(), fx.pane_renders.get(), t, r, fx.clock_alone.get()]
    })
}

fn delta(a: [u64; 7], b: [u64; 7]) -> [u64; 7] {
    std::array::from_fn(|i| b[i] - a[i])
}

/// The executor on to its next timer (the motion clock with it, as the
/// kit's helpers move it), what that ran, run: how far it went, the
/// clock's wall time there, and what drew.
fn next_wake(cx: &mut TestAppContext, view: &Entity<AppView>, clock: &Entity<Clock>) -> Option<(Duration, crate::clock::Wall, [u64; 7])> {
    let m0 = meters(cx, view, clock);
    let (t0, c0) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    if !cx.dispatcher.advance_clock_to_next_timer() {
        return None;
    }
    let dt = cx.executor().now() - t0;
    view.read_with(cx, |v, _| v.fx.set_clock(c0 + dt));
    cx.run_until_parked();
    Some((dt, wall(cx, clock), delta(m0, meters(cx, view, clock))))
}

/// The clock reads the time, HH:MM:SS by default, at the top bar's right
/// end (the bar's 24 px of padding to its right, nothing after it), in
/// `dim_ch` as the connection text; the root draws it exactly on the
/// place the bar keeps for it, which is as wide as eight mono cells.
#[gpui_kit::test]
fn the_clock_reads_the_time_at_the_bars_right_end(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, NARROW, crate::theme::Panels::default().text_size);
    let clock = clock_of(cx, w);
    // Opened at 17:43:07.250; the kit's window waits a second.
    assert_eq!(text(cx, &clock), "17:43:08");
    assert_eq!(cx.update(|cx| crate::clock_view::mode(cx)), Mode::Seconds, "HH:MM:SS unless chosen");
    let bar = bounds(cx, w, "top-bar").expect("the top bar");
    let place = bounds(cx, w, "top-clock").expect("its place");
    assert_eq!(view.read_with(cx, |v, _| v.clock_slot.bounds()), Some(place), "the slot is where the bar laid it out");
    assert!((f32::from(bar.right()) - 24. - f32::from(place.right())).abs() < 0.5, "at the right end: {bar:?} {place:?}");
    assert!(place.top() >= bar.top() && place.bottom() <= bar.bottom(), "inside the bar: {bar:?} {place:?}");
    let p = cx.update(|cx| crate::theme::palette(cx));
    let drawn_at = bounds(cx, w, &format!("top-clock-text 17:43:08 {}", crate::settings_controls::hex(p.dim_ch))).expect("drawn in dim_ch");
    assert_eq!((drawn_at.origin, drawn_at.size.height), (place.origin, place.size.height), "drawn on its place");
    let cell = view.read_with(cx, |v, _| v.top_words.expect("measured").cell);
    assert!(f32::from(place.size.width) <= 8. * cell + 0.5, "eight cells: {place:?}");
}

/// HH:MM:SS: one timer, to the next whole second of the wall clock, and
/// each tick lands on one (17:43:08.250 opened: 750 ms, then a second at
/// a time, never drifting); a tick moves the text on. Not a millisecond
/// early: 1 ms short of it, nothing.
#[gpui_kit::test]
fn seconds_tick_on_the_second(cx: &mut TestAppContext) {
    let (_w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, _w);
    assert!(clock.read_with(cx, |c, _| c.ticking()), "its timer");
    let w0 = wall(cx, &clock);
    assert_eq!(w0.ms, 250, "the pinned quarter past");
    let due = clock.read_with(cx, |c, _| c.due).expect("due");
    assert_eq!(due - cx.executor().now(), Duration::from_millis(750), "to the next whole second");
    cx.executor().advance_clock(Duration::from_millis(749));
    cx.run_until_parked();
    let t = text(cx, &clock);
    for i in 0..10 {
        let (dt, at, d) = next_wake(cx, &view, &clock).expect("a timer");
        assert_eq!(at.ms, 0, "tick {i}: on a whole second ({at:?})");
        assert_eq!(dt, Duration::from_millis(if i == 0 { 1 } else { 1000 }), "tick {i}: {dt:?}");
        assert_eq!(d[4], 1, "tick {i}: the clock's wake");
    }
    assert_ne!(text(cx, &clock), t);
    let w1 = wall(cx, &clock);
    assert_eq!(crate::clock::text(Mode::Seconds, w1).as_deref(), Some(text(cx, &clock).as_str()));
}

/// The three modes. HH:MM:SS ticks each second; HH:MM reads `17:43` and
/// sleeps to the next whole minute (17:44:00.000), one wake a minute, its
/// place five cells wide; off, no clock in the bar and no timer at all:
/// the window at rest has nothing left to wake it. Back on, it ticks.
#[gpui_kit::test]
fn the_three_modes_and_off_has_no_timer(cx: &mut TestAppContext) {
    let (w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    let eight = f32::from(bounds(cx, w, "top-clock").expect("its place").size.width);
    // HH:MM.
    set_mode(cx, Mode::Minutes);
    settle(cx, w, 8);
    assert_eq!(text(cx, &clock), "17:43");
    let five = f32::from(bounds(cx, w, "top-clock").expect("its place").size.width);
    assert!((five / eight - 5. / 8.).abs() < 0.02, "five cells of eight: {five} {eight}");
    let at = wall(cx, &clock);
    let due = clock.read_with(cx, |c, _| c.due).expect("due") - cx.executor().now();
    assert_eq!(due.as_millis() as u32, 60_000 - at.s * 1000 - at.ms, "to the next whole minute from {at:?}");
    // The second's timer it dropped still sits in the test executor's
    // queue (a dropped timer is not taken out of it) until its time: it
    // runs nothing.
    let m0 = meters(cx, &view, &clock);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!((delta(m0, meters(cx, &view, &clock))[4], text(cx, &clock).as_str()), (0, "17:43"), "no wake in the minute");
    for i in 0..3 {
        let (dt, at, d) = next_wake(cx, &view, &clock).expect("a timer");
        assert_eq!((at.s, at.ms), (0, 0), "wake {i}: on a whole minute ({at:?})");
        assert!(i == 0 || dt == Duration::from_secs(60), "wake {i}: a minute on: {dt:?}");
        assert_eq!((d[4], d[1]), (1, 0), "wake {i}: the clock's, no app frame");
    }
    assert_eq!(text(cx, &clock), "17:46");
    // Off.
    set_mode(cx, Mode::Off);
    settle(cx, w, 8);
    assert!(!clock.read_with(cx, |c, _| c.ticking()), "off: no timer");
    assert!(bounds(cx, w, "top-clock").is_none() && view.read_with(cx, |v, _| v.clock_slot.bounds()).is_none(), "off: no clock in the bar");
    // Past the dropped minute's timer (it runs nothing), then nothing.
    let m0 = meters(cx, &view, &clock);
    cx.executor().advance_clock(Duration::from_secs(60));
    cx.run_until_parked();
    assert_eq!(delta(m0, meters(cx, &view, &clock)), [0; 7], "off: nothing woke, nothing drew");
    assert!(next_wake(cx, &view, &clock).is_none(), "off, at rest: no timer at all");
    // Back on: HH:MM:SS, ticking again.
    set_mode(cx, Mode::Seconds);
    settle(cx, w, 8);
    assert!(clock.read_with(cx, |c, _| c.ticking()), "on again: its timer");
    let (_, at, d) = next_wake(cx, &view, &clock).expect("a timer");
    assert_eq!((at.ms, d[4]), (0, 1), "on the second again");
    assert_eq!(f32::from(bounds(cx, w, "top-clock").expect("its place").size.width), eight);
}

/// A tick's frame draws the clock alone: one window paint, the clock's
/// render, and nothing of the app (its frame replayed from its cache) or
/// its view panes; counted as the clock's alone. An app frame (a notify)
/// is not, though the clock renders in it too (it is drawn uncached).
#[gpui_kit::test]
fn a_tick_draws_the_clock_alone(cx: &mut TestAppContext) {
    let (w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    for i in 0..5 {
        let (_, _, d) = next_wake(cx, &view, &clock).expect("a timer");
        assert_eq!(
            [d[0], d[1], d[3], d[4], d[5], d[6]],
            [1, 0, 0, 1, 1, 1],
            "tick {i}: window paints, app frames, pane renders, clock wakes, clock renders, the clock's alone"
        );
    }
    let m0 = meters(cx, &view, &clock);
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let d = delta(m0, meters(cx, &view, &clock));
    assert_eq!([d[0], d[1], d[4], d[5], d[6]], [1, 1, 0, 1, 0], "an app frame: the clock drawn in it, not its own");
}

/// Hidden (minimised, wholly covered), the window's clock has no timer
/// and nothing of it wakes the window; shown again, it reads the time at
/// once (ten seconds on) and ticks on the second again.
#[gpui_kit::test]
fn a_hidden_window_runs_no_clock(cx: &mut TestAppContext) {
    let (w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    let before = text(cx, &clock);
    VisualTestContext::from_window(w, cx).simulate_visibility_change(WindowVisibility::Hidden);
    cx.run_until_parked();
    assert!(!clock.read_with(cx, |c, _| c.ticking()), "hidden: no timer");
    let m0 = meters(cx, &view, &clock);
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(delta(m0, meters(cx, &view, &clock))[4], 0, "hidden: no wake");
    assert_eq!(text(cx, &clock), before, "hidden: nothing read");
    VisualTestContext::from_window(w, cx).simulate_visibility_change(WindowVisibility::Visible);
    cx.run_until_parked();
    let now = wall(cx, &clock);
    assert_eq!(Some(text(cx, &clock)), crate::clock::text(Mode::Seconds, now), "shown: the time now, at once");
    assert_ne!(text(cx, &clock), before);
    assert!(clock.read_with(cx, |c, _| c.ticking()), "shown: its timer back");
    let (_, at, d) = next_wake(cx, &view, &clock).expect("a timer");
    assert_eq!((at.ms, d[4]), (0, 1), "on the second");
}

/// A window too narrow for it drops the clock (`fit_top`'s order) and
/// its timer with it: while dropped it reads nothing, not even in the
/// app's frames; wide again, the clock is back, the time read at once,
/// ticking.
#[gpui_kit::test]
fn a_bar_too_narrow_drops_the_clock_and_its_timer(cx: &mut TestAppContext) {
    let (w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    VisualTestContext::from_window(w, cx).simulate_resize(size(px(480.), px(900.)));
    settle(cx, w, 8);
    assert!(bounds(cx, w, "top-clock").is_none(), "no room: no clock");
    assert!(!clock.read_with(cx, |c, _| c.ticking()), "dropped: no timer");
    let (m0, before) = (meters(cx, &view, &clock), text(cx, &clock));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    assert_eq!(delta(m0, meters(cx, &view, &clock))[4], 0, "dropped: no wake");
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(delta(m0, meters(cx, &view, &clock))[1], 1, "an app frame");
    assert_eq!(text(cx, &clock), before, "dropped: an app frame reads nothing");
    VisualTestContext::from_window(w, cx).simulate_resize(size(px(1440.), px(900.)));
    settle(cx, w, 8);
    assert!(bounds(cx, w, "top-clock").is_some(), "room again: the clock");
    assert_eq!(Some(text(cx, &clock)), crate::clock::text(Mode::Seconds, wall(cx, &clock)), "the time now");
    assert!(clock.read_with(cx, |c, _| c.ticking()), "ticking again");
}

/// The at-rest carve-out (the desk runs nothing at rest; the clock is the
/// one exception): a window at rest, timer by timer for a minute, every
/// wake is the clock's: on a whole second of its wall time, one clock
/// wake and render, one window paint, nothing of the app or its panes.
/// The control: any other timer in the same span (a 300 ms notify) is a
/// wake this check tells apart, off the second and not the clock's.
#[gpui_kit::test]
fn nothing_but_the_clock_wakes_a_window_at_rest(cx: &mut TestAppContext) {
    let (w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    let mut wakes = 0;
    while wakes < 60 {
        let (dt, at, d) = next_wake(cx, &view, &clock).expect("the clock's timer, at least");
        assert!(at.ms == 0 && d[4] == 1, "wake {wakes} ({dt:?} on, at {at:?}) is not the clock's: {d:?}");
        assert_eq!([d[0], d[1], d[3], d[5], d[6]], [1, 0, 0, 1, 1], "wake {wakes}: a clock-only frame: {d:?}");
        assert!(dt <= Duration::from_secs(1), "wake {wakes}: {dt:?} apart");
        wakes += 1;
    }
    // The control: another timer's wake is told apart.
    view.update(cx, |_, cx| {
        let timer = cx.background_executor().timer(Duration::from_millis(300));
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    });
    cx.run_until_parked();
    let (dt, at, d) = next_wake(cx, &view, &clock).expect("the control's timer");
    assert_eq!((dt, at.ms, d[4]), (Duration::from_millis(300), 300, 0), "the control's wake: not the clock's");
    assert_eq!((d[1], d[6]), (1, 0), "the control drew the app: a draw not the clock's");
}

/// Settings › Look › Clock: off, HH:MM, HH:MM:SS, HH:MM:SS unless chosen
/// (its default said so). A pick applies at once to every window's clock
/// and top bar, and saves `"clock"` with the app's writer; the next launch
/// reads it. HH:MM:SS picked is set, the same as the default (its meta
/// says so). Its ↺ unsets it: HH:MM:SS again, now and at the next launch.
#[gpui_kit::test]
fn the_clock_row_picks_saves_and_resets(cx: &mut TestAppContext) {
    let pg = page(cx, "clock-row", NARROW);
    let w = pg.w;
    let (w2, _view2, _events2) = open_at(cx, (1000., 700.), crate::theme::Panels::default().text_size);
    let (c1, c2) = (clock_of(cx, w), clock_of(cx, w2));
    let relaunch = |pg: &super::settings_continuity_tests::Page| {
        crate::theme::load_str(&pg.home.0, crate::clock::SETTING).as_deref().and_then(Mode::parse).unwrap_or_default()
    };
    find(cx, w, "clock");
    assert!(drawn(cx, w, "row app-clock"), "found by its name");
    assert!(drawn(cx, w, "choice clock = HH:MM:SS"), "its value: the default");
    assert!(drawn(cx, w, "default clock = default HH:MM:SS"), "its default, said");
    for m in Mode::ALL {
        assert!(drawn(cx, w, &format!("choice clock {}", m.key())), "{m:?}: a segment");
    }
    click(cx, w, "choice clock HH:MM");
    assert_eq!(cx.update(|cx| crate::clock_view::mode(cx)), Mode::Minutes, "applied");
    settle(cx, w2, 8);
    assert_eq!((text(cx, &c1).len(), text(cx, &c2).len()), (5, 5), "every window's clock: HH:MM");
    saved(cx, &pg);
    assert!(drawn(cx, w, "choice clock = HH:MM") && drawn(cx, w, "changed clock"), "shown, changed");
    assert!(drawn(cx, w, "default clock = default HH:MM:SS"), "not the default: its default said");
    assert_eq!(crate::theme::load_value(&pg.home.0, crate::clock::SETTING), Some(serde_json::json!("HH:MM")), "saved by its word");
    assert_eq!(relaunch(&pg), Mode::Minutes, "read back");
    click(cx, w, "choice clock off");
    saved(cx, &pg);
    assert_eq!(relaunch(&pg), Mode::Off);
    settle(cx, w2, 8);
    assert!(!c1.read_with(cx, |c, _| c.ticking()) && !c2.read_with(cx, |c, _| c.ticking()), "off: no window's clock ticks");
    assert!(bounds(cx, w2, "top-clock").is_none(), "off: the other window's bar has none");
    click(cx, w, "choice clock HH:MM:SS");
    saved(cx, &pg);
    assert_eq!(
        crate::theme::load_value(&pg.home.0, crate::clock::SETTING),
        Some(serde_json::json!("HH:MM:SS")),
        "set to the default's value"
    );
    assert!(drawn(cx, w, "changed clock") && drawn(cx, w, "default clock = set · same as the default"), "set: the same as the default");
    click(cx, w, "reset clock");
    saved(cx, &pg);
    assert_eq!(crate::theme::load_value(&pg.home.0, crate::clock::SETTING), None, "the ↺ unset it: no key");
    assert_eq!((cx.update(|cx| crate::clock_view::mode(cx)), relaunch(&pg)), (Mode::Seconds, Mode::Seconds), "HH:MM:SS again");
    settle(cx, w2, 8);
    assert!(c2.read_with(cx, |c, _| c.ticking()) && text(cx, &c2).len() == 8, "the other window's clock: HH:MM:SS, ticking");
    assert!(drawn(cx, w, "choice clock = HH:MM:SS") && !drawn(cx, w, "changed clock"), "unset: not changed");
}

/// The test's wall time is pinned and read in UTC: the clock's start.
#[test]
fn the_tests_clock_starts_at_17_43_07() {
    let w = crate::clock_view::wall_at(crate::accounts_model::Zone::Fixed(0), TEST_EPOCH_MS);
    assert_eq!((w.h, w.m, w.s, w.ms), (17, 43, 7, 250));
}
