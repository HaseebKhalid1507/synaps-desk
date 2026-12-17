//! WORKERS in the right panel ([`crate::rail_workers`]), in the window:
//! the Session section's spend and tokens with the background workers'
//! added and the split said; a run heard live, then in the history, is
//! counted once; an unpriced run; nothing to list; a chain folded and
//! opened; a run that opens its view; past four, `+N more`.

use gpui_kit::{
    AnyWindowHandle, Entity, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, VisualTestContext,
};
use serde_json::{Value, json};

use super::answer_tests::{attachment, has, heard};
use super::{motion_level, open_at, settle, wait};
use crate::app::AppView;
use crate::motion::Level;

/// The demo's window, tall (the panel's sections all in sight), Motion
/// off, on the idle-CPU session (no workers of its own; the synthetic
/// transport, no client).
fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, (1440., 2400.), crate::theme::Panels::default().text_size);
    motion_level(cx, &view, Level::Off);
    view.update(cx, |v, cx| {
        v.client = None;
        let other = crate::app::Open::Attach { session_id: crate::demo::IDLE_CPU.into(), fallback: None, open: false };
        v.open_tab(other, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    for _ in 0..4 {
        wait(cx, w, &view, 500);
    }
    (w, view)
}

/// A completion's `Data`.
fn data(n: u64, name: &str, status: &str, secs: f64, from: Option<&str>, cost: Option<f64>) -> Value {
    let mut u = json!({"requests": 2, "input_tokens": 100, "output_tokens": 2_000, "cache_read_tokens": 50_000,
        "cache_write_tokens": 1_000, "context_tokens": 51_100});
    if let Some(c) = cost {
        u["cost_usd"] = json!(c);
    }
    let mut d = json!({"handle_id": format!("sa_{n}"), "subagent_id": n, "agent_name": name, "status": status,
        "duration_secs": secs, "usage": u});
    if let Some(f) = from {
        d["resumed_from"] = json!(f);
    }
    d
}

/// The live frame of completion `id`.
fn frame(id: &str, d: &Value) -> Value {
    let n = d["subagent_id"].as_u64().unwrap();
    json!({"ev": "external", "event": {
        "id": id, "timestamp": "2026-12-05T10:00:00Z",
        "source": {"source_type": "subagent", "name": d["agent_name"], "callback": null},
        "channel": null, "sender": null,
        "content": {"text": format!("Subagent '{}' (sa_{n}) finished with status '{}' after 1.0s. Call subagent_collect with handle_id \"sa_{n}\" to retrieve the full result. Preview: done",
            d["agent_name"].as_str().unwrap(), d["status"].as_str().unwrap()),
            "content_type": "subagent_completion", "severity": "High", "data": d, "disclosure": null},
        "expects_response": false, "reply_to": null}})
}

/// Its history message (the agent's form).
fn message(id: &str, d: &Value) -> Value {
    let synaps_client::protocol::SessionEvent::External { event } = synaps_client::protocol::decode_event(&frame(id, d)).unwrap() else {
        panic!()
    };
    json!({"role": "user", "content": event.form()})
}

/// A re-attach whose history is `messages`, the session's own spend `cost`.
fn attach_with(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>, cost: f64) {
    attach_to(cx, w, view, None, messages, vec![], cost);
}

/// The same, of journal `journal` (`None`: the demo's), its idle actor's
/// replay `replay` (the wire's events).
fn attach_to(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    journal: Option<&str>,
    messages: Vec<Value>,
    replay: Vec<Value>,
    cost: f64,
) {
    let (seq, sid) = attachment(cx, view);
    let mut evs = crate::demo::attach(&sid, seq);
    evs.truncate(1);
    if let Some(synaps_client::Event::Attached { attached, reconnect, .. }) = evs.first_mut() {
        if let Some(j) = journal {
            attached.conversation.header["id"] = json!(j);
        }
        attached.streaming = false;
        attached.replay = replay
            .into_iter()
            .enumerate()
            .map(|(k, event)| synaps_client::protocol::Envelope { session_id: sid.clone(), seq: k as u64 + 1, ts: "t".into(), event })
            .collect();
        attached.conversation.api_messages = messages;
        attached.conversation.cost = cost;
        attached.conversation.tokens = json!({"input": 1_000, "output": 2_000, "cache_read": 30_000, "cache_creation": 4_000});
        attached.conversation.keepwarm_tokens = Value::Null;
        attached.conversation.keepwarm_cost = 0.;
        *reconnect = true;
    }
    let mut all = vec![synaps_client::Event::Reattaching { attach_seq: seq, session_id: sid, reason: "the link dropped".into() }];
    all.extend(evs);
    view.update(cx, |v, cx| v.apply_batch(all, cx));
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Worker `name`'s call `t{n}` (a start, or a resume of `sa_{from}`) and
/// its result naming `sa_{n}`.
fn calls(n: u64, name: &str, from: Option<u64>) -> Vec<Value> {
    let (tool, input) = match from {
        Some(f) => ("subagent_resume", json!({"handle_id": format!("sa_{f}"), "instructions": "go on"})),
        None => ("subagent_start", json!({"agent": name, "task": "build it"})),
    };
    vec![
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": format!("t{n}"), "name": tool, "input": input}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("t{n}"),
            "content": format!("{{\"agent_name\":\"{name}\",\"handle_id\":\"sa_{n}\",\"status\":\"running\"}}")}]}),
    ]
}

