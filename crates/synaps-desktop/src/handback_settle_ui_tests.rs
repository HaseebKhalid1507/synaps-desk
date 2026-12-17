//! D8b's window tests for Shady #115 rounds 4 and 5 (synaps-cards
//! `docs/blocks.md` v1.3 §1.8, §3.7): a sent draft is settled by its own
//! entry, a session past its cap gives back what settles, and B4's own
//! eviction never takes a sent draft's entry.
//!
//! The list: a sent draft whose session also keeps a retired twin of its
//! text draws on, in the chat, until the board holds it (R4-1); a session
//! that a follow left with 64 hand-backs to keep gives back its settled
//! ones as they settle, by delivery and by its history, down to 32, and a
//! sent draft's entry stays past the cap until its draft goes, even when
//! a follow comes before the next frame (R4-2); a new hand-back that
//! would have B4 evict a sent draft's entry for room, in its own memo or
//! in another the session keeps, waits until the board holds it (R5-1).
//!
//! Each runs, unchanged, on the code before the fix.

use cards_spec::memo::State as M;
use cards_spec::memo::block as bm;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::{Value, json};

use super::answer_tests::{attachment, has, heard};
use super::blocks_ui_tests::{board, turn};
use super::drafts_ui_tests::{footer, row, walk_take};
use super::handback_edge_ui_tests::{memo_hand_back, memo_refused};
use super::handback_ui_tests::{last, planned, planned_history, sends, sid, take_and, the_draft};
use super::keys_tests::press;
use super::wait;
use super::walk_tests::{call, said_ok, settled_with, user};
use crate::app::AppView;
use crate::handback::SENDING;

/// `session`'s entries: each one's id, text, state and whether it was
/// retired, oldest first.
fn all(cx: &mut TestAppContext, view: &Entity<AppView>, session: &str) -> Vec<(u64, String, M, bool)> {
    view.read_with(cx, |v, _| {
        v.model.memos.edits.entries(session).into_iter().map(|(id, e)| (id.0, e.text.clone(), e.state, e.retired.is_some())).collect()
    })
}

/// The session follows to `id` (the same conversation, history `h`),
/// mid-turn, `queued` in the slot: [`super::handback_edge_ui_tests::attach`]
/// streaming, so what the slot holds is queued, not held. The follow
/// leaves what came checking; the memos' clock (a tick a second) reads
/// the view.
fn attach_streaming(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: &str, h: &[Value], queued: Option<&str>) {
    let (seq, _) = attachment(cx, view);
    let frame = json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared", "streaming": true,
        "meta": {"id": id, "model": "m", "lifecycle": "live"},
        "conversation": {"messages_len": h.len(), "api_messages": h, "queued_message": queued}});
    let Ok(synaps_client::protocol::DaemonFrame::Attached(attached)) = synaps_client::protocol::decode_frame(&frame.to_string()) else {
        panic!("an attach frame")
    };
    view.update(cx, |v, cx| {
        v.apply_batch(
            vec![synaps_client::Event::Attached { attach_seq: seq, attached, mode: synaps_client::AttachMode::Mirror, reconnect: false }],
            cx,
        )
    });
    cx.run_until_parked();
    board(cx, w, view);
    wait(cx, w, view, 1200);
}

