//! Shady #196 R196-02: a history replaced while a turn's round is open (a
//! resync: the daemon's `Messages` reply, its last round checkpoint), what
//! the daemon dropped for this connection (its lag notice), and round 2's
//! lifecycle matrix of where a call's result is fenced. Shady #197
//! R197-01: a call kept by a reply that landed before its turn's end, and
//! the fold after that end. R197-05: the running turn's rows through a
//! fold of the same history; R197-03: a reconnect past a lag's gap.
//!
//! The daemon's word (SynapsCLI `dev` `013d1c47`, `agent-engine`): a
//! history it sends holds whole rounds only, each call with its result
//! (`runtime/stream.rs` ROUND CHECKPOINT; a cancel's results; an
//! interrupted turn's open call dropped, `session/actor.rs`
//! `keep_streamed_partial`); the open round is never in one; a `Messages`
//! reply is that history alone, no replay (`session/actor.rs`
//! `SessionQuery::Messages`).

use serde_json::{Value, json};

use super::*;
use crate::protocol::{Attached, DaemonFrame, SessionEvent, decode_event, decode_frame};

fn ev(v: Value) -> SessionEvent {
    decode_event(&v).unwrap_or_else(|e| panic!("{e}: {v}"))
}

fn llm(v: Value) -> SessionEvent {
    ev(json!({"ev": "stream", "event": v}))
}

fn turn() -> SessionEvent {
    SessionEvent::TurnStarted { turn_baseline: 0, trigger: String::new(), user_text: None }
}

fn idle() -> SessionEvent {
    ev(json!({"ev": "idle"}))
}

fn lagged() -> SessionEvent {
    ev(json!({"ev": "system_notice", "text": "event stream lagged; 9 dropped"}))
}

fn text(s: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "text", "text": s}))
}

fn start(id: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "tool_use_start", "tool_name": "bash", "tool_id": id}))
}

fn use_(id: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {"command": "make"}}))
}

fn queued(id: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "tool_queued", "tool_id": id}))
}

fn started(id: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "tool_started", "tool_id": id}))
}

fn delta(id: &str, d: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": id, "delta": d}))
}

fn result(id: &str, r: &str) -> SessionEvent {
    llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": r}))
}

fn user(s: &str) -> Value {
    json!({"role": "user", "content": s})
}

/// An assistant message: `said`, then a call of each of `ids`.
fn called(said: &str, ids: &[&str]) -> Value {
    let mut content = vec![json!({"type": "text", "text": said})];
    content.extend(ids.iter().map(|id| json!({"type": "tool_use", "id": id, "name": "bash", "input": {"command": "make"}})));
    json!({"role": "assistant", "content": content})
}

/// The user message of `results` (`(call, its result)`).
fn results(results: &[(&str, &str)]) -> Value {
    let content: Vec<Value> = results.iter().map(|(id, r)| json!({"type": "tool_result", "tool_use_id": id, "content": r})).collect();
    json!({"role": "user", "content": content})
}

/// `messages`, then `m`.
fn and(messages: &[Value], m: Value) -> Vec<Value> {
    let mut all = messages.to_vec();
    all.push(m);
    all
}

fn replace(t: &mut Transcript, messages: &[Value]) {
    t.apply_update(&HistoryUpdate::Replace { messages: messages.to_vec() }).unwrap();
}

fn append(t: &mut Transcript, base_len: usize, messages: &[Value]) {
    t.apply_update(&HistoryUpdate::Append { base_len, messages: messages.to_vec() }).unwrap();
}

/// An attach snapshot of `messages`, its replay `replay` (events' JSON).
fn attached(messages: &[Value], streaming: bool, replay: &[Value]) -> Attached {
    let mut a: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{}/tests/fixtures/attached_history.json", env!("CARGO_MANIFEST_DIR"))).unwrap(),
    )
    .unwrap();
    a["conversation"]["api_messages"] = json!(messages);
    a["conversation"]["messages_len"] = json!(messages.len());
    a["conversation"]["pending_events_len"] = json!(0);
    let sid = a["meta"]["id"].clone();
    a["replay"] = replay.iter().enumerate().map(|(k, e)| json!({"session_id": sid, "seq": k + 1, "ts": "t", "event": e})).collect();
    a["streaming"] = json!(streaming);
    let DaemonFrame::Attached(a) = decode_frame(&a.to_string()).unwrap() else { panic!() };
    *a
}

/// A row, as a test compares it: what it is, and when its call (or text).
#[derive(Debug, Clone, PartialEq)]
struct Row {
    id: u64,
    rev: u64,
    kind: ItemKind,
    text: String,
    streaming: bool,
    tool: Option<ToolCall>,
}

/// Every row but the notes this client added.
fn rows(t: &Transcript) -> Vec<Row> {
    t.items()
        .iter()
        .filter(|i| !i.is_note())
        .map(|i| Row { id: i.id, rev: i.rev, kind: i.kind, text: i.text.clone(), streaming: i.streaming, tool: i.tool.clone() })
        .collect()
}

/// Call `id`'s rows (one, unless a fold doubled it).
fn calls(t: &Transcript, id: &str) -> Vec<Row> {
    rows(t).into_iter().filter(|r| r.tool.as_ref().is_some_and(|c| c.tool_id == id)).collect()
}

