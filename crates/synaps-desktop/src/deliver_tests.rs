//! The delivery adapter's fixtures (synaps-cards `docs/design.md` §9.3,
//! D2a's tests): each a sequence of real events, decoded from their wire
//! form and applied to the [`Model`] as the client hands them over, and
//! what the card's answer is after each step. The memo's own transitions
//! are S3's (`cards_spec::memo` tests); these pin what the desk feeds it:
//! which event, from which attachment, on which view, and what a click
//! sends where.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cards_spec::memo::{Cause, State, Trigger};
use cards_spec::{CardId, Reply};
use serde_json::{Value, json};
use synaps_client::protocol::{DaemonFrame, decode_event, decode_frame};
use synaps_client::{AttachMode, Attached, Event, HistoryUpdate};

use super::*;
use crate::live::LiveId;
use crate::model::{ConnState, Effect, Model};
use crate::pane::PaneId;

const S: &str = "20261124-120000-d2a0";
const S2: &str = "20261124-120000-d2b0";
const CARD: &str = "c4f9x2a";

fn ask() -> Value {
    json!({"question": "Which approach?", "options": ["Refactor the parser", "Rewrite from scratch"], "default": "Refactor the parser"})
}

fn doc() -> cards_spec::CardDoc {
    match cards_spec::parse_input(&ask()).unwrap() {
        cards_spec::Input::Create { doc, .. } => doc,
        cards_spec::Input::Close(_) => unreachable!(),
    }
}

/// What the extension returns for the card `card` asking `input`.
fn showing(card: &str, input: &Value) -> String {
    let Ok(cards_spec::Input::Create { doc, wait }) = cards_spec::parse_input(input) else { panic!() };
    format!(
        "{}\n  1. Refactor the parser\n  2. Rewrite from scratch\nIts answer will come as a user message starting \"[card {card}]\".",
        cards_spec::Envelope::showing(CardId::parse(card).unwrap(), &doc, wait)
    )
}

/// A session whose agent asked [`ask`] as [`CARD`] (call `t1`) and ended
/// its turn.
fn history() -> Vec<Value> {
    vec![
        json!({"role": "user", "content": "Fix the parser."}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "One question first."},
            {"type": "tool_use", "id": "t1", "name": "cards_ui", "input": ask()}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": showing(CARD, &ask())}]}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "Waiting on you."}]}),
    ]
}

/// `label` picked on [`ask`].
fn pick(label: &str) -> Reply {
    Reply::Answer(cards_spec::parse_answer(&doc(), &json!({"choice": label})).unwrap())
}

/// The message that answers [`CARD`] with `label`.
fn answer(label: &str) -> String {
    cards_spec::message::build(&CardId::parse(CARD).unwrap(), &doc(), &pick(label))
}

/// [`history`] with `texts` sent after it as user messages, each answered.
fn with(texts: &[&str]) -> Vec<Value> {
    let mut h = history();
    for t in texts {
        h.push(json!({"role": "user", "content": t}));
        h.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Noted."}]}));
    }
    h
}

fn attached_frame(sid: &str, msgs: &[Value], patch: impl FnOnce(&mut Value)) -> Box<Attached> {
    let mut v = json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared",
        "meta": {"id": sid, "model": "m", "lifecycle": "live"},
        "conversation": {"api_messages": msgs, "messages_len": msgs.len()}, "streaming": false});
    patch(&mut v);
    match decode_frame(&v.to_string()).unwrap() {
        DaemonFrame::Attached(a) => a,
        other => panic!("{other:?}"),
    }
}

/// Store `lid` attaches `sid` as attachment `seq`, its history `msgs`.
fn attach(m: &mut Model, lid: LiveId, seq: u64, sid: &str, msgs: &[Value]) {
    attach_with(m, lid, seq, sid, msgs, |_| {}, false);
}

/// [`attach`], the frame patched; `reconnect`: the client's own re-attach
/// of the attachment it holds (after a drop or a daemon restart).
fn attach_with(m: &mut Model, lid: LiveId, seq: u64, sid: &str, msgs: &[Value], patch: impl FnOnce(&mut Value), reconnect: bool) {
    if !reconnect {
        m.want(lid, seq);
        m.asked_for(lid, sid);
    }
    m.apply(Event::Attached { attach_seq: seq, attached: attached_frame(sid, msgs, patch), mode: AttachMode::Mirror, reconnect });
}

/// A session event of attachment `seq` (of `sid`), from its wire form.
fn ev(m: &mut Model, seq: u64, sid: &str, v: Value) -> Vec<Effect> {
    let e = decode_event(&v).unwrap_or_else(|err| panic!("{err}: {v}"));
    m.apply(Event::session(seq, sid, 0, e, Arc::new(v)))
}

/// The history, as the client hands a resync's reply over.
fn replace(m: &mut Model, seq: u64, sid: &str, msgs: Vec<Value>) {
    m.apply(Event::History {
        attach_seq: seq,
        session_id: sid.into(),
        seq: 0,
        update: HistoryUpdate::Replace { messages: msgs },
        hashed: None,
    });
}

/// The digest after a change: `msgs` and the slot `queued`.
fn digest(msgs: &[Value], queued: Option<&str>) -> Value {
    json!({"ev": "conversation", "digest": {"messages_len": msgs.len(),
        "messages_hash": synaps_client::history::messages_hash(msgs), "queued_message": queued}})
}

/// The card as store `lid` draws it now.
fn painted(m: &Model, lid: LiveId) -> Painted {
    let c = m.lives[lid].transcript.cards().card("t1").expect("the card");
    Painted { tool_id: c.tool_id.clone(), id: c.id.clone().unwrap(), doc: Arc::new(c.doc.clone().unwrap()), wait: c.wait }
}

/// A click on `label` in store `lid`, sent: what went.
fn press(m: &mut Model, lid: LiveId, label: &str) -> Outgoing {
    let p = painted(m, lid);
    let out = m.press_card(lid, &p, pick(label), Instant::now()).expect("sent");
    m.card_sent(lid, out.clone());
    out
}

/// The answer's state on `sid`'s card, and its cause line as the card
/// says it.
fn state(m: &Model, lid: LiveId, sid: &str) -> Option<(State, Option<String>)> {
    let c = m.lives[lid].transcript.cards().card("t1")?;
    m.memos.entry(sid, c).map(|e| (e.state, m.memos.cause(sid, e).as_ref().map(Cause::line)))
}

fn one() -> Model {
    let mut m = Model::new(ConnState::Connecting);
    attach(&mut m, LiveId::FIRST, 1, S, &history());
    m
}

/// F1/F2: idle, a click sends one `Submit` (not busy) of the message the
/// spec builds, on the card's attachment; its echo starts the turn and
/// the fold has it: in the chat. The composer gets nothing back.
#[test]
fn a_click_sends_once_on_its_attachment_and_its_echo_lands() {
    let mut m = one();
    let out = press(&mut m, LiveId::FIRST, "Rewrite from scratch");
    assert_eq!(out, Outgoing { seq: 1, busy: false, card: CardId::parse(CARD).unwrap(), text: answer("Rewrite from scratch") });
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Sending, None)));
    // A second click while it is out sends nothing.
    let p = painted(&m, LiveId::FIRST);
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(OUT.into()));
    let fx = ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": out.text}));
    assert!(fx.is_empty(), "nothing for a composer: {fx:?}");
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)));
    assert!(m.lives[LiveId::FIRST].in_flight.is_empty(), "the echo confirmed it");
}

/// F16: refused (not the input owner): not sent, the daemon's reason on
/// the card, never in a composer; Retry sends the same text again.
#[test]
fn a_refused_answer_is_the_cards_and_retry_sends_it_again() {
    let mut m = one();
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    let refused = synaps_client::Error::Refused { command: Some("submit".into()), reason: "input is owned by client #1".into() };
    let fx = m.apply(Event::Error { attach_seq: Some(1), error: refused });
    assert!(!fx.iter().any(|e| matches!(e, Effect::Restore(..))), "never to a composer: {fx:?}");
    let (st, cause) = state(&m, LiveId::FIRST, S).unwrap();
    assert_eq!(st, State::NotSent);
    assert!(cause.unwrap().contains("input is owned by client #1"));
    let p = painted(&m, LiveId::FIRST);
    let again = m.retry_card(LiveId::FIRST, &p, Instant::now()).expect("Retry");
    assert_eq!(again.text, out.text);
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Sending));
}

/// F19: an exclusive session owned by another client: read-only here,
/// nothing sent, the gate's reason.
#[test]
fn without_input_authority_nothing_is_sent() {
    let mut m = Model::new(ConnState::Connecting);
    attach_with(
        &mut m,
        LiveId::FIRST,
        1,
        S,
        &history(),
        |v| {
            v["client_input"] = json!("exclusive");
            v["input_owner"] = json!(1);
        },
        false,
    );
    let p = painted(&m, LiveId::FIRST);
    let why = m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()).unwrap_err();
    assert!(why.contains("another client owns"), "{why}");
    assert!(m.memos.entry(S, m.lives[LiveId::FIRST].transcript.cards().card("t1").unwrap()).is_none());
}

