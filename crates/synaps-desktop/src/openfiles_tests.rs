//! A window's open files ([`super::OpenFiles`]): fed as the transcript is
//! (an attach, live tool events, appends and replaces), a tab's look at
//! its path, what it holds and lets go, lineages replaced and closed.

use std::collections::HashSet;

use serde_json::{Value, json};
use synaps_client::history::HistoryUpdate;
use synaps_client::protocol::{Attached, DaemonFrame, SessionEvent, decode_event, decode_frame};
use synaps_client::transcript::docs::DocKey;

use super::*;
use crate::tabs::{FileMode, FileTab, Target};
use crate::viewcache::ViewKey;
use crate::wirefiles::{Carried, Kind, Stale, Status};

const CWD: &str = "/w";

fn at(m: u32) -> String {
    format!("2026-12-12T14:{m:02}:00Z")
}

fn attached(session: &str, conversation: &str, history: &[Value], replay: &[Value]) -> Attached {
    let replay: Vec<Value> = replay
        .iter()
        .enumerate()
        .map(|(k, e)| json!({"session_id": session, "seq": 100 + k, "ts": at(30), "event": {"ev": "stream", "event": e}}))
        .collect();
    let a = json!({
        "type": "attached", "client": 2,
        "meta": {"id": session, "name": null, "model": "m", "cwd": CWD, "created_at": at(0), "lifecycle": "live", "clients": 0, "input_owner": null, "busy": true, "journal_id": session},
        "view": {},
        "conversation": {"header": {"id": conversation}, "api_messages": history, "messages_len": history.len(), "tokens": {"input": 0, "output": 0, "cache_read": 0, "cache_creation": 0}, "cost": 0.0, "pending_events_len": 0},
        "streaming": true,
        "replay": replay,
    });
    let DaemonFrame::Attached(a) = decode_frame(&a.to_string()).unwrap() else { panic!() };
    *a
}

fn ev(v: Value) -> SessionEvent {
    decode_event(&json!({"ev": "stream", "event": v})).unwrap()
}

fn write_call(m: u32, id: &str, path: &str, content: &str) -> [Value; 2] {
    [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "write", "input": {"path": path, "content": content}}], "_synaps_at": at(m)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}], "_synaps_at": at(m)}),
    ]
}

fn tab(o: &OpenFiles, session: &str, raw: &str) -> FileTab {
    let lineage = o.lineage(session).expect("folded");
    FileTab {
        lineage,
        target: Target::Path(PathKey::new(CWD, raw)),
        raw: raw.into(),
        mode: FileMode::Source,
        own: false,
        anchor: None,
        col: None,
        sel: None,
    }
}

fn text(o: &OpenFiles, v: &Version) -> String {
    match v.content {
        Content::Kept(id) => o.wire.store.get(id).unwrap().iter().map(|p| p.to_string()).collect(),
        c => panic!("{c:?}"),
    }
}

#[test]
fn an_attach_and_its_appends_are_folded_once() {
    let mut o = OpenFiles::default();
    let first = write_call(1, "w1", "/w/a.rs", "one\n");
    o.attached(&mut attached("s", "c1", &first, &[]));
    let t = tab(&o, "s", "a.rs");
    let look = o.look(1, &t, true);
    assert_eq!((look.now, look.versions), (Now::Current, 1));
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "one\n");
    assert_eq!(o.cwd("s").as_deref(), Some(CWD));
    // An append after what was folded, one overlapping it, one with a gap.
    let second = write_call(2, "w2", "/w/a.rs", "two\n");
    let g0 = o.wire_gen;
    o.history("s", &mut HistoryUpdate::Append { base_len: 2, messages: second.to_vec() }, None);
    assert!(o.wire_gen > g0, "the wire changed");
    let mut both = first.to_vec();
    both.extend(second.clone());
    o.history("s", &mut HistoryUpdate::Append { base_len: 0, messages: both }, None);
    o.history("s", &mut HistoryUpdate::Append { base_len: 9, messages: write_call(9, "w9", "/w/a.rs", "nine\n").to_vec() }, None);
    let look = o.look(1, &t, true);
    assert_eq!(look.versions, 2, "each call once; the gap folded nothing");
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "two\n");
    assert_eq!(o.wire.folded(&t.lineage), Some(4));
}

#[test]
fn live_tool_events_are_folded_and_nothing_else() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &[], &[]));
    let g0 = o.wire_gen;
    o.event("s", &ev(json!({"kind": "llm", "llm": "text_delta", "text": "hi"})), &at(3), None);
    assert_eq!(o.wire_gen, g0, "a text delta isn't the files'");
    o.event(
        "s",
        &ev(json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w1", "input": {"path": "/w/a", "content": "x\n"}})),
        &at(3),
        None,
    );
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "w1", "result": "ok"})), &at(4), None);
    assert_eq!(o.wire_gen, g0 + 2);
    let t = tab(&o, "s", "/w/a");
    let look = o.look(1, &t, false);
    assert_eq!(look.version.map(|v| (v.kind, v.status)), Some((Kind::WritePayload, Status::Latest)));
    // Another session's event, not folded here: nothing.
    o.event("x", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "w1", "result": "ok"})), &at(4), None);
    assert_eq!(o.wire_gen, g0 + 2);
}

/// A replace of the same conversation (retention, a resync) is folded anew
/// in its lineage; another conversation's is a new lineage, and a tab of
/// the old one shows what it last showed, kept, as an older snapshot.
#[test]
fn a_replaced_conversation_is_a_new_lineage_and_its_tabs_keep_what_they_showed() {
    let mut o = OpenFiles::default();
    let first = write_call(1, "w1", "/w/a", "one\n");
    o.attached(&mut attached("s", "c1", &first, &[]));
    let t = tab(&o, "s", "/w/a");
    assert!(o.look(7, &t, true).version.is_some());
    // The same conversation, rewritten: the same lineage.
    o.history("s", &mut HistoryUpdate::Replace { messages: first.to_vec() }, None);
    assert_eq!(o.now(&t.lineage), Now::Current);
    assert_eq!(o.look(7, &t, true).versions, 1);
    // Compacted: another conversation, another lineage.
    o.event("s", &SessionEvent::Conversation { digest: serde_json::from_value(json!({"header": {"id": "c2"}})).unwrap() }, &at(5), None);
    o.history("s", &mut HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] }, None);
    assert_eq!(o.now(&t.lineage), Now::Replaced);
    let look = o.look(7, &t, true);
    assert_eq!((look.now, look.versions), (Now::Replaced, 0));
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "one\n", "kept by its tab: an orphan");
    // Orphans: its own, and the one the rewrite replaced (a file opened
    // this run: kept within `FILE_KEEP_BYTES`).
    assert_eq!(o.wire.store.orphans(), 8);
    // A new tab of the session's lineage now: no version of the path.
    let t2 = tab(&o, "s", "/w/a");
    assert_ne!(t2.lineage, t.lineage);
    assert_eq!(o.look(8, &t2, true).version, None);
    // The tab closed: its orphan may go.
    o.frame(&[(8, true)], &HashSet::new());
    assert_eq!(o.holds(), 0);
}

#[test]
fn a_session_no_longer_listed_is_closed_unless_a_store_holds_it() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    o.look(1, &t, false);
    o.listed(&HashSet::new(), &HashSet::from(["s"]));
    assert_eq!(o.now(&t.lineage), Now::Current, "held: kept");
    o.listed(&HashSet::from(["s"]), &HashSet::new());
    assert_eq!(o.now(&t.lineage), Now::Current, "listed: kept");
    o.listed(&HashSet::new(), &HashSet::new());
    let look = o.look(1, &t, false);
    assert_eq!((look.now, look.version), (Now::Closed, None), "closed: no claim");
}

/// What a tab on screen shows is never evicted; off screen, it's an open
/// tab's (evicted after the rest); closed, it's held no more.
#[test]
fn a_tab_holds_what_it_shows_and_lets_go_when_it_closes() {
    let mut o = OpenFiles::default();
    o.wire.store = crate::wirefiles::SourceStore::with_caps(100, 50, 80);
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", &"a".repeat(60)), &[]));
    let t = tab(&o, "s", "/w/a");
    let id = match o.look(1, &t, true).version.unwrap().content {
        Content::Kept(id) => id,
        c => panic!("{c:?}"),
    };
    // Another session's write that needs its room: refused, never evicting it.
    o.attached(&mut attached("u", "c9", &write_call(2, "w2", "/w/b", &"b".repeat(60)), &[]));
    assert!(o.wire.store.contains(id), "on screen: never evicted");
    let b = tab(&o, "u", "/w/b");
    assert_eq!(
        o.look(2, &b, false).version.map(|v| v.content),
        Some(Content::NotKept(synaps_client::transcript::capture::Refused::NoRoom, 60))
    );
    // Off screen, and closed: what it held may go.
    o.frame(&[(1, false), (2, false)], &HashSet::new());
    assert_eq!(o.holds(), 1);
    o.frame(&[], &HashSet::new());
    assert_eq!(o.holds(), 0);
    o.attached(&mut attached("u", "c9", &write_call(2, "w2", "/w/b", &"b".repeat(60)), &[]));
    assert!(!o.wire.store.contains(id), "let go: evicted for room");
    let look = o.look(2, &b, false);
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "b".repeat(60));
    // What the ledger let go of shows as gone.
    let look = o.look(1, &t, false);
    assert_eq!(look.version.map(|v| v.content), Some(Content::Gone));
}

#[test]
fn a_path_with_only_attempts_shows_the_newest() {
    let mut o = OpenFiles::default();
    let read = [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "r1", "name": "read", "input": {"path": "/w/a"}}], "_synaps_at": at(1)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "r1", "content": "Tool execution failed: No such file or directory"}], "_synaps_at": at(1)}),
    ];
    o.attached(&mut attached("s", "c1", &read, &[]));
    let look = o.look(1, &tab(&o, "s", "/w/a"), true);
    assert_eq!(look.version, None);
    assert!(matches!(look.attempt, Some((_, Attempt::ReadFailed(_)))), "{look:?}");
    // A path never on the wire: nothing.
    let none = o.look(2, &tab(&o, "s", "/w/b"), true);
    assert_eq!((none.version, none.attempt, none.versions), (None, None, 0));
}