/// Call `id`'s one row.
fn call(t: &Transcript, id: &str) -> Row {
    let mut c = calls(t, id);
    assert_eq!(c.len(), 1, "call {id}: {} rows", c.len());
    c.remove(0)
}

fn held(r: &Row) -> (String, Option<Whole>, bool, Option<ToolStatus>) {
    let t = r.tool.as_ref().unwrap();
    (t.result.clone(), t.whole, t.landed, t.status)
}

/// The rows' kinds and words (a call by its id), in order.
fn shape(t: &Transcript) -> Vec<String> {
    rows(t)
        .iter()
        .map(|r| match &r.tool {
            Some(c) => format!("call {}", c.tool_id),
            None => format!("{:?} {}", r.kind, r.text),
        })
        .collect()
}

/// R196-02: the daemon's `Messages` reply is its last round checkpoint;
/// the round still open is never in it. A replacement that is the history
/// already folded (a resync's reply, nothing committed since) changes no
/// row: the open round's text, a call that streams on (below, at and past
/// `PREVIEW_MAX`) and one whose result came are kept as they were (same
/// ids and revisions), and the call's output goes on as one stream; the
/// landed one stays fenced. Its round's checkpoint then makes them its
/// history: one row each.
#[test]
fn a_resync_mid_stream_keeps_the_open_round() {
    let big = "x".repeat(2 * PREVIEW_MAX);
    let bound = "y".repeat(PREVIEW_MAX);
    let lines: String = (0..300).map(|n| format!("line {n}\n")).collect();
    let streams: Vec<Vec<&str>> = vec![vec!["short\n"], vec![&bound], vec![&big], lines.split_inclusive('\n').collect()];
    let mut lost = Vec::new();
    for (k, before) in streams.iter().enumerate() {
        let mut t = Transcript::new();
        t.apply(&turn());
        append(&mut t, 0, &[user("go")]);
        t.apply(&text("Let me look."));
        t.apply(&start("a"));
        t.apply(&use_("a"));
        t.apply(&start("b"));
        t.apply(&use_("b"));
        let mut out = String::new();
        for d in before {
            t.apply(&delta("b", d));
            out.push_str(d);
        }
        t.apply(&delta("a", "partial"));
        t.apply(&result("a", "done\n"));
        let was = rows(&t);
        // The resync's reply: the round checkpoint folded already.
        replace(&mut t, &[user("go")]);
        let now = rows(&t);
        if now != was {
            lost.push(format!("case {k}: {:?} became {:?}", shape_of(&was), shape(&t)));
            continue;
        }
        for d in ["more\n", big.as_str(), "end"] {
            t.apply(&delta("b", d));
            out.push_str(d);
        }
        t.apply(&delta("a", "late"));
        assert_eq!(held(&call(&t, "b")), (preview(&out), whole(&out), false, Some(ToolStatus::Running)), "case {k}: one stream");
        assert_eq!(held(&call(&t, "a")), ("done\n".into(), None, true, Some(ToolStatus::Done)), "case {k}: still fenced");
        let last = format!("{out}\n[exit 0]");
        t.apply(&result("b", &last));
        let ids = (call(&t, "a").id, call(&t, "b").id);
        append(&mut t, 1, &[called("Let me look.", &["a", "b"]), results(&[("a", "done\n"), ("b", &last)])]);
        assert_eq!(shape(&t), ["User go", "Assistant Let me look.", "call a", "call b"], "case {k}");
        assert_eq!((call(&t, "a").id, call(&t, "b").id), ids, "case {k}: the same rows");
        assert_eq!(held(&call(&t, "b")), (preview(&last), whole(&last), true, Some(ToolStatus::Done)), "case {k}");
    }
    assert!(lost.is_empty(), "a resync lost the open round:\n{}", lost.join("\n"));
}

fn shape_of(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match &r.tool {
            Some(c) => format!("call {}", c.tool_id),
            None => format!("{:?} {}", r.kind, r.text),
        })
        .collect()
}