/// Messages appended to the history on view.
fn append(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>) {
    view.update(cx, |v, cx| {
        let l = &v.model.lives[v.panes.cur.live];
        let (seq, sid) = (l.attachment().expect("attached"), l.active.as_ref().expect("a session").session_id.clone());
        let base_len = l.transcript.history_len();
        let update = synaps_client::HistoryUpdate::Append { base_len, messages };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// A click on what `sel` names, at its centre.
fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str) {
    let b = VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string())).unwrap_or_else(|| panic!("{sel} drawn"));
    let position = b.center();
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

/// The panel scrolled to `sel` (below the window's fold), then a click on it.
fn click_in(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, sel: &str) {
    let b = VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string())).unwrap_or_else(|| panic!("{sel} drawn"));
    if b.bottom() > gpui_kit::px(2200.) {
        let by = b.bottom() - gpui_kit::px(1200.);
        view.update(cx, |v, cx| {
            let o = v.bars.right.scroll.offset();
            v.bars.right.scroll.set_offset(gpui_kit::point(o.x, o.y - by));
            cx.notify();
        });
        cx.run_until_parked();
        settle(cx, w, 8);
    }
    click(cx, w, sel);
}

fn all_drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sels: &[&str]) {
    for sel in sels {
        assert!(has(cx, w, sel.to_string()), "{sel}");
    }
}

/// The session's $4.30 with its workers' $6.00 (and an unpriced run's
/// tokens, not its cost): $10.30, the split under it; a run heard live,
/// then its history message: added once.
#[gpui_kit::test]
fn the_sessions_figures_add_the_workers_once(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    attach_with(
        cx,
        w,
        &view,
        vec![
            message("e-1", &data(1, "scout", "completed", 60., None, Some(6.0))),
            message("e-2", &data(2, "glm", "timed_out", 9., None, None)),
        ],
        4.30,
    );
    // Tokens: the session's 37k and two runs' 53.1k each.
    all_drawn(
        cx,
        w,
        &[
            "session-cost $10.30",
            "session-split incl. workers $6.00 · 106k tokens · 1 unpriced, not in $",
            "session-tokens 143k",
            "session-in 1.2k",
            "session-out 6.0k",
            "workers-count 2 runs",
            "workers-run sa_1 scout completed 1m 00s $6.00",
            "workers-run sa_2 glm timed out 9.0s unpriced",
            "workers-note unpriced",
        ],
    );
    let d = data(3, "spike", "completed", 30., None, Some(1.25));
    heard(cx, w, &view, vec![frame("e-3", &d)]);
    all_drawn(cx, w, &["session-cost $11.55", "workers-count 3 runs", "workers-run sa_3 spike completed 30.0s $1.25"]);
    append(cx, w, &view, vec![message("e-3", &d)]);
    all_drawn(cx, w, &["session-cost $11.55", "workers-count 3 runs"]);
    // The re-attach: its history has all three; the replay's frame again.
    let history = vec![
        message("e-1", &data(1, "scout", "completed", 60., None, Some(6.0))),
        message("e-2", &data(2, "glm", "timed_out", 9., None, None)),
        message("e-3", &d),
    ];
    attach_with(cx, w, &view, history, 4.30);
    heard(cx, w, &view, vec![frame("e-3", &d)]);
    all_drawn(cx, w, &["session-cost $11.55", "workers-count 3 runs"]);
    // `/clear`: another conversation, its spend from zero; its workers' too.
    heard(cx, w, &view, vec![json!({"ev": "cleared", "session_id": "s2"})]);
    assert!(has(cx, w, "workers-empty No background workers in this conversation".into()), "cleared: an empty conversation");
}

