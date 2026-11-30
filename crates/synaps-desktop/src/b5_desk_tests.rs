//! The eval's desk (`b5-desk/1`, synaps-cards `eval/b5/desk.py`) against
//! B2's fold: every request's history is folded by `cards_spec::board`,
//! and what the desk sends is read back by it. The protocol's round trip
//! for every op, its refusals (another version, an op before `hello`, an
//! unknown op, a line that isn't a request), the harness's seam
//! (`eval/tests/test_harness.py`'s `Seam`: notices ride as D6b sends them,
//! once each, never on a card answer or an empty body), a lost message's
//! notices riding again, one in flight, one delivered, a later notice's
//! feedback, and D8's hand-backs, read as edits and applied by the fold:
//! B5a's three frozen ones (`fixtures/b5/handbacks.json`), each with its
//! `say` leading line 1's summary, whole, and the say's policy (module
//! docs, "The say"): at its longest it survives line 1's cut, and one line
//! 1 can't carry whole and as typed is refused.

use std::path::PathBuf;

use cards_spec::block::message::{self, NoticeLine};
use cards_spec::block::{BLOCK_ID_MAX, BlockId, HUNKS_MAX, Ref, TITLE_MAX};
use cards_spec::board::{Board, State};
use serde_json::{Value, json};
use synaps_client::blocks::Body;

use super::*;

const J: &str = "20261130-010203-b5de";

fn dir(name: &str) -> PathBuf {
    crate::desires::tests::dir(&format!("b5desk-{name}"))
}

/// A desk on a folder of its own, greeted.
fn desk(name: &str) -> Adapter {
    let mut a = Adapter::open(&dir(name));
    assert_eq!(a.line(&json!({"op": "hello", "protocol": PROTOCOL}).to_string())["ok"], true);
    a
}

fn ask(a: &mut Adapter, req: Value) -> Value {
    a.line(&req.to_string())
}

/// `history`, one assistant message of one block call after it, its
/// receipt binding it.
fn call(history: &[Value], ops: Value) -> Vec<Value> {
    let mut h = history.to_vec();
    let id = format!("toolu_{:03}", h.len());
    h.push(json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "cards_block", "input": {"ops": ops}}]}));
    h.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id,
        "content": synaps_client::synthetic::block_receipt(&ops)}]}));
    h
}

/// A conversation that starts with `first`, then `ops`' blocks.
fn history(first: &str, ops: Value) -> Vec<Value> {
    call(&[json!({"role": "user", "content": first})], ops)
}

fn user(history: &[Value], text: &str) -> Vec<Value> {
    let mut h = history.to_vec();
    h.push(json!({"role": "user", "content": text}));
    h
}

fn said(history: &[Value], text: &str) -> Vec<Value> {
    let mut h = history.to_vec();
    h.push(json!({"role": "assistant", "content": [{"type": "text", "text": text}]}));
    h
}

/// The board as the fold draws `history`.
fn board_of(history: &[Value]) -> State {
    let (b, events) = Board::of_history(history);
    b.view(&events)
}

fn plan(id: &str) -> Value {
    json!({"op":"put","id":id,"kind":"plan","title":"Reservations","body":{"steps":[
        {"id":"fix","label":"Add Loans.reserve","state":"todo"},{"id":"test","label":"Test it","state":"todo"}]}})
}

fn note(id: &str, text: &str) -> Value {
    json!({"op":"put","id":id,"kind":"note","title":"Close","body":{"text":text}})
}

/// A diff in `state`, its two hunks open (an agent's hunk always is).
fn diff(id: &str, state: &str) -> Value {
    json!({"op":"put","id":id,"kind":"diff","title":"Semicolons","body":{"file":"importer.py","state":state,"hunks":[
        {"id":"h1","lines":["+a"],"state":"open"},{"id":"h2","lines":["-b"],"state":"open"}]}})
}

fn dismiss(a: &mut Adapter, id: &str, h: &[Value]) -> Value {
    ask(a, json!({"op": "dismiss", "conversation": J, "id": id, "history": h}))
}

fn show(a: &mut Adapter, id: &str, h: &[Value]) -> Value {
    ask(a, json!({"op": "show", "conversation": J, "id": id, "history": h}))
}