/// The engine took `text` in (`SteeringDelivered`).
fn delivered(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, text: &str) {
    heard(cx, w, view, vec![json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": text}})]);
    wait(cx, w, view, 300);
}

/// The history after what the view holds, `messages` appended, inside
/// one update: what frames judge before the board's job for it lands
/// (`frames` of them), then whether block `name`'s draft is still there.
fn lands_before_the_board(cx: &mut TestAppContext, view: &Entity<AppView>, messages: Vec<Value>, name: &str, frames: usize) -> bool {
    let (seq, session) = attachment(cx, view);
    let id = cards_spec::block::Ref::parse(name).unwrap();
    view.update(cx, |v, cx| {
        let base_len = v.model.lives[v.panes.cur.live].transcript.history_len();
        let update = synaps_client::HistoryUpdate::Append { base_len, messages };
        v.apply_batch(
            vec![synaps_client::Event::History { attach_seq: seq, session_id: session.clone(), seq: 0, update, hashed: None }],
            cx,
        );
        for _ in 0..frames {
            v.sync_drafts(cx);
        }
        v.block_drafts.of(&session).any(|d| d.id == id && d.sent.is_some())
    })
}

/// p's `fix` skipped and renamed: an edit that covers the skip alone.
fn skip_and_rename(x: &str) -> String {
    let e = cards_spec::block::message::parse(x).expect("an edit");
    format!(
        "[block p edited r1] Close the race → skip fix\n{{\"of\":\"{}\",\"set\":{{\"steps.fix.label\":\"Fix it\",\"steps.fix.state\":\"skipped\"}}}}",
        e.of
    )
}

// ── R4-1: a sent draft is its own entry's ───────────────────────────────

/// Shady #115 R4-1 (P2): mid-turn, p's `fix` skipped and handed back from
/// its draft (X, a steer: its draft draws, sent). `T`, the same
/// conversation (copied history), handed back the very same X and was
/// refused it, then a skip-and-rename of `fix` that covers it (refused
/// too): T's X is retired, and newer than ours. The session follows to
/// `T`, X in the slot, streaming: ours is queued, T's retired X never
/// moves. The engine takes X in before any row shows it: ours is in the
/// chat, and its draft draws on, `IN THE CHAT`, over frames and a board
/// that hasn't read it. Its row lands and the board's job for it hasn't:
/// it still draws. Once the board holds it, it goes. X went once, and
/// nothing else of p went while it was out; T's lines keep their own
/// entries' buttons.
#[gpui_kit::test]
fn a_sent_draft_draws_on_until_the_board_holds_it_whatever_twin_its_session_keeps(cx: &mut TestAppContext) {
    let (w, view) = planned(cx);
    let p = row("p");
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    turn(cx, w, &view);
    take_and(cx, w, &view, &["x"]);
    press(cx, w, "enter");
    let x = last(cx, &view);
    assert!(x.busy, "a steer");
    assert!(the_draft(cx, &view, "p").is_some_and(|d| d.0.as_deref() == Some(x.body.as_str())), "its draft draws, sent");
    let theirs = memo_hand_back(cx, &view, &t, &x.body);
    assert_eq!(theirs, x.body, "byte-identical");
    memo_refused(cx, &view, &t, &theirs);
    let y = memo_hand_back(cx, &view, &t, &skip_and_rename(&x.body));
    memo_refused(cx, &view, &t, &y);
    attach_streaming(cx, w, &view, &t, &planned_history(), Some(&x.text));
    assert_eq!(sid(cx, &view), t, "followed");
    let kept = all(cx, &view, &t);
    let twins: Vec<_> = kept.iter().filter(|e| e.1 == x.body).collect();
    assert_eq!(twins.len(), 2, "both X kept: {kept:?}");
    let (ours, twin) = (twins[0].0, twins[1].0);
    assert!(twin > ours, "T's is the newer");
    assert_eq!((twins[0].2, twins[0].3), (M::Queued, false), "ours queued (streaming): {kept:?}");
    assert_eq!((twins[1].2, twins[1].3), (M::NotSent, true), "T's not sent, retired: {kept:?}");
    assert!(kept.iter().any(|e| e.1 == y && e.2 == M::NotSent && !e.3), "T's covering edit, not sent");
    assert_eq!(kept.len(), 3, "nothing evicted");
    assert!(has(cx, w, format!("draft-head {p} QUEUED · r1")), "ours draws, queued");
    // One edit in flight: no new hold, no second send.
    walk_take(cx, w, &view, 0);
    assert!(footer(cx, w, "p", SENDING), "the block says why");
    press(cx, w, "enter");
    press(cx, w, "escape");
    press(cx, w, "escape");
    // The engine takes X in; no row shows it yet.
    delivered(cx, w, &view, &x.text);
    let kept = all(cx, &view, &t);
    assert_eq!(kept.iter().find(|e| e.0 == ours).map(|e| e.2), Some(M::InChat), "ours in the chat: {kept:?}");
    assert_eq!(kept.iter().find(|e| e.0 == twin).map(|e| (e.2, e.3)), Some((M::NotSent, true)), "T's never moves");
    assert!(the_draft(cx, &view, "p").is_some(), "in the chat, not on the board: its draft draws on");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")), "and says so");
    assert!(footer(cx, w, "p", "in the chat"), "its own entry's words, not its twin's (covered)");
    // Frames, and a board job that reads nothing new.
    board(cx, w, &view);
    wait(cx, w, &view, 600);
    assert!(the_draft(cx, &view, "p").is_some(), "the board hasn't read it: it still draws");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")));
    // Its row lands; the board's job for it hasn't.
    assert!(lands_before_the_board(cx, &view, vec![user(&x.text), said_ok()], "p", 3), "its row shows, the board stalls: it draws on");
    board(cx, w, &view);
    wait(cx, w, &view, 300);
    assert!(the_draft(cx, &view, "p").is_none(), "the board holds it: it goes");
    assert!(!has(cx, w, format!("block-draft {p}")), "the block draws the board");
    assert_eq!(sends(cx, &view).iter().filter(|o| o.body == x.body).count(), 1, "X went once");
    assert_eq!(sends(cx, &view).len(), 1, "nothing else of p went");
    // T's lines: the newest (its covering edit, not sent) has Retry and
    // Discard; ours (in the chat) and T's retired X have none. Its Discard
    // removes it alone.
    let kept = all(cx, &view, &t);
    let yid = kept.iter().find(|e| e.1 == y).map(|e| e.0).expect("T's covering edit");
    assert!(yid > twin, "the newest line");
    let drawn = buttons(cx, w, p, &kept);
    assert_eq!(drawn, [format!("edit-button {p} Retry"), format!("edit-button {p} Discard")], "the newest line's alone");
    super::handback_ui_tests::button(cx, w, format!("edit-button {p} Discard"));
    wait(cx, w, &view, 300);
    let ids: Vec<u64> = all(cx, &view, &t).iter().map(|e| e.0).collect();
    assert_eq!(ids, [ours, twin], "its own entry went, nothing else");
    assert_eq!(sends(cx, &view).len(), 1, "and nothing was sent");
}

/// The line buttons drawn on block row `p`: each named by its entry's id
/// (the newest line's by none).
fn buttons(cx: &mut TestAppContext, w: AnyWindowHandle, p: u64, kept: &[(u64, String, M, bool)]) -> Vec<String> {
    let mut out = Vec::new();
    for b in ["Retry", "Resend", "Discard", "Copy"] {
        for s in std::iter::once(format!("edit-button {p} {b}")).chain(kept.iter().map(|e| format!("edit-button {p} {b} {}", e.0))) {
            if has(cx, w, s.clone()) {
                out.push(s);
            }
        }
    }
    out
}

// ── R4-2: past its cap, a session gives back what settles ──────────────

/// Note `m{k}`, put.
fn put(k: usize) -> Value {
    json!({"op":"put","id":format!("m{k}"),"kind":"note","title":format!("Note {k}"),"body":{"text":format!("Text {k}")}})
}

/// The history of 32 notes `m0`…`m31` (a board's 32 live blocks), in two
/// calls (16 ops a call).
fn notes() -> Vec<Value> {
    let mut h: Vec<Value> = call("toolu_m0", (0..16).map(put).collect()).into();
    h.extend(call("toolu_m1", (16..bm::CAP).map(put).collect()));
    h
}

/// [`notes`], whole, as [`settled_with`] holds it.
fn notes_history() -> Vec<Value> {
    let mut h = vec![user("start")];
    h.extend(notes());
    h.push(said_ok());
    h
}

/// Note `m{k}`'s `path` set to `value`, an edit of incarnation `of`.
fn m_edit(of: &str, k: usize, path: &str, value: &str) -> String {
    format!("[block m{k} edited r1] Note {k} → {path}\n{{\"of\":\"{of}\",\"set\":{{\"{path}\":\"{value}\"}}}}")
}

/// Block `name`'s incarnation on the drawn board.
fn tag_of(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> String {
    let id = cards_spec::block::Ref::parse(name).unwrap();
    view.read_with(cx, |v, _| {
        let d = v.model.lives[v.panes.cur.live].transcript.drawn().cloned().expect("a board");
        match &d.board {
            Some(st) => st.block(&id).map(|b| b.tag.to_string()),
            None => crate::lease::find_any(&d, row(name)).and_then(|(s, _)| s.bound.as_ref().map(|b| b.tag.to_string())),
        }
        .unwrap_or_else(|| panic!("{name} on the board"))
    })
}

/// The history after what the view holds lands: `messages`, its board
/// drawn.
fn lands(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, messages: Vec<Value>) {
    super::handback_ui_tests::lands(cx, w, view, messages);
}

fn bytes(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.model.memos.edits.bytes())
}

/// Whether an entry is recoverable (B4: never evicted).
fn recoverable(e: &(u64, String, M, bool)) -> bool {
    !e.3 && e.2 != M::InChat
}

/// Shady #115 R4-2 (P2): `T` keeps 32 hand-backs not sent (each note's
/// text), the session on screen 32 sent (each note's title), none
/// covering another. Mid-turn, it follows to `T`, its last title in the
/// slot: all 64 stay (all recoverable). With no new hand-back and no
/// other follow, they settle, and the session gives back what settled
/// as it does, keeping max(32, what is recoverable), retired ones first,
/// then the oldest in the chat; never a recoverable one, which stay as
/// they were. The engine takes the queued one in: 63. The history shows
/// 30 of them, and another desk's edits cover 5: 32 kept, the 4 newest
/// of those in the chat with them. The history shows the rest: 32. The
/// bytes kept fall with them.
#[gpui_kit::test]
fn a_session_past_its_cap_gives_back_what_settles_down_to_32(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, notes());
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    let n = bm::CAP;
    let tags: Vec<String> = (0..n).map(|k| tag_of(cx, &view, &format!("m{k}"))).collect();
    let mut texts = Vec::new();
    for (k, of) in tags.iter().enumerate() {
        let x = memo_hand_back(cx, &view, &t, &m_edit(of, k, "text", &format!("New {k}")));
        memo_refused(cx, &view, &t, &x);
        texts.push(x);
    }
    for (k, of) in tags.iter().enumerate() {
        texts.push(memo_hand_back(cx, &view, &s, &m_edit(of, k, "title", &format!("Title {k}"))));
    }
    let queued = texts[2 * n - 1].clone();
    attach_streaming(cx, w, &view, &t, &notes_history(), Some(&queued));
    assert_eq!(sid(cx, &view), t, "followed");
    let first = all(cx, &view, &t);
    assert_eq!(first.len(), 2 * n, "all 64 kept: {}", first.len());
    assert!(first.iter().all(recoverable), "all recoverable");
    assert_eq!(first.iter().find(|e| e.1 == queued).map(|e| e.2), Some(M::Queued), "the slot's, queued");
    let b0 = bytes(cx, &view);
    // A delivery: the queued one in the chat.
    delivered(cx, w, &view, &queued);
    let now = all(cx, &view, &t);
    assert_eq!(now.len(), 2 * n - 1, "63: what settled went");
    assert!(now.iter().all(|e| e.1 != queued), "the one in the chat");
    assert!(now.iter().all(|e| first.contains(e)), "the rest as they were");
    let b1 = bytes(cx, &view);
    assert!(b1 < b0, "its bytes with it: {b1} < {b0}");
    // The history shows 30 (20 texts, 10 titles); another desk's edits
    // cover 5 more texts (retired).
    let mut rows = Vec::new();
    for x in texts[..20].iter().chain(&texts[n..n + 10]) {
        rows.push(user(x));
        rows.push(said_ok());
    }
    for (k, of) in tags.iter().enumerate().skip(20).take(5) {
        rows.push(user(&m_edit(of, k, "text", &format!("Theirs {k}"))));
        rows.push(said_ok());
    }
    lands(cx, w, &view, rows);
    let now = all(cx, &view, &t);
    let left: Vec<_> = now.iter().filter(|e| recoverable(e)).collect();
    assert_eq!(left.len(), 2 * n - 1 - 35, "28 recoverable");
    assert_eq!(now.len(), n, "kept: max(32, 28): {now:?}");
    assert!(now.iter().all(|e| !e.3), "the retired ones went first");
    let in_chat: Vec<&str> = now.iter().filter(|e| e.2 == M::InChat).map(|e| e.1.as_str()).collect();
    let newest: Vec<&str> = texts[n + 6..n + 10].iter().map(String::as_str).collect();
    assert_eq!(in_chat, newest, "then the oldest in the chat: the 4 newest stay");
    assert!(left.iter().all(|e| first.iter().any(|f| f.0 == e.0 && f.2 == e.2)), "the recoverable ones as they were");
    assert!(bytes(cx, &view) < b1, "its bytes with them");
    // The history shows the rest.
    let mut rows = Vec::new();
    for e in &left {
        rows.push(user(&e.1));
        rows.push(said_ok());
    }
    lands(cx, w, &view, rows);
    let now = all(cx, &view, &t);
    assert!(now.iter().all(|e| e.2 == M::InChat), "all settled");
    assert!(now.len() <= n, "32 at most once all settled: {}", now.len());
    assert!(sends(cx, &view).is_empty(), "no hand-back went");
}

/// 16 notes `m0`…`m15`, then p (a plan: `fix`, `test`, `deploy`).
fn notes_and_plan() -> Vec<Value> {
    let mut h: Vec<Value> = call("toolu_m0", (0..16).map(put).collect()).into();
    h.extend(call(
        "toolu_p",
        json!([{"op":"put","id":"p","kind":"plan","title":"Close the race","body":{"steps":[
            {"id":"fix","label":"Fix","state":"todo"},{"id":"test","label":"Test","state":"todo"},{"id":"deploy","label":"Deploy","state":"todo"}]}}]),
    ));
    h
}

/// Shady #115 R4-2, with a sent draft (R4-1): `T` keeps 32 hand-backs not
/// sent (each of 16 notes' text and title). Mid-turn, the session on screen hands back
/// p's skip of `fix` from its draft (X), and follows to `T`, X in the
/// slot: 33 kept, all recoverable. The engine takes X in: 32 must stay,
/// and X is the one settled, but its draft draws until the board holds
/// it, so X stays: 33, its draft `IN THE CHAT`, through its row landing
/// before the board's job. The board holds it: the draft goes, and X with
/// it (32), the 32 as they were.
#[gpui_kit::test]
fn a_sent_drafts_entry_stays_past_the_cap_until_the_board_holds_it(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, notes_and_plan());
    let p = row("p");
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    let n = bm::CAP;
    for k in 0..n / 2 {
        let of = tag_of(cx, &view, &format!("m{k}"));
        for path in ["text", "title"] {
            let x = memo_hand_back(cx, &view, &t, &m_edit(&of, k, path, &format!("New {k}")));
            memo_refused(cx, &view, &t, &x);
        }
    }
    turn(cx, w, &view);
    take_and(cx, w, &view, &["x"]);
    press(cx, w, "enter");
    let x = last(cx, &view);
    assert!(x.busy && x.body.contains("steps.fix.state"), "a steer of p's skip");
    let mut h = vec![user("start")];
    h.extend(notes_and_plan());
    h.push(said_ok());
    attach_streaming(cx, w, &view, &t, &h, Some(&x.text));
    assert_eq!(sid(cx, &view), t, "followed");
    let first = all(cx, &view, &t);
    assert_eq!(first.len(), n + 1, "33 kept");
    assert!(first.iter().all(recoverable), "all recoverable");
    assert_eq!(first.iter().find(|e| e.1 == x.body).map(|e| e.2), Some(M::Queued), "X queued");
    delivered(cx, w, &view, &x.text);
    let now = all(cx, &view, &t);
    assert_eq!(now.iter().find(|e| e.1 == x.body).map(|e| e.2), Some(M::InChat), "X in the chat: the one settled");
    assert_eq!(now.len(), n + 1, "33: its draft draws, so it stays");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")), "its draft draws, in the chat");
    assert!(lands_before_the_board(cx, &view, vec![user(&x.text), said_ok()], "p", 3), "its row shows, the board stalls: it draws on");
    assert_eq!(all(cx, &view, &t).len(), n + 1, "and X stays");
    board(cx, w, &view);
    wait(cx, w, &view, 300);
    assert!(the_draft(cx, &view, "p").is_none(), "the board holds it: it goes");
    let now = all(cx, &view, &t);
    assert_eq!(now.len(), n, "and X with it: 32");
    assert_eq!(now, first.iter().filter(|e| e.1 != x.body).cloned().collect::<Vec<_>>(), "the 32 as they were");
}

