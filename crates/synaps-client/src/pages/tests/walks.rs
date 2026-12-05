//! §7.2's cases W1 to W18: the walks of the two lists, stepped one reply at
//! a time against the model, the test's writes between two replies.

use serde_json::{Value, json};

use super::model::{MIB, Model};
use super::{Bench, PROBE, ids, refs, unknown_until_settled};
use crate::pages::reader::{Act, ActAnswer, Fate, Listing};

/// Step until a reply of `method` has been delivered.
fn until(b: &mut Bench, method: &str) {
    for _ in 0..1000 {
        assert!(b.step(), "no reply of {method} came");
        if b.delivered.last().is_some_and(|(_, m)| m == method) {
            return;
        }
    }
    panic!("no reply of {method}");
}

/// The `after` of each request of `method` on any connection, in order.
fn afters(b: &Bench, method: &str) -> Vec<Value> {
    b.m.log.iter().filter(|(_, m, _)| m == method).map(|(_, _, p)| p.get("after").cloned().unwrap_or(Value::Null)).collect()
}

/// A model with these pages, the deleted ones deleted a second apart, in
/// that order.
fn with_deleted(live: &[&str], deleted: &[&str]) -> Model {
    let mut m = Model::new();
    for id in live.iter().chain(deleted) {
        m.make(id);
    }
    for id in deleted {
        m.clock += 1000;
        m.delete(id);
    }
    m
}

/// W1: an index in two replies; after the first, a page made whose id
/// sorts before the cursor. The settled index holds it: a client that
/// waits from the last reply's `seq` never hears of it.
#[test]
pub fn w01_a_page_made_behind_the_cursor_is_in_the_settled_index() {
    let mut m = Model::new();
    for id in ["b", "c", "d", "e"] {
        m.make(id);
    }
    m.per_reply = 2;
    let mut b = Bench::new(m);
    b.each = Some(unknown_until_settled);
    assert!(b.step());
    assert!(b.ids().is_empty(), "a part of a walk was shown");
    assert_eq!(b.r.position(), Some(("b-1", 4)), "the first reply makes the position");
    let a = b.m.make("a");
    assert_eq!(b.r.fate(&a), Fate::Unknown);
    b.run();
    assert_eq!(b.ids(), ["a", "b", "c", "d", "e"]);
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.r.counts().index_walks, 2);
    assert_eq!(b.r.position(), Some(("b-1", 5)));
    assert!(matches!(b.r.fate(&a), Fate::Listed(r) if r.id == "a"));
}

/// W2: after the first reply the cursor's page is deleted and its id made
/// again, a page already gathered is deleted, and one after the cursor
/// changed. The walk goes on from the same `next`; settled, the id's new
/// incarnation with nothing held for the old, the deleted page absent, the
/// changed page once at its new `rev`.
#[test]
pub fn w02_the_walk_goes_on_from_its_cursor_through_deletes_and_changes() {
    let mut m = Model::new();
    for id in ["b", "c", "d", "e", "f"] {
        m.make(id);
    }
    m.per_reply = 2;
    let mut b = Bench::new(m);
    b.each = Some(unknown_until_settled);
    assert!(b.step());
    let old_c = b.m.delete("c");
    let new_c = b.m.make("c");
    let old_b = b.m.delete("b");
    b.m.edit("e");
    assert!(b.step());
    assert_eq!(afters(&b, "pages.index")[..2], [Value::Null, json!("c")], "the walk didn't go on from its cursor");
    b.run();
    assert_eq!(b.ids(), ["c", "d", "e", "f"]);
    assert_eq!(b.row("c")["inc"], json!(new_c));
    assert_eq!(b.r.row(&old_c), None);
    assert_eq!(b.r.fate(&old_c), Fate::Deleted);
    assert_eq!(b.r.fate(&old_b), Fate::Deleted);
    assert_eq!(b.row("e")["rev"], 2);
    assert_eq!(b.r.index_state(), Listing::Settled);
}

