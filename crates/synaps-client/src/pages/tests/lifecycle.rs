//! §7.2's cases W19 to W23: connections and stores (rule 11), the acts'
//! answers (rule 10), and rows with no incarnation (rule 4).

use serde_json::json;

use super::model::{Model, Refuse};
use super::{Bench, ids, refs};
use crate::pages::reader::{Act, ActAnswer, Fate, Listing};

fn until(b: &mut Bench, method: &str) {
    for _ in 0..1000 {
        assert!(b.step(), "no reply of {method} came");
        if b.delivered.last().is_some_and(|(_, m)| m == method) {
            return;
        }
    }
    panic!("no reply of {method}");
}

/// W19: the connection drops in the middle of an index walk and is made
/// again to the same owner. Then the old connection's next walk reply, and
/// an old `wait`'s reply, are handed to the client: both are dropped
/// unread. The new connection's first reply makes the position, and the
/// held rows drew as last good throughout.
#[test]
fn w19_an_ended_connections_replies_are_dropped_unread() {
    let ids = ids(6);
    let mut b = Bench::settled(&refs(&ids));
    b.m.per_reply = 2;
    let held = b.r.index().to_vec();
    b.m.edit("p005");
    until(&mut b, "pages.wait");
    until(&mut b, "pages.index");
    let old = b.drop_conn();
    b.m.edit("p001");
    b.m.take(old, 9_999, "pages.wait", json!({ "since": { "boot": "b-1", "seq": 0 }, "timeout_ms": 0 }));
    // The new connection, its walk's first request sent, nothing answered.
    b.now += 1_000;
    b.r.tick(b.now);
    b.flush();
    let new = b.conn();
    assert!(new > old);
    let (pos, state) = (b.r.position().map(|(_, s)| s), b.r.index_state());
    assert_eq!((pos, state), (None, Listing::Stale));
    assert!(b.deliver(old) && b.deliver(old), "the old connection had two replies to give");
    assert_eq!(b.r.counts().dropped, 2);
    assert_eq!((b.r.position().map(|(_, s)| s), b.r.index_state()), (pos, state), "an old reply was read");
    assert_eq!(b.r.index(), held.as_slice(), "the held rows moved");
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!((b.row("p001")["rev"].clone(), b.row("p005")["rev"].clone()), (json!(2), json!(2)));
    let first = b.m.log.iter().position(|(c, m, _)| *c == new && m == "pages.index").unwrap();
    assert!(b.m.log[first].2.get("after").is_none(), "the new connection didn't walk from the start");
}

/// W20: the next connection's `info` names another store. The held index,
/// the deleted rows and every act on them are let go before the first
/// walk: no row of the old store shows or can be acted on, and the lists
/// are the new store's from their first walk. Nothing is settled (so
/// nothing swept) under either until the new store's lists settle.
#[test]
fn w20_another_store_lets_go_of_everything_before_the_first_walk() {
    let mut m = Model::new();
    m.make("a");
    m.make("b");
    m.delete("b");
    let a = m.inc("a");
    let gone = m.gone[0].inc.clone();
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.r.want(&a);
    b.run();
    assert!(b.r.both_settled() && b.r.published(&a).is_some());
    assert_eq!(b.r.offers(&a), [Act::Trash]);
    assert_eq!(b.r.offers(&gone), [Act::Restore, Act::Purge]);
    b.drop_conn();
    let other = "st-00000000000000000000000000000002".to_string();
    b.m.store = other.clone();
    b.m.restart("b-9");
    b.m.pages.clear();
    b.m.gone.clear();
    b.m.make("z");
    b.m.per_reply = 1;
    b.r.tick(b.now + 1_000);
    b.now += 1_000;
    b.flush();
    assert_eq!(b.r.store(), Some(other.as_str()));
    assert!(b.r.index().is_empty() && b.r.gone().is_empty(), "the old store's rows outlived its connection");
    assert!(b.r.offers(&a).is_empty() && b.r.offers(&gone).is_empty());
    assert!(b.r.act(Act::Trash, &a).is_err() && b.r.act(Act::Purge, &gone).is_err());
    assert_eq!(b.r.published(&a), None, "the old store's page outlived it");
    assert_eq!(b.r.fate(&a), Fate::Unknown);
    assert!(!b.r.both_settled());
    b.run();
    assert_eq!(b.ids(), ["z"]);
    assert!(b.r.both_settled());
    assert_eq!(b.m.count("pages.get"), 1, "the old store's page was asked of the new");
}

