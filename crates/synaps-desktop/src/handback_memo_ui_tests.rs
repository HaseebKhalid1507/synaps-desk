//! D8b's window tests for Shady #115 round 3 (synaps-cards `docs/blocks.md`
//! v1.3 §1.8, §3.7): a session's memos act as one, however many a follow
//! left it.
//!
//! The list: a followed duplicate's Discard removes the line clicked and
//! never the other's flight, two not-confirmed duplicates each Resend and
//! Discard their own, and an ended block's duplicates in the dock each
//! keep their own buttons (R3-1); a covering hand-back retires what it
//! covers in every memo of the session, a stopped connection none (R3-2);
//! 16 and 16 entries followed together are the session's 32: a disjoint
//! hand-back is refused by its button and at the wire, a covering one
//! makes its own room (R3-3).
//!
//! The entries are read through what both shapes of the memos' list give
//! ([`Ent`]), so this file runs, unchanged, on the code before the fix.

use cards_spec::memo::State as M;
use cards_spec::memo::block as bm;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::{Value, json};

use super::answer_tests::{has, heard};
use super::blocks_ui_tests::{bounds, turn};
use super::drafts_ui_tests::{footer, row, walk_take};
use super::handback_edge_ui_tests::{attach, kept, memo_hand_back, memo_refused, note_edit, waits};
use super::handback_ui_tests::{
    agent, button, idle, lands, last, notice_of_waits, planned, planned_history, refused, release, retitle_note, sends, sid, state, tag,
    take_and, the_draft,
};
use super::keys_tests::press;
use super::walk_tests::{call, said_ok, settled_with, user};
use crate::app::AppView;
use crate::handback::SENDING;

/// One of the memos' entries, as their list gives it: an entry, or an
/// entry with its id.
trait Ent {
    fn e(&self) -> &bm::Entry;
}

impl Ent for &bm::Entry {
    fn e(&self) -> &bm::Entry {
        self
    }
}

impl<T> Ent for (T, &bm::Entry) {
    fn e(&self) -> &bm::Entry {
        self.1
    }
}

/// What the memos' list gives, whichever shape it comes in (a list of
/// entries with their ids; before round 3, an iterator of entries): round
/// 3's tests run on the code before it too.
fn each<I: IntoIterator>(i: I) -> I::IntoIter {
    i.into_iter()
}

/// The states of `session`'s entries whose text is `body`, oldest first
/// within each memo.
fn states(cx: &mut TestAppContext, view: &Entity<AppView>, session: &str, body: &str) -> Vec<M> {
    view.read_with(cx, |v, _| {
        let all = each(v.model.memos.edits.entries(session));
        all.filter_map(|x| (x.e().text == body).then_some(x.e().state)).collect()
    })
}

/// Whether `session`'s entry of `body` (the only one of its text) was
/// retired, and how.
fn retired(cx: &mut TestAppContext, view: &Entity<AppView>, session: &str, body: &str) -> Option<Option<bm::Retired>> {
    view.read_with(cx, |v, _| v.model.memos.edits.get(session, body).map(|e| e.retired))
}

