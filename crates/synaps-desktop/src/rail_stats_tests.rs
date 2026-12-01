//! The LIVE section in the window ([`crate::rail_stats`]): drawn apart
//! from the app (its tick draws no app frame and builds no transcript
//! row), on its tick and its changes only (a stream's deltas never draw
//! it), with no timer at rest; its numbers as the pace and the daemon say
//! them (the live estimate, corrected by `Usage`; the first token's time;
//! the turn's tokens); its fold and its breakdown, the panel's place for
//! it kept to its height. And the bench: its renders and the CPU while a
//! session streams (`live_section_bench`, ignored: run it by name).

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    TestAppContext, VisualTestContext,
};
use serde_json::{Value, json};

use super::answer_tests::{has, heard};
use super::settings_continuity_tests::NARROW;
use super::{motion_level, open_at, settle, wait};
use crate::app::AppView;
use crate::motion::Level;

fn started() -> Value {
    json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user", "user_text": "go"})
}

fn text(n: usize) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": "w".repeat(n)}})
}

fn usage(out: u64) -> Value {
    json!({"ev": "stream", "event": {"kind": "session", "session": "usage", "input_tokens": 1200, "output_tokens": out,
        "cache_read_input_tokens": 90_000, "cache_creation_input_tokens": 2_100}})
}

fn idle() -> Value {
    json!({"ev": "idle"})
}

/// The demo's window at `level`, quiet: the window's root has the keys
/// (no caret blinks), the motion as asked.
fn quiet(cx: &mut TestAppContext, level: Level) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, NARROW, crate::theme::Panels::default().text_size);
    cx.update_window(w, |_, window, cx| {
        window.activate_window();
        view.update(cx, |v, cx| window.focus(&v.focus, cx));
    })
    .expect("the window");
    motion_level(cx, &view, level);
    settle(cx, w, 8);
    // The focus move's own frames, and the launch's.
    for _ in 0..4 {
        wait(cx, w, &view, 500);
    }
    (w, view)
}

/// App frames, transcript rows built, window paints, and the section's
/// renders and ticks so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Meters {
    frames: u64,
    rows: u64,
    paints: u64,
    renders: u64,
    ticks: u64,
}

fn meters(cx: &mut TestAppContext, view: &Entity<AppView>) -> Meters {
    view.read_with(cx, |v, cx| {
        let s = v.rail_stats.as_ref().expect("the section's view").read(cx);
        Meters {
            frames: v.fx.frames(),
            rows: crate::app::ROWS_BUILT.with(|n| n.get()),
            paints: v.fx.window_paints.get(),
            renders: s.renders,
            ticks: s.ticks,
        }
    })
}

fn since(a: Meters, b: Meters) -> Meters {
    Meters {
        frames: b.frames - a.frames,
        rows: b.rows - a.rows,
        paints: b.paints - a.paints,
        renders: b.renders - a.renders,
        ticks: b.ticks - a.ticks,
    }
}

fn ticking(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).ticking())
}

fn bounds(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) -> Option<Bounds<Pixels>> {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string()))
}

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let position = bounds(cx, w, sel).unwrap_or_else(|| panic!("{sel} painted")).center();
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_event(MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::default() });
    vcx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    vcx.simulate_event(MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::default(), click_count: 1 });
    vcx.run_until_parked();
    settle(cx, w, 8);
}