/// The binding (Shady #80): a click names the card as painted; once the
/// history binds its id to another card (replaced), or while the history
/// isn't settled, nothing is sent.
#[test]
fn a_click_on_a_stale_binding_or_an_unsettled_view_sends_nothing() {
    let mut m = one();
    let p = painted(&m, LiveId::FIRST);
    // A digest the history doesn't match: the client asks again.
    let mut more = history();
    more.push(json!({"role": "user", "content": "and also"}));
    ev(&mut m, 1, S, digest(&more, None));
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(UNSETTLED.into()));
    // The history lands: the extension, restarted, bound the id again.
    let other = json!({"question": "Which branch?", "options": ["main", "dev"]});
    more.push(json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t2", "name": "cards_ui", "input": other}]}));
    more.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": showing(CARD, &other)}]}));
    ev(&mut m, 1, S, digest(&more, None));
    replace(&mut m, 1, S, more);
    assert!(m.lives[LiveId::FIRST].transcript.history_settled());
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(CHANGED.into()));
    // The history lands with the painted call holding another card, still
    // open (the live rows drew it before the history said what it is): the
    // click names a card the fold no longer holds for that call.
    let mut m = one();
    let p = painted(&m, LiveId::FIRST);
    let mut asked = ask();
    asked["question"] = json!("Which approach, for the lexer?");
    let mut rewritten = history();
    rewritten[1]["content"][1]["input"] = asked.clone();
    rewritten[2]["content"][0]["content"] = json!(showing("c7n2k4d", &asked));
    ev(&mut m, 1, S, digest(&rewritten, None));
    replace(&mut m, 1, S, rewritten);
    let t = &m.lives[LiveId::FIRST].transcript;
    assert!(t.history_settled());
    assert!(t.cards().card("t1").is_some_and(|c| c.answerable()), "the call's card is open");
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(CHANGED.into()));
}

/// No answering during a known compaction (§3.4): the card says so, and
/// nothing is sent until it ends.
#[test]
fn no_answer_during_a_known_compaction() {
    let mut m = one();
    let p = painted(&m, LiveId::FIRST);
    ev(&mut m, 1, S, json!({"ev": "compaction_started", "source": "manual", "disclosure": ""}));
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(COMPACTING.into()));
    ev(&mut m, 1, S, json!({"ev": "compaction_failed", "message": "no", "panicked": false}));
    assert!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()).is_ok());
}

/// A card in pane A's session after another store (pane B) attaches its
/// own: A's answer goes on A's attachment, and B's events reach none of it.
#[test]
fn a_card_in_one_store_answers_on_its_attachment_after_another_attaches() {
    let mut m = one();
    let b = m.lives.add();
    attach(&mut m, b, 2, S2, &[]);
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    assert_eq!(out.seq, 1, "A's attachment, not B's");
    // B's echo of the same words is B's session's: A's answer stays out.
    ev(&mut m, 2, S2, json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user", "user_text": out.text}));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Sending));
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": out.text}));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat));
}

/// A tab switch with an answer out: its attachment's refusal and echo
/// still reach the card's memo by its session (never a composer or a
/// tab's draft); back on the tab, it reads what they said.
#[test]
fn a_tab_switch_with_an_answer_out_keeps_it_the_cards() {
    let mut m = one();
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    let _ = m.switch_out(LiveId::FIRST);
    attach(&mut m, LiveId::FIRST, 2, S2, &[]);
    let refused = synaps_client::Error::Refused { command: Some("submit".into()), reason: "input is owned by client #1".into() };
    let fx = m.apply(Event::Error { attach_seq: Some(1), error: refused });
    assert!(fx.is_empty(), "no draft gets it: {fx:?}");
    assert_eq!(m.memos.get_state(S, CARD), Some(State::NotSent));
    // Back on the tab: Retry; then away again before its echo, which the
    // left attachment still delivers.
    let _ = m.switch_out(LiveId::FIRST);
    attach(&mut m, LiveId::FIRST, 3, S, &history());
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::NotSent));
    let p = painted(&m, LiveId::FIRST);
    let again = m.retry_card(LiveId::FIRST, &p, Instant::now()).expect("Retry");
    assert_eq!((again.seq, &again.text), (3, &out.text));
    m.card_sent(LiveId::FIRST, again);
    let _ = m.switch_out(LiveId::FIRST);
    attach(&mut m, LiveId::FIRST, 4, S2, &[]);
    let fx = ev(&mut m, 3, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": out.text}));
    assert!(fx.is_empty(), "{fx:?}");
    assert_eq!(m.memos.get_state(S, CARD), Some(State::Queued), "echoed: on its way");
    let _ = m.switch_out(LiveId::FIRST);
    attach(&mut m, LiveId::FIRST, 5, S, &with(&[&out.text]));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat), "back: the history has it");
}

/// A reconnect with both sessions open, an answer out on each: each
/// checks on its own session's view. One the restarted daemon has is in
/// the chat; one it lost is unconfirmed, the reconnect's cause, with
/// Resend.
#[test]
fn a_reconnect_with_both_sessions_open_checks_each_on_its_own_view() {
    let mut m = one();
    let b = m.lives.add();
    attach(&mut m, b, 2, S2, &history());
    let a_out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    let b_out = press(&mut m, b, "Rewrite from scratch");
    for (seq, sid) in [(1, S), (2, S2)] {
        m.apply(Event::Reattaching { attach_seq: seq, session_id: sid.into(), reason: "daemon reloading".into() });
    }
    // A's daemon kept it; B's lost it.
    attach_with(&mut m, LiveId::FIRST, 1, S, &with(&[&a_out.text]), |_| {}, true);
    attach_with(&mut m, b, 2, S2, &history(), |_| {}, true);
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat));
    let (st, cause) = state(&m, b, S2).unwrap();
    assert_eq!(st, State::Unconfirmed);
    assert_eq!(cause, Some(Cause::Lost(Trigger::Attached).line()));
    let p = painted(&m, b);
    assert!(m.memos.may_resend(S2, &p.id, m.lives[b].transcript.cards()));
    let again = m.resend_card(b, &p, Instant::now()).expect("Resend");
    assert_eq!(again.text, b_out.text);
    assert_eq!(again.seq, 2);
}

/// A daemon-only restart after the answer was in the chat but before it
/// was saved, a rollback below what was seen: `seen` was [A], the
/// history comes back with no answer, and B is offered again (§3.5 rule
/// 4: a shorter F is still a prefix).
#[test]
fn a_rollback_below_what_was_seen_offers_resend() {
    let first = answer("Refactor the parser");
    let mut m = Model::new(ConnState::Connecting);
    attach(&mut m, LiveId::FIRST, 1, S, &with(&[&first]));
    // A change to the second option, sent with seen = [A].
    let p = painted(&m, LiveId::FIRST);
    let change = Reply::Change(cards_spec::parse_answer(&doc(), &json!({"choice": "Rewrite from scratch"})).unwrap());
    let out = m.press_card(LiveId::FIRST, &p, change, Instant::now()).expect("sent");
    m.card_sent(LiveId::FIRST, out.clone());
    // The daemon restarts with neither saved.
    attach_with(&mut m, LiveId::FIRST, 1, S, &history(), |_| {}, true);
    let (st, cause) = state(&m, LiveId::FIRST, S).unwrap();
    assert_eq!((st, cause), (State::Unconfirmed, Some(Cause::Lost(Trigger::Attached).line())));
    let p = painted(&m, LiveId::FIRST);
    assert!(m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()));
}

/// F20, d4: busy, the answer is steered, then a Cancel withdraws it
/// before the engine reads it. `Idle` comes ahead of the history the
/// client asked for again: no Resend until that history settles the view.
#[test]
fn a_cancel_before_the_drain_settles_only_on_the_refreshed_history() {
    let mut m = one();
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    assert!(out.busy, "a steer while busy");
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
    // The slot holds it, as the digest after it says.
    ev(&mut m, 1, S, digest(&history(), Some(&out.text)));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Queued));
    ev(&mut m, 1, S, json!({"ev": "dequeued", "text": out.text}));
    let mut after = history();
    after.push(json!({"role": "user", "content": "go on"}));
    ev(&mut m, 1, S, digest(&after, None));
    ev(&mut m, 1, S, json!({"ev": "idle"}));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Checking), "not settled: no Resend yet");
    let p = painted(&m, LiveId::FIRST);
    assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()));
    replace(&mut m, 1, S, after);
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::Dequeued).line()))));
    assert!(m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()));
}

