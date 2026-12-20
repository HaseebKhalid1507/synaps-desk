//! G4's `attaching` (app-control DESIGN v4.1 §4.4), its store's half
//! (Shady #244's lifecycle): the attach a store asked for last is on its
//! way ([`Live::landing`]) from the moment it goes out until it lands or
//! fails, through every way an attach goes out (attach, resume, create)
//! and ends; a later one replaces it, and nothing of an earlier one, of
//! another store's, or of a connection's recovery clears or revives it.
//! The window's half (the gate's held-back attach, the agent's own, the
//! fallback's hand-off in one update) is `route_nav_tests`'.

use serde_json::json;
use synaps_client::protocol::{DaemonFrame, decode_frame};
use synaps_client::{AttachMode, Event};

use crate::live::{Live, LiveId};
use crate::model::{ConnState, Effect, Model};
use crate::named::ResumeRequest;

const L: LiveId = LiveId::FIRST;

fn attached(seq: u64, chat: &str, reconnect: bool) -> Event {
    let v = json!({"type": "attached", "client": 2, "meta": {"id": chat}, "conversation": {"api_messages": []}, "input_owner": 2});
    let Ok(DaemonFrame::Attached(a)) = decode_frame(&v.to_string()) else { panic!("an Attached") };
    Event::Attached { attach_seq: seq, attached: a, mode: AttachMode::Mirror, reconnect }
}

fn detached(seq: u64, reason: &str) -> Event {
    Event::Detached { attach_seq: seq, session_id: None, reason: reason.into() }
}

fn reattaching(seq: u64, chat: &str) -> Event {
    Event::Reattaching { attach_seq: seq, session_id: chat.into(), reason: "the connection dropped".into() }
}

fn req(label: &str) -> ResumeRequest {
    ResumeRequest { label: label.into(), target: format!("j-{label}"), cwd: None, by_name: false }
}

/// The user's attach of `chat` in store `l`, sent as `seq`.
fn attach(m: &mut Model, l: LiveId, seq: u64, chat: &str) {
    m.attaching(l, seq, None, false);
    m.asked_for(l, chat);
}

fn landing(m: &Model, l: LiveId) -> Option<u64> {
    m.lives[l].landing()
}

#[test]
fn an_attach_is_on_its_way_until_it_lands_or_fails() {
    let mut m = Model::new(ConnState::Connecting);
    assert_eq!(landing(&m, L), None, "nothing asked for");
    attach(&mut m, L, 1, "c");
    assert_eq!(landing(&m, L), Some(1));
    m.apply(attached(1, "c", false));
    assert_eq!(landing(&m, L), None, "landed");
    let _ = m.switch_out(L);
    attach(&mut m, L, 2, "d");
    assert_eq!(landing(&m, L), Some(2));
    m.apply(detached(2, "the session ended"));
    assert_eq!(landing(&m, L), None, "failed");
}

/// A resume and a create name no chat (a journal, a new one): on their
/// way all the same, by their seq.
#[test]
fn a_resume_and_a_create_are_on_their_way_with_no_chat_named() {
    let mut m = Model::new(ConnState::Connecting);
    m.resuming(L, req("r"), 3, false);
    assert_eq!((landing(&m, L), m.lives[L].wanted_session.as_deref()), (Some(3), None), "a resume");
    m.apply(attached(3, "r", false));
    assert_eq!(landing(&m, L), None, "the resume landed");
    m.resuming(L, req("q"), 4, false);
    assert_eq!(landing(&m, L), Some(4));
    m.apply(detached(4, "no such journal"));
    assert_eq!(landing(&m, L), None, "the resume failed");
    // `Client::create`'s seq: asked for by `want` alone.
    m.want(L, 5);
    assert_eq!((landing(&m, L), m.lives[L].wanted_session.as_deref()), (Some(5), None), "a create");
    m.apply(attached(5, "new", false));
    assert_eq!(landing(&m, L), None, "the create landed");
    m.want(L, 6);
    assert_eq!(landing(&m, L), Some(6));
    m.apply(detached(6, "the daemon refused it"));
    assert_eq!(landing(&m, L), None, "the create failed");
}

/// A later attach replaces an earlier one: the earlier one's late answers
/// clear nothing of the later's. A store switched away from, its
/// attachment released, has nothing on its way, whatever comes later.
#[test]
fn a_later_attach_replaces_an_earlier_one_and_its_late_answers_change_nothing() {
    let mut m = Model::new(ConnState::Connecting);
    attach(&mut m, L, 1, "c");
    attach(&mut m, L, 2, "d");
    assert_eq!(landing(&m, L), Some(2), "D's replaced C's");
    m.apply(attached(1, "c", false));
    assert_eq!(landing(&m, L), Some(2), "C's late landing: not D's");
    m.apply(detached(1, "replaced"));
    assert_eq!(landing(&m, L), Some(2), "C's late end: not D's");
    m.apply(attached(2, "d", false));
    assert_eq!(landing(&m, L), None, "D landed");
    attach(&mut m, L, 3, "e");
    let _ = m.switch_out(L);
    assert_eq!(landing(&m, L), None, "switched away from");
    assert_eq!(m.lives[L].release(), Some(3), "E's attachment released");
    assert_eq!(landing(&m, L), None, "released");
    m.apply(attached(3, "e", false));
    m.apply(detached(3, "released"));
    assert_eq!(landing(&m, L), None, "E's late answers: no store's");
}

