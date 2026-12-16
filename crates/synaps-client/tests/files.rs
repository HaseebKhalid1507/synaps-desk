//! File tools' payloads captured from the wire (synaps-desk open files,
//! DESIGN §3.2): admitted by length before a byte is copied, a read's
//! content from the history only, each call consumed once across live
//! events, the history and an attach's replay.

mod heap;

use serde_json::{Value, json};
use synaps_client::protocol::{LlmEvent, SessionEvent, StreamEvent, decode_event};
use synaps_client::transcript::ToolOutcome;
use synaps_client::transcript::capture::{
    Admission, Admit, FileEvent, FileFold, FileOp, Heard, Input, LIVE_STEP, Payload, Provenance, Refused, admitted, excerpt_end,
};
use synaps_client::transcript::reads::ReadView;

/// Admits as told, recording each ask.
#[derive(Default)]
struct Ledger {
    asked: Vec<(usize, Provenance)>,
    answer: Option<Admission>,
}

impl Admit for Ledger {
    fn admit(&mut self, len: usize, what: Provenance) -> Admission {
        self.asked.push((len, what));
        self.answer.unwrap_or(Admission::Keep)
    }
}

fn llm(v: Value) -> LlmEvent {
    match decode_event(&json!({"ev": "stream", "event": v})).unwrap() {
        SessionEvent::Stream { event: StreamEvent::Llm(e) } => e,
        other => panic!("{other:?}"),
    }
}

fn tool_use(id: &str, name: &str, input: Value) -> LlmEvent {
    llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": name, "tool_id": id, "input": input}))
}

fn tool_result(id: &str, result: &str) -> LlmEvent {
    llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": result}))
}

fn simple(kind: &str, id: &str) -> LlmEvent {
    llm(json!({"kind": "llm", "llm": kind, "tool_id": id}))
}

fn calls(blocks: Value) -> Value {
    json!({"role": "assistant", "content": blocks, "_synaps_at": "2026-12-12T14:02:00Z"})
}

fn call(id: &str, name: &str, input: Value) -> Value {
    json!({"type": "tool_use", "id": id, "name": name, "input": input})
}

fn results(blocks: Value) -> Value {
    json!({"role": "user", "content": blocks, "_synaps_at": "2026-12-12T14:02:05Z"})
}

fn result(id: &str, content: Value) -> Value {
    json!({"type": "tool_result", "tool_use_id": id, "content": content})
}

fn the_calls<'a>(events: &'a [FileEvent<'_>]) -> Vec<&'a synaps_client::transcript::capture::FileCall> {
    events.iter().filter_map(|e| if let FileEvent::Call(c) = e { Some(c) } else { None }).collect()
}

fn the_results<'a>(events: &'a [FileEvent<'_>]) -> Vec<&'a synaps_client::transcript::capture::FileResult> {
    events.iter().filter_map(|e| if let FileEvent::Result(r) = e { Some(r) } else { None }).collect()
}

/// A read's numbered result of `n` lines, `width` wide.
fn numbered(n: usize, width: usize) -> String {
    (1..=n).map(|i| format!("{i}\t{}\n", "x".repeat(width))).collect()
}

// ── admission before copying ──────────────────────────────────────────

#[test]
fn a_refused_payload_is_never_copied() {
    heap::mine();
    let big = numbered(200_000, 100);
    assert!(big.len() > 20 << 20);
    let history = vec![calls(json!([call("r1", "read", json!({"path": "/w/big.txt"}))])), results(json!([result("r1", json!(big))]))];
    let mut fold = FileFold::new();
    let mut ledger = Ledger { answer: Some(Admission::Refuse(Refused::OverMax)), ..Default::default() };
    let (events, rise) = heap::rise(|| fold.history(&history, &mut ledger));
    assert_eq!(ledger.asked, vec![(big.len(), Provenance::ReadResult)]);
    let r = the_results(&events)[0];
    let read = r.read.as_ref().unwrap();
    assert_eq!(read.text, Payload::Refused { len: big.len(), why: Refused::OverMax });
    // Parsed on the borrowed text: what it showed stays known.
    let ReadView::Lines(l) = &read.view else { panic!("{:?}", read.view) };
    assert!(l.complete());
    // Metadata only: nothing near the payload's size was allocated.
    eprintln!("ADMIT refused {} bytes: heap rose {rise} bytes", big.len());
    assert!(rise < 64 << 10, "rose {rise} bytes");
}

#[test]
fn an_excerpt_copies_only_what_it_keeps_cut_at_a_line() {
    heap::mine();
    let big = numbered(100_000, 100);
    let history = vec![calls(json!([call("r1", "read", json!({"path": "/w/big.txt"}))])), results(json!([result("r1", json!(big))]))];
    let mut fold = FileFold::new();
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(1 << 20)), ..Default::default() };
    let (events, rise) = heap::rise(|| fold.history(&history, &mut ledger));
    let read = the_results(&events)[0].read.as_ref().unwrap();
    let Payload::Excerpt { text, len } = &read.text else { panic!("{:?}", read.text) };
    assert_eq!(*len, big.len());
    assert!(text.len() <= 1 << 20 && text.ends_with('\n') && big.starts_with(&**text));
    eprintln!("ADMIT excerpt {} of {} bytes: heap rose {rise} bytes", text.len(), big.len());
    assert!(rise < (1 << 20) + (64 << 10), "rose {rise} bytes");
    // Its lines are only those it kept; nothing past them is claimed.
    let ReadView::Lines(l) = &read.view else { panic!() };
    assert!(l.cut && l.total.is_none() && !l.complete());
    assert_eq!(l.spans.len(), 1);
    assert_eq!(l.spans[0].bytes.end, text.len());
    assert_eq!(l.spans[0].count, text.matches('\n').count() as u64);
}

