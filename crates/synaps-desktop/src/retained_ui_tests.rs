//! Retained output O1b's prefix proof through the window's real hooks
//! (`retained-output.md` §4 rule 5, Shady r3 RDO-01/r3, r4's gate 2): a
//! history of text, thinking and tool results, attached through
//! `take_attached`, replaced unchanged while a turn runs (the transcript
//! returns early and leaves its text), extended, and rewritten. Each
//! update's proof is the client's reader's, made before the transcript
//! took from it; the retained-output index compares it and hashes nothing
//! on the UI thread. A consumed history leaves the index identical; an
//! extension keeps its frontier (only its suffix is after it); a rewrite
//! rebases (its frontier at its end: nothing in it is new).

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::{Value, json};
use synaps_client::history::{Hashed, hashed_here, messages_hash};
use synaps_client::protocol::{DaemonFrame, DaemonLife, decode_frame};
use synaps_client::retained::receipts::{Index, Pos};
use synaps_client::{Event, HistoryUpdate};

use super::answer_tests::{attachment, heard, llm};
use super::images_ui_tests::open;
use crate::app::AppView;
use crate::demo::IMAGES;

/// One round: a prompt, the agent's thinking, text and call, its result
/// (past a row's preview), and its reply.
fn round(i: usize) -> [Value; 4] {
    let id = format!("toolu_{i:03}");
    [
        json!({"role": "user", "content": format!("now step {i}, please. ").repeat(20)}),
        json!({"role": "assistant", "content": [
            {"type": "thinking", "thinking": format!("step {i} needs a look first. ").repeat(80), "signature": "s"},
            {"type": "text", "text": format!("Running step {i}.")},
            {"type": "tool_use", "id": id, "name": "bash", "input": {"command": format!("./step {i}")}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": format!("step {i} line\n").repeat(600)}]}),
        json!({"role": "assistant", "content": [{"type": "text", "text": format!("Step {i} is done. ").repeat(30)}]}),
    ]
}

fn history(rounds: std::ops::Range<usize>) -> Vec<Value> {
    rounds.flat_map(round).collect()
}

/// A first fold's frontier: its oldest result kept (§4 rule 2), every
/// one of these fitting: the first round's, message 2.
const OLDEST: Pos = Pos { msg: 2, block: 0 };

/// An attach snapshot of `sid`'s conversation `conv` holding `messages`,
/// from daemon life `pid`, with what the client's reader hashed of it.
fn attached(seq: u64, sid: &str, conv: &str, messages: &[Value], pid: u32) -> Event {
    let v = json!({"type": "attached", "client": 2,
        "meta": {"id": sid, "name": "steps", "title": "Steps", "model": "anthropic/claude-opus-4-1", "cwd": "/w",
            "lifecycle": "live", "busy": false, "awaiting_input": 0},
        "conversation": {"header": {"id": conv, "title": "Steps"}, "messages_len": messages.len(), "api_messages": messages, "cost": 0.5},
        "streaming": false, "pending_prompts": [], "client_input": "shared", "input_owner": 2});
    let Ok(DaemonFrame::Attached(mut a)) = decode_frame(&v.to_string()) else { panic!("an attach") };
    let mut life = DaemonLife::default();
    life.pid = pid;
    a.daemon = life;
    a.hashed = Some(Hashed::of(messages));
    Event::Attached { attach_seq: seq, attached: a, mode: synaps_client::AttachMode::Mirror, reconnect: true }
}

/// A history update as the client hands it over: `update`, and what its
/// reader hashed of it (`None`: made by hand).
fn update(seq: u64, sid: &str, update: HistoryUpdate, hashed: Option<Hashed>) -> Event {
    Event::History { attach_seq: seq, session_id: sid.to_string(), seq: 0, update, hashed }
}

/// The reader's [`Hashed`] of `all`, the whole history after an update
/// that replaced it.
fn whole(all: &[Value]) -> Option<Hashed> {
    Some(Hashed::of(all))
}

/// The reader's [`Hashed`] of an append of `more` to `held`.
fn appended(held: &[Value], more: &[Value]) -> Option<Hashed> {
    let mut all = held.to_vec();
    all.extend(more.iter().cloned());
    let mut h = Hashed::of(&all);
    (h.onto, h.prefixes, h.first) = (messages_hash(held), None, None);
    h.images = synaps_client::history::ImageBodies::of(more, held.len());
    Some(h)
}

/// `sid`'s retained-output index now.
fn index(cx: &mut TestAppContext, view: &Entity<AppView>, sid: &str) -> Index {
    view.read_with(cx, |v, _| {
        let lineage = v.model.open_files.lineage(sid).expect("folded");
        v.model.open_files.wire.retained.index(lineage.retained_id()).cloned().expect("its index")
    })
}

/// `batch` applied as the window applies it, and the bytes of messages'
/// JSON it hashed on this (the UI) thread.
fn apply(cx: &mut TestAppContext, view: &Entity<AppView>, batch: Vec<Event>) -> u64 {
    let before = hashed_here();
    view.update(cx, |v, cx| v.apply_batch(batch, cx));
    hashed_here() - before
}

fn busy(cx: &mut TestAppContext, view: &Entity<AppView>) -> bool {
    view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.busy())
}

/// A turn opens (and its reply starts): the transcript's fold of an
/// unchanged history returns early from here on.
fn turn(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    let events = vec![
        json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user", "user_text": "go"}),
        llm(json!({"kind": "llm", "llm": "response_start"})),
    ];
    heard(cx, w, view, events);
}

/// Shady r4's gate 2, through the real hooks: attach, an unchanged
/// resync in an open turn, a genuine extension, an append, a rewritten
/// prefix. Every proof is the reader's; the UI thread hashes none.
#[gpui_kit::test]
fn the_index_takes_the_readers_proof_through_every_hook(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    let h0 = history(0..3);
    let n0 = h0.len();
    let (hash0, frontier0) = (messages_hash(&h0), OLDEST);

    // A first attach of the conversation: a first fold, proven.
    let event = attached(seq, &sid, "conv-1", &h0, 7);
    assert_eq!(apply(cx, &view, vec![event]), 0, "attach: nothing hashed on the UI thread");
    let first = index(cx, &view, &sid);
    assert_eq!((first.folded(), first.digest(), first.frontier()), (n0, Some(hash0), frontier0));
    let held = view.read_with(cx, |v, _| v.model.lives[v.panes.cur.live].transcript.history_len());
    assert_eq!(held, n0, "the transcript took it (its rows hold its text now)");

    // The same history again while a turn runs: the transcript returns
    // early, its text untouched; the index sees a consumed fold.
    turn(cx, w, &view);
    assert!(busy(cx, &view), "a turn is open");
    let event = update(seq, &sid, HistoryUpdate::Replace { messages: h0.clone() }, whole(&h0));
    assert_eq!(apply(cx, &view, vec![event]), 0, "resync: nothing hashed on the UI thread");
    assert_eq!(index(cx, &view, &sid), first, "a consumed history changes nothing");
    // And again, by the same life's reconnect: still nothing.
    let event = attached(seq, &sid, "conv-1", &h0, 7);
    assert_eq!(apply(cx, &view, vec![event]), 0);
    assert_eq!(index(cx, &view, &sid), first, "a same-life reconnect keeps the index");

    // A genuine extension: the prefix kept, two more rounds. Its frontier
    // stays at the old end, so only the new rounds are after it.
    let h1 = history(0..5);
    let event = update(seq, &sid, HistoryUpdate::Replace { messages: h1.clone() }, whole(&h1));
    let hash1 = messages_hash(&h1);
    assert_eq!(apply(cx, &view, vec![event]), 0, "extension: nothing hashed on the UI thread");
    let ext = index(cx, &view, &sid);
    assert_eq!((ext.folded(), ext.digest(), ext.frontier()), (h1.len(), Some(hash1), frontier0), "an extension keeps its frontier");

    // An append onto it, proven by its prefix's hash.
    let more = history(5..6);
    let mut h2 = h1.clone();
    h2.extend(more.iter().cloned());
    let event = update(seq, &sid, HistoryUpdate::Append { base_len: h1.len(), messages: more.clone() }, appended(&h1, &more));
    let hash2 = messages_hash(&h2);
    assert_eq!(apply(cx, &view, vec![event]), 0, "append: nothing hashed on the UI thread");
    let app = index(cx, &view, &sid);
    assert_eq!((app.folded(), app.digest(), app.frontier()), (h2.len(), Some(hash2), frontier0));

    // A rewritten prefix (its first prompt changed), as long and longer:
    // a rebase, its frontier at its end. Nothing in it is new.
    let mut h3 = h2.clone();
    h3[0] = json!({"role": "user", "content": "a different first prompt"});
    h3.extend(history(6..7));
    let event = update(seq, &sid, HistoryUpdate::Replace { messages: h3.clone() }, whole(&h3));
    let hash3 = messages_hash(&h3);
    assert_eq!(apply(cx, &view, vec![event]), 0, "rewrite: nothing hashed on the UI thread");
    let re = index(cx, &view, &sid);
    assert_eq!((re.folded(), re.digest(), re.frontier()), (h3.len(), Some(hash3), Pos::end(&h3)), "a rewrite rebases");
}

/// A handoff missing or not fitting (an update made by hand, an append
/// fed onto another prefix) leaves the index unproven: its next replace
/// rebases, even of the very history it holds, and nothing on the UI
/// thread hashes to recover it.
#[gpui_kit::test]
fn a_missing_or_mismatched_handoff_rebases_the_next_replace(cx: &mut TestAppContext) {
    let (_w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    let h0 = history(0..3);
    apply(cx, &view, vec![attached(seq, &sid, "conv-1", &h0, 7)]);
    let more = history(3..4);
    let mut h1 = h0.clone();
    h1.extend(more.iter().cloned());
    // Fed onto another prefix: unproven.
    let mut wrong = appended(&h0, &more);
    wrong.as_mut().unwrap().onto ^= 1;
    apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Append { base_len: h0.len(), messages: more.clone() }, wrong)]);
    let ix = index(cx, &view, &sid);
    assert_eq!((ix.folded(), ix.digest(), ix.frontier()), (h1.len(), None, OLDEST));
    let work = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.model.open_files.wire.capture_work.copied);
    let (churn0, copied0) = (churn(cx, &view), work(cx));
    // Its next replace, of the very history it holds: rebased.
    apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h1.clone() }, whole(&h1))]);
    let ix = index(cx, &view, &sid);
    assert_eq!((ix.digest(), ix.frontier()), (Some(messages_hash(&h1)), Pos::end(&h1)), "rebased, then proven again");
    assert_eq!((churn(cx, &view), work(cx)), (churn0, copied0), "a rebase admits and copies nothing");
    // Proven again: an extension is one.
    let h2 = history(0..5);
    apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h2.clone() }, whole(&h2))]);
    assert_eq!(index(cx, &view, &sid).frontier(), Pos::end(&h1));
    assert_eq!(churn(cx, &view), (churn0.0 + 1, churn0.1, churn0.2), "the extension's new result");
    let (churn1, copied1) = (churn(cx, &view), work(cx));
    assert!(copied1 > copied0);
    // No handoff at all (made by hand): unproven, and the next replace of
    // the same history rebases.
    apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h2.clone() }, None)]);
    let ix = index(cx, &view, &sid);
    assert_eq!((ix.digest(), ix.frontier()), (None, Pos::end(&h2)));
    let h3 = history(0..6);
    apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h3.clone() }, whole(&h3))]);
    assert_eq!(index(cx, &view, &sid).frontier(), Pos::end(&h3), "no extension without a proven index");
    assert_eq!((churn(cx, &view), work(cx)), (churn1, copied1), "the rebases admit and copy nothing, not even round 5");
}