/// W21: the connection drops between two replies of a deleted-rows walk.
/// The gathered rows are dropped; the held list is as it was, and stale;
/// nothing is settled. On the next connection the index is walked first,
/// and then the deleted rows from their start.
#[test]
fn w21_a_drop_during_a_walk_of_the_deleted_rows() {
    let mut m = Model::new();
    for id in ["a", "b", "c", "d", "e", "f"] {
        m.make(id);
    }
    for id in ["a", "b", "c", "d"] {
        m.clock += 1000;
        m.delete(id);
    }
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.run();
    let held = b.r.gone().to_vec();
    b.m.per_reply = 2;
    b.m.clock += 1000;
    b.m.delete("e");
    until(&mut b, "pages.wait");
    until(&mut b, "pages.gone");
    b.drop_conn();
    assert_eq!(b.r.gone(), held.as_slice(), "the gathered rows were kept");
    assert_eq!(b.r.gone_state(), Listing::Stale);
    assert!(!b.r.both_settled());
    b.advance(1_000);
    let new = b.conn();
    let sent: Vec<(&str, bool)> =
        b.m.log.iter().filter(|(c, _, _)| *c == new).map(|(_, m, p)| (m.as_str(), p.get("after").is_some())).collect();
    let first_gone = sent.iter().position(|(m, _)| *m == "pages.gone").unwrap();
    assert_eq!(sent[0], ("pages.index", false), "{sent:?}");
    assert!(!sent[first_gone].1, "the deleted rows weren't walked from their start: {sent:?}");
    assert!(sent[..first_gone].iter().any(|(m, _)| *m == "pages.wait"), "the deleted rows were walked before the index settled");
    assert!(b.r.both_settled());
    assert_eq!(b.r.gone().len(), 5);
}

/// Both lists settled, record `r` held.
fn w22() -> (Bench, String) {
    let mut m = Model::new();
    m.make("a");
    m.make("r");
    m.delete("r");
    let r = m.gone[0].inc.clone();
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.run();
    assert!(b.r.both_settled());
    b.m.purge_stuck = true;
    (b, r)
}

fn answered(b: &mut Bench, act: Act, inc: &str) -> ActAnswer {
    let n = b.r.act(act, inc).unwrap();
    until(b, act.method());
    let got = b.r.answers();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, n);
    got[0].1.clone()
}

/// W22: `pages.purge` answers `unavailable` with `committed: true`, and the
/// feed names that `inc` with `gone: true`: not removed, and not nothing
/// changed. The deleted rows are stale by the entry, and don't hold the row
/// once walked again; nothing is sent again by itself. Then, each apart:
/// the purge sent again with the fault still there (the same answer, and
/// no entry); a restore answered `unavailable` with no `committed` (not
/// done: nothing stale, neither `not_found` nor restored); the purge sent
/// again with the fault gone (`{removed:true}`, and the feed names the
/// `inc` once more).
#[test]
fn w22_a_purge_committed_and_not_finished() {
    let (mut b, r) = w22();
    let gw = b.r.counts().gone_walks;
    assert!(matches!(answered(&mut b, Act::Purge, &r), ActAnswer::NotFinished(m) if m.contains("isn't finished")));
    b.run();
    assert_eq!((b.r.counts().gone_walks, b.r.gone_state()), (gw + 1, Listing::Settled));
    assert!(!b.gone_incs().contains(&r), "a row being removed is listed");
    assert_eq!(b.sent("pages.purge"), 1, "sent again by itself");

    let (mut b, r) = w22();
    answered(&mut b, Act::Purge, &r);
    let seq = b.m.seq;
    assert!(matches!(answered(&mut b, Act::Purge, &r), ActAnswer::NotFinished(_)));
    assert_eq!(b.m.seq, seq, "the repeat counted an entry");

    let (mut b, r) = w22();
    answered(&mut b, Act::Purge, &r);
    b.m.refuse.entry(r.clone()).or_default().push_back(Refuse {
        code: "unavailable",
        message: "the store couldn't be checked before the write".into(),
        committed: false,
        in_ms: None,
    });
    let gw = b.r.counts().gone_walks;
    assert!(matches!(answered(&mut b, Act::Restore, &r), ActAnswer::NotDone(m) if m.contains("couldn't be checked")));
    b.run();
    assert_eq!(b.r.counts().gone_walks, gw + 1, "the restore's answer made a list stale");
    assert!(!b.ids().contains(&"r".to_string()), "restored");

    let (mut b, r) = w22();
    answered(&mut b, Act::Purge, &r);
    b.m.purge_stuck = false;
    let seq = b.m.seq;
    assert_eq!(answered(&mut b, Act::Purge, &r), ActAnswer::Removed);
    assert_eq!(b.m.seq, seq + 1, "the finish wasn't named");
    b.run();
    assert!(b.r.both_settled() && b.r.gone().is_empty());
}

