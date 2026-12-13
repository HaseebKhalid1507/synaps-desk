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
    PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext, point, px,
};
use serde_json::{Value, json};

use super::answer_tests::{attachment, has, heard};
use super::settings_continuity_tests::{NARROW, input, mouse};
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

/// A model response starts (the Anthropic and OpenAI transports send it).
fn response_start() -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})
}

/// A tool's result: the call before it ended.
fn tool_result() -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": "t1", "result": "ok"}})
}

/// The demo's window at `level`, quiet: the window's root has the keys
/// (no caret blinks), the motion as asked.
fn quiet(cx: &mut TestAppContext, level: Level) -> (AnyWindowHandle, Entity<AppView>) {
    quiet_at(cx, NARROW, level)
}

/// [`quiet`], `size` px.
fn quiet_at(cx: &mut TestAppContext, size: (f32, f32), level: Level) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, size, crate::theme::Panels::default().text_size);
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
/// renders and ticks so far; the top bar clock's draws alone (its second:
/// BRIEF-clock) apart from the window's paints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Meters {
    frames: u64,
    rows: u64,
    paints: u64,
    renders: u64,
    ticks: u64,
    clock: u64,
}

/// `s` seconds at rest: nothing but the clock's draw, once a second.
fn at_rest(s: u64) -> Meters {
    Meters { frames: 0, rows: 0, paints: 0, renders: 0, ticks: 0, clock: s }
}

fn meters(cx: &mut TestAppContext, view: &Entity<AppView>) -> Meters {
    view.read_with(cx, |v, cx| {
        let s = v.rail_stats.as_ref().expect("the section's view").read(cx);
        Meters {
            frames: v.fx.frames(),
            rows: crate::app::ROWS_BUILT.with(|n| n.get()),
            paints: v.fx.window_paints.get() - v.fx.clock_alone.get(),
            renders: s.renders,
            ticks: s.ticks,
            clock: v.fx.clock_alone.get(),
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
        clock: b.clock - a.clock,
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
    let mut quiet = at_rest(0);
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
    assert_eq!(since(m0, meters(cx, &view)), at_rest(2), "quiet to start");
    assert!(!ticking(cx, &view), "no timer at rest");
    heard(cx, w, &view, vec![started()]);
    let m = meters(cx, &view);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
    }
    assert!(!ticking(cx, &view), "a turn waiting for its first token: still");
    let d = since(m, meters(cx, &view));
    assert_eq!((d.renders, d.ticks, d.paints, d.clock), (0, 0, 0, 2), "2 s of waiting draws nothing but the clock: {d:?}");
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
    assert_eq!(since(m2, meters(cx, &view)), at_rest(10), "10 s at rest: nothing but the clock");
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
/// frame its end is confirmed (its `Usage`, then its tool: no roll toward
/// it, at any level). The turn's tokens are its `Usage`'s; at its end it
/// is the last turn, its average the same.
fn usage_corrects_the_rate(cx: &mut TestAppContext, level: Level) {
    let (w, view) = quiet(cx, level);
    heard(cx, w, &view, vec![started()]);
    assert!(has(cx, w, "live-state waiting".into()), "{level:?}: waiting for the first token");
    wait(cx, w, &view, 1200);
    heard(cx, w, &view, vec![response_start(), text(400)]);
    assert!(has(cx, w, "live-ttft 1.20 s".into()), "{level:?}: its time to first token");
    assert!(has(cx, w, "live-state streaming".into()));
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    // While it streams: the estimate, said so.
    let est = view.read_with(cx, |v, _| {
        let s = &v.model.lives[v.panes.cur.live].stats;
        crate::rail_stats::Shown::of(s, crate::rail_stats::seen_at(s, v), false)
    });
    assert!(est.speed_est && est.speed_note == "≈ live", "{level:?}: {est:?}");
    heard(cx, w, &view, vec![usage(500), tool_result()]);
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
    assert!(!view.read_with(cx, |v, _| v.stats_ui.open), "folded by its head");
    let folded = same(cx);
    assert!(folded < open - 200., "NOW folded: its title, its number in it ({folded} of {open})");
    let summary =
        view.read_with(cx, |v, _| {
            let s = &v.model.lives[v.panes.cur.live].stats;
            crate::rail_stats::Shown::of(s, crate::rail_stats::seen_at(s, v), false)
        }.summary);
    assert!(has(cx, w, format!("live-summary {summary}")), "the one line: {summary}");
    click(cx, w, "context-head");
    assert!(!view.read_with(cx, |v, _| v.stats_ui.ctx), "CONTEXT folded by its head");
    let both = same(cx);
    assert!(both < folded && has(cx, w, "context-head".into()), "CONTEXT folded: its title and its share ({both})");
    click(cx, w, "context-head");
    click(cx, w, "live-head");
    assert_eq!(same(cx), open);
    click(cx, w, "live-parts-toggle");
    let parts = same(cx);
    assert!(parts > open, "the breakdown opened under the context: {parts} > {open}");
}

/// The breakdown: each part `≈`, its rows adding up to the last measured
/// prompt (a live call's own `Usage`, confirmed by the next response's
/// start or the turn's end), what the estimates don't cover one row, the
/// biggest tool results under theirs.
#[gpui_kit::test]
fn the_breakdown_adds_up_to_the_real_total(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    click(cx, w, "live-parts-toggle");
    let b = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert_eq!((b.total, b.unpaired), (Some(2_100 + 86_000 + 4_100), None), "the demo's call after its attach");
    assert!(has(cx, w, "live-note ≈ text ÷ 4 · last measured 92.2k".into()));
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    wait(cx, w, &view, 600);
    heard(cx, w, &view, vec![text(400), usage(300), idle()]);
    let b = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    let total = b.total.expect("a live call measured its prompt");
    assert_eq!(total, 1200 + 90_000 + 2_100);
    assert!(has(cx, w, "live-note ≈ text ÷ 4 · last measured 93.3k".into()));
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
    heard(cx, w, &view, vec![started(), response_start()]);
    for _ in 0..20 {
        heard(cx, w, &view, vec![text(40)]);
        wait(cx, w, &view, 50);
    }
    let b1 = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert!(std::sync::Arc::ptr_eq(&b0, &b1), "20 deltas: the same breakdown");
    heard(cx, w, &view, vec![usage(300)]);
    let held = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert!(std::sync::Arc::ptr_eq(&b1, &held), "a Usage held: not yet the call's");
    heard(cx, w, &view, vec![tool_result()]);
    let b2 = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown());
    assert!(!std::sync::Arc::ptr_eq(&b1, &b2), "a call's prompt: made again");
    assert_eq!(b2.total, Some(1200 + 90_000 + 2_100));
}

/// Shady #129 R3-B: a prompt nobody measured reads the same in the
/// panel's one CONTEXT, which never says no call was seen: after a
/// reconnect whose replay has no call (the control), and after a call
/// seen whole but ambiguous (two `Usage` before its end).
#[gpui_kit::test]
fn an_unmeasured_context_says_so(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    assert!(has(cx, w, "context-count 92.2k".into()) && has(cx, w, "context-of of 200k tokens".into()), "the demo's call measured it");
    assert!(has(cx, w, "context-meter 46".into()), "46 cells lit");
    reattached(cx, w, &view);
    let unmeasured = |cx: &mut TestAppContext, what: &str| {
        for sel in ["context-count not measured", "context-of of 200k tokens", "context-pct —", "context-meter 0"] {
            assert!(has(cx, w, sel.into()), "{what}: {sel}");
        }
    };
    unmeasured(cx, "a reconnect, no call in its replay");
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    wait(cx, w, &view, 600);
    heard(cx, w, &view, vec![text(400), usage(300), usage(20), idle()]);
    assert!(has(cx, w, "live-calls 1".into()), "the call was seen");
    unmeasured(cx, "a call seen, ambiguous");
}

// ── Shady #129 round 2: the panel's scrollbar, sight, isolation ────────

/// The right panel's view in the window, and how far it is scrolled.
fn panel(cx: &mut TestAppContext, view: &Entity<AppView>) -> (Bounds<Pixels>, f32) {
    view.read_with(cx, |v, _| (v.bars.right.scroll.bounds(), -f32::from(v.bars.right.scroll.offset().y)))
}

/// Where the panel laid LIVE out (in sight or not).
fn live_at(cx: &mut TestAppContext, view: &Entity<AppView>) -> Bounds<Pixels> {
    view.read_with(cx, |v, _| v.stats_slot.bounds()).expect("LIVE laid out")
}

/// The wheel at `at`, `dy` px down.
fn wheel(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>, dy: f32) {
    mouse(cx, w, at, false);
    let ev = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    input(cx, w, PlatformInput::Scroll(ev));
    settle(cx, w, 8);
}

/// The left button down or up at `at` (`shift` held).
fn button(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>, down: bool, shift: bool) {
    let modifiers = Modifiers { shift, ..Modifiers::default() };
    let ev = if down {
        PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false })
    } else {
        PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 })
    };
    input(cx, w, ev);
    settle(cx, w, 8);
}

/// The panel's thumb as last painted (`None`: its bar hidden).
#[cfg(unix)]
fn thumb(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Option<Bounds<Pixels>> {
    view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    view.read_with(cx, |v, _| v.bars.right.bar.thumbs().last().and_then(|t| t.2))
        .map(|[x, y, w, h]| Bounds::new(point(px(x), px(y)), gpui_kit::size(px(w), px(h))))
}

/// The panel's scrollbar beside LIVE (part of it in the panel's view): the
/// pointer over LIVE shows the bar (its pane is hovered through LIVE); the
/// wheel over LIVE scrolls the panel; the thumb pressed where it lies
/// beside LIVE drags it; the track beside LIVE pages, and Shift+click
/// goes straight there; LIVE's own head still folds it.
#[cfg(unix)]
fn the_bar_works_beside_live(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, when: &str) {
    let (vp, _) = panel(cx, view);
    let live = live_at(cx, view);
    let (top, bottom) = (live.top().max(vp.top()), live.bottom().min(vp.bottom()));
    assert!(bottom - top > px(160.), "{when}: LIVE in the panel's view: {live:?} in {vp:?}");
    let over = point(live.center().x, top + px(70.));
    // The pointer away and the last scroll's linger over: the bar hidden.
    mouse(cx, w, point(px(4.), px(4.)), false);
    wait(cx, w, view, 1500);
    assert!(thumb(cx, w, view).is_none(), "{when}: the bar hidden, the pointer away");
    mouse(cx, w, over, false);
    let t = thumb(cx, w, view).unwrap_or_else(|| panic!("{when}: the pointer over LIVE shows the panel's bar"));
    let (_, y0) = panel(cx, view);
    wheel(cx, w, over, 30.);
    let (_, y1) = panel(cx, view);
    assert!((y1 - y0 - 30.).abs() < 0.5, "{when}: the wheel over LIVE scrolls the panel ({y0} → {y1})");
    // The thumb pressed beside LIVE, dragged down 40 px: the panel follows.
    let t = thumb(cx, w, view).unwrap_or(t);
    let y = t.center().y.clamp(top + px(8.), bottom - px(8.));
    assert!(y > t.top() + px(2.) && y < t.bottom() - px(2.), "{when}: the thumb {t:?} beside LIVE ({top:?}..{bottom:?})");
    let at = point(t.center().x, y);
    button(cx, w, at, true, false);
    mouse(cx, w, point(at.x, y + px(20.)), true);
    mouse(cx, w, point(at.x, y + px(40.)), true);
    button(cx, w, point(at.x, y + px(40.)), false, false);
    let (_, y2) = panel(cx, view);
    assert!(y2 > y1 + 20., "{when}: the thumb dragged beside LIVE ({y1} → {y2})");
    // The track beside LIVE, off the thumb: a click pages toward it;
    // Shift+click goes straight there.
    let track = |cx: &mut TestAppContext| -> (Bounds<Pixels>, Pixels) {
        let t = thumb(cx, w, view).expect("the bar shows");
        let below = (t.bottom() + px(24.) < bottom - px(8.)).then(|| t.bottom() + px(24.));
        let above = (t.top() - px(24.) > top + px(8.)).then(|| t.top() - px(24.));
        let y = below.or(above).unwrap_or_else(|| panic!("{when}: track beside LIVE off the thumb {t:?} ({top:?}..{bottom:?})"));
        (t, y)
    };
    let (t, y) = track(cx);
    let at = point(t.center().x, y);
    button(cx, w, at, true, false);
    button(cx, w, at, false, false);
    let (_, y3) = panel(cx, view);
    assert!((y3 - y2).abs() > 20. && (y3 > y2) == (y > t.center().y), "{when}: the track paged toward the click ({y2} → {y3})");
    let (t, y) = track(cx);
    let at = point(t.center().x, y);
    button(cx, w, at, true, true);
    button(cx, w, at, false, true);
    let (_, y4) = panel(cx, view);
    let t2 = thumb(cx, w, view).expect("the bar shows");
    assert!((y4 - y3).abs() > 10. && (y4 > y3) == (y > t.center().y), "{when}: Shift+click moved the panel toward it ({y3} → {y4})");
    let max = view.read_with(cx, |v, _| f32::from(v.bars.right.scroll.max_offset().y));
    assert!((t2.center().y - y).abs() < px(2.) || y4 < 0.5 || y4 > max - 0.5, "{when}: Shift+click: the thumb there ({t2:?}, {y:?})");
    // LIVE's head (the panel back at its top) still acts.
    wheel(cx, w, over, -100_000.);
    let open = view.read_with(cx, |v, _| v.stats_ui.open);
    click(cx, w, "live-head");
    assert_eq!(view.read_with(cx, |v, _| v.stats_ui.open), !open, "{when}: LIVE's head folds it");
    click(cx, w, "live-head");
    mouse(cx, w, point(px(4.), px(4.)), false);
}

/// [`the_bar_works_beside_live`] in a `width` px window (its panel as wide
/// as that makes it), LIVE's breakdown open: scrolled so LIVE's head is
/// clipped; after the panel folds and comes back; after the window shrinks.
#[cfg(unix)]
fn the_panels_bar_beside_live(cx: &mut TestAppContext, width: f32) {
    let (w, view) = quiet_at(cx, (width, 700.), Level::Off);
    click(cx, w, "live-parts-toggle");
    let into = |cx: &mut TestAppContext| {
        let (vp, _) = panel(cx, &view);
        let live = live_at(cx, &view);
        wheel(cx, w, vp.center(), f32::from(live.top() - vp.top()) + 40.);
    };
    into(cx);
    the_bar_works_beside_live(cx, w, &view, "LIVE's head clipped");
    for _ in 0..2 {
        view.update(cx, |v, cx| v.toggle_panel(false, cx));
        for _ in 0..4 {
            wait(cx, w, &view, 250);
        }
    }
    into(cx);
    the_bar_works_beside_live(cx, w, &view, "the panel folded and back");
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(width), px(640.)));
    settle(cx, w, 8);
    wait(cx, w, &view, 500);
    into(cx);
    the_bar_works_beside_live(cx, w, &view, "the window shorter");
}