/// The index lives as its lineage does: another conversation (a clear, a
/// resume) is a new lineage with a fresh index, the old one's closed; a
/// new daemon life keeps what was decided.
#[gpui_kit::test]
fn another_conversation_starts_a_fresh_index_and_closes_the_old(cx: &mut TestAppContext) {
    let (_w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    let h0 = history(0..3);
    apply(cx, &view, vec![attached(seq, &sid, "conv-1", &h0, 7)]);
    let old = view.read_with(cx, |v, _| v.model.open_files.lineage(&sid).unwrap().retained_id());
    // Another daemon life, the same conversation: carried and proven.
    apply(cx, &view, vec![attached(seq, &sid, "conv-1", &h0, 8)]);
    let same = view.read_with(cx, |v, _| v.model.open_files.lineage(&sid).unwrap().retained_id());
    assert_eq!(same, old);
    assert_eq!(index(cx, &view, &sid).digest(), Some(messages_hash(&h0)));
    // Another conversation: a new lineage, a first fold; the old index gone.
    let h1 = history(10..12);
    apply(cx, &view, vec![attached(seq, &sid, "conv-2", &h1, 8)]);
    let new = view.read_with(cx, |v, _| v.model.open_files.lineage(&sid).unwrap().retained_id());
    assert_ne!(new, old);
    let ix = index(cx, &view, &sid);
    assert_eq!((ix.folded(), ix.digest(), ix.frontier()), (h1.len(), Some(messages_hash(&h1)), OLDEST));
    view.read_with(cx, |v, _| assert!(v.model.open_files.wire.retained.index(old).is_none(), "the old lineage's index closed"));
}

/// The window's retained outputs' churn: admitted, refused, evicted.
fn churn(cx: &mut TestAppContext, view: &Entity<AppView>) -> (u64, u64, u64) {
    view.read_with(cx, |v, _| {
        let c = v.model.open_files.wire.churn;
        (c.admitted, c.refused, c.evicted)
    })
}

fn outputs(cx: &mut TestAppContext, view: &Entity<AppView>) -> (usize, usize) {
    view.read_with(cx, |v, _| (v.model.open_files.wire.outputs.values().map(|e| e.len()).sum(), v.model.open_files.wire.store.outputs()))
}

/// Shady r4's gate 2, its capture half, through the real hooks: the
/// attach captures its results once; a consumed history (an unchanged
/// resync in an open turn, a same-life reconnect) admits, copies and
/// evicts nothing; an extension and an append capture only what's new;
/// a rewrite admits nothing, not even its new call; a live final is
/// captured as Live. Nothing hashed on the UI thread.
#[gpui_kit::test]
fn the_hooks_capture_each_result_once(cx: &mut TestAppContext) {
    let (w, view, _e) = open(cx, IMAGES, 2400.);
    let (seq, sid) = attachment(cx, &view);
    // What the demo's own attach captured: counted from here.
    let (a0, r0, e0) = churn(cx, &view);
    let since = |c: (u64, u64, u64)| (c.0 - a0, c.1 - r0, c.2 - e0);
    let h0 = history(0..3);
    assert_eq!(apply(cx, &view, vec![attached(seq, &sid, "conv-1", &h0, 7)]), 0);
    let first = churn(cx, &view);
    assert_eq!(since(first), (3, 0, 0), "each eligible result once");
    let held = outputs(cx, &view);
    turn(cx, w, &view);
    assert_eq!(apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h0.clone() }, whole(&h0))]), 0);
    assert_eq!(apply(cx, &view, vec![attached(seq, &sid, "conv-1", &h0, 7)]), 0);
    assert_eq!((churn(cx, &view), outputs(cx, &view)), (first, held), "a consumed history changes nothing");
    let h1 = history(0..5);
    assert_eq!(apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h1.clone() }, whole(&h1))]), 0);
    assert_eq!(since(churn(cx, &view)), (5, 0, 0), "the extension's two");
    let more = history(5..6);
    let event = update(seq, &sid, HistoryUpdate::Append { base_len: h1.len(), messages: more.clone() }, appended(&h1, &more));
    assert_eq!(apply(cx, &view, vec![event]), 0);
    assert_eq!(since(churn(cx, &view)), (6, 0, 0), "the append's one");
    let mut h3 = h1.clone();
    h3.extend(more);
    h3[0] = json!({"role": "user", "content": "a different first prompt"});
    h3.extend(history(6..7));
    assert_eq!(apply(cx, &view, vec![update(seq, &sid, HistoryUpdate::Replace { messages: h3.clone() }, whole(&h3))]), 0);
    assert_eq!(since(churn(cx, &view)), (6, 0, 0), "a rewrite admits nothing");
    // A live final, through the session's events.
    let id = "toolu_live";
    heard(
        cx,
        w,
        &view,
        vec![
            llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "bash", "tool_id": id, "input": {"command": "x"}})),
            llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": "live line\n".repeat(800)})),
        ],
    );
    assert_eq!(since(churn(cx, &view)), (7, 0, 0), "the live final");
    // Another attachment's live final (a stale one's) is not this one's.
    let e = llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": "toolu_stale", "result": "stale line\n".repeat(800)}));
    let ev = synaps_client::protocol::decode_event(&e).unwrap();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::session(seq + 1, sid.clone(), 1, ev, std::sync::Arc::new(e))], cx));
    cx.run_until_parked();
    assert_eq!(since(churn(cx, &view)), (7, 0, 0), "another attachment's final");
    let form = view.read_with(cx, |v, _| {
        let l = v.model.open_files.lineage(&sid).unwrap();
        v.model.open_files.wire.output(&l, id).map(|o| o.form)
    });
    assert_eq!(form, Some(synaps_client::retained::receipts::Form::Live));
}