/// R196-02, the daemon dropped a round's checkpoint for this connection
/// (its lag notice), then the resync's reply holds that round: its call
/// is the history's (its result), and the calls of the round still open,
/// which no history holds yet, are kept whole, the same rows (one's output
/// going on, one's result fenced), the board's live log hearing them as a
/// round after that history. That round's other rows (text) are the
/// history's word: none until its checkpoint, which then has it all,
/// once. A kept call whose response is retried goes with it.
#[test]
fn a_resync_past_a_dropped_checkpoint_keeps_the_open_rounds_calls() {
    let first = [user("go"), called("First.", &["a"]), results(&[("a", "one\n")])];
    // The open round: `b` streams, `c`'s result came.
    let open = |t: &mut Transcript| {
        t.apply(&text("Second."));
        t.apply(&use_("b"));
        t.apply(&use_("c"));
        t.apply(&result("c", "two\n"));
        t.apply(&delta("b", "abc\n"));
    };
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &[user("go")]);
    t.apply(&text("First."));
    t.apply(&use_("a"));
    t.apply(&result("a", "one\n"));
    // The round's checkpoint is among what was dropped.
    t.apply(&lagged());
    open(&mut t);
    let (b, c) = (call(&t, "b"), call(&t, "c"));
    replace(&mut t, &first);
    assert_eq!(shape(&t), ["User go", "Assistant First.", "call a", "call b", "call c"], "the open round's calls, kept");
    assert_eq!(held(&call(&t, "a")), ("one\n".into(), None, true, Some(ToolStatus::Done)), "the history's");
    assert_eq!((call(&t, "b"), call(&t, "c")), (b.clone(), c.clone()), "the same rows, as they were");
    // The board's live turn: as one that folded that history, then heard the round.
    let mut heard = Transcript::new();
    heard.apply(&turn());
    append(&mut heard, 0, &first);
    open(&mut heard);
    assert_eq!(t.live_log.events(), heard.live_log.events(), "the live log");
    t.apply(&delta("b", "def\n"));
    t.apply(&delta("c", "late\n"));
    assert_eq!(held(&call(&t, "b")), ("abc\ndef\n".into(), None, false, Some(ToolStatus::Running)), "its output goes on");
    assert_eq!(held(&call(&t, "c")), ("two\n".into(), None, true, Some(ToolStatus::Done)), "fenced");
    let last = "abc\ndef\n[exit 0]";
    t.apply(&result("b", last));
    heard.apply(&result("b", last));
    assert_eq!(t.live_log.events(), heard.live_log.events(), "the live log, its result");
    append(&mut t, 3, &[called("Second.", &["b", "c"]), results(&[("b", last), ("c", "two\n")])]);
    assert_eq!(shape(&t), ["User go", "Assistant First.", "call a", "Assistant Second.", "call b", "call c"]);
    assert_eq!((call(&t, "b").id, call(&t, "c").id), (b.id, c.id), "the same rows, the history's now");
    assert_eq!(held(&call(&t, "b")), (last.into(), None, true, Some(ToolStatus::Done)));
    // A response still streaming (its call's input) when the reply came,
    // then retried: its call goes with it.
    let response = |what: &str| llm(json!({"kind": "llm", "llm": what}));
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &[user("go")]);
    t.apply(&response("response_start"));
    t.apply(&text("First."));
    t.apply(&use_("a"));
    t.apply(&result("a", "one\n"));
    t.apply(&lagged());
    t.apply(&response("response_start"));
    t.apply(&start("b"));
    replace(&mut t, &first);
    assert_eq!(shape(&t), ["User go", "Assistant First.", "call a", "call b"], "kept, its input streaming");
    t.apply(&response("response_reset"));
    assert_eq!(shape(&t), ["User go", "Assistant First.", "call a"], "the retried response's call went with it");
}

/// R196-02: no turn runs: the history the daemon sends has the word. The
/// same one again, or one without a call, takes the rows it doesn't hold
/// (a turn that ended with no history for them), as any other fold does.
#[test]
fn no_turn_running_the_history_has_the_word() {
    for again in [vec![user("go")], vec![user("go"), user("next")]] {
        let mut t = Transcript::new();
        t.apply(&turn());
        append(&mut t, 0, &[user("go")]);
        t.apply(&text("partial"));
        t.apply(&use_("a"));
        t.apply(&delta("a", "abc\n"));
        t.apply(&idle());
        let n = again.len();
        replace(&mut t, &again);
        assert_eq!(shape(&t), ["User go", "User next"][..n], "{n} messages");
    }
}

/// Shady #197 R197-01: a resync's reply can land before its turn ends (the
/// daemon answers a query and streams on, in either order). A lag dropped
/// a retried response's reset and the checkpoint without its call, so the
/// reply is the turn's final history and its last digest agrees; a turn
/// runs, so the call is kept (rule 4). The turn's end keeps it too
/// (cancelled, as any call a turn leaves). The client asks for the
/// history again once the turn ends ([`crate::Client`]): that reply takes
/// it, and so does any fold while the next turn runs, the same history or
/// not, since the call is no running turn's. The next turn's own calls are
/// kept. A call the history holds stays the history's, one row.
#[test]
fn a_call_kept_past_its_turns_end_goes_with_the_next_fold() {
    let response = |what: &str| llm(json!({"kind": "llm", "llm": what}));
    // The turn's final history: the retry's text and call `c`, its result.
    let done = [user("go"), called("Done.", &["c"]), results(&[("c", "ok\n")])];
    let ends = [("idle", idle()), ("aborted", ev(json!({"ev": "aborted"})))];
    // What comes after the turn's end, the rows then.
    type After = fn(&mut Transcript, &[Value]);
    let after: [(&str, After, &[&str]); 4] = [
        ("the history asked for again", |t, done| replace(t, done), &["User go", "Assistant Done.", "call c"]),
        (
            "the next turn's resync, the same history",
            |t, done| {
                t.apply(&turn());
                replace(t, done);
            },
            &["User go", "Assistant Done.", "call c"],
        ),
        (
            "the next turn's resync, past it",
            |t, done| {
                t.apply(&turn());
                t.apply(&use_("d"));
                replace(t, &and(done, user("next")));
            },
            &["User go", "Assistant Done.", "call c", "User next", "call d"],
        ),
        (
            "the next turn's checkpoint",
            |t, done| {
                t.apply(&turn());
                append(t, done.len(), &[user("next")]);
            },
            &["User go", "Assistant Done.", "call c", "User next"],
        ),
    ];
    let mut wrong = Vec::new();
    for (end, end_ev) in &ends {
        for (what, then, rows_then) in &after {
            let mut t = Transcript::new();
            t.apply(&turn());
            append(&mut t, 0, &[user("go")]);
            t.apply(&response("response_start"));
            t.apply(&text("Let me."));
            t.apply(&start("a"));
            // Dropped: the reset, the retry, its checkpoint (`done`), the digest.
            t.apply(&lagged());
            replace(&mut t, &done);
            assert_eq!(shape(&t), ["User go", "Assistant Done.", "call c", "call a"], "{end}: kept while its turn runs");
            let c = call(&t, "c").id;
            t.apply(end_ev);
            assert_eq!(call(&t, "a").tool.unwrap().status, Some(ToolStatus::Cancelled), "{end}: the turn's end keeps it");
            then(&mut t, &done);
            if shape(&t) != *rows_then {
                wrong.push(format!("{end}, {what}: {:?}", shape(&t)));
            } else {
                assert_eq!(call(&t, "c").id, c, "{end}, {what}: the same row");
            }
        }
    }
    assert!(wrong.is_empty(), "a call kept past its turn's end:\n{}", wrong.join("\n"));
}

