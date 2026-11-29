//! The hand-back model's own tests (D8b, blocks.md §3.7, §1.8): what a
//! row says the board did, what reads as an edit, the memos' bounds (a
//! session leaving whole, the room a Discard makes). A refusal's routing
//! by the wire's order is `crate::deliver`'s (its tests).

use std::sync::Arc;
use std::time::Instant;

use cards_spec::block::Ref;
use cards_spec::block::message::{Edit, Trailer};
use cards_spec::board::{Board, Code, EditOutcome, EditResult, Pos, State};
use serde_json::{Value, json};
use synaps_client::Transcript;
use synaps_client::blocks::Drawn;

use super::*;

fn plan(id: &str) -> Value {
    json!([{"op":"put","id":id,"kind":"plan","title":"Plan","body":{"steps":[
        {"id":"fix","label":"Fix","state":"todo"},{"id":"deploy","label":"Deploy","state":"todo"}]}}])
}

/// The bound board of `rounds` (one call each), whole.
fn board(rounds: &[Value]) -> State {
    let mut m = vec![json!({"role": "user", "content": "go"})];
    for (k, ops) in rounds.iter().enumerate() {
        let id = format!("toolu_{k}");
        m.push(json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "cards_block", "input": {"ops": ops}}]}));
        m.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id,
            "content": synaps_client::synthetic::block_receipt(ops)}]}));
    }
    let (b, events) = Board::of_history(&m);
    b.bound(&events)
}

fn drawn(st: State) -> Drawn {
    Drawn { board: Some(Arc::new(st)), ..Default::default() }
}

fn edit(st: &State, id: &str, set: Value) -> Edit {
    let b = st.block(&Ref::parse(id).unwrap()).unwrap();
    Edit::new(b.id.clone(), b.rev, b.tag, &json!({"set": set})).unwrap()
}

fn line1(words: &str) -> Line1 {
    Line1 { title: Some("Plan".into()), back_to: None, pieces: vec![words.into()] }
}

/// §3.7's application layer, as a row says it: applied whole, or `N of
/// M` and why each other didn't (each reason once), the paths the agent
/// overwrote since; a rewritten, gone or full incarnation applies nothing;
/// one compacted away was delivered.
#[test]
fn a_rows_outcome_in_words() {
    let st = board(&[plan("p")]);
    let e = edit(&st, "p", json!({"steps.fix.state":"skipped","steps.deploy.state":"skipped","steps.deploy.stop":true}));
    let o = |result, codes: Vec<Code>| EditOutcome { at: Pos::event(9), id: e.id.clone(), result, codes };
    let words = |o: &EditOutcome, c| outcome_words(o, Some(&e), c);
    let k = keys(&e);
    assert_eq!(k.len(), 3);
    assert_eq!(words(&o(EditResult::Applied, vec![Code::Applied; 3]), false), "applied");
    assert_eq!(
        words(&o(EditResult::Applied, vec![Code::Applied, Code::Unchanged, Code::Applied]), false),
        "applied",
        "already so: applied"
    );
    let ran = o(EditResult::Applied, vec![Code::AlreadyRan, Code::AlreadyRan, Code::Applied]);
    let at: Vec<String> = k.iter().map(|k| format!("{k:?}")).collect();
    assert!(at[0].contains("steps.deploy.state") && at[1].contains("steps.deploy.stop"), "B2's key order: {at:?}");
    assert_eq!(words(&ran, false), "applied 1 of 3 · deploy already ran", "each reason once");
    let two = o(EditResult::Applied, vec![Code::AlreadyRan, Code::Applied, Code::NotThere]);
    assert_eq!(words(&two, false), "applied 1 of 3 · deploy already ran · fix is gone");
    assert_eq!(
        words(&o(EditResult::Applied, vec![Code::Overwritten, Code::Applied, Code::Applied]), false),
        "applied · 1 overwritten by the agent"
    );
    assert_eq!(words(&o(EditResult::Rewritten, vec![]), false), "not applied: the block was rewritten");
    assert_eq!(words(&o(EditResult::Gone, vec![]), false), "not applied: the block is gone");
    assert_eq!(words(&o(EditResult::Gone, vec![]), true), COMPACTED_AWAY);
    assert_eq!(words(&o(EditResult::Revisions, vec![]), false), "not applied: replace the block or use a new id");
}

/// A row reads as a hand-back only if all of its body is the grammar
/// (§3.3): notice lines may follow; a look-alike with anything else is
/// ordinary text.
#[test]
fn only_the_grammar_reads_as_an_edit() {
    let st = board(&[plan("p")]);
    let text =
        cards_spec::block::message::build(&edit(&st, "p", json!({"steps.fix.state":"skipped"})), &line1("skip fix").summary()).unwrap();
    assert!(is_edit(&text));
    assert!(is_edit(&format!("{text}\n[block q v1 dismissed]")), "a notice after");
    assert!(!is_edit(&format!("{text}\nand more")), "text after");
    assert!(!is_edit("[block p edited r1] Plan → skip fix"), "line 1 alone");
    assert!(!is_edit("skip fix"));
}