/// d3: two answers at the terminal edge, ours steered, then another
/// steer replaces the one slot before the engine reads ours; the turn
/// ends: ours didn't reach the chat.
#[test]
fn two_answers_at_the_terminal_edge_leave_ours_unconfirmed() {
    let mut m = one();
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
    ev(&mut m, 1, S, json!({"ev": "steered", "text": "actually, stop", "delivered": true}));
    let mut after = history();
    after.push(json!({"role": "user", "content": "go on"}));
    after.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Done."}]}));
    ev(&mut m, 1, S, digest(&after, Some("actually, stop")));
    replace(&mut m, 1, S, after);
    ev(&mut m, 1, S, json!({"ev": "idle"}));
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::Idle).line()))));
}

/// F21, d5: the turn fails with ours in the slot: held (no Resend: the
/// held copy would follow it); the next turn carries it into the chat.
#[test]
fn held_after_an_error_then_in_the_chat() {
    let mut m = one();
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
    let mut after = history();
    after.push(json!({"role": "user", "content": "go on"}));
    ev(&mut m, 1, S, digest(&after, Some(&out.text)));
    replace(&mut m, 1, S, after.clone());
    ev(&mut m, 1, S, json!({"ev": "idle"}));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Held));
    let p = painted(&m, LiveId::FIRST);
    assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()));
    // The next turn ends normally: the slot goes in after it.
    after.push(json!({"role": "user", "content": out.text}));
    ev(&mut m, 1, S, digest(&after, None));
    replace(&mut m, 1, S, after);
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat));
}

/// d6: a compaction the desk hadn't heard of when it sent (the
/// unheard-compaction gap): the slot rides it into the compacted history
/// (`queued_restored`), which no longer holds the card: the entry is
/// dropped, never offered again.
#[test]
fn an_answer_in_the_unheard_compaction_gap_rides_it_and_drops() {
    let mut m = one();
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": false}));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Queued));
    ev(&mut m, 1, S, json!({"ev": "compaction_started", "source": "auto", "disclosure": ""}));
    ev(
        &mut m,
        1,
        S,
        json!({"ev": "compaction_applied", "previous_session_id": S, "session_id": "j2", "chains_advanced": [],
        "queued_restored": out.text, "msg_count": 3}),
    );
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat), "restored into the history");
    let compacted = vec![
        json!({"role": "user", "content": "<context-summary>parser work</context-summary>"}),
        json!({"role": "assistant", "content": "Understood."}),
        json!({"role": "user", "content": out.text}),
    ];
    ev(&mut m, 1, S, digest(&compacted, None));
    replace(&mut m, 1, S, compacted);
    assert!(m.memos.get_state(S, CARD).is_none(), "the card is gone: so is its entry");
}

/// d7–d9: a driver's FIFO. Full, the only sign is the broadcast notice:
/// checking, then (no echo came) unconfirmed with the notice's cause.
/// Revoked with ours in it: the driver's cause.
#[test]
fn a_drivers_full_queue_and_its_revocation() {
    let mut m = one();
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    ev(&mut m, 1, S, json!({"ev": "system_notice", "text": "steering queue full (16 messages) — message dropped"}));
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::Notice).line()))));
    // Resend: into the FIFO again (idle: a driver's echo), then revoked.
    let p = painted(&m, LiveId::FIRST);
    let again = m.resend_card(LiveId::FIRST, &p, Instant::now()).expect("Resend");
    m.card_sent(LiveId::FIRST, again.clone());
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": false}));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Queued));
    ev(&mut m, 1, S, json!({"ev": "driver_revoked", "reason": "lease ended", "undelivered_steering": [out.text]}));
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::DriverRevoked).line()))));
}

/// A driver's echo across a reattach (rule 5): idle, `Steered{delivered:
/// false}` means the FIFO took it; a reconnect can't say whether it is
/// still there.
#[test]
fn a_drivers_echo_across_a_reattach_may_still_be_queued() {
    let mut m = one();
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": false}));
    attach_with(&mut m, LiveId::FIRST, 1, S, &history(), |_| {}, true);
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::DriverQueue.line()))));
}

/// F17: no echo within 10 s: checking, settled at once on the view held
/// (nothing of ours): unconfirmed, Resend; checked again on the click.
#[test]
fn no_echo_in_ten_seconds_is_checked_then_offered_again() {
    let mut m = one();
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    m.tick_cards(Instant::now() + Duration::from_secs(5));
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Sending));
    m.tick_cards(Instant::now() + Duration::from_secs(11));
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::Timeout).line()))));
    // It did arrive, unseen: the view shows it now, and the click sends
    // nothing (it is in the chat).
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": out.text}));
    let p = painted(&m, LiveId::FIRST);
    assert!(m.resend_card(LiveId::FIRST, &p, Instant::now()).is_err());
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat));
}

/// A detach with an answer out: a composer's text goes back to it, the
/// card's stays the card's (no `Restore` of an answer's two lines).
#[test]
fn a_detach_gives_a_composer_its_text_and_keeps_the_cards() {
    let mut m = one();
    m.lives[LiveId::FIRST].sent(PaneId::FIRST, "typed".into());
    press(&mut m, LiveId::FIRST, "Refactor the parser");
    let fx = m.apply(Event::Detached { attach_seq: 1, session_id: Some(S.into()), reason: "gone".into() });
    assert_eq!(
        fx.iter().filter(|e| matches!(e, Effect::Restore(..))).collect::<Vec<_>>(),
        vec![&Effect::Restore(PaneId::FIRST, "typed".into())]
    );
    assert_eq!(m.memos.get_state(S, CARD), Some(State::Sending));
}

/// The card store `lid` draws for call `tool` now.
fn painted_at(m: &Model, lid: LiveId, tool: &str) -> Painted {
    let c = m.lives[lid].transcript.cards().card(tool).expect("the card");
    Painted { tool_id: c.tool_id.clone(), id: c.id.clone().unwrap(), doc: Arc::new(c.doc.clone().unwrap()), wait: c.wait }
}

/// `label` picked on the card asked `input`.
fn pick_in(input: &Value, label: &str) -> Reply {
    let Ok(cards_spec::Input::Create { doc, .. }) = cards_spec::parse_input(input) else { panic!() };
    Reply::Answer(cards_spec::parse_answer(&doc, &json!({"choice": label})).unwrap())
}

/// The agent calls card `tool` asking `input` live, and its result binds
/// `card`: the stream's events, no digest and no history after them.
fn ask_live(m: &mut Model, tool: &str, card: &str, input: &Value) {
    let llm = |v: Value| json!({"ev": "stream", "event": v});
    ev(m, 1, S, llm(json!({"kind": "llm", "llm": "response_start"})));
    ev(m, 1, S, llm(json!({"kind": "llm", "llm": "tool_use_start", "tool_name": "cards_ui", "tool_id": tool})));
    ev(m, 1, S, llm(json!({"kind": "llm", "llm": "tool_use", "tool_name": "cards_ui", "tool_id": tool, "input": input})));
    ev(m, 1, S, llm(json!({"kind": "llm", "llm": "tool_result", "tool_id": tool, "result": showing(card, input)})));
}

/// A compaction applied, its history not here yet: the history held is
/// the old conversation's, and a click there sends nothing (checking).
/// The compacted history lands with the card still asked: one click sends.
/// (Round 2's mutations: with the taken-in answers carried, the gap test
/// above no longer pinned the swap; this does.)
#[test]
fn no_answer_while_a_compactions_history_is_coming() {
    let mut m = one();
    let p = painted(&m, LiveId::FIRST);
    ev(&mut m, 1, S, json!({"ev": "compaction_started", "source": "manual", "disclosure": ""}));
    let applied = json!({"ev": "compaction_applied", "previous_session_id": S, "session_id": "j2", "chains_advanced": [], "msg_count": 5});
    ev(&mut m, 1, S, applied);
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(UNSETTLED.into()));
    assert!(m.memos.get_state(S, CARD).is_none(), "nothing went");
    let mut compacted = vec![
        json!({"role": "user", "content": "<context-summary>parser work</context-summary>"}),
        json!({"role": "assistant", "content": "Understood."}),
    ];
    compacted.extend(history()[1..].iter().cloned());
    ev(&mut m, 1, S, digest(&compacted, None));
    replace(&mut m, 1, S, compacted);
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    assert_eq!(out.text, answer("Refactor the parser"));
}

/// Shady #81 P2-1: the history matches its digest, but the card is the
/// live turn's alone (its call and its result streamed; no digest, no
/// history since). It draws, and a click, Skip included, sends nothing:
/// the history hasn't confirmed its binding. The history lands with it:
/// exactly one click sends.
#[test]
fn a_live_only_binding_sends_nothing_until_the_history_has_it() {
    let before = history()[..1].to_vec();
    let mut m = Model::new(ConnState::Connecting);
    attach(&mut m, LiveId::FIRST, 1, S, &before);
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 1, "trigger": "user"}));
    ask_live(&mut m, "t1", CARD, &ask());
    let t = &m.lives[LiveId::FIRST].transcript;
    assert!(t.history_settled(), "the old history still matches its digest");
    assert!(t.cards().card("t1").is_some_and(|c| c.answerable()), "the live card draws, open");
    let p = painted(&m, LiveId::FIRST);
    assert!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()).is_err(), "a click on a live-only binding");
    assert!(m.press_card(LiveId::FIRST, &p, Reply::Skip, Instant::now()).is_err(), "Skip on it");
    assert!(m.memos.get_state(S, CARD).is_none(), "nothing went");
    // The round's history: the call and its result, as drawn.
    let landed = history()[..3].to_vec();
    ev(&mut m, 1, S, digest(&landed, None));
    replace(&mut m, 1, S, landed);
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    assert_eq!(out.text, answer("Refactor the parser"));
    assert_eq!(m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now()), Err(OUT.into()), "exactly one");
}