#[test]
fn an_excerpt_ends_at_a_line_or_a_character() {
    assert_eq!(excerpt_end("ab\ncd\nef", 7), 6);
    assert_eq!(excerpt_end("ab\ncd\nef", 6), 6);
    assert_eq!(excerpt_end("ab\ncd\nef", 5), 3);
    assert_eq!(excerpt_end("ab\ncd", 99), 3);
    // One line longer than the cap: a character boundary.
    assert_eq!(excerpt_end("ééé", 3), 2);
    assert_eq!(excerpt_end("ééé", 4), 4);
    assert_eq!(excerpt_end("ééé", 0), 0);
}

#[test]
fn what_a_payload_holds_and_what_may_be_excerpted() {
    let kept = Payload::Kept("abc".into());
    let part = Payload::Excerpt { text: "ab".into(), len: 9 };
    let refused = Payload::Refused { len: 7, why: Refused::NoRoom };
    assert_eq!([&kept, &part, &refused, &Payload::None].map(Payload::len), [3, 9, 7, 0]);
    assert_eq!([&kept, &part, &refused, &Payload::None].map(Payload::held), [3, 2, 0, 0]);
    assert_eq!([&kept, &part, &refused, &Payload::None].map(Payload::is_empty), [false, false, false, true]);
    assert_eq!((kept.text().map(|t| &**t), part.text().map(|t| &**t), refused.text()), (Some("abc"), Some("ab"), None));
    // Text whose start means something alone excerpts; the rest is all or nothing.
    let kinds = [
        Provenance::ReadResult,
        Provenance::WriteContent,
        Provenance::EditStrings,
        Provenance::MultiEditOps,
        Provenance::Projection,
        Provenance::ShellCommand,
    ];
    assert_eq!(kinds.map(Provenance::excerpts), [true, true, false, false, false, true]);
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(3)), ..Default::default() };
    assert_eq!(admitted("ab\ncd\n", Provenance::WriteContent, &mut ledger), Payload::Excerpt { text: "ab\n".into(), len: 6 });
    assert_eq!(admitted("ab\ncd\n", Provenance::Projection, &mut ledger), Payload::Refused { len: 6, why: Refused::OverMax });
    assert_eq!(admitted("ab", Provenance::Projection, &mut ledger), Payload::Kept("ab".into()));
    // An input holds what its payloads keep.
    assert_eq!(Input::None.held(), 0);
    assert_eq!(Input::Text(part.clone()).held(), 2);
    assert_eq!(Input::Edit { old: kept.clone(), new: part }.held(), 5);
    assert_eq!(Input::Edit { old: refused.clone(), new: refused }.held(), 0);
}

