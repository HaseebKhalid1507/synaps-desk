//! The workers' ledger ([`super`]): the completion event read live and
//! from the history, one run however often it is heard, chains, the
//! totals and their split, unpriced and unreported runs, the empty state.

use serde_json::{Value, json};
use synaps_client::events::ExternalEvent;
use synaps_client::protocol::{SessionEvent, decode_event};

use super::*;
use crate::subagents::Liveness;

/// A completion's `Data`, as `build_completion_event` writes it.
fn data(n: u64, name: &str, status: &str, secs: f64, from: Option<&str>, usage: Option<Value>) -> Value {
    let mut d = json!({"handle_id": format!("sa_{n}"), "subagent_id": n, "agent_name": name, "status": status, "duration_secs": secs});
    if status == "timed_out" {
        d["error"] = json!("worker timed out");
    }
    if let Some(f) = from {
        d["resumed_from"] = json!(f);
    }
    if let Some(u) = usage {
        d["usage"] = u;
    }
    d
}

/// `WorkerUsage` as serialised: `cost_usd` absent when unpriced.
fn usage(input: u64, output: u64, read: u64, write: u64, cost: Option<f64>) -> Value {
    let mut u = json!({"requests": 3, "input_tokens": input, "output_tokens": output, "cache_read_tokens": read,
        "cache_write_tokens": write, "cache_write_5m_tokens": write, "cache_write_1h_tokens": 0, "context_tokens": input + read + write});
    if let Some(c) = cost {
        u["cost_usd"] = json!(c);
    }
    u
}

/// The live frame (`{"ev":"external",…}`) of completion event `id`.
fn frame(id: &str, d: &Value) -> ExternalEvent {
    match decode_event(&wire(id, d)).unwrap() {
        SessionEvent::External { event } => *event,
        other => panic!("{other:?}"),
    }
}

/// That frame as the wire has it (an attach's replay holds it so).
fn wire(id: &str, d: &Value) -> Value {
    let n = d["subagent_id"].as_u64().unwrap();
    json!({"ev": "external", "event": {
        "id": id, "timestamp": "2026-12-05T10:00:00Z",
        "source": {"source_type": "subagent", "name": d["agent_name"], "callback": null},
        "channel": null, "sender": null,
        "content": {"text": format!("Subagent '{}' (sa_{n}) finished with status '{}' after {:.1}s. Call subagent_collect with handle_id \"sa_{n}\" to retrieve the full result. Preview: done",
            d["agent_name"].as_str().unwrap(), d["status"].as_str().unwrap(), d["duration_secs"].as_f64().unwrap()),
            "content_type": "subagent_completion", "severity": "High", "data": d, "disclosure": null},
        "expects_response": false, "reply_to": null}})
}

/// Its history message: the agent's form, as the daemon writes it (keys
/// sorted: the daemon's `serde_json` keeps no order).
fn message(e: &ExternalEvent) -> Value {
    let sorted: Value = serde_json::from_str(&e.content.data.as_ref().map(sort).unwrap().to_string()).unwrap();
    let mut e = e.clone();
    e.content.data = Some(sorted);
    json!({"role": "user", "content": e.form()})
}

fn sort(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<_> = o.keys().cloned().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sort(&o[&k]))).collect())
        }
        v => v.clone(),
    }
}

/// A worker on the session's list: no call, no completion heard.
fn cur(id: u64, name: &str, live: Liveness) -> Current {
    Current { id, name: name.into(), live, secs: None, from: None, call: None, key: None, resumes: None, event: None, superseded: false }
}

fn priced(n: u64, name: &str, cost: f64) -> Value {
    data(n, name, "completed", 60., None, Some(usage(100, 2_000, 50_000, 1_000, Some(cost))))
}

#[test]
fn a_completion_reads_alike_live_and_from_the_history() {
    let d = data(407, "spike", "completed", 4874.9, Some("sa_377"), Some(usage(781, 15_902, 12_649_405, 24_075, Some(2.9714))));
    let live = completion(&frame("e-407", &d)).expect("the live frame");
    assert_eq!(live.handle, "sa_407");
    assert_eq!(live.id, 407);
    assert_eq!(live.event, "e-407");
    assert_eq!(live.name, "spike");
    assert_eq!(live.end, End::Completed);
    assert_eq!(live.secs, Some(4874.9));
    assert_eq!(live.resumed_from.as_deref(), Some("sa_377"));
    let u = live.usage.expect("its usage");
    assert_eq!((u.input, u.output, u.cache_read, u.cache_write, u.requests), (781, 15_902, 12_649_405, 24_075, 3));
    assert_eq!(u.cost, Some(2.9714));

    let mut l = Ledger::default();
    l.history(&[message(&frame("e-407", &d))]);
    let h = &l.runs()[0];
    assert_eq!((&h.handle, h.id, &h.event, &h.name, h.end, h.secs), (&live.handle, live.id, &live.event, &live.name, live.end, live.secs));
    assert_eq!((h.usage, &h.resumed_from), (live.usage, &live.resumed_from));
    assert!(!h.live, "heard from the history");

    for (status, end) in [("timed_out", End::TimedOut), ("failed", End::Failed), ("cancelled", End::Cancelled)] {
        let r = completion(&frame("x", &data(3, "w", status, 1., None, None))).unwrap();
        assert_eq!(r.end, end, "{status}");
        assert_eq!(r.usage, None, "no usage: not reported, not zero");
    }
    // A text block's form, and two events in one message, read too.
    let (a, b) = (frame("e-a", &priced(1, "a", 1.)), frame("e-b", &priced(2, "b", 2.)));
    let mut l = Ledger::default();
    l.history(&[
        json!({"role": "user", "content": [{"type": "text", "text": message(&a)["content"]}]}),
        json!({"role": "user", "content": format!("{}\n\n{}", message(&b)["content"].as_str().unwrap(), "trailing words")}),
        // Not a user's: an assistant quoting one is not a run.
        json!({"role": "assistant", "content": message(&frame("e-c", &priced(3, "c", 3.)))["content"]}),
    ]);
    assert_eq!(l.runs().iter().map(|r| r.event.as_str()).collect::<Vec<_>>(), ["e-a", "e-b"]);
}

/// Only a worker's completion is a run: another event, a steer note, a
/// completion with no handle in it, is not.
#[test]
fn only_completions_are_runs() {
    let mut steer = frame("s", &priced(1, "a", 1.));
    steer.content.content_type = "subagent_steer".into();
    assert!(completion(&steer).is_none());
    let mut other = frame("o", &priced(1, "a", 1.));
    other.source.source_type = "agent-comms".into();
    other.content.content_type = "message".into();
    assert!(completion(&other).is_none());
    let mut bare = frame("b", &priced(1, "a", 1.));
    bare.content.data = Some(json!({"status": "completed"}));
    bare.content.text = "no words of a worker".into();
    assert!(completion(&bare).is_none());
}

/// Data the form cut (over 1,000 characters: a long error) is no data in
/// the history: the run from its text, its usage not reported.
#[test]
fn a_completion_whose_data_was_cut_reads_from_its_text() {
    let mut d = data(12, "tester", "failed", 3.5, None, Some(usage(1, 2, 3, 4, Some(0.5))));
    d["error"] = json!("e".repeat(1200));
    let e = frame("e-12", &d);
    let mut l = Ledger::default();
    l.history(&[json!({"role": "user", "content": e.form()})]);
    let r = &l.runs()[0];
    assert_eq!((r.handle.as_str(), r.id, r.end, r.secs, r.name.as_str()), ("sa_12", 12, End::Failed, Some(3.5), "tester"));
    assert_eq!(r.usage, None, "cut: not reported");
    // Heard live (the frame has it whole), the same run gets its usage.
    l.live(&e);
    assert_eq!(l.runs().len(), 1);
    assert_eq!(l.runs()[0].usage.and_then(|u| u.cost), Some(0.5));
    // A reload's word: stopped, so cancelled.
    let mut stop = frame("e-288", &data(288, "integrator", "cancelled", 1234., None, None));
    stop.content.data = None;
    stop.content.text =
        "Subagent 'integrator' (sa_288) was stopped after 1234s by a daemon reload, not by the user, and is no longer running. Preview: x"
            .into();
    let r = completion(&stop).expect("the reload's carry");
    assert_eq!((r.id, r.end, r.secs), (288, End::Cancelled, Some(1234.)));
}