/// Shady #81 P2-1, the reused id: the extension restarted and a live call
/// binds the card's id again (another question). Before the history has
/// it, neither card answers: the first is replaced, the second is the live
/// turn's alone. A history that binds the id elsewhere leaves the painted
/// click dead; the matching history lets it send once.
#[test]
fn a_live_rebind_of_the_id_answers_only_once_the_history_has_it() {
    let other = json!({"question": "Which branch?", "options": ["main", "dev"]});
    let mut m = one();
    let first = painted(&m, LiveId::FIRST);
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "and the branch?"}));
    ask_live(&mut m, "t2", CARD, &other);
    let second = painted_at(&m, LiveId::FIRST, "t2");
    assert!(m.lives[LiveId::FIRST].transcript.history_settled());
    assert_eq!(m.press_card(LiveId::FIRST, &first, pick("Refactor the parser"), Instant::now()), Err(CHANGED.into()), "replaced live");
    assert!(m.press_card(LiveId::FIRST, &second, pick_in(&other, "main"), Instant::now()).is_err(), "live only");
    assert!(m.memos.get_state(S, CARD).is_none(), "nothing went");
    // A history where the call bound another id: the painted card isn't it.
    let mut elsewhere = history();
    elsewhere.push(json!({"role": "user", "content": "and the branch?"}));
    elsewhere.push(json!({"role": "assistant", "content": [{"type": "tool_use", "id": "t2", "name": "cards_ui", "input": other}]}));
    let bound_elsewhere = showing("c9z9z9z", &other);
    elsewhere.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": bound_elsewhere}]}));
    ev(&mut m, 1, S, digest(&elsewhere, None));
    replace(&mut m, 1, S, elsewhere.clone());
    assert!(m.press_card(LiveId::FIRST, &second, pick_in(&other, "main"), Instant::now()).is_err(), "bound elsewhere");
    // The history as the live turn drew it: one click sends.
    let mut landed = elsewhere;
    landed[6] = json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": showing(CARD, &other)}]});
    ev(&mut m, 1, S, digest(&landed, None));
    replace(&mut m, 1, S, landed);
    let out = m.press_card(LiveId::FIRST, &second, pick_in(&other, "main"), Instant::now()).expect("sent");
    m.card_sent(LiveId::FIRST, out);
    assert!(m.press_card(LiveId::FIRST, &second, pick_in(&other, "dev"), Instant::now()).is_err(), "exactly one");
}

/// Shady #81 P2-2: busy, the answer is steered and the engine takes it in
/// (`SteeringDelivered`); the `Conversation` that clears the slot comes
/// with the persisted history still the old one (the round's checkpoint
/// comes later). It stays answered: no Resend and nothing sent again,
/// whatever comes meanwhile (an unrelated event, the clock), until the
/// history lands with it. With ours in the slot first, and without.
#[test]
fn a_delivered_answer_stays_answered_until_its_history_lands() {
    for slot in [true, false] {
        let mut m = one();
        ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
        let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
        assert!(out.busy, "a steer while busy");
        ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
        if slot {
            ev(&mut m, 1, S, digest(&history(), Some(&out.text)));
        }
        assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Queued), "slot {slot}");
        ev(&mut m, 1, S, json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": out.text}}));
        assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::InChat), "slot {slot}: delivered");
        ev(&mut m, 1, S, digest(&history(), None));
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "slot {slot}: the old history, the slot cleared");
        ev(&mut m, 1, S, json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": "Refactoring."}}));
        m.tick_cards(Instant::now() + Duration::from_secs(30));
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "slot {slot}: an event, the clock");
        // The same history again, a resync's and a digest's: no word on it
        // after the delivery (Shady #81 round 2).
        replace(&mut m, 1, S, history());
        ev(&mut m, 1, S, digest(&history(), None));
        m.tick_cards(Instant::now() + Duration::from_secs(60));
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "slot {slot}: the old history again");
        let p = painted(&m, LiveId::FIRST);
        assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "slot {slot}: no Resend");
        assert!(m.resend_card(LiveId::FIRST, &p, Instant::now()).is_err(), "slot {slot}: nothing sent again");
        // The round's checkpoint: the history with it.
        let mut after = with(&["go on"]);
        after.push(json!({"role": "user", "content": out.text}));
        ev(&mut m, 1, S, digest(&after, None));
        replace(&mut m, 1, S, after);
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "slot {slot}: landed");
    }
}

/// Shady #81 P2-2, the other side: the daemon restarts after the delivery
/// and before its checkpoint, and the reattach's history doesn't have it.
/// That one may be lost: not confirmed, with Resend.
#[test]
fn a_restart_between_the_delivery_and_its_checkpoint_is_not_confirmed() {
    let mut m = one();
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
    let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
    ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
    ev(&mut m, 1, S, json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": out.text}}));
    ev(&mut m, 1, S, digest(&history(), None));
    attach_with(&mut m, LiveId::FIRST, 1, S, &history(), |_| {}, true);
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::Attached).line()))));
    let p = painted(&m, LiveId::FIRST);
    assert!(m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()));
    let again = m.resend_card(LiveId::FIRST, &p, Instant::now()).expect("Resend sends");
    assert_eq!(again.text, out.text);
}

/// An answer steered while busy that the engine takes in
/// (`SteeringDelivered`), the slot cleared on the old history: `out`.
fn delivered(m: &mut Model) -> Outgoing {
    ev(m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
    let out = press(m, LiveId::FIRST, "Refactor the parser");
    ev(m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
    ev(m, 1, S, json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": out.text}}));
    ev(m, 1, S, digest(&history(), None));
    assert_eq!(state(m, LiveId::FIRST, S), Some((State::InChat, None)), "taken in");
    out
}

/// The turn ends: its stream's `Done`, then its last digest (`end`).
fn turn_ends(m: &mut Model, end: &[Value]) {
    ev(m, 1, S, json!({"ev": "stream", "event": {"kind": "session", "session": "done"}}));
    ev(m, 1, S, digest(end, None));
}

/// Shady #81 round 2, P2-2's other edge: the engine took the answer in
/// and the turn ended without it in the history (a failed turn's repair,
/// say). Before the turn's end no history says it is gone, a new one
/// included; the first settled one after it (`Idle`, which the daemon
/// sends once the turn's last history is saved) is the daemon's word:
/// not confirmed, the turn's end its cause, with Resend, which sends it
/// again. The turn's history lands before the `Idle`, and after it.
#[test]
fn a_delivered_answer_the_turns_end_didnt_save_is_not_confirmed() {
    for landed_first in [true, false] {
        let mut m = one();
        let out = delivered(&mut m);
        let end = with(&["go on"]);
        turn_ends(&mut m, &end);
        if landed_first {
            replace(&mut m, 1, S, end.clone());
            assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{landed_first}: the turn not over");
        }
        ev(&mut m, 1, S, json!({"ev": "idle"}));
        if !landed_first {
            assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{landed_first}: its history coming");
            replace(&mut m, 1, S, end);
        }
        let lost = Some(Cause::Lost(Trigger::Idle).line());
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, lost)), "{landed_first}");
        let p = painted(&m, LiveId::FIRST);
        assert!(m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{landed_first}: Resend");
        let again = m.resend_card(LiveId::FIRST, &p, Instant::now()).expect("Resend sends");
        assert_eq!((again.text, again.busy), (out.text, false), "{landed_first}: a Submit, the turn over");
        assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Sending));
    }
}

/// The other side: the turn's end saved it. Answered, by the history,
/// never offered again: with its round's checkpoint before the end, and
/// with only the turn's last history.
#[test]
fn a_delivered_answer_the_turns_end_saved_is_answered() {
    for checkpoint in [true, false] {
        let mut m = one();
        let out = delivered(&mut m);
        let mut round = with(&["go on"]);
        round.push(json!({"role": "user", "content": out.text}));
        if checkpoint {
            ev(&mut m, 1, S, digest(&round, None));
            replace(&mut m, 1, S, round.clone());
            assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{checkpoint}: the round's checkpoint");
        }
        let mut end = round;
        end.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Refactoring it."}]}));
        turn_ends(&mut m, &end);
        ev(&mut m, 1, S, json!({"ev": "idle"}));
        replace(&mut m, 1, S, end);
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{checkpoint}: the turn's end");
        let p = painted(&m, LiveId::FIRST);
        assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{checkpoint}: no Resend");
        assert!(m.resend_card(LiveId::FIRST, &p, Instant::now()).is_err(), "{checkpoint}: nothing sent again");
    }
}