#[cfg(unix)]
#[gpui_kit::test]
fn the_panels_bar_beside_live_narrow(cx: &mut TestAppContext) {
    the_panels_bar_beside_live(cx, 1440.);
}

#[cfg(unix)]
#[gpui_kit::test]
fn the_panels_bar_beside_live_wide(cx: &mut TestAppContext) {
    the_panels_bar_beside_live(cx, 2560.);
}

/// A call streams with LIVE out of the panel's view: after the first
/// tick's allowance, it neither ticks nor draws, and has no timer.
fn out_of_sight(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, when: &str) {
    heard(cx, w, view, vec![text(40)]);
    wait(cx, w, view, 300);
    let m = meters(cx, view);
    for _ in 0..20 {
        heard(cx, w, view, vec![text(40)]);
        wait(cx, w, view, 100);
    }
    let d = since(m, meters(cx, view));
    assert_eq!((d.renders, d.ticks), (0, 0), "{when}: out of sight, 2 s of stream: {d:?}");
    assert!(!ticking(cx, view), "{when}: no timer");
    assert!(d.frames > 0, "{when}: the stream drew the app (the control): {d:?}");
}

/// NOW laid out but out of the panel's view (Shady #129 R5): above it (a
/// short window, the panel at its end), above it with the breakdown open,
/// and after the window grows and shrinks again, a streaming call neither
/// ticks nor draws it. Back in sight with no new delta (the panel
/// scrolled), it ticks from that frame. (NOW leads the panel: it is in
/// sight at the panel's top.)
#[gpui_kit::test]
fn live_out_of_sight_ticks_nothing(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1440., 360.), Level::Off);
    let sight = |cx: &mut TestAppContext| (live_at(cx, &view), panel(cx, &view).0);
    heard(cx, w, &view, vec![started()]);
    let (live, vp) = sight(cx);
    assert!(live.top() < vp.bottom() && live.bottom() > vp.top(), "NOW leads the panel: in sight: {live:?} {vp:?}");
    wheel(cx, w, vp.center(), 100_000.);
    let (live, vp) = sight(cx);
    assert!(live.bottom() <= vp.top(), "above the panel's view: {live:?} {vp:?}");
    out_of_sight(cx, w, &view, "above");
    // In sight again between deltas: no delta since, it ticks.
    heard(cx, w, &view, vec![text(40)]);
    wheel(cx, w, vp.center(), -100_000.);
    let (live, vp) = sight(cx);
    assert!(live.top() < vp.bottom() && live.bottom() > vp.top(), "in sight: {live:?} {vp:?}");
    assert!(ticking(cx, &view), "back in sight: its tick runs, no delta since");
    let m = meters(cx, &view);
    wait(cx, w, &view, 260);
    let d = since(m, meters(cx, &view));
    assert!(d.ticks >= 1 && d.renders >= 1, "and draws: {d:?}");
    click(cx, w, "live-parts-toggle");
    wheel(cx, w, vp.center(), 100_000.);
    let (live, vp) = sight(cx);
    assert!(live.bottom() <= vp.top(), "above the panel's view: {live:?} {vp:?}");
    out_of_sight(cx, w, &view, "above, its breakdown open");
    // The window tall: in sight; short again, the panel at its end: out.
    heard(cx, w, &view, vec![text(40)]);
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1440.), px(2400.)));
    settle(cx, w, 8);
    assert!(ticking(cx, &view), "the window tall: in sight, it ticks");
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1440.), px(360.)));
    settle(cx, w, 8);
    let mid = panel(cx, &view).0.center();
    wheel(cx, w, mid, 100_000.);
    let (live, vp) = sight(cx);
    assert!(live.bottom() <= vp.top(), "above again: {live:?} {vp:?}");
    out_of_sight(cx, w, &view, "resized");
}

/// One delta, then one tick with nothing else moving: the section draws
/// (its tick, its render) and the app does not (no frame, no transcript
/// row), unconditionally, at `level`. (At Full the app's own stream motion
/// draws frames while text streams, so nothing is still there.)
fn a_tick_alone(cx: &mut TestAppContext, level: Level) {
    let (w, view) = quiet(cx, level);
    heard(cx, w, &view, vec![started()]);
    for _ in 0..12 {
        heard(cx, w, &view, vec![text(40)]);
        wait(cx, w, &view, 100);
    }
    for k in 0..3 {
        // A delta, and its own frames (its text's fade, at Full) over.
        heard(cx, w, &view, vec![text(40)]);
        wait(cx, w, &view, 500);
        let m = meters(cx, &view);
        wait(cx, w, &view, 250);
        let d = since(m, meters(cx, &view));
        assert!(d.ticks >= 1 && d.renders >= 1, "{level:?} #{k}: a tick drew the section: {d:?}");
        assert_eq!((d.frames, d.rows), (0, 0), "{level:?} #{k}: a tick alone: no app frame, no transcript row: {d:?}");
    }
}

#[gpui_kit::test]
fn a_tick_alone_reduced(cx: &mut TestAppContext) {
    a_tick_alone(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_tick_alone_off(cx: &mut TestAppContext) {
    a_tick_alone(cx, Level::Off);
}

/// The clock to the section's next tick and, before anything runs, a
/// delta: one frame has both.
fn coalesced(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, ev: Value) {
    let d = crate::rail_stats::TICK;
    view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + d));
    cx.executor().advance_clock(d);
    let (seq, sid) = attachment(cx, view);
    let e = synaps_client::protocol::decode_event(&ev).expect("an event");
    view.update(cx, |v, cx| v.apply_batch(vec![synaps_client::Event::session(seq, sid, 0, e, std::sync::Arc::new(ev))], cx));
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// The same stream from the same snapshot in two windows alike but for
/// LIVE, in the panel's view (it ticks) or not (it doesn't), each delta in
/// a tick's frame, at `level`: the app draws the same frames and builds
/// the same transcript rows. A tick adds no app work, on a frame of its own
/// or on a delta's.
fn matched_streams_draw_the_same_app(cx: &mut TestAppContext, level: Level) {
    let run = |cx: &mut TestAppContext, in_sight: bool| -> Meters {
        let (w, view) = quiet_at(cx, (1440., 360.), level);
        let (vp, _) = panel(cx, &view);
        let live = live_at(cx, &view);
        wheel(cx, w, vp.center(), if in_sight { f32::from(live.top() - vp.top()) + 40. } else { 100_000. });
        let (live, vp) = (live_at(cx, &view), panel(cx, &view).0);
        let seen = live.top() < vp.bottom() && live.bottom() > vp.top();
        assert_eq!(seen, in_sight, "{level:?}: LIVE {live:?} in the panel's view {vp:?}");
        mouse(cx, w, point(px(4.), px(4.)), false);
        for _ in 0..4 {
            wait(cx, w, &view, 500);
        }
        heard(cx, w, &view, vec![started()]);
        let m = meters(cx, &view);
        for _ in 0..24 {
            coalesced(cx, w, &view, text(40));
        }
        for _ in 0..8 {
            wait(cx, w, &view, 250);
        }
        let d = since(m, meters(cx, &view));
        cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
        cx.run_until_parked();
        d
    };
    // A first window's run warms what every window shares (text layout,
    // the font cache): discarded.
    let _ = run(cx, false);
    let a = run(cx, true);
    let b = run(cx, false);
    eprintln!("MATCHED {level:?} in {a:?} out {b:?}");
    assert!(a.ticks >= 20 && a.renders >= 20, "{level:?}: in sight: it ticked with the deltas: {a:?}");
    assert_eq!((b.ticks, b.renders), (0, 0), "{level:?}: out of sight: it didn't: {b:?}");
    assert_eq!((a.frames, a.rows), (b.frames, b.rows), "{level:?}: the same app frames and rows: {a:?} {b:?}");
}

// Not at Full: the app's own stream motion there is paced partly by the
// wall clock, so two windows' frame counts differ by a few under load
// (CI: 445 against 446), LIVE or not. The tick's path is the same at
// every level.
#[gpui_kit::test]
fn matched_streams_draw_the_same_app_reduced(cx: &mut TestAppContext) {
    matched_streams_draw_the_same_app(cx, Level::Reduced);
}

#[gpui_kit::test]
fn matched_streams_draw_the_same_app_off(cx: &mut TestAppContext) {
    matched_streams_draw_the_same_app(cx, Level::Off);
}

// ── Shady #129 round 7: what each figure counts, on screen ─────────────

/// The right panel at its narrowest: each caption `sels` holds inside the
/// panel's padding (cut short, its label whole).
fn captions_fit_narrow(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, sels: &[&str]) {
    view.update(cx, |v, cx| {
        v.panels.right_width = Some(crate::theme::RIGHT_WIDTHS.0);
        cx.notify();
    });
    settle(cx, w, 8);
    let (at, _) = panel(cx, view);
    assert!((f32::from(at.size.width) - f32::from(crate::theme::RIGHT_WIDTHS.0)).abs() < 2., "the panel at its narrowest: {at:?}");
    for sel in sels {
        let b = bounds(cx, w, sel).unwrap_or_else(|| panic!("{sel} drawn"));
        let pad = crate::rail_stats::statement::pad(f32::from(at.size.width));
        assert!(f32::from(b.right()) <= f32::from(at.right()) - pad + 0.5, "{sel}: {b:?} in {at:?}");
    }
}

/// `text`, as drawn where `sel` says it: the element `{sel} {text}` is as
/// wide as the words shaped in the mono face at `size` (the words, whole,
/// not a label on a box), inside the panel's padding.
fn says(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, sel: &str, text: &str, size: f32) {
    let b = bounds(cx, w, &format!("{sel} {text}")).unwrap_or_else(|| panic!("{sel} {text}: drawn"));
    let shaped = cx
        .update_window(w, |_, window, _| {
            let run = gpui_kit::TextRun {
                len: text.len(),
                font: gpui_kit::font(crate::fonts::MONO),
                color: gpui_kit::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(window.text_system().shape_line(text.to_string().into(), px(size), &[run], None).width)
        })
        .expect("the window");
    assert!((f32::from(b.size.width) - shaped).abs() < 1., "{sel} {text}: {b:?} holds the words ({shaped} px)");
    let (at, _) = panel(cx, view);
    let pad = crate::rail_stats::statement::pad(f32::from(at.size.width));
    let (l, r) = (f32::from(at.left()) + pad - 0.5, f32::from(at.right()) - pad + 0.5);
    assert!(f32::from(b.left()) >= l && f32::from(b.right()) <= r, "{sel} {text}: {b:?} inside {l}..{r}");
}

const META: f32 = crate::fonts::size::META;

/// The panel keeps the section's place at its height: the height its
/// lines need at the clock as it stands, not only the drawn box's (which
/// the place sizes, so the two are equal however wrong).
fn place(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    let slot = bounds(cx, w, "right-live-slot").expect("the panel keeps its place");
    let live = bounds(cx, w, "right-live").expect("the section is drawn");
    assert_eq!(slot, live, "drawn where its place is, as tall");
    view.read_with(cx, |v, _| assert_eq!(v.stats_slot.bounds(), Some(slot)));
    let h = need(cx, view);
    assert!((f32::from(slot.size.height) - h).abs() < 0.5, "the place {slot:?} is as tall as its lines need now ({h} px)");
}

/// The height the section's lines need now: its plan as the view draws
/// it, from the store and the clock as they stand (whose numbers, faded,
/// and the width as the app's last frame laid it out).
fn need(cx: &mut TestAppContext, view: &Entity<AppView>) -> f32 {
    use crate::rail_stats::{Fit, Shown, height, now_w, plan};
    view.read_with(cx, |v, _| {
        let (live, faded, width) = v.stats_slot.of().expect("laid out");
        let s = &v.model.lives[live].stats;
        let parts = (v.stats_ui.ctx && v.stats_ui.parts).then(|| s.breakdown());
        let fit = Fit::of(&Shown::of(s, crate::rail_stats::seen_at(s, v), faded), width, now_w(v));
        height(&plan(v.stats_ui, parts.as_deref(), width, fit))
    })
}

/// Folded NOW's one line as the store and the clock say it now, its note
/// `note`, drawn beside the title or `below` it; the place as tall as the
/// lines need; the context's toggle (`last`: the last row, the breakdown
/// closed) and the padding under it inside the place.
fn folded_now(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, note: &str, below: bool, last: bool) {
    let text = view.read_with(cx, |v, _| {
        let (live, faded, _) = v.stats_slot.of().expect("laid out");
        let s = &v.model.lives[live].stats;
        crate::rail_stats::Shown::of(s, crate::rail_stats::seen_at(s, v), faded).summary
    });
    assert!(text.ends_with(note), "{text}: whose, {note}");
    says(cx, w, view, "live-summary", &text, META);
    let (head, line) = (bounds(cx, w, "live-head").unwrap(), bounds(cx, w, &format!("live-summary {text}")).unwrap());
    assert_eq!(line.top() >= head.bottom(), below, "{text}: under the title {below}: {line:?} {head:?}");
    let (slot, h) = (bounds(cx, w, "right-live-slot").expect("its place"), need(cx, view));
    assert!((f32::from(slot.size.height) - h).abs() < 0.5, "{text}: the place {slot:?}, its lines {h} px now");
    place(cx, w, view);
    if last {
        let (slot, row) = (bounds(cx, w, "right-live-slot").unwrap(), bounds(cx, w, "live-parts-toggle").expect("the toggle"));
        let pad = crate::rail_stats::PAD_B;
        assert!(
            f32::from(row.bottom()) + pad <= f32::from(slot.bottom()) + 0.5,
            "{text}: the last row {row:?} and its {pad} px inside {slot:?}"
        );
    }
}

/// A stream gone still on its own clock (Shady R2-P2-1): no event, click
/// or resize, only time. Folded at 240 px before any call is timed, a
/// new call's first half second reads as its needle (no rate yet: `no call
/// timed yet` under the title, Shady #145 R2 P2-1); its rate reads `live`
/// beside its title; 750 ms after its last delta it reads `no call timed
/// yet`, too wide there: under it, a line more. The
/// panel's place grows with it in one app frame, its last row and padding
/// inside. Resumed, the place follows it back; the breakdown open, the
/// same; after an unbounded stream, the same with `no call boundaries`.
/// (A delta's own app frames come within 500 ms of it: the frames are
/// counted from 700 ms on, the stream still live, to 1200.)
#[gpui_kit::test]
fn a_stream_gone_still_resizes_its_place(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1600., 2600.), Level::Off);
    reattached(cx, w, &view);
    at_width(cx, w, &view, 240.);
    click(cx, w, "live-head");
    folded_now(cx, w, &view, "no call timed yet", true, true);
    for (round, unbounded) in [(0, false), (1, false), (2, true)] {
        if round == 2 {
            // An unbounded turn ends: no call boundaries, said so.
            heard(cx, w, &view, vec![idle(), started(), text(400)]);
            for _ in 0..3 {
                wait(cx, w, &view, 250);
                heard(cx, w, &view, vec![text(400)]);
            }
            heard(cx, w, &view, vec![idle()]);
            folded_now(cx, w, &view, "no call boundaries", true, true);
            heard(cx, w, &view, vec![started()]);
        }
        let last = round != 1;
        let whose = if unbounded { "stream" } else { "live" };
        let gone = if unbounded { "no call boundaries" } else { "no call timed yet" };
        let first = if round == 0 { vec![started(), response_start(), text(400)] } else { vec![text(400)] };
        heard(cx, w, &view, first);
        wait(cx, w, &view, 300);
        // A new call's first half second (rounds 0 and 2): no rate yet,
        // as its needle; the same call going on (round 1): its rate.
        if round == 1 {
            folded_now(cx, w, &view, whose, false, last);
        } else {
            folded_now(cx, w, &view, gone, true, last);
        }
        heard(cx, w, &view, vec![text(400)]);
        wait(cx, w, &view, 300);
        folded_now(cx, w, &view, whose, false, last);
        wait(cx, w, &view, 400);
        folded_now(cx, w, &view, whose, false, last);
        assert!(ticking(cx, &view), "#{round}: 700 ms on, it streams");
        let m = meters(cx, &view);
        wait(cx, w, &view, 250);
        wait(cx, w, &view, 250);
        let d = since(m, meters(cx, &view));
        assert!(!ticking(cx, &view), "#{round}: the stream still: no tick");
        folded_now(cx, w, &view, gone, true, last);
        assert_eq!(d.frames, 1, "#{round}: one app frame for the line it took: {d:?}");
        if round < 2 {
            // Round 1 with the breakdown open (its note the last row).
            click(cx, w, "live-parts-toggle");
            place(cx, w, &view);
        }
    }
}