/// A settled index of `p000`..`p005`, two rows a reply, a change of `p005`
/// heard and its walk's first reply delivered.
fn mid_walk() -> Bench {
    let ids = ids(6);
    let mut b = Bench::settled(&refs(&ids));
    b.m.per_reply = 2;
    b.m.edit("p005");
    until(&mut b, "pages.wait");
    until(&mut b, "pages.index");
    b
}

/// W3: in the middle of a walk, a reply of a lower `seq`: the gathered rows
/// are dropped and the held index is untouched, and a new walk on the same
/// connection makes a new position. Apart from that, a reply of another
/// `boot`, and one of another `store`: the connection is closed and `info`
/// read again, and nothing is sent again under the old one.
#[test]
pub fn w03_a_lower_seq_starts_again_and_another_boot_or_store_is_a_fault() {
    let mut b = mid_walk();
    let held = b.r.index().to_vec();
    let (conn, pos) = (b.conn(), b.r.position().unwrap().1);
    b.m.tamper_index.push_back(Box::new(move |v| v["seq"] = json!(pos - 1)));
    assert!(b.step());
    assert_eq!(b.r.index(), held.as_slice(), "the held index moved");
    assert_eq!(b.r.position(), None, "a lower seq kept the position");
    assert_eq!(b.r.counts().starts, 2);
    b.run();
    assert_eq!(b.conn(), conn, "a lower seq is a new walk on the same connection");
    assert_eq!((b.r.index_state(), b.row("p005")["rev"].clone()), (Listing::Settled, json!(2)));
    assert_eq!(b.r.position(), Some(("b-1", b.m.seq)));
    for (key, value) in [("boot", "b-x"), ("store", "st-00000000000000000000000000000002")] {
        let mut b = mid_walk();
        let held = b.r.index().to_vec();
        let conn = b.conn();
        b.m.tamper_index.push_back(Box::new(move |v| v[key] = json!(value)));
        let before = b.m.sent(conn).len();
        assert!(b.step());
        assert_eq!(b.r.index(), held.as_slice(), "{key}");
        assert_eq!(b.r.counts().faults, 1, "{key}");
        assert!(b.r.conn().is_none() && !b.open.contains(&conn), "{key}: the connection stayed");
        b.run_for(60_000);
        assert_eq!(b.m.sent(conn).len(), before, "{key}: a request was sent again under the old connection");
        assert!(b.conn() > conn);
        assert_eq!(b.m.connects, 2, "{key}: info wasn't read again");
        assert_eq!((b.r.index_state(), b.row("p005")["rev"].clone()), (Listing::Settled, json!(2)), "{key}");
    }
}

/// W4: 256 changes between the position and the `wait` are applied, with
/// no new start; 257 answer `reset`, a new start, and the held rows stay as
/// last good.
#[test]
pub fn w04_256_changes_are_applied_and_257_start_again() {
    let mut b = Bench::settled(&["a", "b"]);
    let (walks, starts) = (b.r.counts().index_walks, b.r.counts().starts);
    for _ in 0..256 {
        b.m.edit("a");
    }
    b.run();
    assert_eq!((b.r.counts().index_walks, b.r.counts().starts), (walks + 1, starts));
    assert_eq!(b.row("a")["rev"], 257);
    assert_eq!(b.r.position(), Some(("b-1", b.m.seq)));
    for _ in 0..257 {
        b.m.edit("b");
    }
    let held = b.r.index().to_vec();
    until(&mut b, "pages.wait");
    assert_eq!(b.r.counts().starts, starts + 1, "257 changes weren't a new start");
    assert_eq!(b.r.position(), None);
    assert_eq!(b.r.index(), held.as_slice(), "the held rows are last good");
    b.run();
    assert_eq!((b.r.index_state(), b.row("b")["rev"].clone()), (Listing::Settled, json!(258)));
}