fn send(a: &mut Adapter, carry: &str, body: &str, h: &[Value]) -> Value {
    ask(a, json!({"op": "send", "conversation": J, "carry": carry, "body": body, "history": h}))
}

fn settle(a: &mut Adapter, h: &[Value], lost: &[&Value]) -> Value {
    ask(a, json!({"op": "settle", "conversation": J, "history": h, "lost": lost}))
}

fn hand_back(a: &mut Adapter, id: &str, edit: Value, h: &[Value]) -> Value {
    hand_back_saying(a, id, edit, json!("Go ahead."), h)
}

fn hand_back_saying(a: &mut Adapter, id: &str, edit: Value, say: Value, h: &[Value]) -> Value {
    ask(a, json!({"op": "hand_back", "conversation": J, "block": {"id": id}, "edit": edit, "say": say, "history": h}))
}

fn refusal(r: &Value) -> &str {
    assert_eq!(r["ok"], false, "refused: {r}");
    r["refused"].as_str().unwrap_or_else(|| panic!("says why: {r}"))
}

fn bid(s: &str) -> BlockId {
    BlockId::parse(s).unwrap()
}

// ── the protocol ────────────────────────────────────────────────────────

/// `hello` names `b5-desk/1`, the code doing the work (D6b and D8, which a
/// real run requires: `desk.for_real_run`) and the commit, and nothing
/// else.
#[test]
fn hello_names_the_protocol_d6b_and_d8_and_the_commit() {
    let mut a = Adapter::open(&dir("hello"));
    let r = ask(&mut a, json!({"op": "hello", "protocol": "b5-desk/1"}));
    assert_eq!(r, json!({"ok": true, "protocol": "b5-desk/1", "impl": IMPL, "commit": COMMIT}));
    assert!(IMPL.contains("D6b") && IMPL.contains("D8"), "{IMPL}");
    assert!(!IMPL.contains("stand-in"), "{IMPL}");
}

/// Another version, or none, is refused, saying what is spoken; nothing
/// but `hello` is answered until a `hello` of `b5-desk/1`.
#[test]
fn another_version_and_any_op_before_hello_are_refused() {
    let mut a = Adapter::open(&dir("version"));
    let h = history("Start.", json!([plan("plan")]));
    assert!(refusal(&dismiss(&mut a, "plan", &h)).starts_with("hello first"));
    let r = ask(&mut a, json!({"op": "hello", "protocol": "b5-desk/2"}));
    assert!(refusal(&r).contains("\"b5-desk/2\""), "{r}");
    assert_eq!(r["protocol"], PROTOCOL, "says what it speaks");
    assert!(refusal(&ask(&mut a, json!({"op": "hello"}))).contains("no protocol"));
    assert!(refusal(&send(&mut a, "submit", "Hi.", &h)).starts_with("hello first"), "a refused hello greets nothing");
    assert_eq!(ask(&mut a, json!({"op": "hello", "protocol": PROTOCOL}))["ok"], true);
    assert_eq!(send(&mut a, "submit", "Hi.", &h), json!({"text": "Hi.", "notices": [], "ticket": null}));
}

/// An op the protocol doesn't have, a line that isn't JSON or isn't a
/// request, and a request missing what its op needs: each refused, why
/// said.
#[test]
fn an_unknown_op_or_a_line_that_isnt_a_request_is_refused() {
    let mut a = desk("unknown");
    let h = history("Start.", json!([plan("plan")]));
    assert!(refusal(&ask(&mut a, json!({"op": "undo", "conversation": J, "history": h}))).contains("\"undo\""));
    assert!(refusal(&a.line("not json")).starts_with("not a b5-desk/1 request"));
    assert!(refusal(&a.line("[1, 2]")).contains("no op"));
    assert!(refusal(&a.line("{\"op\": 3}")).contains("no op"));
    assert!(refusal(&a.line("")).starts_with("not a b5-desk/1 request"));
    assert_eq!(refusal(&ask(&mut a, json!({"op": "dismiss", "id": "plan", "history": h}))), "no conversation");
    assert_eq!(refusal(&ask(&mut a, json!({"op": "dismiss", "conversation": J, "id": "plan"}))), "no history");
    assert_eq!(refusal(&ask(&mut a, json!({"op": "dismiss", "conversation": J, "history": h}))), "no id");
    assert!(refusal(&send(&mut a, "shout", "Hi.", &h)).contains("\"shout\""));
    assert_eq!(refusal(&ask(&mut a, json!({"op": "send", "conversation": J, "carry": "submit", "history": h}))), "no body");
    assert!(refusal(&ask(&mut a, json!({"op": "settle", "conversation": J, "history": h, "lost": ["t"]}))).starts_with("lost"));
    assert!(refusal(&ask(&mut a, json!({"op": "settle", "conversation": J, "history": h, "lost": 3}))).starts_with("lost"));
    assert_eq!(refusal(&ask(&mut a, json!({"op": "hand_back", "conversation": J, "history": h, "edit": {"keep": "all"}}))), "no block id");
}