/// §1.8: a session's memo keeps 32 entries (B4's); the desk keeps memos
/// for 16 sessions: a 17th's hand-back is refused while each of the 16
/// has one out, and once one has none that can't go, that memo goes.
/// What they keep is charged, each entry at its ceiling.
#[test]
fn sixteen_sessions_of_hand_backs_and_a_seventeenth_waits() {
    let st = board(&[plan("p")]);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let e = edit(&st, "p", json!({"steps.fix.state":"skipped"}));
    for k in 0..SESSIONS_MAX {
        let s = format!("s{k}");
        h.may_hand_back(&s, &e, &line1("skip fix"), &t, Some(&d)).expect("room");
        h.hand_back(&s, &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).expect("sent");
    }
    assert_eq!(h.len(), SESSIONS_MAX);
    assert!(h.bytes() >= SESSIONS_MAX * ENTRY_MAX_BYTES, "charged: {}", h.bytes());
    assert_eq!(h.may_hand_back("s16", &e, &line1("skip fix"), &t, Some(&d)).err().as_deref(), Some(SESSIONS_FULL));
    assert_eq!(h.hand_back("s16", &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).err().as_deref(), Some(SESSIONS_FULL));
    // One edit in flight per incarnation, as B4 says.
    assert_eq!(h.may_hand_back("s0", &e, &line1("skip fix"), &t, Some(&d)).err().as_deref(), Some(SENDING));
    // s0's in the chat: its memo can go.
    h.on("s0", Heard::Echo { text: &h.latest("s0", &e.id, e.of).unwrap().text.clone(), driver: false }, now);
    h.on("s0", Heard::Delivered { text: &h.latest("s0", &e.id, e.of).unwrap().text.clone() }, now);
    assert_eq!(h.latest("s0", &e.id, e.of).map(|x| x.state), Some(cards_spec::memo::State::InChat));
    h.hand_back("s16", &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).expect("room made");
    assert_eq!(h.len(), SESSIONS_MAX);
    assert!(h.latest("s0", &e.id, e.of).is_none(), "the settled memo went");
}

