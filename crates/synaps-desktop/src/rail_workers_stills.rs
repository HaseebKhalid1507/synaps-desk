//! Stills of the right panel's WORKERS ([`crate::rail_workers`]): the
//! test kit's window drawn for real (GPUI's headless app with this
//! platform's text system and its headless GPU renderer), the `--offline`
//! demo's idle session with a history of worker runs, Motion off, at
//! 1440 × 1500, the panel scrolled to the Session and Workers sections.
//! Each still is a PNG in `SYNAPS_STILLS` (default: `rail-workers-stills`
//! in the temp dir), in `default` (dark) and `paper` (light):
//!
//! - `workers-0`: no workers, the spend the session's alone (a whole
//!   history: none in this conversation);
//! - `workers-0-compacted`: none since a compaction, and what the history
//!   no longer covers;
//! - `workers-3`: a completed run, a timed-out one and a running one;
//! - `workers-12`: twelve, a resumed worker's chain among them (opened),
//!   an unpriced run, a timed-out, a failed and a running one, past four
//!   under `+N more`;
//! - `workers-12-all`: the same, every run shown, the panel at its end;
//! - `workers-partial`: two chains whose sums are partial (a run that
//!   reported no usage; a resumed run still running): `≥`, and what each
//!   lacks.
//!
//! `cargo test -p synaps-desktop --features stills -- rail_workers_stills::`

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, point, px, size};
use serde_json::{Value, json};

use crate::app::AppView;

fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer)
}

fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        let d = std::time::Duration::from_millis(50);
        cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
        cx.advance_clock(d);
        cx.run_until_parked();
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn theme(cx: &mut gpui_kit::App, name: &str) {
    Theme::change(if name == "paper" { ThemeMode::Light } else { ThemeMode::Dark }, None, cx);
    let (theme, raw, _, _) = crate::theme::resolve_theme(Some(name), None, None, None, None);
    let text = crate::theme::Panels::default().text_size;
    crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
}