#[test]
fn the_sessions_on_screen_are_the_ledgers_live_ones() {
    let mut o = OpenFiles::default();
    o.frame(&[], &HashSet::from([Arc::from("s")]));
    assert_eq!(o.shown_sessions, HashSet::from([Arc::from("s")]));
    o.frame(&[], &HashSet::new());
    assert!(o.shown_sessions.is_empty());
}

fn kept(look: &Look) -> SourceId {
    match look.version.as_ref().map(|v| v.content) {
        Some(Content::Kept(id)) => id,
        c => panic!("{c:?}"),
    }
}

/// A tab's hold on what it shows follows it on and off screen, whether a
/// draw (`look`) or a frame says so, and goes when it closes.
#[test]
fn a_tabs_hold_follows_it_on_and_off_screen() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    let id = kept(&o.look(1, &t, true));
    let tabs = |o: &OpenFiles| o.wire.store.tabs_of(id);
    assert_eq!(tabs(&o), Some((1, 1)), "open, on screen");
    o.look(1, &t, false);
    assert_eq!(tabs(&o), Some((1, 0)), "drawn off screen");
    o.look(1, &t, true);
    assert_eq!(tabs(&o), Some((1, 1)));
    o.frame(&[(1, false)], &HashSet::new());
    assert_eq!(tabs(&o), Some((1, 0)), "a frame: off screen");
    o.frame(&[(1, true)], &HashSet::new());
    assert_eq!(tabs(&o), Some((1, 1)), "a frame: on screen");
    o.frame(&[(1, true)], &HashSet::new());
    assert_eq!(tabs(&o), Some((1, 1)), "the same: no change");
    o.frame(&[], &HashSet::new());
    assert_eq!(tabs(&o), Some((0, 0)), "closed");
}

/// A read whose result isn't recognized shows as it came (Raw): its tab
/// holds that result as it would a version's text.
#[test]
fn an_unrecognized_results_tab_holds_it() {
    let mut o = OpenFiles::default();
    let read = [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "r1", "name": "read", "input": {"path": "/w/a"}}], "_synaps_at": at(1)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "r1", "content": "a hook rewrote this"}], "_synaps_at": at(1)}),
    ];
    o.attached(&mut attached("s", "c1", &read, &[]));
    let look = o.look(1, &tab(&o, "s", "/w/a"), true);
    let Some((_, Attempt::Unrecognized(Payload::Kept(id)))) = look.attempt else { panic!("{look:?}") };
    assert_eq!((look.version, o.holds(), o.wire.store.tabs_of(id)), (None, 1, Some((1, 1))));
}

/// A path's versions are found again only when the wire changed, kept
/// while their lineage is current, and found again after a session that
/// changed them closes.
#[test]
fn versions_are_kept_while_their_lineage_is_current() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    o.look(1, &t, true);
    assert_eq!(o.looked(), 1);
    o.frame(&[(1, true)], &HashSet::new());
    assert_eq!(o.looked(), 1, "current: kept");
    // Replaced (another conversation): its versions go.
    o.attached(&mut attached("s", "c2", &write_call(2, "w2", "/w/b", "two\n"), &[]));
    o.frame(&[(1, true)], &HashSet::new());
    assert_eq!(o.looked(), 0, "replaced: let go");
    // Another session's change on the same endpoint makes it stale; that
    // session closing is a change on the wire: found again.
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    o.attached(&mut attached("u", "c9", &write_call(3, "w9", "/w/a", "nine\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    let before = o.look(1, &t, true).version.unwrap().status;
    assert_eq!(before, o.wire.view_key(&t.lineage, t.path().unwrap()).newest().unwrap().status);
    o.listed(&HashSet::from(["s"]), &HashSet::new());
    let after = o.look(1, &t, true).version.unwrap().status;
    assert_eq!(after, o.wire.view_key(&t.lineage, t.path().unwrap()).newest().unwrap().status, "the wire's, found again");
}

/// The generation a path's versions are found at only goes forward: a
/// change, then sessions closing, never brings back what was found before
/// the change.
#[test]
fn what_was_found_before_a_change_is_never_found_again() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    for u in ["u1", "u2"] {
        o.attached(&mut attached(u, u, &write_call(2, u, "/w/z", "z\n"), &[]));
    }
    let t = tab(&o, "s", "/w/a");
    let v = o.look(1, &t, true).version.unwrap();
    assert_eq!(text(&o, &v), "one\n");
    let call =
        json!({"kind": "llm", "llm": "tool_use", "tool_name": "write", "tool_id": "w2", "input": {"path": "/w/a", "content": "two\n"}});
    o.event("s", &ev(call), &at(3), None);
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "w2", "result": "ok"})), &at(3), None);
    o.listed(&HashSet::from(["s"]), &HashSet::new());
    let v = o.look(1, &t, true).version.unwrap();
    assert_eq!(text(&o, &v), "two\n");
}

/// R178-03 (Shady's repro): another session's change keeps a snapshot
/// stale after that session is gone (closed, no store holding it), and no
/// replay runs through it: an edit after is not built on the old text.
#[test]
fn a_change_by_a_session_gone_stays_known() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a.rs", "x=1\nshared=A\n"), &[]));
    o.attached(&mut attached("u", "c9", &write_call(3, "w9", "/w/a.rs", "x=1\nshared=B\n"), &[]));
    let t = tab(&o, "s", "/w/a.rs");
    let elsewhere = |o: &mut OpenFiles| matches!(o.look(1, &t, true).version.unwrap().status, Status::Stale(Stale::Elsewhere { .. }));
    assert!(elsewhere(&mut o), "changed in another session");
    // B leaves the listing; nothing holds it.
    o.listed(&HashSet::from(["s"]), &HashSet::new());
    assert!(o.lineage("u").is_none());
    assert!(elsewhere(&mut o), "still: B's change is known, whatever B is now");
    // A edits it after: not built on A's old text (B's came between).
    let call = json!({"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": "e1", "input": {"path": "/w/a.rs", "old_string": "x=1", "new_string": "x=2"}});
    o.event("s", &ev(call), &at(5), None);
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "e1", "result": "ok"})), &at(5), None);
    let l = o.look(1, &t, true);
    let v = l.version.unwrap();
    assert_eq!(l.versions, 1, "no version built from A's old text and the edit");
    assert_eq!(
        (text(&o, &v), matches!(v.status, Status::Stale(Stale::Elsewhere { .. }))),
        ("x=1\nshared=A\n".into(), true),
        "the old one, stale"
    );
}

/// A session's history replaced (a summary in place of its calls): its
/// changes stay known to the others; to itself, its own are never
/// "another session's".
#[test]
fn a_replaced_history_keeps_its_changes_known_to_the_others() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("u", "c9", &write_call(1, "w9", "/w/a.rs", "u\n"), &[]));
    o.attached(&mut attached("s", "c1", &write_call(3, "w1", "/w/a.rs", "s\n"), &[]));
    let tu = tab(&o, "u", "/w/a.rs");
    let elsewhere =
        |o: &mut OpenFiles, t: &FileTab| matches!(o.look(1, t, true).version.unwrap().status, Status::Stale(Stale::Elsewhere { .. }));
    assert!(elsewhere(&mut o, &tu));
    o.history("s", &mut HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] }, None);
    assert!(elsewhere(&mut o, &tu), "s's write gone from its index, still known");
    // Alone: s's history replaced by the same calls; its write is its own.
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(3, "w1", "/w/a.rs", "s\n"), &[]));
    o.history("s", &mut HistoryUpdate::Replace { messages: write_call(3, "w1", "/w/a.rs", "s\n").to_vec() }, None);
    let ts = tab(&o, "s", "/w/a.rs");
    let v = o.look(2, &ts, true).version.unwrap();
    assert_eq!((text(&o, &v), v.status), ("s\n".to_string(), Status::Latest));
}

/// What a frame let go of (§9.1's trim after it): a tab closed, a view no
/// tab holds (its source still kept); a frame that lets nothing go says so.
#[test]
fn a_frame_says_whether_it_let_anything_go() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "a\n"), &[]));
    o.attached(&mut attached("u", "c9", &write_call(2, "w2", "/w/b", "b\n"), &[]));
    let kept = |o: &mut OpenFiles, n: u64, t: &FileTab| match o.look(n, t, true).version.unwrap().content {
        Content::Kept(id) => id,
        c => panic!("{c:?}"),
    };
    let (ta, tb) = (tab(&o, "s", "/w/a"), tab(&o, "u", "/w/b"));
    let (a, b) = (kept(&mut o, 1, &ta), kept(&mut o, 2, &tb));
    let view = |o: &mut OpenFiles, source| {
        let key = ViewKey { source, raw: false };
        o.views.layout(key, 64, || crate::filetext::Layout::whole("x\n")).unwrap();
    };
    view(&mut o, a);
    view(&mut o, b);
    assert!(!o.frame(&[(1, true), (2, true)], &HashSet::new()), "nothing let go");
    assert_eq!(o.views.len(), 2);
    // Tab 2 closed: its view goes with it (its source still kept).
    assert!(o.frame(&[(1, true)], &HashSet::new()), "a tab closed");
    assert!(o.wire.store.contains(b), "kept, held by no tab");
    assert_eq!(o.views.len(), 1, "no tab holds its view");
    // A tab closed that had no view: still said.
    kept(&mut o, 3, &tb);
    assert!(o.frame(&[(1, true)], &HashSet::new()), "a tab closed, no view");
    // A view no tab holds, no tab closed: let go, said.
    view(&mut o, b);
    assert!(o.frame(&[(1, true)], &HashSet::new()), "a view let go");
    assert_eq!(o.views.len(), 1);
    assert!(!o.frame(&[(1, true)], &HashSet::new()), "then nothing");
}