/// R197-01: a call a turn left with no fold since (an interrupted turn's,
/// which the daemon's history drops) stays when that turn ends, cancelled,
/// as before: a turn's end takes no row. It is no next turn's open round:
/// that turn's resync takes it, the history folded already or not, and
/// keeps that turn's own call.
#[test]
fn a_call_an_ended_turn_left_is_no_next_turns() {
    for again in [true, false] {
        let mut t = Transcript::new();
        t.apply(&turn());
        append(&mut t, 0, &[user("go")]);
        // The last row made before the next turn starts.
        t.apply(&use_("a"));
        t.apply(&idle());
        assert_eq!(call(&t, "a").tool.unwrap().status, Some(ToolStatus::Cancelled), "again {again}: the turn's end keeps it");
        t.apply(&turn());
        t.apply(&use_("b"));
        let b = call(&t, "b");
        let history = if again { vec![user("go")] } else { vec![user("go"), user("next")] };
        replace(&mut t, &history);
        let rows_then: &[&str] = if again { &["User go", "call b"] } else { &["User go", "User next", "call b"] };
        assert_eq!(shape(&t), rows_then, "again {again}");
        assert_eq!(call(&t, "b"), b, "again {again}: the running turn's, as it was");
    }
}

/// Shady #197 R197-05: a reply of the history folded already that a call
/// a turn that ended left forces to fold (rule 1's exception) keeps every
/// row the running turn made since the last fold as it was, where it was
/// (its id, rev, text and stream): the prompt, thinking, text, calls and
/// notes, none of which that history can hold. Nothing of the turn blinks
/// out or moves until its checkpoint, and the live log hears it again as a
/// clean run heard it: a response's start where it was (one nothing came
/// in yet included, the turn's only one too: Shady #198 R198-02, a
/// boundary kept with no row to keep), a new round after an unanswered
/// call, no note. A
/// delta after goes on in the same row; a reset takes the open response's
/// rows, never the prompt or a round before them. A reply past that
/// history keeps the turn's calls alone (rule 5: the history's word on
/// the rest).
#[test]
fn a_forced_fold_of_the_same_history_keeps_the_running_turns_rows() {
    fn response(what: &str) -> SessionEvent {
        llm(json!({"kind": "llm", "llm": what}))
    }
    fn prompt(t: &mut Transcript, said: Option<&str>) {
        t.apply(&SessionEvent::TurnStarted { turn_baseline: 3, trigger: "user".into(), user_text: said.map(Into::into) });
    }
    fn one(t: &mut Transcript) {
        t.apply(&response("response_start"));
        t.apply(&llm(json!({"kind": "llm", "llm": "thinking", "text": "Hmm."})));
        t.apply(&use_("b"));
        t.apply(&delta("b", "out\n"));
        t.apply(&text("On it"));
    }
    // A round whose checkpoint a lag dropped (and its call's result, if
    // `answered` is false), and the next response.
    fn two(t: &mut Transcript, answered: bool) {
        t.apply(&response("response_start"));
        t.apply(&text("First."));
        t.apply(&use_("b"));
        if answered {
            t.apply(&result("b", "ok\n"));
        } else {
            t.apply(&delta("b", "out\n"));
        }
        t.apply(&lagged());
        t.apply(&response("response_start"));
    }
    // The turn's final history: its retried response's text and call `c`.
    let done = [user("go"), called("Done.", &["c"]), results(&[("c", "ok\n")])];
    // The next turn, streaming before the reconciliation's reply lands; its
    // rows then (notes aside), and after a reset.
    type Next = fn(&mut Transcript);
    let one_rows: &[&str] = &["User next", "Thinking Hmm.", "call b", "Assistant On it"];
    let two_rows: &[&str] = &["User next", "Assistant First.", "call b", "Assistant Second"];
    let cases: [(&str, Next, &[&str], &[&str]); 7] = [
        (
            "a prompt, a response",
            |t| {
                prompt(t, Some("next"));
                one(t);
            },
            one_rows,
            &["User next"],
        ),
        (
            "no prompt",
            |t| {
                prompt(t, None);
                one(t);
            },
            &one_rows[1..],
            &[],
        ),
        (
            "a notice before the response",
            |t| {
                prompt(t, Some("next"));
                t.apply(&lagged());
                one(t);
            },
            one_rows,
            &["User next"],
        ),
        (
            "a second response",
            |t| {
                prompt(t, Some("next"));
                two(t, true);
                t.apply(&text("Second"));
            },
            two_rows,
            &two_rows[..3],
        ),
        (
            "a second response, nothing in it yet",
            |t| {
                prompt(t, Some("next"));
                two(t, true);
            },
            &two_rows[..3],
            &two_rows[..3],
        ),
        (
            "a second response after an unanswered call",
            |t| {
                prompt(t, Some("next"));
                two(t, false);
                t.apply(&text("Second"));
            },
            two_rows,
            &two_rows[..3],
        ),
        (
            "no prompt, a response nothing in it yet: no row",
            |t| {
                prompt(t, None);
                t.apply(&response("response_start"));
            },
            &[],
            &[],
        ),
    ];
    let history = ["User go", "Assistant Done.", "call c"];
    // Every row, the notes too.
    let every = |t: &Transcript| -> Vec<Row> {
        t.items()
            .iter()
            .map(|i| Row { id: i.id, rev: i.rev, kind: i.kind, text: i.text.clone(), streaming: i.streaming, tool: i.tool.clone() })
            .collect()
    };
    for (case, next, turn_rows, reset_rows) in cases {
        // A lag dropped the reset of a response with call `a` and the
        // checkpoint without it: the reply mid-turn kept `a` (rule 4).
        let mut t = Transcript::new();
        t.apply(&turn());
        append(&mut t, 0, &[user("go")]);
        t.apply(&response("response_start"));
        t.apply(&text("Let me."));
        t.apply(&start("a"));
        t.apply(&lagged());
        replace(&mut t, &done);
        t.apply(&idle());
        next(&mut t);
        // The same turns with nothing dropped.
        let mut clean = Transcript::new();
        clean.apply(&turn());
        append(&mut clean, 0, &done);
        clean.apply(&idle());
        next(&mut clean);

        assert_eq!(shape(&t), [&history[..], &["call a"][..], turn_rows].concat(), "{case}: before");
        let mut was = every(&t);
        was.retain(|r| r.tool.as_ref().is_none_or(|c| c.tool_id != "a"));
        let turn_from = t.turn_from;
        replace(&mut t, &done);
        assert!(calls(&t, "a").is_empty(), "{case}: the ended turn's call goes");
        assert_eq!(shape(&t), [&history[..], turn_rows].concat(), "{case}: the running turn's rows stay");
        assert_eq!(shape_of(&every(&t)), shape_of(&was), "{case}: every row where it was, the notes too");
        let turns = |rows: Vec<Row>| rows.into_iter().filter(|r| r.id > turn_from).collect::<Vec<_>>();
        assert_eq!(turns(every(&t)), turns(was), "{case}: the running turn's as they were (ids, revs, text, stream)");
        assert_eq!(t.live_log.events(), clean.live_log.events(), "{case}: the live log hears the turn again");
        // A delta after: the same row, if one streams.
        let last = rows(&t).last().cloned().unwrap();
        for t in [&mut t, &mut clean] {
            t.apply(&text(" more"));
        }
        if last.streaming {
            let now = rows(&t).last().cloned().unwrap();
            assert_eq!((now.id, now.text), (last.id, format!("{} more", last.text)), "{case}: goes on");
        }
        // A reset: the open response's rows, not the prompt or a round before.
        for t in [&mut t, &mut clean] {
            t.apply(&response("response_reset"));
        }
        assert_eq!(shape(&t), [&history[..], reset_rows].concat(), "{case}: reset");
        assert_eq!(t.live_log.events(), clean.live_log.events(), "{case}: the live log, reset");
    }

    // A reply past that history: the turn keeps its calls alone.
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &[user("go")]);
    t.apply(&response("response_start"));
    t.apply(&start("a"));
    t.apply(&lagged());
    replace(&mut t, &done);
    t.apply(&idle());
    (cases[0].1)(&mut t);
    replace(&mut t, &and(&done, user("other")));
    assert_eq!(shape(&t), [&history[..], &["User other", "call b"][..]].concat(), "past it");
}