/// One reply per line, in order, each one JSON object on one line, all
/// ASCII (whatever the reader's encoding), the text's characters kept; a
/// blank line and one that isn't UTF-8 are requests refused, not skipped.
#[test]
fn every_line_gets_one_reply_in_order_in_ascii() {
    let mut a = Adapter::open(&dir("serve"));
    let h = history("Start.", json!([plan("plan")]));
    let mut input = Vec::new();
    for req in [
        json!({"op": "hello", "protocol": PROTOCOL}),
        json!({"op": "send", "conversation": J, "carry": "submit", "body": "Café → “ok” 🙂", "history": h}),
    ] {
        input.extend(req.to_string().into_bytes());
        input.push(b'\n');
    }
    input.extend(b"\n\xff\xfe\n{\"op\": \"undo\"}\n");
    let mut out = Vec::new();
    serve(&mut a, std::io::Cursor::new(input), &mut out).unwrap();
    assert!(out.is_ascii(), "{}", String::from_utf8_lossy(&out));
    let replies: Vec<Value> = std::str::from_utf8(&out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(replies.len(), 5, "{replies:?}");
    assert_eq!(replies[0]["ok"], true);
    assert_eq!(replies[1]["text"], "Café → “ok” 🙂");
    assert!(refusal(&replies[2]).starts_with("not a b5-desk/1 request"));
    assert!(refusal(&replies[3]).starts_with("not a b5-desk/1 request"));
    assert!(refusal(&replies[4]).contains("\"undo\""));
}

// ── D6b: the seam ───────────────────────────────────────────────────────

/// The harness's seam (`test_harness.py`'s `Seam`), on D6b itself: a
/// dismissal and a show at one more than every version the history has, a
/// card answer and an empty body carrying nothing, the steer after them
/// carrying both in D6b's lines (dismissals first), and each riding once.
#[test]
fn notices_ride_as_the_harnesss_seam_expects() {
    let mut a = desk("seam");
    let h = user(&history("Start.", json!([plan("plan"), note("notes", "x")])), "Earlier.\n[block notes v3, old v4 dismissed]");
    assert_eq!(dismiss(&mut a, "plan", &h), json!({"ok": true, "version": 5}));
    assert_eq!(show(&mut a, "notes", &h), json!({"ok": true, "version": 6}));
    assert_eq!(
        send(&mut a, "answer", "[card cx] Q → A", &h),
        json!({"text": "[card cx] Q → A", "notices": [], "ticket": null}),
        "a card answer carries nothing"
    );
    assert_eq!(send(&mut a, "submit", "  ", &h)["notices"], json!([]), "nothing rides an empty body");
    let out = send(&mut a, "steer", "Go on.", &h);
    assert_eq!(out["text"], "Go on.\n[block plan v5 dismissed]\n[block notes v6 shown]");
    assert_eq!(out["notices"], json!([["plan", "dismissed", 5], ["notes", "shown", 6]]));
    assert!(out["ticket"].is_u64(), "{out}");
    for line in out["text"].as_str().unwrap().split('\n').skip(1) {
        assert!(NoticeLine::parse(line).is_some(), "{line}");
    }
    assert_eq!(send(&mut a, "submit", "Next.", &h), json!({"text": "Next.", "notices": [], "ticket": null}), "each notice rides once");
}

/// Lost (the harness: sent that turn, and not in the history at its end):
/// its ticket in `lost`, its notices ride the next message at the same
/// versions, on a new ticket; so even where the history hasn't grown
/// since (a message the daemon refused: no turn), where it would be in
/// flight.
#[test]
fn a_lost_messages_notices_ride_again_at_the_same_version() {
    let mut a = desk("lost");
    let h = history("Start.", json!([plan("plan")]));
    assert_eq!(dismiss(&mut a, "plan", &h)["version"], 1);
    let out = send(&mut a, "steer", "Go on.", &h);
    assert_eq!(out["text"], "Go on.\n[block plan v1 dismissed]");
    assert_eq!(settle(&mut a, &h, &[&out["ticket"]]), json!({"ok": true, "feedback": []}));
    let again = send(&mut a, "submit", "Again.", &h);
    assert_eq!(again["text"], "Again.\n[block plan v1 dismissed]");
    assert_eq!(again["notices"], json!([["plan", "dismissed", 1]]));
    assert!(again["ticket"].is_u64() && again["ticket"] != out["ticket"], "{again}");
    let after = said(&h, "Done.");
    assert_eq!(settle(&mut a, &after, &[&again["ticket"]]), json!({"ok": true, "feedback": []}));
    assert_eq!(send(&mut a, "submit", "Once more.", &after)["notices"], json!([["plan", "dismissed", 1]]), "and once it has");
}

/// Not lost, and the history not grown since it went: in flight, so its
/// notices don't ride again; the history grown without it, they do (the
/// desk's rule for a dropped steer).
#[test]
fn a_message_in_flight_holds_its_notices_until_the_history_grows_without_it() {
    let mut a = desk("flight");
    let h = history("Start.", json!([plan("plan")]));
    dismiss(&mut a, "plan", &h);
    let out = send(&mut a, "steer", "Go on.", &h);
    assert_eq!(out["notices"], json!([["plan", "dismissed", 1]]));
    assert_eq!(settle(&mut a, &h, &[])["ok"], true);
    assert_eq!(send(&mut a, "submit", "Next.", &h)["notices"], json!([]), "in flight");
    let grown = said(&h, "Working.");
    settle(&mut a, &grown, &[]);
    assert_eq!(send(&mut a, "submit", "Again.", &grown)["text"], "Again.\n[block plan v1 dismissed]", "dropped: it rides again");
}

/// Delivered: the history has the message, the fold applied its notice, the
/// settle drops the desire and nothing rides again; the board draws it.
#[test]
fn a_delivered_notice_settles_and_rides_no_more() {
    let mut a = desk("delivered");
    let h = history("Start.", json!([plan("plan")]));
    dismiss(&mut a, "plan", &h);
    let out = send(&mut a, "submit", "Go on.", &h);
    let got = user(&h, out["text"].as_str().unwrap());
    assert!(board_of(&got).visibility().dismissed(&bid("plan")));
    assert_eq!(settle(&mut a, &got, &[]), json!({"ok": true, "feedback": []}));
    let after = said(&got, "Ok.");
    settle(&mut a, &after, &[]);
    assert_eq!(send(&mut a, "submit", "Next.", &after), json!({"text": "Next.", "notices": [], "ticket": null}));
    assert_eq!(dismiss(&mut a, "plan", &after), json!({"ok": true, "unchanged": true}), "drawn so already");
}

/// A later notice of the id from elsewhere (a typed one, another desk's)
/// settles the desire, and the settle says why the block draws otherwise.
#[test]
fn a_later_notice_from_elsewhere_settles_it_and_says_so() {
    let mut a = desk("feedback");
    let h = history("Start.", json!([plan("plan")]));
    dismiss(&mut a, "plan", &h);
    let typed = user(&h, "Keep it.\n[block plan v2 shown]");
    assert_eq!(settle(&mut a, &typed, &[]), json!({"ok": true, "feedback": [["plan", "changed by a later message"]]}));
    assert_eq!(send(&mut a, "submit", "Next.", &typed)["notices"], json!([]));
}

/// A click the desk can't take, refused, why said: no such block on the
/// board, an id that isn't one, an empty history, a conversation with no
/// journal, one whose history moved on (another generation, once
/// settled). A show of a block drawn so already changes nothing.
#[test]
fn a_click_the_desk_cant_take_is_refused() {
    let mut a = desk("refused");
    let h = history("Start.", json!([plan("plan")]));
    assert_eq!(refusal(&dismiss(&mut a, "nope", &h)), "no block nope on the board");
    assert!(refusal(&dismiss(&mut a, "Not An Id", &h)).contains("isn't a block's id"));
    assert!(refusal(&dismiss(&mut a, "plan", &[])).contains("the history is empty"));
    let r = ask(&mut a, json!({"op": "dismiss", "conversation": "", "id": "plan", "history": h}));
    assert_eq!(refusal(&r), "this conversation has no journal yet");
    assert_eq!(show(&mut a, "plan", &h), json!({"ok": true, "unchanged": true}));
    settle(&mut a, &h, &[]);
    let other = history("Another start.", json!([plan("plan")]));
    assert_eq!(refusal(&dismiss(&mut a, "plan", &other)), crate::desires::MOVED_ON);
    assert_eq!(send(&mut a, "submit", "Hi.", &other)["notices"], json!([]));
}

/// A message on an empty history (the conversation's first) goes as typed,
/// as the desk sends it before it has a board.
#[test]
fn the_first_message_goes_as_typed() {
    let mut a = desk("first");
    assert_eq!(send(&mut a, "submit", "Plan it.", &[]), json!({"text": "Plan it.", "notices": [], "ticket": null}));
    assert_eq!(settle(&mut a, &[], &[]), json!({"ok": true, "feedback": []}));
}

/// The desires are D6b's file: written before a notice rides (`ride`'s
/// marks), so a desk opened on the same folder after this one ended has
/// the desire, sent.
#[test]
fn a_notice_is_written_before_it_rides() {
    let d = dir("file");
    let h = history("Start.", json!([plan("plan")]));
    {
        let mut a = Adapter::open(&d);
        ask(&mut a, json!({"op": "hello", "protocol": PROTOCOL}));
        dismiss(&mut a, "plan", &h);
        send(&mut a, "submit", "Go on.", &h);
        a.close();
    }
    let text = std::fs::read_to_string(d.join(crate::desires::FILE)).unwrap_or_default();
    let file: Value = serde_json::from_str(&text).unwrap_or_default();
    let plans: Vec<&Value> = file["conversations"][J].as_object().into_iter().flat_map(|g| g.values()).map(|slot| &slot["plan"]).collect();
    assert_eq!(plans, [&json!({"d": 1, "v": 1, "s": 1})], "one generation's desire, written and sent: {text}");
}

// ── D8: hand-backs ──────────────────────────────────────────────────────

/// What `text` reads as: an edit of `id`, the whole message (§3.3).
fn edit_of(text: &str, id: &str) {
    let read = message::read(text);
    assert_eq!(read.edit.map(|e| e.id), Ref::parse(id), "an edit of {id}: {text:?}");
    assert!(text.starts_with(&format!("[block {id} edited r1] ")), "{text}");
}

/// A plan's new last step (the shelf task's edit): D8's message, lines 1
/// and 2 alone, the say leading line 1's summary, the fold applying the
/// step at the end. The reply is a send's.
#[test]
fn a_plan_handed_back_with_a_new_last_step() {
    let mut a = desk("plan");
    let h = history("Plan it.", json!([plan("plan")]));
    let out = hand_back(&mut a, "plan", json!({"append_step": "Also add Loans.queue(isbn)"}), &h);
    let text = out["text"].as_str().unwrap_or_default();
    edit_of(text, "plan");
    assert_eq!(text.lines().count(), 2, "{text}");
    assert_eq!(text.lines().next(), Some("[block plan edited r1] Reservations → Go ahead. · add “Also add Loans.queue(isbn)” after …"));
    assert!(text.lines().nth(1).unwrap_or_default().contains("\"label\":\"Also add Loans.queue(isbn)\""), "{text}");
    assert_eq!(out, json!({"text": text, "notices": [], "ticket": null}));
    let st = board_of(&user(&h, text));
    let Body::Plan(p) = &st.block(&Ref::parse("plan").unwrap()).unwrap().body else { panic!("a plan") };
    let labels: Vec<&str> = p.steps.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["Add Loans.reserve", "Test it", "Also add Loans.queue(isbn)"]);
}