/// W23: two rows with `inc: null`; then a third that sorts before both, and
/// one replaced by a page with an `inc`. Apart from that, two rows that
/// name one `inc`. Each null row is listed under its id and matched to no
/// tab, setting, approval or act; the page that took an id inherits nothing
/// held for it; each change is one more walk, every row there after it. The
/// two rows of one `inc` are matched to nothing.
#[test]
fn w23_rows_without_an_incarnation_and_two_rows_of_one() {
    let mut m = Model::new();
    m.make("a");
    m.unsupported("u1");
    m.unsupported("u2");
    let mut b = Bench::new(m);
    b.run();
    assert_eq!(b.ids(), ["a", "u1", "u2"]);
    let nulls = |b: &Bench| b.r.index().iter().filter(|r| r.inc.is_none()).cloned().collect::<Vec<_>>();
    for row in nulls(&b) {
        assert!(b.r.acts_for(&row).is_empty(), "{}", row.id);
    }
    assert_eq!(b.r.acts_for(&b.r.index()[0]), [Act::Trash]);
    let walks = b.r.counts().index_walks;
    b.m.unsupported("u0");
    b.run();
    assert_eq!((b.ids(), b.r.counts().index_walks), (vec!["a".to_string(), "u0".into(), "u1".into(), "u2".into()], walks + 1));
    b.m.drop_folder("u1");
    let u1 = b.m.make("u1");
    b.run();
    assert_eq!(b.r.counts().index_walks, walks + 2);
    assert_eq!(b.row("u1")["inc"], json!(u1));
    assert_eq!(nulls(&b).len(), 2);
    assert!(b.r.published(&u1).is_none() && !b.r.held(&u1), "the page that took the id inherited");
    assert_eq!(b.r.offers(&u1), [Act::Trash]);

    let mut m = Model::new();
    m.make("a");
    m.twin("t", "a");
    let a = m.inc("a");
    let mut b = Bench::new(m);
    b.run();
    assert_eq!(b.ids(), ["a", "t"]);
    assert_eq!(b.r.row(&a), None);
    assert!(b.r.offers(&a).is_empty() && b.r.act(Act::Trash, &a).is_err());
    assert!(b.r.index().iter().all(|r| b.r.acts_for(r).is_empty()));
}

/// When the reader's next timer fires (what the drive sleeps to): the
/// lane's back-off while there is no connection; none while a connect is
/// under way, nor once a timer is due; the budget's wait while a walk is
/// owed; and none once that walk is let go, or while nothing is owed.
#[test]
fn due_is_when_an_owed_timer_fires() {
    use crate::pages::info::Info;
    use crate::pages::reader::Out;
    let mut m = Model::new();
    m.refuse_connect = Some("down".into());
    let mut b = Bench::new(m);
    b.flush();
    assert!(b.r.conn().is_none());
    assert_eq!(b.r.due(), Some(1000), "the lane's back-off");
    b.now = 999;
    b.r.tick(999);
    assert!(b.r.next_out().is_none(), "tried again before its back-off");
    assert_eq!(b.r.due(), Some(1000));
    b.now = 1000;
    b.r.tick(1000);
    assert_eq!(b.r.due(), None, "a timer due now is no timer later");
    b.m.refuse_connect = None;
    let Some(Out::Connect(c)) = b.r.next_out() else { panic!("no connect at its back-off") };
    assert_eq!(b.r.due(), None, "a connect under way");
    let info = Info::check(&b.m.connect(c).unwrap(), &b.daemon).unwrap();
    b.open.insert(c);
    b.r.opened(c, info);
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.r.due(), None, "nothing owed");
    assert_eq!(b.r.counts().connects, 2, "{:?}", b.r.counts());

    // A walk of the deleted rows over its budget (17 replies of one row):
    // dropped, and owed again after its wait.
    let ids: Vec<String> = (0..17).map(|i| format!("d{i:02}")).collect();
    let mut m = Model::new();
    m.make("a");
    for id in &ids {
        m.make(id);
        m.clock += 1000;
        m.delete(id);
    }
    let mut b = Bench::new(m);
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    b.m.per_reply = 1;
    b.r.need_gone(true);
    b.run();
    assert_eq!((b.r.counts().overruns, b.r.gone_state()), (1, Listing::Stale), "{:?}", b.r.faults());
    assert_eq!(b.r.due(), Some(b.now + 1000), "the budget's wait, a walk owed");
    // Over it again in a row: the wait doubles.
    b.advance(1000);
    assert_eq!(b.r.counts().overruns, 2);
    assert_eq!(b.r.due(), Some(b.now + 2000), "the budget's wait, twice in a row");
    b.r.need_gone(false);
    assert_eq!(b.r.due(), None, "a walk let go owes no wait");
}

