//! Decoding and reducer tests against frames captured from a real 0.11.1
//! daemon (sandbox profile; thinking signatures and home paths redacted),
//! plus hand-written frames shaped exactly as `wire.rs` serialises them
//! (`session_swaps.ndjson`, `daemon_refusals.ndjson`, `bye_detached.json`).
//!
//! Redacting the signatures changed the history, so the `messages_hash` of
//! the two digests after a thinking block (seq 81, 91, 93) in
//! `turn_events.ndjson` were recomputed. The first digest (seq 5) is the
//! daemon's own and checks hash parity.

use std::sync::Arc;

use synaps_client::history::{Hashed, HistoryMirror, HistoryUpdate, ImageBodies, generations_here, hashed_here, messages_hash};
use synaps_client::protocol::*;
use synaps_client::transcript::{ImageSource, ItemKind, ToolStatus, Transcript, TranscriptError, image_bytes_here, text_bytes_here};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn attached(name: &str) -> Box<Attached> {
    let DaemonFrame::Attached(a) = decode_frame(fixture(name).trim()).unwrap() else { panic!("{name}") };
    a
}

fn events(name: &str) -> Vec<(Envelope, SessionEvent)> {
    fixture(name)
        .lines()
        .map(|line| {
            let DaemonFrame::Event(env) = decode_frame(line).unwrap() else { panic!("{line}") };
            let ev = env.decode().unwrap_or_else(|e| panic!("{e}: {line}"));
            assert!(!matches!(ev, SessionEvent::Unknown), "unknown event: {line}");
            (env, ev)
        })
        .collect()
}

fn texts(t: &Transcript) -> Vec<(ItemKind, String)> {
    t.items().iter().map(|i| (i.kind, i.text.clone())).collect()
}

fn history_of(ev: &SessionEvent) -> Option<&Vec<serde_json::Value>> {
    match ev {
        SessionEvent::Stream { event: StreamEvent::Session(SessionStreamEvent::MessageHistory { messages }) } => Some(messages),
        _ => None,
    }
}

#[test]
fn welcome_and_lists_decode() {
    let DaemonFrame::Welcome(w) = decode_frame(fixture("welcome.json").trim()).unwrap() else { panic!() };
    assert_eq!(w.protocol_version, PROTOCOL_VERSION);
    assert_eq!(w.profile.as_deref(), Some("desktopproto"));
    assert_eq!(w.sessions.len(), 2);
    assert_eq!(w.rejected_sessions, 0);
    assert!(w.sessions[0].title.is_some());
    // Its lifetime: no `boot_id` from this (older) daemon.
    let life = w.life();
    assert_eq!((life.boot_id.as_str(), life.generation, life.pid), ("", 1, 3534757));
    let mut v: serde_json::Value = serde_json::from_str(fixture("welcome.json").trim()).unwrap();
    v["boot_id"] = "9f3c61d2a07e45b1".into();
    let DaemonFrame::Welcome(w) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    assert_eq!(w.life().boot_id, "9f3c61d2a07e45b1");
    let DaemonFrame::SessionList { sessions, rejected } = decode_frame(fixture("session_list.json").trim()).unwrap() else { panic!() };
    assert!(sessions.is_empty() || !sessions[0].id.is_empty());
    assert_eq!(rejected, 0);
    assert!(matches!(decode_frame(fixture("pong.json").trim()).unwrap(), DaemonFrame::Pong { .. }));
    assert!(matches!(decode_frame(fixture("bye.json").trim()).unwrap(), DaemonFrame::Bye(None)));
    assert!(matches!(decode_frame(fixture("bye_detached.json").trim()).unwrap(), DaemonFrame::Bye(Some(ByeReason::Detached))));
}

/// M5: one bad entry no longer costs the whole `Welcome` (and so the
/// connection) or freezes the session list.
#[test]
fn one_bad_session_entry_is_skipped_and_counted() {
    let mut w: serde_json::Value = serde_json::from_str(fixture("welcome.json").trim()).unwrap();
    w["sessions"][1]["clients"] = "two".into();
    let DaemonFrame::Welcome(w) = decode_frame(&w.to_string()).unwrap() else { panic!("welcome must survive a bad entry") };
    assert_eq!((w.sessions.len(), w.rejected_sessions), (1, 1));
    let list = r#"{"type":"session_list","sessions":[{"id":"a"},{"no_id":true},{"id":"b","busy":"yes"}]}"#;
    let DaemonFrame::SessionList { sessions, rejected } = decode_frame(list).unwrap() else { panic!() };
    assert_eq!((sessions.len(), rejected), (1, 2));
}

/// `roster`, `park_due` and `evict_due` (the daemon's `SessionMeta`):
/// decoded when sent, empty or `None` from a daemon that omits them, and a
/// bad roster entry costs only itself.
#[test]
fn session_meta_mirrors_roster_and_park_times() {
    let DaemonFrame::SessionList { sessions, .. } = decode_frame(fixture("session_list.json").trim()).unwrap() else { panic!() };
    assert_eq!(sessions[0].park_due.as_deref(), Some("2026-11-13T07:35:22.076213017Z"));
    assert_eq!(sessions[0].evict_due, None);
    assert!(sessions[0].roster.is_empty());
    let list = r#"{"type":"session_list","sessions":[{"id":"a","lifecycle":"parked","evict_due":"2026-11-13T08:35:22Z",
        "roster":[{"id":3,"name":"tui","kind":"tui","mode":"mirror","attached_at_ms":1794555143000},{"id":"x"},
                  {"id":4,"name":"desktop","kind":"rpc","mode":"observe","attached_at_ms":1}]},
        {"id":"b","roster":null}]}"#;
    let DaemonFrame::SessionList { sessions, rejected } = decode_frame(list).unwrap() else { panic!() };
    assert_eq!(rejected, 0);
    let names: Vec<(u64, &str, &str)> = sessions[0].roster.iter().map(|c| (c.id, c.name.as_str(), c.mode.as_str())).collect();
    assert_eq!(names, [(3, "tui", "mirror"), (4, "desktop", "observe")]);
    assert_eq!(sessions[0].evict_due.as_deref(), Some("2026-11-13T08:35:22Z"));
    assert!(sessions[1].roster.is_empty());
    assert_eq!(sessions[1], SessionMeta { id: "b".into(), ..SessionMeta::default() });
}

/// `SessionMeta.subagents_running` (SynapsCLI #410): read from a session
/// list and a welcome; an older daemon omits it, and that is 0.
#[test]
fn session_meta_counts_running_workers() {
    let list = r#"{"type":"session_list","sessions":[{"id":"a","busy":false,"subagents_running":2},{"id":"b","busy":true}]}"#;
    let DaemonFrame::SessionList { sessions, rejected } = decode_frame(list).unwrap() else { panic!() };
    assert_eq!(rejected, 0);
    assert_eq!(
        sessions.iter().map(|s| (s.id.as_str(), s.busy, s.subagents_running)).collect::<Vec<_>>(),
        [("a", false, 2), ("b", true, 0)]
    );
    let DaemonFrame::SessionList { sessions, .. } = decode_frame(fixture("session_list.json").trim()).unwrap() else { panic!() };
    assert!(sessions.iter().all(|s| s.subagents_running == 0), "a daemon from before the field");
    let mut welcome: serde_json::Value = serde_json::from_str(fixture("welcome.json").trim()).unwrap();
    welcome["sessions"][0]["subagents_running"] = serde_json::json!(1);
    let DaemonFrame::Welcome(w) = decode_frame(&welcome.to_string()).unwrap() else { panic!() };
    assert_eq!(w.sessions[0].subagents_running, 1);
}

/// `SessionMeta.workers` (SynapsCLI #416, which replaces #410's
/// `subagents_running`): the count comes from either field. A `workers`
/// value this client can't read leaves the session listed, with 0.
#[test]
fn session_meta_reads_workers_from_either_daemon() {
    let row = r#"{"handle_id":"sa_1","subagent_id":1,"agent_name":"scout","status":"running","started_at":"2026-11-18T12:00:00Z","new_field":true}"#;
    let list = format!(
        r#"{{"type":"session_list","sessions":[
            {{"id":"dev","workers":{{"running":3,"rows":[{row}],"more":2}}}},
            {{"id":"local","subagents_running":2}},
            {{"id":"done","workers":{{"rows":[{row}]}}}},
            {{"id":"odd","workers":"three"}},
            {{"id":"odd2","workers":{{"running":"three"}}}},
            {{"id":"null","workers":null}},
            {{"id":"old"}}
        ]}}"#
    );
    let DaemonFrame::SessionList { sessions, rejected } = decode_frame(&list).unwrap() else { panic!() };
    assert_eq!(rejected, 0, "no session is dropped for its workers");
    assert_eq!(
        sessions.iter().map(|s| (s.id.as_str(), s.workers_running())).collect::<Vec<_>>(),
        [("dev", 3), ("local", 2), ("done", 0), ("odd", 0), ("odd2", 0), ("null", 0), ("old", 0)]
    );
    let mut welcome: serde_json::Value = serde_json::from_str(fixture("welcome.json").trim()).unwrap();
    welcome["sessions"][0]["workers"] = serde_json::json!({"running": 1});
    let DaemonFrame::Welcome(w) = decode_frame(&welcome.to_string()).unwrap() else { panic!() };
    assert_eq!(w.sessions[0].workers_running(), 1);
}

/// `workers.rows` and `more` (SynapsCLI #416): each row the daemon sends,
/// in its order; a row this client can't read (a field missing or of
/// another type) is dropped and the others kept, and the session stays
/// listed with its count.
#[test]
fn session_meta_reads_worker_rows() {
    let list = r#"{"type":"session_list","sessions":[
        {"id":"dev","workers":{"running":2,"more":3,"rows":[
            {"handle_id":"sa_4","subagent_id":4,"agent_name":"spike","model":"claude-opus-4-1","status":"running",
             "started_at":"2026-11-18T12:00:00Z","step":"$ cargo test","tools":3,"new_field":1},
            {"handle_id":"sa_5","subagent_id":5,"agent_name":"shady","status":"running","cancel_requested":true,
             "started_at":"2026-11-18T12:01:00Z"},
            {"handle_id":"sa_6","subagent_id":"six","agent_name":"bad","status":"running","started_at":"2026-11-18T12:02:00Z"},
            {"handle_id":"sa_2","subagent_id":2,"agent_name":"zero","status":"failed",
             "started_at":"2026-11-18T11:00:00Z","finished_at":"2026-11-18T11:05:30Z"}
        ]}},
        {"id":"old","subagents_running":1}
    ]}"#;
    let DaemonFrame::SessionList { sessions, rejected } = decode_frame(list).unwrap() else { panic!() };
    assert_eq!(rejected, 0);
    let w = &sessions[0].workers;
    assert_eq!((w.running, w.more), (2, 3));
    assert_eq!(
        w.rows.iter().map(|r| (r.handle_id.as_str(), r.agent_name.as_str(), r.status.as_str())).collect::<Vec<_>>(),
        [("sa_4", "spike", "running"), ("sa_5", "shady", "running"), ("sa_2", "zero", "failed")],
        "the unreadable row is dropped, the others kept in order"
    );
    let r = &w.rows[0];
    assert_eq!(
        (r.subagent_id, r.model.as_str(), r.step.as_str(), r.tools, r.cancel_requested),
        (4, "claude-opus-4-1", "$ cargo test", 3, false)
    );
    assert_eq!(r.started_at, "2026-11-18T12:00:00Z");
    assert!(w.rows[1].cancel_requested);
    assert_eq!(w.rows[2].finished_at.as_deref(), Some("2026-11-18T11:05:30Z"));
    assert!(sessions[1].workers.rows.is_empty() && sessions[1].workers_running() == 1, "an older daemon: a count, no rows");
}