/// The tick's height check and the paint after it read one instant
/// (Shady R3-P2-1): the clock crosses the stale cutoff at `at`, a point of
/// a tick past its height check (before its paint; before its timer's
/// decision), or of an app frame past its instant (before its layout: the
/// app told of something else). Folded at 240 px before any call is
/// timed, a call streams to its first rate (its first half second reads
/// `no call timed yet`, as its needle: Shady #145 R2 P2-1); its next tick
/// (or the app's frame) sees it live, then the clock is 760 ms past its
/// last delta. No draw's lines are taller than the app's place for them,
/// the first after the crossing included; by the next tick the summary
/// says the stream still, on its own line, the place as tall, and the
/// tick ends.
fn crossing(cx: &mut TestAppContext, at: crate::rail_stats::Step) {
    let (w, view) = quiet_at(cx, (1600., 2600.), Level::Off);
    reattached(cx, w, &view);
    at_width(cx, w, &view, 240.);
    click(cx, w, "live-head");
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    folded_now(cx, w, &view, "no call timed yet", true, true);
    for _ in 0..2 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    let last = view.read_with(cx, |v, _| v.fx.clock());
    // A tick after its last delta drew its rate.
    wait(cx, w, &view, 250);
    folded_now(cx, w, &view, "live", false, true);
    let armed = std::rc::Rc::new(std::cell::Cell::new(true));
    view.update(cx, |v, cx| {
        let (fx, armed) = (v.fx.clone(), armed.clone());
        v.rail_stats.as_ref().expect("the section's view").update(cx, |s, _| {
            s.misfits.clear();
            s.step = Some(std::rc::Rc::new(move |step| {
                if step == at && armed.replace(false) {
                    fx.set_clock(last + crate::pace::STALE + std::time::Duration::from_millis(10));
                }
            }));
        });
    });
    let misfits = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).misfits.clone());
    let m = meters(cx, &view);
    if at == crate::rail_stats::Step::Seen {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
        assert!(!armed.get(), "{at:?}: the app's frame crossed the cutoff");
        assert_eq!(misfits(cx), vec![], "{at:?}: the app's frame past the cutoff: its lines (theirs, the place's)");
        place(cx, w, &view);
    }
    wait(cx, w, &view, 250);
    assert!(!armed.get(), "{at:?}: a tick crossed the cutoff");
    assert!(since(m, meters(cx, &view)).renders >= 1, "{at:?}: the tick drew");
    assert_eq!(misfits(cx), vec![], "{at:?}: the first draw past the cutoff: its lines (theirs, the place's)");
    place(cx, w, &view);
    wait(cx, w, &view, 250);
    folded_now(cx, w, &view, "no call timed yet", true, true);
    assert!(!ticking(cx, &view), "{at:?}: the stream still: no tick");
    wait(cx, w, &view, 1000);
    folded_now(cx, w, &view, "no call timed yet", true, true);
    assert_eq!(misfits(cx), vec![], "{at:?}: no draw's lines outgrew the place");
}

/// [`crossing`] between a tick and its paint.
#[gpui_kit::test]
fn the_clock_crossing_between_a_tick_and_its_paint_fits(cx: &mut TestAppContext) {
    crossing(cx, crate::rail_stats::Step::Ticked);
}

/// [`crossing`] between a tick's height check and its timer's decision.
#[gpui_kit::test]
fn the_clock_crossing_inside_a_tick_fits(cx: &mut TestAppContext) {
    crossing(cx, crate::rail_stats::Step::Fitted);
}

/// [`crossing`] between an app frame's instant and its layout.
#[gpui_kit::test]
fn the_clock_crossing_inside_an_app_frame_fits(cx: &mut TestAppContext) {
    crossing(cx, crate::rail_stats::Step::Seen);
}

/// A stream gone still while the panel was folded (no tick: nowhere to
/// draw): unfolded, its first frame says the stream still, on its own
/// line, the place as tall; and no tick, nothing moving.
#[gpui_kit::test]
fn a_stream_gone_still_out_of_sight_reads_still_at_once(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1600., 2600.), Level::Off);
    reattached(cx, w, &view);
    at_width(cx, w, &view, 240.);
    click(cx, w, "live-head");
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    // Past its first half second: its rate, live (a tick after its last
    // delta drew it).
    for _ in 0..2 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    wait(cx, w, &view, 250);
    folded_now(cx, w, &view, "live", false, true);
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    assert!(bounds(cx, w, "right-live").is_none(), "folded: not drawn");
    wait(cx, w, &view, 1000);
    assert!(!ticking(cx, &view), "folded: no tick");
    view.update(cx, |v, cx| {
        v.rail_stats.as_ref().expect("the section's view").update(cx, |s, _| s.misfits.clear());
        v.toggle_panel(false, cx);
    });
    settle(cx, w, 8);
    folded_now(cx, w, &view, "no call timed yet", true, true);
    assert!(!ticking(cx, &view), "unfolded, the stream still: no tick");
    assert_eq!(view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).misfits.clone()), vec![]);
}

/// Every fact and word the panel `width` px wide draws (NOW, CONTEXT,
/// Prompt cache, Session) inside its padding; the section in its place.
fn inside(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, width: f32, when: &str) {
    let (at, _) = panel(cx, view);
    let pad = crate::rail_stats::statement::pad(width);
    let (l, r) = (f32::from(at.left()) + pad - 0.5, f32::from(at.right()) - pad + 0.5);
    for (section, f) in crate::rail_stats::facts::all() {
        let v = bounds(cx, w, &f.value).unwrap_or_else(|| panic!("{width} {when}: {section} {f:?}: its value drawn"));
        assert!(f32::from(v.left()) >= l && f32::from(v.right()) <= r, "{width} {when}: {f:?} {v:?} inside {l}..{r}");
    }
    for sel in ["live-head", "context-head"] {
        let b = bounds(cx, w, sel).unwrap_or_else(|| panic!("{sel}"));
        assert!(f32::from(b.right()) <= r, "{width} {when}: {sel} {b:?}");
    }
    place(cx, w, view);
}

/// A reconnect whose replay holds no call: nothing timed, the context not
/// measured (its window known).
fn reattached(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    let (seq, sid) = attachment(cx, view);
    let mut evs = crate::demo::attach(&sid, seq);
    evs.truncate(1);
    if let Some(synaps_client::Event::Attached { attached, reconnect, .. }) = evs.first_mut() {
        attached.streaming = false;
        attached.replay.clear();
        *reconnect = true;
    }
    let mut all = vec![synaps_client::Event::Reattaching { attach_seq: seq, session_id: sid, reason: "the link dropped".into() }];
    all.extend(evs);
    view.update(cx, |v, cx| v.apply_batch(all, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// A call of 500 tokens: its start and first output now, 4 more outputs
/// 250 ms apart, its `Usage` and its tool (500 a second).
fn call(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    heard(cx, w, view, vec![response_start(), text(400)]);
    for _ in 0..4 {
        wait(cx, w, view, 250);
        heard(cx, w, view, vec![text(400)]);
    }
    heard(cx, w, view, vec![usage(500), tool_result()]);
}

/// While a turn runs LIVE says its figures are its ended calls' (R6-C), and
/// CALLS counts B at its start (R6-A): A ended, B begun (waiting, then
/// streaming): `2`, the average's key `ENDED AVG`, the turn's caption.
/// The turn over: `TURN AVG`, no caption.
#[gpui_kit::test]
fn a_running_turn_says_its_figures_are_its_ended_calls(cx: &mut TestAppContext) {
    use crate::fonts::label;
    let (w, view) = quiet(cx, Level::Off);
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 1000);
    call(cx, w, &view);
    assert!(has(cx, w, "live-calls 1".into()) && has(cx, w, "live-avg 500.0 tok/s".into()), "A");
    heard(cx, w, &view, vec![response_start()]);
    assert!(has(cx, w, "live-calls 2".into()), "B begun, waiting");
    assert!(has(cx, w, format!("live-avg-key {}", label::ENDED_AVG)), "the average: A's, said so");
    assert!(has(cx, w, "live-avg 500.0 tok/s".into()));
    says(cx, w, &view, "live-turn-scope", "ended calls", META);
    assert!(has(cx, w, "live-turn-in 1.2k".into()) && has(cx, w, "live-turn-out 500".into()));
    // The odometer still reads A's rate, and says so.
    assert!(has(cx, w, "live-state running".into()), "B begun, nothing streamed");
    assert!(has(cx, w, "live-speed 500.0".into()), "A's rate");
    says(cx, w, &view, "odometer-scope", "last call", META);
    heard(cx, w, &view, vec![text(400)]);
    wait(cx, w, &view, 250);
    heard(cx, w, &view, vec![text(400)]);
    assert!(has(cx, w, "live-state streaming".into()) && has(cx, w, "live-calls 2".into()), "B streams");
    says(cx, w, &view, "live-turn-scope", "ended calls + ≈ open", META);
    // Its first half second (no rate yet, the needle on A's): A's rate,
    // said so (Shady #145 R2 P2-1); its first rate, its own.
    assert!(has(cx, w, "live-speed 500.0".into()), "B warming up: A's rate");
    says(cx, w, &view, "odometer-scope", "last call", META);
    for _ in 0..2 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    says(cx, w, &view, "odometer-scope", "live", META);
    assert!(!has(cx, w, "live-turn-scope ended calls".into()) && !has(cx, w, "odometer-scope last call".into()), "one each");
    assert!(has(cx, w, format!("live-avg-key {}", label::ENDED_AVG)));
    captions_fit_narrow(cx, w, &view, &["live-turn-scope ended calls + ≈ open", "odometer-scope live"]);
    says(cx, w, &view, "live-turn-scope", "ended calls + ≈ open", META);
    place(cx, w, &view);
    heard(cx, w, &view, vec![usage(100), idle()]);
    assert!(has(cx, w, "live-calls 2".into()), "B counted once");
    assert!(has(cx, w, format!("live-avg-key {}", label::TURN_AVG)), "the turn's");
    for note in ["ended calls", "ended calls + ≈ open"] {
        assert!(!has(cx, w, format!("live-turn-scope {note}")), "the turn over: no caption");
    }
    says(cx, w, &view, "odometer-scope", "last call", META);
    place(cx, w, &view);
}

/// A stream with no call boundaries (no `ResponseStart`: its rate the
/// stream's, never a call's): `stream` under the odometer while it runs;
/// then `no call boundaries`, `—` and no rate, open and folded, whole at
/// the panel's narrowest (folded: under NOW's title).
#[gpui_kit::test]
fn an_unbounded_stream_says_whose_rate(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    captions_fit_narrow(cx, w, &view, &[]);
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 600);
    heard(cx, w, &view, vec![text(400)]);
    for _ in 0..4 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    assert!(has(cx, w, "live-state streaming".into()), "it streams");
    says(cx, w, &view, "odometer-scope", "stream", META);
    assert!(!has(cx, w, "odometer-scope live".into()), "not a call's estimate");
    heard(cx, w, &view, vec![idle()]);
    assert!(has(cx, w, "live-speed —".into()), "no call's rate");
    says(cx, w, &view, "odometer-scope", "no call boundaries", META);
    click(cx, w, "live-head");
    says(cx, w, &view, "live-summary", "— tok/s no call boundaries", META);
    let (head, line) = (bounds(cx, w, "live-head").unwrap(), bounds(cx, w, "live-summary — tok/s no call boundaries").unwrap());
    assert!(line.top() >= head.bottom(), "under the title: {line:?} {head:?}");
    place(cx, w, &view);
}

/// The states a new session or a provider starts in, at 240, 262, 263,
/// 280, 320 and 420 px: no call timed yet, the context not measured, no
/// window size; open and folded. Every word whole inside the padding (the
/// context's words two lines where one won't hold them, the folded rate
/// under NOW's title), the panel's place the section's height.
#[gpui_kit::test]
fn the_unknown_states_fit_every_width(cx: &mut TestAppContext) {
    use crate::rail_stats::summary_size;
    let (w, view) = quiet_at(cx, (1600., 2600.), Level::Off);
    reattached(cx, w, &view);
    for width in [240., 262., 263., 280., 320., 420.] {
        at_width(cx, w, &view, width);
        says(cx, w, &view, "odometer-scope", "no call timed yet", META);
        says(cx, w, &view, "context-count", "not measured", crate::rail_stats::statement::VALUE);
        says(cx, w, &view, "context-of", if width < 280. { "of 200k" } else { "of 200k tokens" }, META);
        inside(cx, w, &view, width, "open, nothing timed or measured");
    }
    click(cx, w, "live-head");
    for width in [240., 279., 280., 320.] {
        at_width(cx, w, &view, width);
        let t = "— tok/s no call timed yet";
        says(cx, w, &view, "live-summary", t, summary_size(width));
        let (head, line) = (bounds(cx, w, "live-head").unwrap(), bounds(cx, w, &format!("live-summary {t}")).unwrap());
        // Under the title exactly when it won't fit beside it (NOW as drawn,
        // 12 px apart): at 240 px, never from 320.
        let title = view.read_with(cx, |v, _| crate::rail_stats::now_w(v));
        let room = width - 2. * crate::rail_stats::statement::pad(width);
        let fits = title + crate::rail_stats::statement::KEY_GAP + f32::from(line.size.width) <= room;
        let below = line.top() >= head.bottom();
        assert_eq!(below, !fits, "{width}: {line:?} {head:?}");
        assert!(below || (line.center().y - head.center().y).abs() < px(2.), "{width}: beside: {line:?} {head:?}");
        assert_eq!(below, width < 279. || (below && width < 320.), "{width}");
        inside(cx, w, &view, width, "folded, nothing timed");
    }
    click(cx, w, "live-head");
    let model = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.view.as_ref().expect("a view").model.clone());
    let no_window = json!({"ev": "setting_changed", "applied": {"setting": "model", "ok": true,
        "view": {"model": model, "thinking_level": "off", "reasoning_level": "off", "context_window": 0}}});
    heard(cx, w, &view, vec![no_window]);
    for width in [240., 420.] {
        at_width(cx, w, &view, width);
        says(cx, w, &view, "context-count", "not measured", crate::rail_stats::statement::VALUE);
        says(cx, w, &view, "context-of", "no window size", META);
        assert!(has(cx, w, "context-meter 0".into()) && !has(cx, w, "context-numeral 0".into()), "{width}: nothing lit, no numerals");
        inside(cx, w, &view, width, "no window size");
    }
}