/// Shady #115 R4-1/R4-2, between frames: a send pins its entry at once,
/// not at the next frame. In one update, with no frame between: mid-turn,
/// p's skip of `fix` is handed back from its draft (X); the engine echoes
/// it and takes it in; and the session follows to `T` (its history with
/// X's row), which keeps 32 not sent (16 notes' text and title). The
/// follow keeps 33: X is the one settled, but its draft draws until the
/// board holds it, so X stays, and so does the draft. The board holds it:
/// the draft goes, X with it (32).
#[gpui_kit::test]
fn nothing_between_a_send_and_the_next_frame_takes_a_sent_drafts_entry(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, notes_and_plan());
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    let n = bm::CAP;
    for k in 0..n / 2 {
        let of = tag_of(cx, &view, &format!("m{k}"));
        for path in ["text", "title"] {
            let x = memo_hand_back(cx, &view, &t, &m_edit(&of, k, path, &format!("New {k}")));
            memo_refused(cx, &view, &t, &x);
        }
    }
    turn(cx, w, &view);
    take_and(cx, w, &view, &["x"]);
    let mut h = vec![user("start")];
    h.extend(notes_and_plan());
    h.push(said_ok());
    let (seq, _) = attachment(cx, &view);
    let p = cards_spec::block::Ref::parse("p").unwrap();
    let x = view.update(cx, |v, cx| {
        v.edit_hand_back(cx).expect("handed back");
        let x = v.edit_sends.last().cloned().expect("sent");
        let events = [
            json!({"ev": "steered", "text": x.text, "delivered": false}),
            json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": x.text}}),
        ];
        let batch = events
            .into_iter()
            .map(|e| {
                let ev = synaps_client::protocol::decode_event(&e).unwrap_or_else(|err| panic!("{err}: {e}"));
                synaps_client::Event::session(seq, s.clone(), 0, ev, std::sync::Arc::new(e))
            })
            .collect();
        v.apply_batch(batch, cx);
        let of = |v: &AppView, s: &str| v.model.memos.edits.entries(s).into_iter().find(|(_, e)| e.text == x.body).map(|(_, e)| e.state);
        assert_eq!(of(v, &s), Some(M::InChat), "taken in, before any frame");
        h.push(user(&x.text));
        let frame = json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared", "streaming": true,
            "meta": {"id": t, "model": "m", "lifecycle": "live"},
            "conversation": {"messages_len": h.len(), "api_messages": h, "queued_message": null}});
        let Ok(synaps_client::protocol::DaemonFrame::Attached(attached)) = synaps_client::protocol::decode_frame(&frame.to_string()) else {
            panic!("an attach frame")
        };
        v.apply_batch(
            vec![synaps_client::Event::Attached { attach_seq: seq, attached, mode: synaps_client::AttachMode::Mirror, reconnect: false }],
            cx,
        );
        // The frame: the follow, then the drafts judged.
        v.sync_drafts(cx);
        assert_eq!(v.model.memos.edits.entries(&t).len(), n + 1, "33: X settled, but its draft draws, so it stays");
        assert_eq!(of(v, &t), Some(M::InChat));
        assert!(v.block_drafts.of(&t).any(|d| d.id == p && d.sent.is_some()), "the draft draws on");
        x
    });
    assert!(x.busy, "a steer");
    assert_eq!(sid(cx, &view), t, "followed");
    board(cx, w, &view);
    wait(cx, w, &view, 300);
    assert!(the_draft(cx, &view, "p").is_none(), "the board holds it: it goes");
    assert_eq!(all(cx, &view, &t).len(), n, "and X with it: 32");
}