#[test]
fn usage_unpriced_and_unused() {
    let unpriced = completion(&frame("u", &data(5, "glm", "completed", 9., None, Some(usage(1_000, 100, 0, 0, None))))).unwrap();
    let u = unpriced.usage.unwrap();
    assert_eq!((u.input, u.output, u.cost), (1_000, 100, None), "tokens known, cost unknown: unpriced");
    // Nothing used: the daemon leaves the cost out; nothing was spent.
    let unused = completion(&frame("z", &data(6, "idle", "completed", 1., None, Some(usage(0, 0, 0, 0, None))))).unwrap();
    assert_eq!(unused.usage.unwrap().cost, Some(0.));
    // A cost that is no number is unpriced, never a sum's NaN.
    let mut d = data(7, "x", "completed", 1., None, Some(usage(1, 1, 0, 0, None)));
    d["usage"]["cost_usd"] = json!("free");
    assert_eq!(completion(&frame("n", &d)).unwrap().usage.unwrap().cost, None);
    d["usage"]["cost_usd"] = json!(-1.0);
    assert_eq!(completion(&frame("n", &d)).unwrap().usage.unwrap().cost, None);
}

/// One run however often it is heard: live, then its history message,
/// then a re-attach's whole history and replayed frame again.
#[test]
fn a_run_is_counted_once_live_history_and_reattach() {
    let (a, b) = (frame("e-1", &priced(1, "scout", 1.25)), frame("e-2", &priced(2, "spike", 2.5)));
    let mut l = Ledger::default();
    l.live(&a);
    l.history(&[message(&a)]);
    l.live(&b);
    l.history(&[message(&b)]);
    let once = l.sum();
    assert_eq!(once.runs, 2);
    assert!((once.usage.cost.unwrap() - 3.75).abs() < 1e-9, "{once:?}");
    // The re-attach: the whole history again, and the replay's frames.
    l.history(&[message(&a), message(&b)]);
    l.live(&a);
    l.live(&b);
    assert_eq!(l.sum(), once, "nothing counted twice");
    assert_eq!(l.runs().len(), 2);
    assert!(l.runs().iter().all(|r| r.live), "heard live");
}

/// A cold-started daemon numbers its workers from 1 again: the same
/// handle and id, another completion (its own event id), is another run.
#[test]
fn a_reused_handle_is_another_run() {
    let mut l = Ledger::default();
    l.history(&[message(&frame("e-old", &priced(1, "redactor", 1.))), message(&frame("e-new", &priced(1, "asu-data", 2.)))]);
    assert_eq!(l.runs().len(), 2);
    assert!((l.sum().usage.cost.unwrap() - 3.).abs() < 1e-9);
}

/// A resumed worker's runs are one chain (each run's usage is its own, the
/// daemon's `WorkerUsage` starts at zero on a resume): its sum is theirs.
/// A run continues the run of the call its resume's call resumed; with no
/// call to follow (its calls compacted away), it stands alone: its
/// handle is no proof. Shady #167 R3-1.
#[test]
fn a_resumed_workers_runs_chain_with_their_sum() {
    let u = |c| Some(usage(10, 20, 300, 40, Some(c)));
    let run = |id: &str, d: Value| message(&frame(id, &d));
    let mut h = started("t1", "subagent_start", json!({"agent": "spike", "task": "a"}), 1, "spike").to_vec();
    h.push(run("e-1", data(1, "spike", "timed_out", 5400., None, u(5.0))));
    h.extend(started("t2", "subagent_start", json!({"agent": "shady", "task": "b"}), 2, "shady"));
    h.push(run("e-2", data(2, "shady", "completed", 300., None, u(0.5))));
    h.extend(resume("t3", 3, "spike", 1));
    h.push(run("e-3", data(3, "spike", "completed", 100., Some("sa_1"), u(1.0))));
    h.extend(resume("t4", 4, "spike", 3));
    h.push(run("e-4", data(4, "spike", "completed", 50., Some("sa_3"), Some(usage(1, 2, 3, 4, None)))));
    let mut l = Ledger::default();
    l.history(&h);
    let g = l.view(&listed(&h), true).groups.clone();
    assert_eq!(g.len(), 2, "{g:#?}");
    // Newest first: the chain's newest run is the newest of all.
    let chain = &g[0];
    assert_eq!(chain.entries.iter().map(|e| e.handle.as_str()).collect::<Vec<_>>(), ["sa_4", "sa_3", "sa_1"]);
    assert_eq!(chain.sum.runs, 3);
    assert_eq!(chain.sum.priced, 2);
    assert_eq!(chain.sum.unpriced, 1);
    assert!((chain.sum.usage.cost.unwrap() - 6.0).abs() < 1e-9, "the unpriced run is not in it");
    assert_eq!(chain.sum.usage.input, 21);
    assert_eq!(chain.sum.usage.cache_write, 84);
    assert!((chain.sum.secs - 5550.).abs() < 1e-9);
    assert_eq!(g[1].entries.len(), 1);
    assert_eq!(g[1].entries[0].name, "shady");
    // No call to follow (the calls compacted away): each run alone, a
    // resume's run before unknown, not its handle's.
    let g = groups(&l, &[]);
    assert_eq!(g.len(), 4, "{g:#?}");
    let alone = |event: &str| g.iter().find(|g| g.entries[0].event == event).map(|g| (g.entries.len(), g.sum.unlinked));
    assert_eq!([alone("e-4"), alone("e-3"), alone("e-1")], [Some((1, 1)), Some((1, 1)), Some((1, 0))]);
    assert!((l.sum().usage.cost.unwrap() - 6.5).abs() < 1e-9, "each counted once all the same");

    // sa_1 reused by a cold-started daemon, after the first chain: a resume
    // of sa_1 now continues the newer sa_1 (the call holding it when the
    // resume came).
    h.extend(started("t5", "subagent_start", json!({"agent": "other", "task": "c"}), 1, "other"));
    h.push(run("e-5", data(1, "other", "completed", 9., None, u(0.25))));
    h.extend(resume("t6", 6, "other", 1));
    h.push(run("e-6", data(6, "other", "completed", 9., Some("sa_1"), u(0.25))));
    let mut l = Ledger::default();
    l.history(&h);
    let g = l.view(&listed(&h), true).groups.clone();
    assert_eq!(g[0].entries.iter().map(|e| e.event.as_str()).collect::<Vec<_>>(), ["e-6", "e-5"]);
    assert_eq!(g[1].entries.iter().map(|e| e.event.as_str()).collect::<Vec<_>>(), ["e-4", "e-3", "e-1"]);
}

/// The session's figures with the workers' added, and the split said; an
/// unpriced run's tokens are in, its cost is not, and the split says so.
#[test]
fn totals_add_the_workers_and_say_the_split() {
    let mut l = Ledger::default();
    l.history(&[
        message(&frame("e-1", &data(1, "a", "completed", 1., None, Some(usage(100, 200, 3_000, 400, Some(6.0)))))),
        message(&frame("e-2", &data(2, "b", "timed_out", 1., None, Some(usage(10, 20, 300, 40, Some(2.1)))))),
        message(&frame("e-3", &data(3, "c", "completed", 1., None, Some(usage(1, 2, 3, 4, None))))),
        message(&frame("e-4", &data(4, "d", "completed", 1., None, None))),
    ]);
    let s = l.sum();
    assert_eq!((s.runs, s.priced, s.unpriced, s.unreported), (4, 2, 1, 1));
    let w = s.usage;
    assert_eq!((w.input, w.output, w.cache_read, w.cache_write), (111, 222, 3_303, 444));
    assert!((w.cost.unwrap() - 8.1).abs() < 1e-9);
    let session = crate::stats::Tokens { input: 1_000, output: 2_000, cache_read: 30_000, cache_creation: 4_000 };
    let t = with_workers(Some(4.3), Some(session), &s);
    assert!((t.cost.unwrap() - 12.4).abs() < 1e-9, "{t:?}");
    let tk = t.tokens.unwrap();
    assert_eq!((tk.input, tk.output, tk.cache_read, tk.cache_creation), (1_111, 2_222, 33_303, 4_444));
    assert_eq!(split(&s).as_deref(), Some("incl. workers $8.10 · 4.1k tokens · 1 unpriced, not in $"));
    // The session's own unknown stays unknown: the sum is not the workers'.
    assert_eq!(with_workers(None, None, &s).cost, None);
    assert_eq!(with_workers(None, None, &s).tokens, None);
    // All unpriced: tokens in, no spend added.
    let mut l = Ledger::default();
    l.history(&[message(&frame("e-3", &data(3, "c", "completed", 1., None, Some(usage(1, 2, 3, 4, None)))))]);
    assert_eq!(with_workers(Some(1.0), Some(session), &l.sum()).cost, Some(1.0));
    assert_eq!(split(&l.sum()).as_deref(), Some("incl. workers $0.00 · 10 tokens · 1 unpriced, not in $"));
}