/// A connection's requests carry ids 1, 2, 3, … in the order sent, each
/// once; a new connection's start at 1 again.
#[test]
fn a_connections_requests_are_numbered_in_order() {
    use crate::pages::reader::Out;
    let mut m = Model::new();
    m.make("a");
    let mut b = Bench::new(m);
    let mut ids: Vec<(u64, u64)> = Vec::new();
    for round in 0..2 {
        for _ in 0..200 {
            let Some(out) = b.r.next_out() else {
                let Some((c, _)) = b.r.conn() else { break };
                if !b.deliver(c) {
                    break;
                }
                continue;
            };
            match out {
                Out::Connect(c) => {
                    let info = crate::pages::info::Info::check(&b.m.connect(c).unwrap(), &b.daemon).unwrap();
                    b.open.insert(c);
                    b.r.opened(c, info);
                }
                Out::Send { conn, id, method, params } => {
                    ids.push((conn, id));
                    b.m.take(conn, id, method, params);
                }
                Out::Close(c) => {
                    b.open.remove(&c);
                    b.m.close(c);
                }
            }
        }
        assert_eq!(b.r.index_state(), Listing::Settled, "round {round}");
        if round == 0 {
            let c = b.conn();
            b.m.close(c);
            b.r.closed(c, "gone".into());
            // The lane's back-off; the loop above does the rest.
            b.now += 1_000;
            b.r.tick(b.now);
        }
    }
    let conns: std::collections::BTreeSet<u64> = ids.iter().map(|(c, _)| *c).collect();
    assert_eq!(conns.len(), 2, "{ids:?}");
    for c in conns {
        let of: Vec<u64> = ids.iter().filter(|(k, _)| *k == c).map(|(_, i)| *i).collect();
        assert!(of.len() >= 3, "{of:?}");
        assert_eq!(of, (1..=of.len() as u64).collect::<Vec<_>>(), "connection {c}");
    }
}

/// A walk dropped while its request is out (a parked wait answered first
/// with `reset`, rule 2's order, rule 7's start): its reply, when it
/// comes, is no answer of the walk that follows, and is dropped unread.
/// The deleted rows aren't taken while the index walks (rule 6).
#[test]
fn a_dropped_walks_reply_is_no_answer_of_the_next() {
    let mut m = Model::new();
    for id in ["a", "d"] {
        m.make(id);
    }
    m.clock += 1000;
    let d = m.delete("d");
    let mut b = Bench::new(m);
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    b.m.resets = true;
    b.r.need_gone(true);
    b.flush();
    assert_eq!(b.m.sent(b.conn()).last().copied(), Some("pages.gone"));
    let c = b.conn();
    assert!(b.deliver(c));
    assert_eq!(b.delivered.last().map(|(_, m)| m.as_str()), Some("pages.wait"));
    b.m.resets = false;
    b.flush();
    assert_eq!(b.m.sent(c).last().copied(), Some("pages.index"), "the index walked again");
    let dropped = b.r.counts().dropped;
    assert!(b.deliver(c));
    assert_eq!(b.delivered.last().map(|(_, m)| m.as_str()), Some("pages.gone"));
    assert_eq!(b.r.counts().dropped, dropped + 1, "the dropped walk's reply was read");
    assert_eq!((b.r.gone_state(), b.r.gone().len()), (Listing::Stale, 0), "the deleted rows taken while the index walks");
    b.run();
    assert!(b.r.both_settled(), "{:?}", b.r.faults());
    assert_eq!(b.r.gone().iter().map(|g| g.inc.clone()).collect::<Vec<_>>(), [d]);
    assert_eq!(b.r.index().len(), 1);
}

/// The lane's back-off doubles while connects fail in a row, and while
/// connections are lost in a row before the index settles: 1 s, then 2 s.
#[test]
fn the_lanes_back_off_grows_while_it_fails_in_a_row() {
    use crate::pages::reader::Out;
    // Two connects refused in a row.
    let mut m = Model::new();
    m.refuse_connect = Some("down".into());
    let mut b = Bench::new(m);
    b.flush();
    assert_eq!(b.r.due(), Some(1000));
    b.now = 1000;
    b.r.tick(1000);
    b.flush();
    assert_eq!((b.m.connects, b.r.due()), (2, Some(3000)), "refused twice: 2 s");
    // Two connections lost in a row before the index settled.
    let mut m = Model::new();
    m.make("a");
    let mut b = Bench::new(m);
    for (at, then) in [(0, 1000), (1000, 3000)] {
        b.now = at;
        b.r.tick(at);
        let Some(Out::Connect(c)) = b.r.next_out() else { panic!("no connect at {at}") };
        let info = crate::pages::info::Info::check(&b.m.connect(c).unwrap(), &b.daemon).unwrap();
        b.r.opened(c, info);
        b.m.close(c);
        b.r.closed(c, "dropped".into());
        assert_eq!(b.r.due(), Some(then), "lost at {at}");
        while b.r.next_out().is_some() {}
    }
}