/// A session no longer listed: what other tabs show follows the wire at
/// once (its changes now kept as one span: `Wire::closed`), not what was
/// found before.
#[test]
fn a_session_unlisted_is_seen_at_once_by_the_others() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("u", "c9", &write_call(1, "w9", "/w/a.rs", "u\n"), &[]));
    let mut two = write_call(3, "w1", "/w/a.rs", "s\n").to_vec();
    two.extend(write_call(5, "w2", "/w/a.rs", "t\n"));
    o.attached(&mut attached("s", "c1", &two, &[]));
    let tu = tab(&o, "u", "/w/a.rs");
    let status = |o: &mut OpenFiles| o.look(1, &tu, true).version.unwrap().status;
    let fresh = |o: &mut OpenFiles| {
        let l = o.lineage("u").unwrap();
        o.wire.view_key(&l, tu.path().unwrap()).newest().unwrap().status.clone()
    };
    assert_eq!(status(&mut o), fresh(&mut o));
    o.listed(&HashSet::from(["u"]), &HashSet::new());
    let (now, wire) = (status(&mut o), fresh(&mut o));
    assert!(matches!(now, Status::Stale(Stale::Elsewhere { .. })), "{now:?}");
    assert_eq!(now, wire, "what the wire says now");
}

// ── P1c: a tab's last change, a change under way, its path's walk ──────

fn live(o: &mut OpenFiles, id: &str, tool: &str, input: Value, result: Option<&str>, m: u32) {
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_use", "tool_name": tool, "tool_id": id, "input": input})), &at(m), None);
    if let Some(r) = result {
        o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": id, "result": r})), &at(m), None);
    }
}

/// A tab's last change: from the text it showed to the next one (another
/// call's), kept until the one after it (the last only, no baseline) or
/// Mark seen; seen, it stays seen. Only while its lineage is current.
#[test]
fn a_tabs_last_change_is_from_what_it_showed_to_the_next() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    assert_eq!(o.look(1, &t, true).change, None, "nothing shown before it");
    live(&mut o, "w2", "write", json!({"path": "/w/a", "content": "two\n"}), Some("ok"), 2);
    let c = o.look(1, &t, true).change.expect("a change");
    assert_eq!((text(&o, &c.from), text(&o, &c.to)), ("one\n".into(), "two\n".into()));
    assert_eq!(o.look(1, &t, true).change, Some(c.clone()), "kept until the next");
    // Another tab of the path has its own: it showed only `two`.
    assert_eq!(o.look(2, &t, true).change, None);
    live(&mut o, "w3", "write", json!({"path": "/w/a", "content": "three\n"}), Some("ok"), 3);
    let c = o.look(1, &t, true).change.expect("the last");
    assert_eq!((text(&o, &c.from), text(&o, &c.to)), ("two\n".into(), "three\n".into()));
    o.seen(1);
    assert_eq!(o.look(1, &t, true).change, None);
    assert_eq!(o.look(1, &t, true).change, None, "seen stays seen");
    o.seen(99);
    // Only part of the next kept (an excerpt): a change all the same (its
    // tab says it can't be marked).
    o.wire.store.set_payload_max(4);
    live(&mut o, "w4", "write", json!({"path": "/w/a", "content": "a long fourth\n"}), Some("ok"), 4);
    let c = o.look(1, &t, true).change.expect("a change");
    assert_eq!((text(&o, &c.from), c.to.completeness), ("three\n".into(), crate::wirefiles::Completeness::Excerpt));
    // Replaced: no change of it is claimed.
    o.event("s", &SessionEvent::Conversation { digest: serde_json::from_value(json!({"header": {"id": "c2"}})).unwrap() }, &at(6), None);
    o.history("s", &mut HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] }, None);
    assert_eq!(o.look(1, &t, true).change, None);
}

/// A projection withdrawn (its step's order unproved after a second edit
/// landed) shows the version before it again: no change of the file, none
/// claimed.
#[test]
fn a_withdrawn_projection_is_no_change() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "a\nb\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    assert!(o.look(1, &t, true).version.is_some());
    o.event("s", &ev(json!({"kind": "llm", "llm": "response_start"})), &at(2), None);
    for id in ["x", "y"] {
        let (old, new) = if id == "x" { ("a", "A") } else { ("b", "B") };
        let input = json!({"path": "/w/a", "old_string": old, "new_string": new});
        o.event("s", &ev(json!({"kind": "llm", "llm": "tool_use", "tool_name": "edit", "tool_id": id, "input": input})), &at(2), None);
    }
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "x", "result": "ok"})), &at(3), None);
    let look = o.look(1, &t, true);
    assert_eq!(look.version.as_ref().map(|v| v.kind), Some(Kind::EditProjection));
    assert!(look.change.is_some(), "x's projection: a change");
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "y", "result": "ok"})), &at(3), None);
    let look = o.look(1, &t, true);
    assert_eq!(look.version.as_ref().map(|v| v.kind), Some(Kind::WritePayload));
    assert_eq!(look.change, None, "the write again: not a change");
}

/// A change heard live and not yet answered is under way (§8.1), and the
/// look carries its path's calls (Changes lists them).
#[test]
fn a_look_says_a_change_is_under_way_and_carries_the_paths_calls() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    let look = o.look(1, &t, true);
    assert!(!look.changing);
    assert_eq!(look.walk.entries.iter().map(|e| (&*e.call, e.tool)).collect::<Vec<_>>(), [("w1", "write")]);
    live(&mut o, "e1", "edit", json!({"path": "/w/a", "old_string": "one", "new_string": "1"}), None, 2);
    let look = o.look(1, &t, true);
    assert!(look.changing);
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "one\n", "the content as it was");
    assert_eq!(look.walk.entries.len(), 2);
    assert!(Arc::ptr_eq(&look.walk, &o.walk(&t.lineage, t.path().unwrap())), "found once");
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "e1", "result": "ok"})), &at(3), None);
    let look = o.look(1, &t, true);
    assert!(!look.changing);
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "1\n");
    // Replaced: no walk of it.
    o.event("s", &SessionEvent::Conversation { digest: serde_json::from_value(json!({"header": {"id": "c2"}})).unwrap() }, &at(6), None);
    o.history("s", &mut HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] }, None);
    let look = o.look(1, &t, true);
    assert!(look.walk.entries.is_empty() && !look.changing);
}

/// A tab given another file (a click on another path reuses it) keeps
/// nothing of the last: no change from it, and, its lineage replaced, not
/// its version as the new file's.
#[test]
fn a_tab_given_another_file_keeps_nothing_of_the_last() {
    let mut o = OpenFiles::default();
    let mut history = write_call(1, "w1", "/w/a", "one\n").to_vec();
    history.extend(write_call(2, "w2", "/w/b", "bee\n"));
    o.attached(&mut attached("s", "c1", &history, &[]));
    let (a, b) = (tab(&o, "s", "/w/a"), tab(&o, "s", "/w/b"));
    assert!(o.look(1, &a, true).version.is_some());
    let look = o.look(1, &b, true);
    assert_eq!(text(&o, look.version.as_ref().unwrap()), "bee\n");
    assert_eq!(look.change, None, "another file: not a change");
    // A path with no version: replaced, it shows nothing (never a's).
    let c = tab(&o, "s", "/w/c");
    assert!(o.look(1, &a, true).version.is_some());
    assert_eq!(o.look(1, &c, true).version, None);
    o.event("s", &SessionEvent::Conversation { digest: serde_json::from_value(json!({"header": {"id": "c2"}})).unwrap() }, &at(6), None);
    o.history("s", &mut HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "summary"})] }, None);
    let look = o.look(1, &c, true);
    assert_eq!((look.now, look.version), (Now::Replaced, None));
}

/// A read confirmed by a dedupe stub (another call, the same text): no
/// change of the file is claimed.
#[test]
fn a_confirmed_read_is_no_change() {
    let read = |m: u32, id: &str, result: &str| {
        [
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "read", "input": {"path": "/w/a"}}], "_synaps_at": at(m)}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": result}], "_synaps_at": at(m)}),
        ]
    };
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &read(1, "r1", "1\tone\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    assert!(o.look(1, &t, true).version.is_some());
    let (a, b) = synaps_client::transcript::reads::UNCHANGED;
    o.history("s", &mut HistoryUpdate::Append { base_len: 2, messages: read(2, "r2", &format!("{a}r1{b}")).to_vec() }, None);
    let look = o.look(1, &t, true);
    let v = look.version.as_ref().unwrap();
    assert_eq!((v.chain.len(), v.confirmed.is_some()), (2, true), "{v:?}");
    assert_eq!(look.change, None, "the same text, confirmed");
}

// ── Shady round 1 (#180) ─────────────────────────────────────────────

/// The history's copy of the session's write `id` (its input `input`),
/// appended, with its result.
fn corrected(o: &mut OpenFiles, id: &str, input: Value, m: u32) {
    let base_len = o.wire.folded(&o.lineage("s").unwrap()).unwrap() as usize;
    let messages = vec![
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "write", "input": input}], "_synaps_at": at(m)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}], "_synaps_at": at(m)}),
    ];
    o.history("s", &mut HistoryUpdate::Append { base_len, messages }, None);
}