#[test]
fn no_workers_change_nothing() {
    let l = Ledger::default();
    let s = l.sum();
    assert_eq!((s.runs, s.priced, s.unpriced, s.unreported), (0, 0, 0, 0));
    assert_eq!(split(&s), None, "no split to say");
    let session = crate::stats::Tokens { input: 1, output: 2, cache_read: 3, cache_creation: 4 };
    let t = with_workers(Some(0.35), Some(session), &s);
    assert_eq!((t.cost, t.tokens), (Some(0.35), Some(session)));
    assert!(groups(&l, &[]).is_empty());
    // Runs with nothing reported: listed, but no split (nothing to add).
    let mut l = Ledger::default();
    l.history(&[message(&frame("e-4", &data(4, "d", "completed", 1., None, None)))]);
    assert_eq!(split(&l.sum()), None);
    assert_eq!(groups(&l, &[]).len(), 1);
}

/// A running worker is listed first, under its chain when its call
/// resumed one; a live completion of its handle stands for it at once (its
/// rows still say running for a moment). A run of that handle from the
/// history (a reused id) does not. With no call to follow, alone.
#[test]
fn running_workers_list_first_and_chain() {
    let mut l = Ledger::default();
    l.history(&[message(&frame("e-1", &priced(1, "spike", 1.))), message(&frame("e-2", &priced(2, "shady", 2.)))]);
    // In the order their calls came: sa_3 the newest.
    let one = Current { key: Some("t1".into()), event: Some("e-1".into()), secs: Some(60.), ..cur(1, "spike", Liveness::Done) };
    let three = Current {
        key: Some("t3".into()),
        resumes: Some("t1".into()),
        from: Some(1),
        secs: Some(12.),
        ..cur(3, "spike", Liveness::Running)
    };
    let now = [one, cur(2, "fresh", Liveness::Running), three.clone()];
    // Its call gone: alone, its run before unknown.
    let g = groups(&l, &[Current { key: None, resumes: None, ..three }]);
    assert_eq!(g.len(), 3, "{g:#?}");
    assert_eq!((g[0].entries[0].handle.as_str(), g[0].entries.len(), g[0].sum.unlinked), ("sa_3", 1, 1));
    let g = groups(&l, &now);
    let heads: Vec<_> = g.iter().map(|g| (g.entries[0].handle.as_str(), g.entries[0].live)).collect();
    assert_eq!(heads, [("sa_3", Liveness::Running), ("sa_2", Liveness::Running), ("sa_2", Liveness::Done)], "{g:#?}");
    assert_eq!(g[0].entries.len(), 2, "sa_3 continues sa_1");
    assert_eq!(g[0].sum.running, 1);
    assert_eq!(g[0].sum.secs, 60., "a running run's time is read as drawn, not summed");
    assert_eq!(g[0].entries[0].usage, None, "a running worker's usage comes with its end");
    // sa_2's completion heard live (the list has its event): the running row
    // is that run now.
    l.live(&frame("e-2b", &priced(2, "fresh", 0.5)));
    let now = [now[0].clone(), Current { event: Some("e-2b".into()), ..now[1].clone() }, now[2].clone()];
    let g = groups(&l, &now);
    assert_eq!(g.iter().filter(|g| g.entries.iter().any(|e| e.live == Liveness::Running && e.id == 2)).count(), 0, "{g:#?}");
    assert_eq!(g.iter().map(|g| g.entries.len()).sum::<usize>(), 4);
    // Cancelled by the user (no completion comes): listed, usage not
    // reported; ended with a completion in the ledger: not twice; ended with
    // none heard (compacted away, still on its way): not as if it said
    // nothing.
    let ended = [
        Current { secs: Some(3.), ..cur(9, "gone", Liveness::Cancelled) },
        Current { secs: Some(60.), event: Some("e-1".into()), ..cur(1, "spike", Liveness::Done) },
        Current { secs: Some(60.), ..cur(7, "lost", Liveness::TimedOut) },
    ];
    let g = groups(&l, &ended);
    let cancelled: Vec<_> = g.iter().flat_map(|g| &g.entries).filter(|e| e.id == 9).collect();
    assert_eq!(cancelled.len(), 1);
    assert_eq!((cancelled[0].live, cancelled[0].usage), (Liveness::Cancelled, None));
    assert_eq!(g.iter().flat_map(|g| &g.entries).filter(|e| e.id == 1).count(), 1);
    assert_eq!(g.iter().flat_map(|g| &g.entries).filter(|e| e.id == 7).count(), 0);
    assert_eq!(groups(&l, &ended).iter().map(|g| g.sum.unreported).sum::<usize>(), 1);
    // Stopped by a daemon reload: cancelled, and its carry is a completion
    // (status `cancelled`): the run, once.
    l.live(&frame("e-4", &data(4, "carried", "cancelled", 9., None, None)));
    let reload = [Current { secs: Some(9.), event: Some("e-4".into()), ..cur(4, "carried", Liveness::Cancelled) }];
    let g = groups(&l, &reload);
    assert_eq!(g.iter().flat_map(|g| &g.entries).filter(|e| e.id == 4).count(), 1, "{g:#?}");
}

#[test]
fn a_cleared_conversation_starts_over() {
    let mut l = Ledger::default();
    l.live(&frame("e-1", &priced(1, "a", 1.)));
    let rev = l.rev();
    l.clear(["sa_9".to_string()]);
    assert!(l.runs().is_empty());
    assert_ne!(l.rev(), rev, "a change");
    // Heard again after (a replace's history): one again.
    l.history(&[message(&frame("e-1", &priced(1, "a", 1.)))]);
    assert_eq!(l.sum().runs, 1);
    // A worker the last conversation cancelled is its, not this one's; one
    // running on is listed.
    let now = [cur(9, "old", Liveness::Cancelled), cur(10, "new", Liveness::Cancelled)];
    let ids: Vec<u64> = groups(&l, &now).iter().flat_map(|g| &g.entries).map(|e| e.id).collect();
    assert_eq!(ids, [10, 1]);
    let on = [cur(9, "old", Liveness::Running)];
    assert_eq!(groups(&l, &on).len(), 2);
}

/// What a row says: its cost, its tokens, its time.
#[test]
fn a_rows_words() {
    let u = |c| Usage { requests: 1, input: 791, output: 29_850, cache_read: 21_125_547, cache_write: 39_896, cost: c };
    assert_eq!(cost_text(Some(&u(Some(5.0248)))), "$5.02");
    assert_eq!(cost_text(Some(&u(Some(0.004)))), "<$0.01");
    assert_eq!(cost_text(Some(&u(Some(0.)))), "$0.00");
    assert_eq!(cost_text(Some(&u(None))), "unpriced");
    assert_eq!(cost_text(None), "—");
    assert_eq!(
        token_facts(Some(&u(None))),
        [("in", "791".into()), ("out", "29.9k".into()), ("read", "21.1M".into()), ("write", "39.9k".into())]
    );
    assert_eq!(token_facts(None).iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["—"; 4]);
    assert_eq!(time_text(Some(5400.5)), "1h 30m");
    assert_eq!(time_text(None), "—");
}

// ── round 2 (Shady #167): a redraw builds nothing; a reconnect keeps what
// was heard; a worker is its run by its completion, not its handle or name;
// a resume chains through a cancelled run; a chain says what its sum lacks.

/// A start call and its result naming `sa_{n}`, as the history has them.
fn started(call: &str, tool: &str, input: Value, n: u64, name: &str) -> [Value; 2] {
    [
        json!({"role": "assistant", "content": [{"type": "tool_use", "id": call, "name": tool, "input": input}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": call,
            "content": format!("{{\"agent_name\":\"{name}\",\"handle_id\":\"sa_{n}\",\"status\":\"running\"}}")}]}),
    ]
}

/// A resume of `sa_{from}` (its call) and its result naming `sa_{n}`.
fn resume(call: &str, n: u64, name: &str, from: u64) -> [Value; 2] {
    started(call, "subagent_resume", json!({"handle_id": format!("sa_{from}"), "instructions": "go on"}), n, name)
}

/// The session's list as it reads history `h`.
fn listed(h: &[Value]) -> crate::subagents::Subagents {
    let mut list = crate::subagents::Subagents::default();
    list.reset(h, false);
    list
}

/// The daemon's worker rows: `(n, name, status, elapsed)`.
fn rows(list: &[(u64, &str, &str, f64)]) -> SessionEvent {
    let rows: Vec<Value> = list
        .iter()
        .map(|(n, name, status, secs)| {
            json!({"subagent_id": n, "agent_name": name, "status": status, "cancel_requested": *status == "cancelled",
                "elapsed_secs": secs, "finished_elapsed": null, "step": "reading", "tools": 3, "handle_id": format!("sa_{n}"), "model": "m"})
        })
        .collect();
    decode_event(&json!({"ev": "subagent_rows", "rows": rows})).unwrap()
}

fn external(e: &ExternalEvent) -> SessionEvent {
    SessionEvent::External { event: Box::new(e.clone()) }
}

