//! The instants a frame is drawn at, and the test's clocks that move them
//! (#130, #134).

use std::time::{Duration, Instant};

use gpui_kit::{Entity, TestAppContext};

use crate::app::AppView;
use crate::motion::{GLOW, Level, Motion, Wake};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// #134: an App wake that fired a hair early (a coarse OS timer; in a
/// test, the executor's clock ahead of the motion clock) draws its frame
/// at its due, ahead of the clock. A frame after it that something else
/// woke (the layer's next beat, an event) before the clock caught up never
/// draws an earlier instant, so nothing it steps goes back: the Settings
/// glow that reached 0 at its due was painted at ⅓ again in the next frame,
/// 0.26 ms before it (CI's `[1, ⅔, ⅓, 0, ⅓, 0]`).
#[test]
fn a_frame_never_draws_an_instant_before_the_last_ones() {
    let t0 = Instant::now();
    let m = Motion::new(t0);
    let clock = t0 + ms(1000);
    m.pin_clock();
    m.set_clock(clock);
    let due = clock + Duration::from_micros(262);
    // The glow's last step is due then: from that instant on, 0.
    let since = due - GLOW;
    let frame = |woke: Option<(Instant, Wake)>| {
        m.set_woke(woke);
        let at = m.app_tick();
        m.begin_frame(Level::Full, false, at);
        (at, m.afterglow(Some(since)))
    };
    assert_eq!(frame(Some((due, Wake::App))), (due, 0.), "the app's wake, fired early: its due, the glow out");
    assert_eq!(frame(Some((clock + ms(31), Wake::Beat))), (due, 0.), "the layer's wake next, the clock behind: not before the last frame");
    assert_eq!(frame(None), (due, 0.), "an event's frame: nor this");
    m.set_clock(clock + ms(20));
    assert_eq!(frame(None), (clock + ms(20), 0.), "the clock past it: the clock");
}

/// The beat layer's paints since `layer_log` was set: how many, and those
/// that came before the tick they paint (the clock short of it), each one's
/// tick and how far short.
fn painted_early(cx: &mut TestAppContext, view: &Entity<AppView>) -> (usize, Vec<(u32, Duration)>) {
    view.read_with(cx, |v, _| {
        let (epoch, log) = (v.fx.grid_epoch(), v.fx.layer_log.borrow());
        let log = log.as_deref().unwrap_or_default();
        let early = log
            .iter()
            .filter_map(|p| {
                let due = epoch + crate::spinner::TICK * p.tick;
                (p.at < due).then(|| (p.tick, due - p.at))
            })
            .collect();
        (log.len(), early)
    })
}

/// #130 (#52's, in the steps it left): a step walked by
/// [`crate::test_kit::clocks_to`] (`ui_tests`' `beat`) moves the test's
/// two clocks on together, so a timer fires when it is due, never before:
/// the beat layer paints each tick with the clock at it. With the motion
/// clock set to the step's end before the executor walked there (`beat`, a
/// millisecond at a time), a timer that fired on the way armed the next
/// against the end, and that one fired early by what was left of the step:
/// the layer painted a tick ahead of the clock and armed the next more than
/// a tick past it (#130's `the next pose: 31.47 ms`). Stepped so (as `wait`
/// still steps), 19 of 36 paints here came early (`3721e47`).
#[gpui_kit::test]
fn a_walked_step_fires_each_timer_when_it_is_due(cx: &mut TestAppContext) {
    let (w, view, _events) = super::open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    super::motion_level(cx, &view, Level::Full);
    // Opened with `wait` (its step still the old one): the timer it armed
    // last fires early in the first step (CI: tick 33, 10.9 ms before it).
    // A walked beat first, and every timer after it is armed in walked steps.
    let at = view.read_with(cx, |v, _| v.fx.clock() + crate::motion::BEAT);
    crate::test_kit::clocks_to(cx, &view, at);
    super::settle(cx, w, 8);
    view.read_with(cx, |v, _| *v.fx.layer_log.borrow_mut() = Some(Vec::new()));
    for _ in 0..50 {
        let at = view.read_with(cx, |v, _| v.fx.clock() + ms(20));
        crate::test_kit::clocks_to(cx, &view, at);
        super::settle(cx, w, 8);
    }
    let (n, early) = painted_early(cx, &view);
    assert!(n >= 24, "the demo's sessions run: the layer beats ({n} paints)");
    assert!(early.is_empty(), "{} of {n} paints before their tick: {early:?}", early.len());
}

/// [`crate::test_kit::clocks_to`] runs what is ready before it looks for
/// the next timer: a timer armed by a task spawned just before the step
/// fires in the step, when it is due. Looking first, the walk went on to
/// the next timer (the step's end, or a beat) before the task had armed
/// it: it fired late, or after the step (CI on `a666279`, with `wait`
/// walked: `json_types_survive`'s settings save not written).
#[gpui_kit::test]
fn a_timer_a_task_arms_just_before_the_step_fires_in_it(cx: &mut TestAppContext) {
    let (_w, view, _events) = super::open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    let fired = std::rc::Rc::new(std::cell::Cell::new(None));
    let f = fired.clone();
    let t0 = cx.executor().now();
    view.update(cx, |_, cx| {
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(ms(100)).await;
            f.set(Some(cx.background_executor().now()));
        })
        .detach();
    });
    let at = view.read_with(cx, |v, _| v.fx.clock() + ms(200));
    crate::test_kit::clocks_to(cx, &view, at);
    assert_eq!(fired.get(), Some(t0 + ms(100)), "the task's 100 ms timer fired 100 ms into the step");
}