/// Shady R180-04: history correcting the call a tab shows (the same call,
/// another text: a hook rewrote it) is a change of what it shows. A change
/// to it is now to the corrected text; with none (seen, or the tab's first
/// look), it's from what the tab showed to that. Another input with the
/// same text is none.
#[test]
fn a_history_correction_of_what_a_tab_shows_is_a_change_to_it() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/a", "one\n"), &[]));
    let t = tab(&o, "s", "/w/a");
    o.look(1, &t, true);
    o.event("s", &ev(json!({"kind": "llm", "llm": "response_start"})), &at(2), None);
    live(&mut o, "w2", "write", json!({"path": "/w/a", "content": "two\n"}), Some("ok"), 2);
    assert!(o.look(1, &t, true).change.is_some(), "one → two");
    corrected(&mut o, "w2", json!({"path": "/w/a", "content": "three\n"}), 3);
    let look = o.look(1, &t, true);
    let c = look.change.clone().expect("its change, to what it shows");
    assert_eq!((text(&o, &c.from), text(&o, &c.to)), ("one\n".into(), "three\n".into()));
    assert_eq!(Some(&c.to), look.version.as_ref(), "its target is what it draws");
    // Seen, then another write corrected: from what it showed.
    o.seen(1);
    o.event("s", &ev(json!({"kind": "llm", "llm": "response_start"})), &at(4), None);
    live(&mut o, "w3", "write", json!({"path": "/w/a", "content": "four\n"}), Some("ok"), 4);
    assert!(o.look(1, &t, true).change.is_some());
    o.seen(1);
    assert_eq!(o.look(2, &t, true).change, None, "a tab's first look: no change");
    corrected(&mut o, "w3", json!({"path": "/w/a", "content": "five\n"}), 5);
    for tab in [1, 2] {
        let look = o.look(tab, &t, true);
        let c = look.change.clone().unwrap_or_else(|| panic!("tab {tab}: a change"));
        assert_eq!((text(&o, &c.from), text(&o, &c.to)), ("four\n".into(), "five\n".into()), "tab {tab}");
        assert_eq!(Some(&c.to), look.version.as_ref());
    }
    // Another input, the same text: no change.
    o.seen(1);
    o.event("s", &ev(json!({"kind": "llm", "llm": "response_start"})), &at(6), None);
    live(&mut o, "w4", "write", json!({"path": "/w/a", "content": "six\n"}), Some("ok"), 6);
    o.look(1, &t, true);
    o.seen(1);
    corrected(&mut o, "w4", json!({"path": "/w/a", "content": "six\n", "note": "hooked"}), 7);
    let look = o.look(1, &t, true);
    assert_eq!((look.change, text(&o, look.version.as_ref().unwrap())), (None, "six\n".to_string()));
}

// ── P2a: Go To's FILES, transcript links' keys ───────────────────────

/// A read of `path` (`m` minutes in) whose result is `lines` lines from
/// line 1, of `total` (a whole read if they're all).
fn read_call(m: u32, id: &str, path: &str, lines: u32, total: u32) -> [Value; 2] {
    let mut text: String = (1..=lines).map(|n| format!("{n}\tline {n}\n")).collect();
    if lines < total {
        text.push_str(&format!("\n... ({} more lines)", total - lines));
    }
    [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "read", "input": {"path": path}}], "_synaps_at": at(m)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}], "_synaps_at": at(m)}),
    ]
}

/// Every session's paths, one row a path (its newest sighting, whichever
/// session), newest first by time; what each newest content carried.
#[test]
fn go_tos_files_are_every_sessions_paths_newest_first_one_row_a_path() {
    let mut o = OpenFiles::default();
    let mut h = write_call(1, "w1", "/w/old.rs", "x\n").to_vec();
    h.extend(read_call(2, "r0", "/w/empty.rs", 0, 0));
    h.extend(read_call(3, "r1", "/w/part.rs", 2, 10));
    h.extend(read_call(5, "r2", "/w/whole.rs", 3, 3));
    h.extend(write_call(7, "w2", "/w/both.rs", "s\n"));
    o.attached(&mut attached("s", "c1", &h, &[]));
    let mut t = write_call(4, "w3", "/w/both.rs", "t\n").to_vec();
    t.extend(write_call(9, "w4", "/w/newest.rs", "n\n"));
    o.attached(&mut attached("t", "c2", &t, &[]));
    let rows = o.goto_files();
    let got: Vec<(&str, &str, Carried)> = rows.iter().map(|s| (s.key.as_str(), &*s.lineage.session, s.carried)).collect();
    assert_eq!(
        got,
        [
            ("/w/newest.rs", "t", Carried::Complete),
            ("/w/both.rs", "s", Carried::Complete),
            ("/w/whole.rs", "s", Carried::Complete),
            ("/w/part.rs", "s", Carried::Partial),
            ("/w/empty.rs", "s", Carried::Complete),
            ("/w/old.rs", "s", Carried::Complete),
        ]
    );
    assert_eq!(o.goto_made.get(), 1);
    // Asked again, the wire as it was: the same list, not made again.
    assert!(Arc::ptr_eq(&rows, &o.goto_files()));
    assert_eq!(o.goto_made.get(), 1);
    // A failed write carries nothing; the read before it is the newest
    // that carried content.
    let failed = [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": "w5", "name": "write", "input": {"path": "/w/part.rs", "content": "y"}}], "_synaps_at": at(20)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "w5", "content": "Error: denied", "is_error": true}], "_synaps_at": at(20)}),
    ];
    o.history("s", &mut HistoryUpdate::Append { base_len: h.len(), messages: failed.to_vec() }, None);
    let rows = o.goto_files();
    assert_eq!(o.goto_made.get(), 2, "the wire changed: made again");
    assert_eq!((rows[0].key.as_str(), rows[0].carried), ("/w/part.rs", Carried::Partial));
    // A call with no time of its own is as new as the newest before it.
    let mut bare = write_call(0, "w6", "/w/bare.rs", "b\n");
    for m in &mut bare {
        m.as_object_mut().expect("a message").remove("_synaps_at");
    }
    o.history("s", &mut HistoryUpdate::Append { base_len: h.len() + 2, messages: bare.to_vec() }, None);
    assert_eq!(o.goto_files()[0].key.as_str(), "/w/bare.rs");
    // A session closed: its paths go.
    o.listed(&HashSet::from(["s"]), &HashSet::new());
    assert!(o.goto_files().iter().all(|s| &*s.lineage.session == "s"));
}

/// The list is at most GOTO_FILES_MAX rows, the newest; made in one pass.
#[test]
fn go_tos_files_are_bounded_and_made_in_one_pass() {
    let mut o = OpenFiles::default();
    let n = GOTO_FILES_MAX + 300;
    let h: Vec<Value> =
        (0..n).flat_map(|k| write_call(1 + (k / 60) as u32 % 59, &format!("w{k}"), &format!("/w/f{k:05}.rs"), "x\n")).collect();
    o.attached(&mut attached("s", "c1", &h, &[]));
    let t = std::time::Instant::now();
    let rows = o.goto_files();
    let took = t.elapsed();
    eprintln!("GOTO {} paths, {} rows: {:?}", n, rows.len(), took);
    assert_eq!(rows.len(), GOTO_FILES_MAX);
    assert_eq!(rows[0].key.as_str(), format!("/w/f{:05}.rs", n - 1), "the newest first");
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

/// A key is a path the session's index holds a call of, as its calls
/// would spell it; nothing else, no other session's, none once replaced.
#[test]
fn a_key_is_a_path_the_wire_carried_a_call_of() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &write_call(1, "w1", "/w/src/a.rs", "x\n"), &[]));
    o.attached(&mut attached("t", "c2", &write_call(1, "w2", "/w/src/b.rs", "x\n"), &[]));
    assert!(o.is_key("s", "src/a.rs") && o.is_key("s", "/w/src/a.rs") && o.is_key("s", "./src//a.rs"));
    assert!(!o.is_key("s", "src/b.rs"), "another session's");
    assert!(!o.is_key("s", "src/c.rs") && !o.is_key("nobody", "src/a.rs"));
    o.history("s", &mut HistoryUpdate::Replace { messages: Vec::new() }, None);
    assert!(!o.is_key("s", "src/a.rs"), "its lineage's history replaced");
}

// ── documents (P2b) ───────────────────────────────────────────────────

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A user message with a text document (its title a path's spelling) and
/// a PDF, sent at 14:00.
fn attachments() -> Vec<Value> {
    let pdf = b64(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n");
    vec![json!({"role": "user", "_synaps_at": at(0), "content": [
        {"type": "text", "text": "read these"},
        {"type": "document", "title": "notes.txt", "source": {"type": "text", "media_type": "text/plain", "data": "one\ntwo\n"}},
        {"type": "document", "title": "spec.pdf", "source": {"type": "base64", "media_type": "application/pdf", "data": pdf}},
    ]})]
}

fn doc_tab(o: &OpenFiles, session: &str, block: u32) -> FileTab {
    let lineage = o.lineage(session).expect("folded");
    let h = attachments();
    let c = synaps_client::transcript::docs::chips(h[0]["content"].as_array().unwrap(), 0).remove(block as usize);
    FileTab {
        lineage,
        target: Target::Doc(c.key),
        raw: c.name().into(),
        mode: FileMode::Source,
        own: false,
        anchor: None,
        col: None,
        sel: None,
    }
}

/// P2b: each document is held once, by its key: the round's history
/// appended over what the attach folded, and the turn's replay, add
/// nothing; the ledger holds its text once.
#[test]
fn a_document_is_held_once_across_the_attach_the_history_and_live() {
    let mut o = OpenFiles::default();
    let h = attachments();
    o.attached(&mut attached("s", "c1", &h, &[json!({"kind": "llm", "llm": "response_start"})]));
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    assert_eq!(o.wire.doc_count(&l), 2);
    let used = o.wire.store.used();
    // The text document's text, once; the PDF's base64 once (P3b-1b),
    // never as text.
    assert_eq!(used - o.wire.store.pdfs(), "one\ntwo\n".len());
    assert!(o.wire.store.pdfs() > 0);
    let held = o.wire.doc(&l, &doc_tab(&o, "s", 0).doc().unwrap()).unwrap().text;
    // The round's history, over what's folded: nothing again.
    let mut more = h.clone();
    more.push(json!({"role": "assistant", "content": "done", "_synaps_at": at(1)}));
    o.history("s", &mut HistoryUpdate::Append { base_len: 0, messages: more }, None);
    o.wire.run_doc_jobs();
    o.event("s", &ev(json!({"kind": "llm", "llm": "tool_result", "tool_id": "t1", "result": "ok"})), &at(2), None);
    assert_eq!((o.wire.doc_count(&l), o.wire.store.used()), (2, used));
    // A resync: the same lineage folded anew, the same documents, the
    // same source (R187-02).
    o.history("s", &mut HistoryUpdate::Replace { messages: h }, None);
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    assert_eq!((o.wire.doc_count(&l), o.wire.store.used()), (2, used));
    assert_eq!(o.wire.doc(&l, &doc_tab(&o, "s", 0).doc().unwrap()).unwrap().text, held, "its text held as it was");
}

/// P2b: a document is never matched to a path: its title isn't a key,
/// FILES lists none, and a path's tab never finds it.
#[test]
fn a_document_is_never_a_path() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &attachments(), &[]));
    o.wire.run_doc_jobs();
    assert_eq!(o.wire.doc_count(&o.lineage("s").unwrap()), 2, "its documents are here");
    assert!(!o.is_key("s", "notes.txt"));
    assert!(!o.is_key("s", "/w/notes.txt"));
    assert!(o.goto_files().is_empty());
    let path = tab(&o, "s", "notes.txt");
    let look = o.look(1, &path, true);
    assert_eq!((look.version, look.doc), (None, None));
}