/// An act whose connection ends before its answer is answered `Lost`, and
/// never sent again by itself (rule 10).
#[test]
fn an_act_whose_connection_ends_is_lost_and_not_sent_again() {
    let mut m = Model::new();
    let inc = m.make("a");
    let mut b = Bench::new(m);
    b.run();
    let n = b.r.act(Act::Trash, &inc).unwrap();
    b.flush();
    let c = b.conn();
    assert_eq!(b.m.sent(c).last().copied(), Some("pages.trash"));
    b.m.close(c);
    b.open.remove(&c);
    b.r.closed(c, "dropped".into());
    let got = b.r.answers();
    assert!(matches!(got.as_slice(), [(k, ActAnswer::Lost)] if *k == n), "{got:?}");
    b.advance(1_000);
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.m.count("pages.trash"), 1, "sent again by itself");
    assert!(b.r.answers().is_empty());
}

/// The faults the lane made are kept, the last 32, oldest first.
#[test]
fn the_lanes_faults_are_kept_the_last_32() {
    let mut m = Model::new();
    m.make("a");
    for k in 0..40 {
        m.tamper_index.push_back(Box::new(move |v: &mut serde_json::Value| v["next"] = json!(format!("z{k:02}"))));
    }
    let mut b = Bench::new(m);
    b.run_for(1_500_000);
    assert_eq!(b.r.counts().faults, 40);
    assert_eq!(b.r.index_state(), Listing::Settled);
    let f = b.r.faults();
    assert_eq!(f.len(), 32);
    assert!(f[0].contains("next z08 "), "{}", f[0]);
    assert!(f[31].contains("next z39 "), "{}", f[31]);
}

/// A reply's line is held to `info`'s limit to the byte by the reader too
/// (its length, newline in it): the limit taken, one byte over the lane's
/// fault.
#[test]
fn the_reader_holds_a_reply_to_the_limit_to_the_byte() {
    use crate::pages::reader::LaneError;
    let mut m = Model::new();
    m.make("a");
    let mut b = Bench::new(m);
    b.run();
    let max = b.m.limit;
    for (over, faults) in [(0, 0), (1, 1)] {
        let c = b.conn();
        b.m.time_out(c);
        let line = b.m.answer(c).expect("the parked wait");
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        let answer = match v.get("error") {
            Some(e) => Err(LaneError::of(e)),
            None => Ok(v["result"].clone()),
        };
        b.r.reply(c, v["id"].as_u64().unwrap(), max + 1 + over, answer);
        assert_eq!(b.r.counts().faults, faults, "{} bytes over: {:?}", over, b.r.faults());
        b.flush();
    }
    assert!(b.r.faults()[0].contains(&format!("over the {max} info allows")), "{:?}", b.r.faults());
}

/// Each act's answer, typed (rule 10): a trash done is done, not removed;
/// `overloaded` is "later" only when it says when, else a failure.
#[test]
fn an_acts_answer_is_typed_by_what_it_says() {
    let mut m = Model::new();
    let a = m.make("a");
    m.make("b");
    let mut b = Bench::new(m);
    b.run();
    let r = |code: &'static str, in_ms: Option<u64>| Refuse { code, message: "busy".into(), committed: false, in_ms };
    b.m.refuse.entry(a.clone()).or_default().push_back(r("overloaded", Some(250)));
    assert!(matches!(answered(&mut b, Act::Trash, &a), ActAnswer::Later { in_ms: 250, .. }));
    b.m.refuse.entry(a.clone()).or_default().push_back(r("overloaded", None));
    let got = answered(&mut b, Act::Trash, &a);
    assert!(matches!(&got, ActAnswer::Failed { code, .. } if code == "overloaded"), "{got:?}");
    let got = answered(&mut b, Act::Trash, &a);
    assert!(matches!(got, ActAnswer::Done(_)), "{got:?}");
}

/// A trash answered `not_found` while the deleted rows walk makes the
/// index stale, not the deleted rows' walk again (each list's own).
#[test]
fn not_found_makes_its_own_list_stale_whichever_walks() {
    let mut m = Model::new();
    let a = m.make("a");
    for id in ["d1", "d2", "d3"] {
        m.make(id);
        m.clock += 1000;
        m.delete(id);
    }
    let mut b = Bench::new(m);
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    b.m.per_reply = 1;
    b.r.need_gone(true);
    until(&mut b, "pages.gone");
    let n = b.r.act(Act::Trash, &a).unwrap();
    b.m.refuse.entry(a.clone()).or_default().push_back(Refuse {
        code: "not_found",
        message: "no live page".into(),
        committed: false,
        in_ms: None,
    });
    until(&mut b, "pages.trash");
    let got = b.r.answers();
    assert!(matches!(got.as_slice(), [(k, ActAnswer::NotFound(_))] if *k == n), "{got:?}");
    assert_eq!(b.r.gone_state(), Listing::Stale, "the deleted rows' walk is under way");
    assert_eq!(b.r.index_state(), Listing::Stale, "the index wasn't made stale");
    let gw = b.r.counts().gone_walks;
    b.run();
    assert!(b.r.both_settled(), "{:?}", b.r.faults());
    assert_eq!(b.r.counts().gone_walks, gw, "the deleted rows walked again");
}