// ── R5-1: B4's own eviction spares what a sent draft owns ───────────────

/// What a hand-back that needs B4 to evict, in a memo whose settled
/// entries a sent draft owns, says.
const DRAWN_FULL: &str = "32 edits kept · waiting for the board to read what's in the chat";

/// 16 notes `m0`…`m15`, then plans p and q (each `fix`, `test`, `deploy`).
fn notes_and_plans() -> Vec<Value> {
    let steps = json!([{"id":"fix","label":"Fix","state":"todo"},{"id":"test","label":"Test","state":"todo"},
        {"id":"deploy","label":"Deploy","state":"todo"}]);
    let mut h: Vec<Value> = call("toolu_m0", (0..16).map(put).collect()).into();
    h.extend(call(
        "toolu_p",
        json!([{"op":"put","id":"p","kind":"plan","title":"Close the race","body":{"steps":steps}},
            {"op":"put","id":"q","kind":"plan","title":"Ship it","body":{"steps":steps}}]),
    ));
    h
}

/// [`notes_and_plans`], whole, as [`settled_with`] holds it.
fn notes_and_plans_history() -> Vec<Value> {
    let mut h = vec![user("start")];
    h.extend(notes_and_plans());
    h.push(said_ok());
    h
}

/// `session` keeps 31 hand-backs not sent, in one memo: m0…m15's text,
/// m0…m14's title.
fn refused_31(cx: &mut TestAppContext, view: &Entity<AppView>, session: &str) {
    for k in 0..16 {
        let of = tag_of(cx, view, &format!("m{k}"));
        for path in ["text", "title"].into_iter().filter(|p| k < 15 || *p == "text") {
            let x = memo_hand_back(cx, view, session, &m_edit(&of, k, path, &format!("New {k}")));
            memo_refused(cx, view, session, &x);
        }
    }
}