/// Folded, the one line keeps whose rate it is (R6-C): turn A at 250 a
/// second, then turn B waiting: `250.0 tok/s last call`, not B's. It is
/// the rate and its note alone, whole in the panel at its narrowest (with
/// the first token's time it ran past it: TTFT is the open section's).
#[gpui_kit::test]
fn folded_the_last_calls_rate_says_so(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    click(cx, w, "live-head");
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 1200);
    heard(cx, w, &view, vec![response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    heard(cx, w, &view, vec![usage(500), tool_result(), idle()]);
    assert!(has(cx, w, "live-summary 250.0 tok/s last call".into()), "A's");
    heard(cx, w, &view, vec![started()]);
    let state = view.read_with(cx, |v, _| {
            let s = &v.model.lives[v.panes.cur.live].stats;
            crate::rail_stats::Shown::of(s, crate::rail_stats::seen_at(s, v), false)
        }.state);
    assert!(has(cx, w, "live-head".into()) && state == crate::rail_stats::State::Waiting);
    assert!(has(cx, w, "live-summary 250.0 tok/s last call".into()), "B waits: A's rate, said so");
    captions_fit_narrow(cx, w, &view, &["live-summary 250.0 tok/s last call"]);
    let (line, live) = (bounds(cx, w, "live-summary 250.0 tok/s last call").unwrap(), bounds(cx, w, "right-live").unwrap());
    let room = f32::from(live.size.width) - 2. * crate::rail_stats::statement::pad(f32::from(live.size.width)) - 40.;
    assert!(f32::from(line.size.width) < room, "whole, not cut short: {line:?} in {room}");
    // Open, B waiting: the needle at rest, the odometer A's rate, said so.
    click(cx, w, "live-head");
    assert!(has(cx, w, "live-state waiting".into()) && has(cx, w, "live-speed 250.0".into()), "B waits: A's rate");
    says(cx, w, &view, "odometer-scope", "last call", META);
}

/// A prompt past the window (the window shrank under the last measured
/// one) reads its own share in CONTEXT and the folded panel's strip
/// (R6-B); the bar stops full.
#[gpui_kit::test]
fn a_prompt_past_the_window_reads_its_share_everywhere(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let (c, model) = view.read_with(cx, |v, _| {
        let s = &v.model.lives[v.panes.cur.live].stats;
        (s.context.expect("the demo's call measured it"), s.view.as_ref().expect("a view").model.clone())
    });
    heard(
        cx,
        w,
        &view,
        vec![json!({"ev": "setting_changed", "applied": {"setting": "model", "ok": true,
        "view": {"model": model, "thinking_level": "off", "reasoning_level": "off", "context_window": 50_000}}})],
    );
    let pct = c as f64 / 50_000. * 100.;
    assert!(pct > 150., "{pct}");
    let ctx = format!("context-count {}", crate::stats::compact(c));
    assert!(has(cx, w, ctx.clone()) && has(cx, w, "context-of of 50.0k tokens".into()), "{ctx}");
    assert!(has(cx, w, format!("context-pct {pct:.1}")), "the CONTEXT section's");
    assert!(has(cx, w, "context-meter 100".into()), "every cell, no further");
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    assert!(has(cx, w, format!("strip-pct {pct:.0}")), "the folded panel's strip");
}

/// The spend is the daemon's whole spend, the keep-warm pings' in it
/// (R6-E): Session leads with the $0.35 of a snapshot whose pings cost
/// $0.25 of it and says so, once, under it; with no pings' cost, no word.
/// Nothing else in the panel draws the spend or the note.
#[gpui_kit::test]
fn cost_says_keep_warm_is_in_it(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    assert!(!has(cx, w, "session-note spend incl. keep-warm".into()), "the demo's pings cost nothing");
    let (seq, sid) = attachment(cx, &view);
    let mut evs = crate::demo::attach(&sid, seq);
    evs.truncate(1);
    if let Some(synaps_client::Event::Attached { attached, reconnect, .. }) = evs.first_mut() {
        attached.conversation.cost = 0.35;
        attached.conversation.keepwarm_cost = 0.25;
        attached.conversation.keepwarm_tokens = json!({"input": 0, "output": 10, "cache_read": 1800, "cache_creation": 0});
        *reconnect = true;
    }
    let mut all = vec![synaps_client::Event::Reattaching { attach_seq: seq, session_id: sid, reason: "the link dropped".into() }];
    all.extend(evs);
    view.update(cx, |v, cx| v.apply_batch(all, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
    for sel in ["session-cost $0.35", "session-note spend incl. keep-warm"] {
        assert!(has(cx, w, sel.into()), "{sel}");
    }
    for sel in
        ["live-session-cost $0.35", "tokens-cost $0.35", "live-session-note cost incl. keep-warm", "tokens-note cost incl. keep-warm"]
    {
        assert!(!has(cx, w, sel.into()), "said once: {sel}");
    }
    let once = crate::rail_stats::facts::all();
    assert_eq!(once.iter().filter(|(_, f)| f.name.ends_with("-note")).count(), 1, "the note once: {once:?}");
    captions_fit_narrow(cx, w, &view, &["session-note spend incl. keep-warm"]);
}

// ── The Statement rail: reflow, each fact once, the dial, the cache, the bar ──

/// The right panel `width` px wide.
fn at_width(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, width: f32) -> Bounds<Pixels> {
    view.update(cx, |v, cx| {
        v.panels.right_width = Some(width as u16);
        cx.notify();
    });
    settle(cx, w, 8);
    wait(cx, w, view, 300);
    let (at, _) = panel(cx, view);
    assert!((f32::from(at.size.width) - width).abs() < 2., "the panel {width} px: {at:?}");
    at
}

/// A keep-warm and a cache answer for the session on view (`answer`, the
/// daemon's `cache_expiry` reply).
fn cache_says(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, answer: Value, mode: &str) {
    view.update(cx, |v, cx| {
        let now = crate::warm::Moment::now();
        (v.model.cache_expiry, v.model.expiry_query) = (true, true);
        let stats = &mut v.model.lives[v.panes.cur.live].stats;
        stats.warm = Some(crate::warm::Warm::from_status(&json!({"keepwarm": {"mode": mode}}), now, None, &Default::default()));
        stats.expiry = Some(crate::warm::Expiry::new(synaps_client::decode_query_reply(&answer), now));
        cx.notify();
    });
    settle(cx, w, 8);
}

fn warm_answer() -> Value {
    json!({"state": "warm", "warm_for_secs": 1860, "proof_ttl_secs": 3600, "requested_ttl_secs": 3600, "proof_cache_tokens": 20000, "next_ping_in_secs": 1560})
}

fn cold_answer() -> Value {
    json!({"state": "cold", "reason": "expired", "proof_ttl_secs": 3600})
}

/// At 240, 320 and 420 px of panel, streaming and at rest, every fact the
/// panel draws (NOW, CONTEXT, Prompt cache, Session) is drawn once, whole,
/// inside the padding, its key and its value apart; the dial inside it;
/// two columns of rows from 380 px; CACHE for PROMPT CACHE under 280.
#[gpui_kit::test]
fn the_rail_reflows_at_three_widths(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1600., 2600.), Level::Off);
    cache_says(cx, w, &view, warm_answer(), "auto");
    for streaming in [false, true] {
        if streaming {
            heard(cx, w, &view, vec![started(), response_start(), text(400)]);
            for _ in 0..4 {
                wait(cx, w, &view, 250);
                heard(cx, w, &view, vec![text(400)]);
            }
        }
        for width in [240., 320., 420.] {
            let at = at_width(cx, w, &view, width);
            let pad = crate::rail_stats::statement::pad(width);
            let (l, r) = (f32::from(at.left()) + pad - 0.5, f32::from(at.right()) - pad + 0.5);
            let facts = crate::rail_stats::facts::all();
            let when = format!("{width} px, streaming {streaming}");
            let mut names: Vec<&str> = facts.iter().map(|(_, f)| f.name).collect();
            names.sort_unstable();
            let n = names.len();
            names.dedup();
            assert_eq!(n, names.len(), "{when}: a fact drawn twice: {facts:?}");
            for want in [
                "live-speed",
                "live-ttft",
                "live-avg",
                "live-calls",
                "context-pct",
                "right-cache-state",
                "session-cost",
                "session-hit",
                "session-tokens",
            ] {
                assert!(names.contains(&want), "{when}: {want} drawn: {names:?}");
            }
            for (section, f) in &facts {
                let v = bounds(cx, w, &f.value).unwrap_or_else(|| panic!("{when}: {section} {f:?}: its value drawn"));
                assert!(f32::from(v.left()) >= l && f32::from(v.right()) <= r, "{when}: {f:?} {v:?} inside {l}..{r}");
                if let Some(k) = &f.key {
                    let kb = bounds(cx, w, k).unwrap_or_else(|| panic!("{when}: {f:?}: its key drawn"));
                    assert!(f32::from(kb.left()) >= l, "{when}: {f:?} key {kb:?}");
                    let same_line = (kb.center().y - v.center().y).abs() < px(4.);
                    assert!(!same_line || kb.right() + px(8.) <= v.left(), "{when}: {f:?}: the key {kb:?} runs into its value {v:?}");
                }
            }
            let top = dial_top(cx, &view);
            let dial = bounds(cx, w, &format!("live-dial top {top} r {}", crate::dial::Geo::of(width).r)).expect("the dial");
            assert!(f32::from(dial.left()) >= l && f32::from(dial.right()) <= r, "{when}: the dial {dial:?} inside {l}..{r}");
            // Two columns of rows from 380 px: IN and CACHE on one line.
            let (i, c) = (bounds(cx, w, "live-turn-in-key I N").unwrap(), bounds(cx, w, "live-turn-cache-key C A C H E").unwrap());
            assert_eq!((i.center().y - c.center().y).abs() < px(2.), width >= 380., "{when}: {i:?} {c:?}");
            let (title, other) =
                if width < 280. { ("C A C H E", "P R O M P T   C A C H E") } else { ("P R O M P T   C A C H E", "C A C H E") };
            assert!(has(cx, w, format!("title {title}")) && !has(cx, w, format!("title {other}")), "{when}: {title}");
        }
    }
}

/// The dial's scale top as last drawn.
fn dial_top(cx: &mut TestAppContext, view: &Entity<AppView>) -> f64 {
    view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).top().unwrap_or(crate::dial::DEFAULT_TOP))
}

/// Each fact once (Statement): the spend and the cache hit only in
/// Session, `incl. keep-warm` once, the context's share once, the speed
/// and TTFT only in the dial, calls a note beside THIS TURN (no CALLS
/// column: no `ENDED AVG CALLS` over `326.0 tok/s2`).
#[gpui_kit::test]
fn each_fact_is_drawn_once(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1600., 2600.), Level::Off);
    cache_says(cx, w, &view, warm_answer(), "auto");
    let facts = crate::rail_stats::facts::all();
    let count = |part: &str| facts.iter().filter(|(_, f)| f.name.contains(part)).count();
    assert_eq!((count("cost"), count("hit"), count("context-pct"), count("speed"), count("ttft")), (1, 1, 1, 1, 1), "{facts:?}");
    for gone in ["tokens-cost", "live-session-cost", "live-session-hit", "live-ctx", "live-calls-key"] {
        assert!(!facts.iter().any(|(_, f)| f.name == gone || f.value.starts_with(gone)), "{gone}: {facts:?}");
    }
    assert!(!has(cx, w, "live-calls-key C A L L S".into()), "no CALLS column");
    // The calls note sits on THIS TURN's line, right of its title.
    let calls = facts.iter().find(|(_, f)| f.name == "live-calls").map(|(_, f)| f.value.clone()).unwrap();
    assert!(bounds(cx, w, &calls).is_some(), "{calls}");
}

/// The range: before a call of the model is timed, 200; a call timed at
/// 500 tok/s makes it 600 (×100, 0..6); a live rate past the top raises
/// it at once (the needle never pins); the next call's end recomputes it
/// from the peak.
#[gpui_kit::test]
fn the_dial_ranges_from_the_models_peak(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let model = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.view.as_ref().map(|v| v.model.clone())).expect("a model");
    let before = dial_top(cx, &view);
    assert_eq!(before, crate::dial::top_of(crate::dial::peak(&model, std::time::Instant::now())));
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 1000);
    call(cx, w, &view);
    heard(cx, w, &view, vec![idle()]);
    assert_eq!(crate::dial::peak(&model, std::time::Instant::now()).map(|p| p.round()), Some(500.), "the call's rate is the model's peak");
    assert_eq!(dial_top(cx, &view), 600.);
    assert!(has(cx, w, "dial-numeral 6".into()) && has(cx, w, "dial-unit ×100 tok/s".into()));
    // A call at 4,000 a second: past the top while it streams.
    heard(cx, w, &view, vec![started(), response_start(), text(4000)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(4000)]);
    }
    let top = dial_top(cx, &view);
    assert!(top >= 4_000., "raised past the live rate at once: {top}");
    let needle = view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).chase().to);
    assert!(needle < 1., "the needle not pinned: {needle}");
}

/// The needle at Full: eased on the beat layer while a call streams (its
/// paints come between the view's 4 Hz draws, no app frame for them);
/// falling to rest when the turn ends (on [`crate::dial::END`]: not at
/// once, one tap at the peg); then still: for 5 s it asks no frame, and
/// the section neither ticks nor draws.
#[gpui_kit::test]
fn the_needle_moves_only_while_it_moves(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Full);
    let paints = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.dial_paints.get());
    let wakes = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.dial_wakes.get());
    let w0 = wakes(cx);
    wait(cx, w, &view, 3000);
    assert_eq!(wakes(cx) - w0, 0, "at rest: the needle never asked a frame");
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    let (m1, p1) = (meters(cx, &view), paints(cx));
    for _ in 0..16 {
        heard(cx, w, &view, vec![text(400)]);
        wait(cx, w, &view, 125);
    }
    let (d, n) = (since(m1, meters(cx, &view)), paints(cx) - p1);
    assert!(n > d.renders + 4, "the needle eased between the view's draws: {n} paints, {d:?}");
    assert!(wakes(cx) > w0 + 4, "it asked for its steps");
    heard(cx, w, &view, vec![usage(800), idle()]);
    wait(cx, w, &view, 150);
    assert!(needle(cx, &view).0 > 0.1, "falling, not at once: {:?}", needle(cx, &view));
    wait(cx, w, &view, 10_000);
    let c = view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).chase());
    let now = view.read_with(cx, |v, _| v.fx.clock());
    assert_eq!((c.to, c.at(now)), (0., 0.), "fallen to rest");
    let (m2, w2) = (meters(cx, &view), wakes(cx));
    wait(cx, w, &view, 5000);
    assert_eq!(wakes(cx) - w2, 0, "at rest: the needle asks no frame");
    let d = since(m2, meters(cx, &view));
    assert_eq!((d.renders, d.ticks), (0, 0), "at rest: no section draw, no tick: {d:?}");
}