/// P2b: a text document's tab shows its text, `attachment · sent 14:00`;
/// a PDF's has no version (never a text view), only the document, and
/// (P3b-1c) holds its source once it's checked valid, as its viewer's.
#[test]
fn a_text_document_is_its_text_and_a_pdf_never_text() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &attachments(), &[]));
    o.wire.run_doc_jobs();
    let look = o.look(1, &doc_tab(&o, "s", 0), true);
    let v = look.version.clone().expect("its text");
    assert_eq!((v.kind, v.status.clone(), text(&o, &v)), (Kind::Document, Status::Latest, "one\ntwo\n".to_string()));
    let clock = |a: &str| Some(a[11..16].to_string());
    assert_eq!(crate::wirefiles::caption(&v, &clock), "attachment · sent 14:00");
    assert_eq!(o.holds(), 1, "its tab holds its text");
    let look = o.look(2, &doc_tab(&o, "s", 1), true);
    assert_eq!(look.version, None);
    let d = look.doc.expect("the document");
    assert_eq!(
        (d.chip.kind, d.chip.name(), d.text),
        (synaps_client::transcript::docs::DocKind::Pdf, "spec.pdf", crate::wirefiles::Held::None)
    );
    assert_eq!(o.holds(), 2, "a valid PDF's tab holds its source");
    assert_eq!(o.pdf_source(2), d.pdf.and_then(crate::wirefiles::PdfState::source));
}

/// P2b: past [`crate::wirefiles::DOCS_MAX`] documents, the oldest goes,
/// its text with it; at the max, none goes.
#[test]
fn documents_past_their_max_let_the_oldest_go() {
    use crate::wirefiles::DOCS_MAX;
    let docs = |n: usize| -> Vec<Value> {
        let content: Vec<Value> = (0..n)
            .map(|i| json!({"type": "document", "title": format!("d{i}.txt"), "source": {"type": "text", "media_type": "text/plain", "data": "x"}}))
            .collect();
        vec![json!({"role": "user", "_synaps_at": at(0), "content": content})]
    };
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &docs(DOCS_MAX), &[]));
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    assert_eq!((o.wire.doc_count(&l), o.wire.store.used()), (DOCS_MAX, DOCS_MAX));
    let h = docs(DOCS_MAX + 1);
    o.attached(&mut attached("s", "c1", &h, &[]));
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    assert_eq!((o.wire.doc_count(&l), o.wire.store.used()), (DOCS_MAX, DOCS_MAX), "the oldest let go, its text too");
    let chips = synaps_client::transcript::docs::chips(h[0]["content"].as_array().unwrap(), 0);
    assert!(o.wire.doc(&l, &chips[0].key).is_none(), "the first");
    assert!(o.wire.doc(&l, &chips[DOCS_MAX].key).is_some(), "the last");
}

/// P2b: a text document's text the ledger let go of is gone, and said so.
#[test]
fn a_documents_text_let_go_is_gone() {
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &attachments(), &[]));
    o.wire.run_doc_jobs();
    let t = doc_tab(&o, "s", 0);
    let d = o.wire.doc(&t.lineage, &t.doc().unwrap()).unwrap();
    o.wire.store.drop_row(d.text.id().unwrap());
    assert_eq!(o.wire.store.used(), o.wire.store.pdfs(), "only the PDF's base64 left (P3b-1b)");
    let v = o.look(1, &t, true).version.unwrap();
    assert_eq!((v.kind, v.content), (Kind::Document, Content::Gone));
    assert_eq!(crate::wirefiles::content_line(&v).as_deref(), Some(crate::wirefiles::EVICTED));
}

/// One user message per text document (`n` bytes each, base64 when
/// `base64`), each its own message.
fn text_docs(texts: &[String], base64: bool) -> Vec<Value> {
    texts
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let source = if base64 {
                json!({"type": "base64", "media_type": "text/plain", "data": b64(t.as_bytes())})
            } else {
                json!({"type": "text", "media_type": "text/plain", "data": t})
            };
            json!({"role": "user", "_synaps_at": at(i as u32), "content": [{"type": "document", "title": format!("d{i}.txt"), "source": source}]})
        })
        .collect()
}

/// Its documents' keys, message by message.
fn doc_keys(h: &[Value]) -> Vec<synaps_client::transcript::docs::DocKey> {
    h.iter()
        .enumerate()
        .flat_map(|(i, m)| synaps_client::transcript::docs::chips(m["content"].as_array().unwrap(), i as u64))
        .map(|c| c.key)
        .collect()
}

/// R187-01: folding a history reads no document: each chip and its
/// admission take no more than its first bytes; its text is read once, by
/// its job, which holds what was admitted for it till it lands.
#[test]
fn a_document_is_read_by_its_job_never_as_its_folded() {
    use synaps_client::transcript::docs::decoded_here;
    let texts: Vec<String> = (0..4).map(|i| format!("{i}\n").repeat(4 << 20)).collect();
    let h = text_docs(&texts, true);
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    let before = decoded_here();
    let t = std::time::Instant::now();
    o.attached(&mut attached("s", "c1", &h, &[]));
    let took = t.elapsed();
    assert!(decoded_here() - before <= 9 * 4, "its chips' first bytes only: {}", decoded_here() - before);
    println!("MEASURE fold of 4 x 8 MiB base64 text (attach): {took:?}");
    let l = o.lineage("s").unwrap();
    for k in &keys {
        let d = o.wire.doc(&l, k).unwrap();
        assert!(d.reading(), "being read");
        assert_eq!(crate::wirefiles::doc_version(&d), None);
    }
    // Its admitted bytes wait for its job; nothing is held yet.
    assert_eq!((o.wire.store.waiting(), o.wire.store.used()), (4 * (8 << 20), 4 * (8 << 20)));
    assert_eq!(o.wire.work.queued(), 4, "a job each");
    // Their sources charged to the work budget till their jobs end (R187-06).
    let inputs = o.wire.doc_jobs.input_bytes();
    assert_eq!(o.wire.work.held(), inputs);
    assert!((4 * 4 * ((8 << 20) / 3 + 1)..4 * 4 * ((8 << 20) / 3 + 1) + 4096).contains(&inputs), "{inputs}");
    // The jobs, one at a time: each its text, once.
    assert_eq!(o.wire.run_doc_jobs(), 4);
    assert_eq!(decoded_here() - before, 9 * 4 + 4 * (8 << 20), "each read once");
    assert_eq!((o.wire.store.waiting(), o.wire.store.used()), (0, 4 * (8 << 20)));
    assert_eq!((o.wire.work.held(), o.wire.work.peak()), (0, inputs + (8 << 20)), "one job's scratch at a time, beside the inputs");
    for (k, t) in keys.iter().zip(&texts) {
        let d = o.wire.doc(&l, k).unwrap();
        assert!(!d.reading() && d.chip.checked);
        let v = crate::wirefiles::doc_version(&d).unwrap();
        assert_eq!(&text(&o, &v), t);
    }
}

/// R187-01: a burst past the ledger (a small one): what fits is admitted
/// and read by its job, one at a time, the rest refused for room; nothing
/// decoded as it's folded.
#[test]
fn a_burst_of_documents_is_admitted_then_read_never_as_its_folded() {
    use crate::wirefiles::{Held, SourceStore};
    use synaps_client::transcript::capture::Refused;
    use synaps_client::transcript::docs::decoded_here;
    const N: usize = 64 << 10;
    let (n, fit) = (32, 16);
    let texts: Vec<String> = (0..n).map(|i| format!("{:07}\n", i).repeat(N / 8)).collect();
    let h = text_docs(&texts, true);
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    o.wire.store = SourceStore::with_caps(fit * N, 0, N);
    let before = decoded_here();
    o.attached(&mut attached("s", "c1", &h, &[]));
    assert!(decoded_here() - before <= 9 * n as u64);
    assert_eq!(o.wire.work.queued(), fit, "a job for each it had room for");
    assert_eq!((o.wire.store.used(), o.wire.store.waiting()), (fit * N, fit * N));
    let inputs = o.wire.doc_jobs.input_bytes();
    assert_eq!(o.wire.work.held(), inputs, "its sources charged (R187-06)");
    let l = o.lineage("s").unwrap();
    let refused = keys.iter().filter(|k| o.wire.doc(&l, k).unwrap().text == Held::Refused(Refused::NoRoom, N)).count();
    assert_eq!(refused, n - fit);
    assert_eq!(o.wire.run_doc_jobs(), fit);
    assert_eq!(decoded_here() - before, 9 * n as u64 + (fit * N) as u64, "each admitted one read once");
    assert_eq!((o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held(), o.wire.work.peak()), (0, fit * N, 0, inputs + N));
    for (k, t) in keys.iter().zip(&texts).take(fit) {
        let v = crate::wirefiles::doc_version(&o.wire.doc(&l, k).unwrap()).unwrap();
        assert_eq!(&text(&o, &v), t);
    }
}