/// The attach snapshot's `meta.continue_info` (a resume the daemon followed
/// down a compaction chain, F24): decoded; `null` (a 0.11.1 capture),
/// missing (an older daemon) and a shape this client doesn't read (a newer
/// one) are `None`, and the attach still decodes.
#[test]
fn session_meta_carries_continue_info() {
    assert_eq!(attached("attached_history.json").meta.continue_info, None, "null");
    let mut frame: serde_json::Value = serde_json::from_str(fixture("attached_history.json").trim()).unwrap();
    frame["meta"]["continue_info"] = serde_json::json!({"session_id": "j3", "resolved_via": "compacted", "query": "j1",
        "compaction_notice": "Resumed from j1, followed 2 compactions to j3"});
    let DaemonFrame::Attached(a) = decode_frame(&frame.to_string()).unwrap() else { panic!() };
    let ci = a.meta.continue_info.expect("decoded");
    assert_eq!((ci.query.as_str(), ci.session_id.as_str(), ci.compacted()), ("j1", "j3", true));
    frame["meta"]["continue_info"] = serde_json::json!({"session_id": "j1", "resolved_via": null, "query": "j1"});
    let DaemonFrame::Attached(a) = decode_frame(&frame.to_string()).unwrap() else { panic!() };
    assert!(!a.meta.continue_info.unwrap().compacted(), "the journal itself");
    frame["meta"].as_object_mut().unwrap().remove("continue_info");
    let DaemonFrame::Attached(a) = decode_frame(&frame.to_string()).unwrap() else { panic!() };
    assert_eq!(a.meta.continue_info, None, "missing");
    for bad in [
        serde_json::json!("j1"),
        serde_json::json!(["j1", "j3"]),
        serde_json::json!({"session_id": 3, "resolved_via": "compacted", "query": "j1"}),
        serde_json::json!({"session_id": "j3", "resolved_via": {"kind": "compacted"}, "query": "j1"}),
    ] {
        frame["meta"]["continue_info"] = bad.clone();
        let DaemonFrame::Attached(a) = decode_frame(&frame.to_string()).unwrap() else { panic!("{bad}: the attach decodes") };
        assert_eq!(a.meta.continue_info, None, "{bad}");
        assert!(!a.meta.id.is_empty(), "{bad}: the rest of the meta is read");
    }
}