/// Mid-turn, p's `fix` skipped and handed back from its draft: X, a steer.
fn x_from_ps_draft(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> crate::handback::EditOut {
    turn(cx, w, view);
    walk_take(cx, w, view, 1);
    press(cx, w, "x");
    press(cx, w, "enter");
    let x = last(cx, view);
    assert!(x.busy && x.body.starts_with("[block p ") && x.body.contains("steps.fix.state"), "a steer of p's skip: {}", x.body);
    assert!(the_draft(cx, view, "p").is_some_and(|d| d.0.as_deref() == Some(x.body.as_str())), "its draft draws, sent");
    x
}

/// q taken, its `fix` skipped, and Enter on its draft.
fn hand_back_q(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    walk_take(cx, w, view, 0);
    assert!(the_draft(cx, view, "q").is_some(), "q taken");
    press(cx, w, "x");
    press(cx, w, "enter");
}

/// Shady #115 R5-1 (P2), one memo: the session on screen keeps 31
/// hand-backs not sent (16 notes' text, 15 notes' title). Mid-turn, p's
/// skip of `fix` is handed back from its draft (X), the memo's 32nd. The
/// engine takes X in; no row shows it: X is the memo's one settled
/// entry, and its draft draws until the board holds it. q's skip of
/// `fix`, disjoint, would have B4 evict X for room: it is refused, saying
/// why, and nothing goes. X keeps its entry, its draft, header and
/// footer; p takes no new hold, and X went once. Its row lands, the
/// board's job for it hasn't: q's is still refused, and the draft still
/// draws. The board holds it: the draft goes, and then q's goes, B4
/// evicting X, the memo kept at 32.
#[gpui_kit::test]
fn a_full_memo_keeps_a_sent_drafts_entry_from_a_new_hand_back(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, notes_and_plans());
    let p = row("p");
    let s = sid(cx, &view);
    refused_31(cx, &view, &s);
    let x = x_from_ps_draft(cx, w, &view);
    press(cx, w, "escape");
    press(cx, w, "escape");
    heard(
        cx,
        w,
        &view,
        vec![
            json!({"ev": "steered", "text": x.text, "delivered": false}),
            json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": x.text}}),
        ],
    );
    wait(cx, w, &view, 300);
    let first = all(cx, &view, &s);
    assert_eq!(first.len(), bm::CAP, "one memo, full: {}", first.len());
    let ours = first.iter().find(|e| e.1 == x.body).map(|e| e.0).expect("X kept");
    assert_eq!(first.iter().filter(|e| !recoverable(e)).map(|e| e.0).collect::<Vec<_>>(), [ours], "X in the chat, the one settled");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")), "its draft draws, in the chat");
    // q's skip, disjoint: B4 would evict X.
    hand_back_q(cx, w, &view);
    assert_eq!(all(cx, &view, &s), first, "X stays, by its id, and nothing else moved");
    assert_eq!(sends(cx, &view).len(), 1, "q's went nowhere");
    assert!(footer(cx, w, "q", DRAWN_FULL), "q's says why");
    press(cx, w, "escape");
    press(cx, w, "escape");
    assert!(the_draft(cx, &view, "p").is_some_and(|d| d.0.as_deref() == Some(x.body.as_str())), "X's draft draws on");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")), "its header");
    assert!(footer(cx, w, "p", "in the chat"), "its footer");
    // One edit in flight for p: no new hold, no second X.
    walk_take(cx, w, &view, 1);
    assert!(footer(cx, w, "p", SENDING), "p takes no new hold");
    press(cx, w, "enter");
    press(cx, w, "escape");
    press(cx, w, "escape");
    assert_eq!(sends(cx, &view).iter().filter(|o| o.body == x.body).count(), 1, "X went once");
    // Its row lands; the board's job for it hasn't.
    assert!(lands_before_the_board(cx, &view, vec![user(&x.text), said_ok()], "p", 3), "its row shows, the board stalls: it draws on");
    assert!(all(cx, &view, &s).iter().any(|e| e.0 == ours), "X stays");
    // The board holds it: the draft goes, and q's has room.
    board(cx, w, &view);
    wait(cx, w, &view, 300);
    assert!(the_draft(cx, &view, "p").is_none(), "the board holds it: it goes");
    assert!(all(cx, &view, &s).iter().any(|e| e.0 == ours), "X stays, settled, while nothing needs its room");
    hand_back_q(cx, w, &view);
    assert_eq!(sends(cx, &view).len(), 2, "q's goes");
    assert!(last(cx, &view).body.starts_with("[block q "), "{}", last(cx, &view).body);
    let now = all(cx, &view, &s);
    assert!(now.iter().all(|e| e.0 != ours), "B4 evicted X");
    assert_eq!(now.len(), bm::CAP, "the memo at 32");
    assert_eq!(sends(cx, &view).iter().filter(|o| o.body == x.body).count(), 1, "X went once");
}