/// A note's text appended to, and a proposal's every hunk kept (the
/// ledger tasks' edits): each applied by the fold.
#[test]
fn a_notes_text_appended_and_a_diffs_hunks_kept() {
    let mut a = desk("note-diff");
    let h = history("Write it.", json!([note("close", "Close the year."), diff("semi", "proposed")]));
    let out = hand_back(&mut a, "close", json!({"append_text": " Date it December 31."}), &h);
    let text = out["text"].as_str().unwrap_or_default();
    edit_of(text, "close");
    let st = board_of(&user(&h, text));
    let Body::Note(n) = &st.block(&Ref::parse("close").unwrap()).unwrap().body else { panic!("a note") };
    assert_eq!(n.text, "Close the year. Date it December 31.");
    let out = hand_back(&mut a, "semi", json!({"keep": "all"}), &h);
    let text = out["text"].as_str().unwrap_or_default();
    edit_of(text, "semi");
    let st = board_of(&user(&h, text));
    let Body::Diff(d) = &st.block(&Ref::parse("semi").unwrap()).unwrap().body else { panic!("a diff") };
    assert!(d.hunks.iter().all(|h| h.state == cards_spec::block::HunkState::Kept), "{:?}", d.hunks);
}

/// The notices that ride typed text ride a hand-back too (§3.5), after
/// its two lines: the fold applies both.
#[test]
fn a_hand_back_carries_what_rides() {
    let mut a = desk("rides");
    let h = history("Plan it.", json!([plan("plan"), note("notes", "x")]));
    dismiss(&mut a, "notes", &h);
    let out = hand_back(&mut a, "plan", json!({"append_step": "Queue"}), &h);
    let text = out["text"].as_str().unwrap_or_default();
    edit_of(text, "plan");
    assert!(text.starts_with("[block plan edited r1] Reservations → Go ahead. · add “Queue” after test\n"), "{text}");
    assert!(text.ends_with("\n[block notes v1 dismissed]"), "{text}");
    assert_eq!(out["notices"], json!([["notes", "dismissed", 1]]));
    assert!(out["ticket"].is_u64());
    let st = board_of(&user(&h, text));
    assert!(st.visibility().dismissed(&bid("notes")));
    let Body::Plan(p) = &st.block(&Ref::parse("plan").unwrap()).unwrap().body else { panic!("a plan") };
    assert_eq!(p.steps.len(), 3);
}