/// M5: a new variant is `Ok(Unknown)`; a known one that changed shape is a
/// `DecodeError` naming it.
#[test]
fn shape_drift_is_an_error_not_unknown() {
    let env: Envelope = serde_json::from_str(r#"{"session_id":"s","event":{"ev":"brand_new","x":1}}"#).unwrap();
    assert!(matches!(env.decode(), Ok(SessionEvent::Unknown)));
    let env: Envelope = serde_json::from_str(r#"{"session_id":"s","event":{"ev":"prompt","request":{"id":"seven"}}}"#).unwrap();
    let err = env.decode().unwrap_err();
    assert_eq!(err.kind, "event:prompt");
    assert!(env.into_event().is_err());
}

#[test]
fn attached_with_history_renders() {
    let a = attached("attached_history.json");
    assert_eq!(a.conversation.api_messages.len(), 4);
    assert_eq!(a.client, 2);
    assert_eq!(a.client_input, ClientInput::Shared);
    assert_eq!(a.roster.len(), 1);
    assert_eq!(a.roster[0].mode, "observe");
    assert_eq!(a.clients, vec![(2, ClientKind::Attach)]);
    assert_eq!(a.conversation.tokens["cache_creation"], 4748);
    assert_eq!(a.conversation.tokens["input"], 84);
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    let kinds: Vec<_> = t.items().iter().map(|i| i.kind).collect();
    assert_eq!(kinds[0], ItemKind::User);
    assert!(kinds.contains(&ItemKind::Thinking));
    assert!(kinds.contains(&ItemKind::Assistant));
    let tool = t.items().iter().find(|i| i.kind == ItemKind::Tool).unwrap().tool.as_ref().unwrap();
    assert_eq!(tool.name, "bash");
    assert_eq!(tool.status, Some(ToolStatus::Done));
    assert_eq!(tool.result, "hi\n");
    assert!(t.items().iter().any(|i| i.text.contains("```python")));
}

/// Shady #81 round 4: the notice leaves the engine's slot unknown, not
/// empty, and not the last digest's (here it held "A"): the history asked
/// for again has no slot. Only an event on this stream that states it
/// says it, at its place (round 6): a digest after the notice, a
/// `Dequeued` (the daemon took the slot: empty), or an attach's snapshot.
/// A `SteeringDelivered` or a `Steered` doesn't. A replay's notice is a
/// past connection's, and a replay's `Dequeued` is from before the
/// snapshot, which says the slot.
#[test]
fn a_lag_notice_leaves_the_slot_unknown_until_a_word_after_it() {
    let ev = |v: serde_json::Value| decode_event(&v).unwrap();
    let a = attached("attached_history.json");
    let held = a.conversation.api_messages.clone();
    let digest = |q: Option<&str>| {
        ev(
            serde_json::json!({"ev": "conversation", "digest": {"messages_len": held.len(), "messages_hash": messages_hash(&held), "queued_message": q}}),
        )
    };
    let lag = |n: u32| ev(serde_json::json!({"ev": "system_notice", "text": format!("event stream lagged; {n} dropped")}));
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    assert!(t.slot_known() && t.queued_message().is_none(), "the snapshot's");
    t.apply(&digest(Some("A")));
    assert_eq!((t.slot_known(), t.queued_message()), (true, Some("A")));
    t.apply(&lag(4));
    assert!(!t.slot_known(), "the notice");
    t.apply_update(&HistoryUpdate::Replace { messages: held.clone() }).unwrap();
    assert!(t.history_settled() && !t.slot_known(), "the history asked for again has no slot");
    t.apply(&digest(None));
    assert_eq!((t.slot_known(), t.queued_message()), (true, None), "a digest after it");
    t.apply(&digest(Some("B")));
    t.apply(&lag(2));
    t.apply(&ev(serde_json::json!({"ev": "stream", "event": {"kind": "agent", "agent": "steering_delivered", "message": "B"}})));
    assert!(!t.slot_known(), "a SteeringDelivered: the slot cleared only if it held that, and a digest then says so");
    t.apply(&ev(serde_json::json!({"ev": "steered", "text": "C", "delivered": true})));
    assert!(!t.slot_known(), "a Steered: a driver's leaves the slot");
    t.apply(&ev(serde_json::json!({"ev": "dequeued", "text": "C"})));
    assert_eq!((t.slot_known(), t.queued_message()), (true, None), "a Dequeued: taken, empty");
    t.apply(&digest(Some("D")));
    t.apply(&ev(serde_json::json!({"ev": "dequeued", "text": "D"})));
    assert_eq!((t.slot_known(), t.queued_message()), (true, None), "a Dequeued, no gap: empty too");
    t.apply(&lag(1));
    t.load_attached(&a).unwrap();
    assert_eq!((t.slot_known(), t.queued_message()), (true, None), "an attach's snapshot");
    let mut v: serde_json::Value = serde_json::from_str(fixture("attached_history.json").trim()).unwrap();
    v["replay"] = serde_json::json!([{"session_id": a.meta.id, "seq": 1, "ts": "t",
        "event": {"ev": "system_notice", "text": "event stream lagged; 5 dropped"}}]);
    let DaemonFrame::Attached(replayed) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    t.load_attached(&replayed).unwrap();
    assert!(t.slot_known(), "a replay's notice");
    v["conversation"]["queued_message"] = serde_json::json!("Q");
    v["replay"] = serde_json::json!([{"session_id": a.meta.id, "seq": 1, "ts": "t", "event": {"ev": "dequeued", "text": "P"}}]);
    let DaemonFrame::Attached(replayed) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    t.load_attached(&replayed).unwrap();
    assert_eq!((t.slot_known(), t.queued_message()), (true, Some("Q")), "a replay's Dequeued: the snapshot's slot");
}

/// The daemon's "event stream lagged" notice (events dropped for this
/// client): said as a notice, and not settled until the history asked for
/// again lands. The digest from before the notice is no word on that
/// history (here one the gap moved past); a digest after it alone doesn't
/// settle it, and one the history then outgrew waits for the next. A
/// replay's notice is a past connection's; an attach's snapshot is fresh.
#[test]
fn a_lag_notice_unsettles_until_the_history_asked_for_again() {
    let ev = |v: serde_json::Value| decode_event(&v).unwrap();
    let digest = |m: &[serde_json::Value]| {
        ev(serde_json::json!({"ev": "conversation", "digest": {"messages_len": m.len(), "messages_hash": messages_hash(m)}}))
    };
    let lag = |n: u32| ev(serde_json::json!({"ev": "system_notice", "text": format!("event stream lagged; {n} dropped")}));
    let more = |m: &[serde_json::Value], n: usize| {
        let mut m = m.to_vec();
        for i in 0..n {
            m.push(serde_json::json!({"role": if i % 2 == 0 { "user" } else { "assistant" }, "content": format!("after the gap {i}")}));
        }
        m
    };
    let a = attached("attached_history.json");
    let held = a.conversation.api_messages.clone();
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    t.apply(&digest(&held));
    assert!(t.history_settled() && !t.resyncing());
    t.apply(&lag(12));
    assert!(t.resyncing() && !t.history_settled(), "the notice");
    assert_eq!(t.items().last().map(|i| (i.kind, i.text.as_str())), Some((ItemKind::Notice, "event stream lagged; 12 dropped")));
    let after = more(&held, 2);
    t.apply_update(&HistoryUpdate::Replace { messages: after.clone() }).unwrap();
    assert!(t.history_settled() && !t.resyncing(), "the history asked for again, past the digest before the gap");
    t.apply(&lag(3));
    t.apply(&digest(&after));
    assert!(!t.history_settled(), "a digest after the notice alone");
    let later = more(&after, 2);
    t.apply_update(&HistoryUpdate::Replace { messages: later.clone() }).unwrap();
    assert!(!t.resyncing() && !t.history_settled(), "the history outgrew that digest");
    t.apply(&digest(&later));
    assert!(t.history_settled(), "its own");
    t.apply(&lag(1));
    t.load_attached(&a).unwrap();
    assert!(t.history_settled() && !t.resyncing(), "an attach's snapshot");
    let mut v: serde_json::Value = serde_json::from_str(fixture("attached_history.json").trim()).unwrap();
    v["replay"] = serde_json::json!([{"session_id": a.meta.id, "seq": 1, "ts": "t",
        "event": {"ev": "system_notice", "text": "event stream lagged; 5 dropped"}}]);
    let DaemonFrame::Attached(replayed) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    t.load_attached(&replayed).unwrap();
    assert!(t.history_settled() && !t.resyncing(), "a replay's notice");
}

/// API 6: a `Digest` attach is refused, not silently rendered empty.
#[test]
fn a_digest_attach_is_refused() {
    let mut v: serde_json::Value = serde_json::from_str(fixture("attached_history.json").trim()).unwrap();
    v["conversation"]["api_messages"] = serde_json::json!([]);
    let DaemonFrame::Attached(a) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    assert_eq!(Transcript::new().load_attached(&a), Err(TranscriptError::DigestHistory));
}

/// L4: a re-attach to the same session (a reload) keeps every row id.
#[test]
fn reattach_keeps_row_ids() {
    let a = attached("attached_history.json");
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    let ids: Vec<u64> = t.items().iter().map(|i| i.id).collect();
    t.load_attached(&a).unwrap();
    assert_eq!(ids, t.items().iter().map(|i| i.id).collect::<Vec<_>>());
}

/// A re-attach that brings the same history back keeps every row's `rev`
/// too (a UI's cached rows stay valid); a row that changed gets a `rev`
/// past every one it had.
#[test]
fn reattach_keeps_revs_of_unchanged_rows() {
    let a = attached("attached_history.json");
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    let before: Vec<(u64, u64)> = t.items().iter().map(|i| (i.id, i.rev)).collect();
    t.load_attached(&a).unwrap();
    assert_eq!(before, t.items().iter().map(|i| (i.id, i.rev)).collect::<Vec<_>>());
    let mut b = a.clone();
    let text = b
        .conversation
        .api_messages
        .iter_mut()
        .rev()
        .filter(|m| m["role"] == "assistant")
        .find_map(|m| m["content"].as_array_mut()?.iter_mut().find(|blk| blk["type"] == "text"))
        .expect("a reply with text");
    text["text"] = serde_json::json!("a different reply");
    t.load_attached(&b).unwrap();
    let after: Vec<(u64, u64)> = t.items().iter().map(|i| (i.id, i.rev)).collect();
    assert_eq!(after.len(), before.len());
    let changed: Vec<usize> = (0..after.len()).filter(|&k| after[k] != before[k]).collect();
    assert!(!changed.is_empty(), "the edited reply changed");
    for k in changed {
        assert_eq!(after[k].0, before[k].0, "same id");
        assert!(after[k].1 > before[k].1, "a newer rev");
    }
}

#[test]
fn a_real_turn_streams_into_the_same_transcript_as_its_history() {
    let mut t = Transcript::new();
    t.load_attached(&attached("attached_create.json")).unwrap();
    assert!(t.is_empty());
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    for (_, ev) in events("turn_events.ndjson") {
        *kinds.entry(format!("{ev:?}").split([' ', '{', '(']).next().unwrap().to_string()).or_default() += 1;
        t.apply(&ev);
    }
    assert!(kinds["Stream"] > 50, "{kinds:?}");
    assert!(!t.busy());
    // Live rows were replaced by the final MessageHistory: same shape as a re-attach.
    let mut fresh = Transcript::new();
    fresh.load_attached(&attached("attached_history.json")).unwrap();
    assert_eq!(texts(&t), texts(&fresh));
    let splice = t.take_splice().unwrap();
    assert_eq!(splice.start, 0);
    assert_eq!(splice.new_len, t.len());
    assert!(t.take_splice().is_none());
}

/// Message times: a history row carries its message's `_synaps_at`; a live
/// row the `ts` of the event that started it, and keeps it when its
/// history form lands (the daemon dates a message when its round ends:
/// here the thinking streamed from 07:34:28, the history says 07:34:30).
/// A legacy message has none.
#[test]
fn rows_carry_their_message_times() {
    let at = |t: &Transcript| t.items().iter().map(|i| (i.kind, i.at.as_deref().map(str::to_string))).collect::<Vec<_>>();
    let mut fresh = Transcript::new();
    fresh.load_attached(&attached("attached_history.json")).unwrap();
    let want: Vec<_> = at(&fresh);
    let s = |v: &str| Some(v.to_string());
    assert_eq!(want[0], (ItemKind::User, s("2026-11-13T07:34:27Z")));
    assert!(want[1..want.len() - 1].iter().all(|(_, t)| *t == s("2026-11-13T07:34:30Z")), "{want:?}");
    assert_eq!(want.last().unwrap(), &(ItemKind::Assistant, s("2026-11-13T07:34:32Z")));

    // Live: a row has the `ts` of the event that started it, from then on.
    let mut t = Transcript::new();
    t.load_attached(&attached("attached_create.json")).unwrap();
    let mut first: Vec<(u64, String)> = Vec::new();
    for (env, ev) in events("turn_events.ndjson") {
        t.apply_at(&ev, &env.ts);
        for i in t.items() {
            let at = i.at.as_deref().unwrap_or_else(|| panic!("row {} has a time", i.id));
            match first.iter().find(|(id, _)| *id == i.id) {
                Some((_, ts)) => assert_eq!(at, ts, "row {} keeps its first time", i.id),
                None => first.push((i.id, at.to_string())),
            }
        }
    }
    let thinking = t.items().iter().find(|i| i.kind == ItemKind::Thinking).unwrap();
    assert_eq!(thinking.at.as_deref(), Some("2026-11-13T07:34:28.569949873Z"), "not the history's 07:34:30");
    assert_eq!(at(&t).iter().map(|r| r.0).collect::<Vec<_>>(), want.iter().map(|r| r.0).collect::<Vec<_>>());
    // A re-attach (a reload) keeps them; a fresh one has the history's.
    let seen = at(&t);
    t.load_attached(&attached("attached_history.json")).unwrap();
    assert_eq!(at(&t), seen);

    // Legacy history: no time, never one made up.
    let mut old = Transcript::new();
    old.apply_history(&[serde_json::json!({"role": "user", "content": "hi"})]);
    assert_eq!(old.items()[0].at, None);
    // A live row keeps its time when its history form has none; another
    // message at its id never takes it.
    old.apply_at(
        &SessionEvent::TurnStarted { turn_baseline: 1, trigger: "user".into(), user_text: Some("again".into()) },
        "2026-11-13T07:40:00.5Z",
    );
    let row = old.items()[1].id;
    let both = [serde_json::json!({"role": "user", "content": "hi"}), serde_json::json!({"role": "user", "content": "again"})];
    old.apply_history(&both);
    assert_eq!((old.items()[1].id, old.items()[1].at.as_deref()), (row, Some("2026-11-13T07:40:00.5Z")));
    // A swapped conversation (cleared, resumed, compacted) reuses the ids,
    // even for the same text: its legacy rows get no time of the old one's.
    old.apply_at(&SessionEvent::Cleared { session_id: String::new() }, "2026-11-13T07:41:00Z");
    old.apply_update(&HistoryUpdate::Replace { messages: both.to_vec() }).unwrap();
    assert_eq!(old.items()[1].id, row, "the id is reused");
    assert!(old.items().iter().filter(|i| !i.is_note()).all(|i| i.at.is_none()), "{:?}", at(&old));
    old.apply_update(&HistoryUpdate::Replace { messages: vec![serde_json::json!({"role": "user", "content": "other"}); 2] }).unwrap();
    assert!(old.items().iter().filter(|i| !i.is_note()).all(|i| i.at.is_none()), "{:?}", at(&old));
}

/// A swap the client sees no replacement for (a resume of the journal it
/// shows: the digest matches) leaves first times on: the turn after it
/// keeps its live times when its history lands, as any other.
#[test]
fn a_swap_with_no_replacement_keeps_live_times() {
    let mut t = Transcript::new();
    let a = attached("attached_create.json");
    t.load_attached(&a).unwrap();
    let id = a.meta.journal_id.clone();
    let resumed = SessionEvent::Resumed { id: 1, old_id: id.clone(), new_id: id, via: None, clamp_notice: None };
    t.apply_at(&resumed, "2026-11-13T07:34:20Z");
    let mut appends = 0;
    for (env, ev) in events("turn_events.ndjson") {
        appends += usize::from(history_of(&ev).is_some());
        t.apply_at(&ev, &env.ts);
    }
    assert_eq!(appends, 3, "every round's history is an append");
    let thinking = t.items().iter().find(|i| i.kind == ItemKind::Thinking).unwrap();
    assert_eq!(thinking.at.as_deref(), Some("2026-11-13T07:34:28.569949873Z"), "not the history's 07:34:30");
}

/// A re-attach after a clear made while the tab was detached (in the TUI,
/// another window): the daemon session is the same, its journal is new,
/// and the same question asked again is another message. Its row reuses
/// the id and has the snapshot's time, not the old one's. The journal is
/// the conversation header's: the attach's `meta.journal_id` still names
/// the one the session started with, as 0.11.1 sends it. A reload of the
/// same journal keeps the first times, and a clear seen live moves the
/// journal the next re-attach is compared with.
#[test]
fn a_reattach_after_a_clear_elsewhere_carries_no_time() {
    let mut t = Transcript::new();
    t.load_attached(&attached("attached_history.json")).unwrap();
    let asked = t.items()[0].clone();
    assert_eq!((asked.kind, asked.at.as_deref()), (ItemKind::User, Some("2026-11-13T07:34:27Z")));
    let again = |journal: &str, at: &str| {
        let mut b = attached("attached_history.json");
        assert_eq!(b.meta.journal_id, "20261113-073427-5fde", "the meta keeps the first journal");
        b.conversation.header["id"] = serde_json::json!(journal);
        let first = b.conversation.api_messages[0].clone();
        b.conversation.api_messages =
            vec![first, serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": "Another answer."}]})];
        for m in &mut b.conversation.api_messages {
            m["_synaps_at"] = serde_json::json!(at);
        }
        b.conversation.messages_len = 2;
        b
    };
    let at = |t: &Transcript| t.items().iter().filter(|i| !i.is_note()).map(|i| i.at.as_deref().map(str::to_string)).collect::<Vec<_>>();
    let s = |v: &str| Some(v.to_string());

    t.load_attached(&again("20261113-090000-c1ea", "2026-11-13T09:00:00Z")).unwrap();
    assert_eq!((t.items()[0].id, t.items()[0].text.as_str()), (asked.id, asked.text.as_str()), "the same session: the id is reused");
    assert_eq!(at(&t), [s("2026-11-13T09:00:00Z"), s("2026-11-13T09:00:00Z")], "the new conversation's times");

    // A reload of that journal: the first times stay.
    t.load_attached(&again("20261113-090000-c1ea", "2026-11-13T09:05:00Z")).unwrap();
    assert_eq!(at(&t), [s("2026-11-13T09:00:00Z"), s("2026-11-13T09:00:00Z")]);

    // A clear seen live: the next re-attach to its journal is a reload.
    t.apply_at(&SessionEvent::Cleared { session_id: "20261113-091000-d2fb".into() }, "2026-11-13T09:10:00Z");
    let cleared = again("20261113-091000-d2fb", "2026-11-13T09:11:00Z");
    t.apply_update(&HistoryUpdate::Replace { messages: cleared.conversation.api_messages.clone() }).unwrap();
    assert_eq!(at(&t), [s("2026-11-13T09:11:00Z"), s("2026-11-13T09:11:00Z")], "swapped: no carry");
    t.load_attached(&again("20261113-091000-d2fb", "2026-11-13T09:15:00Z")).unwrap();
    assert_eq!(at(&t), [s("2026-11-13T09:11:00Z"), s("2026-11-13T09:11:00Z")], "the same journal: kept");
}

/// H1/M6: the client's path. Every `MessageHistory` of a real turn is an
/// append carrying only the new messages, every digest matches the mirror
/// (no resync), and the result equals a fresh attach.
#[test]
fn a_real_turn_through_the_mirror_appends_and_digests_match() {
    let a = attached("attached_create.json");
    let mut mirror = HistoryMirror::new(&a.conversation.api_messages);
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    let mut appended = Vec::new();
    for (_, ev) in events("turn_events.ndjson") {
        if let Some(messages) = history_of(&ev) {
            let up = mirror.update(messages.clone());
            let HistoryUpdate::Append { base_len, messages } = &up else { panic!("not append-shaped: {up:?}") };
            appended.push((*base_len, messages.len()));
            t.apply_update(&up).unwrap();
            continue;
        }
        if let SessionEvent::Conversation { digest } = &ev {
            assert!(mirror.matches(digest), "digest {} != mirror", digest.messages_len);
        }
        t.apply(&ev);
    }
    assert_eq!(appended, vec![(0, 1), (1, 2), (3, 1)]);
    let mut fresh = Transcript::new();
    fresh.load_attached(&attached("attached_history.json")).unwrap();
    assert_eq!(texts(&t), texts(&fresh));
}

/// Shady #187's follow-up: with what the client's reader hashed handed
/// over (an attach's `Attached::hashed`, each update's `Hashed`), a real
/// turn is folded without hashing a byte (or a generation) on the
/// transcript's thread, and the conversation check is as it was: each
/// digest settles it; one that disagrees on the hash alone doesn't.
#[test]
fn a_real_turn_with_the_readers_hashes_hashes_nothing_here() {
    let mut a = attached("attached_create.json");
    let mut mirror = HistoryMirror::new(&a.conversation.api_messages);
    a.hashed = Some(Hashed::of(&a.conversation.api_messages));
    let mut t = Transcript::new();
    let (before, gens) = (hashed_here(), generations_here());
    t.load_attached(&a).unwrap();
    let mut here = hashed_here() - before;
    assert_eq!(generations_here(), gens, "its generation taken");
    let mut digests = 0;
    for (_, ev) in events("turn_events.ndjson") {
        if let Some(messages) = history_of(&ev) {
            let (up, hashed) = mirror.update_hashed(messages.clone());
            let (before, gens) = (hashed_here(), generations_here());
            t.apply_hashed(&up, Some(hashed)).unwrap();
            here += hashed_here() - before;
            assert_eq!(generations_here(), gens, "its first's generation taken");
            continue;
        }
        t.apply(&ev);
        if let SessionEvent::Conversation { digest } = &ev {
            assert!(mirror.matches(digest));
            assert!(t.history_settled(), "digest {} settles it", digest.messages_len);
            digests += 1;
        }
    }
    assert_eq!((here, digests > 0), (0, true), "nothing hashed here");
    let off = ConversationDigest { messages_len: mirror.len(), messages_hash: mirror.hash() ^ 1, ..Default::default() };
    t.apply(&SessionEvent::Conversation { digest: off });
    assert!(!t.history_settled(), "a digest that disagrees on the hash");
    let mut fresh = Transcript::new();
    fresh.load_attached(&attached("attached_history.json")).unwrap();
    assert_eq!(texts(&t), texts(&fresh));
}

/// The hash is the daemon's: the first digest of the capture is unredacted.
#[test]
fn messages_hash_matches_the_daemon() {
    let evs = events("turn_events.ndjson");
    let first = evs.iter().find_map(|(_, e)| history_of(e)).unwrap();
    let digest = evs
        .iter()
        .find_map(|(_, e)| match e {
            SessionEvent::Conversation { digest } => Some(digest.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(digest.messages_len, 1);
    assert_eq!(messages_hash(first), digest.messages_hash);
    assert_eq!(digest.messages_hash, 10052227065817030572);
}

/// H1: `/resume`, compaction and `/clear` send no `MessageHistory`, only a
/// digest. The mirror flags each one and the re-queried history replaces
/// the transcript: no old rows, no splice of two conversations.
#[test]
fn resume_compaction_and_clear_replace_the_transcript() {
    let a = attached("attached_history.json");
    let mut mirror = HistoryMirror::new(&a.conversation.api_messages);
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    let old_rows = texts(&t);
    let evs = events("session_swaps.ndjson");
    let mut queries = 0;
    let mut pending = None;
    for (_, ev) in &evs {
        match ev {
            SessionEvent::Conversation { digest } if !mirror.matches(digest) => {
                if digest.messages_len == 0 {
                    let up = HistoryUpdate::Replace { messages: vec![] };
                    mirror.reset(&[]);
                    t.apply_update(&up).unwrap();
                } else {
                    queries += 1;
                    pending = Some(digest.clone());
                }
            }
            SessionEvent::QueryResult { value, .. } => {
                let messages = value.as_array().unwrap().clone();
                let up = mirror.resynced(messages, pending.take().as_ref());
                assert!(matches!(up, HistoryUpdate::Replace { .. }));
                t.apply_update(&up).unwrap();
                assert!(mirror.hash_trusted(), "the hash must agree with the daemon's");
            }
            _ => {}
        }
        t.apply(ev);
        if let SessionEvent::QueryResult { .. } = ev {
            let rows = texts(&t);
            assert!(old_rows.iter().all(|r| !rows.contains(r) || r.0 == ItemKind::Notice), "old conversation still shown: {rows:?}");
        }
        if let SessionEvent::Resumed { .. } = ev {
            assert!(texts(&t).iter().any(|(_, s)| s.contains("resumed")));
        }
    }
    assert_eq!(queries, 2, "resume and compaction need a re-query; clear does not");
    // After /clear: no history rows at all, only this turn's notes.
    assert_eq!(t.history_len(), 0);
    assert!(t.items().iter().all(|i| i.is_note()), "{:?}", texts(&t));
    assert!(texts(&t).iter().any(|(_, s)| s == "conversation cleared"));
}

/// H2: the typed `Refused` event decodes (it used to be `Unknown`) and says
/// whose command it was.
#[test]
fn refusals_decode() {
    let evs = events("session_swaps.ndjson");
    let refused: Vec<_> = evs
        .iter()
        .filter_map(|(_, e)| match e {
            SessionEvent::Refused { client, command, reason } => Some((*client, command.clone(), reason.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(refused.len(), 2);
    assert_eq!(refused[0].0, 2);
    assert_eq!(refused[0].1, "submit");
    assert!(refused[0].2.contains("exclusive"));
    assert!(evs.iter().any(|(_, e)| matches!(e, SessionEvent::InputOwnerChanged { to: Some(2), reason, .. } if reason == "takeover")));
    let frames: Vec<_> = fixture("daemon_refusals.ndjson").lines().map(|l| decode_frame(l).unwrap()).collect();
    assert!(matches!(&frames[0], DaemonFrame::Error { message, .. } if message.starts_with("refused: ")));
    assert!(matches!(&frames[1], DaemonFrame::Error { message, .. } if message == RELOADING_REFUSAL));
    assert!(matches!(&frames[3], DaemonFrame::Refused { reason, .. } if refuse_kind(reason) == "busy"));
}

/// M3: notes (subagent, notices, errors) survive the per-round history
/// refold, after the round's rows; reused ids skip over other kinds.
#[test]
fn notes_survive_refolds() {
    use serde_json::json;
    let mut t = Transcript::new();
    t.apply_history(&[json!({"role": "user", "content": "go"})]);
    t.apply(&SessionEvent::TurnStarted { turn_baseline: 1, trigger: "user".into(), user_text: None });
    t.apply(&SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::Text { text: "working".into() }) });
    let streamed_id = t.items().last().unwrap().id;
    t.apply(&SessionEvent::Stream {
        event: StreamEvent::Agent(AgentEvent::SubagentStart { subagent_id: 1, agent_name: "scout".into(), task_preview: "look".into() }),
    });
    t.apply(&SessionEvent::Stream { event: StreamEvent::Session(SessionStreamEvent::Error { message: "rate limited".into() }) });
    let round =
        vec![json!({"role": "user", "content": "go"}), json!({"role": "assistant", "content": [{"type": "text", "text": "working"}]})];
    t.apply_history(&round);
    let rows = texts(&t);
    assert_eq!(rows[1], (ItemKind::Assistant, "working".into()));
    assert!(rows[2].1.contains("subagent scout started"), "{rows:?}");
    assert_eq!(rows[3], (ItemKind::Error, "rate limited".into()));
    // The assistant row kept its id although a note came before it in the
    // rows being replaced.
    assert_eq!(t.items()[1].id, streamed_id);
    // Another round: the notes stay where they were.
    let mut round2 = round.clone();
    round2.push(json!({"role": "user", "content": "more"}));
    t.apply_history(&round2);
    let rows = texts(&t);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[4], (ItemKind::User, "more".into()));
    // A rewrite (same length, replaced) keeps them too, anchored.
    t.apply_update(&HistoryUpdate::Replace { messages: round2.clone() }).unwrap();
    assert_eq!(texts(&t), rows);
}

/// A re-attach's replay adds no note the transcript already shows. A note
/// knows its event by the envelope (`seq`, `ts`), and the replay is the
/// same envelopes again (SynapsCLI keeps a turn's events, the finished
/// turn's too, until the next one starts). Text says nothing: the same
/// words steered twice are two events, two notes. A transcript that never
/// showed them (another session's tab, a fresh window) gets each once; an
/// event with a `seq` seen before at another time (an actor made anew
/// numbers from 0 again) is another event.
#[test]
fn a_replay_adds_no_note_already_shown() {
    use serde_json::json;
    let a = attached("attached_history.json");
    let env = |seq: u64, ts: &str, event: serde_json::Value| json!({"session_id": a.meta.id, "seq": seq, "ts": ts, "event": event});
    let steer = |text: &str| json!({"ev": "steered", "text": text, "delivered": true});
    let turn = vec![
        env(100, "2026-12-02T05:20:25Z", steer("faster")),
        env(101, "2026-12-02T05:20:26Z", steer("faster")),
        env(102, "2026-12-02T05:20:27Z", json!({"ev": "system_notice", "text": "parked: background shells closed"})),
        env(103, "2026-12-02T05:20:28Z", json!({"ev": "stream", "event": {"kind": "session", "session": "done"}})),
    ];
    let notes = |t: &Transcript| t.items().iter().filter(|i| i.is_note()).map(|i| i.text.clone()).collect::<Vec<_>>();
    let shown = ["steered: faster", "steered: faster", "parked: background shells closed"];
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    for e in &turn {
        let mut frame = e.clone();
        frame["type"] = json!("event");
        let DaemonFrame::Event(e) = decode_frame(&frame.to_string()).unwrap() else { panic!() };
        t.apply_seq(&e.decode().unwrap(), e.seq, &e.ts, &EventMeta::of(&e.event));
    }
    assert_eq!(notes(&t), shown);
    let mut v: serde_json::Value = serde_json::from_str(fixture("attached_history.json").trim()).unwrap();
    v["replay"] = json!(turn);
    let DaemonFrame::Attached(again) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    let rows = texts(&t);
    for _ in 0..3 {
        t.load_attached(&again).unwrap();
        assert_eq!(texts(&t), rows, "a re-attach: the same rows");
    }
    let mut fresh = Transcript::new();
    fresh.load_attached(&again).unwrap();
    assert_eq!(notes(&fresh), shown, "never shown: each once");
    v["replay"] = json!([env(100, "2026-12-02T06:00:00Z", steer("faster"))]);
    let DaemonFrame::Attached(anew) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    t.load_attached(&anew).unwrap();
    assert_eq!(notes(&t).len(), 4, "seq 100 at another time: another event");
}

/// M4: an abort leaves no tool "running" and nothing streaming.
#[test]
fn abort_settles_tools() {
    let mut t = Transcript::new();
    t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: "user".into(), user_text: Some("run".into()) });
    for id in ["a", "b"] {
        t.apply(&SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolUseStart { tool_name: "bash".into(), tool_id: id.into() }) });
    }
    t.apply(&SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolQueued { tool_id: "b".into() }) });
    t.apply(&SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::Text { text: "and".into() }) });
    t.apply(&SessionEvent::Aborted { context_saved: true });
    assert!(!t.busy());
    assert!(t.items().iter().all(|i| !i.streaming));
    let statuses: Vec<_> = t.items().iter().filter_map(|i| i.tool.as_ref()?.status).collect();
    assert_eq!(statuses, vec![ToolStatus::Cancelled, ToolStatus::Cancelled]);
    assert!(texts(&t).iter().any(|(_, s)| s == "turn aborted"));
}