/// Taken in, then the turn's end compacts (auto): the compacted history
/// is the daemon's word after the delivery. While the compaction runs and
/// its history comes, answered. The card and its answer in its kept
/// tail: answered. The card summarized away: its entry goes with it,
/// never not confirmed nor offered again.
#[test]
fn a_delivered_answer_then_a_compaction() {
    for kept in [true, false] {
        let mut m = one();
        let out = delivered(&mut m);
        let mut end = with(&["go on"]);
        end.push(json!({"role": "user", "content": out.text}));
        end.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Refactoring it."}]}));
        turn_ends(&mut m, &end);
        ev(&mut m, 1, S, json!({"ev": "compaction_started", "source": "auto", "disclosure": ""}));
        let applied =
            json!({"ev": "compaction_applied", "previous_session_id": S, "session_id": "j2", "chains_advanced": [], "msg_count": 4});
        ev(&mut m, 1, S, applied);
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{kept}: compacting");
        let mut compacted = vec![
            json!({"role": "user", "content": "<context-summary>parser work</context-summary>"}),
            json!({"role": "assistant", "content": "Understood."}),
        ];
        compacted.extend(if kept { end[1..].to_vec() } else { end[end.len() - 2..].to_vec() });
        ev(&mut m, 1, S, digest(&compacted, None));
        ev(&mut m, 1, S, json!({"ev": "idle"}));
        assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{kept}: its history coming");
        replace(&mut m, 1, S, compacted);
        if kept {
            assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{kept}: answered");
            let p = painted(&m, LiveId::FIRST);
            assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{kept}: no Resend");
        } else {
            assert!(m.memos.get_state(S, CARD).is_none(), "{kept}: the card is gone, and its entry");
        }
    }
}

/// The daemon dropped `n` events for this desk and carried on: its notice,
/// where they would have been, on its own seq (SynapsCLI `189a5a19`,
/// `daemon/conn.rs:719-728`).
fn lagged(m: &mut Model, n: u64) -> Vec<Effect> {
    let v = json!({"ev": "system_notice", "text": format!("event stream lagged; {n} dropped")});
    m.apply(Event::session(1, S, u64::MAX, decode_event(&v).unwrap(), Arc::new(v)))
}

/// The answer's words on `sid`'s card, as the card says them.
fn words(m: &Model, lid: LiveId, sid: &str) -> (&'static str, Option<String>) {
    let c = m.lives[lid].transcript.cards().card("t1").expect("the card");
    m.memos.words(sid, m.memos.entry(sid, c).expect("an entry"))
}

/// Shady #81 round 3: the daemon dropped events for this desk and carried
/// on. Among them the round's checkpoint and the turn's `Done`, its last
/// digest too or not, and with `slot` the digest that cleared ours from
/// the slot; the turn's `Idle` came. The history held is no word on it,
/// looked at again (another event, the clock): answered, no Resend, and a
/// click sends nothing and says why. The history asked for again, and an
/// event on this stream after the notice that says the slot (round 6),
/// settle it: the turn's last digest (`last`: it came after the notice),
/// a `Dequeued` of a typed steer before the `Idle`, no digest since the
/// gap (`dequeued`: the history asked for again settles it alone, the
/// digest from before the gap no word), or a digest after the history
/// (`after`). With ours (`saved`), answered; without, not confirmed, the
/// turn's end its cause, with Resend. The history alone decides nothing
/// that needs the slot.
#[test]
fn dropped_events_hold_a_delivered_answer_until_the_history_asked_for_again() {
    for slot in [false, true] {
        for word in ["last", "dequeued", "after"] {
            for saved in [false, true] {
                let what = format!("slot {slot}, {word}, saved {saved}");
                let mut m = one();
                ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
                let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
                ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
                ev(&mut m, 1, S, digest(&history(), Some(&out.text)));
                ev(&mut m, 1, S, json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": out.text}}));
                if !slot {
                    ev(&mut m, 1, S, digest(&history(), None));
                }
                assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{what}: taken in");
                let mut end = with(&["go on"]);
                if saved {
                    end.push(json!({"role": "user", "content": out.text}));
                    end.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Refactoring it."}]}));
                }
                lagged(&mut m, 7);
                assert!(!m.lives[LiveId::FIRST].transcript.history_settled(), "{what}: not settled");
                match word {
                    "last" => drop(ev(&mut m, 1, S, digest(&end, None))),
                    "dequeued" => drop(ev(&mut m, 1, S, json!({"ev": "dequeued", "text": "a typed note"}))),
                    _ => {}
                }
                ev(&mut m, 1, S, json!({"ev": "idle"}));
                assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{what}: the Idle");
                ev(&mut m, 1, S, json!({"ev": "system_notice", "text": "a note"}));
                m.tick_cards(Instant::now() + Duration::from_secs(5));
                assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{what}: the history held, again");
                assert_eq!(words(&m, LiveId::FIRST, S), ("answered", None), "{what}");
                let p = painted(&m, LiveId::FIRST);
                assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{what}: no Resend");
                assert_eq!(m.resend_card(LiveId::FIRST, &p, Instant::now()), Err(RESYNCING.into()), "{what}: nothing sent, and why");
                replace(&mut m, 1, S, end.clone());
                if word == "after" {
                    // No word on the slot since the notice (the one held
                    // may still say ours, `slot`): nothing sends yet.
                    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{what}: the slot unknown");
                    assert_eq!(m.resend_card(LiveId::FIRST, &p, Instant::now()), Err(RESYNCING.into()), "{what}: the slot unknown");
                    ev(&mut m, 1, S, digest(&end, None));
                }
                if saved {
                    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "{what}: answered");
                    assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{what}: no Resend");
                    assert!(m.resend_card(LiveId::FIRST, &p, Instant::now()).is_err(), "{what}: nothing sent again");
                } else {
                    let lost = Some(Cause::Lost(Trigger::Idle).line());
                    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, lost)), "{what}: not confirmed");
                    assert!(m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{what}: Resend");
                    let again = m.resend_card(LiveId::FIRST, &p, Instant::now()).expect("Resend sends");
                    assert_eq!((again.text, again.busy), (out.text, false), "{what}: a Submit, the turn over");
                }
            }
        }
    }
}

/// The history asked for again doesn't come. Past the memo's own wait for
/// a settled view, an answer taken in whose turn ended says it couldn't be
/// confirmed and the agent may still have it, with no Resend (nothing
/// decided: the memo's state is as it was), and the clock stops. The
/// history alone lands: still so, the slot unknown. "Check again" asks for
/// the history again (the client's `Resync`, on the same attachment, which
/// stays), and the card checks for another wait; that history lands too,
/// and still nothing is decided (it can settle the history, not the
/// slot), and past the wait it says so again. A digest after the gap says
/// the slot: it settles as ever.
#[test]
fn dropped_events_past_the_wait_say_the_chat_couldnt_be_checked() {
    let mut m = one();
    let out = delivered(&mut m);
    lagged(&mut m, 3);
    ev(&mut m, 1, S, json!({"ev": "idle"}));
    assert!(m.memos.timed(), "the clock runs for the gap");
    m.tick_cards(Instant::now() + Duration::from_secs(9));
    assert_eq!(words(&m, LiveId::FIRST, S), ("answered", None), "within the wait");
    m.tick_cards(Instant::now() + Duration::from_secs(11));
    assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(MAY_HAVE_IT.to_string())), "past it");
    assert_eq!(m.memos.answer_gap(S), MAY_HAVE_IT, "past it, its row's line");
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "nothing decided");
    let p = painted(&m, LiveId::FIRST);
    assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "no Resend");
    assert_eq!(m.resend_card(LiveId::FIRST, &p, Instant::now()), Err(UNCHECKED.into()));
    assert!(!m.memos.timed(), "the clock stops");
    replace(&mut m, 1, S, with(&["go on"]));
    assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(MAY_HAVE_IT.to_string())), "the history alone");
    assert_eq!(m.resend_card(LiveId::FIRST, &p, Instant::now()), Err(UNCHECKED.into()), "the history alone");
    let fx = m.check_again(LiveId::FIRST, Instant::now());
    assert!(matches!(fx, Some(Effect::Resync(1))), "Check again asks for the history again, on its attachment: {fx:?}");
    assert_eq!(m.lives[LiveId::FIRST].attachment(), Some(1), "the attachment stays: no reattach");
    assert_eq!(words(&m, LiveId::FIRST, S), ("answered", None), "checking again");
    assert_eq!(m.resend_card(LiveId::FIRST, &p, Instant::now()), Err(RESYNCING.into()));
    assert!(m.memos.timed(), "for another wait");
    replace(&mut m, 1, S, with(&["go on"]));
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::InChat, None)), "its history: still nothing decided");
    assert_eq!(m.resend_card(LiveId::FIRST, &p, Instant::now()), Err(RESYNCING.into()), "its history: the slot unknown");
    m.tick_cards(Instant::now() + Duration::from_secs(11));
    assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(MAY_HAVE_IT.to_string())), "past the wait again");
    ev(&mut m, 1, S, digest(&with(&["go on"]), None));
    assert!(m.check_again(LiveId::FIRST, Instant::now()).is_none(), "nothing to check again");
    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, Some(Cause::Lost(Trigger::Idle).line()))));
    let again = m.resend_card(LiveId::FIRST, &p, Instant::now()).expect("Resend sends");
    assert_eq!(again.text, out.text);
}