#[test]
fn a_live_step_comes_after_every_history_step() {
    let history: Vec<Value> = (0..5).map(|i| json!({"role": "user", "content": format!("m{i}")})).collect();
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    fold.history(&history, &mut ledger);
    assert_eq!(fold.folded(), 5);
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    let ev = tool_use("w1", "write", json!({"path": "/w/a", "content": "x"}));
    let c = fold.live(&ev, "", &mut ledger);
    let step = the_calls(&c)[0].step;
    assert!(step > u64::from(u32::MAX) && step > fold.folded(), "{step}");
}

#[test]
fn every_payload_is_asked_for_by_its_length_and_kind() {
    let ops = json!([{"path": "/w/a", "op": "replace", "anchor": "x", "text": "y"}, {"path": "/w/b", "op": "append", "text": "z"}, {"path": "/w/a", "op": "append", "text": "w"}]);
    let history = vec![
        calls(json!([
            call("w1", "write", json!({"path": "/w/a", "content": "hello\n"})),
            call("e1", "edit", json!({"path": "/w/a", "old_string": "hello", "new_string": "héllo"})),
            call("m1", "multi_edit", json!({"edits": ops})),
            call("r1", "read", json!({"path": "/w/a"})),
            call("g1", "grep", json!({"pattern": "x"})),
        ])),
        results(json!([
            result("w1", json!("ok")),
            result("e1", json!("ok")),
            result("m1", json!("ok")),
            result("r1", json!("1\théllo\n")),
            result("g1", json!("x"))
        ])),
    ];
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    let events = fold.history(&history, &mut ledger);
    assert_eq!(
        ledger.asked,
        vec![
            (6, Provenance::WriteContent),
            // An edit's strings together: kept both or neither.
            (5 + 6, Provenance::EditStrings),
            (ops.to_string().len(), Provenance::MultiEditOps),
            (9, Provenance::ReadResult),
        ]
    );
    let cs = the_calls(&events);
    assert_eq!(cs.len(), 4, "grep is no file tool");
    assert_eq!(cs[2].op, FileOp::MultiEdit);
    // A multi_edit names each path once, in the order first named.
    assert_eq!(cs[2].paths.iter().map(|p| &**p).collect::<Vec<_>>(), vec!["/w/a", "/w/b"]);
    assert_eq!(cs[2].input, Input::Text(Payload::Kept(ops.to_string().into())));
    assert_eq!(cs[1].input, Input::Edit { old: Payload::Kept("hello".into()), new: Payload::Kept("héllo".into()) });
    // Model order, one step.
    assert_eq!(cs.iter().map(|c| (c.step, c.place)).collect::<Vec<_>>(), vec![(0, 0), (0, 1), (0, 2), (0, 3)]);
    assert_eq!(cs[0].at.as_deref(), Some("2026-12-12T14:02:00Z"));
}

#[test]
fn an_edit_refused_keeps_neither_string_and_ops_are_never_excerpted() {
    let history = vec![calls(json!([
        call("e1", "edit", json!({"path": "/w/a", "old_string": "abc", "new_string": "de"})),
        call("m1", "multi_edit", json!({"edits": [{"path": "/w/a", "op": "append", "text": "z"}]})),
        call("w1", "write", json!({"path": "/w/a", "content": "l1\nl2\nl3\n"})),
    ]))];
    let mut fold = FileFold::new();
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(4)), ..Default::default() };
    let events = fold.history(&history, &mut ledger);
    let cs = the_calls(&events);
    let over = |len| Payload::Refused { len, why: Refused::OverMax };
    assert_eq!(cs[0].input, Input::Edit { old: over(3), new: over(2) });
    assert!(matches!(&cs[1].input, Input::Text(Payload::Refused { why: Refused::OverMax, .. })));
    // A write's content is text whose start means something: an excerpt.
    assert_eq!(cs[2].input, Input::Text(Payload::Excerpt { text: "l1\n".into(), len: 9 }));
    // An excerpt that covers the whole is the whole.
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(1000)), ..Default::default() };
    let events = FileFold::new().history(&history, &mut ledger);
    let cs = the_calls(&events);
    assert_eq!(cs[0].input, Input::Edit { old: Payload::Kept("abc".into()), new: Payload::Kept("de".into()) });
    assert!(matches!(&cs[1].input, Input::Text(Payload::Kept(_))));
    let mut ledger = Ledger { answer: Some(Admission::Refuse(Refused::NoRoom)), ..Default::default() };
    let events = FileFold::new().history(&history, &mut ledger);
    let no_room = |len| Payload::Refused { len, why: Refused::NoRoom };
    assert_eq!(the_calls(&events)[0].input, Input::Edit { old: no_room(3), new: no_room(2) });
}

