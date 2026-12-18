//! A call's well bounded: the client keeps a result's first 4 KiB, and a
//! live call's output streaming in never more (one 8 MiB delta was held,
//! and its well drawn, whole until the call ended), with the whole
//! output's size; the well draws its first lines of that and says what the
//! whole output has after them ([`crate::plain::well`]).

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use synaps_client::protocol::{LlmEvent, SessionEvent, StreamEvent};
use synaps_client::{Event, HistoryUpdate};

use super::answer_tests::{attachment, heard};
use super::images_ui_tests::open;
use super::{open_at, settle};
use crate::app::{AppView, RESULT_LINES};
use crate::demo::IMAGES;
use crate::wirefiles::size;

/// What the client keeps of a result at most (`PREVIEW_MAX`), and its mark.
const KEPT: usize = 4 << 10;

/// Distinct lines, `n` bytes or just past them.
fn lines(n: usize) -> String {
    let mut s = String::new();
    let mut k = 0;
    while s.len() < n {
        s.push_str(&format!("line {k}: the output of a command, its text distinct line by line\n"));
        k += 1;
    }
    s
}

/// One line of distinct words, `n` bytes.
fn one_line(n: usize) -> String {
    let mut s = String::new();
    let mut k = 0u64;
    while s.len() < n {
        s.push_str(&format!("{k:x} "));
        k = k.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    }
    s.truncate(n);
    s
}

/// Call `tool`'s row's id.
fn call(cx: &mut TestAppContext, view: &Entity<AppView>, tool: &str) -> u64 {
    view.read_with(cx, |v, _| {
        let items = v.model.lives[v.panes.cur.live].shown().items();
        items.iter().find(|i| i.tool.as_ref().is_some_and(|t| t.tool_id == tool)).map(|i| i.id).expect("the call")
    })
}

/// What row `id`'s well draws (its text: what find reads), and what its
/// last line says it leaves out.
fn well_of(cx: &mut TestAppContext, view: &Entity<AppView>, id: u64) -> (String, Option<String>) {
    view.read_with(cx, |v, _| {
        let r = v.panes.cur.rows.iter().find(|r| r.id_is(id)).expect("its row");
        (r.result.to_string(), r.result_cut.as_ref().map(crate::plain::words))
    })
}

fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds(String::leak(sel)).is_some()
}

/// A live call's output streaming in: one 8 MiB delta of one line is held
/// as its first 4 KiB, its well drawing that and `… this line goes on`
/// with the size of the rest; more lines after it counted as they come;
/// its landed result the same. A short output: whole, no line.
#[gpui_kit::test]
fn a_streaming_output_is_held_as_its_first_4_kib_and_says_what_comes_after(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, (1200., 1400.), crate::theme::Panels::default().text_size);
    let apply = |cx: &mut TestAppContext, e: LlmEvent| {
        view.update(cx, |v, cx| {
            v.model.transcript.apply(&SessionEvent::Stream { event: StreamEvent::Llm(e) });
            v.sync_list();
            v.list.scroll_to_end();
            cx.notify();
        });
        cx.run_until_parked();
    };
    view.update(cx, |v, _| {
        v.client = None;
        v.model.transcript.set_busy(true);
    });
    apply(cx, LlmEvent::ResponseStart);
    for tool in ["s-a", "s-b"] {
        apply(cx, LlmEvent::ToolUseStart { tool_name: "bash".into(), tool_id: tool.into() });
        apply(cx, LlmEvent::ToolUse { tool_name: "bash".into(), tool_id: tool.into(), input: json!({"command": "cat"}) });
    }
    let line = one_line(8 << 20);
    apply(cx, LlmEvent::ToolResultDelta { tool_id: "s-a".into(), delta: line.clone() });
    apply(cx, LlmEvent::ToolResultDelta { tool_id: "s-b".into(), delta: "a\nb\n".into() });
    settle(cx, w, 8);
    let [a, b] = ["s-a", "s-b"].map(|t| call(cx, &view, t));
    let held = view.read_with(cx, |v, _| {
        v.model.transcript.items().iter().find(|i| i.id == a).and_then(|i| Some(i.tool.as_ref()?.result.len())).expect("the call")
    });
    assert!(held <= KEPT + '…'.len_utf8(), "{held} bytes held of 8 MiB");
    let (text, says) = well_of(cx, &view, a);
    assert!(text.len() <= KEPT && line.starts_with(&text), "{} bytes drawn", text.len());
    assert_eq!(says.as_deref(), Some(format!("… this line goes on ({})", size(line.len() - text.len())).as_str()));
    assert!(drawn(cx, w, format!("well-more {a}")), "its line drawn");
    assert_eq!(well_of(cx, &view, b), ("a\nb".to_string(), None));
    assert!(!drawn(cx, w, format!("well-more {b}")));
    // More lines: counted as they come.
    let more = "\nthe next\nand the last\n";
    apply(cx, LlmEvent::ToolResultDelta { tool_id: "s-a".into(), delta: more.into() });
    settle(cx, w, 8);
    let rest = line.len() + more.len() - text.len();
    assert_eq!(well_of(cx, &view, a).1.as_deref(), Some(format!("… this line goes on, then 2 more lines ({})", size(rest)).as_str()));
    // Landed: the same.
    apply(cx, LlmEvent::ToolResult { tool_id: "s-a".into(), result: format!("{line}{more}") });
    settle(cx, w, 8);
    assert_eq!(well_of(cx, &view, a), (text, Some(format!("… this line goes on, then 2 more lines ({})", size(rest)))));
}