/// B5a's three frozen hand-backs (`fixtures/b5/handbacks.json`: each
/// task's step as `eval/tasks/set.json` has it at the fixture's commit,
/// which the e2e checks) on a history of the agent's block of its kind.
fn frozen() -> Vec<Value> {
    let f: Value = serde_json::from_str(include_str!("../fixtures/b5/handbacks.json")).expect("the fixture");
    f["tasks"].as_array().cloned().unwrap_or_default()
}

/// B5a's three frozen hand-backs, each on its block as the agent put it
/// (bound: its receipt is cards-spec's): one message, §3.3's two lines,
/// the task's `say` leading line 1's summary, whole, and B2's fold reading
/// the whole of it as the edit and applying it.
#[test]
fn the_frozen_hand_backs_each_carry_their_say_in_one_edit() {
    let tasks = frozen();
    let names: Vec<&str> = tasks.iter().filter_map(|t| t["task"].as_str()).collect();
    assert_eq!(names, ["shelf-handback-plan", "ledger-handback-diff", "ledger-handback-note"]);
    for t in &tasks {
        let (task, id, hb) = (t["task"].as_str().unwrap_or_default(), t["block"].as_str().unwrap_or_default(), &t["hand_back"]);
        let h = t["history"].as_array().cloned().unwrap_or_default();
        let ops = h[1]["content"][0]["input"]["ops"].clone();
        assert_eq!(h, history(h[0]["content"].as_str().unwrap_or_default(), ops), "{task}: bound as the agent put it");
        let say = hb["say"].as_str().unwrap_or_default();
        let mut a = desk(task);
        let out = hand_back_saying(&mut a, id, hb["edit"].clone(), json!(say), &h);
        let text = out["text"].as_str().unwrap_or_default();
        let want = match task {
            "shelf-handback-plan" => {
                "[block reserve edited r1] Reservations → Go ahead with the plan as I left it. · add “Also add `Loans.queue(isbn)`: the …"
            }
            "ledger-handback-diff" => "[block semicolons edited r1] Semicolon CSV with a decimal comma → Apply what I kept. · keep h1, h2",
            _ => "[block close edited r1] Year-end close → Go. · text “Add `Journal.close_year(year, equ…",
        };
        assert_eq!(text.lines().next(), Some(want), "{task}: {text}");
        assert!(want.contains(&format!(" → {say} · ")), "{task}");
        assert_eq!(text.lines().count(), 2, "{task}: {text}");
        let read = message::read(text);
        assert_eq!((read.body, read.edit.map(|e| e.id)), (text, Ref::parse(id)), "{task}: all of it the edit");
        let r = Ref::parse(id).unwrap_or_else(|| panic!("{id}"));
        let (was, got) = (board_of(&h), board_of(&user(&h, text)));
        match (&was.block(&r).map(|b| &b.body), &got.block(&r).map(|b| &b.body)) {
            (Some(Body::Plan(was)), Some(Body::Plan(got))) => {
                let mut want: Vec<&str> = was.steps.iter().map(|s| s.label.as_str()).collect();
                want.push(hb["edit"]["append_step"].as_str().unwrap_or_default());
                assert_eq!(got.steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), want, "{task}");
            }
            (Some(Body::Diff(was)), Some(Body::Diff(got))) => {
                assert_eq!(got.hunks.len(), was.hunks.len(), "{task}");
                assert!(got.hunks.iter().all(|h| h.state == cards_spec::block::HunkState::Kept), "{task}: {:?}", got.hunks);
            }
            (Some(Body::Note(was)), Some(Body::Note(got))) => {
                assert_eq!(got.text, format!("{}{}", was.text, hb["edit"]["append_text"].as_str().unwrap_or_default()), "{task}");
            }
            other => panic!("{task}: {other:?}"),
        }
    }
}