/// A redraw reads what was built: it walks no history, many runs or one
/// long chain. The runs changing builds again, once; a running worker's
/// time alone does not (it is read as drawn).
#[test]
fn a_redraw_reads_what_was_built() {
    let list = crate::subagents::Subagents::default();
    let mut l = Ledger::default();
    l.history(&(1..=1_000).map(|n| message(&frame(&format!("e-{n}"), &priced(n, "w", 0.01)))).collect::<Vec<_>>());
    for _ in 0..100 {
        let v = l.view(&list, true);
        assert_eq!((v.runs, v.groups.len()), (1_000, 1_000));
    }
    assert_eq!(l.memo_counts(), (1, 1), "(looks, builds): the first draw's only");
    l.live(&frame("e-new", &priced(1_001, "w", 0.01)));
    for _ in 0..10 {
        assert_eq!(l.view(&list, true).runs, 1_001);
    }
    assert_eq!(l.memo_counts(), (2, 2), "a new run: built again, once");
    // One chain of 1,000 runs, each resuming the last (its call, then its
    // completion).
    let mut h = Vec::new();
    for n in 1..=1_000u64 {
        let from = (n > 1).then(|| format!("sa_{}", n - 1));
        let call = format!("t{n}");
        h.extend(match n {
            1 => started(&call, "subagent_start", json!({"agent": "spike", "task": "a"}), n, "spike"),
            _ => resume(&call, n, "spike", n - 1),
        });
        h.push(message(&frame(
            &format!("e-{n}"),
            &data(n, "spike", "completed", 1., from.as_deref(), Some(usage(1, 1, 1, 1, Some(0.01)))),
        )));
    }
    let mut c = Ledger::default();
    c.history(&h);
    let calls = listed(&h);
    for _ in 0..100 {
        let v = c.view(&calls, true);
        assert_eq!((v.groups.len(), v.groups[0].entries.len()), (1, 1_000));
        assert_eq!(v.groups[0].entries[0].handle, "sa_1000", "the newest heads it");
    }
    assert_eq!(c.memo_counts(), (1, 1));
    // A running worker's rows: its time changes, nothing to build.
    let mut list = crate::subagents::Subagents::default();
    list.reset(&started("t5", "subagent_start", json!({"agent": "sentry", "task": "watch"}), 5, "sentry"), false);
    list.on_session(&rows(&[(5, "sentry", "running", 12.)]));
    let v = l.view(&list, true);
    assert_eq!((v.runs, v.running), (1_002, 1));
    let counts = l.memo_counts();
    list.on_session(&rows(&[(5, "sentry", "running", 13.)]));
    assert_eq!(l.view(&list, true).running, 1);
    assert_eq!(l.memo_counts(), (counts.0 + 1, counts.1), "looked at the list, built nothing");
    assert_eq!(list.elapsed(5), Some(13.), "its time, as drawn");
    // It ends: built again.
    list.on_session(&rows(&[(5, "sentry", "completed", 14.)]));
    assert_eq!(l.view(&list, true).running, 0);
    assert_eq!(l.memo_counts().1, counts.1 + 1);
}

/// An attach snapshot of session `s`, journal `journal` (`""`: an older
/// daemon's, none), its own spend $1.00.
fn snapshot(journal: &str, messages: Vec<Value>) -> Box<synaps_client::protocol::Attached> {
    replayed(journal, messages, false, vec![])
}

/// The same, its actor streaming a turn or not, with its replay (`events`,
/// as the wire has them).
fn replayed(journal: &str, messages: Vec<Value>, streaming: bool, events: Vec<Value>) -> Box<synaps_client::protocol::Attached> {
    let header = if journal.is_empty() { json!({}) } else { json!({"id": journal}) };
    let replay: Vec<Value> =
        events.into_iter().enumerate().map(|(k, e)| json!({"session_id": "s", "seq": k + 1, "ts": "t", "event": e})).collect();
    let v = json!({"type": "attached", "client": 2, "meta": {"id": "s"}, "conversation": {"header": header, "api_messages": messages,
        "cost": 1.0, "tokens": {"input": 10, "output": 20, "cache_read": 70, "cache_creation": 20}}, "streaming": streaming, "replay": replay});
    match synaps_client::protocol::decode_frame(&v.to_string()).unwrap() {
        synaps_client::protocol::DaemonFrame::Attached(a) => a,
        other => panic!("{other:?}"),
    }
}

/// A reconnect to the same conversation keeps the usage heard live that
/// its history cannot say (a form whose data was cut, a run compacted
/// away); another conversation (a `/clear` made while detached) starts
/// from its own history.
#[test]
fn a_reconnect_keeps_what_was_heard_live() {
    let mut d = data(12, "tester", "failed", 3.5, None, Some(usage(1, 2, 3, 4, Some(0.5))));
    d["error"] = json!("e".repeat(1200));
    let e = frame("e-12", &d);
    let cut = json!({"role": "user", "content": e.form()});
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j1", vec![]));
    s.on_session(&external(&e), &json!({}));
    assert_eq!(s.workers.sum().usage.cost, Some(0.5));
    // The link drops; the next turn cleared the replay: its cut form alone.
    s.on_detached();
    s.on_attached(&snapshot("j1", vec![cut.clone()]));
    assert_eq!(s.workers.runs().len(), 1);
    assert_eq!(s.workers.sum().usage.cost, Some(0.5), "heard live: kept");
    // Compacted here: the same conversation under its new journal.
    let compacted =
        decode_event(&json!({"ev": "compaction_applied", "previous_session_id": "j1", "session_id": "j2", "msg_count": 3})).unwrap();
    s.on_session(&compacted, &json!({}));
    s.on_detached();
    s.on_attached(&snapshot("j2", vec![]));
    assert_eq!(s.workers.sum().usage.cost, Some(0.5), "compacted away: still this conversation's");
    // Cleared while detached (another journal): its history alone.
    s.on_detached();
    s.on_attached(&snapshot("j3", vec![cut.clone()]));
    assert_eq!((s.workers.runs().len(), s.workers.sum().usage.cost, s.workers.sum().unreported), (1, None, 1), "its history's word");
    // Heard live now: its usage, in the sum.
    s.on_session(&external(&e), &json!({}));
    assert_eq!((s.workers.sum().usage.cost, s.workers.sum().unreported), (Some(0.5), 0));
    // Cleared here: nothing of the last one comes back with a re-attach.
    s.on_session(&decode_event(&json!({"ev": "cleared", "session_id": "j4"})).unwrap(), &json!({}));
    s.on_attached(&snapshot("j4", vec![]));
    assert!(s.workers.runs().is_empty());
    // A worker the last conversation's user cancelled is its, not this one's.
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j1", started("t9", "subagent_start", json!({"agent": "gone", "task": "x"}), 9, "gone").to_vec()));
    s.on_session(&rows(&[(9, "gone", "cancelled", 3.)]), &json!({}));
    assert_eq!(s.workers.view(&s.subagents, true).runs, 1, "listed: no completion comes");
    s.on_detached();
    s.on_attached(&snapshot("j2", vec![]));
    assert_eq!(s.workers.view(&s.subagents, true).runs, 0, "cleared while detached: the last one's");
    // An older daemon's (no journal): no telling it is the same: its own.
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("", vec![]));
    s.on_session(&external(&e), &json!({}));
    s.on_attached(&snapshot("", vec![cut]));
    assert_eq!(s.workers.sum().usage.cost, None);
}