/// The needle as it shows at the clock, and its target.
fn needle(cx: &mut TestAppContext, view: &Entity<AppView>) -> (f64, f64) {
    view.read_with(cx, |v, cx| {
        let c = v.rail_stats.as_ref().unwrap().read(cx).chase();
        (c.at(v.fx.clock()), c.to)
    })
}

fn dial_wakes(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.fx.dial_wakes.get())
}

fn clock(cx: &mut TestAppContext, view: &Entity<AppView>) -> std::time::Instant {
    view.read_with(cx, |v, _| v.fx.clock())
}

/// Haseeb's report, in the window: a call streams, ends, and a tool runs
/// 30 s. The needle never reads 0 in it: held at its call's rate (no
/// tick, no wake while it holds), one draw at the hold's end, down to
/// idle revs (Full: slowly, on the beat layer; Off: at once), then still:
/// no tick, no draw, no wake for the rest of the run. The next call
/// climbs from idle revs; the turn's end takes it down to 0, and still.
fn a_tool_run_never_reads_zero(cx: &mut TestAppContext, level: Level) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, level);
    let fired = hold_fires(cx, &view);
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 300);
    assert_eq!(needle(cx, &view).1, IDLE, "{level:?}: waiting for the first token: idle revs");
    heard(cx, w, &view, vec![response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    let (_, live) = needle(cx, &view);
    assert!(live > IDLE * 2., "{level:?}: streaming: {live}");
    heard(cx, w, &view, vec![usage(900), tool_result()]);
    let t0 = clock(cx, &view);
    let (_, hold) = needle(cx, &view);
    assert!((hold - live).abs() < 0.1, "{level:?}: held at the call's rate: {hold} ({live} live)");
    let hold_ms = crate::pace::HOLD.as_millis() as u64;
    // Held: once at its call's real rate (Full: eased there from the
    // estimate) and its tick's last draw done, no draw, tick or wake to
    // the hold's end; its one draw then; settled at idle revs, nothing
    // for the rest of the run.
    let (mut m, mut wk, mut still, mut fell) = (meters(cx, &view), dial_wakes(cx, &view), None, None);
    for i in 1..=600u64 {
        wait(cx, w, &view, 50);
        let (at, to) = needle(cx, &view);
        assert!(at >= IDLE - 1e-9, "{level:?}: {} ms into the tool's run: {at} (to {to})", i * 50);
        if still.is_none() && (at, to) == (hold, hold) && !ticking(cx, &view) {
            still = Some(i * 50);
            (m, wk) = (meters(cx, &view), dial_wakes(cx, &view));
        }
        if i * 50 == hold_ms - 50 {
            assert_eq!(to, hold, "{level:?}: held");
            assert!(still.is_some_and(|ms| ms <= 1500), "{level:?}: settled on it: {still:?}");
            let d = since(m, meters(cx, &view));
            assert_eq!((d.renders, d.ticks, dial_wakes(cx, &view) - wk), (0, 0, 0), "{level:?}: holding: still: {d:?}");
        }
        if to == IDLE && fell.is_none() {
            fell = Some(clock(cx, &view).duration_since(t0));
            let d = since(m, meters(cx, &view));
            assert_eq!((d.renders, d.ticks), (1, 0), "{level:?}: the hold's end: the section's one draw: {d:?}");
        }
        if i * 50 == 15_000 {
            assert_eq!(at, IDLE, "{level:?}: settled at idle revs");
            (m, wk) = (meters(cx, &view), dial_wakes(cx, &view));
        }
    }
    let fell = fell.expect("idle revs");
    // On the motion clock (at Full it runs a little ahead of the
    // executor's, its waits on the beat's grid): never before the hold's
    // end, and its draw then.
    assert!(fell >= crate::pace::HOLD && fell <= crate::pace::HOLD + std::time::Duration::from_millis(400), "{level:?}: {fell:?}");
    let d = since(m, meters(cx, &view));
    assert_eq!((d.renders, d.ticks, dial_wakes(cx, &view) - wk), (0, 0, 0), "{level:?}: 15 s at idle revs: nothing: {d:?}");
    assert!(!ticking(cx, &view), "{level:?}");
    // The next call climbs from idle revs.
    heard(cx, w, &view, vec![response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
        assert!(needle(cx, &view).0 >= IDLE - 1e-9, "{level:?}: from idle revs");
    }
    assert!(needle(cx, &view).1 > IDLE * 2., "{level:?}: its rate");
    // The turn ends: engine off.
    heard(cx, w, &view, vec![usage(900), idle()]);
    assert_eq!(needle(cx, &view).1, 0., "{level:?}");
    for _ in 0..30 {
        wait(cx, w, &view, 500);
    }
    assert_eq!(needle(cx, &view), (0., 0.), "{level:?}: at 0");
    let (m, wk) = (meters(cx, &view), dial_wakes(cx, &view));
    for _ in 0..10 {
        wait(cx, w, &view, 500);
    }
    // (At Full the app's own motion may draw: not the section's.)
    let d = since(m, meters(cx, &view));
    assert_eq!((d.renders, d.ticks, dial_wakes(cx, &view) - wk), (0, 0, 0), "{level:?}: at rest: nothing: {d:?}");
    if level == Level::Off {
        assert_eq!(d.frames, 0, "{d:?}");
    }
    assert!(view.read_with(cx, |v, cx| !v.rail_stats.as_ref().unwrap().read(cx).holding()), "{level:?}: no timer");
    assert!((1..=2).contains(&fired.get()), "{level:?}: one hold, its timer once (twice, its clock short): {}", fired.get());
}

/// Its timer at a hold's end, counted as it fires; one re-armed on and on
/// past its end (a zero wait each time, the executor never parked) fails
/// the test at its fifth.
fn hold_fires(cx: &mut TestAppContext, view: &Entity<AppView>) -> std::rc::Rc<std::cell::Cell<u32>> {
    let fired = std::rc::Rc::new(std::cell::Cell::new(0));
    let n = fired.clone();
    view.update(cx, |v, cx| {
        v.rail_stats.as_ref().expect("the section's view").update(cx, |s, _| {
            s.step = Some(std::rc::Rc::new(move |step| {
                if step == crate::rail_stats::Step::Hold {
                    n.set(n.get() + 1);
                    assert!(n.get() <= 4, "the hold's draw re-armed past its end: {} fires", n.get());
                }
            }));
        });
    });
    fired
}

#[gpui_kit::test]
fn a_tool_run_never_reads_zero_full(cx: &mut TestAppContext) {
    a_tool_run_never_reads_zero(cx, Level::Full);
}

#[gpui_kit::test]
fn a_tool_run_never_reads_zero_off(cx: &mut TestAppContext) {
    a_tool_run_never_reads_zero(cx, Level::Off);
}

/// A stream gone still with no event (a pause): the needle holds the rate
/// as last read live (a little under what it last showed, the rate
/// falling as the output stopped; never up). A call boundary inside the
/// hold: the next call's rate, never idle revs, and no draw due at the
/// old hold's end once it streams. Detached mid-stream (its numbers as last
/// seen): engine off, falling to the peg (Full: not at once).
#[gpui_kit::test]
fn the_hold_is_what_it_showed_and_ends_with_a_stream(cx: &mut TestAppContext) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, Level::Full);
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    let mut last = needle(cx, &view).1;
    while ticking(cx, &view) {
        last = needle(cx, &view).1;
        wait(cx, w, &view, 50);
    }
    let held = needle(cx, &view).1;
    assert!(held <= last && held > last - 0.1, "gone still: held at the rate last read: {held} ({last} last shown)");
    assert!(last > IDLE * 2. && view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).holding()), "{last}");
    // The next call inside the hold.
    heard(cx, w, &view, vec![tool_result(), response_start(), text(400)]);
    for _ in 0..6 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
        assert!(needle(cx, &view).1 > IDLE * 2., "never idle revs");
    }
    assert!(!view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).holding()), "streaming: no hold's draw due");
    // Detached.
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        v.apply_batch(vec![synaps_client::Event::Detached { attach_seq: seq, session_id: Some(sid), reason: "gone".into() }], cx)
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    assert_eq!(needle(cx, &view).1, 0., "last seen: off");
    wait(cx, w, &view, 100);
    assert!(needle(cx, &view).0 > IDLE, "falling, not at once: {:?}", needle(cx, &view));
}

/// Full: falling to idle revs is slower than a rise (critically damped,
/// [`crate::dial::SETTLE`]): 1 s past the hold it is where its spring
/// says, not yet there.
#[gpui_kit::test]
fn idle_revs_settle_slowly(cx: &mut TestAppContext) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, Level::Full);
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    heard(cx, w, &view, vec![tool_result()]);
    let (_, hold) = needle(cx, &view);
    wait(cx, w, &view, crate::pace::HOLD.as_millis() as u64 - 1);
    wait(cx, w, &view, 1);
    assert_eq!(needle(cx, &view).1, IDLE);
    wait(cx, w, &view, 1000);
    let (at, _) = needle(cx, &view);
    let w0 = crate::dial::SETTLE.w;
    let want = IDLE + (hold - IDLE) * (1. + w0) * (-w0).exp();
    assert!((at - want).abs() < 0.02 && at > IDLE + 1e-3, "a second down: {at} (from {hold}, want ≈{want})");
}

// ── Shady #145 round 2: the needle is its reading's ─────────────────────

/// What the section shows at its instant, for the store on screen.
fn shown_now(cx: &mut TestAppContext, view: &Entity<AppView>) -> crate::rail_stats::Shown {
    view.read_with(cx, |v, _| {
        let s = &v.model.lives[v.panes.cur.live].stats;
        crate::rail_stats::Shown::of(s, crate::rail_stats::seen_at(s, v), false)
    })
}

fn holding(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).holding())
}

/// P2-1, in the window: the next call's first half second (no rate yet,
/// the needle on the last call's) reads the last call's rate on the
/// odometer and under it, open and folded; its first live rate reads
/// `live` on both. Every draw fits its place.
#[gpui_kit::test]
fn the_odometer_reads_what_the_needle_reads(cx: &mut TestAppContext) {
    use crate::dial::Needle;
    let (w, view) = quiet(cx, Level::Off);
    heard(cx, w, &view, vec![started()]);
    call(cx, w, &view);
    for folded in [false, true] {
        if folded {
            click(cx, w, "live-head");
        }
        heard(cx, w, &view, vec![response_start(), text(400)]);
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
        let s = shown_now(cx, &view);
        assert!(matches!(s.needle, Needle::Held(_)), "folded {folded}: its first half second, held: {s:?}");
        let last = s.speed.trim().to_string();
        assert!(last != "—" && s.speed_note == "last call" && !s.speed_est, "folded {folded}: the last call's: {s:?}");
        if folded {
            assert!(has(cx, w, format!("live-summary {last} tok/s last call")), "folded: the last call's, said so: {s:?}");
        } else {
            assert!(has(cx, w, format!("live-speed {last}")), "the last call's rate: {s:?}");
            assert!(has(cx, w, "odometer-scope last call".into()) && !has(cx, w, "odometer-scope live".into()), "said so: {s:?}");
        }
        for _ in 0..3 {
            wait(cx, w, &view, 250);
            heard(cx, w, &view, vec![text(400)]);
        }
        // A tick with no delta after it: drawn at the instant it reads.
        wait(cx, w, &view, 250);
        let s = shown_now(cx, &view);
        assert!(matches!(s.needle, Needle::Live(_)), "folded {folded}: its rate: {s:?}");
        let v = s.speed.trim().to_string();
        if folded {
            assert!(has(cx, w, format!("live-summary ≈{v} tok/s live")), "folded: live: {s:?}");
        } else {
            assert!(has(cx, w, format!("live-speed {v}")) && has(cx, w, "odometer-scope live".into()), "live: {s:?}");
        }
        heard(cx, w, &view, vec![usage(500), tool_result()]);
    }
    let misfits = view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).misfits.clone());
    assert_eq!(misfits, vec![], "every draw fits its place");
}

