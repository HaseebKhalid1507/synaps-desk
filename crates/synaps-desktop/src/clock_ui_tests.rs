//! The top bar's clock (BRIEF-clock): where it is and what it reads, its
//! three modes and their timers, the window hidden and the bar too narrow,
//! Settings' Clock row, and the at-rest carve-out: at rest the clock's
//! one timer, once a second on the second, is the only thing that wakes
//! the window, and its frame draws the clock alone: told apart timer by
//! timer, a live timer by the task it wakes, so another at the clock's
//! own deadline is not the clock's.
//!
//! The clock reads a pinned wall time in tests ([`TEST_EPOCH_MS`],
//! 17:43:07.250 UTC when the window opens) that moves with the executor's
//! clock, the one its timer runs on.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, Pixels, TestAppContext, VisualTestContext, WindowVisibility, px, size};

use super::settings_continuity_tests::{NARROW, click, drawn, find, page, saved};
use super::{motion_level, open_at, settle, wait};
use crate::app::AppView;
use crate::clock::Mode;
use crate::clock_view::{Clock, Setting, TEST_EPOCH_MS};

pub(crate) fn clock_of(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<Clock> {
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

/// The clock's pinned time now, epoch ms.
fn epoch(cx: &mut TestAppContext, clock: &Entity<Clock>) -> u64 {
    cx.update(|cx| {
        let (ms, at) = clock.read(cx).source.pinned.expect("a test's pinned time");
        ms + (cx.background_executor().now() - at).as_millis() as u64
    })
}

/// The executor's clock on `ms` (what is due on the way runs).
fn on(cx: &mut TestAppContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

/// The executor's clock on to the clock's pinned time `ms`, epoch ms.
fn to(cx: &mut TestAppContext, clock: &Entity<Clock>, ms: u64) {
    let now = epoch(cx, clock);
    on(cx, ms - now);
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

/// One wake of the window: how far the executor went to it, the clock's
/// wall time there, what drew ([`meters`]), the live timers that fired
/// there, and whether it was the clock's own timer's deadline.
#[derive(Debug)]
struct Wake {
    dt: Duration,
    at: crate::clock::Wall,
    d: [u64; 7],
    fired: usize,
    clocks: bool,
}

/// The tasks queued to run, foreground and background.
fn queued(cx: &TestAppContext) -> usize {
    let (fg, bg) = cx.dispatcher.scheduler().pending_task_counts();
    fg + bg
}

/// The executor on to its next timer (the motion clock with it, as the
/// kit's helpers move it), what that ran, run. The timers fired are
/// counted by what they wake: the scheduler's first step there drains
/// every timer due and runs nothing, and each live one has queued the task
/// that awaits it (GPUI's timer is a task of its own). A dropped timer,
/// still in the test scheduler's queue until its time, wakes nothing.
fn next_wake(cx: &mut TestAppContext, view: &Entity<AppView>, clock: &Entity<Clock>) -> Option<Wake> {
    cx.run_until_parked();
    let m0 = meters(cx, view, clock);
    let due = clock.read_with(cx, |c, _| c.due);
    let (t0, c0) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    if !cx.dispatcher.advance_clock_to_next_timer() {
        return None;
    }
    let now = cx.executor().now();
    view.read_with(cx, |v, _| v.fx.set_clock(c0 + (now - t0)));
    let q0 = queued(cx);
    assert!(cx.dispatcher.tick(false), "the timers due, drained");
    let fired = queued(cx) - q0;
    cx.run_until_parked();
    Some(Wake { dt: now - t0, at: wall(cx, clock), d: delta(m0, meters(cx, view, clock)), fired, clocks: due == Some(now) })
}

/// The at-rest gate on one wake: one live timer fired, at its deadline
/// the clock's own, and woke the clock; on a whole second, a second at
/// most from the last; its frame the clock's alone (one window paint, the
/// clock's render, nothing of the app or its panes). Else what is not.
fn the_clocks_alone(w: &Wake) -> Result<(), String> {
    if w.fired != 1 {
        return Err(format!("{} live timers fired: {w:?}", w.fired));
    }
    if !w.clocks || w.d[4] != 1 || w.at.ms != 0 || w.dt > Duration::from_secs(1) {
        return Err(format!("not the clock's timer: {w:?}"));
    }
    if [w.d[0], w.d[1], w.d[3], w.d[5], w.d[6]] != [1, 0, 0, 1, 1] {
        return Err(format!("not a clock-only frame: {w:?}"));
    }
    Ok(())
}

/// A timer not the clock's, in the app's view: due `after` from now, then
/// `n - 1` more a second apart; each counts in `hits` and, `notify`,
/// notifies the app.
fn foreign(cx: &mut TestAppContext, view: &Entity<AppView>, after: Duration, n: usize, notify: bool) -> Rc<Cell<usize>> {
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    view.update(cx, |_, cx| {
        cx.spawn(async move |this, cx| {
            for i in 0..n {
                let d = if i == 0 { after } else { Duration::from_secs(1) };
                cx.background_executor().timer(d).await;
                h.set(h.get() + 1);
                if notify {
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    });
    cx.run_until_parked();
    hits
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
        let w = next_wake(cx, &view, &clock).expect("a timer");
        assert_eq!(w.at.ms, 0, "tick {i}: on a whole second ({w:?})");
        assert_eq!(w.dt, Duration::from_millis(if i == 0 { 1 } else { 1000 }), "tick {i}: {w:?}");
        assert_eq!((w.fired, w.clocks, w.d[4]), (1, true, 1), "tick {i}: the clock's wake");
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
    // fires nothing, runs nothing.
    let dead = next_wake(cx, &view, &clock).expect("the dropped timer's place");
    assert!(dead.dt < Duration::from_secs(1) && !dead.clocks, "the dropped second's: {dead:?}");
    assert_eq!((dead.fired, dead.d, text(cx, &clock).as_str()), (0, [0; 7], "17:43"), "no wake in the minute");
    for i in 0..3 {
        let w = next_wake(cx, &view, &clock).expect("a timer");
        assert_eq!((w.at.s, w.at.ms), (0, 0), "wake {i}: on a whole minute ({w:?})");
        assert!(i == 0 || w.dt == Duration::from_secs(60), "wake {i}: a minute on: {w:?}");
        assert_eq!((w.fired, w.clocks, w.d[4], w.d[1]), (1, true, 1, 0), "wake {i}: the clock's, no app frame");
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
    let on = next_wake(cx, &view, &clock).expect("a timer");
    assert_eq!((on.at.ms, on.fired, on.d[4]), (0, 1, 1), "on the second again");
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
        let d = next_wake(cx, &view, &clock).expect("a timer").d;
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

/// Hidden (as GPUI reports it: minimised; wholly covered where the
/// platform says so), the window's clock has no timer and nothing of it
/// wakes the window; shown again, it reads the time at once (ten seconds
/// on) and ticks on the second again.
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
    let w = next_wake(cx, &view, &clock).expect("a timer");
    assert_eq!((w.at.ms, w.fired, w.d[4]), (0, 1, 1), "on the second");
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
/// wake is the clock's own timer, alone ([`the_clocks_alone`]): one live
/// timer fired, at the clock's deadline, a whole second; one clock wake
/// and render, one window paint, nothing of the app or its panes.
///
/// The controls, each a timer not the clock's, told apart (Shady #177
/// P2-2): one due at the clock's own deadline that only counts (its wake
/// draws what the clock's alone would: one frame, the clock's), the same
/// again each second for three, one there that notifies the app, and one
/// 300 ms on.
#[gpui_kit::test]
fn nothing_but_the_clock_wakes_a_window_at_rest(cx: &mut TestAppContext) {
    let (w, view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    for i in 0..60 {
        let w = next_wake(cx, &view, &clock).expect("the clock's timer, at least");
        assert_eq!(the_clocks_alone(&w), Ok(()), "wake {i}");
    }
    let to_due = |cx: &mut TestAppContext| clock.read_with(cx, |c, _| c.due).expect("its timer") - cx.executor().now();
    // At the clock's deadline, a timer that only counts.
    let after = to_due(cx);
    let hits = foreign(cx, &view, after, 1, false);
    let w = next_wake(cx, &view, &clock).expect("the clock's deadline");
    assert_eq!((w.dt, hits.get(), w.clocks), (after, 1, true), "the control fired at the clock's deadline: {w:?}");
    assert_eq!([w.d[0], w.d[1], w.d[3], w.d[4], w.d[5], w.d[6]], [1, 0, 0, 1, 1, 1], "what drew is the clock's frame alone");
    assert!(the_clocks_alone(&w).is_err_and(|e| e.starts_with("2 live timers")), "told apart: {w:?}");
    assert_eq!(the_clocks_alone(&next_wake(cx, &view, &clock).expect("the clock's")), Ok(()), "then the clock's alone");
    // The same, each second, three times.
    let after = to_due(cx);
    let hits = foreign(cx, &view, after, 3, false);
    for i in 0..3 {
        let w = next_wake(cx, &view, &clock).expect("the clock's deadline");
        assert_eq!(hits.get(), i + 1, "{w:?}");
        assert!(the_clocks_alone(&w).is_err_and(|e| e.starts_with("2 live timers")), "second {i}, told apart: {w:?}");
    }
    assert_eq!(the_clocks_alone(&next_wake(cx, &view, &clock).expect("the clock's")), Ok(()), "then the clock's alone");
    // At the clock's deadline, a timer that notifies the app.
    let after = to_due(cx);
    let hits = foreign(cx, &view, after, 1, true);
    let w = next_wake(cx, &view, &clock).expect("the clock's deadline");
    assert_eq!((hits.get(), w.d[1]), (1, 1), "the app drawn: {w:?}");
    assert!(the_clocks_alone(&w).is_err(), "told apart: {w:?}");
    // 300 ms on: not the clock's deadline, nor its wake.
    let hits = foreign(cx, &view, Duration::from_millis(300), 1, true);
    let w = next_wake(cx, &view, &clock).expect("the control's timer");
    assert_eq!((w.dt, w.at.ms, w.fired, w.clocks, w.d[4], hits.get()), (Duration::from_millis(300), 300, 1, false, 0, 1), "{w:?}");
    assert!(the_clocks_alone(&w).is_err_and(|e| e.starts_with("not the clock's")), "told apart: {w:?}");
}

/// One reading of the time for both what the clock shows and when it
/// next looks (Shady #177 P2-1). Two readings could fall either side of a
/// boundary: the text from the first, and from the second (on the
/// boundary: its unit shown already, as it reads) a whole unit's wait, so
/// a minute or a second missed. The test executor's time never moves
/// between two readings, so here they are scripted to: one a millisecond
/// short of a boundary, the next on it. Every way the clock reads and
/// arms: a tick (its timer a millisecond early), the window shown again,
/// the bar's place back in sight, HH:MM picked; each reads the new unit
/// just past the boundary, not a unit later.
#[gpui_kit::test]
fn one_reading_for_the_text_and_the_wait(cx: &mut TestAppContext) {
    let (w, _view, _events) = at_rest(cx, NARROW);
    let clock = clock_of(cx, w);
    let script = |cx: &mut TestAppContext, b: u64| clock.update(cx, |c, _| c.script.extend([b - 1, b]));
    // Each way: what it read just past the boundary, if not its new unit.
    let misses = std::cell::RefCell::new(Vec::new());
    let past = |cx: &mut TestAppContext, what: &str| {
        on(cx, 2);
        let (now, mode) = (wall(cx, &clock), cx.update(|cx| crate::clock_view::mode(cx)));
        if Some(text(cx, &clock)) != crate::clock::text(mode, now) {
            misses.borrow_mut().push(format!("{what}: {} at {now:?}", text(cx, &clock)));
        }
        assert!(clock.read_with(cx, |c, _| c.script.is_empty() && c.ticking()), "{what}: the readings read, ticking");
    };
    // A tick on the second that reads a millisecond short of it.
    let due = clock.read_with(cx, |c, _| c.due).expect("its timer") - cx.executor().now();
    let b = epoch(cx, &clock) + due.as_millis() as u64;
    script(cx, b);
    on(cx, due.as_millis() as u64);
    past(cx, "a tick");
    // Hidden, then shown again a millisecond short of a second.
    VisualTestContext::from_window(w, cx).simulate_visibility_change(WindowVisibility::Hidden);
    cx.run_until_parked();
    let b = (epoch(cx, &clock) / 1000 + 3) * 1000;
    to(cx, &clock, b - 1);
    script(cx, b);
    VisualTestContext::from_window(w, cx).simulate_visibility_change(WindowVisibility::Visible);
    cx.run_until_parked();
    past(cx, "shown again");
    // Too narrow, then wide again a millisecond short of a second.
    VisualTestContext::from_window(w, cx).simulate_resize(size(px(480.), px(900.)));
    settle(cx, w, 8);
    assert!(!clock.read_with(cx, |c, _| c.ticking()), "dropped");
    let b = (epoch(cx, &clock) / 1000 + 3) * 1000;
    to(cx, &clock, b - 1);
    script(cx, b);
    VisualTestContext::from_window(w, cx).simulate_resize(size(px(1440.), px(900.)));
    settle(cx, w, 8);
    past(cx, "back in sight");
    // HH:MM picked a millisecond short of a minute.
    let b = (epoch(cx, &clock) / 60_000 + 1) * 60_000;
    to(cx, &clock, b - 1);
    script(cx, b);
    set_mode(cx, Mode::Minutes);
    past(cx, "HH:MM picked");
    assert!(misses.borrow().is_empty(), "a unit missed: {:?}", misses.borrow());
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