/// A card nobody answered yet, through a gap: a click sends nothing and
/// says why (checking; past the wait, couldn't check), a digest after the
/// notice not ending it. The history asked for again does, or an attach
/// (its snapshot): then a click answers.
#[test]
fn a_click_while_dropped_events_resync_sends_nothing_and_says_why() {
    for reattach in [false, true] {
        let mut m = one();
        lagged(&mut m, 2);
        let p = painted(&m, LiveId::FIRST);
        let click = |m: &mut Model| m.press_card(LiveId::FIRST, &p, pick("Refactor the parser"), Instant::now());
        assert_eq!(click(&mut m), Err(RESYNCING.into()), "{reattach}");
        assert!(m.memos.get_state(S, CARD).is_none(), "{reattach}: nothing out");
        m.tick_cards(Instant::now() + Duration::from_secs(11));
        assert_eq!(click(&mut m), Err(UNCHECKED.into()), "{reattach}: past the wait");
        ev(&mut m, 1, S, digest(&history(), None));
        assert_eq!(click(&mut m), Err(UNCHECKED.into()), "{reattach}: a digest alone");
        if reattach {
            attach_with(&mut m, LiveId::FIRST, 1, S, &history(), |_| {}, true);
        } else {
            replace(&mut m, 1, S, history());
        }
        let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
        assert_eq!((out.busy, m.memos.get_state(S, CARD)), (false, Some(State::Sending)), "{reattach}: answered");
    }
}

/// Shady #81 round 4, his trace: ours sent while busy (a `Steer`); the
/// turn fails before taking it in, so the engine keeps it in the slot
/// (SynapsCLI `189a5a19`, `actor.rs:4135-4146`); its echo and the digests
/// that held it are among events the daemon dropped; the notice and the
/// `Idle` come, then the history asked for again, without it. No echo in
/// 10 s: checked, on a history that doesn't have it and a slot that the
/// last word before the gap says is empty. That is no word since: nothing
/// is decided, and Resend sends nothing (at `11d18d7` it was not
/// confirmed, and Resend put it in twice, the held one going in with it).
/// Past the memo's own wait (`late`), still none, and "Check again" asks
/// for the history again: it lands, and still none. Then a digest after
/// the gap or a reattach's snapshot decides (round 6: the slot said on
/// this stream, nothing read out of band): ours held, no Resend; empty,
/// the turn over, not confirmed, with Resend (a `Submit`).
#[test]
fn a_steer_the_engine_held_through_dropped_events_is_never_resent_on_a_stale_slot() {
    for late in [false, true] {
        for word in ["digest", "attach"] {
            for held in [true, false] {
                let what = format!("late {late}, {word}, held {held}");
                let mut m = one();
                ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
                let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
                assert!(out.busy, "{what}: a Steer");
                lagged(&mut m, 5);
                ev(&mut m, 1, S, json!({"ev": "idle"}));
                let now = with(&["go on"]);
                replace(&mut m, 1, S, now.clone());
                let p = painted(&m, LiveId::FIRST);
                let t0 = Instant::now();
                m.tick_cards(t0 + Duration::from_secs(11));
                assert_eq!(m.memos.get_state(S, CARD), Some(State::Checking), "{what}: no echo: checking, nothing decided");
                assert!(!m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards()), "{what}: no Resend");
                assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(UNCHECKED.into()), "{what}: nothing sent");
                if late {
                    m.tick_cards(t0 + Duration::from_secs(22));
                    assert_eq!(m.memos.get_state(S, CARD), Some(State::Unconfirmed), "{what}: the memo's own wait");
                    assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(UNCHECKED.into()), "{what}: still nothing sent");
                    assert!(matches!(m.check_again(LiveId::FIRST, t0), Some(Effect::Resync(1))), "{what}: Check again");
                    assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(RESYNCING.into()), "{what}: checking again");
                    replace(&mut m, 1, S, now.clone());
                    assert_eq!(m.memos.get_state(S, CARD), Some(State::Unconfirmed), "{what}: its history decides nothing");
                    assert!(m.resend_card(LiveId::FIRST, &p, t0).is_err(), "{what}: its history: nothing sent");
                }
                let slot = held.then_some(out.text.as_str());
                match word {
                    "digest" => {
                        ev(&mut m, 1, S, digest(&now, slot));
                    }
                    _ => attach_with(&mut m, LiveId::FIRST, 1, S, &now, |v| v["conversation"]["queued_message"] = json!(slot), true),
                }
                let may = m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards());
                if held {
                    assert_eq!(m.memos.get_state(S, CARD), Some(State::Held), "{what}: held");
                    assert!(!may, "{what}: no Resend");
                    assert!(m.resend_card(LiveId::FIRST, &p, t0).is_err(), "{what}: nothing sent");
                } else {
                    assert_eq!(m.memos.get_state(S, CARD), Some(State::Unconfirmed), "{what}: not confirmed");
                    assert!(may, "{what}: Resend");
                    let again = m.resend_card(LiveId::FIRST, &p, t0).expect("Resend sends");
                    assert_eq!((again.text, again.busy), (out.text, false), "{what}: a Submit, the turn over");
                }
            }
        }
    }
}

/// Shady #81 round 5, his trace: ours sent while busy (a `Steer`), its echo
/// heard: queued. The turn ends with it in the slot, and a compaction
/// starts that it rides (SynapsCLI `189a5a19`, `actor.rs:4168-4176`; the
/// turn's digest said the slot empty, `:4119-4125`); events are dropped
/// (the compaction's start among them, or not: `start`). The owner
/// cancels: `CompactionCancelled`, `Dequeued` with ours, `Idle`, and no
/// digest (`:3508-3518`); the history asked for again, without it, comes
/// before those (`early`) or after. The `Dequeued` says the slot on this
/// stream, in order: empty. Ours is not confirmed, the agent stopped
/// before reading it, with Resend, a `Submit` (it goes in once), and
/// nothing later says it is held (nothing is read out of band, whose late
/// snapshot did at `d557fd9`). Its `Dequeued` dropped too (`heard`
/// false): no word on the slot, so no Resend; past the wait it couldn't
/// be confirmed, the agent may have it, with "Check again", which asks
/// for the history only and leaves the slot unknown; a digest says it.
#[test]
fn a_cancelled_compaction_dequeues_ours_in_order_through_dropped_events() {
    for start in [true, false] {
        for early in [false, true] {
            for heard in [true, false] {
                let what = format!("start {start}, early {early}, heard {heard}");
                let mut m = one();
                ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
                let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
                assert!(out.busy, "{what}: a Steer");
                ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
                assert_eq!(m.memos.get_state(S, CARD), Some(State::Queued), "{what}: queued");
                let end = with(&["go on"]);
                ev(&mut m, 1, S, digest(&end, None));
                if start {
                    ev(&mut m, 1, S, json!({"ev": "compaction_started", "source": "auto", "disclosure": ""}));
                }
                lagged(&mut m, 5);
                if early {
                    replace(&mut m, 1, S, end.clone());
                }
                ev(&mut m, 1, S, json!({"ev": "compaction_cancelled"}));
                if heard {
                    ev(&mut m, 1, S, json!({"ev": "dequeued", "text": out.text}));
                }
                ev(&mut m, 1, S, json!({"ev": "idle"}));
                if !early {
                    replace(&mut m, 1, S, end.clone());
                }
                let p = painted(&m, LiveId::FIRST);
                let may = |m: &Model| m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards());
                let t0 = Instant::now();
                if heard {
                    let stopped = Some(Cause::Lost(Trigger::Dequeued).line());
                    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, stopped.clone())), "{what}: dequeued, in order");
                    assert!(may(&m), "{what}: Resend");
                    ev(&mut m, 1, S, json!({"ev": "system_notice", "text": "a note"}));
                    m.tick_cards(t0 + Duration::from_secs(30));
                    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, stopped)), "{what}: nothing later says held");
                    let again = m.resend_card(LiveId::FIRST, &p, t0).expect("Resend sends");
                    assert_eq!((again.text, again.busy), (out.text, false), "{what}: a Submit, once");
                    continue;
                }
                assert_eq!(m.memos.get_state(S, CARD), Some(State::Checking), "{what}: no word on the slot: checking");
                assert!(!may(&m), "{what}: no Resend");
                assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(RESYNCING.into()), "{what}: nothing sent");
                m.tick_cards(t0 + Duration::from_secs(11));
                assert_eq!(m.memos.get_state(S, CARD), Some(State::Unconfirmed), "{what}: the memo's own wait");
                assert_eq!(m.memos.answer_gap(S), MAY_HAVE_IT, "{what}: couldn't confirm, the agent may have it");
                assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(UNCHECKED.into()), "{what}: still nothing sent");
                let fx = m.check_again(LiveId::FIRST, t0);
                assert!(matches!(fx, Some(Effect::Resync(1))), "{what}: Check again: the history again, {fx:?}");
                assert_eq!(m.lives[LiveId::FIRST].attachment(), Some(1), "{what}: no reattach");
                replace(&mut m, 1, S, end.clone());
                assert!(!m.lives[LiveId::FIRST].transcript.slot_known(), "{what}: its history leaves the slot unknown");
                assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(RESYNCING.into()), "{what}: nothing sent");
                ev(&mut m, 1, S, digest(&end, None));
                assert!(may(&m), "{what}: a digest says it: Resend");
                let again = m.resend_card(LiveId::FIRST, &p, t0).expect("Resend sends");
                assert_eq!((again.text, again.busy), (out.text, false), "{what}: a Submit");
            }
        }
    }
}