/// A cold-started daemon's `sa_1` named as the old one, cancelled by the
/// user (no completion): two rows; only the new one opens its view; the
/// old run's cost once.
#[test]
fn a_reused_handle_and_name_is_not_the_old_run() {
    let mut l = Ledger::default();
    l.history(&[message(&frame("e-old", &priced(1, "spike", 2.)))]);
    let new = Current { call: Some("t-new".into()), key: Some("t-new".into()), secs: Some(4.), ..cur(1, "spike", Liveness::Cancelled) };
    let g = groups(&l, std::slice::from_ref(&new));
    let all: Vec<&Entry> = g.iter().flat_map(|g| &g.entries).collect();
    assert_eq!(all.len(), 2, "{g:#?}");
    let old = all.iter().find(|e| e.event == "e-old").expect("the old run");
    assert_eq!(old.opens, None, "sa_1 is another worker now");
    let cancelled = all.iter().find(|e| e.event.is_empty()).expect("the cancelled run");
    assert_eq!((cancelled.live, cancelled.usage), (Liveness::Cancelled, None));
    assert_eq!(cancelled.opens.as_ref().and_then(|o| o.call.as_deref()), Some("t-new"));
    let sum = g.iter().fold(0., |c, g| c + g.sum.usage.cost.unwrap_or(0.));
    assert!((sum - 2.).abs() < 1e-9);
    // The list's worker is the old run (its completion its): that one opens.
    let then =
        Current { call: Some("t-old".into()), key: Some("t-old".into()), event: Some("e-old".into()), ..cur(1, "spike", Liveness::Done) };
    let g = groups(&l, &[then]);
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].entries[0].opens.as_ref().and_then(|o| o.call.as_deref()), Some("t-old"));

    // The same from the session's list as it reads them: the history, then
    // the rows (the new one cancelled).
    let mut list = crate::subagents::Subagents::default();
    let mut h = started("t-old", "subagent_start", json!({"agent": "spike", "task": "a"}), 1, "spike").to_vec();
    h.push(message(&frame("e-old", &priced(1, "spike", 2.))));
    h.extend(started("t-new", "subagent_start", json!({"agent": "spike", "task": "b"}), 1, "spike"));
    list.reset(&h, false);
    list.on_session(&rows(&[(1, "spike", "cancelled", 4.)]));
    let mut l = Ledger::default();
    l.history(&h);
    let v = l.view(&list, true);
    let all: Vec<&Entry> = v.groups.iter().flat_map(|g| &g.entries).collect();
    assert_eq!(all.len(), 2, "{v:#?}");
    assert_eq!(all.iter().find(|e| e.event == "e-old").and_then(|e| e.opens.as_ref()), None);
    let cancelled = all.iter().find(|e| e.event.is_empty()).expect("listed");
    assert_eq!(cancelled.opens.as_ref().and_then(|o| o.call.as_deref()), Some("t-new"));
    // Its completion heard live (a reload's carry): the list knows it is that run.
    let carry = frame("e-new", &data(1, "spike", "cancelled", 5., None, None));
    list.on_session(&external(&carry));
    l.live(&carry);
    let v = l.view(&list, true);
    let all: Vec<&Entry> = v.groups.iter().flat_map(|g| &g.entries).collect();
    assert_eq!(all.len(), 2, "{v:#?}");
    assert_eq!(all.iter().find(|e| e.event == "e-new").and_then(|e| e.opens.as_ref()).and_then(|o| o.call.as_deref()), Some("t-new"));
}

/// A resume of a worker the user cancelled chains to it: cancelled →
/// resumed (running, then done) → resumed again; done → cancelled resume
/// → resumed. One chain, its newest run its head, the cancelled run's
/// usage unknown; by the list's calls. With none, no chain: by handle is
/// a guess (Shady #167 R3-1).
#[test]
fn a_resume_chains_through_a_cancelled_run() {
    let u = |c| Some(usage(10, 20, 300, 40, Some(c)));
    let handles = |g: &Group| g.entries.iter().map(|e| e.handle.clone()).collect::<Vec<_>>();
    let mut l = Ledger::default();
    let sa1 = Current { key: Some("t1".into()), ..cur(1, "spike", Liveness::Cancelled) };
    let sa2 = Current { key: Some("t2".into()), resumes: Some("t1".into()), from: Some(1), ..cur(2, "spike", Liveness::Running) };
    let g = groups(&l, &[sa1.clone(), sa2.clone()]);
    assert_eq!(g.len(), 1, "{g:#?}");
    assert_eq!(handles(&g[0]), ["sa_2", "sa_1"]);
    assert_eq!((g[0].sum.running, g[0].sum.unreported), (1, 1));
    l.live(&frame("e-2", &data(2, "spike", "completed", 60., Some("sa_1"), u(1.0))));
    l.live(&frame("e-3", &data(3, "spike", "completed", 30., Some("sa_2"), u(0.5))));
    let sa2 = Current { live: Liveness::Done, event: Some("e-2".into()), ..sa2 };
    let sa3 = Current {
        key: Some("t3".into()),
        resumes: Some("t2".into()),
        from: Some(2),
        event: Some("e-3".into()),
        ..cur(3, "spike", Liveness::Done)
    };
    let g = groups(&l, &[sa1.clone(), sa2, sa3]);
    assert_eq!(g.len(), 1, "{g:#?}");
    assert_eq!(handles(&g[0]), ["sa_3", "sa_2", "sa_1"]);
    assert_eq!((g[0].sum.runs, g[0].sum.priced, g[0].sum.unreported), (3, 2, 1));
    assert!((g[0].sum.usage.cost.unwrap() - 1.5).abs() < 1e-9);
    assert_eq!(g[0].entries[2].usage, None, "the cancelled run's: unknown");
    // The resumes' calls gone: three alone, two runs before unknown.
    let g = groups(&l, std::slice::from_ref(&sa1));
    assert_eq!(g.len(), 3, "{g:#?}");
    // The cancelled sa_1 (ended, no run), then the runs: each alone.
    assert_eq!(g.iter().map(|g| (g.entries.len(), g.sum.unlinked)).collect::<Vec<_>>(), [(1, 0), (1, 1), (1, 1)], "{g:#?}");
    // A cold-started daemon between: the old sa_1's run, a new sa_1 (also
    // spike) cancelled, and a resume of the new one: the resume's call says
    // which (its handle alone would name the old one).
    let mut l = Ledger::default();
    l.live(&frame("e-old", &data(1, "spike", "completed", 60., None, u(2.0))));
    l.live(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5))));
    let now = [
        Current { key: Some("t-new".into()), ..cur(1, "spike", Liveness::Cancelled) },
        Current {
            key: Some("t2".into()),
            resumes: Some("t-new".into()),
            from: Some(1),
            event: Some("e-2".into()),
            ..cur(2, "spike", Liveness::Done)
        },
    ];
    let g = groups(&l, &now);
    assert_eq!(g.iter().map(&handles).collect::<Vec<_>>(), [vec!["sa_2", "sa_1"], vec!["sa_1"]], "{g:#?}");
    assert_eq!(g[0].entries[1].live, Liveness::Cancelled, "the new sa_1");
    // The same as the session's list reads it.
    let mut list = crate::subagents::Subagents::default();
    let mut h = started("t-old", "subagent_start", json!({"agent": "spike", "task": "a"}), 1, "spike").to_vec();
    h.push(message(&frame("e-old", &data(1, "spike", "completed", 60., None, u(2.0)))));
    h.extend(started("t-new", "subagent_start", json!({"agent": "spike", "task": "b"}), 1, "spike"));
    list.reset(&h, false);
    list.on_session(&rows(&[(1, "spike", "cancelled", 4.)]));
    let mut more = started("t2", "subagent_resume", json!({"handle_id": "sa_1", "instructions": "go on"}), 2, "spike").to_vec();
    more.push(message(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5)))));
    list.append(&more);
    h.extend(more);
    let mut l = Ledger::default();
    l.history(&h);
    let v = l.view(&list, true);
    assert_eq!(v.groups.iter().map(&handles).collect::<Vec<_>>(), [vec!["sa_2", "sa_1"], vec!["sa_1"]], "{v:#?}");
    assert_eq!(v.groups[1].entries[0].event, "e-old");
    // Resumed twice: the chain's deepest heads it; one of its runs running
    // lists it first.
    let mut l = Ledger::default();
    l.live(&frame("e-1", &data(1, "spike", "completed", 60., None, u(1.0))));
    l.live(&frame("e-2", &data(2, "spike", "completed", 60., Some("sa_1"), u(1.0))));
    l.live(&frame("e-3", &data(3, "spike", "completed", 60., Some("sa_2"), u(1.0))));
    l.live(&frame("e-9", &data(9, "other", "completed", 60., None, u(1.0))));
    let call = |n: u64, from: Option<u64>, live| Current {
        key: Some(format!("t{n}")),
        resumes: from.map(|f| format!("t{f}")),
        from,
        event: (live == Liveness::Done).then(|| format!("e-{n}")),
        ..cur(n, "spike", live)
    };
    let calls = [
        call(1, None, Liveness::Done),
        call(2, Some(1), Liveness::Done),
        call(3, Some(2), Liveness::Done),
        call(4, Some(1), Liveness::Running),
    ];
    let g = groups(&l, &calls);
    assert_eq!(g.len(), 2, "{g:#?}");
    assert_eq!(handles(&g[0]), ["sa_3", "sa_4", "sa_2", "sa_1"], "running: first");
    // Done → a cancelled resume → its resume.
    let mut l = Ledger::default();
    l.live(&frame("e-1", &data(1, "spike", "completed", 60., None, u(1.0))));
    l.live(&frame("e-3", &data(3, "spike", "completed", 30., Some("sa_2"), u(0.5))));
    let sa1 = Current { key: Some("t1".into()), event: Some("e-1".into()), ..cur(1, "spike", Liveness::Done) };
    let sa2 = Current { key: Some("t2".into()), resumes: Some("t1".into()), from: Some(1), ..cur(2, "spike", Liveness::Cancelled) };
    let sa3 = Current {
        key: Some("t3".into()),
        resumes: Some("t2".into()),
        from: Some(2),
        event: Some("e-3".into()),
        ..cur(3, "spike", Liveness::Done)
    };
    let g = groups(&l, &[sa1, sa2.clone(), sa3]);
    assert_eq!(g.len(), 1, "{g:#?}");
    assert_eq!(handles(&g[0]), ["sa_3", "sa_2", "sa_1"], "the cancelled run is not its head");
    assert_eq!(g[0].entries[1].live, Liveness::Cancelled);
    assert_eq!((g[0].sum.priced, g[0].sum.unreported), (2, 1));
    // No calls: no chain.
    let g = groups(&l, &[Current { key: None, resumes: None, ..sa2 }]);
    assert_eq!(g.len(), 3, "{g:#?}");
    assert_eq!(g.iter().map(|g| g.sum.unlinked).sum::<usize>(), 2);
}