/// A parked wait that answers nothing while the index walks (rule 2's
/// order) doesn't settle the index: the walk does, and its own wait.
#[test]
fn an_empty_wait_during_a_walk_settles_nothing() {
    let mut m = Model::new();
    let a = m.make("a");
    m.make("b");
    let mut b = Bench::new(m);
    b.run();
    // The index made stale by an act's `not_found`, its parked wait out.
    b.m.refuse.entry(a.clone()).or_default().push_back(Refuse {
        code: "not_found",
        message: "no live page".into(),
        committed: false,
        in_ms: None,
    });
    b.r.act(Act::Trash, &a).unwrap();
    b.flush();
    let c = b.conn();
    let last = |b: &Bench| b.delivered.last().unwrap().1.clone();
    // The parked wait (empty), then the act: the index stale, its walk
    // begun behind a new parked wait.
    b.m.time_out(c);
    assert!(b.deliver(c));
    assert_eq!(last(&b), "pages.wait");
    b.flush();
    assert!(b.deliver(c));
    assert_eq!(last(&b), "pages.trash");
    b.flush();
    assert_eq!(b.r.index_state(), Listing::Stale);
    assert_eq!(b.m.sent(c).last().copied(), Some("pages.index"), "no walk begun");
    // That wait answers first, empty, while the index walks.
    b.m.time_out(c);
    assert!(b.deliver(c));
    assert_eq!(last(&b), "pages.wait");
    assert_eq!(b.r.index_state(), Listing::Stale, "settled by a wait while the index walks");
    assert!(!b.r.both_settled());
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
}

/// Trash is offered on a held row that is live or damaged, by its own
/// `inc`, while there is a connection: never on an unsupported row (its
/// `inc` named or not), a row the index doesn't hold as it is, or with no
/// connection (rule 10).
#[test]
fn trash_is_offered_on_a_live_or_damaged_row_of_the_lane_now() {
    let mut m = Model::new();
    m.make("a");
    let dmg = m.make("d");
    m.unsupported("u");
    m.pages.get_mut("d").unwrap().state = "damaged";
    m.pages.get_mut("u").unwrap().inc = Some("pg-0000000000000000000000ff".into());
    let mut b = Bench::new(m);
    b.run();
    let row = |b: &Bench, id: &str| b.r.index().iter().find(|r| r.id == id).cloned().unwrap();
    assert_eq!(b.r.acts_for(&row(&b, "a")), [Act::Trash]);
    assert_eq!(b.r.acts_for(&row(&b, "d")), [Act::Trash]);
    assert_eq!(b.r.offers(&dmg), [Act::Trash]);
    let u = row(&b, "u");
    assert_eq!((u.state.as_str(), u.inc.is_some()), ("unsupported", true));
    assert!(b.r.acts_for(&u).is_empty(), "trash offered on an unsupported row");
    let mut other = row(&b, "a");
    other.id = "z".into();
    assert!(b.r.acts_for(&other).is_empty(), "trash offered on a row the index doesn't hold");
    let c = b.conn();
    b.m.close(c);
    b.r.closed(c, "dropped".into());
    assert!(b.r.acts_for(&row(&b, "a")).is_empty(), "trash offered with no connection");
}

/// The deleted rows let go (rule 6): what was held is dropped and stale,
/// and a walk of them under way is dropped; an index walk under way isn't.
#[test]
fn the_deleted_rows_let_go_drop_their_own_walk_only() {
    let mut m = Model::new();
    m.make("a");
    m.make("b");
    for id in ["d1", "d2"] {
        m.make(id);
        m.clock += 1000;
        m.delete(id);
    }
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.run();
    assert!(b.r.both_settled());
    assert_eq!(b.r.gone().len(), 2);
    b.r.need_gone(false);
    assert_eq!((b.r.gone().len(), b.r.gone_state()), (0, Listing::Stale));
    // An index walk under way, the deleted rows let go: the walk goes on.
    b.m.per_reply = 1;
    b.m.edit("a");
    b.r.need_gone(true);
    until(&mut b, "pages.wait");
    until(&mut b, "pages.index");
    assert_eq!(b.r.index_state(), Listing::Stale, "the index walk is under way");
    b.r.need_gone(false);
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled, "{:?}", b.r.faults());
    assert_eq!(b.r.counts().dropped, 0, "the index walk was dropped");
    // A walk of the deleted rows under way, let go: dropped, its reply
    // dropped unread.
    b.r.need_gone(true);
    until(&mut b, "pages.gone");
    assert_eq!(b.r.gone_state(), Listing::Stale, "the deleted rows' walk is under way");
    b.flush();
    b.r.need_gone(false);
    b.run();
    assert_eq!(b.r.counts().dropped, 1, "the deleted rows' reply was read");
    assert_eq!((b.r.gone().len(), b.r.gone_state()), (0, Listing::Stale));
}