/// Shady #81 round 6: an answer the engine's slot had before the gap, and
/// no event since that says the slot. `held`: the turn ended with it in
/// the slot (F21's way), a compaction started that it rides; the owner
/// cancels: `CompactionCancelled`, `Dequeued` with ours (dropped), `Idle`
/// (SynapsCLI `189a5a19`, `actor.rs:3508-3518`). `queued`: a turn streams,
/// and the rest of it is dropped. The history asked for again, without
/// it. Within the wait its words stand. Past it they would say the slot
/// has it for good (no clock moves either state): it says it couldn't be
/// confirmed and the agent may still have it, with no Resend, the memo's
/// state as it was. "Check again" checks for another wait, and the card
/// says it is checking, not held again; that history lands, and nothing
/// is decided; past the wait it says so again. Then an event on this
/// stream settles it as ever (`end`): a digest with ours (held or queued
/// again), a digest with the slot empty (held: the `Idle` kept, not
/// confirmed, with Resend), another cancel's `Dequeued` and `Idle` (not
/// confirmed, the agent stopped before reading it, with Resend), or a
/// history with it in (answered).
#[test]
fn an_answer_held_before_dropped_events_says_it_couldnt_be_confirmed_past_the_wait() {
    for kind in ["held", "queued"] {
        for end in ["ours", "empty", "dequeued", "history"] {
            if kind == "queued" && end == "empty" {
                // The turn's `Idle` dropped: the memo waits for the next
                // (the module's residual (a)), the gap over.
                continue;
            }
            let what = format!("{kind}, {end}");
            let held = kind == "held";
            let mut m = one();
            ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": "go on"}));
            let out = press(&mut m, LiveId::FIRST, "Refactor the parser");
            ev(&mut m, 1, S, json!({"ev": "steered", "text": out.text, "delivered": true}));
            let mut now = history();
            now.push(json!({"role": "user", "content": "go on"}));
            ev(&mut m, 1, S, digest(&now, Some(&out.text)));
            replace(&mut m, 1, S, now.clone());
            if held {
                ev(&mut m, 1, S, json!({"ev": "idle"}));
                ev(&mut m, 1, S, json!({"ev": "compaction_started", "source": "auto", "disclosure": ""}));
            }
            let (word, st) = if held {
                ("held · it goes in after the agent's next turn", State::Held)
            } else {
                ("queued · the agent reads it at its next step", State::Queued)
            };
            assert_eq!(m.memos.get_state(S, CARD), Some(st), "{what}: before the gap");
            lagged(&mut m, 5);
            if held {
                ev(&mut m, 1, S, json!({"ev": "compaction_cancelled"}));
                ev(&mut m, 1, S, json!({"ev": "idle"}));
            }
            replace(&mut m, 1, S, now.clone());
            assert!(!m.lives[LiveId::FIRST].transcript.slot_known(), "{what}: no word on the slot");
            let p = painted(&m, LiveId::FIRST);
            let may = |m: &Model| m.memos.may_resend(S, &p.id, m.lives[LiveId::FIRST].transcript.cards());
            let t0 = Instant::now();
            m.tick_cards(t0 + Duration::from_secs(5));
            assert_eq!(words(&m, LiveId::FIRST, S), (word, None), "{what}: within the wait");
            m.tick_cards(t0 + Duration::from_secs(11));
            assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(MAY_HAVE_IT.to_string())), "{what}: past it");
            assert_eq!(m.memos.get_state(S, CARD), Some(st), "{what}: nothing decided");
            assert!(!may(&m), "{what}: no Resend");
            assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(UNCHECKED.into()), "{what}: nothing sent");
            let fx = m.check_again(LiveId::FIRST, t0 + Duration::from_secs(12));
            assert!(matches!(fx, Some(Effect::Resync(1))), "{what}: Check again: the history again, {fx:?}");
            assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(RESYNCING.to_string())), "{what}: checking, not {kind} again");
            replace(&mut m, 1, S, now.clone());
            assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(RESYNCING.to_string())), "{what}: its history decides nothing");
            assert_eq!(m.resend_card(LiveId::FIRST, &p, t0), Err(RESYNCING.into()), "{what}: nothing sent");
            m.tick_cards(t0 + Duration::from_secs(23));
            assert_eq!(words(&m, LiveId::FIRST, S), ("not confirmed", Some(MAY_HAVE_IT.to_string())), "{what}: past the wait again");
            assert_eq!(m.memos.get_state(S, CARD), Some(st), "{what}: still nothing decided");
            match end {
                "ours" => drop(ev(&mut m, 1, S, digest(&now, Some(&out.text)))),
                "empty" => drop(ev(&mut m, 1, S, digest(&now, None))),
                "dequeued" => {
                    ev(&mut m, 1, S, json!({"ev": "dequeued", "text": out.text}));
                    ev(&mut m, 1, S, json!({"ev": "idle"}));
                }
                _ => {
                    now.push(json!({"role": "user", "content": out.text}));
                    replace(&mut m, 1, S, now.clone());
                }
            }
            match end {
                "ours" => {
                    assert_eq!(words(&m, LiveId::FIRST, S), (word, None), "{what}: the slot has it");
                    assert!(!may(&m), "{what}: no Resend");
                }
                "history" => {
                    assert_eq!(words(&m, LiveId::FIRST, S), ("answered", None), "{what}: in the chat");
                    assert!(!may(&m), "{what}: no Resend");
                }
                _ => {
                    let trigger = if end == "empty" { Trigger::Idle } else { Trigger::Dequeued };
                    let lost = Some(Cause::Lost(trigger).line());
                    assert_eq!(state(&m, LiveId::FIRST, S), Some((State::Unconfirmed, lost)), "{what}: not confirmed");
                    assert!(may(&m), "{what}: Resend");
                    let again = m.resend_card(LiveId::FIRST, &p, t0).expect("Resend sends");
                    assert_eq!(again.text, out.text, "{what}: once");
                }
            }
        }
    }
}

/// Shady #103 R4-P2-1: a composer message waiting for its notices' marks
/// takes its place in flight when it goes on the wire, not when it was
/// typed. A card's answer that went first, overtaking it, is the one the
/// next refusal is about: its memo hears it, the message isn't given back
/// (it stays in flight), and its echo, the text as sent, confirms it.
#[test]
fn a_refusal_is_the_oldest_input_on_the_wire_not_the_oldest_typed() {
    let mut m = one();
    let wire = "Ship it.\n[block plan v1 dismissed]";
    m.lives[LiveId::FIRST].waiting(PaneId::FIRST, "Ship it.".into(), 7);
    let _ = press(&mut m, LiveId::FIRST, "Refactor the parser");
    // Its marks written: it goes now, after the answer.
    assert_eq!(m.lives[LiveId::FIRST].in_flight.went(7, Some(wire.into())), None);
    let refused = synaps_client::Error::Refused { command: Some("submit".into()), reason: "input is owned by client #1".into() };
    let fx = m.apply(Event::Error { attach_seq: Some(1), error: refused });
    assert!(!fx.iter().any(|e| matches!(e, Effect::Restore(..) | Effect::Unsent { .. })), "the message isn't given back: {fx:?}");
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::NotSent), "the answer was refused");
    assert_eq!(m.lives[LiveId::FIRST].in_flight.iter().cloned().collect::<Vec<_>>(), ["Ship it."], "the message is still out");
    ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": wire}));
    assert!(m.lives[LiveId::FIRST].in_flight.is_empty(), "its echo, as sent, confirmed it");
}