/// R187-02: at a full ledger, documents open in tabs keep their text
/// across a resync and a reload of the same lineage: carried, checked
/// against what's folded again, never admitted again beside themselves. A
/// changed one doesn't keep its old text.
#[test]
fn open_documents_keep_their_text_across_a_resync_at_a_full_ledger() {
    const N: usize = 10 << 10;
    let texts: Vec<String> = (0..4).map(|i| format!("{i}{}", "x".repeat(N - 1))).collect();
    let h = text_docs(&texts, false);
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    o.wire.store = crate::wirefiles::SourceStore::with_caps(4 * N, 0, N);
    o.attached(&mut attached("s", "c1", &h, &[]));
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    let tab = |key| FileTab {
        lineage: l.clone(),
        target: Target::Doc(key),
        raw: "d.txt".into(),
        mode: FileMode::Source,
        own: true,
        anchor: None,
        col: None,
        sel: None,
    };
    let ids: Vec<_> = keys.iter().map(|k| o.wire.doc(&l, k).unwrap().text).collect();
    for (n, k) in keys.iter().enumerate() {
        let v = o.look(n as u64, &tab(*k), true).version.unwrap();
        assert_eq!(text(&o, &v), texts[n]);
    }
    assert_eq!((o.wire.store.used(), o.holds()), (4 * N, 4), "full, every source on screen");
    let check = |o: &mut OpenFiles, why: &str| {
        for (n, k) in keys.iter().enumerate() {
            assert_eq!(o.wire.doc(&l, k).unwrap().text, ids[n], "{why}: the same source");
            let v = o.look(n as u64, &tab(*k), true).version.expect(why);
            assert_eq!(text(o, &v), texts[n], "{why}");
        }
        assert_eq!((o.wire.store.used(), o.wire.store.waiting()), (4 * N, 0), "{why}: nothing twice");
    };
    // A resync: readable while it's checked, and after.
    o.history("s", &mut HistoryUpdate::Replace { messages: h.clone() }, None);
    check(&mut o, "resync, being checked");
    assert_eq!(o.wire.run_doc_jobs(), 4, "each checked");
    check(&mut o, "resync");
    // A reload of the same conversation.
    o.attached(&mut attached("s", "c1", &h, &[]));
    o.wire.run_doc_jobs();
    check(&mut o, "reload");
    // Changed in its middle (the same print): its old text isn't its own.
    let mut changed = texts.clone();
    changed[1] = format!("1{}y{}", "x".repeat(N / 2), "x".repeat(N / 2 - 2));
    let h2 = text_docs(&changed, false);
    assert_eq!(doc_keys(&h2), keys, "the same keys");
    o.history("s", &mut HistoryUpdate::Replace { messages: h2 }, None);
    o.wire.run_doc_jobs();
    let d = o.wire.doc(&l, &keys[1]).unwrap();
    assert_ne!(d.text, ids[1], "not its old text");
    let v = o.look(1, &tab(keys[1]), true).version.unwrap();
    assert!(matches!(v.content, Content::NotKept(..)), "no room beside the others on screen: {:?}", v.content);
    assert_eq!(o.wire.doc(&l, &keys[0]).unwrap().text, ids[0], "the others as they were");
}

/// Round 1's survivors: another conversation in the session carries no
/// document (its own lineage, read anew), and a job its index let go of
/// is dropped before it starts, its bytes given back.
#[test]
fn another_conversation_carries_no_document() {
    let h = attachments();
    let len = "one\ntwo\n".len();
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &h, &[]));
    assert_eq!(o.wire.store.waiting(), len);
    o.attached(&mut attached("s", "c2", &h, &[]));
    assert_eq!(o.wire.store.waiting(), len, "the first's job dropped, its bytes given back; the second's waits");
    // Its text's job and its PDF's check (P3b-1b).
    assert_eq!(o.wire.run_doc_jobs(), 2);
    let t2 = doc_tab(&o, "s", 0);
    let kept = o.wire.doc(&t2.lineage, &t2.doc().unwrap()).unwrap().text;
    assert!(kept.id().is_some());
    o.attached(&mut attached("s", "c3", &h, &[]));
    let t3 = doc_tab(&o, "s", 0);
    assert_ne!(t2.lineage, t3.lineage);
    assert_eq!(o.wire.store.waiting(), len, "admitted anew, never carried");
    assert_eq!(o.wire.run_doc_jobs(), 2);
    let d = o.wire.doc(&t3.lineage, &t3.doc().unwrap()).unwrap();
    assert!(d.text.id().is_some() && d.text != kept, "its own source");
    assert_eq!((o.wire.store.waiting(), o.wire.store.used() - o.wire.store.pdfs()), (0, len));
}

/// Round 1's survivors: a document changed in its place, with room, is
/// checked, then read anew: its new text, nothing left waiting.
#[test]
fn a_changed_document_is_read_anew_with_room() {
    const N: usize = 10 << 10;
    let texts = vec![format!("0{}", "x".repeat(N - 1))];
    let h = text_docs(&texts, false);
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &h, &[]));
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    let old = o.wire.doc(&l, &keys[0]).unwrap().text;
    let changed = vec![format!("0{}y{}", "x".repeat(N / 2), "x".repeat(N / 2 - 2))];
    let h2 = text_docs(&changed, false);
    assert_eq!(doc_keys(&h2), keys, "the same key");
    o.history("s", &mut HistoryUpdate::Replace { messages: h2 }, None);
    assert_eq!(o.wire.run_doc_jobs(), 2, "checked, then read anew");
    let d = o.wire.doc(&l, &keys[0]).unwrap();
    assert_ne!(d.text, old);
    let v = crate::wirefiles::doc_version(&d).unwrap();
    assert_eq!(text(&o, &v), changed[0]);
    assert_eq!((o.wire.store.waiting(), o.wire.store.used()), (0, N));
}

/// Round 1's survivors: a job the work budget refuses never starts: its
/// document says no room, its bytes given back.
#[test]
fn a_document_the_work_budget_refuses_says_so() {
    use crate::wirefiles::Held;
    use synaps_client::transcript::capture::Refused;
    // Base64 (its input 400 B, its scratch 300) then raw text (500 B):
    // each taken with room for its scratch beside it (the second exactly),
    // but the second leaves the first none as it starts.
    let mut h = text_docs(&["ab\n".repeat(100)], true);
    h.extend(text_docs(&["c".repeat(500)], false));
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    o.wire.work = crate::work::Work::with_cap(900);
    o.attached(&mut attached("s", "c1", &h, &[]));
    assert_eq!((o.wire.store.waiting(), o.wire.work.held(), o.wire.work.refused), (800, 900, 0));
    assert_eq!(o.wire.run_doc_jobs(), 1, "the first refused as it starts, never read");
    let l = o.lineage("s").unwrap();
    let d = o.wire.doc(&l, &keys[0]).unwrap();
    assert_eq!((d.text, d.reading()), (Held::Refused(Refused::NoRoom, 300), false));
    assert!(matches!(o.wire.doc(&l, &keys[1]).unwrap().text, Held::Kept(_)));
    assert_eq!((o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held()), (0, 500, 0));
    // No room for its source at all: never taken (R187-06).
    let mut o = OpenFiles::default();
    o.wire.work = crate::work::Work::with_cap(16);
    o.attached(&mut attached("s", "c1", &h[..1], &[]));
    let d = o.wire.doc(&o.lineage("s").unwrap(), &keys[0]).unwrap();
    assert_eq!((d.text, d.reading()), (Held::Refused(Refused::NoRoom, 300), false));
    assert_eq!((o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held(), o.wire.work.queued()), (0, 0, 0, 0));
    assert_eq!(o.wire.work.refused, 1);
}

/// Round 1's survivors: past the payload max, its job keeps an excerpt
/// (its lines up to the max), said so.
#[test]
fn a_document_past_the_payload_max_is_an_excerpt() {
    use crate::wirefiles::{Completeness, Held};
    let h = text_docs(&["line\n".repeat(10)], true);
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    o.wire.store = crate::wirefiles::SourceStore::with_caps(1 << 20, 0, 16);
    o.attached(&mut attached("s", "c1", &h, &[]));
    assert_eq!(o.wire.store.waiting(), 16, "its excerpt's bytes");
    o.wire.run_doc_jobs();
    let d = o.wire.doc(&o.lineage("s").unwrap(), &keys[0]).unwrap();
    assert!(matches!(d.text, Held::Excerpt(_, 50)), "{:?}", d.text);
    let v = crate::wirefiles::doc_version(&d).unwrap();
    assert_eq!((v.completeness, text(&o, &v)), (Completeness::Excerpt, "line\nline\nline\n".to_string()));
    assert_eq!(o.wire.store.waiting(), 0);
}

// ── Shady round 2: a document's jobs' lifecycle ───────────────────────

/// A document's job started as `file_pump` starts it: its input taken,
/// not landed.
fn start_doc_job(o: &mut OpenFiles) -> (crate::wirefiles::DocInput, crate::viewcache::FileJob, crate::work::Job) {
    let Some(Ok((job, budget))) = o.wire.work.next() else { panic!("a job to start") };
    let crate::viewcache::FileJob::Doc(id) = job else { panic!("{job:?}") };
    (o.wire.doc_input(id).expect("its input"), job, budget)
}

/// A started job lands, as `start_doc`'s does.
fn land_doc_job(o: &mut OpenFiles, (i, job, budget): (crate::wirefiles::DocInput, crate::viewcache::FileJob, crate::work::Job)) {
    let (i, r, back) = crate::wirefiles::read_doc(i);
    o.wire.work.done(&job, budget);
    o.wire.doc_landed(i, r, back, None);
}

/// One text document of `N` bytes, `c` in its middle: each `c` its own
/// text under the same key (its print: its length and its ends).
fn middle(n: usize, c: char) -> Vec<String> {
    vec![format!("0{}{c}{}", "x".repeat(n / 2), "x".repeat(n / 2 - 2))]
}

/// R187-04: a history replaced while its document is read (its job
/// waiting, or running), twice, the same key each time: only the newest
/// input's read is its document's; the older land replaced, never shown;
/// nothing left held.
#[test]
fn a_document_replaced_while_it_is_read_is_its_newest() {
    const N: usize = 10 << 10;
    let (h1, h2, h3) = (text_docs(&middle(N, 'a'), false), text_docs(&middle(N, 'b'), false), text_docs(&middle(N, 'c'), false));
    let keys = doc_keys(&h1);
    assert!(doc_keys(&h2) == keys && doc_keys(&h3) == keys, "the same key");
    for running in [false, true] {
        let mut o = OpenFiles::default();
        o.attached(&mut attached("s", "c1", &h1, &[]));
        let l = o.lineage("s").unwrap();
        let first = running.then(|| start_doc_job(&mut o));
        o.history("s", &mut HistoryUpdate::Replace { messages: h2.clone() }, None);
        o.history("s", &mut HistoryUpdate::Replace { messages: h3.clone() }, None);
        assert!(o.wire.doc(&l, &keys[0]).unwrap().reading(), "running {running}: still being read");
        assert_eq!(o.wire.store.waiting(), N, "running {running}: one reservation for its text");
        if let Some(job) = first {
            land_doc_job(&mut o, job);
            assert_eq!(o.wire.store.waiting(), N, "the replaced one's reservation the newest's");
        }
        o.wire.run_doc_jobs();
        let d = o.wire.doc(&l, &keys[0]).unwrap();
        let v = crate::wirefiles::doc_version(&d).expect("read");
        assert_eq!(text(&o, &v), middle(N, 'c')[0], "running {running}: the newest input's");
        assert_eq!(
            (o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held(), o.wire.doc_jobs.input_bytes()),
            (0, N, 0, 0),
            "running {running}: nothing stranded"
        );
    }
}