/// Shady #115 R5-1 (P2), through another memo: the session on screen
/// keeps 31 hand-backs not sent; mid-turn, p's skip of `fix` is handed
/// back from its draft (X), its memo's 32nd. `T` keeps a skip of q's
/// `fix`, not sent. The session follows to `T`, X in the slot: X's memo
/// is `T`'s second (33 kept). The engine takes X in, no row showing it.
/// q's skip, from its draft, goes into `T`'s own memo (it keeps q's) and
/// leaves X's to B4's reading of it there, which would evict X for room:
/// it is refused, saying why, and nothing goes. X keeps its entry and
/// its draft. Its row lands, the board's job for it hasn't: still
/// refused, still drawing. The board holds it: the draft goes, then q's
/// goes, X evicted from its memo, the session kept at 32.
#[gpui_kit::test]
fn a_full_memo_a_follow_brought_keeps_a_sent_drafts_entry_from_a_new_hand_back(cx: &mut TestAppContext) {
    let (w, view) = settled_with(cx, notes_and_plans());
    let p = row("p");
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    refused_31(cx, &view, &s);
    let of = tag_of(cx, &view, "q");
    let y = memo_hand_back(
        cx,
        &view,
        &t,
        &format!("[block q edited r1] Ship it → skip fix\n{{\"of\":\"{of}\",\"set\":{{\"steps.fix.state\":\"skipped\"}}}}"),
    );
    memo_refused(cx, &view, &t, &y);
    let x = x_from_ps_draft(cx, w, &view);
    press(cx, w, "escape");
    press(cx, w, "escape");
    attach_streaming(cx, w, &view, &t, &notes_and_plans_history(), Some(&x.text));
    assert_eq!(sid(cx, &view), t, "followed");
    delivered(cx, w, &view, &x.text);
    let first = all(cx, &view, &t);
    assert_eq!(first.len(), bm::CAP + 1, "33 kept: {}", first.len());
    let ours = first.iter().find(|e| e.1 == x.body).map(|e| e.0).expect("X kept");
    assert_eq!(first.iter().filter(|e| !recoverable(e)).map(|e| e.0).collect::<Vec<_>>(), [ours], "X in the chat, the one settled");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")), "its draft draws, in the chat");
    // q's skip: into T's memo; B4's reading of it in X's would evict X.
    hand_back_q(cx, w, &view);
    assert_eq!(all(cx, &view, &t), first, "X stays, by its id, and nothing else moved");
    assert_eq!(sends(cx, &view).len(), 1, "q's went nowhere");
    assert!(footer(cx, w, "q", DRAWN_FULL), "q's says why");
    press(cx, w, "escape");
    press(cx, w, "escape");
    assert!(the_draft(cx, &view, "p").is_some_and(|d| d.0.as_deref() == Some(x.body.as_str())), "X's draft draws on");
    assert!(has(cx, w, format!("draft-head {p} IN THE CHAT · r1")), "its header");
    assert!(footer(cx, w, "p", "in the chat"), "its footer");
    assert!(lands_before_the_board(cx, &view, vec![user(&x.text), said_ok()], "p", 3), "its row shows, the board stalls: it draws on");
    assert!(all(cx, &view, &t).iter().any(|e| e.0 == ours), "X stays");
    board(cx, w, &view);
    wait(cx, w, &view, 300);
    assert!(the_draft(cx, &view, "p").is_none(), "the board holds it: it goes");
    hand_back_q(cx, w, &view);
    assert_eq!(sends(cx, &view).len(), 2, "q's goes");
    assert!(last(cx, &view).body.starts_with("[block q "), "{}", last(cx, &view).body);
    let now = all(cx, &view, &t);
    assert!(now.iter().all(|e| e.0 != ours), "X evicted from its memo");
    assert_eq!(now.len(), bm::CAP, "the session at 32: {now:?}");
    assert_eq!(sends(cx, &view).iter().filter(|o| o.body == x.body).count(), 1, "X went once");
}