/// A chain's line never says a part as the whole: a run not reported or
/// running makes its cost and tokens at least, and says so; an unpriced
/// run its cost alone (its tokens are known).
#[test]
fn a_chains_line_says_what_its_sum_lacks() {
    // Each run's call (`t{n}`, a resume's the call it resumed).
    let chain = |runs: &[Value], now: &[Current]| {
        let mut l = Ledger::default();
        l.history(&runs.iter().enumerate().map(|(i, d)| message(&frame(&format!("e-{i}"), d))).collect::<Vec<_>>());
        let calls = runs.iter().enumerate().map(|(i, d)| {
            let n = d["subagent_id"].as_u64().unwrap();
            let from = d["resumed_from"].as_str().map(|h| h.trim_start_matches("sa_").parse::<u64>().unwrap());
            Current {
                key: Some(format!("t{n}")),
                resumes: from.map(|f| format!("t{f}")),
                from,
                event: Some(format!("e-{i}")),
                ..cur(n, d["agent_name"].as_str().unwrap(), Liveness::Done)
            }
        });
        let now: Vec<Current> = calls.chain(now.iter().cloned()).collect();
        let g = groups(&l, &now);
        assert_eq!(g.len(), 1, "{g:#?}");
        chain_text(&g[0].sum)
    };
    let first = data(1, "spike", "timed_out", 5400., None, Some(usage(10, 20, 300, 40, Some(5.0))));
    // Priced + not reported (an older daemon's completion, no usage).
    let t = chain(&[first.clone(), data(2, "spike", "completed", 600., Some("sa_1"), None)], &[]);
    assert_eq!(t, ChainText { cost: "≥$5.00".into(), tokens_at_least: true, missing: Some("1 not reported".into()) });
    // Priced + unpriced: at least its cost; its tokens whole.
    let t = chain(&[first.clone(), data(2, "spike", "completed", 600., Some("sa_1"), Some(usage(1, 2, 3, 4, None)))], &[]);
    assert_eq!(t, ChainText { cost: "≥$5.00".into(), tokens_at_least: false, missing: None });
    // Priced + running.
    let running = Current { key: Some("t2".into()), resumes: Some("t1".into()), from: Some(1), ..cur(2, "spike", Liveness::Running) };
    let t = chain(std::slice::from_ref(&first), &[running]);
    assert_eq!(t, ChainText { cost: "≥$5.00".into(), tokens_at_least: true, missing: Some("1 running".into()) });
    // Whole: exact.
    let t = chain(&[first.clone(), data(2, "spike", "completed", 600., Some("sa_1"), Some(usage(1, 2, 3, 4, Some(1.))))], &[]);
    assert_eq!(t, ChainText { cost: "$6.00".into(), tokens_at_least: false, missing: None });
    // Nothing reported: no sum at all.
    let t = chain(&[data(1, "a", "failed", 1., None, None), data(2, "a", "completed", 1., Some("sa_1"), None)], &[]);
    assert_eq!(t, ChainText { cost: "—".into(), tokens_at_least: false, missing: Some("2 not reported".into()) });
    // Unpriced and not reported: unpriced, its tokens at least.
    let t =
        chain(&[data(1, "a", "completed", 1., None, Some(usage(1, 2, 3, 4, None))), data(2, "a", "failed", 1., Some("sa_1"), None)], &[]);
    assert_eq!(t, ChainText { cost: "unpriced".into(), tokens_at_least: true, missing: Some("1 not reported".into()) });
}

/// The folds: four groups, then a page each `+N more`; an opened chain
/// shows its runs a page at a time.
#[test]
fn the_folds_show_a_page_at_a_time() {
    let mut ui = Ui::default();
    assert_eq!((ui.shown(3), ui.shown(1_000)), (3, SHOWN));
    ui.more = 2;
    assert_eq!(ui.shown(1_000), SHOWN + 2 * PAGE);
    assert_eq!(ui.links("k", 1_000), None, "folded");
    ui.open.insert("k".into(), 1);
    assert_eq!((ui.links("k", 1_000), ui.links("k", 3)), (Some(LINKS), Some(3)));
}

// ── round 3 (Shady #167 R2): an attach's replay of the last conversation's
// turn is not this one's; a resume's run before it across a reused handle.

fn cleared(j: &str) -> Value {
    json!({"ev": "cleared", "session_id": j})
}

fn turn_started() -> Value {
    json!({"ev": "turn_started", "turn_baseline": 0, "trigger": "user", "user_text": null})
}

fn events(s: &crate::stats::Stats) -> Vec<String> {
    s.workers.runs().iter().map(|r| r.event.clone()).collect()
}

/// An attach's replay is the actor's last turn, kept until another begins:
/// SynapsCLI keeps it across an idle `/clear` or `/resume`. A completion in
/// it is this conversation's while that turn runs (after the replay's own
/// last clear or resume), or when this conversation's history has it;
/// else not booked, nor its worker's. Shady #167 R2-1.
#[test]
fn a_replay_of_the_last_conversations_turn_is_not_this_ones() {
    let old = priced(1, "spike", 2.);
    // Heard live in j1; `/clear` here while idle; re-attached before
    // another turn: the replay still has it.
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j1", vec![]));
    s.on_session(&external(&frame("e-old", &old)), &json!({}));
    assert_eq!(s.workers.sum().usage.cost, Some(2.));
    s.on_session(&decode_event(&cleared("j2")).unwrap(), &json!({}));
    assert!(s.workers.runs().is_empty());
    s.on_detached();
    s.on_attached(&replayed("j2", vec![], false, vec![turn_started(), wire("e-old", &old)]));
    assert_eq!((events(&s), s.workers.sum().usage.cost), (vec![], None), "the last conversation's");
    assert_eq!(s.workers.view(&s.subagents, true).runs, 0);
    // The replay done, a completion heard live is this one's.
    s.on_session(&external(&frame("e-live", &priced(5, "after", 0.5))), &json!({}));
    assert_eq!(events(&s), ["e-live"]);
    // Cleared while detached: the same.
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j1", vec![message(&frame("e-old", &old))]));
    s.on_detached();
    s.on_attached(&replayed("j2", vec![], false, vec![wire("e-old", &old)]));
    assert_eq!(events(&s), Vec::<String>::new(), "cleared while detached");
    // `/resume` here while idle, into a conversation whose `sa_1` its user
    // cancelled: the old `sa_1`'s completion is neither booked nor that
    // worker's run.
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j1", vec![]));
    s.on_session(&external(&frame("e-old", &old)), &json!({}));
    let resumed = json!({"ev": "resumed", "id": 0, "old_id": "j1", "new_id": "j0"});
    s.on_session(&decode_event(&resumed).unwrap(), &json!({}));
    s.on_detached();
    let mut theirs = started("t-r", "subagent_start", json!({"agent": "spike", "task": "r"}), 1, "spike").to_vec();
    theirs.push(message(&frame("e-r", &priced(2, "scout", 1.))));
    s.on_attached(&replayed("j0", theirs, false, vec![wire("e-old", &old)]));
    s.on_session(&rows(&[(1, "spike", "cancelled", 3.)]), &json!({}));
    assert_eq!((events(&s), s.workers.sum().usage.cost), (vec!["e-r".to_string()], Some(1.)), "resumed: its own");
    assert!(s.subagents.background().all(|b| b.event != Some("e-old")), "its sa_1 is not the old one's run");
    let v = s.workers.view(&s.subagents, true);
    let all: Vec<&Entry> = v.groups.iter().flat_map(|g| &g.entries).collect();
    assert_eq!(all.len(), 2, "{v:#?}");
    assert!(all.iter().any(|e| e.event.is_empty() && e.live == Liveness::Cancelled), "its cancelled sa_1 listed");

    // This conversation's own, idle: its history has the run, the replay
    // fills what its cut form lacks.
    let mut d = data(12, "tester", "failed", 3.5, None, Some(usage(1, 2, 3, 4, Some(0.5))));
    d["error"] = json!("e".repeat(1200));
    let cut = json!({"role": "user", "content": frame("e-12", &d).form()});
    let mut s = crate::stats::Stats::default();
    s.on_attached(&replayed("j1", vec![cut], false, vec![wire("e-12", &d)]));
    assert_eq!((events(&s), s.workers.sum().usage.cost), (vec!["e-12".to_string()], Some(0.5)), "its history's, filled");
    // The turn running: a completion its history has not taken yet.
    let new = priced(3, "fresh", 0.25);
    let mut s = crate::stats::Stats::default();
    s.on_attached(&replayed("j2", vec![], true, vec![turn_started(), wire("e-new", &new)]));
    assert_eq!((events(&s), s.workers.sum().usage.cost), (vec!["e-new".to_string()], Some(0.25)), "the running turn's");
    // A clear within the replay: what came before it is the last
    // conversation's; the history's runs stand.
    let mut s = crate::stats::Stats::default();
    let here = message(&frame("e-h", &priced(4, "here", 0.5)));
    s.on_attached(&replayed("j2", vec![here], true, vec![turn_started(), wire("e-old", &old), cleared("j2"), wire("e-new", &new)]));
    assert_eq!(events(&s), ["e-h", "e-new"], "after its clear only; the history's kept");
    assert_eq!(s.workers.sum().usage.cost, Some(0.75));
}