/// R197-01: a call that runs on through a resync's reply mid-turn (rule 4,
/// or rule 1's history folded already) is one row once a history holds
/// it, the same row: its checkpoint's, then the history asked for again
/// after the turn's end; or, that checkpoint dropped too, the reply after
/// the turn's end.
#[test]
fn a_call_kept_through_a_resync_is_one_row_after_its_turn() {
    let first = [user("go"), called("First.", &["a"]), results(&[("a", "one\n")])];
    let last = "out\n[exit 0]";
    for (mid, dropped) in [("the same history", false), ("past a dropped checkpoint", true)] {
        for checkpoint in [true, false] {
            let mut t = Transcript::new();
            t.apply(&turn());
            append(&mut t, 0, &[user("go")]);
            t.apply(&text("First."));
            t.apply(&use_("a"));
            t.apply(&result("a", "one\n"));
            // The round's checkpoint: dropped (the lag), or folded.
            if !dropped {
                append(&mut t, 1, &first[1..]);
            }
            t.apply(&lagged());
            t.apply(&text("On it."));
            t.apply(&use_("b"));
            t.apply(&delta("b", "out\n"));
            replace(&mut t, &first);
            let b = call(&t, "b").id;
            t.apply(&result("b", last));
            let round = [first.to_vec(), vec![called("On it.", &["b"]), results(&[("b", last)])]].concat();
            if checkpoint {
                append(&mut t, 3, &round[3..]);
            }
            t.apply(&idle());
            replace(&mut t, &round);
            let case = format!("{mid}, checkpoint {checkpoint}");
            assert_eq!(shape(&t), ["User go", "Assistant First.", "call a", "Assistant On it.", "call b"], "{case}");
            assert_eq!(call(&t, "b").id, b, "{case}: the same row");
            assert_eq!(held(&call(&t, "b")), (last.into(), None, true, Some(ToolStatus::Done)), "{case}");
        }
    }
}