/// A stream's deltas, half a second apart for 3 s, and its tail: app
/// frames, transcript rows built, the section's renders and ticks; and
/// the same, summed over the steps between deltas that drew no app frame.
fn stream(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (Meters, Meters) {
    let m = meters(cx, view);
    let mut quiet = Meters { frames: 0, rows: 0, paints: 0, renders: 0, ticks: 0 };
    let mut step = |cx: &mut TestAppContext| {
        let s = meters(cx, view);
        wait(cx, w, view, 125);
        let d = since(s, meters(cx, view));
        if d.frames == 0 {
            quiet = Meters { rows: quiet.rows + d.rows, renders: quiet.renders + d.renders, ticks: quiet.ticks + d.ticks, ..quiet };
        }
    };
    for _ in 0..6 {
        heard(cx, w, view, vec![text(40)]);
        for _ in 0..4 {
            step(cx);
        }
    }
    for _ in 0..16 {
        step(cx);
    }
    (since(m, meters(cx, view)), quiet)
}

/// A turn starts: waiting for its first token draws nothing. It streams:
/// the section ticks at 4 Hz on its own, and its ticks draw no app frame
/// and build no transcript row: the same stream with the right panel
/// folded (no section, no tick) draws the same app frames and rows (the
/// app's cached frame is replayed under the section). The stream stops:
/// under a second on, the tick ends, and nothing draws or waits at rest.
#[gpui_kit::test]
fn the_sections_tick_draws_no_app_frame_and_no_transcript_row(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let m0 = meters(cx, &view);
    wait(cx, w, &view, 2000);
    assert_eq!(since(m0, meters(cx, &view)), Meters { frames: 0, rows: 0, paints: 0, renders: 0, ticks: 0 }, "quiet to start");
    assert!(!ticking(cx, &view), "no timer at rest");
    heard(cx, w, &view, vec![started()]);
    let m = meters(cx, &view);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
    }
    assert!(!ticking(cx, &view), "a turn waiting for its first token: still");
    let d = since(m, meters(cx, &view));
    assert_eq!((d.renders, d.ticks, d.paints), (0, 0, 0), "2 s of waiting draws nothing: {d:?}");
    let (open, between) = stream(cx, w, &view);
    assert!(open.ticks >= 10 && open.renders >= 10, "streaming: the section ticks and draws: {open:?}");
    assert!(between.ticks >= 8 && between.renders >= 8, "most ticks are between the app's frames: {between:?}");
    assert_eq!(between.rows, 0, "a tick builds no transcript row: {between:?}");
    assert!(open.renders <= open.ticks + 6, "on its ticks and its call's start: {open:?}");
    assert!(open.frames > 0 && open.rows > 0, "the stream drew the transcript (the control): {open:?}");
    assert!(!ticking(cx, &view), "the stream stopped: no timer");
    let m2 = meters(cx, &view);
    for _ in 0..40 {
        wait(cx, w, &view, 250);
    }
    assert_eq!(since(m2, meters(cx, &view)), Meters { frames: 0, rows: 0, paints: 0, renders: 0, ticks: 0 }, "10 s at rest: nothing");
    // The control: the panel folded, the same stream.
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    for _ in 0..8 {
        wait(cx, w, &view, 250);
    }
    let (folded, _) = stream(cx, w, &view);
    assert_eq!((folded.ticks, folded.renders), (0, 0), "no section: no tick: {folded:?}");
    assert_eq!(open.frames, folded.frames, "its ticks drew no app frame: {open:?} {folded:?}");
}

/// The right panel folded: the section is nowhere, so a stream neither
/// ticks nor draws it; unfolded, it ticks again.
#[gpui_kit::test]
fn a_folded_panel_ticks_nothing(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    for _ in 0..4 {
        wait(cx, w, &view, 500);
    }
    assert!(bounds(cx, w, "right-live").is_none(), "folded: not drawn");
    heard(cx, w, &view, vec![started()]);
    let m0 = meters(cx, &view);
    for _ in 0..20 {
        heard(cx, w, &view, vec![text(40)]);
        wait(cx, w, &view, 100);
    }
    let d = since(m0, meters(cx, &view));
    assert_eq!((d.renders, d.ticks), (0, 0), "2 s of stream, folded: {d:?}");
    assert!(!ticking(cx, &view));
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    heard(cx, w, &view, vec![text(40)]);
    assert!(ticking(cx, &view), "unfolded: it ticks");
}

/// 200 deltas over four seconds (#118's stream gate, at every level): the
/// app draws the stream, the section only its ticks and its changes,
/// never a delta; the Settings pane's gate holds beside it.
fn a_stream_draws_the_section_on_its_tick(cx: &mut TestAppContext, level: Level) {
    let (w, view) = quiet(cx, level);
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 200);
    let m0 = meters(cx, &view);
    for _ in 0..200 {
        heard(cx, w, &view, vec![text(12)]);
        wait(cx, w, &view, 20);
    }
    let d = since(m0, meters(cx, &view));
    assert!(d.frames >= 100, "{level:?}: the stream drew the app: {d:?}");
    assert!(d.renders <= 4 * 4 + 3, "{level:?}: 4 s of stream, at most 4 Hz and its first token: {d:?}");
    assert!(d.renders >= 4 * 4 - 3, "{level:?}: and on its tick: {d:?}");
}

#[gpui_kit::test]
fn a_stream_draws_the_section_on_its_tick_full(cx: &mut TestAppContext) {
    a_stream_draws_the_section_on_its_tick(cx, Level::Full);
}