// ── a read's content is the history's ────────────────────────────────

#[test]
fn a_live_result_decides_the_outcome_never_the_content() {
    let full = numbered(300, 40);
    // The UI lane's preview of it (`bounded_preview`).
    let preview = format!("{}\n\n[preview truncated — 4096 of {} bytes shown]", &full[..4096], full.len());
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    let input = json!({"path": "/w/a.rs"});
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    fold.live(&tool_use("r1", "read", input.clone()), "2026-12-12T14:02:01Z", &mut ledger);
    let ev = tool_result("r1", &preview);
    let live = fold.live(&ev, "2026-12-12T14:02:02Z", &mut ledger);
    let r = the_results(&live)[0];
    assert!(r.live && r.ran && r.read.is_none());
    assert_eq!(r.outcome, ToolOutcome::Ok);
    assert!(ledger.asked.is_empty(), "a live result is never admitted");
    // Its history copy: the content.
    let history = vec![calls(json!([call("r1", "read", input)])), results(json!([result("r1", json!(full))]))];
    let events = fold.history(&history, &mut ledger);
    assert!(the_calls(&events).is_empty(), "the same call");
    let r = the_results(&events)[0];
    assert!(!r.live);
    let read = r.read.as_ref().unwrap();
    assert_eq!(read.text, Payload::Kept(full.as_str().into()));
    let ReadView::Lines(l) = &read.view else { panic!() };
    assert!(l.complete());
    assert_eq!(ledger.asked, vec![(full.len(), Provenance::ReadResult)]);
}

#[test]
fn an_image_read_is_the_image_viewers() {
    let history = vec![
        calls(json!([call("r1", "read", json!({"path": "/w/a.png"}))])),
        results(json!([result(
            "r1",
            json!([{"type": "text", "text": "Image: /w/a.png (2x2, image/png, 1 KB)"}, {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}}])
        )])),
    ];
    let mut ledger = Ledger::default();
    let events = FileFold::new().history(&history, &mut ledger);
    assert_eq!(the_results(&events)[0].read.as_ref().unwrap().view, ReadView::Image);
    assert!(ledger.asked.is_empty());
    // Text in parts is no read's form, and a failure in parts still fails.
    let history = vec![
        calls(json!([call("r1", "read", json!({"path": "/w/a"})), call("r2", "read", json!({"path": "/w/b"}))])),
        results(json!([
            result("r1", json!([{"type": "text", "text": "1\tx\n"}, {"type": "text", "text": "2\ty\n"}])),
            result("r2", json!([{"type": "text", "text": "Tool execution failed: Permission denied"}])),
        ])),
    ];
    let events = FileFold::new().history(&history, &mut ledger);
    let rs = the_results(&events);
    assert_eq!((rs[0].outcome, &rs[0].read.as_ref().unwrap().view), (ToolOutcome::Ok, &ReadView::Unrecognized));
    assert_eq!((rs[1].outcome, rs[1].said.as_deref(), rs[1].read.is_none()), (ToolOutcome::Failed, Some("Permission denied"), true));
    assert!(ledger.asked.is_empty());
}