/// Shady #115 finding 1 (§1.8): a session leaves whole. Delivered hand-backs
/// (taken in, their histories never settled) in more than 16 sessions,
/// one after another: each memo that goes to make room takes what it had
/// taken in with it, so both maps keep the same sessions, at most 16,
/// and what they keep stays under its bound after every one.
#[test]
fn a_session_leaving_takes_what_it_had_taken_in() {
    let st = board(&[plan("p")]);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let e = edit(&st, "p", json!({"steps.fix.state":"skipped"}));
    let bound = SESSIONS_MAX * (2 * bm::CAP * ENTRY_MAX_BYTES + 4096);
    for k in 0..3 * SESSIONS_MAX {
        let s = format!("s{k}");
        let text = h.hand_back(&s, &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
        h.on(&s, Heard::Echo { text: &text, driver: false }, now);
        h.on(&s, Heard::Delivered { text: &text }, now);
        assert_eq!(h.get(&s, &text).map(|x| x.state), Some(cards_spec::memo::State::InChat), "{s}: taken in");
        let (by, taken) = h.sessions();
        assert!(by.len() <= SESSIONS_MAX, "{s}: {} memos", by.len());
        assert!(taken.iter().all(|x| by.contains(x)), "{s}: what was taken in outlives its memo: {taken:?} vs {by:?}");
        assert!(h.bytes() <= bound, "{s}: {} bytes kept", h.bytes());
    }
}

/// §1.8 and §3.7: the caps the user can make room under. Sixteen
/// sessions each with a hand-back not sent: a 17th is refused; Discard on
/// one (its entry, by its body) makes room. A session's 32 not sent: its
/// 33rd is refused ([`bm::FULL`]) until one is discarded.
#[test]
fn a_full_desk_or_memo_makes_room_when_one_is_discarded() {
    let st = board(&[plan("p")]);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let e = edit(&st, "p", json!({"steps.fix.state":"skipped"}));
    let mut first = String::new();
    for k in 0..SESSIONS_MAX {
        let s = format!("s{k}");
        let text = h.hand_back(&s, &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
        assert!(h.refused(&s, &text, "busy", now), "{s}: refused, its own");
        if k == 0 {
            first = text;
        }
    }
    assert_eq!(h.may_hand_back("s16", &e, &line1("skip fix"), &t, Some(&d)).err().as_deref(), Some(SESSIONS_FULL));
    assert!(h.forget("s0", h.id_of("s0", &first).unwrap()), "Discard");
    h.may_hand_back("s16", &e, &line1("skip fix"), &t, Some(&d)).expect("room once one is discarded");
    // One session's memo, full of hand-backs not sent (each another
    // block's: none covers another; 32 blocks, the most a board has).
    let many: Vec<Value> = (0..bm::CAP).map(|k| plan(&format!("p{k}"))).collect();
    let st = board(&many);
    let d = drawn(st.clone());
    let mut h = HandBacks::default();
    let mut texts = Vec::new();
    for k in 0..bm::CAP {
        let e = edit(&st, &format!("p{k}"), json!({"steps.fix.label": format!("Fix {k}")}));
        let text = h.hand_back("s", &e, &line1(&format!("rename {k}")), &Trailer::default(), &t, Some(&d), now).expect("room");
        assert!(h.refused("s", &text, "busy", now));
        texts.push(text);
    }
    let more = edit(&st, "p0", json!({"steps.deploy.label": "Deploy more"}));
    assert_eq!(h.may_hand_back("s", &more, &line1("rename more"), &t, Some(&d)).err().as_deref(), Some(bm::FULL));
    assert!(h.forget("s", h.id_of("s", &texts[3]).unwrap()));
    h.may_hand_back("s", &more, &line1("rename more"), &t, Some(&d)).expect("room once one is discarded");
}

/// Shady #115 finding 9: a refusal names one input, this desk's text, and
/// refuses that entry only if it is its memo's oldest sending (the memo
/// answers a `Refused` with its oldest): else nothing, never another
/// entry, which may be on the wire.
#[test]
fn a_refusal_of_an_entry_that_isnt_the_oldest_sending_refuses_nothing() {
    use cards_spec::memo::State as M;
    let st = board(&[plan("p"), plan("q")]);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let (ea, eb) = (edit(&st, "p", json!({"steps.fix.state":"skipped"})), edit(&st, "q", json!({"steps.deploy.stop":true})));
    let a = h.hand_back("s", &ea, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).unwrap();
    let b = h.hand_back("s", &eb, &line1("stop"), &Trailer::default(), &t, Some(&d), now).unwrap();
    let states = |h: &HandBacks| (h.get("s", &a).map(|e| e.state), h.get("s", &b).map(|e| e.state));
    assert!(!h.refused("s", &b, "busy", now), "B isn't the oldest sending: nothing");
    assert_eq!(states(&h), (Some(M::Sending), Some(M::Sending)));
    assert!(h.refused("s", &a, "busy", now), "A is");
    assert_eq!(states(&h), (Some(M::NotSent), Some(M::Sending)));
    assert!(!h.refused("s", &a, "busy", now), "not sending now: nothing");
}

/// D8a's follow (Shady #114 P2-4) meets D8b: a session that followed to a
/// new id takes its hand-backs' memo along, as an attach finds it (what
/// was sending is checked on the new view); a memo the new id keeps
/// already stays, and the one that came stays where it was.
#[test]
fn a_followed_session_takes_its_hand_backs_along() {
    use cards_spec::memo::State as M;
    let st = board(&[plan("p")]);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let e = edit(&st, "p", json!({"steps.fix.state":"skipped"}));
    let a = h.hand_back("s", &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).unwrap();
    h.follow("s", "s2", now);
    assert!(h.get("s", &a).is_none(), "gone from the old id");
    assert_eq!(h.get("s2", &a).map(|x| x.state), Some(M::Checking), "the new id's, checked on its view");
    let (by, taken) = h.sessions();
    assert!(taken.iter().all(|x| by.contains(x)));
    // The new id has a memo of its own (Shady #115 R2-2): the one that
    // comes goes beside it, not merged, none lost and none added; the
    // incarnation's one flight holds across both.
    let b = h
        .hand_back("s3", &edit(&st, "p", json!({"steps.deploy.stop":true})), &line1("stop"), &Trailer::default(), &t, Some(&d), now)
        .unwrap();
    let memos = h.len();
    h.follow("s3", "s2", now);
    assert!(h.get("s3", &b).is_none(), "nothing left under the old id");
    assert_eq!(h.get("s2", &b).map(|x| x.state), Some(M::Checking), "the new id's, checked on its view");
    assert_eq!(h.get("s2", &a).map(|x| x.state), Some(M::Checking), "its own as it was");
    assert_eq!((h.len(), h.entries("s2").len()), (memos, 2), "two memos, both there");
    let tag = st.block(&Ref::parse("p").unwrap()).unwrap().tag;
    assert!(h.in_flight("s2", &Ref::parse("p").unwrap(), tag).is_some());
    let third = edit(&st, "p", json!({"steps.fix.label":"Fix it"}));
    assert_eq!(h.may_hand_back("s2", &third, &line1("rename fix"), &t, Some(&d)), Err(SENDING.into()), "one flight an incarnation");
    let (by, taken) = h.sessions();
    assert!(taken.iter().all(|x| by.contains(x)) && !by.contains(&"s3"));
}

// ── Shady #115 round 3: a session's memos act as one ─────────────────

/// What the memos' list gives, whichever shape it comes in (a list of
/// entries with their ids; before round 3, an iterator of entries): round
/// 3's tests run on the code before it too.
fn each<I: IntoIterator>(i: I) -> I::IntoIter {
    i.into_iter()
}

fn count<I: IntoIterator>(i: I) -> usize {
    each(i).count()
}

/// `{path: value}`, a `set`.
fn set(path: &str, value: Value) -> Value {
    let mut m = serde_json::Map::new();
    m.insert(path.into(), value);
    Value::Object(m)
}

/// Shady #115 R3-2 (P2): `t` keeps a rename of p's `fix` not sent, and
/// `s` another, with a disjoint rename of `deploy` and a skip of `fix`, all
/// not sent; `t` keeps that same skip too. `s` follows to `t`. A third
/// rename of `fix` covers both renames, in both memos (retired here), and
/// the deploy rename stays; the skip again replaces both of its entries.
#[test]
fn a_covering_hand_back_retires_in_every_memo_of_its_session() {
    use cards_spec::memo::State as M;
    let st = board(&[plan("p")]);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let out = |h: &mut HandBacks, s: &str, path: &str, v: Value, words: &str| {
        let x = h.hand_back(s, &edit(&st, "p", set(path, v)), &line1(words), &Trailer::default(), &t, Some(&d), now).expect("room");
        assert!(h.refused(s, &x, "busy", now), "{words}: refused");
        x
    };
    let a = out(&mut h, "t", "steps.fix.label", json!("Fix A"), "rename fix");
    let skip_t = out(&mut h, "t", "steps.fix.state", json!("skipped"), "skip fix");
    let b = out(&mut h, "s", "steps.fix.label", json!("Fix B"), "rename fix");
    let c = out(&mut h, "s", "steps.deploy.label", json!("Ship"), "rename deploy");
    let skip_s = out(&mut h, "s", "steps.fix.state", json!("skipped"), "skip fix");
    assert_eq!(skip_t, skip_s, "the same edit in both memos");
    h.follow("s", "t", now);
    let fix_c = edit(&st, "p", json!({"steps.fix.label": "Fix C"}));
    let x = h.hand_back("t", &fix_c, &line1("rename fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
    let of = |h: &HandBacks, x: &str| h.get("t", x).map(|e| (e.state, e.retired));
    assert_eq!(of(&h, &a), Some((M::NotSent, Some(bm::Retired::Here))), "t's own rename: covered");
    assert_eq!(of(&h, &b), Some((M::NotSent, Some(bm::Retired::Here))), "the one that came: covered too");
    assert_eq!(of(&h, &c), Some((M::NotSent, None)), "disjoint: as it was");
    // The rename refused (one flight an incarnation), then the skip
    // handed back again.
    assert!(h.refused("t", &x, "busy", now));
    let n = count(h.entries("t"));
    let skip = edit(&st, "p", json!({"steps.fix.state":"skipped"}));
    let again = h.hand_back("t", &skip, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
    assert_eq!(again, skip_t);
    assert_eq!(h.get("t", &again).map(|e| e.state), Some(M::Sending));
    assert_eq!(count(h.entries("t")), n - 1, "the same edit replaced its entry in both memos: one left of its text");
}

/// Shady #115 R3-3 (P2): two sessions with 32 hand-backs not sent each
/// (renames of 32 plans' `fix`, and of their `deploy`), none covering
/// another. One follows to the other: all 64 are kept, as they were, and
/// the session takes no new hand-back, neither a disjoint one nor one
/// that covers one of them (63 would still have to stay).
#[test]
fn two_full_memos_followed_keep_all_their_work_and_grow_no_more() {
    use cards_spec::memo::State as M;
    let many: Vec<Value> = (0..bm::CAP).map(|k| plan(&format!("p{k}"))).collect();
    let st = board(&many);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let mut texts = Vec::new();
    for (s, step) in [("t", "fix"), ("s", "deploy")] {
        for k in 0..bm::CAP {
            let e = edit(&st, &format!("p{k}"), set(&format!("steps.{step}.label"), json!(format!("{step} {k}"))));
            let x = h.hand_back(s, &e, &line1(&format!("rename {step}")), &Trailer::default(), &t, Some(&d), now).expect("room");
            assert!(h.refused(s, &x, "busy", now));
            texts.push(x);
        }
    }
    h.follow("s", "t", now);
    assert_eq!(count(h.entries("t")), 2 * bm::CAP, "all kept");
    assert!(texts.iter().all(|x| h.get("t", x).map(|e| (e.state, e.retired)) == Some((M::NotSent, None))), "as they were");
    let disjoint = edit(&st, "p0", json!({"steps.fix.state":"skipped"}));
    assert_eq!(h.may_hand_back("t", &disjoint, &line1("skip fix"), &t, Some(&d)).err().as_deref(), Some(bm::FULL));
    let covering = edit(&st, "p0", json!({"steps.deploy.label":"Ship it"}));
    assert_eq!(h.may_hand_back("t", &covering, &line1("rename deploy"), &t, Some(&d)).err().as_deref(), Some(bm::FULL), "63 would stay");
    assert!(h.hand_back("t", &covering, &line1("rename deploy"), &Trailer::default(), &t, Some(&d), now).is_err());
    assert_eq!(count(h.entries("t")), 2 * bm::CAP, "no growth");
    assert!(texts.iter().all(|x| h.get("t", x).map(|e| (e.state, e.retired)) == Some((M::NotSent, None))), "and none lost");
}

/// Shady #115 R3-3: `t` keeps 32 hand-backs in the chat, `s` one on the
/// wire; `s` follows to `t`. The session keeps 32: its oldest settled one
/// goes, never the flight. A new hand-back keeps it at 32: the next
/// oldest settled one makes its room.
#[test]
fn settled_entries_past_the_cap_go_at_a_follow_never_a_flight() {
    use cards_spec::memo::{Event as Ev, State as M};
    let many: Vec<Value> = (0..bm::CAP).map(|k| plan(&format!("p{k}"))).collect();
    let st = board(&many);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let mut done = Vec::new();
    for k in 0..bm::CAP {
        let e = edit(&st, &format!("p{k}"), json!({"steps.fix.label":"Fixed"}));
        let x = h.hand_back("t", &e, &line1("rename fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
        h.on("t", Ev::Echo { text: &x, driver: false }, now);
        h.on("t", Ev::Delivered { text: &x }, now);
        assert_eq!(h.get("t", &x).map(|e| e.state), Some(M::InChat));
        done.push(x);
    }
    let e = edit(&st, "p0", json!({"steps.deploy.label":"Ship"}));
    let flight = h.hand_back("s", &e, &line1("rename deploy"), &Trailer::default(), &t, Some(&d), now).expect("room");
    h.follow("s", "t", now);
    assert_eq!(count(h.entries("t")), bm::CAP, "the session's 32");
    assert!(h.get("t", &flight).is_some_and(bm::Entry::in_flight), "the flight kept");
    assert!(h.get("t", &done[0]).is_none(), "the oldest settled one went");
    assert!(done[1..].iter().all(|x| h.get("t", x).is_some()));
    let e = edit(&st, "p1", json!({"steps.deploy.label":"Ship"}));
    h.hand_back("t", &e, &line1("rename deploy"), &Trailer::default(), &t, Some(&d), now).expect("room: a settled one goes");
    assert_eq!(count(h.entries("t")), bm::CAP, "kept at 32");
    assert!(h.get("t", &done[1]).is_none(), "the next oldest settled one made the room");
    assert!(h.get("t", &flight).is_some_and(bm::Entry::in_flight), "never the flight");
}

/// Shady #115 R4-2 (P2): `t` keeps 32 hand-backs not sent, `s` 32 out;
/// `s` follows to `t` (64 kept: all recoverable; `s`'s check). With no
/// new hand-back and no other follow, the engine takes `s`'s in, one by
/// one: each goes as it settles, the session keeping max(32, what is
/// recoverable), never one of `t`'s, the bytes kept falling with them.
#[test]
fn a_session_past_its_cap_gives_back_each_entry_the_engine_takes_in() {
    use cards_spec::memo::{Event as Ev, State as M};
    let many: Vec<Value> = (0..bm::CAP).map(|k| plan(&format!("p{k}"))).collect();
    let st = board(&many);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let mut texts = Vec::new();
    for (s, step) in [("t", "fix"), ("s", "deploy")] {
        for k in 0..bm::CAP {
            let e = edit(&st, &format!("p{k}"), set(&format!("steps.{step}.label"), json!(format!("{step} {k}"))));
            let x = h.hand_back(s, &e, &line1(&format!("rename {step}")), &Trailer::default(), &t, Some(&d), now).expect("room");
            if s == "t" {
                assert!(h.refused(s, &x, "busy", now));
            }
            texts.push(x);
        }
    }
    h.follow("s", "t", now);
    assert_eq!(count(h.entries("t")), 2 * bm::CAP, "all kept");
    let mut bytes = h.bytes();
    for (k, x) in texts[bm::CAP..].iter().enumerate() {
        assert_eq!(h.get("t", x).map(|e| e.state), Some(M::Checking), "{k}: checking since the follow");
        h.on("t", Ev::Delivered { text: x }, now);
        let left = 2 * bm::CAP - 1 - k;
        assert_eq!(count(h.entries("t")), left.max(bm::CAP), "{k}: max(32, {left} recoverable)");
        assert!(h.get("t", x).is_none(), "{k}: the one in the chat went");
        assert!(h.bytes() < bytes, "{k}: its bytes with it");
        bytes = h.bytes();
    }
    assert!(texts[..bm::CAP].iter().all(|x| h.get("t", x).map(|e| (e.state, e.retired)) == Some((M::NotSent, None))), "t's as they were");
}

/// Shady #115 R4-1/R4-2: an entry a sent draft owns ([`HandBacks::pin`])
/// never goes for room while the draft draws. `t` keeps 32 not sent and
/// one in the chat, pinned (33): it stays; unpinned, it goes (32). Then
/// sixteen sessions, each with one hand-back, `s0`'s in the chat and
/// pinned: its memo is no spare, so a 17th session is refused until the
/// desk no longer names it.
#[test]
fn an_entry_a_sent_draft_owns_stays_until_the_draft_goes() {
    use cards_spec::memo::{Event as Ev, State as M};
    let many: Vec<Value> = (0..bm::CAP).map(|k| plan(&format!("p{k}"))).collect();
    let st = board(&many);
    let d = drawn(st.clone());
    let t = Transcript::new();
    let mut h = HandBacks::default();
    let now = Instant::now();
    let e = edit(&st, "p0", json!({"steps.deploy.label":"Ship"}));
    let x = h.hand_back("s", &e, &line1("rename deploy"), &Trailer::default(), &t, Some(&d), now).expect("room");
    let ours = h.id_of("s", &x).unwrap();
    h.pin(ours);
    for k in 0..bm::CAP {
        let e = edit(&st, &format!("p{k}"), json!({"steps.fix.label":"Fixed"}));
        let y = h.hand_back("t", &e, &line1("rename fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
        assert!(h.refused("t", &y, "busy", now));
    }
    h.follow("s", "t", now);
    h.on("t", Ev::Delivered { text: &x }, now);
    assert_eq!(h.entry("t", ours).map(|e| e.state), Some(M::InChat), "ours in the chat: the one settled");
    assert_eq!(count(h.entries("t")), bm::CAP + 1, "pinned: it stays");
    h.pinned(vec![ours]);
    assert_eq!(count(h.entries("t")), bm::CAP + 1, "named again: it stays");
    h.pinned(Vec::new());
    assert_eq!(count(h.entries("t")), bm::CAP, "its draft went: it goes");
    assert!(h.entry("t", ours).is_none());

    let st = board(&[plan("p")]);
    let d = drawn(st.clone());
    let mut h = HandBacks::default();
    let e = edit(&st, "p", json!({"steps.fix.state":"skipped"}));
    let mut first = None;
    for k in 0..SESSIONS_MAX {
        let s = format!("s{k}");
        let x = h.hand_back(&s, &e, &line1("skip fix"), &Trailer::default(), &t, Some(&d), now).expect("room");
        if k == 0 {
            h.on(&s, Ev::Echo { text: &x, driver: false }, now);
            h.on(&s, Ev::Delivered { text: &x }, now);
            first = h.id_of(&s, &x);
        }
    }
    h.pin(first.unwrap());
    let l1 = line1("skip fix");
    assert_eq!(h.may_hand_back("s16", &e, &l1, &t, Some(&d)).err().as_deref(), Some(SESSIONS_FULL), "s0's memo is no spare");
    h.pinned(Vec::new());
    assert!(h.may_hand_back("s16", &e, &l1, &t, Some(&d)).is_ok(), "unpinned: it is");
}

/// What a hand-back that needs B4 to evict, in a memo whose settled
/// entries a sent draft owns, says; and the same edit as one a sent draft
/// owns.
const DRAWN_FULL: &str = "32 edits kept · waiting for the board to read what's in the chat";
const DRAWN_SAME: &str = "this edit is in the chat · waiting for the board to read it";

/// 32 plans `p0`…`p31` (`fix`, `deploy`): their board, drawn.
fn plans_32() -> (State, Drawn) {
    let many: Vec<Value> = (0..bm::CAP).map(|k| plan(&format!("p{k}"))).collect();
    let st = board(&many);
    let d = drawn(st.clone());
    (st, d)
}

fn skip_fix(st: &State, k: usize) -> Edit {
    edit(st, &format!("p{k}"), json!({"steps.fix.state":"skipped"}))
}

fn rename_deploy(st: &State, k: usize, label: &str) -> Edit {
    edit(st, &format!("p{k}"), json!({"steps.deploy.label": label}))
}

/// A hand-back of `e` on `session`.
fn send(h: &mut HandBacks, session: &str, e: &Edit, d: &Drawn) -> Result<String, String> {
    h.hand_back(session, e, &line1("edit"), &Trailer::default(), &Transcript::new(), Some(d), Instant::now())
}

/// Whether `e` may be handed back on `session`, or why not.
fn may(h: &HandBacks, session: &str, e: &Edit, d: &Drawn) -> Result<(), String> {
    h.may_hand_back(session, e, &line1("edit"), &Transcript::new(), Some(d))
}

/// `session`'s hand-back `x` refused: not sent.
fn refuse(h: &mut HandBacks, session: &str, x: &str) {
    assert!(h.refused(session, x, "busy", Instant::now()), "refused");
}

/// `session`'s hand-back `x` echoed and taken in: in the chat. Its id.
fn in_chat(h: &mut HandBacks, session: &str, x: &str) -> EntryId {
    use cards_spec::memo::Event as Ev;
    h.on(session, Ev::Echo { text: x, driver: false }, Instant::now());
    h.on(session, Ev::Delivered { text: x }, Instant::now());
    let id = h.id_of(session, x).expect("kept");
    assert_eq!(h.entry(session, id).map(|e| e.state), Some(cards_spec::memo::State::InChat));
    id
}

/// Shady #115 R5-1 (P2): B4's own eviction, in a memo at its cap, never
/// takes an entry a sent draft owns ([`HandBacks::pin`]). `s` keeps X in
/// the chat, pinned, then 31 not sent: one memo, full. A disjoint
/// hand-back would have B4 evict X, its only settled entry: refused, by
/// its admission and as it is staged, and nothing changes. Unpinned, it
/// goes, B4 evicting X. Then X, pinned, is the oldest of three in the
/// chat (X2, pinned too, then Y): the hand-back goes, Y in X's place, not
/// X2. Then X, pinned, is
/// the oldest retired, Y in the chat and R retired after it: R goes,
/// retired ones first, as B4's own order.
#[test]
fn a_full_memos_own_eviction_spares_what_a_sent_draft_owns() {
    let (st, d) = plans_32();
    let disjoint = rename_deploy(&st, 0, "Ship 0");
    let mut h = HandBacks::default();
    let x = send(&mut h, "s", &rename_deploy(&st, 31, "Ship"), &d).expect("room");
    let ours = in_chat(&mut h, "s", &x);
    h.pin(ours);
    for k in 0..bm::CAP - 1 {
        let y = send(&mut h, "s", &skip_fix(&st, k), &d).expect("room");
        refuse(&mut h, "s", &y);
    }
    let before: Vec<(EntryId, bm::Entry)> = h.entries("s").into_iter().map(|(i, e)| (i, e.clone())).collect();
    assert_eq!(before.len(), bm::CAP);
    assert_eq!(may(&h, "s", &disjoint, &d).err().as_deref(), Some(DRAWN_FULL), "B4 would evict X: refused");
    assert_eq!(send(&mut h, "s", &disjoint, &d).err().as_deref(), Some(DRAWN_FULL), "staged too");
    let after: Vec<(EntryId, bm::Entry)> = h.entries("s").into_iter().map(|(i, e)| (i, e.clone())).collect();
    assert_eq!(after, before, "nothing changed: X stays");
    h.pinned(Vec::new());
    assert!(send(&mut h, "s", &disjoint, &d).is_ok(), "unpinned: it goes");
    assert!(h.entry("s", ours).is_none(), "B4 evicts X");
    assert_eq!(count(h.entries("s")), bm::CAP);

    // X, pinned, then X2, pinned too, then 29 not sent, then Y in the chat.
    let mut h = HandBacks::default();
    let x = send(&mut h, "s", &rename_deploy(&st, 31, "Ship"), &d).expect("room");
    let ours = in_chat(&mut h, "s", &x);
    h.pin(ours);
    let x2 = send(&mut h, "s", &rename_deploy(&st, 29, "Ship 29"), &d).expect("room");
    let ours2 = in_chat(&mut h, "s", &x2);
    h.pin(ours2);
    for k in 0..bm::CAP - 3 {
        let y = send(&mut h, "s", &skip_fix(&st, k), &d).expect("room");
        refuse(&mut h, "s", &y);
    }
    let y = send(&mut h, "s", &rename_deploy(&st, 30, "Ship 30"), &d).expect("room");
    let theirs = in_chat(&mut h, "s", &y);
    assert_eq!(count(h.entries("s")), bm::CAP);
    assert!(may(&h, "s", &disjoint, &d).is_ok(), "Y can go");
    assert!(send(&mut h, "s", &disjoint, &d).is_ok(), "it goes");
    assert!(h.entry("s", ours).is_some(), "X stays");
    assert!(h.entry("s", ours2).is_some(), "X2 stays: pinned too");
    assert!(h.entry("s", theirs).is_none(), "Y in its place");
    assert_eq!(count(h.entries("s")), bm::CAP);

    // X, pinned and retired (a later edit covers it, not sent); Y in the
    // chat; R not sent, retired (a later edit covers it, not sent); 27 not
    // sent.
    let mut h = HandBacks::default();
    let x = send(&mut h, "s", &rename_deploy(&st, 31, "Ship"), &d).expect("room");
    let ours = in_chat(&mut h, "s", &x);
    h.pin(ours);
    let c = send(&mut h, "s", &rename_deploy(&st, 31, "Ship again"), &d).expect("room");
    refuse(&mut h, "s", &c);
    assert!(h.entry("s", ours).is_some_and(|e| e.retired.is_some()), "X retired");
    let y = send(&mut h, "s", &rename_deploy(&st, 30, "Ship 30"), &d).expect("room");
    let theirs = in_chat(&mut h, "s", &y);
    let r = send(&mut h, "s", &skip_fix(&st, 29), &d).expect("room");
    refuse(&mut h, "s", &r);
    let rid = h.id_of("s", &r).unwrap();
    let r2 = send(&mut h, "s", &edit(&st, "p29", json!({"steps.fix.state":"todo"})), &d).expect("room");
    refuse(&mut h, "s", &r2);
    assert!(h.entry("s", rid).is_some_and(|e| e.retired.is_some()), "R retired");
    for k in 0..bm::CAP - 5 {
        let z = send(&mut h, "s", &skip_fix(&st, k), &d).expect("room");
        refuse(&mut h, "s", &z);
    }
    assert_eq!(count(h.entries("s")), bm::CAP);
    assert!(send(&mut h, "s", &disjoint, &d).is_ok(), "it goes");
    assert!(h.entry("s", ours).is_some(), "X stays");
    assert!(h.entry("s", rid).is_none(), "R, retired, in its place");
    assert!(h.entry("s", theirs).is_some(), "not Y, in the chat");
    assert_eq!(count(h.entries("s")), bm::CAP);
}

/// Shady #115 R5-1 (P2), through another memo: `s` keeps X in the chat,
/// pinned, then 31 not sent (one memo, full); `t` keeps p20's skip, not
/// sent. `s` follows to `t`: X's memo is `t`'s second (33 kept). p20's
/// skip again goes into `t`'s own memo (it keeps p20's), and B4's reading
/// of it in X's memo would evict X: refused, by its admission and as it
/// is staged, and nothing changes. Unpinned, it goes, X evicted from its
/// memo, the session at 32. Then where something else can go: `t` keeps
/// X in the chat, pinned, and retired (a later edit covers it, not sent),
/// 29 not sent, and C, p20's skip, not sent (one memo, full); `s` a rename
/// of p20's `deploy`, not sent. `s` follows to `t`. p20's skip and rename
/// of `fix` goes into the memo `s` brought (the newest that keeps p20's);
/// in `t`'s own it covers C (retired), and B4 would evict X, the oldest
/// retired: C goes in its place, and X stays.
#[test]
fn a_full_memo_a_hand_back_covers_spares_what_a_sent_draft_owns() {
    let (st, d) = plans_32();
    let mut h = HandBacks::default();
    let x = send(&mut h, "s", &rename_deploy(&st, 31, "Ship"), &d).expect("room");
    let ours = in_chat(&mut h, "s", &x);
    h.pin(ours);
    for k in 0..16 {
        let y = send(&mut h, "s", &skip_fix(&st, k), &d).expect("room");
        refuse(&mut h, "s", &y);
    }
    for k in 0..15 {
        let y = send(&mut h, "s", &rename_deploy(&st, k, "Ship k"), &d).expect("room");
        refuse(&mut h, "s", &y);
    }
    let z = skip_fix(&st, 20);
    let y = send(&mut h, "t", &z, &d).expect("room");
    refuse(&mut h, "t", &y);
    h.follow("s", "t", Instant::now());
    let before: Vec<(EntryId, bm::Entry)> = h.entries("t").into_iter().map(|(i, e)| (i, e.clone())).collect();
    assert_eq!(before.len(), bm::CAP + 1, "33 kept");
    assert_eq!(h.of("t").len(), 2, "two memos");
    assert_eq!(may(&h, "t", &z, &d).err().as_deref(), Some(DRAWN_FULL), "B4 would evict X in its memo: refused");
    assert_eq!(send(&mut h, "t", &z, &d).err().as_deref(), Some(DRAWN_FULL), "staged too");
    let after: Vec<(EntryId, bm::Entry)> = h.entries("t").into_iter().map(|(i, e)| (i, e.clone())).collect();
    assert_eq!(after, before, "nothing changed: X stays");
    h.pinned(Vec::new());
    assert!(send(&mut h, "t", &z, &d).is_ok(), "unpinned: it goes");
    assert!(h.entry("t", ours).is_none(), "X evicted from its memo");
    assert_eq!(count(h.entries("t")), bm::CAP);

    let mut h = HandBacks::default();
    let x = send(&mut h, "t", &rename_deploy(&st, 31, "Ship"), &d).expect("room");
    let ours = in_chat(&mut h, "t", &x);
    h.pin(ours);
    let again = send(&mut h, "t", &rename_deploy(&st, 31, "Ship again"), &d).expect("room");
    refuse(&mut h, "t", &again);
    assert!(h.entry("t", ours).is_some_and(|e| e.retired.is_some()), "X retired");
    for k in 0..bm::CAP - 3 {
        let y = send(&mut h, "t", &rename_deploy(&st, k, "Ship k"), &d).expect("room");
        refuse(&mut h, "t", &y);
    }
    let c = send(&mut h, "t", &skip_fix(&st, 20), &d).expect("room");
    refuse(&mut h, "t", &c);
    let cid = h.id_of("t", &c).unwrap();
    let y = send(&mut h, "s", &rename_deploy(&st, 20, "Other"), &d).expect("room");
    refuse(&mut h, "s", &y);
    h.follow("s", "t", Instant::now());
    assert_eq!(h.of("t").len(), 2, "two memos");
    assert_eq!(count(h.entries("t")), bm::CAP + 1, "33 kept");
    let z = edit(&st, "p20", json!({"steps.fix.state":"skipped","steps.fix.label":"Fixed"}));
    assert!(may(&h, "t", &z, &d).is_ok(), "C can go");
    assert!(send(&mut h, "t", &z, &d).is_ok(), "it goes");
    assert!(h.entry("t", ours).is_some_and(|e| e.retired.is_some()), "X stays");
    assert!(h.entry("t", cid).is_none(), "C, covered, in its place");
    assert!(h.id_of("t", &again).is_some(), "nothing else of t's went");
    assert_eq!(count(h.entries("t")), bm::CAP + 1, "33: X pinned, the rest recoverable");
}

/// Shady #115 R5-1, the same edit again (B4 replaces its entry): `s` keeps
/// X in the chat, pinned. X's edit again is refused, by its admission and
/// as it is staged, and X stays; unpinned, it goes, X's entry replaced.
/// Then through another memo: `t` keeps X, pinned, and `s` a skip of
/// p5's `fix`, not sent; `s` follows to `t`. X's edit goes into the memo
/// `s` brought (the newest that keeps p5's), and B4's reading of it in
/// `t`'s own would replace X: refused, and X stays.
#[test]
fn the_same_edit_as_a_sent_drafts_entry_waits_for_its_draft() {
    let (st, d) = plans_32();
    let e = rename_deploy(&st, 5, "Ship");
    let mut h = HandBacks::default();
    let x = send(&mut h, "s", &e, &d).expect("room");
    let ours = in_chat(&mut h, "s", &x);
    h.pin(ours);
    assert_eq!(may(&h, "s", &e, &d).err().as_deref(), Some(DRAWN_SAME), "it would replace X: refused");
    assert_eq!(send(&mut h, "s", &e, &d).err().as_deref(), Some(DRAWN_SAME), "staged too");
    assert_eq!(h.entry("s", ours).map(|e| e.state), Some(cards_spec::memo::State::InChat), "X stays");
    h.pinned(Vec::new());
    assert_eq!(send(&mut h, "s", &e, &d).as_deref(), Ok(x.as_str()), "unpinned: it goes");
    assert!(h.entry("s", ours).is_none(), "X's entry replaced");

    let mut h = HandBacks::default();
    let x = send(&mut h, "t", &e, &d).expect("room");
    let ours = in_chat(&mut h, "t", &x);
    h.pin(ours);
    let y = send(&mut h, "s", &skip_fix(&st, 5), &d).expect("room");
    refuse(&mut h, "s", &y);
    h.follow("s", "t", Instant::now());
    assert_eq!(h.of("t").len(), 2, "two memos");
    assert_eq!(may(&h, "t", &e, &d).err().as_deref(), Some(DRAWN_SAME), "it would replace X in t's own: refused");
    assert_eq!(send(&mut h, "t", &e, &d).err().as_deref(), Some(DRAWN_SAME), "staged too");
    assert_eq!(h.entry("t", ours).map(|e| e.state), Some(cards_spec::memo::State::InChat), "X stays");
}