/// W5: a `reset` after every walk. The second start waits (1 s, doubling to
/// 30 s): requests are counted, and there is no loop.
#[test]
pub fn w05_a_reset_after_every_walk_waits_and_never_loops() {
    let mut m = Model::new();
    m.make("a");
    m.resets = true;
    let mut b = Bench::new(m);
    b.run();
    assert_eq!(b.sent("pages.index"), 1);
    b.advance(999);
    assert_eq!(b.sent("pages.index"), 1, "the second start didn't wait");
    b.advance(1);
    assert_eq!(b.sent("pages.index"), 2);
    b.advance(1_999);
    assert_eq!(b.sent("pages.index"), 2, "the third start didn't wait 2 s");
    b.advance(1);
    assert_eq!(b.sent("pages.index"), 3);
    b.run_for(120_000);
    // Walks at 0, 1, 3, 7, 15, 31, 61, 91 and 121 s, each with its wait.
    assert_eq!(b.sent("pages.index"), 9, "{:?}", b.r.counts());
    assert_eq!(b.r.counts().requests(), 18, "{:?}", b.r.counts());
    assert_ne!(b.r.index_state(), Listing::Settled);
}

/// W6: deleted rows in two replies; after the first, a live page is
/// deleted. The list is stale, is walked again, and holds it when settled.
#[test]
pub fn w06_a_deletion_during_a_walk_of_the_deleted_rows_is_walked_again() {
    let mut b = Bench::new(with_deleted(&["d", "e"], &["a", "b", "c"]));
    b.run();
    b.m.per_reply = 2;
    b.each = Some(unknown_until_settled);
    b.r.need_gone(true);
    until(&mut b, "pages.gone");
    b.m.clock += 1000;
    let d = b.m.delete("d");
    b.run();
    assert_eq!(b.r.gone_state(), Listing::Settled);
    assert_eq!(b.gone_incs().len(), 4);
    assert_eq!(b.gone_incs()[0], d);
    assert_eq!(b.r.counts().gone_walks, 2);
    assert!(b.r.both_settled());
}

/// W7: after the first reply the cursor's record is removed for good: the
/// walk goes on, every other row comes once, and the removed one is absent
/// when settled. Apart from that, two records of one `at_ms`, one each side
/// of a reply's end: both come, once each.
#[test]
pub fn w07_a_record_removed_at_the_cursor_and_two_of_one_millisecond() {
    let mut b = Bench::new(with_deleted(&[], &["a", "b", "c", "d"]));
    b.run();
    let incs = |b: &Bench, ids: &[&str]| -> Vec<String> {
        ids.iter().map(|id| b.m.gone.iter().find(|g| g.id == *id).unwrap().inc.clone()).collect()
    };
    let [a, bb, c, d] = <[String; 4]>::try_from(incs(&b, &["a", "b", "c", "d"])).unwrap();
    b.m.per_reply = 2;
    b.each = Some(unknown_until_settled);
    b.r.need_gone(true);
    until(&mut b, "pages.gone");
    b.m.purge(&c);
    until(&mut b, "pages.gone");
    assert_eq!(b.r.gone_state(), Listing::Swapped);
    assert_eq!(b.gone_incs(), [d.clone(), c, bb.clone(), a.clone()], "each row once, the cursor's too");
    b.run();
    assert_eq!(b.gone_incs(), [d, bb, a]);
    assert_eq!(b.r.gone_state(), Listing::Settled);

    let mut m = with_deleted(&[], &["a"]);
    for id in ["b", "c", "d"] {
        m.make(id);
    }
    m.clock += 1000;
    m.delete("b");
    m.delete("c");
    m.clock += 1000;
    m.delete("d");
    let mut b = Bench::new(m);
    b.run();
    b.m.per_reply = 2;
    b.r.need_gone(true);
    b.run();
    let mut got = b.gone_incs();
    assert_eq!(got.len(), 4, "{got:?}");
    got.sort();
    got.dedup();
    assert_eq!(got.len(), 4, "a row came twice");
    assert_eq!((b.r.counts().gone_walks, b.r.gone_state()), (1, Listing::Settled));
    assert_eq!(b.m.count("pages.gone"), 2);
}