/// A worker the user cancelled, resumed; then a cold-started daemon's
/// unrelated worker under the cancelled one's handle. The resume chains to
/// the cancelled run (the call it resumed), at least its sum; the new
/// worker stands alone. Shady #167 R2-2.
#[test]
fn a_resume_keeps_its_run_before_across_a_reused_handle() {
    let handles = |g: &Group| g.entries.iter().map(|e| e.handle.clone()).collect::<Vec<_>>();
    let u = |c| Some(usage(1, 1, 1, 1, Some(c)));
    let mut list = crate::subagents::Subagents::default();
    let mut h = started("t1", "subagent_start", json!({"agent": "spike", "task": "a"}), 1, "spike").to_vec();
    list.reset(&h, false);
    list.on_session(&rows(&[(1, "spike", "cancelled", 4.)]));
    let mut more = started("t2", "subagent_resume", json!({"handle_id": "sa_1", "instructions": "go on"}), 2, "spike").to_vec();
    more.push(message(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5)))));
    list.append(&more);
    h.extend(more);
    let mut l = Ledger::default();
    l.history(&h);
    let v = l.view(&list, true);
    assert_eq!(v.groups.iter().map(&handles).collect::<Vec<_>>(), [vec!["sa_2", "sa_1"]], "{v:#?}");
    // The daemon cold-started; the same conversation re-attached; a new
    // `sa_1`, no resume of anything, done.
    let mut later = started("t-new", "subagent_start", json!({"agent": "spike", "task": "b"}), 1, "spike").to_vec();
    later.push(message(&frame("e-new", &priced(1, "spike", 2.))));
    h.extend(later);
    list.reattached();
    list.reset(&h, true);
    list.on_session(&rows(&[(1, "spike", "completed", 9.)]));
    let mut l = Ledger::default();
    l.history(&h);
    let v = l.view(&list, true);
    assert_eq!(v.groups.len(), 2, "{v:#?}");
    let chain = v.groups.iter().find(|g| g.entries.len() == 2).expect("the cancelled run, then its resume");
    assert_eq!(handles(chain), ["sa_2", "sa_1"]);
    let first = &chain.entries[1];
    assert_eq!((first.live, first.event.as_str(), first.usage), (Liveness::Cancelled, "", None), "{chain:#?}");
    assert_eq!(first.opens, None, "sa_1 is another worker now");
    assert_eq!(chain_text(&chain.sum), ChainText { cost: "≥$0.50".into(), tokens_at_least: true, missing: Some("1 not reported".into()) });
    let new = v.groups.iter().find(|g| g.entries.len() == 1).expect("the new sa_1");
    assert_eq!((new.entries[0].event.as_str(), new.sum.usage.cost, new.sum.unlinked), ("e-new", Some(2.), 0));
    assert_eq!(new.entries[0].opens.as_ref().and_then(|o| o.call.as_deref()), Some("t-new"));
}

/// A resume whose run before it cannot be found is no one's continuation:
/// its call names a call the list no longer has, or it has no call (its
/// handle's runs, before it or after, are no proof). Alone, its run before
/// unknown, its sum at least.
#[test]
fn a_resume_whose_run_before_is_unknown_stands_alone() {
    let u = |c| Some(usage(1, 1, 1, 1, Some(c)));
    let mut l = Ledger::default();
    l.live(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5))));
    l.live(&frame("e-new", &priced(1, "spike", 2.)));
    let two = Current {
        key: Some("t2".into()),
        resumes: Some("t-gone".into()),
        from: Some(1),
        event: Some("e-2".into()),
        ..cur(2, "spike", Liveness::Done)
    };
    for now in [vec![two], vec![]] {
        let g = groups(&l, &now);
        assert_eq!(g.len(), 2, "{g:#?}");
        let alone = g.iter().find(|g| g.entries[0].event == "e-2").expect("the resume");
        assert_eq!((alone.entries.len(), alone.sum.unlinked), (1, 1), "{g:#?}");
        assert_eq!(
            chain_text(&alone.sum),
            ChainText { cost: "≥$0.50".into(), tokens_at_least: true, missing: Some("predecessor unknown".into()) }
        );
        let new = g.iter().find(|g| g.entries[0].event == "e-new").unwrap();
        assert_eq!((new.entries.len(), new.sum.unlinked, chain_text(&new.sum).cost.as_str()), (1, 0, "$2.00"));
    }
    // Its handle's run heard before it, no call: not that one either.
    let mut l = Ledger::default();
    l.live(&frame("e-1", &priced(1, "spike", 1.)));
    l.live(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5))));
    let g = groups(&l, &[]);
    assert_eq!(g.len(), 2, "{g:#?}");
    assert_eq!((g[0].entries[0].event.as_str(), g[0].entries.len(), g[0].sum.unlinked), ("e-2", 1, 1), "{g:#?}");
    // The list's resume whose call came before any call of its handle (no
    // call it resumes): not the later call's run.
    let mut l = Ledger::default();
    l.live(&frame("e-new", &priced(1, "spike", 2.)));
    let new = Current { key: Some("t-new".into()), event: Some("e-new".into()), ..cur(1, "spike", Liveness::Done) };
    let resume = Current { key: Some("t2".into()), from: Some(1), ..cur(2, "spike", Liveness::Running) };
    let g = groups(&l, &[resume, new]);
    assert_eq!(g.len(), 2, "{g:#?}");
    assert_eq!(g[0].entries[0].handle, "sa_2");
    assert_eq!((g[0].sum.unlinked, g[0].sum.running), (1, 1));
}

/// The replay's last clear or resume is its fence, not its first; a
/// boundary it says is not the journal (the snapshot's is).
#[test]
fn a_replays_last_boundary_fences_it() {
    let (old, mid, new) = (priced(1, "a", 1.), priced(2, "b", 2.), priced(3, "c", 0.25));
    let resumed = json!({"ev": "resumed", "id": 0, "old_id": "j1b", "new_id": "j2"});
    let mut s = crate::stats::Stats::default();
    s.on_attached(&replayed(
        "j2",
        vec![],
        true,
        vec![turn_started(), wire("e-old", &old), cleared("j1b"), wire("e-mid", &mid), resumed, wire("e-new", &new)],
    ));
    assert_eq!(events(&s), ["e-new"]);
    // A compaction the replay says: the snapshot's journal stands, and a
    // re-attach of it keeps what was heard.
    let compacted = json!({"ev": "compaction_applied", "previous_session_id": "j1", "session_id": "j2", "msg_count": 3});
    let mut s = crate::stats::Stats::default();
    s.on_attached(&replayed("j3", vec![], false, vec![compacted]));
    s.on_session(&external(&frame("e-live", &new)), &json!({}));
    s.on_detached();
    s.on_attached(&snapshot("j3", vec![]));
    assert_eq!(events(&s), ["e-live"], "the same conversation: kept");
}