/// A history's call: its well draws its first lines and counts what the
/// whole output has after them (not what the client kept of it); a short
/// output whole; one ending `…` of its own, as it is.
#[gpui_kit::test]
fn a_landed_outputs_well_counts_the_whole_output(cx: &mut TestAppContext) {
    let out = lines(8 << 20);
    let calls: [(&str, &str); 3] = [("toolu_a", &out), ("toolu_b", "a\nb\nc\n"), ("toolu_c", "and so on…")];
    let mut h = vec![json!({"role": "user", "_synaps_at": "2026-12-12T14:00:00Z", "content": "go"})];
    for (id, out) in calls {
        h.push(json!({"role": "assistant", "_synaps_at": "2026-12-12T14:01:00Z",
            "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {"command": "seq"}}]}));
        h.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": out, "is_error": true}]}));
    }
    h.push(json!({"role": "assistant", "content": "done"}));
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    replace(cx, w, &view, h);
    view.update(cx, |v, cx| v.fold_all_runs(true, cx));
    settle(cx, w, 8);
    let [a, b, c] = ["toolu_a", "toolu_b", "toolu_c"].map(|t| call(cx, &view, t));
    let (text, says) = well_of(cx, &view, a);
    let first: Vec<&str> = out.lines().take(RESULT_LINES).collect();
    assert_eq!(text, first.join("\n"));
    let rest = out.len() - text.len();
    let more = out.lines().count() - RESULT_LINES;
    assert_eq!(says, Some(format!("… {} more lines ({})", crate::wirefiles::grouped(more as u64), size(rest))));
    assert!(drawn(cx, w, format!("well-more {a}")), "its line drawn");
    assert_eq!(well_of(cx, &view, b), ("a\nb\nc".to_string(), None));
    assert_eq!(well_of(cx, &view, c), ("and so on…".to_string(), None));
}

fn replace(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>) {
    let (seq, sid) = attachment(cx, view);
    view.update(cx, |v, cx| {
        let update = HistoryUpdate::Replace { messages };
        v.apply_batch(vec![Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
}

/// Shady #197's follow-up: a call a lag gapped (`ToolCall::gap`: after the
/// daemon's "event stream lagged" notice the client writes none of its
/// output until its result) says so in its well, a quiet line under what
/// it holds, and its result takes the line away. A call whose result came
/// before the lag says nothing. One gapped before any output still has a
/// well to open, with that line alone.
#[gpui_kit::test]
fn a_gapped_calls_well_says_its_output_may_be_missing(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, (1200., 1400.), crate::theme::Panels::default().text_size);
    let apply = |cx: &mut TestAppContext, e: SessionEvent| {
        view.update(cx, |v, cx| {
            v.model.transcript.apply(&e);
            v.sync_list();
            v.list.scroll_to_end();
            cx.notify();
        });
        cx.run_until_parked();
    };
    let llm = |e: LlmEvent| SessionEvent::Stream { event: StreamEvent::Llm(e) };
    let toggle = |cx: &mut TestAppContext, id: u64| {
        view.update(cx, |v, cx| {
            v.toggle(id);
            cx.notify();
        });
        settle(cx, w, 8);
    };
    view.update(cx, |v, _| {
        v.client = None;
        v.model.transcript.set_busy(true);
    });
    apply(cx, llm(LlmEvent::ResponseStart));
    for tool in ["g-a", "g-b", "g-c"] {
        apply(cx, llm(LlmEvent::ToolUseStart { tool_name: "bash".into(), tool_id: tool.into() }));
        apply(cx, llm(LlmEvent::ToolUse { tool_name: "bash".into(), tool_id: tool.into(), input: json!({"command": "make"}) }));
    }
    apply(cx, llm(LlmEvent::ToolResultDelta { tool_id: "g-a".into(), delta: "a\nb\n".into() }));
    apply(cx, llm(LlmEvent::ToolResult { tool_id: "g-c".into(), result: "ok\n".into() }));
    settle(cx, w, 8);
    let [a, b, c] = ["g-a", "g-b", "g-c"].map(|t| call(cx, &view, t));
    let gap = |cx: &mut TestAppContext, id: u64| drawn(cx, w, format!("well-gap {id}"));
    assert!(drawn(cx, w, format!("well {a}")) && !gap(cx, a), "no lag: no line");
    // No output and no gap: no well, opened or not.
    toggle(cx, b);
    assert!(!drawn(cx, w, format!("well {b}")), "no output, no gap: no well");
    apply(cx, SessionEvent::SystemNotice { text: "event stream lagged; 9 dropped".into() });
    settle(cx, w, 8);
    assert!(gap(cx, a), "gapped: its well says so");
    // Output after the gap isn't written: the well holds what came before.
    apply(cx, llm(LlmEvent::ToolResultDelta { tool_id: "g-a".into(), delta: "c\n".into() }));
    settle(cx, w, 8);
    assert_eq!(well_of(cx, &view, a), ("a\nb".to_string(), None));
    assert!(gap(cx, a), "still");
    // Its result came before the lag: nothing.
    toggle(cx, c);
    assert!(drawn(cx, w, format!("well {c}")) && !gap(cx, c), "a result before the lag: no line");
    // No output before the gap: its well (opened above) has the line alone.
    assert!(gap(cx, b), "no output: the line alone");
    // The output above the line where there is some: `a`'s well (two
    // lines, then the line) is taller than `b`'s (the line alone).
    let tall = |cx: &mut TestAppContext, id: u64| {
        let b = VisualTestContext::from_window(w, cx).debug_bounds(String::leak(format!("well {id}"))).expect("drawn");
        f32::from(b.size.height)
    };
    let (ha, hb) = (tall(cx, a), tall(cx, b));
    assert!(ha > hb, "a's well {ha} px, b's {hb} px");
    // Its result: the line goes (its well opened again, as it folds).
    apply(cx, llm(LlmEvent::ToolResult { tool_id: "g-a".into(), result: "a\nb\nc\n".into() }));
    settle(cx, w, 8);
    if !drawn(cx, w, format!("well {a}")) {
        toggle(cx, a);
    }
    assert!(drawn(cx, w, format!("well {a}")), "its well open");
    assert!(!gap(cx, a), "its result landed: no line");
    assert_eq!(well_of(cx, &view, a).0, "a\nb\nc");
}

/// Shady #198 R198-03: the gap's line is under a call's output only. An
/// edit's well draws its diff preview, the call's input whole (nothing of
/// it can be missing): no line, though the lag gapped the call, nor once
/// its result came. A read's numbered lines that streamed in before the
/// lag are output, gapped as a command's are: the line, until its result
/// (the renderer says so; it doesn't count on a read's result coming
/// whole). The events come as the client hands them over (the call's
/// preview is the desk's ledger's, as live).
#[gpui_kit::test]
fn a_diff_preview_never_says_its_output_may_be_missing(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, (1200., 1400.), crate::theme::Panels::default().text_size);
    view.update(cx, |v, _| v.client = None);
    let llm = |e: Value| json!({"ev": "stream", "event": e});
    let edit = json!({"path": "crates/relay/src/gap.rs", "old_string": "let x = 1;", "new_string": "let x = 2;"});
    let mut evs = vec![
        json!({"ev": "turn_started", "turn_baseline": 13, "trigger": "user", "user_text": "go on"}),
        llm(json!({"kind": "llm", "llm": "response_start"})),
    ];
    for (tool, name, input) in
        [("d-e", "edit", edit), ("d-b", "bash", json!({"command": "make"})), ("d-r", "read", json!({"path": "crates/relay/src/gap.rs"}))]
    {
        evs.push(llm(json!({"kind": "llm", "llm": "tool_use_start", "tool_name": name, "tool_id": tool})));
        evs.push(llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": name, "tool_id": tool, "input": input})));
    }
    let numbered = "1\tfn a() {}\n2\tfn b() {}\n";
    evs.push(llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": "d-b", "delta": "a\nb\n"})));
    evs.push(llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": "d-r", "delta": numbered})));
    evs.push(json!({"ev": "system_notice", "text": "event stream lagged; 9 dropped"}));
    heard(cx, w, &view, evs);
    let [e, b, r] = ["d-e", "d-b", "d-r"].map(|t| call(cx, &view, t));
    let opened = |cx: &mut TestAppContext, id: u64| {
        if !drawn(cx, w, format!("well {id}")) {
            view.update(cx, |v, cx| {
                v.toggle(id);
                cx.notify();
            });
            settle(cx, w, 8);
        }
        assert!(drawn(cx, w, format!("well {id}")), "row {id}'s well open");
    };
    // What the row holds: a diff preview or numbered lines, and the gap.
    let held = |cx: &mut TestAppContext, id: u64| {
        view.read_with(cx, |v, _| {
            let r = v.panes.cur.rows.iter().find(|r| r.id_is(id)).expect("its row");
            (r.preview.is_some(), r.card.numbered.is_some(), r.gap)
        })
    };
    let gap = |cx: &mut TestAppContext, id: u64| drawn(cx, w, format!("well-gap {id}"));
    for id in [e, b, r] {
        opened(cx, id);
    }
    assert_eq!(held(cx, e), (true, false, true), "the edit: its diff preview, its call gapped");
    assert!(!gap(cx, e), "a diff preview: no line");
    assert!(gap(cx, b), "a command's output: the line");
    assert_eq!(held(cx, r), (false, true, true), "the read: numbered lines, gapped");
    assert!(gap(cx, r), "a read's numbered output before the lag: the line");
    // Their results: the edit's preview stays, no line; the read's lines
    // are its result's, no line.
    heard(
        cx,
        w,
        &view,
        vec![
            llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": "d-e", "result": "Edited crates/relay/src/gap.rs"})),
            llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": "d-r", "result": numbered})),
        ],
    );
    for id in [e, r] {
        opened(cx, id);
    }
    assert_eq!(held(cx, e), (true, false, false), "the edit's result: its preview");
    assert_eq!(held(cx, r), (false, true, false), "the read's result: its lines");
    assert!(!gap(cx, e) && !gap(cx, r), "results: no line");
    assert!(gap(cx, b), "the command's still");
}