/// An append that does not follow the folded history is refused (resync).
#[test]
fn an_out_of_sync_append_is_refused() {
    let mut t = Transcript::new();
    let up = HistoryUpdate::Append { base_len: 3, messages: vec![serde_json::json!({"role": "user", "content": "x"})] };
    assert_eq!(t.apply_update(&up), Err(TranscriptError::OutOfSync { have: 0, base_len: 3 }));
}

#[test]
fn unknown_frames_events_and_fields_are_tolerated() {
    assert!(matches!(decode_frame(r#"{"type":"from_the_future","x":1}"#).unwrap(), DaemonFrame::Unknown(k) if k == "from_the_future"));
    assert!(matches!(decode_frame(r#"{"type":"welcome","protocol_version":"three"}"#).unwrap(), DaemonFrame::Malformed { .. }));
    let f = decode_frame(r#"{"type":"event","session_id":"s","seq":1,"ts":"t","event":{"ev":"brand_new","payload":[1]},"extra":true}"#)
        .unwrap();
    let DaemonFrame::Event(env) = f else { panic!() };
    assert!(matches!(env.decode(), Ok(SessionEvent::Unknown)));
    let env: Envelope =
        serde_json::from_str(r#"{"session_id":"s","event":{"ev":"stream","event":{"kind":"llm","llm":"hologram","x":1}}}"#).unwrap();
    assert!(matches!(env.decode(), Ok(SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::Unknown) })));
    let env: Envelope = serde_json::from_str(r#"{"session_id":"s","event":{"ev":"stream","event":{"kind":"telepathy"}}}"#).unwrap();
    assert!(matches!(env.decode(), Ok(SessionEvent::Stream { event: StreamEvent::Unknown })));
    let env: Envelope = serde_json::from_str(r#"{"session_id":"s","event":{"ev":"idle","new_field":{"a":1}}}"#).unwrap();
    assert!(matches!(env.decode(), Ok(SessionEvent::Idle)));
    let bye = decode_frame(r#"{"type":"bye","reason":{"bye":"reloading","generation":2,"retry_after_ms":500}}"#).unwrap();
    assert!(matches!(bye, DaemonFrame::Bye(Some(ByeReason::Reloading { generation: 2, retry_after_ms: 500 }))));
    let bye = decode_frame(r#"{"type":"bye","reason":{"bye":"sabbatical"}}"#).unwrap();
    assert!(matches!(bye, DaemonFrame::Bye(Some(ByeReason::Unknown))));
    assert!(decode_frame("not json").is_err());
}

#[test]
fn client_frames_encode_as_the_daemon_expects() {
    let id = synaps_client::Identity::desktop();
    let hello = encode_frame(&ClientFrame::Hello(id.hello(None))).unwrap();
    let v: serde_json::Value = serde_json::from_str(&hello).unwrap();
    assert_eq!(v["type"], "hello");
    assert_eq!(v["protocol_version"], 3);
    assert_eq!(v["client"]["kind"], "attach");
    assert_eq!(v["client"]["name"], "desktop");
    assert_eq!(v["client"]["history"], "full");
    assert!(v.get("env").is_none());
    let submit =
        encode_frame(&ClientFrame::Cmd { session_id: "s".into(), cmd: SessionCommand::Submit { text: "hi".into(), attachments: vec![] } })
            .unwrap();
    assert_eq!(submit, "{\"type\":\"cmd\",\"session_id\":\"s\",\"cmd\":{\"cmd\":\"submit\",\"text\":\"hi\",\"attachments\":[]}}\n");
    let cancel = encode_frame(&ClientFrame::Cmd { session_id: "s".into(), cmd: SessionCommand::Cancel }).unwrap();
    assert_eq!(cancel, "{\"type\":\"cmd\",\"session_id\":\"s\",\"cmd\":{\"cmd\":\"cancel\"}}\n");
    let attach = encode_frame(&ClientFrame::Attach(Attach::Existing { session_id: "s".into(), mode: AttachMode::Observe })).unwrap();
    assert_eq!(attach, "{\"type\":\"attach\",\"attach\":\"existing\",\"session_id\":\"s\",\"mode\":\"observe\"}\n");
    let query =
        encode_frame(&ClientFrame::Cmd { session_id: "s".into(), cmd: SessionCommand::Query { id: 5, query: SessionQuery::Messages } })
            .unwrap();
    assert_eq!(query, "{\"type\":\"cmd\",\"session_id\":\"s\",\"cmd\":{\"cmd\":\"query\",\"id\":5,\"query\":{\"query\":\"messages\"}}}\n");
    let detach = encode_frame(&ClientFrame::Cmd { session_id: "s".into(), cmd: SessionCommand::Detach { client: 3 } }).unwrap();
    assert_eq!(detach, "{\"type\":\"cmd\",\"session_id\":\"s\",\"cmd\":{\"cmd\":\"detach\",\"client\":3}}\n");
    let create = CreateConfig { cwd: Some("/work".into()), ..Default::default() };
    let create = encode_frame(&ClientFrame::Attach(Attach::Create { config: create, mode: AttachMode::Mirror })).unwrap();
    assert!(create.contains("\"cwd\":\"/work\""), "{create}");
}

/// M9: `Debug` never prints user text or a secret answer.
#[test]
fn debug_redacts_text_and_answers() {
    use synaps_client::Command;
    let secret = "sk-ant-SECRET-VALUE";
    let shown = [
        format!("{:?}", Command::Submit { text: secret.into() }),
        format!("{:?}", Command::Steer { text: secret.into() }),
        format!("{:?}", Command::Answer { prompt_id: 4, value: Some(secret.into()) }),
        format!("{:?}", SessionCommand::Answer { prompt_id: 4, value: Some(secret.into()) }),
        format!("{:?}", SessionCommand::Submit { text: secret.into(), attachments: vec![] }),
        format!("{:?}", SessionCommand::Steer { text: secret.into() }),
        format!(
            "{:?}",
            ClientFrame::Cmd { session_id: "s".into(), cmd: SessionCommand::Answer { prompt_id: 4, value: Some(secret.into()) } }
        ),
    ];
    for s in &shown {
        assert!(!s.contains(secret), "{s}");
        assert!(s.contains("<redacted>"), "{s}");
    }
    assert!(shown[2].contains("prompt_id: 4"));
}

/// M5: a drifted entry in the attach snapshot's lists is skipped and
/// counted per list, not silently dropped.
#[test]
fn attach_snapshot_rejects_are_counted() {
    let mut v: serde_json::Value = serde_json::from_str(fixture("attached_history.json").trim()).unwrap();
    v["pending_prompts"] = serde_json::json!([{"id": "p-1", "title": "drifted id"}, {"id": 7, "title": "Allow bash?"}]);
    v["clients"] = serde_json::json!([[2, "attach"], ["three", "attach"]]);
    let DaemonFrame::Attached(a) = decode_frame(&v.to_string()).unwrap() else { panic!() };
    assert_eq!(a.pending_prompts.len(), 1);
    assert_eq!(a.pending_prompts[0].id, 7);
    assert_eq!((a.rejected.pending_prompts, a.rejected.clients, a.rejected.roster), (1, 1, 0));
    assert_eq!(a.rejected.total(), 2);
    assert!(a.rejected.to_string().contains("1 pending_prompts"));
    assert_eq!(attached("attached_history.json").rejected.total(), 0);
}

/// N4: `/clear` on an empty conversation sends no replacement, so it must
/// not leave a "swapped" mark for the next unrelated one, which would drop
/// this conversation's notes.
#[test]
fn clearing_an_empty_conversation_keeps_later_notes() {
    use serde_json::json;
    let mut t = Transcript::new();
    t.apply(&SessionEvent::Cleared { session_id: "n".into() });
    let msgs = vec![json!({"role": "user", "content": "hi"})];
    t.apply_update(&HistoryUpdate::Append { base_len: 0, messages: msgs.clone() }).unwrap();
    t.apply(&SessionEvent::SystemNotice { text: "a note".into() });
    // The round ends: the note is anchored in the history, not live.
    let reply = json!({"role": "assistant", "content": "hello"});
    t.apply_update(&HistoryUpdate::Append { base_len: 1, messages: vec![reply.clone()] }).unwrap();
    // A resync of the same conversation.
    t.apply_update(&HistoryUpdate::Replace { messages: vec![msgs[0].clone(), reply] }).unwrap();
    assert!(texts(&t).iter().any(|(_, s)| s == "a note"), "{:?}", texts(&t));
}

/// Saved sessions (`saved_session_list`, the `saved_sessions` contract):
/// null `name` / `cwd` / `message_count`, unknown fields, a bad entry
/// skipped and counted, `truncated`.
#[test]
fn saved_session_lists_decode() {
    let DaemonFrame::SavedSessionList { sessions, truncated, rejected } = decode_frame(fixture("saved_session_list.json").trim()).unwrap()
    else {
        panic!()
    };
    assert_eq!((sessions.len(), truncated, rejected), (3, false, 0));
    let axel = &sessions[0];
    assert_eq!((axel.id.as_str(), axel.name.as_deref(), axel.live), ("20261110-202033-e5f6", Some("axel"), true));
    assert_eq!(axel.message_count, Some(800));
    assert_eq!(axel.updated_at.as_deref(), Some("2026-11-13T07:30:00Z"));
    let bebop = &sessions[1];
    assert_eq!((bebop.cwd.as_deref(), bebop.message_count, bebop.title.as_deref()), (None, None, Some("")));

    let odd = r#"{"type":"saved_session_list","sessions":[{"id":"a","name":null,"live":false},{"name":"no-id"},{"id":"b","live":"yes"}],"truncated":true}"#;
    let DaemonFrame::SavedSessionList { sessions, truncated, rejected } = decode_frame(odd).unwrap() else { panic!() };
    assert_eq!((sessions.len(), truncated, rejected), (1, true, 2));
    assert_eq!(sessions[0].name, None);
    let DaemonFrame::SavedSessionList { sessions, .. } = decode_frame(r#"{"type":"saved_session_list","sessions":null}"#).unwrap() else {
        panic!()
    };
    assert!(sessions.is_empty());
    assert!(matches!(decode_frame(r#"{"type":"saved_session_list","truncated":"no"}"#).unwrap(), DaemonFrame::Malformed { .. }));
}

/// Saved pages (`catalog_page`, SynapsCLI watch-sessions PR 4): the
/// reply and the error reply exactly as PR 4's `wire.rs` test pins them, a
/// bare reply, and a page whose bad rows are skipped and counted while the
/// rest of the page is kept.
#[test]
fn catalog_pages_decode() {
    let frames: Vec<DaemonFrame> = fixture("catalog_page.ndjson").lines().map(|l| decode_frame(l).unwrap()).collect();
    let DaemonFrame::CatalogPage { req: 7, sessions, next, rejected: 0, error: None } = &frames[0] else { panic!("{:?}", frames[0]) };
    assert_eq!(sessions.len(), 1);
    let axel = &sessions[0];
    assert!(axel.is_saved() && !axel.is_parked());
    assert_eq!((axel.name.as_deref(), axel.messages, axel.updated_at.as_deref()), (Some("axel"), 40, Some("2026-11-12T04:00:00Z")));
    assert_eq!(next, &Some(CatalogCursor(serde_json::json!({"updated_at": "2026-11-12T04:00:00Z", "id": "20261110-202033-64fb"}))));
    let v = axel.to_saved();
    assert_eq!(
        (v.id.as_str(), v.name.as_deref(), v.title.as_deref()),
        ("20261110-202033-64fb", Some("axel"), Some("wire the desktop app"))
    );
    assert_eq!((v.cwd.as_deref(), v.message_count, v.live), (Some("/home/u/Projects/x"), Some(40), false));
    assert_eq!((v.model.as_deref(), v.updated_at.as_deref()), (Some("claude-opus-4-6"), Some("2026-11-12T04:00:00Z")));

    assert!(
        matches!(&frames[1], DaemonFrame::CatalogPage { req: 3, sessions, next: None, error: Some(e), .. } if sessions.is_empty() && e == "busy")
    );
    assert!(
        matches!(&frames[2], DaemonFrame::CatalogPage { req: 9, sessions, next: None, rejected: 0, error: None } if sessions.is_empty())
    );

    let DaemonFrame::CatalogPage { req: 8, sessions, next: None, rejected, error: None } = &frames[3] else { panic!("{:?}", frames[3]) };
    assert_eq!(*rejected, 3, "a number id, a string, a row without an id");
    assert_eq!(sessions.len(), 1, "the page is kept");
    assert_eq!(sessions[0].to_saved().title, None, "an empty title is no title");
    // A held row is not saved.
    let held: SessionMeta = serde_json::from_value(serde_json::json!({"id": "a", "lifecycle": "parked"})).unwrap();
    assert!(!held.is_saved() && held.updated_at.is_none());
    assert!(matches!(decode_frame(r#"{"type":"catalog_page","req":"x"}"#).unwrap(), DaemonFrame::Malformed { .. }));

    // Review F2: a `next` of another shape is still a cursor, sent back as is.
    let DaemonFrame::CatalogPage { req: 11, next: Some(c), error: None, .. } = &frames[4] else { panic!("{:?}", frames[4]) };
    assert_eq!(c.0, "v2:opaque-cursor/2026-11-12");
    let again = encode_frame(&ClientFrame::CatalogPage { req: 12, before: Some(c.clone()), limit: 50, named_only: false }).unwrap();
    assert_eq!(again, "{\"type\":\"catalog_page\",\"req\":12,\"before\":\"v2:opaque-cursor/2026-11-12\",\"limit\":50}\n");
}

/// `CatalogPage` requests: the same frames as PR 4's `wire.rs` pins, byte
/// for byte but the cursor, which is relayed as a JSON value (its key
/// order is serde_json's: sorted in a build without `preserve_order`,
/// insertion order in the desktop's, #28).
#[test]
fn catalog_page_requests_encode_as_the_daemon_expects() {
    let first = encode_frame(&ClientFrame::CatalogPage { req: 7, before: None, limit: 50, named_only: false }).unwrap();
    assert_eq!(first, "{\"type\":\"catalog_page\",\"req\":7,\"limit\":50}\n");
    let before = Some(CatalogCursor(serde_json::json!({"id": "20261110-202033-64fb", "updated_at": "2026-11-12T04:00:00Z"})));
    let later = encode_frame(&ClientFrame::CatalogPage { req: 7, before, limit: 50, named_only: false }).unwrap();
    // The cursor is opaque JSON, relayed as a value. Its keys are given here
    // in sorted order, so the bytes are the same with serde_json's
    // `preserve_order` on (as `test --workspace` builds it: gpui's
    // http client turns it on) or off (`test -p synaps-client`).
    assert_eq!(
        later,
        "{\"type\":\"catalog_page\",\"req\":7,\"before\":{\"id\":\"20261110-202033-64fb\",\"updated_at\":\"2026-11-12T04:00:00Z\"},\"limit\":50}\n"
    );
    let named = encode_frame(&ClientFrame::CatalogPage { req: 1, before: None, limit: 200, named_only: true }).unwrap();
    assert_eq!(named, "{\"type\":\"catalog_page\",\"req\":1,\"limit\":200,\"named_only\":true}\n");
    // The cursor as the daemon sends it (`wire.rs`: `updated_at` first),
    // decoded from its reply and sent back (Shady #27 L2): the same JSON
    // value goes out, in either build (value equality ignores key order;
    // the bytes do not: `{"updated_at",…}` with `preserve_order`, sorted
    // without), and the frame's other fields as above.
    let reply = r#"{"type":"catalog_page","req":8,"sessions":[],"next":{"updated_at":"2026-11-12T04:00:00.123456789Z","id":"20261110-202033-64fb"}}"#;
    let DaemonFrame::CatalogPage { next: Some(cursor), .. } = decode_frame(reply).unwrap() else { panic!("{reply}") };
    let sent = encode_frame(&ClientFrame::CatalogPage { req: 9, before: Some(cursor), limit: 50, named_only: false }).unwrap();
    let sent: serde_json::Value = serde_json::from_str(&sent).unwrap();
    let theirs: serde_json::Value = serde_json::from_str(reply).unwrap();
    assert_eq!(sent["before"], theirs["next"], "the daemon's cursor goes back as the same value");
    assert_eq!(sent["before"]["updated_at"], "2026-11-12T04:00:00.123456789Z", "its time untouched, nanoseconds and all");
    let mut rest = sent.as_object().unwrap().clone();
    rest.remove("before");
    assert_eq!(serde_json::Value::Object(rest), serde_json::json!({"type": "catalog_page", "req": 9, "limit": 50}));
}

/// `Renamed` / `RenameFailed` (`wire.rs`): every refusal, `taken_by`,
/// `current_name`, and a reason from a newer daemon (`Failed`).
#[test]
fn rename_replies_decode() {
    let frames: Vec<DaemonFrame> = fixture("rename_replies.ndjson").lines().map(|l| decode_frame(l).unwrap()).collect();
    assert!(matches!(&frames[0], DaemonFrame::Renamed { name: Some(n), in_memory_only: false, .. } if n == "axon"));
    assert!(matches!(&frames[1], DaemonFrame::Renamed { name: None, in_memory_only: true, .. }));
    let failures: Vec<&RenameFailure> = frames[2..]
        .iter()
        .map(|f| match f {
            DaemonFrame::RenameFailed(r) => r,
            other => panic!("{other:?}"),
        })
        .collect();
    let reasons: Vec<RenameRefusal> = failures.iter().map(|f| f.reason).collect();
    use RenameRefusal::*;
    assert_eq!(reasons, vec![Taken, Named, Invalid, ChainConflict, Locked, Busy, Unknown, Failed]);
    assert_eq!(failures[0].taken_by.as_deref(), Some("20261028-045932-a1b2"));
    assert_eq!(failures[1].current_name.as_deref(), Some("kite"));
    assert!(matches!(decode_frame(r#"{"type":"rename_failed","session_id":"s"}"#).unwrap(), DaemonFrame::Malformed { .. }));
}

#[test]
fn session_names_are_validated_as_the_daemon_does() {
    for ok in ["a", "axel", "my-task-2", "20261110-202033-e5f6", &"x".repeat(SESSION_NAME_MAX)] {
        assert_eq!(validate_session_name(ok), Ok(()), "{ok}");
    }
    for bad in ["", "Axel", "my task", "my_task", "naïve", "a.b", &"x".repeat(SESSION_NAME_MAX + 1)] {
        let e = validate_session_name(bad).unwrap_err();
        assert!(!e.to_string().is_empty(), "{bad}");
    }
    assert_eq!(validate_session_name("").unwrap_err().to_string(), "name cannot be empty");
    assert!(validate_session_name("My").unwrap_err().to_string().contains("lowercase"));
    assert!(validate_session_name(&"x".repeat(41)).unwrap_err().to_string().contains("40"));
}

/// `SavedSessions` / `Rename` / a resuming create, byte for byte as the
/// contract and `wire.rs` read them.
#[test]
fn named_session_frames_encode_as_the_daemon_expects() {
    let saved = encode_frame(&ClientFrame::SavedSessions { named_only: true, limit: 200 }).unwrap();
    assert_eq!(saved, "{\"type\":\"saved_sessions\",\"named_only\":true,\"limit\":200}\n");
    let rename = |name: Option<&str>, expect: Option<Option<&str>>| {
        encode_frame(&ClientFrame::Rename { session_id: "s".into(), name: name.map(Into::into), expect: expect.map(|e| e.map(Into::into)) })
            .unwrap()
    };
    assert_eq!(rename(Some("axon"), Some(None)), "{\"type\":\"rename\",\"session_id\":\"s\",\"name\":\"axon\",\"expect\":null}\n");
    assert_eq!(rename(Some("axon"), None), "{\"type\":\"rename\",\"session_id\":\"s\",\"name\":\"axon\"}\n");
    assert_eq!(rename(None, None), "{\"type\":\"rename\",\"session_id\":\"s\",\"name\":null}\n");
    assert_eq!(rename(Some("b"), Some(Some("a"))), "{\"type\":\"rename\",\"session_id\":\"s\",\"name\":\"b\",\"expect\":\"a\"}\n");
    let opts = synaps_client::CreateOptions::new().cwd(synaps_client::Cwd::Path("/work".into())).resume("axel");
    let create = encode_frame(&ClientFrame::Attach(Attach::Create { config: opts.config(), mode: AttachMode::Mirror })).unwrap();
    let v: serde_json::Value = serde_json::from_str(&create).unwrap();
    assert_eq!(v["config"]["continue_session"], "axel");
    assert_eq!(v["config"]["cwd"], "/work");
    // A plain create says nothing about continuing (absent, not null: null
    // is a bare `--continue`).
    let plain = encode_frame(&ClientFrame::Attach(Attach::Create { config: CreateConfig::default(), mode: AttachMode::Mirror })).unwrap();
    assert!(!plain.contains("continue_session"), "{plain}");
    let bare = CreateConfig { continue_session: Some(None), ..Default::default() };
    let bare = encode_frame(&ClientFrame::Attach(Attach::Create { config: bare, mode: AttachMode::Mirror })).unwrap();
    assert!(bare.contains("\"continue_session\":null"), "{bare}");
}

/// A worker's watch page as v0.11.1 serializes it (`subagent_watch.rs`):
/// it decodes, a kind this client does not know is `Unknown` (never a
/// failed page), and the entries replay into a transcript of their own
/// exactly as the main conversation's stream events would.
#[test]
fn a_watch_page_decodes_and_replays_like_the_main_stream() {
    let page: WatchPage = serde_json::from_value(serde_json::json!({
        "handle_id": "sa_3", "subagent_id": 3, "agent_name": "sleeper", "model": "claude-sonnet-5-5",
        "status": "running", "steerable": true, "next_seq": 9, "truncated": false, "more": false,
        "events": [
            {"kind": "response_start"},
            {"kind": "thinking", "text": "slow steps"},
            {"kind": "text", "text": "Step 1."},
            {"kind": "tool_use_start", "tool_id": "t1", "tool_name": "bash"},
            {"kind": "tool_use", "tool_id": "t1", "tool_name": "bash", "input": {"command": "sleep 5"}},
            {"kind": "tool_queued", "tool_id": "t1"},
            {"kind": "tool_started", "tool_id": "t1"},
            {"kind": "tool_result_delta", "tool_id": "t1", "delta": "ok"},
            {"kind": "tool_result", "tool_id": "t1", "result": "ok\n"},
            {"kind": "steered", "text": "stop after the next step"},
            {"kind": "steered", "text": "<event id=\"e\" source=\"subagent\">x</event>"},
            {"kind": "from_the_future", "x": 1},
            {"kind": "failed", "category": "rate_limit"},
            {"kind": "done"}
        ],
        "at_ms": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14],
        "now_ms": 20
    }))
    .unwrap();
    assert_eq!((page.handle_id.as_str(), page.next_seq, page.running(), page.steerable), ("sa_3", 9, true, true));
    assert_eq!(page.events[11], WatchEvent::Unknown);
    let mut t = Transcript::new();
    for ev in &page.events {
        t.apply_watch(ev);
    }
    assert_eq!(
        texts(&t),
        vec![
            (ItemKind::Thinking, "slow steps".into()),
            (ItemKind::Assistant, "Step 1.".into()),
            (ItemKind::Tool, String::new()),
            (ItemKind::User, "stop after the next step".into()),
            (ItemKind::Error, "subagent failed [rate_limit]".into()),
        ]
    );
    let tool = t.items()[2].tool.as_ref().unwrap();
    assert_eq!(
        (tool.name.as_str(), tool.input.as_str(), tool.result.as_str(), tool.status),
        ("bash", "sleep 5", "ok\n", Some(ToolStatus::Done))
    );
    // An older daemon's page: no model, no timing.
    let old: WatchPage = serde_json::from_str(r#"{"handle_id":"sa_1","subagent_id":1,"agent_name":"a","status":"completed","steerable":false,"next_seq":0,"truncated":true,"more":false,"events":[]}"#).unwrap();
    assert_eq!((old.model.as_str(), old.at_ms.len(), old.now_ms, old.running(), old.truncated), ("", 0, None, false, true));
}

/// The watch query and the worker steer go out in the daemon's shapes
/// (`types.rs` v0.11.1: `{"query":"subagent_watch",…}`, `tool_queue`
/// left out when off), and a steer's text never prints.
#[test]
fn the_watch_query_and_the_worker_steer_encode_as_the_daemon_reads_them() {
    let q =
        |tool_queue| SessionCommand::Query { id: 7, query: SessionQuery::SubagentWatch { handle_id: "sa_2".into(), since: 4, tool_queue } };
    assert_eq!(
        serde_json::to_value(q(true)).unwrap(),
        serde_json::json!({"cmd": "query", "id": 7, "query": {"query": "subagent_watch", "handle_id": "sa_2", "since": 4, "tool_queue": true}})
    );
    assert!(!serde_json::to_string(&q(false)).unwrap().contains("tool_queue"));
    let steer = SessionCommand::SubagentSteer { handle_id: "sa_2".into(), text: "focus on X".into() };
    assert_eq!(
        serde_json::to_value(&steer).unwrap(),
        serde_json::json!({"cmd": "subagent_steer", "handle_id": "sa_2", "text": "focus on X"})
    );
    assert!(!format!("{steer:?}").contains("focus"));
}

/// A worker's transcript keeps its newest rows: the oldest go past the
/// caps (the newest always stays), its tools keep working, and a
/// transcript with history is never trimmed.
#[test]
fn a_live_only_transcript_trims_its_oldest_rows() {
    let mut t = Transcript::new();
    for i in 0..10 {
        t.apply_watch(&WatchEvent::ToolUse {
            tool_id: format!("t{i}"),
            tool_name: "bash".into(),
            input: serde_json::json!({"command": "ls"}),
        });
    }
    let _ = t.take_splice();
    assert_eq!(t.trim_live_front(4, usize::MAX), 6);
    assert_eq!(t.len(), 4);
    assert_eq!(t.take_splice().map(|s| s.start), Some(0));
    t.apply_watch(&WatchEvent::ToolResult { tool_id: "t9".into(), result: "done".into() });
    assert_eq!(t.items()[3].tool.as_ref().unwrap().result, "done");
    // A dropped tool's result goes nowhere.
    t.apply_watch(&WatchEvent::ToolResult { tool_id: "t0".into(), result: "late".into() });
    assert!(t.items().iter().all(|i| i.tool.as_ref().unwrap().result != "late"));
    assert_eq!(t.trim_live_front(0, 0), 3, "the newest row stays");
    let mut h = Transcript::new();
    h.apply_history(&[serde_json::json!({"role": "user", "content": "hi"}), serde_json::json!({"role": "assistant", "content": "yo"})]);
    assert_eq!(h.trim_live_front(1, 0), 0);
}

/// A prompt's `raised_at` and `confirm_scope` (agent-engine
/// `session::types::PromptRequest`) decode when they are there; missing,
/// `null` or a shape this client doesn't read is `None`, never a failed
/// prompt (or a failed attach).
#[test]
fn a_prompts_raised_at_and_scope_are_read_leniently() {
    let full: PromptRequest = serde_json::from_value(serde_json::json!({
        "id": 7, "kind": "confirm", "title": "Confirm tool call", "prompt": "Allow?",
        "raised_at": "2026-11-17T14:21:05.123Z",
        "confirm_scope": {"extensions": ["guard"], "tool": "bash"}
    }))
    .unwrap();
    assert_eq!(full.raised_at.as_deref(), Some("2026-11-17T14:21:05.123Z"));
    let scope = full.allow_all().expect("a confirm with an extension offers Allow all");
    assert_eq!(scope.tool.as_deref(), Some("bash"));
    assert_eq!(scope.allow_all_label(), "Allow all from guard this session");
    assert!(scope.rewritten_by.is_empty());
    for odd in [
        serde_json::json!({"id": 1}),
        serde_json::json!({"id": 1, "raised_at": null, "confirm_scope": null}),
        serde_json::json!({"id": 1, "raised_at": 17, "confirm_scope": ["guard"]}),
        serde_json::json!({"id": 1, "raised_at": {}, "confirm_scope": {"extensions": "guard"}}),
    ] {
        let pr: PromptRequest = serde_json::from_value(odd.clone()).unwrap_or_else(|e| panic!("{odd}: {e}"));
        assert_eq!((pr.raised_at, pr.confirm_scope), (None, None), "{odd}");
    }
    // No extension to latch, or a secret: no Allow all.
    let empty: PromptRequest =
        serde_json::from_value(serde_json::json!({"id": 2, "confirm_scope": {"extensions": [], "tool": "bash"}})).unwrap();
    assert!(empty.confirm_scope.is_some() && empty.allow_all().is_none());
    let secret: PromptRequest =
        serde_json::from_value(serde_json::json!({"id": 3, "kind": "secret", "confirm_scope": {"extensions": ["guard"]}})).unwrap();
    assert!(secret.allow_all().is_none());
}

/// #14: a compaction's two messages are drawn as nothing, as the TUI and
/// the daemon's display projection draw them (SynapsCLI dev
/// `session/display.rs` `items_of`: any string content holding
/// `<context-summary>`; no string-content assistant message). The daemon
/// writes the summary inside a sentence (`compaction_context_messages`),
/// so a `starts_with` drew it as a YOU row and the acknowledgement as an
/// AGENT row. On every path a history comes by: an attach (with its
/// replay), the mirror's append and its replacement (a compaction's
/// re-query), a `MessageHistory` while a turn runs, a digest-less replay.
#[test]
fn a_compaction_summary_is_drawn_as_nothing() {
    use serde_json::json;
    const SUMMARY: &str = "The conversation history before this point was compacted into the following summary:\n\n\
        <context-summary>\nwhat came before\n</context-summary>\n\n\
        Continue from where we left off. The summary and the system prompt contain all the context you need.";
    const ACK: &str = "I've loaded the conversation summary. Ready to continue.";
    let compacted = vec![
        json!({"role": "user", "content": SUMMARY}),
        json!({"role": "assistant", "content": ACK}),
        json!({"role": "user", "content": "after the compaction"}),
        json!({"role": "assistant", "content": [{"type": "text", "text": "carrying on"}]}),
    ];
    let drawn = |t: &Transcript| {
        let rows = texts(t);
        assert!(!rows.iter().any(|(_, s)| s.contains("<context-summary>") || s == ACK), "{rows:?}");
        rows.into_iter().filter(|(k, _)| *k != ItemKind::Notice).collect::<Vec<_>>()
    };
    let after = vec![(ItemKind::User, "after the compaction".to_string()), (ItemKind::Assistant, "carrying on".to_string())];
    // An attach (`load_attached`).
    let mut a = attached("attached_history.json");
    a.conversation.api_messages = compacted.clone();
    a.conversation.messages_len = compacted.len();
    let mut t = Transcript::new();
    t.load_attached(&a).unwrap();
    assert_eq!(drawn(&t), after, "an attach");
    // The mirror: the compaction's re-query replaces the history; a later
    // round appends after it.
    let mut t = Transcript::new();
    t.apply_update(&HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "before"})] }).unwrap();
    t.apply_update(&HistoryUpdate::Replace { messages: compacted.clone() }).unwrap();
    assert_eq!(drawn(&t), after, "a replacement");
    let more = vec![json!({"role": "user", "content": "more"})];
    t.apply_update(&HistoryUpdate::Append { base_len: compacted.len(), messages: more }).unwrap();
    assert_eq!(drawn(&t).len(), 3, "an append after it: {:?}", texts(&t));
    // An append that ends on the summary, its acknowledgement in the next.
    let mut t = Transcript::new();
    t.apply_update(&HistoryUpdate::Replace { messages: vec![json!({"role": "user", "content": "before"})] }).unwrap();
    t.apply_update(&HistoryUpdate::Append { base_len: 1, messages: compacted[..1].to_vec() }).unwrap();
    t.apply_update(&HistoryUpdate::Append { base_len: 2, messages: compacted[1..].to_vec() }).unwrap();
    assert_eq!(drawn(&t)[1..], after[..], "split across appends: {:?}", texts(&t));
    // A `MessageHistory` while a turn runs, and a digest-less replay.
    let mut t = Transcript::new();
    t.apply(&SessionEvent::TurnStarted { turn_baseline: 0, trigger: "user".into(), user_text: None });
    assert!(t.busy(), "a turn runs");
    t.apply(&SessionEvent::Stream { event: StreamEvent::Session(SessionStreamEvent::MessageHistory { messages: compacted.clone() }) });
    assert_eq!(drawn(&t), after, "a MessageHistory");
    let mut t = Transcript::new();
    t.apply_history(&compacted);
    assert_eq!(drawn(&t), after, "a replay");
    // An older daemon's summary, at the start: nothing either.
    let mut t = Transcript::new();
    t.apply_history(&[
        json!({"role": "user", "content": "<context-summary>old</context-summary>"}),
        json!({"role": "user", "content": "next"}),
    ]);
    assert_eq!(drawn(&t), [(ItemKind::User, "next".to_string())]);
    // Only the acknowledgement right after a summary goes: another
    // string-content assistant message is a row, as before; and a user's
    // own words that mention the tag inside a block are theirs.
    let mut t = Transcript::new();
    t.apply_history(&[
        json!({"role": "assistant", "content": ACK}),
        json!({"role": "user", "content": [{"type": "text", "text": "what is <context-summary>?"}]}),
    ]);
    assert_eq!(texts(&t), [(ItemKind::Assistant, ACK.to_string()), (ItemKind::User, "what is <context-summary>?".to_string())]);
    assert!(synaps_client::transcript::is_compaction_summary(&compacted[0]));
    assert!(!synaps_client::transcript::is_compaction_summary(&compacted[1]));
    // Shady C63-1: after a summary only the daemon's acknowledgement, word
    // for word, goes (today's, and the one before T30); an assistant's
    // other words right after it are a row, and so is the acknowledgement
    // after something else came between.
    const OLD_ACK: &str = "I've loaded the conversation summary and system prompt. Ready to continue.";
    let fold = |messages: &[serde_json::Value]| {
        let mut t = Transcript::new();
        t.apply_history(messages);
        texts(&t).into_iter().filter(|(k, _)| *k != ItemKind::Notice).collect::<Vec<_>>()
    };
    let summary = json!({"role": "user", "content": SUMMARY});
    let said = |s: &str| json!({"role": "assistant", "content": s});
    assert_eq!(fold(&[summary.clone(), said(OLD_ACK)]), []);
    assert_eq!(
        fold(&[summary.clone(), said("Here is the actual answer")]),
        [(ItemKind::Assistant, "Here is the actual answer".to_string())]
    );
    assert_eq!(
        fold(&[summary.clone(), json!({"role": "user", "content": "go on"}), said(ACK)]),
        [(ItemKind::User, "go on".to_string()), (ItemKind::Assistant, ACK.to_string())]
    );
    // A whole-history fold starts afresh: a history that ended on a summary
    // hides nothing of the next one.
    let mut t = Transcript::new();
    t.apply_update(&HistoryUpdate::Replace { messages: vec![summary.clone()] }).unwrap();
    t.apply_update(&HistoryUpdate::Replace { messages: vec![said(ACK)] }).unwrap();
    assert_eq!(texts(&t), [(ItemKind::Assistant, ACK.to_string())], "a replace resets it");
    // Known, and the daemon's too (its rule is a substring of a string
    // message): a plain string message that quotes the tag is not drawn,
    // whoever wrote it. The reply after it is (it is no acknowledgement).
    // In a block, a user's words are theirs (above).
    assert_eq!(
        fold(&[json!({"role": "user", "content": "Please explain <context-summary>"}), said("It wraps a summary.")]),
        [(ItemKind::Assistant, "It wraps a summary.".to_string())]
    );
    assert_eq!(fold(&[said("The tag is <context-summary>.")]), []);
}

/// Shady #190: what the client's reader worked out is taken whole or not
/// at all. A handover the mirror refuses (of another length, fed onto
/// another hash: an update's or an attach's) has its first message's
/// generation and its image bodies refused with its hash: all worked out
/// here, from the messages themselves.
#[test]
fn a_handover_the_mirror_refuses_is_refused_whole() {
    use serde_json::json;
    let image = |data: &str| json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}});
    // A prompt's own image, and a read's (in its result's content).
    let read = json!({"type": "tool_use", "id": "toolu_r", "name": "read", "input": {"path": "a.png"}});
    let result =
        json!({"type": "tool_result", "tool_use_id": "toolu_r", "content": [{"type": "text", "text": "an image"}, image("cmVzdWx0")]});
    let m = vec![
        json!({"role": "user", "content": [image("aGVsbG8="), {"type": "text", "text": "a"}]}),
        json!({"role": "assistant", "content": [read]}),
        json!({"role": "user", "content": [result]}),
        json!({"role": "assistant", "content": "b"}),
    ];
    let other = vec![json!({"role": "user", "content": [image("b3RoZXI="), {"type": "text", "text": "z"}]})];
    let (good, theirs) = (Hashed::of(&m), Hashed::of(&other));
    let bad = [
        Hashed { len: 3, first: theirs.first, images: theirs.images.clone(), ..good.clone() },
        Hashed { onto: 7, first: theirs.first, images: theirs.images.clone(), ..good.clone() },
    ];
    let source_at = |t: &Transcript, row: usize| match &t.items()[row].images.as_deref().expect("its image")[0].source {
        ImageSource::Base64 { data, hash, .. } => (data.clone(), *hash),
        s => panic!("{s:?}"),
    };
    let source = |t: &Transcript| source_at(t, 0);
    for h in bad.clone() {
        let mut t = Transcript::new();
        let (before, gens, bytes) = (hashed_here(), generations_here(), image_bytes_here());
        t.apply_hashed(&HistoryUpdate::Replace { messages: m.clone() }, Some(h.clone())).unwrap();
        assert!(hashed_here() > before, "{h:?}: hashed here");
        assert_eq!(generations_here() - gens, 1, "{h:?}: its first's generation too");
        assert_eq!(image_bytes_here() - bytes, 16, "{h:?}: and its images");
        assert_eq!(source(&t), (Arc::from("aGVsbG8="), synaps_client::transcript::image_hash("aGVsbG8=")));
    }
    // Taken: none of it worked out here; the image's body is the reader's.
    let mut t = Transcript::new();
    let (before, gens, bytes) = (hashed_here(), generations_here(), image_bytes_here());
    t.apply_hashed(&HistoryUpdate::Replace { messages: m.clone() }, Some(good.clone())).unwrap();
    assert_eq!((hashed_here() - before, generations_here() - gens, image_bytes_here() - bytes), (0, 0, 0));
    let (data, hash) = source(&t);
    let given = good.images.get(synaps_client::history::ImagePlace { message: 0, block: 0, part: None }, "aGVsbG8=").unwrap();
    assert!(Arc::ptr_eq(&data, &given.data) && hash == given.hash, "shared, not copied");
    let (data, hash) = source_at(&t, 1);
    let given = good.images.get(synaps_client::history::ImagePlace { message: 2, block: 0, part: Some(1) }, "cmVzdWx0").unwrap();
    assert!(Arc::ptr_eq(&data, &given.data) && hash == given.hash, "the read's too");
    // Taken, but a body that is another image's (another place's, or of
    // another history): that image's worked out here.
    let mut t = Transcript::new();
    let bytes = image_bytes_here();
    t.apply_hashed(&HistoryUpdate::Replace { messages: m.clone() }, Some(Hashed { images: theirs.images.clone(), ..good.clone() }))
        .unwrap();
    assert_eq!(image_bytes_here() - bytes, 16);
    assert_eq!(source(&t).1, synaps_client::transcript::image_hash("aGVsbG8="));
    let mut t = Transcript::new();
    t.apply_hashed(&HistoryUpdate::Replace { messages: m.clone() }, Some(Hashed { images: ImageBodies::of(&m, 1), ..good.clone() }))
        .unwrap();
    assert_eq!(image_bytes_here() - bytes, 32, "another place's");

    // An attach's, refused: the same.
    let mut a = attached("attached_history.json");
    let ms = a.conversation.api_messages.clone();
    for h in
        [Hashed { len: ms.len() + 1, first: theirs.first, ..Hashed::of(&ms) }, Hashed { onto: 7, first: theirs.first, ..Hashed::of(&ms) }]
    {
        a.hashed = Some(h);
        let (before, gens) = (hashed_here(), generations_here());
        Transcript::new().load_attached(&a).unwrap();
        assert!(hashed_here() > before);
        assert_eq!(generations_here() - gens, 1);
    }
    a.hashed = Some(Hashed::of(&ms));
    let gens = generations_here();
    Transcript::new().load_attached(&a).unwrap();
    assert_eq!(generations_here() - gens, 0, "taken");
}

/// Shady #190's follow-up: a history the transcript takes (the UI
/// thread's: `take_attached`, `take_hashed`) is folded as one it reads,
/// row for row, card for card, its rows' text moved out of its messages
/// (none copied: their string content, text and thinking blocks left
/// empty there; their calls, results, images and documents left whole);
/// one it reads copies it.
#[test]
fn a_history_taken_is_folded_as_one_read_its_text_moved() {
    let a = attached("attached_history.json");
    let (mut read, mut took) = (Transcript::new(), Transcript::new());
    let bytes = text_bytes_here();
    read.load_attached(&a).unwrap();
    assert!(text_bytes_here() > bytes, "read: copied");
    let mut b = a.clone();
    let bytes = text_bytes_here();
    took.take_attached(&mut b).unwrap();
    assert_eq!(text_bytes_here() - bytes, 0, "taken: moved");
    assert_eq!(b.conversation.api_messages.len(), a.conversation.api_messages.len(), "its messages back");
    assert_ne!(b.conversation.api_messages, a.conversation.api_messages, "their text taken");
    assert_eq!(texts(&took), texts(&read));
    let mut mirror = HistoryMirror::new(&a.conversation.api_messages);
    let mut updates = 0;
    for (_, ev) in events("turn_events.ndjson") {
        if let Some(messages) = history_of(&ev) {
            let (up, hashed) = mirror.update_hashed(messages.clone());
            read.apply_hashed(&up, Some(hashed.clone())).unwrap();
            let mut taken = up.clone();
            assert!(took.takes(&taken));
            let bytes = text_bytes_here();
            took.take_hashed(&mut taken, Some(hashed)).unwrap();
            assert_eq!(text_bytes_here() - bytes, 0, "taken: moved");
            let messages = |u: &HistoryUpdate| match u {
                HistoryUpdate::Append { messages, .. } | HistoryUpdate::Replace { messages } => messages.clone(),
                _ => unreachable!(),
            };
            for (m, was) in messages(&taken).iter().zip(messages(&up)) {
                for k in ["role", "_synaps_at"] {
                    assert_eq!(m.get(k), was.get(k));
                }
                match (&m["content"], &was["content"]) {
                    (serde_json::Value::Array(now), serde_json::Value::Array(then)) => {
                        for (b, w) in now.iter().zip(then) {
                            match w["type"].as_str() {
                                // Moved, or (a row of more, an event's form) whole.
                                Some(k @ ("text" | "thinking")) => assert!(b == w || b[k] == "", "{b}"),
                                _ => assert_eq!(b, w, "the rest whole"),
                            }
                        }
                    }
                    (now, then) => assert!(now == then || *now == "", "{now}"),
                }
            }
            updates += 1;
        } else {
            read.apply(&ev);
            took.apply(&ev);
        }
        assert_eq!(texts(&took), texts(&read));
        assert_eq!(took.history_cards().cards(), read.history_cards().cards());
    }
    assert!(updates > 0);
    // One out of sync is not taken: nothing of it moved.
    let stale = HistoryUpdate::Append { base_len: 0, messages: vec![serde_json::json!({"role": "user", "content": "x"})] };
    let mut kept = stale.clone();
    assert!(!took.takes(&kept));
    assert!(matches!(took.take_hashed(&mut kept, None), Err(TranscriptError::OutOfSync { .. })));
    assert_eq!(kept, stale);
}

/// Text blocks since a message's last other row are its row's text,
/// joined with a blank line where the text before left any: the same
/// read or taken (one block lends its string; more are joined).
#[test]
fn text_blocks_join_as_before_read_or_taken() {
    use serde_json::json;
    let text = |t: &str| json!({"type": "text", "text": t});
    let cases = [
        (vec![text("a"), text("b")], "a\n\nb"),
        (vec![text(""), text("x")], "x"),
        (vec![text("x"), text("")], "x\n\n"),
        (vec![text("  ")], ""),
        (vec![text("one")], "one"),
    ];
    for (blocks, want) in cases {
        let m = vec![json!({"role": "assistant", "content": blocks})];
        let mut read = Transcript::new();
        read.apply_hashed(&HistoryUpdate::Replace { messages: m.clone() }, None).unwrap();
        let mut took = Transcript::new();
        took.take_hashed(&mut HistoryUpdate::Replace { messages: m.clone() }, None).unwrap();
        let rows = |t: &Transcript| t.items().iter().map(|i| i.text.clone()).collect::<Vec<_>>();
        let want: Vec<String> = if want.is_empty() { vec![] } else { vec![want.to_string()] };
        assert_eq!((rows(&read), rows(&took)), (want.clone(), want), "{m:?}");
    }
}