/// R196-02: a replacement that holds a call without its result (the
/// daemon never sends one; an older daemon's, a legacy session's might)
/// doesn't take a result this transcript has for the same call: one that
/// landed stays landed (its text, size, status and fence), output that
/// came stays, going on. A replacement that holds its result has the
/// last word; one that rewrote the call away when no turn runs, or a
/// swapped conversation's, has it too.
#[test]
fn a_replacement_without_a_result_keeps_the_one_that_landed() {
    let lines: String = (0..900).map(|n| format!("line {n}\n")).collect();
    let open = [user("go"), called("Run it.", &["a"])];
    // The history holds the call alone; its result came live.
    let landed = |r: &str| {
        let mut t = Transcript::new();
        t.apply(&turn());
        append(&mut t, 0, &open);
        t.apply(&started("a"));
        t.apply(&result("a", r));
        t
    };
    let mut lost = Vec::new();
    for r in ["done\n", lines.as_str()] {
        let fenced = (preview(r), whole(r), true, Some(ToolStatus::Done));
        // A turn runs: a longer replacement, and the same one again.
        for (what, again) in [("longer", and(&open, user("and"))), ("the same", open.to_vec())] {
            let mut t = landed(r);
            let was = call(&t, "a").tool;
            replace(&mut t, &again);
            t.apply(&delta("a", "late\n"));
            if held(&call(&t, "a")) != fenced || call(&t, "a").tool != was {
                lost.push(format!("{} B, a turn runs, {what}: {:?}", r.len(), held(&call(&t, "a"))));
            }
        }
        // No turn runs.
        let mut t = landed(r);
        t.apply(&idle());
        replace(&mut t, &and(&open, user("and")));
        if held(&call(&t, "a")) != fenced {
            lost.push(format!("{} B, idle: {:?}", r.len(), held(&call(&t, "a"))));
        }
        // Its result in the replacement: that one.
        let mut t = landed(r);
        replace(&mut t, &and(&open, results(&[("a", "other\n")])));
        assert_eq!(held(&call(&t, "a")), ("other\n".into(), None, true, Some(ToolStatus::Done)), "the history's result");
        // Rewritten away, no turn running: gone.
        let mut t = landed(r);
        t.apply(&idle());
        replace(&mut t, &[user("go"), user("again")]);
        assert!(calls(&t, "a").is_empty(), "rewritten away");
    }
    // Output that came, no result: kept, and goes on.
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &open);
    t.apply(&delta("a", "abc\n"));
    replace(&mut t, &and(&open, user("and")));
    t.apply(&delta("a", "def\n"));
    if held(&call(&t, "a")) != ("abc\ndef\n".into(), None, false, Some(ToolStatus::Running)) {
        lost.push(format!("output, no result: {:?}", held(&call(&t, "a"))));
    }
    // Output that came, then a gap: kept, the gap too.
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &open);
    t.apply(&delta("a", "abc\n"));
    t.apply(&lagged());
    replace(&mut t, &and(&open, user("and")));
    t.apply(&delta("a", "def\n"));
    if held(&call(&t, "a")) != ("abc\n".into(), None, false, Some(ToolStatus::Running)) {
        lost.push(format!("output, a gap, no result: {:?}", held(&call(&t, "a"))));
    }
    // Another conversation (a resume): nothing carried.
    let mut t = landed("done\n");
    t.apply(&ev(json!({"ev": "resumed", "id": 7, "old_id": "s", "new_id": "r", "via": null, "clamp_notice": null})));
    replace(&mut t, &open);
    assert_eq!(held(&call(&t, "a")), (String::new(), None, false, Some(ToolStatus::Running)), "a swapped conversation's");
    assert!(lost.is_empty(), "a replacement without its result took a result that came:\n{}", lost.join("\n"));
}