/// W8: a gathered row's page is restored, then deleted again with the wall
/// clock stepped back, so its `inc` comes twice: one row for it, the
/// later. The list is stale, then settled.
#[test]
pub fn w08_an_incarnation_twice_in_one_walk_is_its_later_row() {
    let mut b = Bench::new(with_deleted(&[], &["a", "b", "c", "d"]));
    b.run();
    b.m.per_reply = 2;
    b.each = Some(unknown_until_settled);
    b.r.need_gone(true);
    until(&mut b, "pages.gone");
    let d = b.m.gone.iter().find(|g| g.id == "d").unwrap().inc.clone();
    b.m.restore(&d);
    let back = b.m.clock;
    b.m.clock = crate::pages::tests::model::WALL0 + 1500;
    b.m.delete("d");
    b.m.clock = back;
    until(&mut b, "pages.gone");
    until(&mut b, "pages.gone");
    assert_eq!(b.r.gone_state(), Listing::Swapped);
    let rows: Vec<_> = b.r.gone().iter().filter(|g| g.inc == d).collect();
    assert_eq!(rows.len(), 1, "one row for the incarnation");
    assert_eq!(rows[0].at_ms, crate::pages::tests::model::WALL0 + 1500, "the later row");
    b.run();
    assert_eq!((b.r.gone_state(), b.r.counts().gone_walks), (Listing::Settled, 2));
    assert_eq!(b.r.gone().iter().filter(|g| g.inc == d).count(), 1);
}

/// W9: a page edited while the deleted rows are settled: the index is
/// walked again; the deleted rows aren't, and stay settled.
#[test]
pub fn w09_an_edit_walks_the_index_and_leaves_the_deleted_rows_settled() {
    let mut b = Bench::new(with_deleted(&["a"], &["b"]));
    b.r.need_gone(true);
    b.run();
    assert!(b.r.both_settled());
    let (iw, gw) = (b.r.counts().index_walks, b.r.counts().gone_walks);
    b.m.edit("a");
    b.run();
    assert_eq!((b.r.counts().index_walks, b.r.counts().gone_walks), (iw + 1, gw));
    assert_eq!((b.r.gone_state(), b.row("a")["rev"].clone()), (Listing::Settled, json!(2)));
}

/// W10: every step of W1 to W8 before its list is settled: an incarnation
/// the list doesn't hold reads unknown, never deleted, and "both settled"
/// is false (each case runs with the check after every reply).
#[test]
fn w10_nothing_is_final_before_it_is_settled() {
    w01_a_page_made_behind_the_cursor_is_in_the_settled_index();
    w02_the_walk_goes_on_from_its_cursor_through_deletes_and_changes();
    w06_a_deletion_during_a_walk_of_the_deleted_rows_is_walked_again();
    w07_a_record_removed_at_the_cursor_and_two_of_one_millisecond();
    w08_an_incarnation_twice_in_one_walk_is_its_later_row();
    // W3 to W5's starts: the probe never reads deleted while unsettled.
    let mut b = mid_walk();
    b.each = Some(unknown_until_settled);
    b.drop_conn();
    assert_eq!(b.r.fate(PROBE), Fate::Unknown);
    assert!(!b.r.both_settled());
    b.run_for(5_000);
    assert_eq!(b.r.fate(PROBE), Fate::Deleted);
}

/// A folder as long as the system takes, of `\u0001`s: 4,095 bytes.
fn widest() -> String {
    format!("/{}", "\u{1}".repeat(4094))
}