fn open(cx: &mut HeadlessAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::fonts::register(cx);
        theme(cx, "default");
        crate::app::bind_keys(cx);
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
        crate::motion::Level::apply(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(1500.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a window")
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    view.update(cx, |v, cx| {
        let open = crate::app::Open::Attach { session_id: crate::demo::IDLE_CPU.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    (window, view)
}

fn usage(input: u64, output: u64, read: u64, write: u64, cost: Option<f64>) -> Value {
    let mut u = json!({"requests": 9, "input_tokens": input, "output_tokens": output, "cache_read_tokens": read,
        "cache_write_tokens": write, "context_tokens": input + read + write});
    if let Some(c) = cost {
        u["cost_usd"] = json!(c);
    }
    u
}

/// A completion's history message.
fn done(n: u64, name: &str, status: &str, secs: f64, from: Option<&str>, u: Option<Value>) -> Value {
    let mut d = json!({"handle_id": format!("sa_{n}"), "subagent_id": n, "agent_name": name, "status": status, "duration_secs": secs});
    if status == "timed_out" {
        d["error"] = json!("worker timed out");
    }
    if let Some(f) = from {
        d["resumed_from"] = json!(f);
    }
    if let Some(u) = u {
        d["usage"] = u;
    }
    let frame = json!({"ev": "external", "event": {"id": format!("e-{n}"), "source": {"source_type": "subagent", "name": name},
        "content": {"text": format!("Subagent '{name}' (sa_{n}) finished with status '{status}' after {secs:.1}s. Preview: done"),
            "content_type": "subagent_completion", "severity": "High", "data": d}}});
    let synaps_client::protocol::SessionEvent::External { event } = synaps_client::protocol::decode_event(&frame).unwrap() else {
        panic!()
    };
    json!({"role": "user", "content": event.form()})
}

/// A background worker started (its call and result), `sa_{n}`.
fn started(n: u64, name: &str) -> [Value; 2] {
    [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": format!("t{n}"), "name": "subagent_start", "input": {"agent": name, "task": "go"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("t{n}"),
            "content": format!("{{\"agent_name\":\"{name}\",\"handle_id\":\"sa_{n}\",\"status\":\"running\"}}")}]}),
    ]
}

/// The session on view re-attached with `messages` as its history, its own
/// spend $4.30; `running`: the worker rows heard after.
fn history(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>, running: &[(u64, &str, f64)]) {
    view.update(cx, |v, cx| {
        // Each still its own session's workers: the tray's list keeps a
        // running worker across a re-attach of the same session, the
        // ledger its runs across one of the same conversation.
        let live = v.panes.cur.live;
        v.model.lives[live].stats.subagents = Default::default();
        v.model.lives[live].stats.workers = Default::default();
        let l = &v.model.lives[live];
        let (seq, sid) = (l.attachment().expect("attached"), l.active.as_ref().expect("a session").session_id.clone());
        let mut evs = crate::demo::attach(&sid, seq);
        evs.truncate(1);
        if let Some(synaps_client::Event::Attached { attached, reconnect, .. }) = evs.first_mut() {
            attached.conversation.api_messages = messages;
            attached.conversation.cost = 4.30;
            attached.conversation.tokens = json!({"input": 2_400, "output": 61_000, "cache_read": 3_400_000, "cache_creation": 120_000});
            *reconnect = true;
        }
        let mut all = vec![synaps_client::Event::Reattaching { attach_seq: seq, session_id: sid.clone(), reason: "stills".into() }];
        all.extend(evs);
        // The worker rows as the daemon sends them on attach (none: an empty
        // list, the last round's running worker gone).
        let rows: Vec<Value> = running
            .iter()
            .map(|(n, name, secs)| {
                json!({"subagent_id": n, "agent_name": name, "status": "running", "cancel_requested": false, "elapsed_secs": secs,
                    "finished_elapsed": null, "step": "reading", "tools": 4, "handle_id": format!("sa_{n}"), "model": "anthropic/claude-sonnet-4-5"})
            })
            .collect();
        let raw = json!({"ev": "subagent_rows", "rows": rows});
        let ev = synaps_client::protocol::decode_event(&raw).expect("rows");
        all.push(synaps_client::Event::session(seq, sid, 0, ev, Arc::new(raw)));
        v.apply_batch(all, cx);
        v.workers_ui = Default::default();
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, view);
}

/// The panel scrolled to its Session section.
fn to_session(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        v.bars.right.scroll.set_offset(point(px(0.), px(-560.)));
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, view);
}

fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, name: &str) -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("rail-workers-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    cx.capture_screenshot(w).expect("a still").save(&path).expect("the still written");
    eprintln!("STILL {}", path.display());
    path
}

/// Worker `sa_{from}` resumed as `sa_{n}` (its call and result).
fn resumed(n: u64, name: &str, from: u64) -> [Value; 2] {
    [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": format!("t{n}"), "name": "subagent_resume",
            "input": {"handle_id": format!("sa_{from}"), "instructions": "go on"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("t{n}"),
            "content": format!("{{\"agent_name\":\"{name}\",\"handle_id\":\"sa_{n}\",\"resumed_from\":\"sa_{from}\",\"status\":\"running\"}}")}]}),
    ]
}