/// R196-02: the daemon dropped events for this connection (its lag
/// notice, where they would have been): a call open then may have lost
/// output there, so what it holds is what came before; a delta after is
/// not put after that hole (nor counted). Its result ends that. A call
/// whose result came before, or that starts after, isn't touched.
#[test]
fn a_lag_closes_an_open_calls_delta_lane_until_its_result() {
    let big = "x".repeat(2 * PREVIEW_MAX);
    let mut wrote = Vec::new();
    for before in ["abc\n", big.as_str()] {
        let mut t = Transcript::new();
        t.apply(&turn());
        append(&mut t, 0, &[user("go")]);
        t.apply(&use_("a"));
        t.apply(&delta("a", before));
        t.apply(&use_("b"));
        t.apply(&result("b", "done\n"));
        let b = call(&t, "b");
        t.apply(&lagged());
        let a = call(&t, "a");
        for d in ["XYZ\n", "", big.as_str()] {
            t.apply(&delta("a", d));
        }
        let now = call(&t, "a");
        if held(&now) != held(&a) {
            wrote.push(format!(
                "{} B before: it holds {} B, whole {:?}",
                before.len(),
                now.tool.unwrap().result.len(),
                held(&call(&t, "a")).1
            ));
        }
        assert_eq!(call(&t, "b"), b, "landed before: untouched");
        t.apply(&use_("c"));
        t.apply(&delta("c", "new\n"));
        assert_eq!(held(&call(&t, "c")).0, "new\n", "started after: its own");
        let last = format!("{before}XYZ\n[exit 0]");
        t.apply(&result("a", &last));
        assert_eq!(held(&call(&t, "a")), (preview(&last), whole(&last), true, Some(ToolStatus::Done)), "its result");
        t.apply(&delta("a", "late"));
        assert_eq!(held(&call(&t, "a")), (preview(&last), whole(&last), true, Some(ToolStatus::Done)), "fenced");
    }
    assert!(wrote.is_empty(), "a delta was put after a gap:\n{}", wrote.join("\n"));
}

/// Shady #197 R197-03: a lag's gap is this connection's. A reconnect
/// builds the transcript again from its snapshot and replay: the call's
/// row is the replay's, its gap gone and its output what the replay holds
/// (output the old connection lost included, the old lag notice in it no
/// gap: a past connection's); a delta after it goes on, and its result
/// lands. A lag on the new connection gaps it again. What the daemon's
/// replay ring lost (a call's start) the reconnect doesn't have either.
#[test]
fn a_reconnect_starts_past_an_old_connections_gap() {
    let s = |v: Value| json!({"ev": "stream", "event": v});
    let d = |id: &str, d: &str| s(json!({"kind": "llm", "llm": "tool_result_delta", "tool_id": id, "delta": d}));
    let lag = json!({"ev": "system_notice", "text": "event stream lagged; 9 dropped"});
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &[user("go")]);
    t.apply(&use_("a"));
    t.apply(&delta("a", "one\n"));
    t.apply(&lagged());
    t.apply(&delta("a", "three\n"));
    let a = call(&t, "a").tool.unwrap();
    assert_eq!((a.result.as_str(), a.gap), ("one\n", true), "the old connection: gapped");
    // The reconnect: the snapshot, then the replay (all of `a`'s output,
    // the old connection's lag notice among it).
    let replay = [
        json!({"ev": "turn_started", "turn_baseline": 1, "trigger": "user"}),
        s(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": "a", "input": {"command": "make"}})),
        d("a", "one\n"),
        lag.clone(),
        d("a", "two\n"),
        d("a", "three\n"),
    ];
    t.load_attached(&attached(&[user("go")], true, &replay)).unwrap();
    let a = call(&t, "a").tool.unwrap();
    assert_eq!((a.result.as_str(), a.gap, a.landed), ("one\ntwo\nthree\n", false, false), "the replay's, no gap");
    assert!(!t.resyncing(), "the snapshot is past the old gap");
    t.apply(&delta("a", "four\n"));
    assert_eq!(held(&call(&t, "a")).0, "one\ntwo\nthree\nfour\n", "goes on");
    t.apply(&result("a", "done\n"));
    assert_eq!(held(&call(&t, "a")), ("done\n".into(), None, true, Some(ToolStatus::Done)), "its result");
    // A lag on the new connection: a call open then is gapped again.
    t.apply(&use_("b"));
    t.apply(&delta("b", "x\n"));
    t.apply(&lagged());
    t.apply(&delta("b", "y\n"));
    let b = call(&t, "b").tool.unwrap();
    assert_eq!((b.result.as_str(), b.gap), ("x\n", true), "this connection's gap");
    // The ring lost `c`'s start: its output has no row to go to.
    let mut t = Transcript::new();
    t.load_attached(&attached(&[user("go")], true, &[replay[0].clone(), d("c", "lost\n")])).unwrap();
    assert!(calls(&t, "c").is_empty(), "no row for a call whose start the ring lost");
}