/// R187-04: a history replaced while its document's text is checked
/// against it (its check waiting, or running), then twice more, changed in
/// its middle (the same key): the newest input is checked, its old text
/// never kept for it; read anew; nothing left held or leased.
#[test]
fn a_document_replaced_while_it_is_checked_is_its_newest() {
    const N: usize = 10 << 10;
    let (h1, h2, h3) = (text_docs(&middle(N, 'a'), false), text_docs(&middle(N, 'b'), false), text_docs(&middle(N, 'c'), false));
    let keys = doc_keys(&h1);
    for running in [false, true] {
        let mut o = OpenFiles::default();
        o.attached(&mut attached("s", "c1", &h1, &[]));
        o.wire.run_doc_jobs();
        let l = o.lineage("s").unwrap();
        let old = o.wire.doc(&l, &keys[0]).unwrap().text.id().unwrap();
        // The same again: its text checked against it.
        o.history("s", &mut HistoryUpdate::Replace { messages: h1.clone() }, None);
        let first = running.then(|| start_doc_job(&mut o));
        o.history("s", &mut HistoryUpdate::Replace { messages: h2.clone() }, None);
        o.history("s", &mut HistoryUpdate::Replace { messages: h3.clone() }, None);
        if let Some(job) = first {
            land_doc_job(&mut o, job);
        }
        o.wire.run_doc_jobs();
        let d = o.wire.doc(&l, &keys[0]).unwrap();
        assert_ne!(d.text.id(), Some(old), "running {running}: not its old text");
        let v = crate::wirefiles::doc_version(&d).expect("read");
        assert_eq!(text(&o, &v), middle(N, 'c')[0], "running {running}: the newest input's");
        assert_eq!(o.wire.store.borrowed(old), None, "running {running}: its old text let go");
        assert_eq!(
            (o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held(), o.wire.doc_jobs.input_bytes()),
            (0, N, 0, 0),
            "running {running}: nothing stranded"
        );
    }
}

/// R187-04: the same input again while its text is checked (its check
/// running): its text kept, checked once more, leased by no one after.
#[test]
fn a_document_folded_again_while_it_is_checked_keeps_its_text() {
    const N: usize = 10 << 10;
    let h = text_docs(&middle(N, 'a'), false);
    let keys = doc_keys(&h);
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s", "c1", &h, &[]));
    o.wire.run_doc_jobs();
    let l = o.lineage("s").unwrap();
    let old = o.wire.doc(&l, &keys[0]).unwrap().text.id().unwrap();
    o.history("s", &mut HistoryUpdate::Replace { messages: h.clone() }, None);
    let first = start_doc_job(&mut o);
    o.history("s", &mut HistoryUpdate::Replace { messages: h.clone() }, None);
    assert_eq!(o.wire.store.borrowed(old), Some(2), "leased by each check");
    land_doc_job(&mut o, first);
    assert_eq!(o.wire.run_doc_jobs(), 1, "the newest checked");
    let d = o.wire.doc(&l, &keys[0]).unwrap();
    assert_eq!(d.text.id(), Some(old), "its text kept");
    assert_eq!(o.wire.store.borrowed(old), Some(0));
    assert_eq!((o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held()), (0, N, 0));
}

/// R187-05: a document's text the ledger let go of for room (not open)
/// is read again from a reload or a resync of the same conversation once
/// there's room: never taken as kept by the id it remembers.
#[test]
fn an_evicted_documents_text_is_read_again_from_its_reload() {
    use crate::wirefiles::{Held, SourceStore};
    const N: usize = 10 << 10;
    let texts = middle(N, 'a');
    let h = text_docs(&texts, false);
    let keys = doc_keys(&h);
    let big = text_docs(&["y".repeat(2 * N)], false);
    for reload in [false, true] {
        let mut o = OpenFiles::default();
        o.wire.store = SourceStore::with_caps(2 * N, 0, 2 * N);
        o.attached(&mut attached("s", "c1", &h, &[]));
        o.wire.run_doc_jobs();
        let l = o.lineage("s").unwrap();
        let old = o.wire.doc(&l, &keys[0]).unwrap().text.id().unwrap();
        // Another session's document asks for all the room: this one goes.
        o.attached(&mut attached("t", "c2", &big, &[]));
        o.wire.run_doc_jobs();
        assert!(!o.wire.store.contains(old), "evicted for room");
        assert_eq!(o.wire.doc(&l, &keys[0]).unwrap().text, Held::None);
        // Room made: the other session goes.
        o.listed(&HashSet::from(["s"]), &HashSet::new());
        assert_eq!(o.wire.store.used(), 0);
        if reload {
            o.attached(&mut attached("s", "c1", &h, &[]));
        } else {
            o.history("s", &mut HistoryUpdate::Replace { messages: h.clone() }, None);
        }
        o.wire.run_doc_jobs();
        let d = o.wire.doc(&l, &keys[0]).unwrap();
        let v = crate::wirefiles::doc_version(&d).expect("read");
        assert!(matches!(v.content, Content::Kept(_)), "reload {reload}: readable again: {:?}", v.content);
        assert_eq!(text(&o, &v), texts[0], "reload {reload}");
        assert_eq!((o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held()), (0, N, 0), "reload {reload}");
    }
}

/// R187-05: a document's text being checked against a resync is the
/// ledger's till its check lands (waiting, or running): a demand for room
/// meanwhile never lets it go, so the match keeps it readable.
#[test]
fn a_documents_text_is_kept_while_its_check_waits_or_runs() {
    use crate::wirefiles::{Held, SourceStore};
    use synaps_client::transcript::capture::Refused;
    const N: usize = 10 << 10;
    let texts = middle(N, 'a');
    let h = text_docs(&texts, false);
    let keys = doc_keys(&h);
    let big = text_docs(&["y".repeat(2 * N)], false);
    for running in [false, true] {
        let mut o = OpenFiles::default();
        o.wire.store = SourceStore::with_caps(2 * N, 0, 2 * N);
        o.attached(&mut attached("s", "c1", &h, &[]));
        o.wire.run_doc_jobs();
        let l = o.lineage("s").unwrap();
        let old = o.wire.doc(&l, &keys[0]).unwrap().text.id().unwrap();
        o.history("s", &mut HistoryUpdate::Replace { messages: h.clone() }, None);
        let first = running.then(|| start_doc_job(&mut o));
        // Another session's document asks for all the room meanwhile.
        o.attached(&mut attached("t", "c2", &big, &[]));
        let t = o.lineage("t").unwrap();
        assert_eq!(o.wire.doc(&t, &doc_keys(&big)[0]).unwrap().text, Held::Refused(Refused::NoRoom, 2 * N), "running {running}");
        assert!(o.wire.store.contains(old), "running {running}: leased by its check");
        if let Some(job) = first {
            land_doc_job(&mut o, job);
        }
        o.wire.run_doc_jobs();
        let d = o.wire.doc(&l, &keys[0]).unwrap();
        assert_eq!(d.text.id(), Some(old), "running {running}: checked, kept");
        let v = crate::wirefiles::doc_version(&d).expect("read");
        assert_eq!(text(&o, &v), texts[0], "running {running}");
        assert_eq!(o.wire.store.borrowed(old), Some(0), "running {running}: given back");
        assert_eq!((o.wire.store.waiting(), o.wire.store.used(), o.wire.work.held()), (0, N, 0), "running {running}");
    }
}

/// R187-06: documents' sources taken from their events are charged to the
/// window's work budget from then till their jobs end, waiting or running,
/// beside a job's scratch: a burst across events and sessions (base64 and
/// raw text past the payload max, checks of a resync) never holds more
/// than the budget; past it, a document's source isn't taken and it says
/// no room. Each charge is given back: read, checked, refused, its
/// session closed.
#[test]
fn documents_inputs_are_charged_to_the_work_budget_till_their_jobs_end() {
    use crate::wirefiles::{Held, SourceStore};
    use synaps_client::transcript::capture::Refused;
    const N: usize = 16 << 10;
    let cap = 8 * N;
    // Each 2N, kept as an excerpt of N; base64's input 8N/3, raw's 2N.
    let texts: Vec<String> = (0..4).map(|i| format!("{i}\n").repeat(N)).collect();
    let (b, r) = (text_docs(&texts, true), text_docs(&texts, false));
    let mut o = OpenFiles::default();
    o.wire.store = SourceStore::with_caps(64 * N, 0, N);
    o.wire.work = crate::work::Work::with_cap(cap);
    let within = |o: &OpenFiles, why: &str| {
        let (held, inputs) = (o.wire.work.held(), o.wire.doc_jobs.input_bytes());
        assert!(inputs > 0 && inputs <= held && held <= cap, "{why}: inputs {inputs}, held {held}, cap {cap}");
    };
    let refused = |o: &OpenFiles, s: &str, h: &[Value]| {
        let l = o.lineage(s).unwrap();
        doc_keys(h).iter().filter(|k| o.wire.doc(&l, k).unwrap().text == Held::Refused(Refused::NoRoom, 2 * N)).count()
    };
    o.attached(&mut attached("s1", "c1", &b, &[]));
    within(&o, "base64");
    assert_eq!(refused(&o, "s1", &b), 2, "two taken, each with room for its scratch beside it");
    o.attached(&mut attached("s2", "c2", &r, &[]));
    within(&o, "raw, another session");
    assert_eq!(refused(&o, "s2", &r), 3);
    o.attached(&mut attached("s3", "c3", &b, &[]));
    within(&o, "no room");
    assert_eq!(refused(&o, "s3", &b), 4);
    // A session closed: its input's charge given back before it starts.
    let before = o.wire.work.held();
    o.listed(&HashSet::from(["s1", "s3"]), &HashSet::new());
    assert_eq!(o.wire.work.held(), before - 2 * N, "s2's input given back");
    // Read, each within the budget beside the inputs still waiting.
    assert_eq!(o.wire.run_doc_jobs(), 2);
    assert!(o.wire.work.peak() <= cap, "{}", o.wire.work.peak());
    assert_eq!((o.wire.work.held(), o.wire.doc_jobs.input_bytes(), o.wire.store.waiting()), (0, 0, 0));
    let l1 = o.lineage("s1").unwrap();
    let keys = doc_keys(&b);
    assert!(matches!(o.wire.doc(&l1, &keys[0]).unwrap().text, Held::Excerpt(_, n) if n == 2 * N));
    // A resync: the two read are checked (their inputs charged, no scratch),
    // the two refused admitted again; what doesn't fit says no room.
    o.history("s1", &mut HistoryUpdate::Replace { messages: b.clone() }, None);
    within(&o, "a resync's checks");
    assert_eq!(refused(&o, "s1", &b), 2);
    o.wire.run_doc_jobs();
    assert!(o.wire.work.peak() <= cap);
    assert_eq!((o.wire.work.held(), o.wire.doc_jobs.input_bytes(), o.wire.store.waiting()), (0, 0, 0));
    assert!(matches!(o.wire.doc(&l1, &keys[0]).unwrap().text, Held::Excerpt(_, n) if n == 2 * N), "checked, kept");
}