/// No workers: the section says so, and the spend is the session's alone,
/// with no split.
#[gpui_kit::test]
fn no_workers_is_said_and_adds_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    attach_with(cx, w, &view, vec![json!({"role": "user", "content": "hello"})], 0.35);
    all_drawn(cx, w, &["workers-empty No background workers in this conversation", "session-cost $0.35", "session-tokens 37.0k"]);
    let facts = crate::rail_stats::facts::all();
    assert!(!facts.iter().any(|(_, f)| f.name == "session-split" || f.name == "workers-count"), "{facts:?}");
    assert!(!facts.iter().any(|(_, f)| f.name == "workers-scope"), "a whole history: no caveat {facts:?}");
}

/// A resumed worker's runs: one line, their sum; opened, each run; a run
/// whose worker the session's list has opens its view.
#[gpui_kit::test]
fn a_chain_opens_and_a_run_opens_its_view(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let history = vec![
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "subagent_start", "input": {"agent": "spike", "task": "build it"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "{\"agent_name\":\"spike\",\"handle_id\":\"sa_1\",\"status\":\"running\"}"}]}),
        message("e-1", &data(1, "spike", "timed_out", 5400., None, Some(5.0))),
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t2", "name": "subagent_resume", "input": {"handle_id": "sa_1", "instructions": "go on"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": "{\"agent_name\":\"spike\",\"handle_id\":\"sa_2\",\"resumed_from\":\"sa_1\",\"status\":\"running\"}"}]}),
        message("e-2", &data(2, "spike", "completed", 600., Some("sa_1"), Some(2.5))),
    ];
    attach_with(cx, w, &view, history, 1.0);
    all_drawn(cx, w, &["workers-count 2 runs", "workers-chain sa_2 spike completed 1h 40m $7.50", "session-cost $8.50"]);
    assert!(!has(cx, w, "workers-run sa_1 spike timed out 1h 30m $5.00".into()), "folded");
    click(cx, w, "workers-chain sa_2 spike completed 1h 40m $7.50");
    all_drawn(cx, w, &["workers-run sa_1 spike timed out 1h 30m $5.00", "workers-run sa_2 spike completed 10m 00s $2.50"]);
    click(cx, w, "workers-run sa_2 spike completed 10m 00s $2.50");
    let focus = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].watch.focus().map(str::to_string));
    assert_eq!(focus.as_deref(), Some("sa_2"), "its view");
}

/// A chain with an unpriced run: its priced runs' cost, at least.
#[gpui_kit::test]
fn a_chain_with_an_unpriced_run_says_at_least(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let mut history = calls(1, "spike", None);
    history.push(message("e-1", &data(1, "spike", "timed_out", 5400., None, Some(5.0))));
    history.extend(calls(2, "spike", Some(1)));
    history.push(message("e-2", &data(2, "spike", "completed", 600., Some("sa_1"), None)));
    attach_with(cx, w, &view, history, 1.0);
    all_drawn(cx, w, &["workers-chain sa_2 spike completed 1h 40m ≥$5.00", "session-cost $6.00"]);
}