/// 64 pages at the widest folders, a chat bound to each (three paths a
/// row), and `gone` deletion records of the same.
fn at_caps(gone: usize) -> Model {
    let wide = widest();
    let mut m = Model::new();
    for i in 0..gone {
        let id = format!("g{i:03}");
        m.make_in(&id, &wide);
        m.clock += 1;
        m.delete(&id);
    }
    for i in 0..64 {
        let id = format!("p{i:04}");
        m.make_in(&id, &wide);
        m.page(&id).chat = Some(wide.clone());
    }
    m
}

/// W11: 64 index rows whose three folders are each 4,095 bytes of
/// `\u0001`, and 256 deleted rows of the same, at the real limit, the store
/// at rest: every row once, every path equal byte for byte; the index in
/// five replies at most, the deleted rows in seven. Then a walk made to run
/// to 17 replies is over the budget: dropped whole, and no fault.
#[test]
fn w11_a_store_at_its_caps_at_the_real_limit() {
    let mut b = Bench::new(at_caps(256));
    assert_eq!(b.m.limit, MIB);
    b.r.need_gone(true);
    b.run();
    assert!(b.r.both_settled(), "{:?}", b.r.faults());
    let (ix, gone) = (b.m.count("pages.index"), b.m.count("pages.gone"));
    println!("W11: the index in {ix} replies, the deleted rows in {gone}");
    assert!(ix <= 5 && gone <= 7, "{ix} {gone}");
    let wide = widest();
    assert_eq!(b.r.index().len(), 64);
    for r in b.r.index() {
        for path in [&r.raw["cwd"], &r.raw["cwd_given"], &r.raw["chat"]["cwd_given"]] {
            assert_eq!(path.as_str(), Some(wide.as_str()), "{}", r.id);
        }
    }
    assert_eq!(b.r.gone().len(), 256);
    assert!(b.r.gone().iter().all(|g| g.raw["cwd"].as_str() == Some(wide.as_str())));
    b.m.per_reply = 3;
    b.m.edit("p0000");
    let before = b.m.count("pages.index");
    let conn = b.conn();
    b.run();
    assert_eq!((b.r.counts().overruns, b.r.counts().faults), (1, 0));
    assert_eq!(b.m.count("pages.index") - before, 16, "the walk wasn't dropped at its budget");
    assert_eq!((b.conn(), b.r.index_state()), (conn, Listing::Stale));
    assert_eq!(b.r.index().len(), 64);
}

/// W12: a reply with `next` and no row; a `next` that doesn't move; ids
/// out of order; `too_large`. Each drops the walk and the connection, and
/// the lane is retried with its back-off. Requests are counted.
#[test]
fn w12_a_walk_out_of_form_is_the_lanes_fault() {
    type T = fn(&mut Value);
    let cases: [(&str, T); 5] = [
        ("next and no row", |v| v["pages"] = json!([])),
        ("a next that doesn't move", |v| v["next"] = json!("p001")),
        ("ids out of order", |v| v["pages"].as_array_mut().unwrap().swap(0, 1)),
        ("an id not after the cursor", |v| v["pages"][0]["id"] = json!("p001")),
        ("too_large", |v| *v = json!({ "__error": { "code": "too_large", "message": "the reply would be over 1048576 bytes" } })),
    ];
    for (name, t) in cases {
        let mut b = mid_walk();
        let held = b.r.index().to_vec();
        let conn = b.conn();
        b.m.tamper_index.push_back(Box::new(t));
        assert!(b.step(), "{name}");
        assert_eq!(b.r.counts().faults, 1, "{name}: {:?}", b.r.faults());
        assert!(b.r.conn().is_none() && !b.open.contains(&conn), "{name}: the connection stayed");
        assert_eq!(b.r.index(), held.as_slice(), "{name}");
        let sent = b.m.log.len();
        b.advance(999);
        assert_eq!((b.m.log.len(), b.m.connects), (sent, 1), "{name}: retried before its back-off");
        b.advance(1);
        assert_eq!(b.m.connects, 2, "{name}");
        b.run();
        assert_eq!((b.r.index_state(), b.row("p005")["rev"].clone()), (Listing::Settled, json!(2)), "{name}");
    }
}

