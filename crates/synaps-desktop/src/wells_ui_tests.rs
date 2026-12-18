//! A call's well bounded: the client keeps a result's first 4 KiB, and a
//! live call's output streaming in never more (one 8 MiB delta was held,
//! and its well drawn, whole until the call ended), with the whole
//! output's size; the well draws its first lines of that and says what the
//! whole output has after them ([`crate::plain::well`]).

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use synaps_client::protocol::{LlmEvent, SessionEvent, StreamEvent};
use synaps_client::{Event, HistoryUpdate};

use super::answer_tests::attachment;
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