/// Each act asked has a number of its own, in order: its answer is told
/// apart from another's by it.
#[test]
fn each_act_has_its_own_number() {
    let mut m = Model::new();
    let a = m.make("a");
    let bb = m.make("b");
    let mut b = Bench::new(m);
    b.run();
    let n1 = b.r.act(Act::Trash, &a).unwrap();
    let n2 = b.r.act(Act::Trash, &bb).unwrap();
    assert_eq!((n1, n2), (1, 2));
    until(&mut b, "pages.trash");
    until(&mut b, "pages.trash");
    let got: Vec<u64> = b.r.answers().into_iter().map(|(n, _)| n).collect();
    assert_eq!(got, [1, 2]);
}

/// Removed is said only when the lane says `removed: true` of a purge
/// (§7.2: "a purge answers `{removed:true}` only once the removal is
/// finished"): a purge's answer without it is done, not removed, and a
/// trash's row that says it is done all the same.
#[test]
fn removed_only_when_a_purge_says_so() {
    use crate::pages::reader::LaneError;
    let mut m = Model::new();
    let a = m.make("a");
    let mut d = Vec::new();
    for id in ["d1", "d2"] {
        m.make(id);
        m.clock += 1000;
        d.push(m.delete(id));
    }
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.run();
    for (act, inc, result) in [
        (Act::Purge, d[0].clone(), json!({})),
        (Act::Purge, d[1].clone(), json!({ "removed": false })),
        (Act::Trash, a.clone(), json!({ "id": "a", "removed": true })),
    ] {
        let n = b.r.act(act, &inc).unwrap();
        b.flush();
        let c = b.conn();
        // The parked wait answers first; then the act, its answer replaced.
        loop {
            let front = b.m.conns.get(&c).and_then(|q| q.front_method()).expect("a request in flight");
            if front == act.method() {
                break;
            }
            b.m.time_out(c);
            assert!(b.deliver(c));
            b.flush();
        }
        let line = b.m.answer(c).expect("the act's answer");
        let id = serde_json::from_str::<serde_json::Value>(&line).unwrap()["id"].as_u64().unwrap();
        let answer: Result<serde_json::Value, LaneError> = Ok(result.clone());
        b.r.reply(c, id, line.len(), answer);
        let got = b.r.answers();
        assert!(matches!(got.as_slice(), [(k, ActAnswer::Done(_))] if *k == n), "{act:?} answered {result}: {got:?}");
        b.flush();
        b.run();
    }
}

/// Shady, round 2, P3-1 (`on_wait`'s `&&` to `||`, not equivalent): the
/// budget's back-off is the index settling's to clear, and an idle wait
/// with the index already settled isn't that. A walk of the deleted rows
/// over its budget (17 replies of one row) waits 1 s; they are let go and
/// the parked wait answers empty, with no walk between; needed again past
/// that wait, the walk is over its budget a second time in a row, and
/// waits 2 s.
#[test]
fn an_idle_wait_keeps_the_budgets_back_off() {
    let ids: Vec<String> = (0..17).map(|i| format!("d{i:02}")).collect();
    let mut m = Model::new();
    m.make("a");
    for id in &ids {
        m.make(id);
        m.clock += 1000;
        m.delete(id);
    }
    let mut b = Bench::new(m);
    b.run();
    b.m.per_reply = 1;
    b.r.need_gone(true);
    b.run();
    assert_eq!(b.r.counts().overruns, 1, "{:?}", b.r.faults());
    assert_eq!(b.r.due(), Some(b.now + 1000));
    b.r.need_gone(false);
    let walks = b.r.counts().gone_walks + b.r.counts().index_walks;
    b.time_out();
    assert_eq!(b.r.counts().gone_walks + b.r.counts().index_walks, walks, "a walk between");
    assert_eq!(b.r.index_state(), Listing::Settled);
    b.advance(1000);
    b.r.need_gone(true);
    b.run();
    assert_eq!(b.r.counts().overruns, 2);
    assert_eq!(b.r.due(), Some(b.now + 2000), "an idle wait set the budget's back-off back");
}