/// Sums that are partial: a chain with a run that reported no usage (an
/// older daemon's), one resumed and running, and a resume whose run before
/// is nowhere here (compacted away).
fn partial() -> (Vec<Value>, Vec<(u64, &'static str, f64)>) {
    let mut h = started(1, "spike").to_vec();
    h.push(done(1, "spike", "timed_out", 5400.5, None, Some(usage(791, 29_850, 21_125_547, 39_896, Some(5.0248)))));
    h.extend(resumed(2, "spike", 1));
    h.push(done(2, "spike", "completed", 600.0, Some("sa_1"), None));
    h.extend(started(3, "scout"));
    h.push(done(3, "scout", "completed", 412.3, None, Some(usage(640, 18_200, 2_900_000, 41_000, Some(1.2734)))));
    h.push(done(5, "reviewer", "completed", 188.0, Some("sa_9"), Some(usage(420, 9_400, 1_800_000, 22_000, Some(0.42)))));
    h.extend(resumed(4, "scout", 3));
    (h, vec![(4, "scout", 95.)])
}

fn three() -> (Vec<Value>, Vec<(u64, &'static str, f64)>) {
    let mut h = vec![
        done(1, "scout", "completed", 412.3, None, Some(usage(640, 18_200, 2_900_000, 41_000, Some(1.2734)))),
        done(2, "spike", "timed_out", 5400.5, None, Some(usage(791, 29_850, 21_125_547, 39_896, Some(5.0248)))),
    ];
    h.extend(started(3, "shady"));
    (h, vec![(3, "shady", 318.)])
}

fn twelve() -> (Vec<Value>, Vec<(u64, &'static str, f64)>) {
    let p = |c| Some(usage(420, 9_400, 1_800_000, 22_000, Some(c)));
    // The spike chain's runs with their calls (a resume chains through
    // the call it resumed).
    let mut h = vec![done(1, "scout", "completed", 412.3, None, p(0.81))];
    h.extend(started(2, "spike"));
    h.push(done(2, "spike", "timed_out", 5400.5, None, Some(usage(791, 29_850, 21_125_547, 39_896, Some(5.0248)))));
    h.extend([
        done(3, "reviewer", "completed", 188.0, None, p(0.42)),
        done(4, "glm-scan", "completed", 96.4, None, Some(usage(31_000, 4_100, 0, 0, None))),
        done(5, "differ", "failed", 12.7, None, p(0.05)),
    ]);
    h.extend(resumed(6, "spike", 2));
    h.push(done(6, "spike", "completed", 2974.9, Some("sa_2"), Some(usage(682, 139_838, 30_655_219, 276_120, Some(10.3111)))));
    h.extend([
        done(7, "chrollo", "completed", 502.7, None, p(5.5586)),
        done(8, "archivist", "completed", 64.0, None, p(0.12)),
        done(9, "tester", "completed", 733.9, None, p(1.94)),
        done(10, "linter", "completed", 41.2, None, p(0.03)),
    ]);
    h.extend(resumed(11, "spike", 6));
    h.push(done(11, "spike", "completed", 1203.0, Some("sa_6"), p(2.9714)));
    h.extend(started(12, "sentry"));
    (h, vec![(12, "sentry", 77.)])
}

#[test]
fn rail_workers_stills() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    for name in ["default", "paper"] {
        cx.update(|cx| theme(cx, name));
        settle(&mut cx, w, &view);
        history(&mut cx, w, &view, vec![json!({"role": "user", "content": "hello"})], &[]);
        to_session(&mut cx, w, &view);
        shot(&mut cx, w, &format!("workers-0-{name}"));
        let summary = json!({"role": "user", "content": "<context-summary>\nEarlier: the parser, its tests.\n</context-summary>"});
        history(&mut cx, w, &view, vec![summary, json!({"role": "user", "content": "hello"})], &[]);
        to_session(&mut cx, w, &view);
        shot(&mut cx, w, &format!("workers-0-compacted-{name}"));
        let (h, r) = three();
        history(&mut cx, w, &view, h, &r);
        to_session(&mut cx, w, &view);
        shot(&mut cx, w, &format!("workers-3-{name}"));
        let (h, r) = twelve();
        history(&mut cx, w, &view, h, &r);
        // The spike chain opened.
        view.update(&mut cx, |v, cx| {
            v.workers_ui.open.insert("sa_2:e-2".into(), 1);
            cx.notify();
        });
        to_session(&mut cx, w, &view);
        shot(&mut cx, w, &format!("workers-12-{name}"));
        view.update(&mut cx, |v, cx| {
            v.workers_ui.more = 1;
            v.bars.right.scroll.set_offset(point(px(0.), px(-100_000.)));
            cx.notify();
        });
        cx.run_until_parked();
        settle(&mut cx, w, &view);
        shot(&mut cx, w, &format!("workers-12-all-{name}"));
        let said = cx.update(|cx| {
            let v = view.read(cx);
            let s = &v.model.lives[v.panes.cur.live].stats;
            (s.workers.runs().len(), crate::rail_workers::split(&s.workers.sum()))
        });
        eprintln!("SAID {name}: {said:?}");
        let (h, r) = partial();
        history(&mut cx, w, &view, h, &r);
        to_session(&mut cx, w, &view);
        shot(&mut cx, w, &format!("workers-partial-{name}"));
    }
}