#[test]
fn what_never_ran_is_told_from_what_failed() {
    let history = vec![
        calls(json!([
            call("a", "write", json!({"path": "/w/a", "content": "x"})),
            call("b", "edit", json!({"path": "/w/a", "old_string": "x", "new_string": "y"})),
            call("c", "multi_edit", json!({"edits": [{"path": "/w/a", "op": "append", "text": "z"}]})),
            call("d", "read", json!({"path": "/w/bin"})),
            call("e", "write", json!({"path": "/w/a", "content": "x"})),
            call("f", "write", json!({"path": "/w/a", "content": "x"})),
        ])),
        results(json!([
            {"type": "tool_result", "tool_use_id": "a", "content": "Tool execution failed: invalid params: missing field `content`", "is_error": true},
            result("b", json!("Tool call denied: by the user")),
            result("c", json!("Tool execution failed: commit failed: second target: permission denied")),
            result("d", json!("Tool execution failed: File '/w/bin' appears to be binary (not valid UTF-8). Use `bash` with `xxd` or `file` to inspect binary files. Image files (png/jpg/gif/webp) are returned as images automatically.")),
            result("e", json!("Tool call not executed: the turn's tool budget is spent")),
            result("f", json!("Tool execution failed: Permission denied (os error 13)\nmore")),
        ])),
    ];
    let events = FileFold::new().history(&history, &mut Ledger::default());
    let rs = the_results(&events);
    let ran: Vec<bool> = rs.iter().map(|r| r.ran).collect();
    assert_eq!(ran, vec![false, false, true, true, false, true]);
    assert_eq!(rs[2].outcome, ToolOutcome::Failed);
    assert!(rs[3].binary && !rs[5].binary);
    assert_eq!(rs[5].said.as_deref(), Some("Permission denied (os error 13)"));
    assert_eq!(rs[2].said.as_deref(), Some("commit failed: second target: permission denied"));
    // A failed read keeps no content.
    assert!(rs[3].read.is_none());
}

// ── each call consumed once ───────────────────────────────────────────

#[test]
fn live_then_history_is_one_call_admitted_once() {
    let input = json!({"path": "/w/a", "content": "one\ntwo\n"});
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    let ev = tool_use("w1", "write", input.clone());
    let live = fold.live(&ev, "2026-12-12T14:02:01Z", &mut ledger);
    let c = the_calls(&live)[0];
    assert_eq!((c.call.as_ref(), c.step, c.replaces), ("w1", LIVE_STEP + 1, false));
    // An attach's replay of it: nothing again.
    fold.set_replaying(true);
    assert!(fold.live(&ev, "2026-12-12T14:02:01Z", &mut ledger).is_empty());
    fold.set_replaying(false);
    let heard: Vec<_> = [simple("tool_queued", "w1"), simple("tool_started", "w1"), tool_result("w1", "Wrote 8 bytes")]
        .iter()
        .flat_map(|e| fold.live(e, "2026-12-12T14:02:02Z", &mut ledger))
        .filter_map(|e| if let FileEvent::Heard { what, n, .. } = e { Some((what, n)) } else { None })
        .collect();
    assert_eq!(heard, vec![(Heard::Queued, 1), (Heard::Started, 2), (Heard::Result, 3)]);
    // The history's copy: the same call, its step now the history's.
    let history = vec![
        json!({"role": "user", "content": "go"}),
        calls(json!([call("w1", "write", input)])),
        results(json!([result("w1", json!("Wrote 8 bytes"))])),
    ];
    let events = fold.history(&history, &mut ledger);
    assert!(the_calls(&events).is_empty());
    assert!(events.iter().any(|e| matches!(e, FileEvent::Again { call, step: 1, place: 0, .. } if &**call == "w1")));
    assert_eq!(the_results(&events).len(), 1);
    assert_eq!(ledger.asked, vec![(8, Provenance::WriteContent)], "admitted once");
    // A replay after the history landed: still nothing.
    fold.set_replaying(true);
    assert!(fold.live(&ev, "", &mut ledger).is_empty());
}

#[test]
fn the_historys_other_input_replaces_the_live_one() {
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    fold.live(&tool_use("w1", "write", json!({"path": "/w/a", "content": "as sent"})), "", &mut ledger);
    // A hook rewrote it: the history holds what ran.
    let history = vec![calls(json!([call("w1", "write", json!({"path": "/w/a", "content": "as rewritten"}))]))];
    let events = fold.history(&history, &mut ledger);
    let c = the_calls(&events)[0];
    assert!(c.replaces);
    assert_eq!((c.call.as_ref(), c.step), ("w1", 0));
    assert_eq!(c.input, Input::Text(Payload::Kept("as rewritten".into())));
}