/// A detach as the daemon sends it, and the same attachment back
/// (`running`: its turn under way), its replay empty.
fn detach(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (u64, String) {
    let (seq, sid) = attachment(cx, view);
    view.update(cx, |v, cx| {
        v.apply_batch(vec![synaps_client::Event::Detached { attach_seq: seq, session_id: Some(sid.clone()), reason: "gone".into() }], cx)
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    (seq, sid)
}

fn back(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, (seq, sid): (u64, String), running: bool) {
    let mut evs = crate::demo::attach(&sid, seq);
    evs.truncate(1);
    if let Some(synaps_client::Event::Attached { attached, reconnect, .. }) = evs.first_mut() {
        attached.streaming = running;
        attached.replay.clear();
        *reconnect = true;
    }
    view.update(cx, |v, cx| v.apply_batch(evs, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// P2-2: the needle is its reading's, NOW open or folded. Full: A
/// streams high; NOW folds; another reading comes (`to`); NOW opens: the
/// needle stands at the new reading's target at once, nothing eased from
/// A's, no wake for it.
fn a_fold_never_lends_the_needle(cx: &mut TestAppContext, to: &str) {
    use super::blocks_ui_tests::open_session;
    use crate::dial::IDLE;
    use crate::tabs::Place;
    let (w, view) = quiet(cx, Level::Full);
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    let (at, _) = needle(cx, &view);
    assert!(at > IDLE * 2., "A streams: {at}");
    click(cx, w, "live-head");
    let want = match to {
        "idle revs" => {
            open_session(cx, w, &view, crate::demo::FLAKY, Place::Current);
            IDLE
        }
        "off" => {
            open_session(cx, w, &view, crate::demo::IDLE_CPU, Place::Current);
            0.
        }
        _ => {
            // A as last seen a while, then live again, its turn running.
            let att = detach(cx, w, &view);
            wait(cx, w, &view, 500);
            back(cx, w, &view, att, true);
            IDLE
        }
    };
    wait(cx, w, &view, 500);
    let wk = dial_wakes(cx, &view);
    click(cx, w, "live-head");
    assert_eq!(needle(cx, &view), (want, want), "{to}: there at once, nothing of A's");
    wait(cx, w, &view, 1000);
    assert_eq!(needle(cx, &view), (want, want), "{to}");
    assert_eq!(dial_wakes(cx, &view) - wk, 0, "{to}: nothing to ease, no wake");
}

#[gpui_kit::test]
fn a_fold_never_lends_the_needle_idle_revs(cx: &mut TestAppContext) {
    a_fold_never_lends_the_needle(cx, "idle revs");
}

#[gpui_kit::test]
fn a_fold_never_lends_the_needle_off(cx: &mut TestAppContext) {
    a_fold_never_lends_the_needle(cx, "off");
}

#[gpui_kit::test]
fn a_fold_never_lends_the_needle_seen_then_live(cx: &mut TestAppContext) {
    a_fold_never_lends_the_needle(cx, "last seen, then live");
}

/// Events as the daemon sends them to the store attached as `att`.
fn heard_by(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, att: &(u64, String), events: Vec<Value>) {
    let (seq, sid) = att.clone();
    view.update(cx, |v, cx| {
        let batch = events
            .into_iter()
            .map(|e| {
                let ev = synaps_client::protocol::decode_event(&e).unwrap_or_else(|err| panic!("{err}: {e}"));
                synaps_client::Event::session(seq, sid.clone(), 0, ev, std::sync::Arc::new(e))
            })
            .collect();
        v.apply_batch(batch, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Two panes, wide enough for both and the panel: the first on the demo's
/// session, the second on Idle CPU's; each pane, its store and its
/// attachment.
type Store = (crate::pane::PaneId, crate::live::LiveId, (u64, String));

fn two_stores(cx: &mut TestAppContext, level: Level) -> (AnyWindowHandle, Entity<AppView>, Store, Store) {
    let (w, view) = quiet_at(cx, (1800., 900.), level);
    let at = |cx: &mut TestAppContext| -> Store {
        let (p, l) = view.read_with(cx, |v, _| (v.panes.focused, v.panes.cur.live));
        (p, l, attachment(cx, &view))
    };
    let a = at(cx);
    super::blocks_ui_tests::split(cx, w, &view);
    super::blocks_ui_tests::open_session(cx, w, &view, crate::demo::IDLE_CPU, crate::tabs::Place::Current);
    let b = at(cx);
    assert!(a.0 != b.0 && a.1 != b.1 && a.2 != b.2, "two panes, two stores: {a:?} {b:?}");
    (w, view, a, b)
}

fn focus(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, s: &Store) {
    view.update(cx, |v, cx| v.focus_pane(s.0, crate::pane::KeysTo::Pane, cx));
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.panes.cur.live), s.1, "the panel on its store");
}

fn hold_end(cx: &mut TestAppContext, view: &Entity<AppView>, s: &Store) -> std::time::Instant {
    view.read_with(cx, |v, _| v.model.lives[s.1].stats.pace.hold_end()).expect("it holds")
}

/// P2-3: the hold's draw is the reading's on screen, at its own end. Two
/// panes, each store a call streaming then a tool running, their holds
/// ending a second apart, the panel on A's; focused on B inside both: B
/// goes to idle revs at B's end, its one draw then, none before (B's
/// first: A's later timer never keeps B's needle up; A's first: A's
/// earlier one never draws B). B's turn ends inside its next hold: no
/// timer left, no draw after.
fn a_hold_is_its_readings(cx: &mut TestAppContext, level: Level, b_first: bool) {
    use crate::dial::IDLE;
    let (w, view, a, b) = two_stores(cx, level);
    focus(cx, w, &view, &a);
    let (early, late) = if b_first { (&b, &a) } else { (&a, &b) };
    for s in [&a, &b] {
        heard_by(cx, w, &view, &s.2, vec![started(), response_start(), text(400)]);
    }
    for i in 0..8 {
        wait(cx, w, &view, 250);
        heard_by(cx, w, &view, &late.2, vec![text(400)]);
        match i {
            0..3 => heard_by(cx, w, &view, &early.2, vec![text(400)]),
            3 => heard_by(cx, w, &view, &early.2, vec![tool_result()]),
            _ => {}
        }
    }
    heard_by(cx, w, &view, &late.2, vec![tool_result()]);
    while ticking(cx, &view) {
        wait(cx, w, &view, 50);
    }
    let (ea, eb) = (hold_end(cx, &view, &a), hold_end(cx, &view, &b));
    let gap = if b_first { ea.saturating_duration_since(eb) } else { eb.saturating_duration_since(ea) };
    assert!(gap >= std::time::Duration::from_millis(750), "{level:?} b_first {b_first}: a second apart: {gap:?}");
    assert!(holding(cx, &view), "{level:?}: A's draw due");
    let fired = hold_fires(cx, &view);
    focus(cx, w, &view, &b);
    let (_, held) = needle(cx, &view);
    assert!(held > IDLE * 2., "{level:?} b_first {b_first}: B holds: {held}");
    let due = view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).hold_at());
    assert_eq!(due, Some(eb), "{level:?} b_first {b_first}: B's draw due, at B's end");
    let m = meters(cx, &view);
    let mut fell = None;
    for _ in 0..80 {
        wait(cx, w, &view, 50);
        let (_, to) = needle(cx, &view);
        if to == IDLE && fell.is_none() {
            fell = Some(clock(cx, &view));
            let d = since(m, meters(cx, &view));
            assert_eq!((d.renders, d.ticks), (1, 0), "{level:?} b_first {b_first}: B's one draw, at its end: {d:?}");
        }
        if fell.is_none() {
            assert_eq!(to, held, "{level:?} b_first {b_first}: held to its end");
        }
    }
    let fell = fell.expect("idle revs");
    let late_by = fell.saturating_duration_since(eb);
    assert!(
        fell >= eb && late_by <= std::time::Duration::from_millis(400),
        "{level:?} b_first {b_first}: at B's end, not A's: {late_by:?}"
    );
    assert!(!holding(cx, &view), "{level:?}: no timer after");
    assert!((1..=2).contains(&fired.get()), "{level:?} b_first {b_first}: B's timer alone: {}", fired.get());
    // B again: a call, a tool, its turn over inside the hold.
    heard_by(cx, w, &view, &b.2, vec![tool_result(), response_start(), text(400)]);
    for _ in 0..6 {
        wait(cx, w, &view, 250);
        heard_by(cx, w, &view, &b.2, vec![text(400)]);
    }
    heard_by(cx, w, &view, &b.2, vec![tool_result()]);
    while ticking(cx, &view) {
        wait(cx, w, &view, 50);
    }
    assert!(holding(cx, &view), "{level:?}: B's draw due");
    heard_by(cx, w, &view, &b.2, vec![idle()]);
    assert!(!holding(cx, &view), "{level:?}: the turn over: no hold's draw left");
    let m = meters(cx, &view);
    for _ in 0..12 {
        wait(cx, w, &view, 250);
    }
    assert_eq!(since(m, meters(cx, &view)).renders, 0, "{level:?}: no draw after");
}

#[gpui_kit::test]
fn a_hold_is_its_readings_b_first_off(cx: &mut TestAppContext) {
    a_hold_is_its_readings(cx, Level::Off, true);
}

#[gpui_kit::test]
fn a_hold_is_its_readings_a_first_off(cx: &mut TestAppContext) {
    a_hold_is_its_readings(cx, Level::Off, false);
}

#[gpui_kit::test]
fn a_hold_is_its_readings_b_first_full(cx: &mut TestAppContext) {
    a_hold_is_its_readings(cx, Level::Full, true);
}

#[gpui_kit::test]
fn a_hold_is_its_readings_a_first_full(cx: &mut TestAppContext) {
    a_hold_is_its_readings(cx, Level::Full, false);
}

/// P2-3: a pending hold's draw goes with its reading. Out of sight: none
/// due; back inside the hold, due again, drawn once at its end. The panel
/// folded inside a hold: none due once the app next changes, no draw. The
/// same session re-attached inside a hold (nothing held after): none due,
/// no draw after. Detached inside one: the same. In each, the app's change
/// past the old hold's end draws nothing either (a faded needle holds
/// nothing: R3).
#[gpui_kit::test]
fn a_pending_hold_goes_with_its_reading(cx: &mut TestAppContext) {
    use crate::dial::IDLE;
    let (w, view) = quiet_at(cx, (1440., 360.), Level::Off);
    let hold = |cx: &mut TestAppContext| {
        heard(cx, w, &view, vec![started(), response_start(), text(400)]);
        for _ in 0..6 {
            wait(cx, w, &view, 250);
            heard(cx, w, &view, vec![text(400)]);
        }
        heard(cx, w, &view, vec![tool_result()]);
        while ticking(cx, &view) {
            wait(cx, w, &view, 50);
        }
        assert!(holding(cx, &view), "its draw due");
    };
    let quiet_after = |cx: &mut TestAppContext, what: &str| {
        assert!(!holding(cx, &view), "{what}: no hold's draw due");
        let m = meters(cx, &view);
        for _ in 0..12 {
            wait(cx, w, &view, 250);
        }
        // Past the old hold's end, a change of the app's: nothing of its.
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
        assert_eq!(since(m, meters(cx, &view)).renders, 0, "{what}: no draw after");
    };
    hold(cx);
    let end = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.pace.hold_end()).expect("held");
    let vp = panel(cx, &view).0;
    wheel(cx, w, vp.center(), 100_000.);
    assert!(live_at(cx, &view).bottom() <= panel(cx, &view).0.top(), "out of sight");
    assert!(!holding(cx, &view), "out of sight: no hold's draw due");
    wait(cx, w, &view, 300);
    wheel(cx, w, vp.center(), -100_000.);
    assert!(holding(cx, &view), "back in sight inside the hold: due again");
    let m = meters(cx, &view);
    let mut fell = None;
    for _ in 0..60 {
        wait(cx, w, &view, 50);
        if fell.is_none() && needle(cx, &view).1 == IDLE {
            fell = Some(clock(cx, &view));
        }
    }
    let fell = fell.expect("idle revs");
    assert!(fell >= end && fell.saturating_duration_since(end) <= std::time::Duration::from_millis(100), "at its end: {fell:?} {end:?}");
    assert_eq!(since(m, meters(cx, &view)).renders, 1, "its one draw");
    assert!(!holding(cx, &view));
    heard(cx, w, &view, vec![idle()]);
    // The panel folded inside a hold (its place not laid out): none due
    // once the app next changes, and no draw; open past the hold's end,
    // idle revs.
    hold(cx);
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    assert!(bounds(cx, w, "right-live").is_none(), "the panel folded");
    view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    quiet_after(cx, "the panel folded");
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    assert!(bounds(cx, w, "right-live").is_some(), "the panel open");
    assert_eq!(needle(cx, &view).1, IDLE, "open past the hold's end: idle revs");
    heard(cx, w, &view, vec![idle()]);
    hold(cx);
    reattached(cx, w, &view);
    quiet_after(cx, "re-attached");
    hold(cx);
    detach(cx, w, &view);
    quiet_after(cx, "detached");
}

// ── Shady #145 round 3: a hold's end is drawn, whoever takes the clock ──

fn hold_at(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<std::time::Instant> {
    view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).hold_at())
}

/// Whole milliseconds on the clock to `at`, rounded up.
fn ms_to(cx: &mut TestAppContext, view: &Entity<AppView>, at: std::time::Instant) -> u64 {
    at.saturating_duration_since(clock(cx, view)).as_nanos().div_ceil(1_000_000) as u64
}

/// A call streams 1.5 s and a tool's start ends it: the needle holds its
/// rate (Full: eased there), its tick's last draw done, its draw due at the
/// hold's end.
fn held(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> f64 {
    heard(cx, w, view, vec![started(), response_start(), text(400)]);
    for _ in 0..6 {
        wait(cx, w, view, 250);
        heard(cx, w, view, vec![text(400)]);
    }
    heard(cx, w, view, vec![tool_result()]);
    while ticking(cx, view) || needle(cx, view).0 != needle(cx, view).1 {
        wait(cx, w, view, 50);
    }
    let (at, to) = needle(cx, view);
    assert!(to > crate::dial::IDLE * 2. && at == to && holding(cx, view), "held, settled, its draw due: {at} {to}");
    to
}

/// R2-P2-1: the app takes the clock to the hold's end (a change of its
/// own, nothing of the section's: its key and its place the same) before
/// the hold's timer has its turn. That app frame draws the needle off the
/// hold, the section's one draw (Off: at idle revs at once; Full: falling
/// slowly); no timer, tick or wake is left, the hold's timer never fires,
/// and the next same-key change draws nothing.
fn a_holds_end_is_drawn_whoever_takes_the_clock(cx: &mut TestAppContext, level: Level) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, level);
    let fired = hold_fires(cx, &view);
    let rate = held(cx, w, &view);
    let end = hold_at(cx, &view).expect("its end");
    let gens = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let s = &v.model.lives[v.panes.cur.live].stats;
            (s.rev, s.pace.rev, v.stats_ui)
        })
    };
    let (g, place, m) = (gens(cx), live_at(cx, &view), meters(cx, &view));
    view.read_with(cx, |v, _| v.fx.set_clock(end));
    view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    assert_eq!((gens(cx), live_at(cx, &view)), (g, place), "{level:?}: the section's key and place the same");
    assert_eq!(fired.get(), 0, "{level:?}: the hold's timer not yet run");
    assert_eq!(since(m, meters(cx, &view)).renders, 1, "{level:?}: the hold's end: the section's one draw");
    let (at, to) = needle(cx, &view);
    assert_eq!(to, IDLE, "{level:?}: off the hold: idle revs");
    if level == Level::Off {
        assert_eq!(at, IDLE, "Off: at once");
    } else {
        assert!(at > IDLE && at <= rate, "Full: falling slowly from the hold: {at} ({rate})");
    }
    assert!(!holding(cx, &view) && !ticking(cx, &view), "{level:?}: no timer, no tick");
    for _ in 0..30 {
        wait(cx, w, &view, 500);
    }
    assert_eq!(needle(cx, &view), (IDLE, IDLE), "{level:?}: settled at idle revs");
    let (m, wk) = (meters(cx, &view), dial_wakes(cx, &view));
    view.update(cx, |_, cx| cx.notify());
    for _ in 0..10 {
        wait(cx, w, &view, 500);
    }
    let d = since(m, meters(cx, &view));
    assert_eq!(
        (d.renders, d.ticks, dial_wakes(cx, &view) - wk),
        (0, 0, 0),
        "{level:?}: at idle revs, a change of the app's: nothing: {d:?}"
    );
    assert_eq!(fired.get(), 0, "{level:?}: the hold's timer never fired");
}

#[gpui_kit::test]
fn a_holds_end_is_drawn_whoever_takes_the_clock_off(cx: &mut TestAppContext) {
    a_holds_end_is_drawn_whoever_takes_the_clock(cx, Level::Off);
}

#[gpui_kit::test]
fn a_holds_end_is_drawn_whoever_takes_the_clock_full(cx: &mut TestAppContext) {
    a_holds_end_is_drawn_whoever_takes_the_clock(cx, Level::Full);
}

/// The hold's timer drawn by its own clock (round 2's mutant 13): its
/// end's draw at the end, then a same-key change of the app's draws
/// nothing more (what the timer drew is what the section's key says).
#[gpui_kit::test]
fn the_holds_own_draw_is_its_last(cx: &mut TestAppContext) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, Level::Off);
    let fired = hold_fires(cx, &view);
    held(cx, w, &view);
    let end = hold_at(cx, &view).expect("its end");
    let m = meters(cx, &view);
    let ms = ms_to(cx, &view, end);
    wait(cx, w, &view, ms);
    assert_eq!((fired.get(), needle(cx, &view).1, since(m, meters(cx, &view)).renders), (1, IDLE, 1), "its timer's one draw");
    let m = meters(cx, &view);
    view.update(cx, |_, cx| cx.notify());
    settle(cx, w, 8);
    assert_eq!(since(m, meters(cx, &view)).renders, 0, "drawn: the app's next change draws nothing");
}