/// Deliver the next reply, then step until the next request the model
/// answers is a catch-up wait (`timeout_ms: 0`), held unanswered.
fn until_catch_up(b: &mut Bench) {
    assert!(b.step(), "nothing to give");
    for _ in 0..1000 {
        let c = b.conn();
        if b.m.conns.get(&c).and_then(|q| q.front()).is_some_and(|(_, m, p)| m == "pages.wait" && p["timeout_ms"] == 0) {
            return;
        }
        assert!(b.step(), "nothing left to give");
    }
    panic!("no catch-up wait");
}

/// Shady, round 2, P2-4: deletion evidence is bounded. A live store keeps
/// a change in before every walk's catch-up wait, each one a page made,
/// deleted and removed for good (a new incarnation named gone, and the
/// store as small as it was): the index is walked again and again and
/// never settles, 300 times. What a `gone:true` entry said is kept for
/// the pages the desk shows, and for the last 256 others; one let go is
/// unknown (rule 8), never live. A page no longer shown is kept for no
/// more (Shady, round 2, P3-R2-1): let go, the bound holds at once. Once a
/// catch-up wait answers empty, the index settles, and says each of them
/// deleted.
#[test]
fn deletion_evidence_is_bounded_under_churn_that_never_settles() {
    let mut b = Bench::settled(&["a"]);
    let mut incs = Vec::new();
    for round in 0..300 {
        let inc = b.m.make("churn");
        b.m.delete("churn");
        b.m.purge(&inc);
        if round < 3 {
            b.r.want(&inc);
        }
        incs.push(inc);
        until_catch_up(&mut b);
    }
    assert_ne!(b.r.index_state(), Listing::Settled);
    assert!(b.r.heard().len() <= 256);
    let kept = crate::pages::reader::DELETED_KEPT;
    assert_eq!(b.r.deleted_kept(), 3 + kept, "the pages shown, and the last 256 others");
    for inc in &incs[..3] {
        assert_eq!(b.r.fate(inc), Fate::Deleted, "a page shown lost its deletion");
    }
    assert_eq!(b.r.fate(&incs[3]), Fate::Unknown, "every deletion heard is kept, without end");
    for inc in &incs[300 - 256..] {
        assert_eq!(b.r.fate(inc), Fate::Deleted, "one of the last 256 was let go");
    }
    // No longer shown: what was kept for each page goes as it does.
    b.r.unwant(&incs[1]);
    assert_eq!(b.r.deleted_kept(), 2 + kept, "a page let go is still kept for");
    assert_eq!(b.r.fate(&incs[1]), Fate::Unknown, "a page let go is still kept for");
    assert_eq!((b.r.fate(&incs[0]), b.r.fate(&incs[2])), (Fate::Deleted, Fate::Deleted), "a page shown lost its deletion");
    b.r.unwant(&incs[0]);
    b.r.unwant(&incs[2]);
    assert_eq!(b.r.deleted_kept(), kept, "past the bound, after the pages shown were let go");
    for inc in &incs[..3] {
        assert_eq!(b.r.fate(inc), Fate::Unknown, "a page let go is still kept for");
    }
    for inc in &incs[300 - 256..] {
        assert_eq!(b.r.fate(inc), Fate::Deleted, "one of the last 256 was let go");
    }
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.r.deleted_kept(), 0);
    assert!(incs.iter().all(|i| b.r.fate(i) == Fate::Deleted));
}

/// Shady, round 2, P2-4: deletion evidence is the position's, and goes
/// with it at a start (rule 7). `x` is deleted and heard; the index is
/// walked again, and before its catch-up wait `x` is restored, and 256
/// changes push that entry out of the feed: the wait answers `reset`. The
/// held index (last good) doesn't hold `x`: it is unknown, not deleted,
/// until the walk made again lists it.
#[test]
fn deletion_evidence_goes_with_the_position() {
    let mut b = Bench::settled(&["a", "x"]);
    let x = b.m.inc("x");
    b.m.delete("x");
    until_catch_up(&mut b);
    assert_eq!(b.r.fate(&x), Fate::Deleted);
    b.m.restore(&x);
    for _ in 0..256 {
        b.m.edit("a");
    }
    let starts = b.r.counts().starts;
    assert!(b.step());
    assert_eq!(b.r.counts().starts, starts + 1, "not a reset");
    assert!(b.r.row(&x).is_none());
    assert_eq!(b.r.fate(&x), Fate::Unknown, "a page restored where the reset lost its entry reads deleted");
    b.run();
    assert!(matches!(b.r.fate(&x), Fate::Listed(r) if r.id == "x"));
}
