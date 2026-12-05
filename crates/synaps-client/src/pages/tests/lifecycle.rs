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