/// The say survives line 1's cut at 200 characters (§3.3): a block id and
/// a title at their longest, a say at its longest, and a diff of six
/// hunks, more keeps than the line has room for. The cut takes the end of
/// the keeps, never the say.
#[test]
fn a_say_at_its_longest_survives_line_1s_cut() {
    let id = "semicolon-import-change1";
    let title = "Read semicolon-separated bank exports with a decimal comma and the German header";
    let say = "Apply what I kept and run all the tests.";
    assert_eq!((id.len(), title.chars().count(), say.chars().count()), (BLOCK_ID_MAX, TITLE_MAX, cards_spec::SUMMARY_PIECE_MAX));
    let hunks: Vec<Value> = (1..=HUNKS_MAX).map(|i| json!({"id": format!("delimiter-{i}"), "lines": [format!("+line {i}")]})).collect();
    let put = json!({"op":"put","id":id,"kind":"diff","title":title,"body":{"file":"importer.py","state":"proposed","hunks":hunks}});
    let h = history("Propose it.", json!([put]));
    let mut a = desk("cut");
    let out = hand_back_saying(&mut a, id, json!({"keep": "all"}), json!(say), &h);
    let text = out["text"].as_str().unwrap_or_default();
    edit_of(text, id);
    let line1 = text.lines().next().unwrap_or_default();
    assert_eq!(line1.chars().count(), message::EDIT_LINE_MAX, "{line1}");
    assert!(line1.starts_with(&format!("[block {id} edited r1] {title} → {say} · keep delimiter-1, ")), "{line1}");
    assert!(line1.ends_with('…'), "{line1}");
    let st = board_of(&user(&h, text));
    let Some(Body::Diff(d)) = st.block(&Ref::parse(id).unwrap()).map(|b| &b.body) else { panic!("a diff") };
    assert_eq!(d.hunks.iter().filter(|h| h.state == cards_spec::block::HunkState::Kept).count(), HUNKS_MAX);
}