/// W13: a `wait` parked when a walk starts, and a page changed during the
/// walk: the `wait` is answered and applied first, and no `wait` is sent
/// before the walk's last reply.
#[test]
fn w13_a_parked_wait_is_answered_first_and_none_rides_a_walk() {
    let mut b = Bench::new(with_deleted(&["a", "b"], &["c", "d", "e", "f"]));
    b.run();
    b.m.per_reply = 2;
    let conn = b.conn();
    b.m.edit("a");
    b.r.need_gone(true);
    assert!(b.step());
    assert_eq!(b.delivered.last().unwrap().1, "pages.wait", "the parked wait wasn't answered first");
    until(&mut b, "pages.gone");
    b.m.edit("b");
    b.run();
    let sent = b.m.sent(conn);
    let first = sent.iter().position(|m| *m == "pages.gone").unwrap();
    let last = sent.iter().rposition(|m| *m == "pages.gone").unwrap();
    assert!(!sent[first..=last].contains(&"pages.wait"), "a wait rode the walk: {sent:?}");
    assert_eq!((b.row("a")["rev"].clone(), b.row("b")["rev"].clone()), (json!(2), json!(2)));
    assert!(b.r.both_settled());
}

/// W14: `gone_n` above the rows listed: the walk ends where `next` is
/// absent. A restore of a row that is being removed: its `not_found` makes
/// the list stale.
#[test]
fn w14_gone_n_isnt_a_walk_and_a_restore_being_removed_is_not_found() {
    let mut m = with_deleted(&["a"], &["b", "c", "d"]);
    let c = m.gone.iter().find(|g| g.id == "c").unwrap().inc.clone();
    m.removing(&c);
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.run();
    assert_eq!((b.r.gone_n(), b.r.gone().len()), (Some(3), 2));
    assert!(b.r.both_settled());
    let binc = b.m.gone.iter().find(|g| g.id == "b").unwrap().inc.clone();
    b.m.removing(&binc);
    let gw = b.r.counts().gone_walks;
    let n = b.r.act(Act::Restore, &binc).unwrap();
    b.run();
    let got = b.r.answers();
    assert!(matches!(&got[..], [(k, ActAnswer::NotFound(_))] if *k == n), "{got:?}");
    assert_eq!(b.r.counts().gone_walks, gw + 1, "the not_found didn't make the list stale");
    assert_eq!(b.gone_incs().len(), 1);
}

/// W15: 20 pages changed during one walk, and none after: that walk's
/// `wait` reports all 20; one more walk follows, and no third.
#[test]
fn w15_twenty_changes_during_a_walk_are_two_walks() {
    let ids = ids(30);
    let mut b = Bench::settled(&refs(&ids));
    b.m.per_reply = 8;
    let walks = b.r.counts().index_walks;
    b.m.edit("p000");
    until(&mut b, "pages.wait");
    until(&mut b, "pages.index");
    for id in &ids[5..25] {
        b.m.edit(id);
    }
    b.run();
    assert_eq!(b.r.counts().index_walks, walks + 2);
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert!(ids[5..25].iter().all(|id| b.row(id)["rev"] == 2));
}

