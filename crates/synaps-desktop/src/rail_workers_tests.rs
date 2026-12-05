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
    let n = d["subagent_id"].as_u64().unwrap();
    let v = json!({"ev": "external", "event": {
        "id": id, "timestamp": "2026-12-05T10:00:00Z",
        "source": {"source_type": "subagent", "name": d["agent_name"], "callback": null},
        "channel": null, "sender": null,
        "content": {"text": format!("Subagent '{}' (sa_{n}) finished with status '{}' after {:.1}s. Call subagent_collect with handle_id \"sa_{n}\" to retrieve the full result. Preview: done",
            d["agent_name"].as_str().unwrap(), d["status"].as_str().unwrap(), d["duration_secs"].as_f64().unwrap()),
            "content_type": "subagent_completion", "severity": "High", "data": d, "disclosure": null},
        "expects_response": false, "reply_to": null}});
    match decode_event(&v).unwrap() {
        SessionEvent::External { event } => *event,
        other => panic!("{other:?}"),
    }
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
/// A link goes to the latest earlier run of that handle.
#[test]
fn a_resumed_workers_runs_chain_with_their_sum() {
    let u = |c| Some(usage(10, 20, 300, 40, Some(c)));
    let runs = [
        frame("e-1", &data(1, "spike", "timed_out", 5400., None, u(5.0))),
        frame("e-2", &data(2, "shady", "completed", 300., None, u(0.5))),
        frame("e-3", &data(3, "spike", "completed", 100., Some("sa_1"), u(1.0))),
        frame("e-4", &data(4, "spike", "completed", 50., Some("sa_3"), Some(usage(1, 2, 3, 4, None)))),
    ];
    let mut l = Ledger::default();
    l.history(&runs.iter().map(message).collect::<Vec<_>>());
    let g = groups(&l, &[]);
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

    // sa_1 reused by a cold-started daemon, after the first chain: a resume
    // of sa_1 now continues the newer sa_1.
    let mut l = Ledger::default();
    let more = [
        frame("e-5", &data(1, "other", "completed", 9., None, u(0.25))),
        frame("e-6", &data(6, "other", "completed", 9., Some("sa_1"), u(0.25))),
    ];
    l.history(&runs.iter().chain(&more).map(message).collect::<Vec<_>>());
    let g = groups(&l, &[]);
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

/// A running worker is listed first, under its chain when it continues
/// one; a live completion of its handle stands for it at once (its rows
/// still say running for a moment). A run of that handle from the history
/// (a reused id) does not.
#[test]
fn running_workers_list_first_and_chain() {
    let mut l = Ledger::default();
    l.history(&[message(&frame("e-1", &priced(1, "spike", 1.))), message(&frame("e-2", &priced(2, "shady", 2.)))]);
    let now = [
        Current { id: 3, name: "spike".into(), live: Liveness::Running, secs: Some(12.), from: Some(1), call: None },
        Current { id: 2, name: "fresh".into(), live: Liveness::Running, secs: Some(4.), from: None, call: None },
    ];
    let g = groups(&l, &now);
    let heads: Vec<_> = g.iter().map(|g| (g.entries[0].handle.as_str(), g.entries[0].live)).collect();
    assert_eq!(heads, [("sa_3", Liveness::Running), ("sa_2", Liveness::Running), ("sa_2", Liveness::Done)], "{g:#?}");
    assert_eq!(g[0].entries.len(), 2, "sa_3 continues sa_1");
    assert_eq!(g[0].sum.running, 1);
    assert_eq!(g[0].entries[0].usage, None, "a running worker's usage comes with its end");
    // sa_2's completion heard live: the running row is that run now.
    l.live(&frame("e-2b", &priced(2, "fresh", 0.5)));
    let g = groups(&l, &now);
    assert_eq!(g.iter().filter(|g| g.entries.iter().any(|e| e.live == Liveness::Running && e.id == 2)).count(), 0, "{g:#?}");
    assert_eq!(g.iter().map(|g| g.entries.len()).sum::<usize>(), 4);
    // Cancelled by the user (no completion comes): listed, usage not
    // reported; ended with a completion in the ledger: not twice; ended with
    // none heard (compacted away, still on its way): not as if it said
    // nothing.
    let ended = [
        Current { id: 9, name: "gone".into(), live: Liveness::Cancelled, secs: Some(3.), from: None, call: None },
        Current { id: 1, name: "spike".into(), live: Liveness::Done, secs: Some(60.), from: None, call: None },
        Current { id: 7, name: "lost".into(), live: Liveness::TimedOut, secs: Some(60.), from: None, call: None },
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
    let reload = [Current { id: 4, name: "carried".into(), live: Liveness::Cancelled, secs: Some(9.), from: None, call: None }];
    let g = groups(&l, &reload);
    assert_eq!(g.iter().flat_map(|g| &g.entries).filter(|e| e.id == 4).count(), 1, "{g:#?}");
}

#[test]
fn a_cleared_conversation_starts_over() {
    let mut l = Ledger::default();
    l.live(&frame("e-1", &priced(1, "a", 1.)));
    let rev = l.rev();
    l.clear([9]);
    assert!(l.runs().is_empty());
    assert_ne!(l.rev(), rev, "a change");
    // Heard again after (a replace's history): one again.
    l.history(&[message(&frame("e-1", &priced(1, "a", 1.)))]);
    assert_eq!(l.sum().runs, 1);
    // A worker the last conversation cancelled is its, not this one's; one
    // running on is listed.
    let now = [
        Current { id: 9, name: "old".into(), live: Liveness::Cancelled, secs: None, from: None, call: None },
        Current { id: 10, name: "new".into(), live: Liveness::Cancelled, secs: None, from: None, call: None },
    ];
    let ids: Vec<u64> = groups(&l, &now).iter().flat_map(|g| &g.entries).map(|e| e.id).collect();
    assert_eq!(ids, [10, 1]);
    let on = [Current { id: 9, name: "old".into(), live: Liveness::Running, secs: None, from: None, call: None }];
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