/// Round 2's mutant 13: the hold's timer is set by the clock, never by the
/// section's instant. Its tick's last draw done, the clock goes a second on
/// before the timer is armed (a busy UI between the two): its draw is
/// still at the hold's end, not a second after it.
#[gpui_kit::test]
fn the_holds_draw_is_at_its_end_however_late_it_is_armed(cx: &mut TestAppContext) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, Level::Off);
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    for _ in 0..6 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    heard(cx, w, &view, vec![tool_result()]);
    assert!(ticking(cx, &view), "its tick's last draw to come");
    let end = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.pace.hold_end()).expect("held");
    let late = std::time::Duration::from_secs(1);
    let armed = std::rc::Rc::new(std::cell::Cell::new(true));
    view.update(cx, |v, cx| {
        let (fx, armed) = (v.fx.clone(), armed.clone());
        v.rail_stats.as_ref().expect("the section's view").update(cx, |s, _| {
            s.step = Some(std::rc::Rc::new(move |step| {
                if step == crate::rail_stats::Step::Ticked && armed.replace(false) {
                    fx.set_clock(fx.clock() + late);
                }
            }));
        });
    });
    let mut fell = None;
    for _ in 0..80 {
        wait(cx, w, &view, 50);
        if fell.is_none() && needle(cx, &view).1 == IDLE {
            fell = Some(clock(cx, &view));
        }
    }
    assert!(!armed.get(), "its tick's last draw came");
    let fell = fell.expect("idle revs");
    let after = fell.saturating_duration_since(end);
    assert!(fell >= end && after <= std::time::Duration::from_millis(100), "at its end, not later: {after:?} after it");
}

/// Round 2's mutant 23: a call paused till its tick stopped (its hold's
/// draw due) goes on before its rate's window resets, and a tool's start
/// ends it, in one batch of the app's (no tick starts for it). Its hold's
/// draw moves to the new end at once: no timer fires at the old one (no
/// wake inside the hold), and its one draw is at the new end.
#[gpui_kit::test]
fn a_call_going_on_moves_its_holds_end(cx: &mut TestAppContext) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, Level::Off);
    let fired = hold_fires(cx, &view);
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    for _ in 0..6 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    let last = clock(cx, &view);
    while ticking(cx, &view) {
        wait(cx, w, &view, 50);
    }
    let old = hold_at(cx, &view).expect("gone still: its draw due");
    let paused = clock(cx, &view).duration_since(last).as_millis() as u64;
    assert!(paused < 1250, "{paused} ms");
    wait(cx, w, &view, 1250 - paused);
    heard(cx, w, &view, vec![text(400), tool_result()]);
    assert!(!ticking(cx, &view), "the call ended in the batch: no tick");
    let end = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.pace.hold_end()).expect("held");
    assert!(end > old, "a later hold");
    assert_eq!(hold_at(cx, &view), Some(end), "its draw at the new end, at once");
    let (m, rate) = (meters(cx, &view), needle(cx, &view).1);
    let ms = ms_to(cx, &view, end);
    wait(cx, w, &view, ms - 1);
    assert!(clock(cx, &view) > old, "past the old end");
    assert_eq!((fired.get(), since(m, meters(cx, &view)).renders, needle(cx, &view).1), (0, 0, rate), "held: no timer fired, no draw");
    wait(cx, w, &view, 1);
    assert_eq!((fired.get(), since(m, meters(cx, &view)).renders, needle(cx, &view).1), (1, 1, IDLE), "at the new end: its one draw");
}

/// The cache's headline for every answer (NOTES §5): WARM with its
/// countdown, `left of 1h` and the drain's share; WARM without a count;
/// COLD expired (`ttl 1h`) or uncached; `—` and the reason otherwise:
/// may have expired (amber), no reading yet, can't tell, couldn't check,
/// the daemon's own reason.
#[test]
fn the_cache_headline_maps_every_answer() {
    use crate::warm::{Expiry, Moment, Tone, Word, headline};
    let now = Moment::now();
    let e = |v: Value| Expiry::new(synaps_client::decode_query_reply(&v), now);
    let h = headline(Some(&e(warm_answer())), true, now);
    assert_eq!((h.word, h.lead.as_deref(), h.of.as_deref()), (Word::Warm, Some("31m"), Some("left of 1h")));
    assert!((h.drain.unwrap() - 31. / 60.).abs() < 0.01 && h.why.is_none());
    // 1h asked, 5m proved: both, once; the tooltip says what it means.
    let h =
        headline(Some(&e(json!({"state": "warm", "warm_for_secs": 120, "proof_ttl_secs": 300, "requested_ttl_secs": 3600}))), true, now);
    assert_eq!((h.lead.as_deref(), h.of.as_deref()), (Some("2:00"), Some("left · ttl 5m of 1h")));
    assert!(h.tip.is_some_and(|t| t.contains("1h asked; counted as 5m")));
    let h = headline(Some(&e(json!({"state": "warm"}))), true, now);
    assert_eq!((h.word, h.lead.as_deref(), h.drain), (Word::Warm, Some("warm"), None));
    let h = headline(Some(&e(cold_answer())), true, now);
    assert_eq!((h.word, h.lead.as_deref(), h.of.as_deref()), (Word::Cold, Some("expired"), Some("ttl 1h")));
    let h = headline(Some(&e(json!({"state": "cold", "reason": "uncached"}))), true, now);
    assert_eq!((h.word, h.why), (Word::Cold, Some(("no cached prefix".into(), Tone::Dim))));
    let h = headline(Some(&e(json!({"state": "unknown", "reason": "may_have_expired"}))), true, now);
    assert_eq!((h.word, h.why), (Word::Unknown, Some(("may have expired".into(), Tone::Warn))));
    let h = headline(Some(&e(json!({"state": "unknown", "reason": "no_matching_request"}))), true, now);
    assert_eq!((h.word, h.why.map(|w| w.0)), (Word::Unknown, Some("no matching request".into())));
    let h = headline(Some(&e(json!({"state": "unknown"}))), true, now);
    assert_eq!(h.why.map(|w| w.0), Some("no reading yet".into()));
    assert_eq!(headline(None, true, now).why.map(|w| w.0), Some("no reading yet".into()));
    let h = headline(None, false, now);
    assert_eq!((h.word, h.why.map(|w| w.0), h.tip.is_some()), (Word::Unknown, Some("can't tell".into()), true));
    let h = headline(Some(&e(json!({"error": {"code": "internal", "message": "boom"}}))), true, now);
    assert_eq!((h.word, h.why.map(|w| w.0)), (Word::Unknown, Some("couldn't check (internal: boom)".into())));
    // From a daemon not asked, nothing it said before: `—`.
    assert_eq!(headline(Some(&e(warm_answer())), false, now).word, Word::Unknown);
    // A warm countdown run out reads may have expired, not cold.
    let old = Expiry::new(synaps_client::decode_query_reply(&json!({"state": "warm", "warm_for_secs": 0, "proof_ttl_secs": 300})), now);
    assert_eq!(headline(Some(&old), true, now).word, Word::Unknown);
}

/// The plate: WARM in the accent, washed; COLD in ink; the flip one
/// 320 ms wipe at Full (the wash going, then the lamp out), never again;
/// at Off at once. A first sight never wipes.
fn the_cache_flips_once(cx: &mut TestAppContext, level: Level) {
    let (w, view) = quiet_at(cx, (1440., 1400.), level);
    cache_says(cx, w, &view, warm_answer(), "auto");
    assert!(has(cx, w, "right-cache-state Warm".into()) && has(cx, w, "right-cache-wash 1.00".into()), "{level:?}: WARM, washed");
    // The control: the app's frames in 2 s before the flip (at Full the
    // demo's own: its beats paint on the layer, and the app draws now and
    // then, its countdowns' steps; at Off none).
    wait(cx, w, &view, 1000);
    let m = meters(cx, &view);
    wait(cx, w, &view, 2000);
    let before = since(m, meters(cx, &view));
    assert!(before.frames <= 2, "{level:?}: the control at rest: {before:?}");
    let left = has(cx, w, "right-cache-left 31m".into()) || has(cx, w, "right-cache-left 30m".into());
    assert!(left && has(cx, w, "right-cache-drain 12".into()), "{level:?}: 31m of 1h");
    cache_says(cx, w, &view, cold_answer(), "off");
    assert!(has(cx, w, "right-cache-state Cold".into()), "{level:?}: COLD");
    if level == Level::Full {
        let mid = (0..10).find_map(|_| {
            wait(cx, w, &view, 40);
            (!has(cx, w, "right-cache-wash 1.00".into()) && !has(cx, w, "right-cache-wash 0.00".into())).then_some(())
        });
        assert!(mid.is_some(), "the wash wipes off over time");
    }
    wait(cx, w, &view, 400);
    assert!(has(cx, w, "right-cache-wash 0.00".into()), "{level:?}: wiped off");
    assert!(has(cx, w, "right-cache-left expired".into()), "{level:?}: expired");
    let m = meters(cx, &view);
    wait(cx, w, &view, 2000);
    // One wipe, then still: the same 2 s draw the app no more than
    // before the flip (a pulse, the plate's motion asking frames, draws
    // it every frame: 120).
    let after = since(m, meters(cx, &view));
    assert!(after.frames <= before.frames, "{level:?}: no pulse after the wipe: {after:?}, before the flip {before:?}");
    if level == Level::Off {
        assert_eq!((after.frames, after.paints, after.clock), (0, 0, 2), "Off: nothing draws or paints but the clock");
    }
}

#[gpui_kit::test]
fn the_cache_flips_once_full(cx: &mut TestAppContext) {
    the_cache_flips_once(cx, Level::Full);
}

#[gpui_kit::test]
fn the_cache_flips_once_off(cx: &mut TestAppContext) {
    the_cache_flips_once(cx, Level::Off);
}

/// The quad painted at `b` (the thumb), its fill.
#[cfg(unix)]
fn fill_at(cx: &mut TestAppContext, w: AnyWindowHandle, b: Bounds<Pixels>) -> Option<gpui_kit::Hsla> {
    let r = crate::beat::scene::rect([f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)]);
    crate::beat::scene::quads(cx, w)
        .into_iter()
        .filter(|q| crate::beat::scene::same(q.bounds, r))
        .max_by_key(|q| q.rank)
        .and_then(|q| q.solid)
}

/// The panel's bar: 3 px and the neutral thumb at rest; 6 px and the dim
/// text under the pointer; the focus colour only while dragged. A drag
/// whose release its bar never heard (the panel folded under the press)
/// ends with the release: unfolded, the bar rests, neutral (Haseeb's
/// still of 2 Dec: the dragged colour, nothing dragged).
#[cfg(unix)]
#[gpui_kit::test]
fn the_panels_bar_rests_neutral(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1440., 700.), Level::Off);
    let p = view.read_with(cx, |_, cx| crate::theme::palette(cx));
    let (vp, _) = panel(cx, &view);
    wheel(cx, w, vp.center(), 30.);
    let t = thumb(cx, w, &view).expect("the pointer over the panel: shown");
    assert_eq!(t.size.width, px(crate::scrollbar::SLIM_THIN), "3 px at rest: {t:?}");
    assert_eq!(fill_at(cx, w, t), Some(p.thumb_ch), "neutral at rest");
    let near = point(vp.right() - px(8.), t.center().y);
    mouse(cx, w, near, false);
    let t = thumb(cx, w, &view).expect("shown");
    assert_eq!(t.size.width, px(crate::scrollbar::SLIM_WIDE), "6 px within 14 px of the edge: {t:?}");
    assert_eq!(fill_at(cx, w, t), Some(p.dim_ch), "the dim text under the pointer");
    let on = point(t.center().x, t.center().y);
    button(cx, w, on, true, false);
    let t = thumb(cx, w, &view).expect("shown");
    assert_eq!(fill_at(cx, w, t), Some(p.focus_ch), "the focus colour while dragged");
    button(cx, w, on, false, false);
    assert!(!view.read_with(cx, |v, _| v.bars.right.bar.dragging()), "let go");
    // Pressed, then the panel folds under it: its bar is not painted when
    // the button comes up.
    let t = thumb(cx, w, &view).expect("shown");
    button(cx, w, t.center(), true, false);
    assert!(view.read_with(cx, |v, _| v.bars.right.bar.dragging()));
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    button(cx, w, point(px(600.), px(300.)), false, false);
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    assert!(!view.read_with(cx, |v, _| v.bars.right.bar.dragging()), "the release ended the drag its bar never heard");
    wheel(cx, w, vp.center(), 10.);
    let t = thumb(cx, w, &view).expect("shown");
    assert_eq!((t.size.width, fill_at(cx, w, t)), (px(crate::scrollbar::SLIM_THIN), Some(p.thumb_ch)), "at rest again: thin, neutral");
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
    let layer = |cx: &mut TestAppContext| view.read_with(cx, |v, _| (v.fx.dial_paints.get(), v.fx.layer_paints.get()));
    let run = |cx: &mut TestAppContext, name: &str, stream: bool| {
        if stream {
            heard(cx, w, &view, vec![started()]);
        }
        let (m0, n0, c0, t0, l0) = (meters(cx, &view), ns(cx), cpu_ns(), std::time::Instant::now(), layer(cx));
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
        let l = layer(cx);
        let (dial, layered) = (l.0 - l0.0, l.1 - l0.1);
        if stream {
            heard(cx, w, &view, vec![idle()]);
        }
        println!(
            "BENCH live {name}: 10 s simulated; section renders {} ({:.1}/s), ticks {}, render time {:.3} ms total ({:.1} µs each); app frames {}; window paints {}; layer paints {layered} (needle {dial}); transcript rows built {}; CPU {:.0} ms (wall {:.0} ms)",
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

// ── GT: the brightness, the peak's plate ────────────────────────────

/// The dial's level and light as it stands: a turn's brightness, and how
/// far the ticks are lit.
fn lit(cx: &mut TestAppContext, view: &Entity<AppView>) -> (bool, f64) {
    view.read_with(cx, |v, cx| {
        let b = v.rail_stats.as_ref().unwrap().read(cx).drive().bake(v.fx.clock());
        (b.on, b.light)
    })
}

#[gpui_kit::test]
fn a_tool_pause_keeps_the_dial_bright_full(cx: &mut TestAppContext) {
    a_tool_pause_keeps_the_dial_bright(cx, Level::Full);
}

#[gpui_kit::test]
fn a_tool_pause_keeps_the_dial_bright_off(cx: &mut TestAppContext) {
    a_tool_pause_keeps_the_dial_bright(cx, Level::Off);
}

/// Haseeb 12-04, in the window: a call streams, ends, a tool runs (the
/// needle holds, then idle revs), the next call's first token waits:
/// throughout, the dial at a turn's brightness and the ticks lit behind
/// the needle; the turn ends: it dims, the ticks go out with the needle.
fn a_tool_pause_keeps_the_dial_bright(cx: &mut TestAppContext, level: Level) {
    use crate::dial::IDLE;
    let (w, view) = quiet(cx, level);
    // The demo's turn runs (idle revs): over, then dim and dark.
    heard(cx, w, &view, vec![idle()]);
    wait(cx, w, &view, 8000);
    assert_eq!(lit(cx, &view), (false, 0.), "{level:?}: no turn: dim, dark");
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 2000);
    assert!(lit(cx, &view).0, "{level:?}: the turn's start: bright");
    heard(cx, w, &view, vec![response_start(), text(400)]);
    for _ in 0..8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    let (on, light) = lit(cx, &view);
    assert!(on && light > IDLE * 2., "{level:?}: streaming: {light}");
    heard(cx, w, &view, vec![usage(900), tool_result()]);
    let mut t = 0;
    while t < crate::pace::HOLD.as_millis() as u64 + 8000 {
        wait(cx, w, &view, 250);
        t += 250;
        let (on, light) = lit(cx, &view);
        let (shown, _) = needle(cx, &view);
        assert!(on, "{level:?}: {t} ms into the tool's run: bright");
        assert!(light >= IDLE - 1e-9 && light <= shown + 1e-9, "{level:?}: {t} ms: lit behind the needle: {light} ({shown})");
    }
    assert_eq!(needle(cx, &view), (IDLE, IDLE), "{level:?}: idle revs");
    heard(cx, w, &view, vec![response_start()]);
    wait(cx, w, &view, 300);
    assert!(lit(cx, &view).0 && lit(cx, &view).1 >= IDLE - 1e-9, "{level:?}: waiting for the next call's first token");
    heard(cx, w, &view, vec![idle()]);
    assert!(!lit(cx, &view).0, "{level:?}: the turn done: dim");
    wait(cx, w, &view, 8000);
    assert_eq!(lit(cx, &view), (false, 0.), "{level:?}: out with the needle");
}

/// A new peak in the window: the call that beats the model's peak says
/// `PEAK n` on the unit plate for [`crate::dial::PLATE`], and the plate
/// goes back to its unit on its own draw (no event needed); a first call,
/// or a slower one, says nothing.
#[gpui_kit::test]
fn a_new_peak_says_so_on_the_plate(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let peak_shown = |cx: &mut TestAppContext| has(cx, w, "dial-peak PEAK 1000.0".into()) || has(cx, w, "dial-peak PEAK 500.0".into());
    let unit = |cx: &mut TestAppContext| format!("dial-unit {}", crate::dial::scale(dial_top(cx, &view), false).unit_text());
    heard(cx, w, &view, vec![started()]);
    wait(cx, w, &view, 1000);
    call(cx, w, &view);
    let u = unit(cx);
    assert!(!peak_shown(cx) && has(cx, w, u.clone()), "a first call: nothing beaten: {u}");
    heard(cx, w, &view, vec![idle()]);
    wait(cx, w, &view, 3000);
    // A faster call (1,000 a second).
    heard(cx, w, &view, vec![started(), response_start(), text(800)]);
    for _ in 0..4 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(800)]);
    }
    heard(cx, w, &view, vec![usage(1000), tool_result()]);
    assert!(has(cx, w, "dial-peak PEAK 1000.0".into()), "the new peak, on the plate");
    wait(cx, w, &view, crate::dial::PLATE.as_millis() as u64 + 100);
    let u = unit(cx);
    assert!(!peak_shown(cx) && has(cx, w, u.clone()), "two seconds, then the unit again: {u}");
}