/// A resume's run before is never a guess: its call's not found, not its
/// handle's; its handle's run and its worker with no run both, or two
/// workers with no run: not known; a call's resume found no call holding
/// the handle: no call's worker. A past call's running word is not listed.
#[test]
fn a_resumes_run_before_is_never_a_guess() {
    let u = |c| Some(usage(1, 1, 1, 1, Some(c)));
    let unlinked = |g: &[Group], event: &str| {
        let g = g.iter().find(|g| g.entries.iter().any(|e| e.event == event)).expect(event);
        (g.entries.len(), g.sum.unlinked)
    };
    let mut l = Ledger::default();
    l.live(&frame("e-1", &priced(1, "spike", 1.)));
    l.live(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5))));
    let two = Current {
        key: Some("t2".into()),
        resumes: Some("t-gone".into()),
        from: Some(1),
        event: Some("e-2".into()),
        ..cur(2, "spike", Liveness::Done)
    };
    let g = groups(&l, &[two]);
    assert_eq!(unlinked(&g, "e-2"), (1, 1), "its call's run not found: not its handle's {g:#?}");
    // Its handle's run, and its worker with no run: which, no telling.
    let g = groups(&l, &[cur(1, "spike", Liveness::Cancelled)]);
    assert_eq!(unlinked(&g, "e-2"), (1, 1), "{g:#?}");
    // Two workers with no run under it.
    let mut l = Ledger::default();
    l.live(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5))));
    let a = Current { key: Some("t-a".into()), superseded: true, ..cur(1, "spike", Liveness::Cancelled) };
    let b = Current { key: Some("t-b".into()), ..cur(1, "spike", Liveness::Cancelled) };
    let g = groups(&l, &[a.clone(), b.clone()]);
    assert_eq!(unlinked(&g, "e-2"), (1, 1), "{g:#?}");
    let g = groups(&l, &[b]);
    assert_eq!(unlinked(&g, "e-2"), (1, 1), "one, no call to say so: no proof {g:#?}");
    // A call's resume that found no call holding the handle: a later
    // call's worker is not its run before.
    let resume = Current { key: Some("t2".into()), from: Some(1), ..cur(2, "spike", Liveness::Running) };
    let later = Current { key: Some("t-later".into()), ..cur(1, "spike", Liveness::Cancelled) };
    let g = groups(&Ledger::default(), &[resume, later]);
    assert_eq!(g.len(), 2, "{g:#?}");
    assert_eq!((g[0].entries[0].handle.as_str(), g[0].sum.unlinked), ("sa_2", 1));
    // A past call's: cancelled, listed (opening nothing); running, a word
    // no row will change: not listed.
    let g = groups(&Ledger::default(), &[a.clone(), Current { live: Liveness::Running, ..a }]);
    assert_eq!(g.len(), 1, "{g:#?}");
    assert_eq!((g[0].entries[0].live, g[0].entries[0].opens.as_ref()), (Liveness::Cancelled, None));
}

// ── round 4 (Shady #167 R3): a resume chains only through its call; the
// empty state and the scope line say what the history covers.

/// A compaction's summary, the first message of its successor's history.
fn summary() -> Value {
    json!({"role": "user", "content": "<context-summary>\nEarlier: the parser, its tests.\n</context-summary>"})
}

fn coverage(s: &crate::stats::Stats) -> Coverage {
    s.workers.view(&s.subagents, true).coverage
}

/// Shady #167 R3-1, as the session meets it: a resume whose calls a
/// compaction took (its completion alone in the history), then a
/// cold-started daemon's unrelated `sa_1`, started and cancelled. The
/// resume is not its continuation: two groups, the resume's run before
/// unknown; the spend its own, once.
#[test]
fn a_resume_without_its_call_is_no_later_workers_continuation() {
    let u = |c| Some(usage(1, 1, 1, 1, Some(c)));
    let h = vec![summary(), message(&frame("e-2", &data(2, "spike", "completed", 30., Some("sa_1"), u(0.5))))];
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j2", h.clone()));
    let v = s.workers.view(&s.subagents, true);
    assert_eq!(v.groups.iter().map(|g| (g.entries.len(), g.sum.unlinked)).collect::<Vec<_>>(), [(1, 1)], "{v:#?}");
    let later = started("t-new", "subagent_start", json!({"agent": "spike", "task": "b"}), 1, "spike").to_vec();
    s.on_history(&synaps_client::HistoryUpdate::Append { base_len: h.len(), messages: later });
    s.on_session(&rows(&[(1, "spike", "cancelled", 4.)]), &json!({}));
    let v = s.workers.view(&s.subagents, true);
    assert_eq!(v.groups.len(), 2, "{v:#?}");
    let resume = v.groups.iter().find(|g| g.entries.iter().any(|e| e.event == "e-2")).expect("the resume");
    assert_eq!((resume.entries.len(), resume.sum.unlinked), (1, 1), "not t-new's continuation {v:#?}");
    assert_eq!(chain_text(&resume.sum).missing.as_deref(), Some("predecessor unknown"));
    let new = v.groups.iter().find(|g| g.entries[0].live == Liveness::Cancelled).expect("the new sa_1");
    assert_eq!((new.entries.len(), new.sum.unlinked, new.entries[0].handle.as_str()), (1, 0, "sa_1"));
    assert_eq!(s.workers.sum().usage.cost, Some(0.5));
}

/// What the history covers (Shady #167 R3-2): the conversation from its
/// start (no compaction's summary heads it), or since a compaction; a
/// `/clear`'s new conversation is whole, a `/resume`'s unread until its
/// history comes. A replay's clear or compaction is not the snapshot's.
#[test]
fn the_history_says_how_much_of_the_conversation_it_covers() {
    let hello = json!({"role": "user", "content": "hello"});
    let mut s = crate::stats::Stats::default();
    assert_eq!(coverage(&s), Coverage::Unread, "nothing read");
    s.on_attached(&snapshot("j1", vec![hello.clone()]));
    assert_eq!(coverage(&s), Coverage::Whole);
    s.on_history(&synaps_client::HistoryUpdate::Append { base_len: 1, messages: vec![hello.clone()] });
    assert_eq!(coverage(&s), Coverage::Whole);
    // Compacted here: the history that follows is the summary's.
    let compacted = json!({"ev": "compaction_applied", "previous_session_id": "j1", "session_id": "j2", "msg_count": 2});
    s.on_session(&decode_event(&compacted).unwrap(), &compacted);
    s.on_history(&synaps_client::HistoryUpdate::Replace { messages: vec![summary(), hello.clone()] });
    assert_eq!(coverage(&s), Coverage::Compacted);
    // `/clear`: an empty conversation, whole (its history may not come:
    // the mirror's was already empty).
    s.on_session(&decode_event(&cleared("j3")).unwrap(), &cleared("j3"));
    assert_eq!(coverage(&s), Coverage::Whole);
    // `/resume`: unread until its history, whatever the last one was.
    let resumed = json!({"ev": "resumed", "id": 0, "old_id": "j3", "new_id": "j4"});
    s.on_session(&decode_event(&resumed).unwrap(), &resumed);
    assert_eq!(coverage(&s), Coverage::Unread);
    s.on_history(&synaps_client::HistoryUpdate::Replace { messages: vec![summary()] });
    assert_eq!(coverage(&s), Coverage::Compacted);
    s.on_history(&synaps_client::HistoryUpdate::Replace { messages: vec![hello.clone()] });
    assert_eq!(coverage(&s), Coverage::Whole, "a rewind past it, or a resync: what it says now");
    // An attach: the snapshot's history says; its replay's clear does not.
    s.on_detached();
    s.on_attached(&replayed("j5", vec![summary()], false, vec![cleared("j9")]));
    assert_eq!(coverage(&s), Coverage::Compacted);
    s.on_detached();
    s.on_attached(&replayed("j5", vec![hello.clone()], true, vec![turn_started(), cleared("j6")]));
    assert_eq!(coverage(&s), Coverage::Whole);
}

/// Shady #167 R3-2's repro: a run heard in j1; compacted to j2 while
/// detached, its completion gone from the history; re-attached idle, the
/// old completion in the replay. No run is left, and the section says
/// none since the compaction, never none in the conversation; a fresh
/// attach to the same snapshot alike. A whole history with none says so.
#[test]
fn no_runs_after_a_missed_compaction_say_what_the_history_covers() {
    let d = priced(1, "scout", 2.);
    let mut s = crate::stats::Stats::default();
    s.on_attached(&snapshot("j1", vec![message(&frame("e-1", &d))]));
    assert_eq!((s.workers.sum().usage.cost, coverage(&s)), (Some(2.), Coverage::Whole));
    s.on_detached();
    s.on_attached(&replayed("j2", vec![summary()], false, vec![wire("e-1", &d)]));
    let v = s.workers.view(&s.subagents, true);
    assert_eq!((v.runs, v.coverage), (0, Coverage::Compacted), "{v:#?}");
    assert_eq!(Coverage::Compacted.words().1, "No background workers since the last compaction");
    let mut fresh = crate::stats::Stats::default();
    fresh.on_attached(&replayed("j2", vec![summary()], false, vec![wire("e-1", &d)]));
    assert_eq!((fresh.workers.view(&fresh.subagents, true).runs, coverage(&fresh)), (0, Coverage::Compacted));
    // Only a whole history is proof that none ran.
    assert_eq!(Coverage::Whole.words().1, "No background workers in this conversation");
    for c in [Coverage::Compacted, Coverage::Unread] {
        assert!(!c.words().1.contains("in this conversation"), "{c:?}");
        assert_ne!(c.words().0, Coverage::Whole.words().0, "{c:?}: its caveat");
    }
}