#[test]
fn reused_ids_are_one_key_per_call() {
    let history = vec![
        calls(json!([call("call_0", "write", json!({"path": "/w/a", "content": "1"}))])),
        results(json!([result("call_0", json!("ok"))])),
        calls(json!([call("call_0", "write", json!({"path": "/w/a", "content": "2"}))])),
        results(json!([result("call_0", json!("Tool execution failed: disk full"))])),
        calls(json!([call("call_0", "write", json!({"path": "/w/a", "content": "3"}))])),
    ];
    let mut fold = FileFold::new();
    let events = fold.history(&history, &mut Ledger::default());
    let keys: Vec<&str> = the_calls(&events).iter().map(|c| &*c.call).collect();
    assert_eq!(keys, vec!["call_0", "call_0#2", "call_0#3"]);
    let rs: Vec<(&str, ToolOutcome)> = the_results(&events).iter().map(|r| (&*r.call, r.outcome)).collect();
    assert_eq!(rs, vec![("call_0", ToolOutcome::Ok), ("call_0#2", ToolOutcome::Failed)]);
    // Live, a reused id outside a replay is another call too.
    let mut ledger = Ledger::default();
    let ev = tool_use("call_0", "write", json!({"path": "/w/a", "content": "3"}));
    let live = fold.live(&ev, "", &mut ledger);
    assert_eq!(&*the_calls(&live)[0].call, "call_0#4");
}

#[test]
fn a_reset_response_drops_its_live_calls() {
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    fold.live(&tool_use("w1", "write", json!({"path": "/w/a", "content": "x"})), "", &mut ledger);
    fold.live(&tool_use("b1", "bash", json!({"command": "rm -f /w/a"})), "", &mut ledger);
    let dropped: Vec<String> = fold
        .live(&llm(json!({"kind": "llm", "llm": "response_reset"})), "", &mut ledger)
        .into_iter()
        .filter_map(|e| if let FileEvent::Dropped { call } = e { Some(call.to_string()) } else { None })
        .collect();
    assert_eq!(dropped, vec!["w1", "b1"]);
    // Its retry: the same ids are new calls, nothing heard of the dropped.
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    let retry = tool_use("w1", "write", json!({"path": "/w/a", "content": "x"}));
    let again = fold.live(&retry, "", &mut ledger);
    let c = the_calls(&again)[0];
    assert_eq!((&*c.call, c.step), ("w1", LIVE_STEP + 2));
    assert!(fold.live(&simple("tool_started", "b1"), "", &mut ledger).is_empty());
}

#[test]
fn a_reset_drops_only_its_own_unlanded_calls_and_live_times_are_kept() {
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    // An earlier response's call, still running.
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    let r0 = tool_use("r0", "read", json!({"path": "/w/a"}));
    let c = fold.live(&r0, "2026-12-12T14:02:01Z", &mut ledger);
    assert_eq!(the_calls(&c)[0].at.as_deref(), Some("2026-12-12T14:02:01Z"));
    let c = fold.live(&r0, "", &mut ledger);
    assert!(c.is_empty(), "the same call, live again");
    fold.live(&llm(json!({"kind": "llm", "llm": "response_start"})), "", &mut ledger);
    let w1 = tool_use("w1", "write", json!({"path": "/w/a", "content": "x"}));
    let w2 = tool_use("w2", "write", json!({"path": "/w/b", "content": "y"}));
    let c = fold.live(&w1, "", &mut ledger);
    assert_eq!(the_calls(&c)[0].at, None, "no time is never now");
    fold.live(&w2, "", &mut ledger);
    // w1's history lands: it is the history's now, never dropped.
    fold.history(
        &[json!({"role": "user", "content": "go"}), calls(json!([call("w1", "write", json!({"path": "/w/a", "content": "x"}))]))],
        &mut ledger,
    );
    let dropped: Vec<String> = fold
        .live(&llm(json!({"kind": "llm", "llm": "response_reset"})), "", &mut ledger)
        .into_iter()
        .filter_map(|e| if let FileEvent::Dropped { call } = e { Some(call.to_string()) } else { None })
        .collect();
    assert_eq!(dropped, vec!["w2"]);
    // The earlier call is still heard; a live failure says its first line.
    let ev = tool_result("r0", "Tool execution failed: No such file or directory (os error 2)");
    let heard = fold.live(&ev, "2026-12-12T14:02:09Z", &mut ledger);
    let r = the_results(&heard)[0];
    assert_eq!(
        (&*r.call, r.outcome, r.said.as_deref(), r.at.as_deref()),
        ("r0", ToolOutcome::Failed, Some("No such file or directory (os error 2)"), Some("2026-12-12T14:02:09Z"))
    );
    let ev = tool_result("w1", "ok");
    let ok = fold.live(&ev, "", &mut ledger);
    assert_eq!(the_results(&ok)[0].said, None);
}

