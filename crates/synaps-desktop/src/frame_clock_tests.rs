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

/// #130, #134 (#52's, in the steps it left): `wait` (the kit's, `ui_tests`'
/// byte for byte) moves the test's two clocks on together, so a timer fires
/// when it is due, never before: the beat layer paints each tick with the
/// clock at it. With the motion clock set to the step's end before the
/// executor walked there, a timer that fired on the way armed the next
/// against the end, and that one fired early by what was left of the step:
/// the layer painted a tick ahead of the clock and armed the next more than
/// a tick past it (#130's `the next pose: 31.47 ms`), and an App wake drew
/// its frame ahead of the clock (#134).
#[gpui_kit::test]
fn wait_fires_each_timer_when_it_is_due(cx: &mut TestAppContext) {
    let (w, view, _events) = super::open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    super::motion_level(cx, &view, Level::Full);
    view.read_with(cx, |v, _| *v.fx.layer_log.borrow_mut() = Some(Vec::new()));
    for _ in 0..50 {
        super::wait(cx, w, &view, 20);
    }
    let (n, early) = painted_early(cx, &view);
    assert!(n >= 24, "the demo's sessions run: the layer beats ({n} paints)");
    assert!(early.is_empty(), "{} of {n} paints before their tick: {early:?}", early.len());
}

/// [`crate::test_kit::clocks_to`] runs what is ready before it looks for
/// the next timer: a timer armed by a task spawned just before the step
/// (a settings save's delay, after `save_app`) fires in the step. Looking
/// first, the walk jumped to the step's end past a timer not yet armed.
#[gpui_kit::test]
fn a_timer_a_task_arms_just_before_the_step_fires_in_it(cx: &mut TestAppContext) {
    let (w, view, _events) = super::open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    let fired = std::rc::Rc::new(std::cell::Cell::new(false));
    let f = fired.clone();
    view.update(cx, |_, cx| {
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(ms(100)).await;
            f.set(true);
        })
        .detach();
    });
    super::wait(cx, w, &view, 200);
    assert!(fired.get(), "the task's 100 ms timer fired in a 200 ms step");
}

/// #130, #134: no test steps its clocks by setting the motion clock to the
/// step's end and then advancing the executor's to it (each step walks the
/// executor's timers with the motion clock at each:
/// [`crate::test_kit::clocks_to`]). A line setting the motion clock right
/// before one advancing the executor's is that step.
#[test]
fn no_step_sets_the_motion_clock_before_the_executor_walks_there() {
    let (set, advance) = (concat!(".set_", "clock("), concat!(".advance_", "clock("));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut n, mut found) = (0, Vec::new());
    for f in std::fs::read_dir(&dir).expect("src").flatten() {
        let path = f.path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("a source file");
        n += 1;
        let lines: Vec<&str> = src.lines().collect();
        for (i, pair) in lines.windows(2).enumerate() {
            if pair[0].contains(set) && pair[1].contains(advance) {
                found.push(format!("{}:{}", path.file_name().unwrap_or_default().to_string_lossy(), i + 1));
            }
        }
    }
    assert!(n > 20, "every source file read ({n})");
    assert!(found.is_empty(), "the motion clock set to a step's end before the executor walks there: {found:#?}");
}