/// The odometer rolls once when whose rate it reads changes (to live; live
/// → the call's measured rate: `≈` and the accent go with the old line),
/// at Full only; within one source its digits step (no roll while a call
/// streams on at a rate that moves); Off: none.
fn the_odometer_rolls_when_its_source_changes(cx: &mut TestAppContext, level: Level) {
    let (w, view) = quiet(cx, level);
    let roll = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).roll());
    let live = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).odo())
            .filter(|(_, src)| *src == "live")
            .map(|(o, _)| o.text().to_string())
    };
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    let (mut rolls, mut read) = (Vec::new(), Vec::new());
    // The rate climbs as it streams: the live number changes each beat.
    for k in 1..=8 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400 + 120 * k)]);
        if let Some(at) = roll(cx).map(|r| r.at)
            && !rolls.contains(&at)
        {
            rolls.push(at);
        }
        if let Some(t) = live(cx).filter(|t| !read.contains(t)) {
            read.push(t);
        }
    }
    assert!(read.len() >= 3, "{level:?}: the live number moves: {read:?}");
    let n = if level == Level::Full { 1 } else { 0 };
    assert_eq!(rolls.len(), n, "{level:?}: to live once, then its digits step: {read:?}");
    assert_eq!(roll(cx), None, "{level:?}: streaming on: no roll");
    assert!(has(cx, w, "live-speed-est".into()), "live: an estimate");
    let wakes = view.read_with(cx, |v, _| v.fx.dial_wakes.get());
    let odo = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).odo());
    let (o0, m0) = (odo(cx), meters(cx, &view));
    // Its real rate (1,000 over its 2 s) other than the live estimate's 400.
    heard(cx, w, &view, vec![usage(1000), tool_result()]);
    let d = since(m0, meters(cx, &view));
    let why = format!("{:?} → {:?}, {d:?}", o0, odo(cx));
    match (level, roll(cx)) {
        (Level::Full, Some(r)) => {
            assert!(r.from.est && !r.to.est && r.from.text() != r.to.text(), "live → last call: {r:?}");
            assert!(!has(cx, w, "live-speed-est".into()), "the `≈` the layer's line");
            wait(cx, w, &view, 300);
            assert!(view.read_with(cx, |v, _| v.fx.dial_wakes.get()) > wakes, "the layer rolled it");
        }
        (Level::Off, None) => {}
        (level, r) => panic!("{level:?}: {r:?}; {why}"),
    }
}

#[gpui_kit::test]
fn the_odometer_rolls_when_its_source_changes_full(cx: &mut TestAppContext) {
    the_odometer_rolls_when_its_source_changes(cx, Level::Full);
}

#[gpui_kit::test]
fn the_odometer_rolls_when_its_source_changes_off(cx: &mut TestAppContext) {
    the_odometer_rolls_when_its_source_changes(cx, Level::Off);
}

// ── Grid: the CONTEXT meter ─────────────────────────────────────────

/// The Grid context meter under the dial (main's order, Haseeb 12-04
/// 04:06): NOW's title, the dial, then CONTEXT's title, its hero, the
/// grid (one cell a per cent: the demo's 92.2k of 200k lights 46), its
/// numerals and the breakdown's toggle.
#[gpui_kit::test]
fn the_meter_is_under_the_dial(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let b = |cx: &mut TestAppContext, sel: &str| bounds(cx, w, sel).unwrap_or_else(|| panic!("{sel} drawn"));
    let width = view.read_with(cx, |v, _| v.stats_slot.of().expect("laid out").2);
    let r = crate::dial::Geo::of(width).r;
    let dial = format!("live-dial top {} r {r}", dial_top(cx, &view));
    let (now, odo, ctx) = (b(cx, "live-head"), b(cx, &dial), b(cx, "context-head"));
    let (hero, meter, toggle) = (b(cx, "context-hero"), b(cx, "context-meter 46"), b(cx, "live-parts-toggle"));
    assert!(now.bottom() <= odo.top() && odo.bottom() < ctx.top(), "NOW and its dial first: {now:?} {odo:?} {ctx:?}");
    assert!(ctx.bottom() <= hero.top() && hero.bottom() <= meter.top() && meter.bottom() <= toggle.top(), "{hero:?} {meter:?}");
    for n in ["0", "50k", "100k", "150k", "200k"] {
        let x = b(cx, &format!("context-numeral {n}"));
        assert!(x.top() >= meter.top() && x.bottom() <= meter.bottom() + px(0.5), "{n}: in the meter's box");
    }
    let g = crate::rail_stats::meter_grid(width);
    assert_eq!((f32::from(meter.size.width), f32::from(meter.size.height)), (g.span, g.h));
}

/// A compaction: the context not measured, the meter reads `—` and
/// `not measured`, nothing lit, the history's estimate outlined, an ink
/// mark where it stood (46 cells); the next measured call lights real
/// cells and the mark goes.
#[gpui_kit::test]
fn a_compaction_empties_the_meter_and_marks_where_it_stood(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    let fill = |cx: &mut TestAppContext| view.read_with(cx, |v, cx| v.rail_stats.as_ref().unwrap().read(cx).meter_fill().0.expect("drawn"));
    assert_eq!((fill(cx).lit, fill(cx).est, fill(cx).stood), (46, 0, None));
    let (_, sid) = attachment(cx, &view);
    heard(
        cx,
        w,
        &view,
        vec![json!({"ev": "compaction_applied", "previous_session_id": sid, "session_id": sid, "chains_advanced": [], "msg_count": 3})],
    );
    for sel in ["context-pct —", "context-count not measured", "context-meter 0"] {
        assert!(has(cx, w, sel.into()), "{sel}");
    }
    let f = fill(cx);
    assert!(f.lit == 0 && f.est > 0 && f.stood == Some(46), "{f:?}");
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    wait(cx, w, &view, 600);
    heard(cx, w, &view, vec![text(400), usage(300), idle()]);
    let f = fill(cx);
    assert!(f.lit == 47 && f.est == 0 && f.stood.is_none(), "measured again: {f:?}");
    assert!(has(cx, w, "context-meter 47".into()));
    let before = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.context_before);
    assert_eq!(before, None, "measured again: where it stood is let go");
}

/// A compaction, as the daemon says it.
fn compacted(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    let (_, sid) = attachment(cx, view);
    heard(
        cx,
        w,
        view,
        vec![json!({"ev": "compaction_applied", "previous_session_id": sid, "session_id": sid, "chains_advanced": [], "msg_count": 3})],
    );
}

/// A drain through the beat layer at Full (Shady #156 P2-01, P2-02), from
/// `lit` cells to `est` outlined: a first compaction gives the history's
/// estimate, the window is set to make it `est` cells, a call measures
/// `lit`, then the compaction under test (`est`: 1 exactly, or over 21:
/// the history grew by the call). The layer wakes for under 1.4 s
/// from it, then never; the section is not drawn again (what moved stays
/// the layer's), and the layer's last paint is the outlines alone, as it
/// paints still: no old cell lit.
fn a_drain_ends_on_the_estimate(cx: &mut TestAppContext, lit: u64, est: u64) {
    let (w, view) = quiet(cx, Level::Full);
    compacted(cx, w, &view);
    wait(cx, w, &view, 3000);
    let e = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].stats.breakdown().sum);
    assert!(e > 1_000, "the history's estimate: {e}");
    let win = e * 100 / est;
    view.update(cx, |v, _| {
        let live = v.panes.cur.live;
        v.model.lives[live].stats.view.as_mut().expect("the session's runtime").context_window = win;
    });
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    wait(cx, w, &view, 600);
    let used = json!({"ev": "stream", "event": {"kind": "session", "session": "usage", "input_tokens": win * lit / 100 + win / 1000,
        "output_tokens": 300, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}});
    heard(cx, w, &view, vec![text(400), used, idle()]);
    wait(cx, w, &view, 3000);
    let state = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, cx| {
            let s = v.rail_stats.as_ref().unwrap().read(cx);
            let (f, moving) = s.meter_fill();
            let f = f.expect("drawn");
            (f.lit, f.est, moving, s.renders, v.fx.meter_wakes.get())
        })
    };
    let (l0, _, _, _, _) = state(cx);
    assert_eq!(l0 as u64, lit, "measured: {lit} cells");
    compacted(cx, w, &view);
    let (l1, e1, moving, r1, w1) = state(cx);
    assert!(l1 == 0 && moving, "a drain: {l1} lit, moving {moving}");
    assert!(e1 == est as usize || (est > 21 && e1 > 21), "{e1} outlined for {est}");
    let (mut last, mut wakes) = (0, w1);
    for i in 1..=50 {
        wait(cx, w, &view, 50);
        let n = state(cx).4;
        if n > wakes {
            (last, wakes) = (i * 50, n);
        }
    }
    assert!(wakes > w1 && last <= 1400, "{lit} → {e1}: the layer woke {} times, the last {last} ms in", wakes - w1);
    let (_, _, moving, r2, _) = state(cx);
    assert!(moving && r2 == r1, "no draw of the section since: {} renders", r2 - r1);
    let (site, paint) = view.read_with(cx, |v, _| (v.fx.meter.get(), v.fx.meter_last.borrow().clone()));
    let site = site.expect("the meter's layer");
    let mut r = crate::spinner::Recorder::new(1.);
    site.still(&mut r);
    assert_eq!(paint, r.prims, "its last paint as it paints still");
    let quads = paint.iter().filter(|q| matches!(q, crate::spinner::Prim::Quad(..))).count();
    assert_eq!(quads, 2 * e1, "{lit} → {e1}: the outlines alone, no old cell lit: {paint:?}");
}

#[gpui_kit::test]
fn a_small_drain_ends_on_the_estimate(cx: &mut TestAppContext) {
    a_drain_ends_on_the_estimate(cx, 2, 1);
}

#[gpui_kit::test]
fn a_large_drain_ends_on_the_estimate(cx: &mut TestAppContext) {
    a_drain_ends_on_the_estimate(cx, 80, 64);
}

/// The meter's layer at Full: a call streaming with no context change
/// wakes nothing; the call's end (its prompt measured: 47 cells for 46)
/// prints the new cell in one short burst (under 1.4 s), then still: no
/// wake at rest or into the next turn.
#[gpui_kit::test]
fn the_meter_wakes_only_in_its_burst(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Full);
    let wakes = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.meter_wakes.get());
    let w0 = wakes(cx);
    heard(cx, w, &view, vec![started(), response_start(), text(400)]);
    for _ in 0..12 {
        wait(cx, w, &view, 250);
        heard(cx, w, &view, vec![text(400)]);
    }
    assert_eq!(wakes(cx), w0, "streaming, the context the same: no wake");
    let fill = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, cx| {
            let (f, m) = v.rail_stats.as_ref().unwrap().read(cx).meter_fill();
            (f.map(|f| (f.lit, f.est)), m, v.model.lives[v.panes.cur.live].stats.context)
        })
    };
    let (f0, m0) = (fill(cx), meters(cx, &view));
    // Its Usage plausible for what streamed (5,200 bytes): its prompt measured.
    heard(cx, w, &view, vec![usage(1300), tool_result()]);
    let (f1, d) = (fill(cx), since(m0, meters(cx, &view)));
    assert!(f1.1, "a print: {f0:?} → {f1:?}, {d:?}");
    wait(cx, w, &view, 1400);
    let burst = wakes(cx) - w0;
    assert!((4..=45).contains(&burst), "one short burst: {burst} wakes");
    let w1 = wakes(cx);
    for _ in 0..12 {
        wait(cx, w, &view, 250);
    }
    heard(cx, w, &view, vec![idle()]);
    wait(cx, w, &view, 3000);
    assert_eq!(wakes(cx), w1, "then still");
}