/// A running worker lists first, its usage to come with its end.
#[gpui_kit::test]
fn a_running_worker_lists_first(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let history = vec![
        message("e-1", &data(1, "scout", "completed", 60., None, Some(1.0))),
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t5", "name": "subagent_start", "input": {"agent": "sentry", "task": "watch"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t5", "content": "{\"agent_name\":\"sentry\",\"handle_id\":\"sa_5\",\"status\":\"running\"}"}]}),
    ];
    attach_with(cx, w, &view, history, 1.0);
    heard(
        cx,
        w,
        &view,
        vec![
            json!({"ev": "subagent_rows", "rows": [{"subagent_id": 5, "agent_name": "sentry", "status": "running", "cancel_requested": false,
            "elapsed_secs": 12.0, "finished_elapsed": null, "step": "reading", "tools": 3, "handle_id": "sa_5", "model": "anthropic/claude-sonnet-4-5"}]}),
        ],
    );
    all_drawn(cx, w, &["workers-count 2 runs · 1 running", "workers-run sa_5 sentry running 12.0s —"]);
    let top = |cx: &mut TestAppContext, sel: &str| {
        VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel.to_string())).unwrap_or_else(|| panic!("{sel}")).top()
    };
    assert!(top(cx, "workers-run sa_5 sentry running 12.0s —") < top(cx, "workers-run sa_1 scout completed 1m 00s $1.00"), "newest first");
}

/// Past four, `+N more`; it opens them all, and `fewer` folds them again.
#[gpui_kit::test]
fn past_four_the_rest_fold_under_more(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let history: Vec<Value> =
        (1..=12).map(|n| message(&format!("e-{n}"), &data(n, &format!("w{n}"), "completed", 10., None, Some(0.5)))).collect();
    attach_with(cx, w, &view, history, 1.0);
    all_drawn(cx, w, &["workers-count 12 runs", "workers-more 8", "workers-run sa_12 w12 completed 10.0s $0.50", "session-cost $7.00"]);
    assert!(!has(cx, w, "workers-run sa_8 w8 completed 10.0s $0.50".into()), "newest four only");
    click(cx, w, "workers-more 8");
    all_drawn(cx, w, &["workers-run sa_1 w1 completed 10.0s $0.50", "workers-fewer"]);
    click(cx, w, "workers-fewer");
    assert!(!has(cx, w, "workers-run sa_1 w1 completed 10.0s $0.50".into()));
}

/// A chain with a run that reported no usage: its sum at least, and what
/// it lacks said on its folded line.
#[gpui_kit::test]
fn a_chain_missing_a_runs_usage_says_so(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let mut second = data(2, "spike", "completed", 600., Some("sa_1"), Some(1.0));
    second.as_object_mut().unwrap().remove("usage");
    let mut history = calls(1, "spike", None);
    history.push(message("e-1", &data(1, "spike", "timed_out", 5400., None, Some(5.0))));
    history.extend(calls(2, "spike", Some(1)));
    history.push(message("e-2", &second));
    attach_with(cx, w, &view, history, 1.0);
    all_drawn(
        cx,
        w,
        &["workers-chain sa_2 spike completed 1h 40m ≥$5.00", "workers-missing sa_1:e-1 1 not reported", "workers-note at-least"],
    );
}