/// W16: `pages.restore` answers `full`: its own typed answer, with
/// `info.limits.pages_max`. The row stays, its list isn't stale, nothing is
/// sent again. After a page is deleted the same restore goes.
#[test]
fn w16_a_restore_at_the_cap_is_full_and_nothing_is_stale() {
    let mut m = with_deleted(&["a", "b", "c"], &["d"]);
    m.pages_max = 3;
    let d = m.gone[0].inc.clone();
    let mut b = Bench::new(m);
    b.r.need_gone(true);
    b.run();
    let gw = b.r.counts().gone_walks;
    let n = b.r.act(Act::Restore, &d).unwrap();
    b.run();
    let got = b.r.answers();
    assert!(matches!(&got[..], [(k, ActAnswer::Full { pages_max: 3, .. })] if *k == n), "{got:?}");
    assert_eq!((b.r.counts().gone_walks, b.r.gone_state()), (gw, Listing::Settled));
    assert_eq!(b.gone_incs(), std::slice::from_ref(&d));
    b.time_out();
    assert_eq!(b.sent("pages.restore"), 1, "sent again by itself");
    b.m.delete("a");
    b.run();
    let n = b.r.act(Act::Restore, &d).unwrap();
    b.run();
    let got = b.r.answers();
    assert!(matches!(&got[..], [(k, ActAnswer::Done(_))] if *k == n), "{got:?}");
    assert!(b.ids().contains(&"d".to_string()));
}

/// W17: W11's index at the real limit, and ordinary writes between its
/// replies (pages already gathered deleted, new ids made ahead of the
/// cursor, never more than 64 in the store) until a 17th reply: the walk is
/// dropped whole, with no fault and no close; the held index is as it was,
/// nothing is settled and nothing swept. It is walked again after rule 7's
/// wait, on the same connection; once the writes stop, it settles.
#[test]
fn w17_a_walk_that_never_ends_is_dropped_at_its_budget_and_walked_again() {
    let mut b = Bench::new(at_caps(0));
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    let held = b.r.index().to_vec();
    let conn = b.conn();
    let wide = widest();
    b.m.edit("p0000");
    until(&mut b, "pages.wait");
    let mut made = 64;
    for _ in 0..40 {
        until(&mut b, "pages.index");
        if b.r.counts().overruns > 0 {
            break;
        }
        // The cursor: the `after` of the request the reply just made.
        let after = b.m.log.iter().rev().find(|(_, m, _)| m == "pages.index").unwrap().2["after"].as_str().unwrap().to_string();
        let gathered: Vec<String> = b.m.pages.keys().filter(|id| **id <= after).cloned().collect();
        for id in gathered {
            b.m.delete(&id);
            b.m.make_in(&format!("p{made:04}"), &wide);
            made += 1;
            assert!(b.m.pages.len() <= 64);
        }
    }
    assert_eq!((b.r.counts().overruns, b.r.counts().faults), (1, 0));
    assert_eq!(b.conn(), conn, "the connection was closed");
    assert_eq!(b.r.index(), held.as_slice(), "the held index moved");
    assert_eq!(b.r.index_state(), Listing::Stale);
    assert!(!b.r.both_settled());
    let n = b.m.count("pages.index");
    b.advance(999);
    assert_eq!(b.m.count("pages.index"), n, "walked again before rule 7's wait");
    b.advance(1);
    assert_eq!(b.conn(), conn);
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.ids(), b.m.pages.keys().cloned().collect::<Vec<_>>());
}

/// W18: both lists settled; a page edited, and the index walked again for
/// it; before that walk's first reply another page is deleted, so the
/// reply's `seq` is past both. The position stays the `wait`'s; the next
/// `wait` reports the deletion, and the deleted rows are walked again and
/// hold it. A client that takes a walk's first reply for its position
/// never hears of it.
#[test]
fn w18_a_walk_made_again_keeps_the_waits_position() {
    let mut b = Bench::new(with_deleted(&["a", "b"], &["c"]));
    b.r.need_gone(true);
    b.run();
    assert!(b.r.both_settled());
    b.m.edit("a");
    until(&mut b, "pages.wait");
    let pos = b.r.position().unwrap().1;
    let gone = b.m.delete("b");
    until(&mut b, "pages.index");
    assert_eq!(b.r.position().unwrap().1, pos, "a walk's reply moved the position");
    b.run();
    assert!(b.r.both_settled());
    assert!(b.gone_incs().contains(&gone), "the deletion was stepped over");
    assert_eq!(b.ids(), ["a"]);
}