/// Shady #196 round 2's matrix: a result is fenced (a late delta writes
/// nothing, the row isn't touched) however it came: a replacement's, an
/// attach's history's or its replay's, a result sent twice, an empty one
/// (live or the history's); and a late `tool_queued`, `tool_started` or
/// `tool_use` doesn't take its status back to running. A call cancelled
/// with no result (`Cancelled` at the turn's end) still takes its output,
/// then its result, which fences it.
#[test]
fn a_result_is_fenced_on_every_path() {
    let big = "x".repeat(2 * PREVIEW_MAX);
    let late = ["", "x", "\n", big.as_str()];
    let mut broke = Vec::new();
    let mut fenced = |t: &mut Transcript, id: &str, what: &str| {
        let was = call(t, id);
        for d in late {
            t.apply(&delta(id, d));
        }
        let now = call(t, id);
        if now != was {
            broke.push(format!("{what}: {:?} became {:?}", held(&was), held(&now)));
        }
    };
    let go = [user("go"), called("Run it.", &["a"]), results(&[("a", "done\n")])];
    // A replacement's (no turn runs, a longer one), after the live one.
    let mut t = Transcript::new();
    t.apply(&turn());
    append(&mut t, 0, &[user("go")]);
    t.apply(&use_("a"));
    t.apply(&result("a", "done\n"));
    t.apply(&idle());
    replace(&mut t, &go);
    assert_eq!(held(&call(&t, "a")), ("done\n".into(), None, true, Some(ToolStatus::Done)));
    fenced(&mut t, "a", "a replacement's");
    // An attach's history's, a late delta in its replay, then live.
    let a = |id: &str, d: &str| json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result_delta", "tool_id": id, "delta": d}});
    let mut t = Transcript::new();
    t.load_attached(&attached(&go, true, &[a("a", "late\n")])).unwrap();
    assert_eq!(held(&call(&t, "a")), ("done\n".into(), None, true, Some(ToolStatus::Done)), "the replay's delta wrote nothing");
    fenced(&mut t, "a", "an attach's history's");
    // An attach's replay's: the call, its output, its result, a late delta.
    let s = |v: Value| json!({"ev": "stream", "event": v});
    let replay = [
        json!({"ev": "turn_started", "turn_baseline": 1, "trigger": "user"}),
        s(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": "r", "input": {}})),
        a("r", "out\n"),
        s(json!({"kind": "llm", "llm": "tool_result", "tool_id": "r", "result": "out\nend\n"})),
        a("r", "late\n"),
    ];
    let mut t = Transcript::new();
    t.load_attached(&attached(&[user("go")], true, &replay)).unwrap();
    assert_eq!(held(&call(&t, "r")), ("out\nend\n".into(), None, true, Some(ToolStatus::Done)), "the replay's");
    fenced(&mut t, "r", "an attach's replay's");
    // Its result twice; then another.
    let mut t = Transcript::new();
    t.apply(&turn());
    t.apply(&use_("a"));
    t.apply(&result("a", &big));
    t.apply(&result("a", &big));
    assert_eq!(held(&call(&t, "a")), (preview(&big), whole(&big), true, Some(ToolStatus::Done)));
    fenced(&mut t, "a", "a result sent twice");
    t.apply(&result("a", "again\n"));
    assert_eq!(held(&call(&t, "a")), ("again\n".into(), None, true, Some(ToolStatus::Done)), "a result after: that one");
    fenced(&mut t, "a", "a second result");
    // An empty result, live and the history's (empty text, no blocks).
    let mut t = Transcript::new();
    t.apply(&turn());
    t.apply(&use_("a"));
    t.apply(&delta("a", "partial"));
    t.apply(&result("a", ""));
    assert_eq!(held(&call(&t, "a")), (String::new(), None, true, Some(ToolStatus::Done)));
    fenced(&mut t, "a", "an empty result");
    for content in [json!(""), json!([])] {
        let mut t = Transcript::new();
        t.apply(&turn());
        let empty = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "a", "content": content}]});
        append(&mut t, 0, &[user("go"), called("Run it.", &["a"]), empty]);
        assert!(held(&call(&t, "a")).2, "{content}");
        fenced(&mut t, "a", &format!("the history's empty result {content}"));
    }
    // Late status events after its result.
    let mut status = Vec::new();
    for (what, late) in [("tool_queued", queued("a")), ("tool_started", started("a")), ("tool_use", use_("a"))] {
        let mut t = Transcript::new();
        t.apply(&turn());
        t.apply(&use_("a"));
        t.apply(&started("a"));
        t.apply(&result("a", "done\n"));
        t.apply(&late);
        if held(&call(&t, "a")) != ("done\n".into(), None, true, Some(ToolStatus::Done)) {
            status.push(format!("a late {what}: {:?}", held(&call(&t, "a"))));
        }
        fenced(&mut t, "a", &format!("after a late {what}"));
    }
    // Cancelled with no result (the turn ended first): its output still
    // comes; then its result, which fences it.
    let mut t = Transcript::new();
    t.apply(&turn());
    t.apply(&use_("a"));
    t.apply(&delta("a", "abc\n"));
    t.apply(&idle());
    assert_eq!(held(&call(&t, "a")), ("abc\n".into(), None, false, Some(ToolStatus::Cancelled)));
    t.apply(&delta("a", "def\n"));
    assert_eq!(held(&call(&t, "a")), ("abc\ndef\n".into(), None, false, Some(ToolStatus::Cancelled)), "output still comes");
    t.apply(&result("a", "Canceled by user"));
    fenced(&mut t, "a", "a cancel's result");
    assert!(t.past_gate("a"), "output came: it ran");
    broke.extend(status);
    assert!(broke.is_empty(), "a result wasn't fenced:\n{}", broke.join("\n"));
}