/// Many runs: a page at a time, never all at once; an opened chain too.
#[gpui_kit::test]
fn many_runs_show_a_page_at_a_time(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    // A chain of fifteen (each run's call, then its completion), older
    // than thirty runs.
    let history: Vec<Value> = (101..=115)
        .flat_map(|n| {
            let from = (n > 101).then(|| format!("sa_{}", n - 1));
            let mut m = calls(n, "long", (n > 101).then(|| n - 1));
            m.push(message(&format!("e-{n}"), &data(n, "long", "completed", 1., from.as_deref(), Some(0.1))));
            m
        })
        .chain((1..=30).map(|n| message(&format!("e-{n}"), &data(n, &format!("w{n}"), "completed", 10., None, Some(0.5)))))
        .collect();
    attach_with(cx, w, &view, history, 1.0);
    all_drawn(cx, w, &["workers-count 45 runs", "workers-more 41", "workers-run sa_27 w27 completed 10.0s $0.50"]);
    click_in(cx, w, &view, "workers-more 41");
    // Four and a page: sa_30 … sa_7.
    all_drawn(cx, w, &["workers-run sa_7 w7 completed 10.0s $0.50", "workers-more 21", "workers-fewer"]);
    assert!(!has(cx, w, "workers-run sa_6 w6 completed 10.0s $0.50".into()), "a page, not all");
    click_in(cx, w, &view, "workers-more 21");
    click_in(cx, w, &view, "workers-chain sa_115 long completed 15.0s $1.50");
    all_drawn(cx, w, &["workers-run sa_106 long completed 1.0s $0.10", "workers-links-more sa_101:e-101 5"]);
    assert!(!has(cx, w, "workers-run sa_105 long completed 1.0s $0.10".into()), "its runs a page at a time");
    click_in(cx, w, &view, "workers-links-more sa_101:e-101 5");
    all_drawn(cx, w, &["workers-run sa_101 long completed 1.0s $0.10"]);
    click_in(cx, w, &view, "workers-fewer");
    assert!(!has(cx, w, "workers-run sa_7 w7 completed 10.0s $0.50".into()));
}

/// A resume whose run before it is nowhere here (compacted away): alone,
/// its cost at least, what it lacks said; the session's figures add it.
#[gpui_kit::test]
fn a_resume_whose_run_before_is_unknown_says_so(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    attach_with(cx, w, &view, vec![message("e-2", &data(2, "spike", "completed", 600., Some("sa_1"), Some(0.5)))], 1.0);
    all_drawn(
        cx,
        w,
        &[
            "workers-count 1 run",
            "workers-run sa_2 spike completed 10m 00s ≥$0.50",
            "workers-missing sa_2:e-2 predecessor unknown",
            "workers-note at-least",
            "session-cost $1.50",
        ],
    );
}

/// Shady #167 R3-2 in the window: a run shown in j1; compacted to j2 while
/// detached (its completion gone from the history, the replay idle with
/// it): no run left, and the section says none since the compaction and
/// what the history no longer covers, never none in the conversation. A
/// fresh attach to the same snapshot alike. With runs, the caveat stays.
#[gpui_kit::test]
fn no_runs_after_a_missed_compaction_say_what_the_history_covers(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let compacted =
        "workers-scope this conversation was compacted: runs before a compaction this window missed aren't counted, even ones it showed";
    let summary = json!({"role": "user", "content": "<context-summary>\nEarlier: the parser.\n</context-summary>"});
    let d = data(1, "scout", "completed", 60., None, Some(2.0));
    attach_to(cx, w, &view, Some("j1"), vec![message("e-1", &d)], vec![], 1.0);
    all_drawn(cx, w, &["workers-count 1 run", "workers-scope background runs in this conversation", "session-cost $3.00"]);
    attach_to(cx, w, &view, Some("j2"), vec![summary.clone()], vec![frame("e-1", &d)], 1.0);
    all_drawn(cx, w, &["workers-empty No background workers since the last compaction", compacted, "session-cost $1.00"]);
    assert!(!has(cx, w, "workers-empty No background workers in this conversation".into()));
    // A fresh attach (another window's ledger) to the same snapshot.
    view.update(cx, |v, _| {
        let live = v.panes.cur.live;
        v.model.lives[live].stats.subagents = Default::default();
        v.model.lives[live].stats.workers = Default::default();
    });
    attach_to(cx, w, &view, Some("j2"), vec![summary.clone()], vec![frame("e-1", &d)], 1.0);
    all_drawn(cx, w, &["workers-empty No background workers since the last compaction", compacted]);
    // A run since the compaction: listed, the caveat under the title still.
    let e = data(2, "spike", "completed", 30., None, Some(0.5));
    attach_to(cx, w, &view, Some("j2"), vec![summary, message("e-2", &e)], vec![], 1.0);
    all_drawn(cx, w, &["workers-count 1 run", compacted, "workers-run sa_2 spike completed 30.0s $0.50"]);
}