/// A deletion heard: its row leaves the held index at once, before the
/// walk it makes owed lands, and every other row stays (rule 8: deleted,
/// from the feed's word).
#[test]
fn a_deletion_heard_leaves_the_held_index_at_once() {
    let mut m = Model::new();
    let incs: Vec<String> = ["a", "b", "c"].iter().map(|id| m.make(id)).collect();
    let mut b = Bench::new(m);
    b.run();
    b.m.delete("b");
    let c = b.conn();
    assert!(b.deliver(c), "the parked wait didn't answer the deletion");
    assert_eq!(b.delivered.last().map(|(_, m)| m.as_str()), Some("pages.wait"));
    assert_eq!(b.r.index().iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
    assert_eq!(b.r.fate(&incs[1]), Fate::Deleted);
    assert!(matches!(b.r.fate(&incs[0]), Fate::Listed(r) if r.id == "a"));
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.r.index().len(), 2);
}

/// A reply of the deleted rows holds at most `limit` rows: a reply of 64
/// is taken, one of 65 is the lane's fault.
#[test]
fn a_reply_of_the_deleted_rows_is_held_to_its_limit() {
    let ids: Vec<String> = (0..65).map(|i| format!("d{i:02}")).collect();
    let deleted: Vec<&str> = ids.iter().map(String::as_str).collect();
    for over in [false, true] {
        let mut b = Bench::new(with_deleted(&["a"], &deleted));
        b.run();
        if over {
            b.m.tamper_gone.push_back(Box::new(|v: &mut Value| {
                let rows = v["gone"].as_array_mut().unwrap();
                let mut extra = rows.last().unwrap().clone();
                extra["at_ms"] = json!(extra["at_ms"].as_u64().unwrap() - 1);
                rows.push(extra);
            }));
        }
        b.r.need_gone(true);
        b.run();
        if over {
            assert_eq!(b.r.counts().faults, 1);
            assert!(b.r.faults()[0].contains("65 rows, over its limit 64"), "{:?}", b.r.faults());
        } else {
            assert_eq!((b.r.counts().faults, b.r.gone().len(), b.m.count("pages.gone")), (0, 65, 2), "{:?}", b.r.faults());
        }
    }
}

/// The feed's entries heard are kept, the last 256, in order.
#[test]
fn the_entries_heard_are_kept_the_last_256() {
    let mut m = Model::new();
    m.make("a");
    let mut b = Bench::new(m);
    b.run();
    let first = b.r.heard().len();
    for _ in 0..3 {
        for _ in 0..100 {
            b.m.edit("a");
        }
        b.run();
    }
    assert_eq!(first, 0);
    // Revisions 2 to 301 heard, one entry each: the last 256 kept.
    let h = b.r.heard();
    let revs: Vec<u64> = h.iter().map(|e| e["rev"].as_u64().unwrap()).collect();
    assert_eq!(revs, (46..=301).collect::<Vec<_>>());
}

/// A row out of form is the lane's fault (rule 9): an id or an `inc`
/// that is an empty string, a live row with no `rev`.
#[test]
fn a_row_out_of_form_is_the_lanes_fault() {
    type T = fn(&mut Value);
    let cases: [(&str, T, &str); 3] = [
        ("an empty id", |v| v["pages"][0]["id"] = json!(""), "with no id"),
        ("an empty inc", |v| v["pages"][0]["inc"] = json!(""), "an inc that isn't one"),
        ("live with no rev", |v| v["pages"][0]["rev"] = Value::Null, "live, with no inc or no rev"),
    ];
    for (name, t, says) in cases {
        let mut m = Model::new();
        m.make("a");
        m.tamper_index.push_back(Box::new(t));
        let mut b = Bench::new(m);
        b.run();
        assert_eq!(b.r.counts().faults, 1, "{name}");
        assert!(b.r.faults()[0].contains(says), "{name}: {:?}", b.r.faults());
    }
}