#[test]
fn a_shell_call_carries_its_command_and_tool() {
    let history = vec![calls(json!([
        call("s1", "bash", json!({"command": "sed -i s/a/b/ /w/a"})),
        call("p1", "powershell", json!({"command": "Remove-Item x"}))
    ]))];
    let events = FileFold::new().history(&history, &mut Ledger::default());
    let shells: Vec<(&str, &str)> =
        events.iter().filter_map(|e| if let FileEvent::Shell(s) = e { Some((s.tool, s.command)) } else { None }).collect();
    assert_eq!(shells, vec![("bash", "sed -i s/a/b/ /w/a"), ("powershell", "Remove-Item x")]);
}

/// When a call ran, no earlier than (its `since`): the last time the
/// history stamped before its own message. The CLI stamps a round's call
/// and its results together, after they ran, so a call's own time bounds it
/// only from above; its round's request went out after the message before
/// it was stamped. With no earlier stamp (a legacy history's start), or
/// live, unknown: a live event's time is when the session's actor
/// forwarded it, which can be after the call ran (Shady, #175 round 2).
#[test]
fn a_call_ran_no_earlier_than_the_last_stamp_before_its_message() {
    let at = |s: u32| format!("2026-12-12T14:0{s}:00Z");
    let stamped = |role: &str, content: Value, s: u32| json!({"role": role, "content": content, "_synaps_at": at(s)});
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    let first = [
        json!({"role": "user", "content": "a legacy prompt"}),
        stamped("assistant", json!([call("c1", "read", json!({"path": "/w/a"}))]), 3),
        stamped("user", json!([result("c1", json!("1\tx\n"))]), 3),
        json!({"role": "user", "content": "no time"}),
        stamped(
            "assistant",
            json!([call("c2", "write", json!({"path": "/w/a", "content": "x"})), call("c3", "bash", json!({"command": "rm /w/b"}))]),
            5,
        ),
    ];
    let events = fold.history(&first, &mut ledger);
    let c = the_calls(&events);
    assert_eq!((c[0].since.as_deref(), c[0].at.as_deref()), (None, Some(&*at(3))), "nothing stamped before it");
    assert_eq!((c[1].since.as_deref(), c[1].at.as_deref()), (Some(&*at(3)), Some(&*at(5))), "the last stamp, not the message's");
    let shell = events.iter().find_map(|e| if let FileEvent::Shell(s) = e { Some(s) } else { None }).unwrap();
    assert_eq!(shell.since.as_deref(), Some(&*at(3)));
    // An append: what was stamped before still counts.
    let append = [stamped("assistant", json!([call("c4", "read", json!({"path": "/w/a"}))]), 7)];
    let events = fold.history(&append, &mut ledger);
    assert_eq!(the_calls(&events)[0].since.as_deref(), Some(&*at(5)));
    // Live: its time is the forwarding's, which can follow the run; nor is
    // the history's last stamp (14:07) proved before it. Unknown.
    let (c5, c6) = (tool_use("c5", "read", json!({"path": "/w/a"})), tool_use("c6", "read", json!({"path": "/w/b"})));
    let live = fold.live(&c5, "2026-12-12T14:08:30.250Z", &mut ledger);
    let c = the_calls(&live);
    assert_eq!((c[0].since.as_deref(), c[0].at.as_deref()), (None, Some("2026-12-12T14:08:30.250Z")));
    let live = fold.live(&c6, "", &mut ledger);
    assert_eq!((the_calls(&live)[0].since.as_deref(), the_calls(&live)[0].at.as_deref()), (None, None), "no time is never now");
    // Its history copy says the history's bound, which the desk takes.
    let landed = [stamped("user", json!("go on"), 8), stamped("assistant", json!([call("c5", "read", json!({"path": "/w/a"}))]), 9)];
    let copy = fold.history(&landed, &mut ledger);
    let again = copy.iter().find_map(|e| if let FileEvent::Again { since, at, .. } = e { Some((since.clone(), at.clone())) } else { None });
    assert_eq!(again, Some((Some(at(8).into()), Some(at(9).into()))));
}