/// The buttons `sel` names that are drawn: the newest line's (`sel`
/// alone) and each older one's (`sel` and its key), whichever way a key
/// is made (an entry's id; before round 3, a hash of its text).
fn drawn_buttons(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &str, bodies: &[&str]) -> Vec<String> {
    let keys: Vec<u64> = (0..256).chain(bodies.iter().map(|b| crate::blocks::hash_of(b) & 0xffff_ffff)).collect();
    let mut out = Vec::new();
    for s in std::iter::once(sel.to_string()).chain(keys.iter().map(|k| format!("{sel} {k}"))) {
        if has(cx, w, s.clone()) && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Which of `buttons` is drawn on line `line` (its row's bounds).
fn on_line(cx: &mut TestAppContext, w: AnyWindowHandle, line: String, buttons: &[String]) -> Option<String> {
    let l = bounds(cx, w, line.clone()).unwrap_or_else(|| panic!("{line} drawn"));
    buttons.iter().find(|b| bounds(cx, w, (*b).clone()).is_some_and(|x| l.contains(&x.center()))).cloned()
}

fn in_flight(st: Option<M>) -> bool {
    matches!(st, Some(M::Held | M::Queued | M::Checking | M::Sending))
}

/// A steer of p's `fix` skipped on the session on screen, then `T` (the
/// same conversation, copied history) handed back the very same text and
/// was refused it; then the session follows to `T`, ours in its slot. T
/// keeps both: ours in flight, its own not sent.
fn followed_twins(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> (String, crate::handback::EditOut) {
    let s = sid(cx, view);
    let t = format!("{s}-t");
    turn(cx, w, view);
    take_and(cx, w, view, &["x"]);
    press(cx, w, "enter");
    let ours = last(cx, view);
    assert!(ours.busy, "a steer");
    let theirs = memo_hand_back(cx, view, &t, &ours.body);
    assert_eq!(theirs, ours.body, "byte-identical");
    memo_refused(cx, view, &t, &theirs);
    attach(cx, w, view, &t, &planned_history(), Some(&ours.text));
    assert_eq!(sid(cx, view), t, "followed");
    let st = states(cx, view, &t, &ours.body);
    assert_eq!(st.len(), 2, "both kept: {st:?}");
    assert!(st.contains(&M::NotSent) && st.iter().any(|s| in_flight(Some(*s))), "T's not sent, ours in flight: {st:?}");
    (t, ours)
}

// ── R3-1: an action is its own entry's ─────────────────────────────────

/// Shady #115 R3-1 (P1): two entries of one text in a session's two
/// memos, ours queued (its Retry, a steer: no draft draws over p, its
/// lines do) and T's own not sent. T's line has Discard (ours, in flight,
/// has none); clicking it removes T's entry only: ours is still in
/// flight, and nothing else of p goes (no Retry, no Resend, no new
/// hand-back) until it is in the chat.
#[gpui_kit::test]
fn a_followed_duplicates_discard_removes_the_line_clicked_never_the_flight(cx: &mut TestAppContext) {
    let (w, view) = planned(cx);
    let p = row("p");
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    take_and(cx, w, &view, &["x"]);
    press(cx, w, "enter");
    let body = last(cx, &view).body;
    refused(cx, w, &view, "busy");
    assert!(the_draft(cx, &view, "p").is_none(), "not sent: its draft went, its entry offers Retry");
    turn(cx, w, &view);
    button(cx, w, format!("edit-button {p} Retry"));
    let ours = last(cx, &view);
    assert!(ours.busy && ours.body == body, "the Retry, a steer");
    let theirs = memo_hand_back(cx, &view, &t, &body);
    assert_eq!(theirs, body, "byte-identical");
    memo_refused(cx, &view, &t, &theirs);
    attach(cx, w, &view, &t, &planned_history(), Some(&ours.text));
    assert_eq!(sid(cx, &view), t, "followed");
    let st = states(cx, &view, &t, &body);
    assert!(st.len() == 2 && st.contains(&M::NotSent) && st.iter().any(|s| in_flight(Some(*s))), "T's not sent, ours in flight: {st:?}");
    let discard = drawn_buttons(cx, w, &format!("edit-button {p} Discard"), &[&body]);
    assert_eq!(discard.len(), 1, "one line may be discarded: T's, not in flight: {discard:?}");
    let line = format!("edit-delivery {p} hand-back not sent · Not sent: busy");
    assert_eq!(on_line(cx, w, line, &discard).as_ref(), discard.first(), "its button is on T's line");
    let before = sends(cx, &view).len();
    button(cx, w, discard[0].clone());
    let st = states(cx, &view, &t, &body);
    assert_eq!(st.len(), 1, "one entry went: {st:?}");
    assert!(in_flight(st.first().copied()), "the line clicked went; ours is still in flight: {st:?}");
    for what in ["Retry", "Resend", "Discard"] {
        assert!(drawn_buttons(cx, w, &format!("edit-button {p} {what}"), &[&body]).is_empty(), "no {what} on p while ours is out");
    }
    walk_take(cx, w, &view, 0);
    assert!(has(cx, w, format!("block-says {p} {SENDING}")), "one in flight: no new hold, the block says why");
    press(cx, w, "escape");
    assert_eq!(sends(cx, &view).len(), before, "nothing else of p went");
    // Ours lands: in the chat; p takes a hand-back again.
    heard(cx, w, &view, vec![json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": ours.text}})]);
    lands(cx, w, &view, vec![user(&ours.text), said_ok()]);
    idle(cx, w, &view);
    assert_eq!(states(cx, &view, &t, &body), [M::InChat], "ours, in the chat");
    take_and(cx, w, &view, &["j", "x"]);
    press(cx, w, "enter");
    assert_eq!(sends(cx, &view).len(), before + 1, "settled: p's next hand-back goes");
}

/// Shady #115 R3-1: two not-confirmed entries of one text in a session's
/// two memos: two lines, each with buttons of its own. The older line's
/// Resend sends its entry, and the other stays not confirmed; then the
/// other's Discard removes it, never the one now sending.
#[gpui_kit::test]
fn not_confirmed_duplicates_each_resend_and_discard_their_own(cx: &mut TestAppContext) {
    let (w, view) = planned(cx);
    let p = row("p");
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    turn(cx, w, &view);
    take_and(cx, w, &view, &["x"]);
    press(cx, w, "enter");
    let ours = last(cx, &view);
    heard(cx, w, &view, vec![json!({"ev": "steered", "text": ours.text, "delivered": true})]);
    heard(cx, w, &view, vec![json!({"ev": "dequeued", "text": ours.text})]);
    idle(cx, w, &view);
    assert_eq!(state(cx, &view, &ours.body), Some(M::Unconfirmed));
    let theirs = memo_hand_back(cx, &view, &t, &ours.body);
    view.update(cx, |v, _| {
        let e = &mut v.model.memos.edits;
        e.on(&t, cards_spec::memo::Event::Echo { text: &theirs, driver: false }, std::time::Instant::now());
        e.on(&t, cards_spec::memo::Event::Dequeued { text: &theirs }, std::time::Instant::now());
    });
    attach(cx, w, &view, &t, &planned_history(), None);
    assert_eq!(sid(cx, &view), t, "followed");
    assert_eq!(states(cx, &view, &t, &ours.body), [M::Unconfirmed; 2], "two, not confirmed");
    let resend = drawn_buttons(cx, w, &format!("edit-button {p} Resend"), &[&ours.body]);
    assert_eq!(resend.len(), 2, "each line its own Resend: {resend:?}");
    let before = sends(cx, &view).len();
    let keyed = resend.iter().find(|b| b.as_str() != format!("edit-button {p} Resend")).cloned().expect("the older line's");
    button(cx, w, keyed);
    assert_eq!(sends(cx, &view).len(), before + 1, "one Resend went");
    let mut st = states(cx, &view, &t, &ours.body);
    st.sort_by_key(|s| format!("{s:?}"));
    assert_eq!(st, [M::Sending, M::Unconfirmed], "its own entry sends; the other's as it was");
    let discard = drawn_buttons(cx, w, &format!("edit-button {p} Discard"), &[&ours.body]);
    assert_eq!(discard, [format!("edit-button {p} Discard")], "the older line's own entry went out: only the newer line keeps its Discard");
    button(cx, w, discard[0].clone());
    assert_eq!(states(cx, &view, &t, &ours.body), [M::Sending], "the one not in flight went, the one sending stays");
}

/// Shady #115 R3-1: p removed while its two entries of one text say
/// something (ours queued, T's not sent): the drafts dock lists both, each
/// with its own buttons, and T's Discard removes T's entry only.
#[gpui_kit::test]
fn an_ended_blocks_duplicates_in_the_dock_each_have_their_own_buttons(cx: &mut TestAppContext) {
    let (w, view) = planned(cx);
    let (t, ours) = followed_twins(cx, w, &view);
    lands(cx, w, &view, agent("toolu_rm", json!([{"op":"remove","id":"p"}])));
    let discard = drawn_buttons(cx, w, "dock-button Discard hand-back", &[&ours.body]);
    assert_eq!(discard.len(), 2, "each line its own Discard: {discard:?}");
    let line = "dock-hand-back hand-back of p r1 · hand-back not sent · Not sent: busy".to_string();
    let theirs = on_line(cx, w, line, &discard).expect("T's line has its Discard");
    button(cx, w, theirs);
    let st = states(cx, &view, &t, &ours.body);
    assert!(st.len() == 1 && st[0] != M::NotSent, "T's went, ours stays: {st:?}");
}

// ── R3-2: covering is the session's ────────────────────────────────────

/// The note `n` retitled `title`, an edit of incarnation `of`.
fn title_edit(of: &str, title: &str) -> String {
    format!("[block n edited r1] Root cause → retitle\n{{\"of\":\"{of}\",\"set\":{{\"title\":\"{title}\"}}}}")
}

/// Shady #115 R3-2 (P2): T keeps a retitle of `n` not sent, and the
/// session on screen another, with a disjoint edit of n's text, all not
/// sent; it follows to T. A retitle with the connection stopped retires
/// nothing; sent, it covers both retitles, in both memos: retired, no
/// Retry or Resend. Refused, it alone is not sent beside the disjoint one,
/// which stays recoverable.
#[gpui_kit::test]
fn a_covering_hand_back_retires_what_it_covers_in_every_memo(cx: &mut TestAppContext) {
    let (w, view) = planned(cx);
    let n = row("n");
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    let of_n = tag(cx, &view, "n");
    let a = memo_hand_back(cx, &view, &t, &title_edit(&of_n, "Cause A"));
    memo_refused(cx, &view, &t, &a);
    let b = memo_hand_back(cx, &view, &s, &title_edit(&of_n, "Cause B"));
    memo_refused(cx, &view, &s, &b);
    let c = memo_hand_back(cx, &view, &s, &note_edit(&of_n, 0));
    memo_refused(cx, &view, &s, &c);
    attach(cx, w, &view, &t, &planned_history(), None);
    assert_eq!(sid(cx, &view), t, "followed");
    let all = |cx: &mut TestAppContext| [&a, &b, &c].map(|x| (states(cx, &view, &t, x), retired(cx, &view, &t, x)));
    let kept_as_they_were = [(vec![M::NotSent], Some(None)), (vec![M::NotSent], Some(None)), (vec![M::NotSent], Some(None))];
    assert_eq!(all(cx), kept_as_they_were, "the three, not sent");
    let client = view.update(cx, |v, _| v.client.take());
    retitle_note(cx, w, &view, "Cause C");
    assert!(sends(cx, &view).is_empty(), "the connection stopped: nothing went");
    assert_eq!(all(cx), kept_as_they_were, "and nothing was retired");
    view.update(cx, |v, _| v.client = client);
    press(cx, w, "escape");
    press(cx, w, "escape");
    retitle_note(cx, w, &view, "Cause C");
    let new = last(cx, &view).body;
    assert!(new.contains("\"title\":\"Cause C\""), "the retitle went: {new}");
    let covered = [
        (vec![M::NotSent], Some(Some(bm::Retired::Here))),
        (vec![M::NotSent], Some(Some(bm::Retired::Here))),
        (vec![M::NotSent], Some(None)),
    ];
    assert_eq!(all(cx), covered, "both retitles covered, whichever memo kept each; the disjoint one as it was");
    refused(cx, w, &view, "busy");
    assert_eq!(state(cx, &view, &new), Some(M::NotSent), "refused: the new one not sent");
    assert_eq!(all(cx), covered, "the covered stay retired");
    let retry = drawn_buttons(cx, w, &format!("edit-button {n} Retry"), &[&a, &b, &c, &new]);
    assert_eq!(retry.len(), 2, "Retry on the new one and the disjoint one only: {retry:?}");
    for (x, words) in [(&new, "hand-back not sent · Not sent: busy"), (&c, "hand-back not sent · Not sent: busy")] {
        assert_eq!(state(cx, &view, x), Some(M::NotSent), "{words}");
    }
}

// ── R3-3: the cap is the session's ─────────────────────────────────────

/// The history of sixteen notes `m0`…`m15`, then [`planned_history`]'s
/// `n` and `p`.
fn many_history() -> Vec<Value> {
    let notes: Vec<Value> = (0..16)
        .map(|k| json!({"op":"put","id":format!("m{k}"),"kind":"note","title":format!("Note {k}"),"body":{"text":format!("Text {k}")}}))
        .collect();
    let mut h = vec![user("start")];
    h.extend(call("toolu_m", Value::Array(notes)));
    h.extend(planned_history().into_iter().skip(1));
    h
}

/// [`many_history`], settled, the list at its end.
fn many(cx: &mut TestAppContext) -> super::handback_ui_tests::W {
    let mut h = many_history();
    h.remove(0);
    h.pop();
    settled_with(cx, h)
}

/// Block `name`'s incarnation on the drawn board (its rows, as the memo
/// reads it, when none is kept).
fn board_tag(cx: &mut TestAppContext, view: &Entity<AppView>, name: &str) -> String {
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

/// Note `m{k}`'s `path` set, an edit of incarnation `of`.
fn m_edit(of: &str, k: usize, path: &str) -> String {
    format!("[block m{k} edited r1] Note {k} → {path}\n{{\"of\":\"{of}\",\"set\":{{\"{path}\":\"New {k}\"}}}}")
}

/// Shady #115 R3-3 (P2): T keeps 16 hand-backs not sent (each note's
/// text), the session on screen 16 more (15 notes' titles and n's), none
/// covering another; p's skip of `fix` waits for its notices' marks. The
/// session follows to T: 32 that must stay. Once the marks are written the
/// wire refuses p's (full) and nothing goes; its button says so, and Enter
/// sends nothing. A retitle of n covers one of the 32: it makes its own
/// room and goes, the session kept at 32. p's is still refused.
#[gpui_kit::test]
fn sixteen_and_sixteen_followed_are_the_sessions_thirty_two(cx: &mut TestAppContext) {
    let (w, view) = many(cx);
    let s = sid(cx, &view);
    let t = format!("{s}-t");
    for k in 0..16 {
        let of = board_tag(cx, &view, &format!("m{k}"));
        let x = memo_hand_back(cx, &view, &t, &m_edit(&of, k, "text"));
        memo_refused(cx, &view, &t, &x);
    }
    for k in 0..15 {
        let of = board_tag(cx, &view, &format!("m{k}"));
        let x = memo_hand_back(cx, &view, &s, &m_edit(&of, k, "title"));
        memo_refused(cx, &view, &s, &x);
    }
    let of_n = board_tag(cx, &view, "n");
    let nt = memo_hand_back(cx, &view, &s, &title_edit(&of_n, "Cause B"));
    memo_refused(cx, &view, &s, &nt);
    assert_eq!((kept(cx, &view, &s).1, kept(cx, &view, &t).1), (16, 16), "16 and 16, not sent");
    let h = notice_of_waits(cx, w, &view, "m15");
    take_and(cx, w, &view, &["x"]);
    press(cx, w, "enter");
    assert_eq!(waits(cx, &view), 1, "p's waits: the session keeps 16");
    attach(cx, w, &view, &t, &many_history(), None);
    assert_eq!(sid(cx, &view), t, "followed");
    assert_eq!(kept(cx, &view, &t).1, 32, "all 32 kept");
    release(cx, w, &view, h);
    assert!(sends(cx, &view).is_empty(), "the wire refused it: 32 must stay");
    assert_eq!(waits(cx, &view), 0);
    assert!(the_draft(cx, &view, "p").is_some_and(|d| d.0.is_none()), "its draft held again");
    walk_take(cx, w, &view, 0);
    assert!(footer(cx, w, "p", bm::FULL), "its button says why");
    press(cx, w, "enter");
    assert!(sends(cx, &view).is_empty(), "Enter sends nothing");
    press(cx, w, "escape");
    retitle_note(cx, w, &view, "Cause C");
    assert_eq!(sends(cx, &view).len(), 1, "a covering hand-back makes its own room");
    let new = last(cx, &view).body;
    assert!(new.contains("\"title\":\"Cause C\""), "{new}");
    assert_eq!(kept(cx, &view, &t).1, 32, "the session kept at 32");
    assert!(matches!(retired(cx, &view, &t, &nt), None | Some(Some(bm::Retired::Here))), "the one it covered is no longer recoverable");
    walk_take(cx, w, &view, 0);
    assert!(footer(cx, w, "p", bm::FULL), "p's is still refused");
    press(cx, w, "enter");
    assert_eq!(sends(cx, &view).len(), 1, "nothing more went");
}
