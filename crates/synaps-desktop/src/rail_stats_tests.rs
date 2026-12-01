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
        crate::rail_stats::Shown::of(s, v.fx.clock(), false)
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
/// panel's CONTEXT as in LIVE, and neither says no call was seen: after a
/// reconnect whose replay has no call (the control), and after a call
/// seen whole but ambiguous (two `Usage` before its end).
#[gpui_kit::test]
fn an_unmeasured_context_reads_the_same_in_both_sections(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    assert!(has(cx, w, "context-scale 92.2k of 200k tokens".into()), "the demo's call measured it");
    let (seq, sid) = attachment(cx, &view);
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
    let unmeasured = |cx: &mut TestAppContext, what: &str| {
        for sel in ["context-scale — of 200k tokens · not measured", "live-ctx — / 200k · not measured"] {
            assert!(has(cx, w, sel.into()), "{what}: {sel}");
        }
        assert!(!has(cx, w, "context-scale no model call seen yet".into()), "{what}: a call was seen");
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

/// LIVE laid out but out of the panel's view (Shady #129 R5): below it (a
/// short window, the panel at its top), above it (the panel at its end, the
/// breakdown open), and after the window grows and shrinks again, a
/// streaming call neither ticks nor draws it. Back in sight with no new
/// delta (the panel scrolled), it ticks from that frame.
#[gpui_kit::test]
fn live_out_of_sight_ticks_nothing(cx: &mut TestAppContext) {
    let (w, view) = quiet_at(cx, (1440., 360.), Level::Off);
    let sight = |cx: &mut TestAppContext| (live_at(cx, &view), panel(cx, &view).0);
    heard(cx, w, &view, vec![started()]);
    let (live, vp) = sight(cx);
    assert!(live.top() >= vp.bottom(), "below the panel's view: {live:?} {vp:?}");
    out_of_sight(cx, w, &view, "below");
    // In sight again between deltas: no delta since, it ticks.
    heard(cx, w, &view, vec![text(40)]);
    wheel(cx, w, vp.center(), f32::from(live.top() - vp.top()) + 40.);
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
    // The window tall: in sight; short again (the panel back at its top): out.
    heard(cx, w, &view, vec![text(40)]);
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1440.), px(2400.)));
    settle(cx, w, 8);
    assert!(ticking(cx, &view), "the window tall: in sight, it ticks");
    VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(px(1440.), px(360.)));
    settle(cx, w, 8);
    let mid = panel(cx, &view).0.center();
    wheel(cx, w, mid, -100_000.);
    let (live, vp) = sight(cx);
    assert!(live.top() >= vp.bottom(), "below again: {live:?} {vp:?}");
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
        assert!(f32::from(b.right()) <= f32::from(at.right()) - 24. + 0.5, "{sel}: {b:?} in {at:?}");
    }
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
    assert!(has(cx, w, "live-turn-note ended calls".into()), "the turn's figures: A's, said so");
    assert!(has(cx, w, "live-turn-in 1.2k".into()) && has(cx, w, "live-turn-out 500".into()));
    heard(cx, w, &view, vec![text(400)]);
    wait(cx, w, &view, 250);
    heard(cx, w, &view, vec![text(400)]);
    assert!(has(cx, w, "live-state streaming".into()) && has(cx, w, "live-calls 2".into()), "B streams");
    assert!(has(cx, w, "live-turn-note ended calls + ≈ open".into()), "OUT holds B's estimate");
    assert!(has(cx, w, format!("live-avg-key {}", label::ENDED_AVG)));
    captions_fit_narrow(cx, w, &view, &["live-turn-note ended calls + ≈ open"]);
    heard(cx, w, &view, vec![usage(100), idle()]);
    assert!(has(cx, w, "live-calls 2".into()), "B counted once");
    assert!(has(cx, w, format!("live-avg-key {}", label::TURN_AVG)), "the turn's");
    for note in ["ended calls", "ended calls + ≈ open"] {
        assert!(!has(cx, w, format!("live-turn-note {note}")), "the turn over: no caption");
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
    assert!(has(cx, w, "live-head".into()) && has(cx, w, "live-state waiting".into()));
    assert!(has(cx, w, "live-summary 250.0 tok/s last call".into()), "B waits: A's rate, said so");
    captions_fit_narrow(cx, w, &view, &["live-summary 250.0 tok/s last call"]);
    let (line, live) = (bounds(cx, w, "live-summary 250.0 tok/s last call").unwrap(), bounds(cx, w, "right-live").unwrap());
    let room = f32::from(live.size.width) - 48.;
    assert!(f32::from(line.size.width) < room, "whole, not cut short: {line:?} in {room}");
}

/// A prompt past the window (the window shrank under the last measured
/// one) reads its own share in LIVE, the CONTEXT section and the folded
/// panel's strip (R6-B); LIVE's bar stops full.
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
    let ctx = format!("live-ctx {} / 50.0k · {pct:.1}%", crate::stats::compact(c));
    assert!(has(cx, w, ctx.clone()), "{ctx}");
    assert!(has(cx, w, format!("context-pct {pct:.1}")), "the CONTEXT section's");
    let (bar, fill) = (bounds(cx, w, "live-bar").expect("the bar"), bounds(cx, w, "live-bar-fill").expect("its fill"));
    assert_eq!((fill.origin, fill.size.width), (bar.origin, bar.size.width), "full, no further");
    view.update(cx, |v, cx| v.toggle_panel(false, cx));
    settle(cx, w, 8);
    assert!(has(cx, w, format!("strip-pct {pct:.0}")), "the folded panel's strip");
}

/// COST is the daemon's whole spend, the keep-warm pings' in it (R6-E):
/// LIVE and the TOKENS section draw the same $0.35 of a snapshot whose
/// pings cost $0.25 of it, and both say so; with no pings' cost, no word.
#[gpui_kit::test]
fn cost_says_keep_warm_is_in_it(cx: &mut TestAppContext) {
    let (w, view) = quiet(cx, Level::Off);
    for sel in ["live-session-note cost incl. keep-warm", "tokens-note cost incl. keep-warm"] {
        assert!(!has(cx, w, sel.into()), "the demo's pings cost nothing: {sel}");
    }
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
    for sel in
        ["live-session-cost $0.35", "tokens-cost $0.35", "live-session-note cost incl. keep-warm", "tokens-note cost incl. keep-warm"]
    {
        assert!(has(cx, w, sel.into()), "{sel}");
    }
    captions_fit_narrow(cx, w, &view, &["live-session-note cost incl. keep-warm", "tokens-note cost incl. keep-warm"]);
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