#[gpui_kit::test]
fn a_stream_draws_the_section_on_its_tick_reduced(cx: &mut TestAppContext) {
    a_stream_draws_the_section_on_its_tick(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_stream_draws_the_section_on_its_tick_off(cx: &mut TestAppContext) {
    a_stream_draws_the_section_on_its_tick(cx, Level::Off);
}

/// The first token 1.2 s after the turn's start; the call streams for
/// 2 s and says 500 output tokens: 250 a second, the real rate, in the
/// frame its `Usage` lands (no roll toward it, at any level). The turn's
/// tokens are its `Usage`'s; at its end it is the last turn, its average
/// the same.
fn usage_corrects_the_rate(cx: &mut TestAppContext, level: Level) {
    let (w, view) = quiet(cx, level);
    heard(cx, w, &view, vec![started()]);
    assert!(has(cx, w, "live-state waiting".into()), "{level:?}: waiting for the first token");
    wait(cx, w, &view, 1200);
    heard(cx, w, &view, vec![text(400)]);
    assert!(has(cx, w, "live-ttft 1.20 s".into()), "{level:?}: its time to first token");
    assert!(has(cx, w, "live-state streaming".into()));
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    // While it streams: the estimate, said so.
    let est = view.read_with(cx, |v, _| {
        let s = &v.model.lives[v.panes.cur.live].stats;
        crate::rail_stats::Shown::of(s, v.fx.clock(), false)
    });
    assert!(est.speed_est && est.speed_note == "≈ live", "{level:?}: {est:?}");
    heard(cx, w, &view, vec![usage(500)]);
    assert!(has(cx, w, "live-speed 250.0".into()), "{level:?}: the real rate, at once");
    assert!(has(cx, w, "live-turn-out 500".into()) && has(cx, w, "live-turn-cache 90.0k".into()) && has(cx, w, "live-turn-in 1.2k".into()));
    assert!(has(cx, w, "live-calls 1".into()));
    heard(cx, w, &view, vec![idle()]);
    assert!(has(cx, w, "live-avg 250.0 tok/s".into()), "{level:?}: the last turn's average");
    assert!(has(cx, w, "live-state idle".into()));
    wait(cx, w, &view, 250);
    assert!(!ticking(cx, &view), "{level:?}: at rest, no timer");
}

#[gpui_kit::test]
fn usage_corrects_the_rate_full(cx: &mut TestAppContext) {
    usage_corrects_the_rate(cx, Level::Full);
}

#[gpui_kit::test]
fn usage_corrects_the_rate_off(cx: &mut TestAppContext) {
    usage_corrects_the_rate(cx, Level::Off);
}

/// The panel keeps the section's place at its height; the section fills
/// it, open, folded, and with its breakdown open.
#[gpui_kit::test]
fn the_place_is_the_sections_height(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let same = |cx: &mut TestAppContext| {
        let slot = bounds(cx, w, "right-live-slot").expect("the panel keeps its place");
        let live = bounds(cx, w, "right-live").expect("the section is drawn");
        assert_eq!(slot, live, "drawn where its place is, as tall");
        view.read_with(cx, |v, _| assert_eq!(v.stats_slot.bounds(), Some(slot)));
        f32::from(slot.size.height)
    };
    let open = same(cx);
    click(cx, w, "live-head");
    assert!(has(cx, w, "live-state idle".into()));
    let folded = same(cx);
    assert!(folded < open / 3., "folded: its head and one line ({folded} of {open})");
    let summary =
        view.read_with(cx, |v, _| crate::rail_stats::Shown::of(&v.model.lives[v.panes.cur.live].stats, v.fx.clock(), false).summary);
    assert!(has(cx, w, format!("live-summary {summary}")), "the one line: {summary}");
    click(cx, w, "live-head");
    assert_eq!(same(cx), open);
    click(cx, w, "live-parts-toggle");
    let parts = same(cx);
    assert!(parts > open, "the breakdown opened under the context: {parts} > {open}");
}

/// The breakdown: each part `≈`, its rows adding up to the last call's
/// prompt (the demo's `Usage`), what the estimates don't cover one row,
/// the biggest tool results under theirs.
#[gpui_kit::test]
fn the_breakdown_adds_up_to_the_real_total(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    click(cx, w, "live-parts-toggle");
    let b = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    let total = b.total.expect("the demo's attach said a call's prompt");
    assert_eq!(b.rows.iter().map(|r| r.tokens).sum::<u64>(), total);
    assert!(b.rows.iter().any(|r| r.part == crate::contents::Part::ToolResults), "{b:?}");
    for r in &b.rows {
        let name = r.part.name(b.system_known);
        let sel = format!("live-part {name} {} {:.1}%", crate::stats::compact(r.tokens), r.share * 100.);
        assert!(has(cx, w, sel.clone()), "{sel}");
    }
    for t in &b.top {
        assert!(has(cx, w, format!("live-top {} {}", t.label, crate::stats::compact(t.tokens))), "{t:?}");
    }
    // Made once: a frame that draws it again reads the same.
    let again = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert!(std::sync::Arc::ptr_eq(&b, &again), "not made again while nothing it is made of changed");
}

/// A stream's deltas never make the breakdown again: only the history and
/// the last call's prompt do.
#[gpui_kit::test]
fn the_breakdown_is_not_made_per_delta(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    click(cx, w, "live-parts-toggle");
    let b0 = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    heard(cx, w, &view, vec![started()]);
    for _ in 0..20 {
        heard(cx, w, &view, vec![text(40)]);
        wait(cx, w, &view, 50);
    }
    let b1 = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert!(std::sync::Arc::ptr_eq(&b0, &b1), "20 deltas: the same breakdown");
    heard(cx, w, &view, vec![usage(300)]);
    let b2 = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert!(!std::sync::Arc::ptr_eq(&b1, &b2), "a call's prompt: made again");
    assert_eq!(b2.total, Some(1200 + 90_000 + 2_100));
}

/// The bench: a session streams 50 deltas a second for 10 s at Full, the
/// section open, then folded, then the panel's place gone (the control);
/// then 10 s at rest. Each: the section's renders and their time, app
/// frames, window paints and the process's CPU. Run by name:
/// `cargo test -p synaps-desktop live_section_bench -- --ignored --nocapture`.
#[gpui_kit::test]
#[ignore]
fn live_section_bench(cx: &mut TestAppContext) {
    fn cpu_ns() -> u64 {
        let Ok(tasks) = std::fs::read_dir("/proc/self/task") else { return 0 };
        tasks
            .flatten()
            .filter_map(|t| std::fs::read_to_string(t.path().join("schedstat")).ok())
            .filter_map(|s| s.split_whitespace().next()?.parse::<u64>().ok())
            .sum()
    }
    let (w, view) = quiet(cx, Level::Full);
    let ns = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).render_ns);
    let run = |cx: &mut TestAppContext, name: &str, stream: bool| {
        if stream {
            heard(cx, w, &view, vec![started()]);
        }
        let (m0, n0, c0, t0) = (meters(cx, &view), ns(cx), cpu_ns(), std::time::Instant::now());
        for i in 0..500 {
            if stream {
                heard(cx, w, &view, vec![text(16)]);
            }
            wait(cx, w, &view, 20);
            if stream && i % 50 == 49 {
                heard(cx, w, &view, vec![usage(200)]);
            }
        }
        let d = since(m0, meters(cx, &view));
        let (n, c, wall) = (ns(cx) - n0, cpu_ns() - c0, t0.elapsed());
        if stream {
            heard(cx, w, &view, vec![idle()]);
        }
        println!(
            "BENCH live {name}: 10 s simulated; section renders {} ({:.1}/s), ticks {}, render time {:.3} ms total ({:.1} µs each); app frames {}; window paints {}; transcript rows built {}; CPU {:.0} ms (wall {:.0} ms)",
            d.renders,
            d.renders as f64 / 10.,
            d.ticks,
            n as f64 / 1e6,
            if d.renders > 0 { n as f64 / 1e3 / d.renders as f64 } else { 0. },
            d.frames,
            d.paints,
            d.rows,
            c as f64 / 1e6,
            wall.as_secs_f64() * 1e3,
        );
    };
    run(cx, "open, streaming", true);
    click(cx, w, "live-head");
    run(cx, "folded, streaming", true);
    click(cx, w, "live-head");
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    for _ in 0..4 {
        wait(cx, w, &view, 500);
    }
    run(cx, "panel folded (control), streaming", true);
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    for _ in 0..8 {
        wait(cx, w, &view, 500);
    }
    run(cx, "open, at rest", false);
}