/// R187-06: the queue of documents' inputs holds at most
/// [`DOC_JOBS_MAX`](crate::wirefiles::DOC_JOBS_MAX) across sessions (an
/// empty source charges nothing): past it, a document says no room.
#[test]
fn the_document_queue_holds_at_most_its_max() {
    use crate::wirefiles::{DOC_JOBS_MAX, Held};
    use synaps_client::transcript::capture::Refused;
    let n = DOC_JOBS_MAX / 2 + 10;
    let texts = vec![String::from("a\n"); n];
    let h = text_docs(&texts, false);
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s1", "c1", &h, &[]));
    o.attached(&mut attached("s2", "c2", &h, &[]));
    assert_eq!(o.wire.doc_jobs.queued(), DOC_JOBS_MAX);
    let l2 = o.lineage("s2").unwrap();
    let refused = doc_keys(&h).iter().filter(|k| o.wire.doc(&l2, k).unwrap().text == Held::Refused(Refused::NoRoom, 2)).count();
    assert_eq!(refused, 2 * n - DOC_JOBS_MAX);
    assert_eq!(o.wire.run_doc_jobs(), DOC_JOBS_MAX);
    assert_eq!((o.wire.work.held(), o.wire.store.waiting(), o.wire.doc_jobs.queued()), (0, 0, 0));
}

/// Shady #187 round 3: [`DOC_JOBS_MAX`] is inputs queued *or running*:
/// with one job running, the queue takes one fewer; once it lands, one
/// more is taken again.
#[test]
fn a_running_document_counts_toward_the_queues_max() {
    use crate::wirefiles::{DOC_JOBS_MAX, Held};
    use synaps_client::transcript::capture::Refused;
    let mut o = OpenFiles::default();
    o.attached(&mut attached("s0", "c0", &text_docs(&[String::from("x\n")], false), &[]));
    let running = start_doc_job(&mut o);
    let texts: Vec<String> = (0..DOC_JOBS_MAX).map(|_| String::from("a\n")).collect();
    let h = text_docs(&texts, false);
    let keys = doc_keys(&h);
    o.attached(&mut attached("s1", "c1", &h, &[]));
    assert_eq!((o.wire.doc_jobs.queued(), o.wire.doc_jobs.running()), (DOC_JOBS_MAX - 1, 1), "the running one counts");
    let l1 = o.lineage("s1").unwrap();
    assert!(o.wire.doc(&l1, &keys[DOC_JOBS_MAX - 2]).unwrap().reading());
    assert_eq!(o.wire.doc(&l1, &keys[DOC_JOBS_MAX - 1]).unwrap().text, Held::Refused(Refused::NoRoom, 2), "past the max");
    land_doc_job(&mut o, running);
    assert_eq!((o.wire.doc_jobs.queued(), o.wire.doc_jobs.running()), (DOC_JOBS_MAX - 1, 0));
    // Room for one: the next document's input is taken.
    o.attached(&mut attached("s2", "c2", &text_docs(&[String::from("y\n"), String::from("z\n")], false), &[]));
    assert_eq!(o.wire.doc_jobs.queued(), DOC_JOBS_MAX);
    let l2 = o.lineage("s2").unwrap();
    let k2 = doc_keys(&text_docs(&[String::from("y\n"), String::from("z\n")], false));
    assert!(o.wire.doc(&l2, &k2[0]).unwrap().reading());
    assert_eq!(o.wire.doc(&l2, &k2[1]).unwrap().text, Held::Refused(Refused::NoRoom, 2));
    assert_eq!(o.wire.run_doc_jobs(), DOC_JOBS_MAX);
    assert_eq!((o.wire.work.held(), o.wire.store.waiting(), o.wire.doc_jobs.queued(), o.wire.doc_jobs.running()), (0, 0, 0, 0));
}

/// R203-03: an output the ledger lets go of outside a capture (here for a
/// payload admitted straight through it, as a projection's is) leaves its
/// entry and receipt by the window's next frame.
#[test]
fn a_frame_reconciles_an_output_the_ledger_let_go() {
    use synaps_client::retained::receipts::{Form, State};
    use synaps_client::transcript::capture::Provenance;
    let mut o = OpenFiles::default();
    let id = "toolu_1";
    let h = [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": "bash", "input": {"command": "x"}}], "_synaps_at": at(1)}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "line\n".repeat(2000)}], "_synaps_at": at(1)}),
    ];
    o.attached(&mut attached("s", "c1", &h, &[]));
    let lid = o.lineage("s").expect("folded").retained_id();
    let source = o.wire.outputs[&lid][id].source;
    // All of the window's room, in payloads its cap allows.
    for _ in 0..crate::wirefiles::FILE_SOURCE_BYTES / crate::wirefiles::FILE_PAYLOAD_MAX {
        let _ = o.wire.store.admit(crate::wirefiles::FILE_PAYLOAD_MAX, Provenance::Projection);
    }
    o.wire.store.settle();
    assert!(!o.wire.store.contains(source), "evicted for the payload");
    assert!(o.wire.outputs[&lid].contains_key(id), "not yet reconciled");
    o.frame(&[], &HashSet::new());
    assert!(o.wire.outputs.get(&lid).is_none_or(|e| !e.contains_key(id)));
    assert_eq!(o.wire.churn.evicted, 1);
    let ix = o.wire.retained.index(lid).expect("its index");
    assert_eq!(ix.receipt(id).map(|r| r.state(Form::History)), Some(State::Evicted));
}

/// A user message with one PDF a datum (`seed`s its bytes).
fn pdf_message(seeds: &[u32], n: usize) -> Value {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let content: Vec<Value> = seeds
        .iter()
        .map(|&seed| {
            let mut b = b"%PDF-1.7\n".to_vec();
            b.extend((0..n.saturating_sub(9) as u32).map(|i| (i.wrapping_mul(31) ^ seed) as u8));
            let mut out = String::new();
            for c in b.chunks(3) {
                let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
                for k in 0..4 {
                    out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
                }
            }
            json!({"type": "document", "title": format!("{seed}.pdf"), "source": {"type": "base64", "media_type": "application/pdf", "data": out}})
        })
        .collect();
    json!({"role": "user", "content": content, "_synaps_at": at(1)})
}

fn pdf_doc_tab(o: &OpenFiles, session: &str, key: DocKey) -> FileTab {
    FileTab {
        lineage: o.lineage(session).expect("folded"),
        target: Target::Doc(key),
        raw: "d.pdf".into(),
        mode: FileMode::Source,
        own: true,
        anchor: None,
        col: None,
        sel: None,
    }
}

/// P3b-1c (`p3b-source.md` §3): a valid PDF's tab holds its source, as a
/// text tab holds its text: never evicted while it's on screen, kept as
/// an orphan once its row goes; one not yet checked holds nothing.
#[test]
fn a_valid_pdfs_tab_holds_its_source() {
    use crate::wirefiles::PdfState;
    let mut o = OpenFiles::default();
    let m = pdf_message(&[1, 2], 3000);
    let keys: Vec<DocKey> = synaps_client::transcript::docs::chips(m["content"].as_array().unwrap(), 0).iter().map(|c| c.key).collect();
    o.attached(&mut attached("s", "c1", &[m], &[]));
    let l = o.lineage("s").unwrap();
    o.look(1, &pdf_doc_tab(&o, "s", keys[0]), true);
    assert_eq!((o.holds(), o.pdf_source(1)), (0, None), "being checked: nothing held");
    o.wire.run_doc_jobs();
    let id = match o.wire.doc(&l, &keys[0]).unwrap().pdf {
        Some(PdfState::Valid(id)) => id,
        other => panic!("{other:?}"),
    };
    o.look(1, &pdf_doc_tab(&o, "s", keys[0]), true);
    o.look(2, &pdf_doc_tab(&o, "s", keys[0]), false);
    assert_eq!(o.holds(), 2);
    assert_eq!(o.pdf_tabs(), [(1, id, true), (2, id, false)]);
    let other = match o.wire.doc(&l, &keys[1]).unwrap().pdf {
        Some(PdfState::Valid(id)) => id,
        other => panic!("{other:?}"),
    };
    // Its session closed: its rows go; the one in tabs stays, an orphan,
    // and the other goes.
    o.listed(&HashSet::new(), &HashSet::new());
    assert!(o.wire.store.contains(id), "kept for its tabs");
    assert!(!o.wire.store.contains(other));
    // The tabs closed: an orphan opened this run, kept within its cap.
    o.frame(&[], &HashSet::new());
    assert!(o.wire.store.contains(id));
    assert_eq!(o.pdf_tabs(), []);
}