/// A say line 1 can't carry whole and as typed is refused, why said, and
/// before anything rides: past 40 characters (where §3.3 cuts a summary
/// piece), more than one line or a character sanitizing changes or drops,
/// blank, or none. The spaces around one are trimmed.
#[test]
fn a_say_line_1_cant_carry_whole_is_refused() {
    let mut a = desk("say-refused");
    let h = history("Plan it.", json!([plan("plan"), note("notes", "x")]));
    dismiss(&mut a, "notes", &h);
    let step = json!({"append_step": "Queue"});
    for (say, why) in [
        (json!("Apply what I kept, then run all the tests"), "41 characters"),
        (json!("Go.\nNow."), "one line"),
        (json!("Go.\tNow."), "one line"),
        (json!("Go\u{200B}."), "one line"),
        (json!("   "), "blank"),
        (json!(""), "blank"),
        (json!(3), "no say"),
    ] {
        let r = refusal(&hand_back_saying(&mut a, "plan", step.clone(), say.clone(), &h)).to_string();
        assert!(r.contains(why), "{say}: {r}");
    }
    let none = ask(&mut a, json!({"op": "hand_back", "conversation": J, "block": {"id": "plan"}, "edit": step, "history": h}));
    assert!(refusal(&none).contains("no say"), "{none}");
    assert_eq!(send(&mut a, "submit", "Next.", &h)["notices"], json!([["notes", "dismissed", 1]]), "nothing rode a refusal");
    let out = hand_back_saying(&mut a, "plan", step, json!("  Go.  "), &h);
    let text = out["text"].as_str().unwrap_or_default();
    assert_eq!(text.lines().next(), Some("[block plan edited r1] Reservations → Go. · add “Queue” after test"), "{out}");
}