/// Two stores: what ends one's attach leaves the other's on its way.
#[test]
fn one_stores_attach_ending_leaves_anothers_on_its_way() {
    let mut m = Model::new(ConnState::Connecting);
    let b = m.lives.add();
    attach(&mut m, L, 1, "c");
    attach(&mut m, b, 2, "d");
    assert_eq!((landing(&m, L), landing(&m, b)), (Some(1), Some(2)));
    m.apply(attached(1, "c", false));
    assert_eq!((landing(&m, L), landing(&m, b)), (None, Some(2)), "C's landing: L's alone");
    m.apply(detached(2, "the session ended"));
    assert_eq!((landing(&m, L), landing(&m, b)), (None, None), "D's failure: b's alone");
    let _ = m.switch_out(L);
    attach(&mut m, L, 3, "e");
    let _ = m.switch_out(b);
    attach(&mut m, b, 4, "f");
    m.apply(detached(4, "the session ended"));
    assert_eq!((landing(&m, L), landing(&m, b)), (Some(3), None), "F's failure: b's alone");
    m.apply(attached(3, "e", false));
    assert_eq!((landing(&m, L), landing(&m, b)), (None, None));
}

/// A connection's recovery (`Reattaching`, then the same seq attached
/// again, or ended: a daemon restarted) is no attach of the user's: it
/// brings nothing back on its way. A fresh attach asked for meanwhile is
/// on its way until its own answer; the recovered one's late answers
/// clear nothing of it.
#[test]
fn a_connections_recovery_brings_back_no_attach_on_its_way() {
    let mut m = Model::new(ConnState::Connecting);
    attach(&mut m, L, 1, "c");
    m.apply(attached(1, "c", false));
    m.apply(reattaching(1, "c"));
    assert!(m.lives[L].reattaching, "recovering");
    assert_eq!(landing(&m, L), None, "recovery: not on its way");
    m.apply(attached(1, "c", true));
    assert_eq!(landing(&m, L), None, "re-attached");
    // The daemon restarted without it: the recovered attachment ends.
    m.apply(reattaching(1, "c"));
    m.apply(detached(1, "the daemon restarted"));
    assert_eq!(landing(&m, L), None, "ended: nothing on its way");
    // A fresh attach during another recovery.
    let _ = m.switch_out(L);
    attach(&mut m, L, 2, "d");
    m.apply(attached(2, "d", false));
    m.apply(reattaching(2, "d"));
    let _ = m.switch_out(L);
    attach(&mut m, L, 3, "e");
    assert_eq!(landing(&m, L), Some(3), "the user's, asked for while D recovered");
    m.apply(attached(2, "d", true));
    m.apply(detached(2, "the daemon restarted"));
    assert_eq!(landing(&m, L), Some(3), "D's recovery's answers: not E's");
    m.apply(attached(3, "e", false));
    assert_eq!(landing(&m, L), None, "E landed");
}

/// A fallback: the user's attach of a named chat finds it gone, and the
/// store's answer is a resume of its journal. Here it is asked for; once
/// sent (the window sends it in the same update: `route_nav_tests`) it
/// is on its way under its own seq, until its own answer.
#[test]
fn a_fallback_resume_is_on_its_way_by_its_own_seq() {
    let mut m = Model::new(ConnState::Connecting);
    m.attaching(L, 1, Some(req("cee")), false);
    m.asked_for(L, "c");
    let fx = m.apply(detached(1, "unknown session"));
    let Some(Effect::Resume { req, open, .. }) = fx.into_iter().find(|e| matches!(e, Effect::Resume { .. })) else { panic!("a resume") };
    assert_eq!(landing(&m, L), None, "the attach failed");
    m.resuming(L, req, 2, open);
    assert_eq!(landing(&m, L), Some(2), "the resume, on its way");
    m.apply(attached(1, "c", false));
    assert_eq!(landing(&m, L), Some(2), "the failed attach's late word: not the resume's");
    m.apply(attached(2, "c", false));
    assert_eq!(landing(&m, L), None, "the resume landed");
}

/// `landing` reads the last asked for alone: an answered seq is none.
#[test]
fn landing_is_the_last_attach_asked_for_and_unanswered() {
    let mut l = Live::default();
    assert_eq!(l.landing(), None);
    (l.wanted, l.unanswered) = (Some(7), Some(7));
    assert_eq!(l.landing(), Some(7));
    l.unanswered = Some(6);
    assert_eq!(l.landing(), None, "another seq's, not the one wanted");
    l.unanswered = None;
    assert_eq!(l.landing(), None, "answered");
}