/// R4-P2-1 on an attachment a tab switch left: what it kept in flight is
/// in wire order too. The overtaking answer's refusal is its card's, and
/// the message that went after it is confirmed by its echo; nothing goes
/// to a draft.
#[test]
fn a_left_attachments_refusal_is_the_oldest_input_on_the_wire() {
    let mut m = one();
    let wire = "Ship it.\n[block plan v1 dismissed]";
    m.lives[LiveId::FIRST].waiting(PaneId::FIRST, "Ship it.".into(), 7);
    let _ = press(&mut m, LiveId::FIRST, "Refactor the parser");
    assert_eq!(m.lives[LiveId::FIRST].in_flight.went(7, Some(wire.into())), None);
    let _ = m.switch_out(LiveId::FIRST);
    attach(&mut m, LiveId::FIRST, 2, S2, &[]);
    let refused = synaps_client::Error::Refused { command: Some("submit".into()), reason: "input is owned by client #1".into() };
    let fx = m.apply(Event::Error { attach_seq: Some(1), error: refused.clone() });
    assert!(fx.is_empty(), "no draft gets it: {fx:?}");
    assert_eq!(m.memos.get_state(S, CARD), Some(State::NotSent), "the answer was refused");
    let fx = ev(&mut m, 1, S, json!({"ev": "turn_started", "turn_baseline": 4, "trigger": "user", "user_text": wire}));
    assert!(fx.is_empty(), "{fx:?}");
    let fx = m.apply(Event::Error { attach_seq: Some(1), error: refused });
    assert!(fx.is_empty(), "nothing left in flight there: {fx:?}");
}

/// A message still waiting for its marks when its tab was left can't go
/// to that attachment: once they're written it isn't sent, and its text
/// goes back to the pane that sent it (as a refusal there gives it).
#[test]
fn a_message_waiting_when_its_tab_was_left_comes_back_unsent() {
    let mut m = one();
    m.lives[LiveId::FIRST].waiting(PaneId::FIRST, "Ship it.".into(), 7);
    let _ = m.switch_out(LiveId::FIRST);
    attach(&mut m, LiveId::FIRST, 2, S2, &[]);
    assert_eq!(m.left_went(1, 8), None, "not one of its");
    assert_eq!(m.left_went(1, 7), Some(Effect::Unsent { pane: PaneId::FIRST, session: S.into(), text: "Ship it.".into() }));
    assert_eq!(m.left_went(1, 7), None, "once");
}

// ── Two memos, one session: the wire's order (Shady #115 R1) ─────────

/// The plans `p` and `q`'s bound board, and a hand-back of `id` (its
/// edit, line 1).
fn plan_edit(id: &str, set: Value) -> (synaps_client::blocks::Drawn, cards_spec::block::message::Edit, crate::handback::Line1) {
    let plan = |id: &str| {
        json!({"op":"put","id":id,"kind":"plan","title":"Plan","body":{"steps":[
        {"id":"fix","label":"Fix","state":"todo"},{"id":"deploy","label":"Deploy","state":"todo"}]}})
    };
    let ops = json!([plan("p"), plan("q")]);
    let m = vec![
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "tp", "name": "cards_block", "input": {"ops": ops}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tp", "content": synaps_client::synthetic::block_receipt(&ops)}]}),
    ];
    let (b, events) = cards_spec::board::Board::of_history(&m);
    let st = b.bound(&events);
    let p = st.block(&cards_spec::block::Ref::parse(id).unwrap()).unwrap();
    let e = cards_spec::block::message::Edit::new(p.id.clone(), p.rev, p.tag, &json!({"set": set})).unwrap();
    let d = synaps_client::blocks::Drawn { board: Some(Arc::new(st)), ..Default::default() };
    (d, e, crate::handback::Line1 { title: Some("Plan".into()), back_to: None, pieces: vec!["a change".into()] })
}

/// A hand-back of `set` on block `id` of [`S`], its clock `now`, handed
/// to the wire: its body.
fn hand_back(m: &mut Model, id: &str, set: Value, now: Instant) -> String {
    let (d, e, l1) = plan_edit(id, set);
    let t = synaps_client::Transcript::new();
    let text = m.memos.edits.hand_back(S, &e, &l1, &cards_spec::block::message::Trailer::default(), &t, Some(&d), now).expect("admitted");
    m.lives[LiveId::FIRST].edit_sent(text.clone());
    text
}

/// [`CARD`] answered `label` on [`S`], its clock `now`, handed to the wire.
fn answer_at(m: &mut Model, label: &str, now: Instant) {
    let c = m.lives[LiveId::FIRST].transcript.cards().card("t1").expect("the card").clone();
    let text = m.memos.press(S, &c, pick(label), now).expect("pressed");
    m.lives[LiveId::FIRST].card_sent(CardId::parse(CARD).unwrap(), text);
}

fn refuse(m: &mut Model, reason: &str) {
    let refused = synaps_client::Error::Refused { command: Some("submit".into()), reason: reason.into() };
    m.apply(Event::Error { attach_seq: Some(1), error: refused });
}

fn edit_state(m: &Model, body: &str) -> Option<State> {
    m.memos.edits.get(S, body).map(|e| e.state)
}

/// §3.7, "Two memos, one session", by the wire's order: a `Refused`
/// names no text, so the window's inputs in flight (the order they went)
/// say whose it is, and only that entry hears it. A card's answer then a
/// hand-back: the first refusal is the card's, the second the
/// hand-back's. The hand-back first: the other way. Their clocks don't
/// decide: the same instant, or the hand-back's older though it went
/// second, the refusal is still the wire's oldest input's.
#[test]
fn a_refusal_is_the_wire_oldest_inputs_whatever_the_memos_clocks() {
    let t0 = Instant::now();
    // The card's answer, then the hand-back.
    let mut m = one();
    answer_at(&mut m, "Refactor the parser", t0);
    let body = hand_back(&mut m, "p", json!({"steps.fix.state":"skipped"}), t0 + Duration::from_millis(5));
    assert_eq!(m.lives[LiveId::FIRST].in_flight.iter().count(), 2, "both on the wire");
    refuse(&mut m, "busy");
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::NotSent), "the card's: it went first");
    assert_eq!(edit_state(&m, &body), Some(State::Sending), "the hand-back's untouched");
    refuse(&mut m, "still busy");
    assert_eq!(edit_state(&m, &body), Some(State::NotSent), "then the hand-back's");
    assert!(m.lives[LiveId::FIRST].in_flight.is_empty());
    // The hand-back, then the card's answer, at the same instant.
    let mut m = one();
    let body = hand_back(&mut m, "p", json!({"steps.fix.state":"skipped"}), t0);
    answer_at(&mut m, "Refactor the parser", t0);
    refuse(&mut m, "busy");
    assert_eq!(edit_state(&m, &body), Some(State::NotSent), "the hand-back's: it went first, the clocks tied");
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::Sending), "the card's untouched");
    refuse(&mut m, "still busy");
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::NotSent));
    // The card's answer first, the hand-back after it with an older clock
    // (a send that waited: its clock isn't its place on the wire).
    let mut m = one();
    answer_at(&mut m, "Refactor the parser", t0 + Duration::from_millis(50));
    let body = hand_back(&mut m, "p", json!({"steps.fix.state":"skipped"}), t0);
    refuse(&mut m, "busy");
    assert_eq!(state(&m, LiveId::FIRST, S).map(|s| s.0), Some(State::NotSent), "the wire's oldest: the card's");
    assert_eq!(edit_state(&m, &body), Some(State::Sending));
}

/// Two hand-backs (two blocks' edits) at the same instant: the memo's
/// order is the wire's (each send's clock after the last), so the first
/// refusal is the first sent's. A refusal of an input the memo's oldest
/// sending entry isn't (it timed out to checking meanwhile) refuses
/// nothing: never another message, which may be on the wire.
#[test]
fn two_hand_backs_at_one_instant_are_refused_in_the_order_they_went() {
    let t0 = Instant::now();
    let mut m = one();
    let a = hand_back(&mut m, "p", json!({"steps.fix.state":"skipped"}), t0);
    let b = hand_back(&mut m, "q", json!({"steps.deploy.stop":true}), t0);
    refuse(&mut m, "busy");
    assert_eq!((edit_state(&m, &a), edit_state(&m, &b)), (Some(State::NotSent), Some(State::Sending)), "the first sent's");
    refuse(&mut m, "busy");
    assert_eq!(edit_state(&m, &b), Some(State::NotSent));
    // A timed out to checking, B sending: A's refusal is A's or nothing.
    let mut m = one();
    let a = hand_back(&mut m, "p", json!({"steps.fix.state":"skipped"}), t0);
    m.memos.edits.tick(t0 + cards_spec::memo::ECHO_WAIT + Duration::from_millis(1));
    assert_eq!(edit_state(&m, &a), Some(State::Checking));
    let b = hand_back(&mut m, "q", json!({"steps.deploy.stop":true}), t0 + cards_spec::memo::ECHO_WAIT + Duration::from_millis(2));
    refuse(&mut m, "busy");
    assert_eq!(edit_state(&m, &b), Some(State::Sending), "B went after A: A's refusal is never B's");
    assert_eq!(edit_state(&m, &a), Some(State::Unconfirmed), "A's view settles it: not confirmed, never not sent");
}