/// A hand-back the desk can't make, refused, why said: no such block, an
/// edit for another kind, an edit the protocol doesn't have (or two, or
/// none), a block no one edits, a diff that isn't a proposal, and an edit
/// that changes nothing.
#[test]
fn a_hand_back_the_desk_cant_make_is_refused() {
    let mut a = desk("hb-refused");
    let status = json!({"op":"put","id":"ci","kind":"status","body":{"state":"working","text":"ci"}});
    let mut h = history("Go.", json!([plan("plan")]));
    for put in [diff("old", "written"), note("close", "Close."), status] {
        h = call(&h, json!([put]));
    }
    for id in ["plan", "old", "close", "ci"] {
        assert!(board_of(&h).block(&Ref::parse(id).unwrap()).is_some(), "{id} on the board");
    }
    assert_eq!(refusal(&hand_back(&mut a, "gone", json!({"keep": "all"}), &h)), "no block gone on the bound board");
    assert_eq!(refusal(&hand_back(&mut a, "plan", json!({"append_text": "x"}), &h)), "block plan is a plan, not a note");
    assert!(refusal(&hand_back(&mut a, "plan", json!({"drop": "all"}), &h)).starts_with("no edit \"drop\""));
    assert!(refusal(&hand_back(&mut a, "plan", json!({"append_step": "a", "append_text": "b"}), &h)).starts_with("one edit"));
    assert!(
        refusal(&ask(&mut a, json!({"op": "hand_back", "conversation": J, "block": {"id": "plan"}, "history": h}))).starts_with("one edit")
    );
    assert_eq!(refusal(&hand_back(&mut a, "ci", json!({"keep": "all"}), &h)), "this block isn't editable");
    assert_eq!(refusal(&hand_back(&mut a, "old", json!({"keep": "all"}), &h)), crate::drafts::NOT_PROPOSAL);
    assert_eq!(refusal(&hand_back(&mut a, "close", json!({"append_text": ""}), &h)), "no changes yet");
    assert!(refusal(&hand_back(&mut a, "plan", json!({"keep": "all"}), &[])).contains("the history is empty"));
}

/// `--b5-desk`'s own flags: `--state DIR`, nothing else; anything else is
/// a usage error, before anything is read.
#[test]
fn a_flag_it_doesnt_have_is_a_usage_error() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
    assert_eq!(main(args(&["--state"])), 2);
    assert_eq!(main(args(&["--loud", "yes"])), 2);
}
