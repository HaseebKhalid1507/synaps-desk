//! The desk side's tests (D2a): where it looks; the bucket; the fences; the
//! replay table's lookup, bounds and lifecycles (§3.6), row by row; the UI
//! part's grants, STOP and reads; the audit and its redaction; the waits
//! (§3.5, G2, G4 and G5) and their cancel paths. The control
//! thread against a relay of the test's own is `lane/tests.rs`.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cards_spec::control::frame::{Cmd, DaemonLife, DeskCall, DeskCancel, DeskSeen, EntryState, Failure, Held};
use cards_spec::control::target::Chat;
use cards_spec::control::{
    BootTag, Clock, Code, DeskId, ENTRIES_MAX, ENTRY_MS, Fault, GrantId, LOG_LAST_MAX, Op, PaneId, RelayBoot, RequestId, TabId, Target,
    WAITERS_MAX, WAITING_PER_DESK, WAITING_PER_WINDOW, Why, WindowId,
};
use serde_json::{Map, Value, json};

use super::bucket::Bucket;
use super::fence::Seal;
use super::table::{Arrival, Attach, Failed, Ids, Is, Key, RESERVE_BURST, RESERVE_PER_S, Receipt, Table};
use super::*;

const BOOT: &str = "9c41d2e0";

fn clock(ms: u64) -> Clock {
    Clock { boot: BootTag::parse(BOOT).unwrap(), ms }
}

/// A receipt naming no ids.
fn receipt(rev: u64) -> Receipt {
    Receipt { rev, ..Receipt::default() }
}

pub(super) fn rid(n: u16) -> RequestId {
    let mut r = [0u8; 16];
    r[..2].copy_from_slice(&n.to_be_bytes());
    r[15] = 1;
    RequestId::mint(clock(1_000 + u64::from(n)), r)
}

fn w(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn g(n: u8) -> GrantId {
    GrantId::mint([n; 8])
}

fn op(n: u64) -> Op {
    Op::of("pane.split", &Map::new(), Some(n), &Target::default())
}

fn code(a: &Arrival) -> (Code, Option<Why>) {
    match a {
        Arrival::Refuse(f) => (f.fault.code(), f.fault.why()),
        other => panic!("not refused: {other:?}"),
    }
}

// ---- where it looks ----

#[cfg(unix)]
#[test]
fn it_looks_in_pages_order_and_no_other() {
    let run = Path::new("/run/u");
    let at = |local, flag, env| candidate(local, run, None, flag, env);
    assert_eq!(at(true, Some("/f.sock"), Some("/e.sock")), Some(("/f.sock".into(), Via::Flag)));
    assert_eq!(at(true, None, Some("/e.sock")), Some((run.join("synaps-desk-control.sock"), Via::RunDir)), "local: the env is never read");
    assert_eq!(at(false, None, Some("/e.sock")), Some(("/e.sock".into(), Via::Env)));
    assert_eq!(at(false, None, None), None, "remote with no forward: none, never this machine's own");
    assert_eq!(at(false, Some("  "), Some(" ")), None, "blank is not given");
    assert_eq!(socket_file(run, Some("work")), run.join("synaps-desk-control-work.sock"));
    assert_eq!(socket_file(run, Some("")), run.join("synaps-desk-control.sock"));
}

/// Windows has no lane before D6: nowhere to look, whatever is given.
#[cfg(not(unix))]
#[test]
fn off_unix_it_looks_nowhere() {
    let run = Path::new("C:/run");
    for local in [true, false] {
        assert_eq!(candidate(local, run, None, Some("/f.sock"), Some("/e.sock")), None);
    }
}

// ---- the bucket ----

#[test]
fn a_bucket_bursts_then_refills_at_its_rate() {
    let mut b = Bucket::new(3, 2);
    for _ in 0..3 {
        assert_eq!(b.take(0), Ok(()));
    }
    assert_eq!(b.take(0), Err(500), "2 a second: one in 500 ms");
    assert_eq!(b.take(499), Err(1));
    assert_eq!(b.take(500), Ok(()));
    assert_eq!(b.take(500), Err(500));
    assert_eq!(b.take(10_000), Ok(()), "refilled to its burst, no more");
    assert_eq!(b.take(10_000), Ok(()));
    assert_eq!(b.take(10_000), Ok(()));
    assert_eq!(b.take(10_000), Err(500));
    assert_eq!(b.take(9_000), Err(500), "a clock that steps back refills nothing");
}

// ---- the fences ----

#[test]
fn a_seal_holds_until_its_grant_or_the_epoch_moves() {
    let f = Fences::new();
    assert_eq!(f.grant(w(1)), None);
    f.set(w(1), Some(5));
    let seal = Seal { window: w(1), grant: 5, epoch: 0 };
    assert_eq!(f.check(&seal), Ok(()));
    f.set(w(1), Some(6));
    assert_eq!(f.check(&seal), Err(Why::GrantEnded), "switched off and on: another grant");
    f.set(w(1), None);
    assert_eq!(f.check(&seal), Err(Why::GrantEnded));
    f.set(w(1), Some(5));
    f.stop();
    assert_eq!((f.epoch(), f.grant(w(1))), (1, None));
    assert_eq!(f.check(&seal), Err(Why::Stopped), "STOP moved the epoch");
    assert_eq!(f.check(&Seal { epoch: 1, ..seal }), Err(Why::GrantEnded));
    f.set(w(9), Some(1));
    assert_eq!(f.grant(w(9)), None, "past the windows a summary holds: no slot");
    f.set(w(8), Some(1));
    assert_eq!(f.grant(w(8)), Some(1));
}

// ---- the replay table ----

const OFF: Option<GrantId> = None;

fn reserve(t: &mut Table, at: u64, n: u16, o: Op, live: Option<GrantId>) -> Arrival {
    t.arrive(at, &rid(n), o, w(1), g(1), live, at + 5_000)
}

#[test]
fn nothing_found_reserves_under_a_live_grant_and_dies_under_another() {
    let mut t = Table::new();
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
    let e = *t.get(&rid(1)).unwrap();
    assert_eq!((e.is, e.waiters, e.grant, e.window, e.deadline_ms, e.expires_ms), (Is::Waiting, 1, g(1), w(1), 5_000, ENTRY_MS));
    // The relay pinned g1; the window's grant is g2, or none.
    for (n, live) in [(2, Some(g(2))), (3, OFF)] {
        let a = reserve(&mut t, 0, n, op(1), live);
        assert_eq!(code(&a), (Code::Cancelled, Some(Why::GrantEnded)));
        assert_eq!(t.get(&rid(n)).unwrap().is, Is::Dead(Why::GrantEnded, None), "the entry is made terminal");
    }
}

#[test]
fn a_waiting_entry_is_joined_by_its_own_op_alone() {
    let mut t = Table::new();
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
    assert_eq!(code(&reserve(&mut t, 10, 1, op(2), Some(g(1)))), (Code::Conflict, None));
    assert_eq!(t.arrive(10, &rid(1), op(1), w(1), g(1), Some(g(1)), 9_000), Arrival::Joined);
    assert_eq!(t.arrive(10, &rid(1), op(1), w(1), g(1), Some(g(1)), 7_000), Arrival::Joined);
    let e = t.get(&rid(1)).unwrap();
    assert_eq!((e.waiters, e.deadline_ms), (3, 9_000), "the entry's deadline is its latest waiter's");
    for _ in 3..WAITERS_MAX {
        assert_eq!(reserve(&mut t, 10, 1, op(1), Some(g(1))), Arrival::Joined);
    }
    assert_eq!(t.get(&rid(1)).unwrap().waiters as usize, WAITERS_MAX);
    assert_eq!(code(&reserve(&mut t, 10, 1, op(1), Some(g(1)))), (Code::Overloaded, None), "8 waiters an entry");
    assert_eq!(t.get(&rid(1)).unwrap().waiters as usize, WAITERS_MAX);
}

/// One entry under g1, put in `is` the ways the desk puts it there.
fn made(is: Is) -> Table {
    let mut t = Table::new();
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
    match is {
        Is::Waiting => {}
        Is::Cancelled(why) => assert!(t.leave(&rid(1), why)),
        Is::Dead(why, before) => {
            if let Some(f) = before {
                t.settle(&rid(1), Is::Refused(f));
            }
            t.end(Some(g(1)), why);
        }
        other => t.settle(&rid(1), other),
    }
    assert_eq!(t.get(&rid(1)).unwrap().is, is, "made as asked");
    t
}

/// Each state a found entry can be in, and what the same op and another
/// get, with the window's grant live, another, and none (§3.6's table).
#[test]
fn the_lookup_table_row_by_row() {
    let busy = Fault::with(Code::Busy, Why::NeedsYou);
    let receipt = receipt(41);
    let states = [
        Is::Refused(busy),
        Is::Cancelled(Why::Deadline),
        Is::Cancelled(Why::Disconnected),
        Is::Committed(receipt),
        Is::Dead(Why::Stopped, Some(busy)),
        Is::Dead(Why::GrantEnded, None),
    ];
    for was in states {
        for live in [Some(g(1)), Some(g(2)), OFF] {
            let mut t = made(was);
            assert_eq!(code(&reserve(&mut t, 1, 1, op(2), live)), (Code::Conflict, None), "{was:?} {live:?}: another op");
            assert_eq!(t.get(&rid(1)).unwrap().is, was, "a conflict changes nothing");
            let a = reserve(&mut t, 1, 1, op(1), live);
            let now = t.get(&rid(1)).unwrap().is;
            match was {
                Is::Refused(_) | Is::Cancelled(_) if live == Some(g(1)) => {
                    assert_eq!((a, now), (Arrival::Run, Is::Waiting), "{was:?}: judged afresh");
                }
                Is::Refused(_) | Is::Cancelled(_) => {
                    let before = match was {
                        Is::Refused(f) => f,
                        Is::Cancelled(why) => Fault::with(Code::Cancelled, why),
                        _ => unreachable!(),
                    };
                    let Arrival::Refuse(f) = &a else { panic!("{a:?}") };
                    assert_eq!((f.fault.code(), f.fault.why()), (Code::Cancelled, Some(Why::GrantEnded)), "{was:?} {live:?}");
                    assert_eq!(f.extra["detail"], json!({ "outcome": before.to_string() }));
                    assert_eq!(now, Is::Dead(Why::GrantEnded, Some(before)));
                }
                Is::Committed(r) => assert_eq!((a, now), (Arrival::Replay(r), was), "replayed, live or not"),
                Is::Dead(why, before) => {
                    let Arrival::Refuse(f) = &a else { panic!("{a:?}") };
                    assert_eq!((f.fault.code(), f.fault.why()), (Code::Cancelled, Some(why)), "dead again, live or not");
                    assert_eq!(f.extra.get("detail").cloned(), before.map(|b| json!({ "outcome": b.to_string() })));
                    assert_eq!(now, was);
                }
                Is::Waiting => unreachable!(),
            }
        }
    }
    assert_eq!(Fault::with(Code::Busy, Why::NeedsYou).to_string(), "busy: needs_you", "detail.outcome's spelling");
}

#[test]
fn the_cap_refuses_a_new_id_with_no_entry() {
    let mut t = Table::new();
    let e = table::Entry {
        op: op(1),
        grant: g(1),
        window: w(1),
        is: Is::Refused(Fault::with(Code::Busy, Why::NeedsYou)),
        waiters: 0,
        deadline_ms: 0,
        expires_ms: u64::MAX,
        stops: 0,
    };
    t.fill(ENTRIES_MAX - 1, e);
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run, "one under the cap");
    assert_eq!(t.len(), ENTRIES_MAX);
    assert_eq!(code(&reserve(&mut t, 0, 2, op(1), Some(g(1)))), (Code::Overloaded, None));
    assert_eq!(code(&reserve(&mut t, 0, 3, op(1), None)), (Code::Overloaded, None), "not even a Dead one");
    assert_eq!(t.len(), ENTRIES_MAX);
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Joined, "a held id is still found");
}

/// Family 1 (§6), the table at its maximum rate: new ids arrive faster than
/// the bucket's 2 a second, for longer than an entry lives (seeded: gaps of
/// 1 to 99 ms, a retry of a held id now and then, outcomes of every kind).
/// The table holds at most 20 + 2 × 1,020 = 2,060 entries at once (§3.6),
/// comes within 2 % of that, and never reaches its cap: no new id is ever
/// `overloaded`.
#[test]
fn the_table_at_its_maximum_rate_never_fills() {
    let mut seed: u64 = 0x5eed_f1f1;
    let mut next = move |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let id = |n: u32| {
        let mut r = [0u8; 16];
        r[..4].copy_from_slice(&n.to_be_bytes());
        r[15] = 1;
        RequestId::mint(clock(1_000), r)
    };
    let bound = RESERVE_BURST as usize + RESERVE_PER_S as usize * (ENTRY_MS / 1_000) as usize;
    assert_eq!(bound, 2_060);
    assert!(bound < ENTRIES_MAX);
    let mut t = Table::new();
    let (mut at, mut n, mut most, mut limited) = (0u64, 0u32, 0usize, 0u32);
    // The ids holding entries, newest last: a retry is of one of the last
    // hundred, reserved within the last minute or so, so still held.
    let mut held: Vec<u32> = Vec::new();
    while at < ENTRY_MS + 3 * 60_000 {
        at += 1 + next(99);
        let fresh = held.is_empty() || next(10) != 0;
        let k = if fresh {
            n += 1;
            n
        } else {
            held[held.len() - 1 - next(held.len().min(100) as u64) as usize]
        };
        match t.arrive(at, &id(k), op(1), w(1), g(1), Some(g(1)), at + 5_000) {
            Arrival::Run => {
                if fresh {
                    held.push(k);
                }
                let is = match next(3) {
                    0 => Is::Committed(receipt(1)),
                    1 => Is::Refused(Fault::with(Code::Busy, Why::NeedsYou)),
                    _ => Is::Cancelled(Why::Deadline),
                };
                t.settle(&id(k), is);
            }
            Arrival::Refuse(f) => {
                assert_eq!(f.fault, Fault::plain(Code::RateLimited), "at {at} ms, id {k}: {}", f.message);
                assert!(fresh, "a held id is found, never charged");
                limited += 1;
            }
            Arrival::Replay(_) => assert!(!fresh),
            Arrival::Joined => panic!("nothing waits past its turn here"),
        }
        most = most.max(t.len());
    }
    assert!(most <= bound, "{most} entries at once: over §3.6's {bound}");
    assert!(most >= bound * 98 / 100, "{most}: not driven at the bucket's rate");
    assert!(limited > 0, "faster than the bucket: some new ids wait their turn");
}

#[test]
fn new_ids_are_charged_to_the_reservation_bucket_alone() {
    let mut t = Table::new();
    for n in 0..table::RESERVE_BURST as u16 {
        assert_eq!(reserve(&mut t, 0, n, op(1), None), Arrival::Refuse(table::dead(Why::GrantEnded, None)), "Dead ones are charged too");
    }
    let a = reserve(&mut t, 0, 100, op(1), Some(g(1)));
    assert_eq!(code(&a), (Code::RateLimited, None));
    let Arrival::Refuse(f) = &a else { unreachable!() };
    assert_eq!(f.extra["retry_ms"], json!(500));
    assert!(t.get(&rid(100)).is_none(), "no entry");
    assert_eq!(code(&reserve(&mut t, 0, 0, op(2), Some(g(1)))), (Code::Conflict, None), "a found id costs nothing");
    let a = reserve(&mut t, 499, 101, op(1), None);
    let Arrival::Refuse(f) = &a else { panic!("{a:?}") };
    assert_eq!((f.fault.code(), f.extra["retry_ms"].clone()), (Code::RateLimited, json!(1)), "1 ms short");
    assert_eq!(reserve(&mut t, 500, 101, op(1), None), Arrival::Refuse(table::dead(Why::GrantEnded, None)), "2 a second");
    assert_eq!(code(&reserve(&mut t, 500, 102, op(1), None)), (Code::RateLimited, None));
}

#[test]
fn waiting_is_bounded_per_window_and_per_desk() {
    let mut t = Table::new();
    let mut at = 0;
    let mut n = 0u16;
    let mut next = |t: &mut Table, win: u64| {
        n += 1;
        at += 500;
        t.arrive(at, &rid(n), op(1), w(win), g(win as u8), Some(g(win as u8)), at + 60_000)
    };
    for _ in 0..WAITING_PER_WINDOW {
        assert_eq!(next(&mut t, 1), Arrival::Run);
    }
    assert_eq!(code(&next(&mut t, 1)), (Code::Overloaded, None), "8 a window");
    assert_eq!(t.len(), WAITING_PER_WINDOW, "and no entry for it");
    for win in 2..=4 {
        for _ in 0..WAITING_PER_WINDOW {
            assert_eq!(next(&mut t, win), Arrival::Run);
        }
    }
    assert_eq!(t.len(), WAITING_PER_DESK);
    assert_eq!(code(&next(&mut t, 5)), (Code::Overloaded, None), "32 a desk");
    // A refused entry waits again only with room.
    let held = rid(1);
    t.settle(&held, Is::Refused(Fault::with(Code::Busy, Why::NeedsYou)));
    assert_eq!(t.arrive(at, &rid(1_000), op(1), w(5), g(5), Some(g(5)), at), Arrival::Run, "room again: one left");
    assert_eq!(code(&t.arrive(at, &held, op(1), w(1), g(1), Some(g(1)), at)), (Code::Overloaded, None));
    assert_eq!(t.get(&held).unwrap().is, Is::Refused(Fault::with(Code::Busy, Why::NeedsYou)), "left as it was");
}

#[test]
fn entries_live_h_plus_two_minutes_from_reservation() {
    let mut t = Table::new();
    assert_eq!(t.next_expiry(), None, "none while empty: no timer");
    assert_eq!(reserve(&mut t, 1_000, 1, op(1), Some(g(1))), Arrival::Run);
    assert_eq!(reserve(&mut t, 2_000, 2, op(1), None), Arrival::Refuse(table::dead(Why::GrantEnded, None)));
    assert_eq!(t.next_expiry(), Some(1_000 + ENTRY_MS));
    t.expire(1_000 + ENTRY_MS - 1);
    assert_eq!(t.len(), 2);
    t.expire(1_000 + ENTRY_MS);
    assert!(t.get(&rid(1)).is_none());
    assert_eq!(t.next_expiry(), Some(2_000 + ENTRY_MS));
    // A lookup expires first: a gone id is new again.
    assert_eq!(reserve(&mut t, 2_000 + ENTRY_MS, 2, op(1), Some(g(1))), Arrival::Run);
}

#[test]
fn a_grant_ending_kills_its_waiting_and_refused_entries_alone() {
    let busy = Fault::with(Code::Busy, Why::Gesture);
    let mut t = Table::new();
    let mut at = 0;
    let mut put = |t: &mut Table, n: u16, grant: u8, is: Option<Is>| {
        at += 500;
        assert_eq!(t.arrive(at, &rid(n), op(1), w(1), g(grant), Some(g(grant)), at), Arrival::Run);
        if let Some(is) = is {
            t.settle(&rid(n), is);
        }
    };
    put(&mut t, 1, 1, None);
    put(&mut t, 2, 1, Some(Is::Refused(busy)));
    put(&mut t, 3, 1, Some(Is::Committed(receipt(3))));
    put(&mut t, 4, 1, Some(Is::Cancelled(Why::Deadline)));
    put(&mut t, 5, 2, None);
    t.end(Some(g(1)), Why::GrantEnded);
    let is = |t: &Table, n| t.get(&rid(n)).unwrap().is;
    assert_eq!(is(&t, 1), Is::Dead(Why::GrantEnded, None));
    assert_eq!(is(&t, 2), Is::Dead(Why::GrantEnded, Some(busy)));
    assert_eq!(is(&t, 3), Is::Committed(receipt(3)), "committed stays committed");
    assert_eq!(is(&t, 4), Is::Cancelled(Why::Deadline), "dies at its next lookup");
    assert_eq!(is(&t, 5), Is::Waiting, "another grant's");
    assert_eq!(t.get(&rid(1)).unwrap().waiters, 0);
    t.end(None, Why::Stopped);
    assert_eq!(is(&t, 5), Is::Dead(Why::Stopped, None), "STOP: every grant");
    assert_eq!(is(&t, 1), Is::Dead(Why::GrantEnded, None), "dead stays as it died");
}

#[test]
fn the_last_waiter_leaving_cancels_and_a_closed_desk_cancels_all() {
    let mut t = Table::new();
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Joined);
    assert!(!t.leave(&rid(1), Why::Disconnected), "one waiter is left: the attempt lives");
    assert_eq!(t.get(&rid(1)).unwrap().is, Is::Waiting);
    assert!(t.leave(&rid(1), Why::Deadline));
    assert_eq!(t.get(&rid(1)).unwrap().is, Is::Cancelled(Why::Deadline));
    assert!(!t.leave(&rid(1), Why::Disconnected), "not Waiting: nothing");
    assert!(!t.leave(&rid(9), Why::Disconnected));
    assert_eq!(reserve(&mut t, 500, 1, op(1), Some(g(1))), Arrival::Run, "retryable");
    assert_eq!(reserve(&mut t, 500, 2, op(1), Some(g(1))), Arrival::Run);
    t.settle(&rid(2), Is::Committed(receipt(1)));
    t.disconnected();
    assert_eq!(t.get(&rid(1)).unwrap().is, Is::Cancelled(Why::Disconnected));
    assert_eq!((t.get(&rid(1)).unwrap().waiters, t.get(&rid(2)).unwrap().is), (0, Is::Committed(receipt(1))));
}

#[test]
fn settling_takes_only_a_plans_outcome_and_only_while_waiting() {
    let mut t = Table::new();
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
    t.settle(&rid(1), Is::Dead(Why::Stopped, None));
    t.settle(&rid(1), Is::Waiting);
    assert_eq!(t.get(&rid(1)).unwrap().is, Is::Waiting);
    t.settle(&rid(1), Is::Refused(Fault::plain(Code::Stale)));
    assert_eq!((t.get(&rid(1)).unwrap().is, t.get(&rid(1)).unwrap().waiters), (Is::Refused(Fault::plain(Code::Stale)), 0));
    t.settle(&rid(1), Is::Committed(receipt(1)));
    assert_eq!(t.get(&rid(1)).unwrap().is, Is::Refused(Fault::plain(Code::Stale)), "an outcome is kept");
}

#[test]
fn seen_answers_with_the_entrys_state_window_and_grant() {
    let mut t = Table::new();
    assert_eq!(t.held(&rid(1)), None);
    assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
    let states = [
        (Is::Waiting, EntryState::Waiting),
        (Is::Refused(Fault::with(Code::Busy, Why::NeedsYou)), EntryState::Refused),
        (Is::Committed(receipt(1)), EntryState::Committed),
        (Is::Cancelled(Why::Deadline), EntryState::Cancelled),
        (Is::Dead(Why::Stopped, None), EntryState::Dead),
    ];
    for (is, state) in states {
        let mut t = Table::new();
        assert_eq!(reserve(&mut t, 0, 1, op(1), Some(g(1))), Arrival::Run);
        match is {
            Is::Dead(..) => t.end(None, Why::Stopped),
            Is::Waiting => {}
            other => t.settle(&rid(1), other),
        }
        assert_eq!(t.held(&rid(1)), Some(Held { is: state, window: w(1), grant: g(1) }));
    }
}

#[test]
fn a_key_is_the_ids_whole_text() {
    let a = RequestId::parse("r1-9c41d2e0-5-0000000000000000ffffffffffffffff").unwrap();
    let b = RequestId::parse("r1-9c41d2e0-5-ffffffffffffffff").unwrap();
    let c = RequestId::parse("r1-9c41d2e1-5-ffffffffffffffff").unwrap();
    let d = RequestId::parse("r1-9c41d2e0-6-ffffffffffffffff").unwrap();
    let keys = [Key::of(&a), Key::of(&b), Key::of(&c), Key::of(&d)];
    for (i, x) in keys.iter().enumerate() {
        for (j, y) in keys.iter().enumerate() {
            assert_eq!(x == y, i == j, "{i} {j}");
        }
    }
    assert_eq!(Key::of(&b), Key::of(&RequestId::parse("r1-9c41d2e0-5-ffffffffffffffff").unwrap()));
    assert!(std::mem::size_of::<table::Entry>() + std::mem::size_of::<Key>() <= 256, "a fixed record of 256 B at most");
}

// ---- the UI part ----

struct Fake {
    state: Value,
}

impl Reads for Fake {
    fn known(&self, cmd: &str) -> Known {
        match cmd {
            "pane.split" | "tab.show" => Known::Agent,
            "chat.send" => Known::UserOnly,
            _ => Known::Unknown,
        }
    }

    fn rev(&mut self, _: WindowId) -> u64 {
        7
    }

    fn state(&self, _: WindowId, args: &Map<String, Value>) -> Result<Value, Failure> {
        match args.is_empty() {
            true => Ok(self.state.clone()),
            false => Err(Failure::new(Fault::plain(Code::BadParams), "no args here")),
        }
    }

    fn commands(&self, _: WindowId, all: bool) -> Value {
        json!({ "all": all })
    }

    fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
        cmd == "pane.split" && arg == "side" && value == "right"
    }
}

const SENTINEL: &str = "SENTINEL-7f3a";

fn fake() -> Fake {
    Fake { state: json!({ "panes": [] }) }
}

fn life() -> DaemonLife {
    DaemonLife { boot_id: "b-1".into(), generation: 2, pid: 41 }
}

fn me() -> DeskId {
    DeskId::mint([7; 16])
}

fn relay() -> RelayBoot {
    RelayBoot::mint([3; 16])
}

struct D {
    d: Desk,
    base: Instant,
    at: u64,
}

impl D {
    fn new() -> D {
        let base = Instant::now();
        D { d: Desk::new(me(), life(), Arc::new(Fences::new()), base), base, at: 0 }
    }

    fn now(&mut self) -> Instant {
        self.at += 500;
        self.base + Duration::from_millis(self.at)
    }

    fn call(&mut self, n: u16, cmd: &str, args: Value, grant: GrantId) -> Reply {
        let call = DeskCall {
            request_id: rid(n),
            target: None,
            cmd: Cmd::parse(cmd).unwrap(),
            args: args.as_object().unwrap().clone(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 5_000,
            window: w(1),
            grant,
            peer_pid: Some(4242),
        };
        let now = self.now();
        self.d
            .turn(now, ToDesk::Call { conn: 3, id: u64::from(n), call: Box::new(call), relay_boot: relay(), at: now }, &mut fake())
            .expect("a call is answered")
    }
}

pub(super) fn err(r: &Reply) -> (Code, Option<Why>) {
    let f = r.outcome.as_ref().expect_err("refused");
    (f.fault.code(), f.fault.why())
}

#[test]
fn a_read_under_any_is_answered_whole_and_sealed() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [9; 8]).unwrap();
    assert_eq!(grant, GrantId::mint([9; 8]));
    assert_eq!(d.d.fences().grant(w(1)), Some(u64::from_le_bytes([9; 8])));
    let r = d.call(1, "state", json!({}), grant);
    assert_eq!((r.conn, r.id), (3, 1));
    assert_eq!(
        r.outcome.clone().unwrap(),
        json!({
            "request_id": rid(1), "target": { "desk": me(), "window": "w1" }, "rev": 7, "result": { "panes": [] },
            "subject": "any", "grant": grant,
            "life": { "daemon": { "boot_id": "b-1", "generation": 2, "pid": 41 }, "relay_boot": relay(), "desk_epoch": 0 },
        })
    );
    let seal = r.seal.unwrap();
    assert_eq!(seal, Seal { window: w(1), grant: u64::from_le_bytes([9; 8]), epoch: 0 });
    assert_eq!(d.d.fences().check(&seal), Ok(()));
    assert!(d.d.table().is_empty(), "reads are never reserved");
    let r = d.call(2, "commands", json!({ "all": "true" }), grant);
    assert_eq!(r.outcome.unwrap()["result"], json!({ "all": true }));
    let r = d.call(3, "commands", json!({}), grant);
    assert_eq!(r.outcome.unwrap()["result"], json!({ "all": false }));
}

#[test]
fn a_read_needs_the_windows_live_grant() {
    let mut d = D::new();
    let r = d.call(1, "state", json!({}), g(1));
    assert_eq!(err(&r), (Code::NotAllowed, Some(Why::Off)));
    assert_eq!(r.seal, None);
    let old = d.d.enable(w(1), [1; 8]).unwrap();
    d.d.disable(w(1));
    let new = d.d.enable(w(1), [2; 8]).unwrap();
    assert_ne!(old, new, "each enabling mints its own");
    assert_eq!(err(&d.call(2, "state", json!({}), old)), (Code::NotAllowed, Some(Why::GrantEnded)));
    assert!(d.call(3, "state", json!({}), new).outcome.is_ok());
}

/// Tests' handle on a desk's own table (`Desk::table_mut`, the window's
/// STOP-with-every-queue-full trace's): what it fills is the desk's.
#[test]
fn a_desks_own_table_is_the_one_filled() {
    let mut d = Desk::new(me(), life(), Arc::new(Fences::new()), Instant::now());
    let gr = d.enable(w(1), [1; 8]).unwrap();
    let e = table::Entry {
        op: op(1),
        grant: gr,
        window: w(1),
        is: Is::Refused(Fault::plain(Code::NotFound)),
        waiters: 0,
        deadline_ms: 0,
        expires_ms: u64::MAX,
        stops: 0,
    };
    d.table_mut().fill(ENTRIES_MAX, e);
    assert_eq!(d.table().len(), ENTRIES_MAX);
}

#[test]
fn stop_ends_every_grant_and_moves_the_epoch() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let other = d.d.enable(w(2), [2; 8]).unwrap();
    let r = d.call(1, "state", json!({}), grant);
    let seal = r.seal.unwrap();
    d.d.stop();
    assert_eq!((d.d.epoch(), d.d.grant(w(1)), d.d.grant(w(2)), d.d.any()), (1, None, None, false));
    assert_eq!(d.d.fences().check(&seal), Err(Why::Stopped), "the read built before STOP is dropped at the write");
    let again = d.d.enable(w(1), [1; 8]).unwrap();
    assert_eq!(again, grant, "the same random bytes mint the same text; the epoch still tells them apart");
    assert_eq!(d.d.fences().check(&seal), Err(Why::Stopped));
    let r = d.call(2, "state", json!({}), again);
    assert_eq!(r.outcome.unwrap()["life"]["desk_epoch"], json!(1));
    d.d.stop();
    assert_eq!(d.d.epoch(), 2, "each STOP moves it");
    let _ = other;
}

#[test]
fn enabling_is_idempotent_and_a_grant_is_never_zero() {
    let mut d = D::new();
    assert!(!d.d.any());
    let gz = d.d.enable(w(1), [0; 8]).unwrap();
    assert_ne!(d.d.fences().grant(w(1)), None, "an all-zero draw still stores a grant");
    assert_eq!(d.d.enable(w(1), [5; 8]), Some(gz), "already on: its grant");
    assert!(d.d.any());
    assert_eq!(d.d.enable(w(9), [5; 8]), None, "no such window");
    d.d.disable(w(9));
    d.d.disable(w(1));
    assert!(!d.d.any());
    assert_eq!(d.d.fences().grant(w(1)), None);
}

#[test]
fn a_verb_is_reserved_then_refused_in_this_phase() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let r = d.call(1, "pane.split", json!({ "side": "right" }), grant);
    assert_eq!(err(&r), (Code::Unsupported, Some(Why::Phase)));
    assert_eq!(r.seal, None);
    let e = *d.d.table().get(&rid(1)).unwrap();
    assert_eq!((e.is, e.grant, e.window), (Is::Refused(Fault::with(Code::Unsupported, Why::Phase)), grant, w(1)));
    // The same call is judged afresh; another under the id conflicts.
    assert_eq!(err(&d.call(1, "pane.split", json!({ "side": "right" }), grant)), (Code::Unsupported, Some(Why::Phase)));
    assert_eq!(err(&d.call(1, "pane.split", json!({ "side": "down" }), grant)), (Code::Conflict, None));
    assert_eq!(d.d.table().len(), 1);
    // STOP: dead, with what it said before; never run under a new grant.
    d.d.stop();
    let grant = d.d.enable(w(1), [2; 8]).unwrap();
    let r = d.call(1, "pane.split", json!({ "side": "right" }), grant);
    assert_eq!(err(&r), (Code::Cancelled, Some(Why::Stopped)));
    assert_eq!(r.outcome.unwrap_err().extra["detail"], json!({ "outcome": "unsupported: phase" }));
}

#[test]
fn switching_off_kills_that_windows_entries() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let _ = d.call(1, "pane.split", json!({}), grant);
    d.d.disable(w(1));
    assert_eq!(d.d.table().get(&rid(1)).unwrap().is, Is::Dead(Why::GrantEnded, Some(Fault::with(Code::Unsupported, Why::Phase))));
}

#[test]
fn an_id_pinned_under_a_grant_that_isnt_live_never_runs() {
    let mut d = D::new();
    let _live = d.d.enable(w(1), [1; 8]).unwrap();
    let r = d.call(1, "pane.split", json!({}), g(9));
    assert_eq!(err(&r), (Code::Cancelled, Some(Why::GrantEnded)));
    assert_eq!(d.d.table().get(&rid(1)).unwrap().is, Is::Dead(Why::GrantEnded, None), "made terminal");
    let r = d.call(2, "pane.split", json!({}), g(9));
    assert_eq!(err(&r), (Code::Cancelled, Some(Why::GrantEnded)), "the window Off: the same");
}

#[test]
fn user_only_and_unknown_commands_are_refused_before_reservation() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    assert_eq!(err(&d.call(1, "chat.send", json!({ "text": SENTINEL }), grant)), (Code::NotAllowed, Some(Why::UserOnly)));
    assert_eq!(err(&d.call(2, "pane.melt", json!({}), grant)), (Code::BadParams, None));
    assert!(d.d.table().is_empty());
}

#[test]
fn seen_is_answered_from_the_table() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let _ = d.call(1, "pane.split", json!({}), grant);
    let now = d.now();
    let seen = |n| ToDesk::Seen { conn: 3, id: 77, seen: DeskSeen { request_id: rid(n) } };
    let r = d.d.turn(now, seen(1), &mut fake()).unwrap();
    assert_eq!((r.conn, r.id, r.seal), (3, 77, None));
    assert_eq!(r.outcome.unwrap(), json!({ "state": { "is": "refused", "window": "w1", "grant": grant } }));
    assert_eq!(d.d.turn(now, seen(2), &mut fake()).unwrap().outcome.unwrap(), json!({}));
    // A cancel or a closed connection finds nothing Waiting here.
    assert_eq!(d.d.turn(now, ToDesk::Cancel { conn: 3, cancel: DeskCancel { request_id: rid(1), call: 1 } }, &mut fake()), None);
    assert_eq!(d.d.turn(now, ToDesk::Closed { conn: 3 }, &mut fake()), None);
    assert_eq!(d.d.table().get(&rid(1)).unwrap().is, Is::Refused(Fault::with(Code::Unsupported, Why::Phase)));
}

#[test]
fn tick_expires_entries_and_names_the_next_expiry() {
    let mut d = D::new();
    assert_eq!(d.d.tick(d.base), None, "nothing held: no timer");
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let _ = d.call(1, "pane.split", json!({}), grant);
    let due = d.base + Duration::from_millis(500 + ENTRY_MS);
    assert_eq!(d.d.tick(d.base), Some(due));
    assert_eq!(d.d.tick(due - Duration::from_millis(1)), Some(due));
    assert_eq!(d.d.tick(due), None);
    assert!(d.d.table().is_empty());
}

#[test]
fn the_summary_names_each_window_with_any_and_hides_the_rest() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let chats = |names: &[&str]| names.iter().map(|n| Chat::parse(n).unwrap()).collect::<Vec<_>>();
    let s = d.d.summary(&[(w(1), chats(&["zero-1", "zero-2"])), (w(2), chats(&["secret-plans"]))]);
    assert_eq!(
        serde_json::to_value(&s).unwrap(),
        json!({ "windows": [
            { "id": "w1", "any": true, "grant": grant, "showing": ["zero-1", "zero-2"] },
            { "id": "w2", "any": false, "showing": [] },
        ] })
    );
    assert!(cards_spec::control::frame::Check::check(&s).is_ok(), "as the relay checks it");
    let many: Vec<String> = (0..20).map(|i| format!("c{i}")).collect();
    let names: Vec<&str> = many.iter().map(String::as_str).collect();
    let s = d.d.summary(&[(w(1), chats(&names))]);
    assert_eq!(s.windows[0].showing.len(), cards_spec::control::frame::SHOWING_MAX);
    assert!(cards_spec::control::frame::Check::check(&s).is_ok());
}

// ---- the audit and `log` ----

#[test]
fn every_call_is_audited_and_log_reads_the_windows_lines() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let _ = d.call(1, "pane.split", json!({ "side": "right", "chat": SENTINEL, "pane": "p3" }), grant);
    let _ = d.call(2, "chat.send", json!({ "text": SENTINEL, "WEIRD key": 1 }), grant);
    let _ = d.call(3, "state", json!({}), grant);
    let r = d.call(4, "log", json!({}), grant);
    let all = r.outcome.unwrap()["result"].clone();
    let text = all.to_string();
    assert!(!text.contains(SENTINEL), "free text never leaves: {text}");
    let entries = all["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "newest last, the log read not yet in it");
    assert_eq!(
        entries[0],
        json!({
            "at_ms": 500, "window": "w1", "grant": grant, "epoch": 0, "request_id": rid(1), "subject": "any",
            "caller": "caller not authenticated; connection pid 4242", "cmd": "pane.split",
            "args": { "chat": { "len": SENTINEL.len() }, "pane": "p3", "side": "right" },
            "outcome": "unsupported: phase",
        })
    );
    assert_eq!(entries[1]["args"], json!({ "text": { "len": SENTINEL.len() }, "_more": 1 }));
    assert_eq!(entries[1]["outcome"], json!("not_allowed: user_only"));
    assert_eq!((entries[2]["outcome"].clone(), entries[2]["rev"].clone()), (json!("ok"), json!(7)));
    let r = d.call(5, "log", json!({ "last": "2" }), grant);
    let e = r.outcome.unwrap()["result"]["entries"].clone();
    assert_eq!(e.as_array().unwrap().iter().map(|l| l["request_id"].clone()).collect::<Vec<_>>(), vec![json!(rid(3)), json!(rid(4))]);
    let r = d.call(6, "log", json!({ "request_id": rid(1).as_str(), "last": 200 }), grant);
    let e = r.outcome.unwrap()["result"]["entries"].clone();
    assert_eq!(e.as_array().unwrap().len(), 1);
    assert_eq!(e[0]["request_id"], json!(rid(1)));
    for bad in
        [json!({ "last": 0 }), json!({ "last": 201 }), json!({ "last": "x" }), json!({ "request_id": "nope" }), json!({ "query": "x" })]
    {
        assert_eq!(err(&d.call(7, "log", bad.clone(), grant)), (Code::BadParams, None), "{bad}");
    }
    assert_eq!(err(&d.call(8, "commands", json!({ "all": 3 }), grant)), (Code::BadParams, None));
    assert_eq!(err(&d.call(9, "state", json!({ "x": 1 }), grant)), (Code::BadParams, None), "state's own check");
    // Another window's lines aren't this one's.
    let other = d.d.enable(w(2), [2; 8]).unwrap();
    let call = DeskCall {
        request_id: rid(10),
        target: None,
        cmd: Cmd::parse("log").unwrap(),
        args: Map::new(),
        if_rev: None,
        wait_ms: 0,
        deadline_ms: 1_000,
        window: w(2),
        grant: other,
        peer_pid: None,
    };
    let now = d.now();
    let r = d.d.turn(now, ToDesk::Call { conn: 3, id: 10, call: Box::new(call), relay_boot: relay(), at: now }, &mut fake()).unwrap();
    assert_eq!(r.outcome.unwrap()["result"], json!({ "entries": [] }));
}

#[test]
fn the_ring_keeps_the_last_512_lines() {
    let mut a = audit::Audit::new();
    assert!(a.is_empty());
    for n in 0..(audit::RING as u16 + 3) {
        a.push(audit::Line {
            at_ms: u64::from(n),
            window: w(1),
            grant: None,
            epoch: 0,
            request_id: rid(n),
            pid: None,
            cmd: Cmd::parse("state").unwrap(),
            args: json!({}),
            outcome: None,
            replayed: false,
            rev: None,
            landed_after_stop: false,
        });
    }
    assert_eq!(a.len(), audit::RING);
    let all = a.log(w(1), audit::RING, None);
    assert_eq!(all["entries"][0]["at_ms"], json!(3), "the oldest three went");
    assert_eq!(all["entries"][0]["caller"], json!("caller not authenticated"));
    // The audit file's view: every line ever pushed is counted, and those
    // after what it has are the ring's newest; past the ring, what it holds.
    let at = |seen: u64| a.since(seen).map(|l| l.at_ms).collect::<Vec<_>>();
    assert_eq!(a.pushed(), audit::RING as u64 + 3);
    assert_eq!(at(a.pushed()), Vec::<u64>::new());
    assert_eq!(at(a.pushed() - 2), [audit::RING as u64 + 1, audit::RING as u64 + 2]);
    assert_eq!(at(3).len(), audit::RING);
    assert_eq!((at(0).len(), at(0)[0]), (audit::RING, 3), "lost to the ring: what it holds");
    assert_eq!(at(a.pushed() + 5), Vec::<u64>::new(), "ahead of it: nothing");
}

#[test]
fn redaction_keeps_ids_numbers_and_enum_words_only() {
    let verbatim = |arg: &str, v: &str| arg == "side" && v == "right";
    let args = json!({
        "side": "right", "split": "left", "n": 3, "on": true, "none": null,
        "tab": "t7", "desk": format!("desktop-{}", "a".repeat(32)), "rid": rid(1).as_str(),
        "deep": { "inner": { "x": SENTINEL } }, "list": [SENTINEL, "t1"],
    });
    let r = audit::redact(args.as_object().unwrap(), &verbatim);
    assert_eq!(
        r,
        json!({
            "deep": { "inner": { "len": 1 } }, "desk": format!("desktop-{}", "a".repeat(32)), "list": [{ "len": SENTINEL.len() }, "t1"],
            "n": 3, "none": null, "on": true, "rid": rid(1).as_str(), "side": "right", "_more": 2,
        }),
        "sorted, 8 kept, depth 2"
    );
    let long = "t".repeat(audit::ARG_MAX + 1);
    let r = audit::redact(json!({ "side": long }).as_object().unwrap(), &|_: &str, _: &str| true);
    assert_eq!(r, json!({ "side": { "len": audit::ARG_MAX + 1 } }), "past 256 B: its length");
    let many: Map<String, Value> = (0..20).map(|i| (format!("k{i:02}"), json!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]))).collect();
    let r = audit::redact(&many, &verbatim);
    assert!(r.to_string().len() <= 2_048, "a line's args fit its 2 KiB");
    assert_eq!(r["k00"].as_array().unwrap().len(), audit::ARGS_MAX + 1);
}

/// D2b's seam: the app's `run` plans and commits a reserved verb in the
/// turn; the table keeps what it said. A commit replays its receipt; a
/// refusal is judged afresh, and runs again. `rev` is the view's: it moves
/// with the layout, here at each commit and once by the user's hand.
struct Verbs {
    fake: Fake,
    ran: Vec<String>,
    commit: bool,
    rev: u64,
    revs: usize,
}

impl Reads for Verbs {
    fn known(&self, cmd: &str) -> Known {
        self.fake.known(cmd)
    }

    fn rev(&mut self, _: WindowId) -> u64 {
        self.revs += 1;
        self.rev
    }

    fn state(&self, w: WindowId, args: &Map<String, Value>) -> Result<Value, Failure> {
        self.fake.state(w, args)
    }

    fn commands(&self, w: WindowId, all: bool) -> Value {
        self.fake.commands(w, all)
    }

    fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
        self.fake.verbatim(cmd, arg, value)
    }

    fn run(&mut self, window: WindowId, grant: GrantId, call: &DeskCall) -> Ran {
        self.ran.push(format!("{} {window} {grant}", call.cmd.as_str()));
        match self.commit {
            true => {
                // p1 split: p2 made; the signature after it is the view's.
                self.rev += 1;
                Ran::Committed(Receipt {
                    rev: self.rev,
                    target: Ids::new(PaneId::new(1), None),
                    ids: Ids::new(PaneId::new(2), None),
                    ..Receipt::default()
                })
            }
            false => Ran::Refused(Failure::new(Fault::with(Code::Busy, Why::Gesture), "a drag is under way")),
        }
    }
}

/// A receipt's ids come back as they went into its 16 B, and its result
/// names what the commit made: a pane, a tab, both, or nothing.
#[test]
fn a_receipt_answers_its_ids() {
    let (p, t) = (PaneId::new(4), TabId::new(9));
    for (pane, tab, want) in [
        (None, None, json!({})),
        (p, None, json!({ "pane": "p4" })),
        (None, t, json!({ "tab": "t9" })),
        (p, t, json!({ "pane": "p4", "tab": "t9" })),
    ] {
        let ids = Ids::new(pane, tab);
        assert_eq!((ids.pane(), ids.tab()), (pane, tab));
        assert_eq!(Receipt { rev: 3, ids, ..Receipt::default() }.result(), want);
    }
}

/// D2a-4: `already_open` and `session.open`'s `attach`, each said only
/// when it has something to say; `failed: <why>` in the receipt's fixed
/// words.
#[test]
fn a_receipt_says_already_open_and_its_attach() {
    let ids = Ids::new(PaneId::new(2), TabId::new(5));
    let said = |already_open, attach| Receipt { rev: 3, ids, already_open, attach, ..Receipt::default() }.result();
    assert_eq!(said(true, Attach::None), json!({ "pane": "p2", "tab": "t5", "already_open": true }));
    assert_eq!(said(false, Attach::None), json!({ "pane": "p2", "tab": "t5" }), "nothing to say: nothing said");
    for (attach, word) in [
        (Attach::Pending(7), "pending"),
        (Attach::Landed, "landed"),
        (Attach::Failed(Failed::Moved), "failed: moved"),
        (Attach::Failed(Failed::Superseded), "failed: superseded"),
        (Attach::Failed(Failed::Detached), "failed: detached"),
    ] {
        assert_eq!(said(false, attach), json!({ "pane": "p2", "tab": "t5", "attach": word }), "{attach:?}");
    }
}

/// §3.5, §3.6: `session.open`'s attach is `pending` in its first answer;
/// a replay answers it as it is now. A landing tells only the receipts
/// waiting on its seq, once: committed ones, never a refused entry.
#[test]
fn a_replay_answers_the_attach_as_it_is_now() {
    struct Opens {
        fake: Fake,
        ran: u64,
    }
    impl Reads for Opens {
        fn known(&self, cmd: &str) -> Known {
            match cmd {
                "session.open" => Known::Agent,
                _ => self.fake.known(cmd),
            }
        }
        fn rev(&mut self, _: WindowId) -> u64 {
            9
        }
        fn state(&self, w: WindowId, args: &Map<String, Value>) -> Result<Value, Failure> {
            self.fake.state(w, args)
        }
        fn commands(&self, w: WindowId, all: bool) -> Value {
            self.fake.commands(w, all)
        }
        fn verbatim(&self, _: &str, _: &str, _: &str) -> bool {
            false
        }
        fn run(&mut self, _: WindowId, _: GrantId, call: &DeskCall) -> Ran {
            self.ran += 1;
            // The third call is refused: no receipt, nothing to tell.
            if call.request_id == rid(3) {
                return Ran::Refused(Failure::new(Fault::with(Code::Busy, Why::Gesture), "a drag is under way"));
            }
            // Its attach seq: 40 and on.
            Ran::Committed(Receipt {
                rev: 9,
                target: Ids::new(PaneId::new(2), None),
                ids: Ids::new(PaneId::new(2), TabId::new(4 + self.ran)),
                attach: Attach::Pending(40 + self.ran),
                ..Receipt::default()
            })
        }
    }
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let mut o = Opens { fake: fake(), ran: 0 };
    let send = |d: &mut D, o: &mut Opens, n: u16| {
        let call = DeskCall {
            request_id: rid(n),
            target: None,
            cmd: Cmd::parse("session.open").unwrap(),
            args: Map::new(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 5_000,
            window: w(1),
            grant,
            peer_pid: None,
        };
        let now = d.now();
        let r = d.d.turn(now, ToDesk::Call { conn: 3, id: 1, call: Box::new(call), relay_boot: relay(), at: now }, o).unwrap();
        r.outcome.map(|v| (v["result"]["attach"].clone(), v["replayed"] == json!(true))).map_err(|f| f.fault)
    };
    let attach = |s: &str| Ok((json!(s), false));
    let again = |s: &str| Ok((json!(s), true));
    assert_eq!(send(&mut d, &mut o, 1), attach("pending"), "seq 41");
    assert_eq!(send(&mut d, &mut o, 2), attach("pending"), "seq 42");
    assert_eq!(send(&mut d, &mut o, 3), Err(Fault::with(Code::Busy, Why::Gesture)));
    assert_eq!(send(&mut d, &mut o, 1), again("pending"), "not landed yet");
    let now = d.now();
    assert_eq!(d.d.landed(now, 41, Attach::Landed), 1, "the one receipt waiting on 41");
    assert_eq!(send(&mut d, &mut o, 1), again("landed"));
    assert_eq!(send(&mut d, &mut o, 2), again("pending"), "42 still on its way");
    let now = d.now();
    assert_eq!(d.d.landed(now, 41, Attach::Failed(Failed::Detached)), 0, "decided once");
    assert_eq!(send(&mut d, &mut o, 1), again("landed"));
    let now = d.now();
    assert_eq!(d.d.landed(now, 43, Attach::Landed), 0, "a seq no receipt waits on");
    let now = d.now();
    assert_eq!(d.d.landed(now, 42, Attach::Failed(Failed::Moved)), 1);
    assert_eq!(send(&mut d, &mut o, 2), again("failed: moved"));
    assert_eq!(d.d.table().get(&rid(3)).unwrap().is, Is::Refused(Fault::with(Code::Busy, Why::Gesture)), "untold");
    assert_eq!(o.ran, 3, "a replay never runs");
}

/// §4.5: "After STOP, only four things may happen", one of them "the
/// landing of an attach committed before it ... audited
/// `landed_after_stop`". One line for that landing: the request whose
/// attach it was, `session.open`, its receipt's rev, the epoch STOP moved
/// to, no grant and no caller. Nothing else is audited as a landing: one
/// with the grant live, one after Off (a grant ending, not STOP), a
/// failure after STOP (nothing landed), or a landing of a commit made
/// after the STOP.
#[test]
fn a_landing_after_stop_alone_is_audited() {
    struct Opens {
        fake: Fake,
        seq: u64,
    }
    impl Reads for Opens {
        fn known(&self, cmd: &str) -> Known {
            match cmd {
                "session.open" => Known::Agent,
                _ => self.fake.known(cmd),
            }
        }
        fn rev(&mut self, _: WindowId) -> u64 {
            9
        }
        fn state(&self, w: WindowId, args: &Map<String, Value>) -> Result<Value, Failure> {
            self.fake.state(w, args)
        }
        fn commands(&self, w: WindowId, all: bool) -> Value {
            self.fake.commands(w, all)
        }
        fn verbatim(&self, _: &str, _: &str, _: &str) -> bool {
            false
        }
        fn run(&mut self, _: WindowId, _: GrantId, _: &DeskCall) -> Ran {
            self.seq += 1;
            Ran::Committed(Receipt { rev: 9, attach: Attach::Pending(self.seq), ..Receipt::default() })
        }
    }
    let base = Instant::now();
    let mut d = Desk::new(me(), life(), Arc::new(Fences::new()), base);
    let mut o = Opens { fake: fake(), seq: 40 };
    let mut open = |d: &mut Desk, n: u16, grant: GrantId| {
        let call = DeskCall {
            request_id: rid(n),
            target: None,
            cmd: Cmd::parse("session.open").unwrap(),
            args: Map::new(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 5_000,
            window: w(1),
            grant,
            peer_pid: Some(4242),
        };
        let now = at(base, u64::from(n));
        let r = d.turn(now, ToDesk::Call { conn: 3, id: u64::from(n), call: Box::new(call), relay_boot: relay(), at: now }, &mut o);
        assert!(r.is_some_and(|r| r.outcome.is_ok()), "{n} committed");
    };
    let landings = |d: &Desk| -> Vec<Value> {
        let log = d.audit().log(w(1), 64, None);
        log["entries"].as_array().unwrap().iter().filter(|l| l["outcome"] == "landed_after_stop").cloned().collect()
    };
    let g1 = d.enable(w(1), [1; 8]).unwrap();
    for n in 1..=4 {
        open(&mut d, n, g1);
    }
    assert_eq!(d.landed(at(base, 10), 41, Attach::Landed), 1);
    assert_eq!(landings(&d), Vec::<Value>::new(), "the grant live: not audited");
    d.disable(w(1));
    assert_eq!(d.landed(at(base, 11), 42, Attach::Landed), 1);
    assert_eq!(landings(&d), Vec::<Value>::new(), "after Off: not audited");
    let g2 = d.enable(w(1), [2; 8]).unwrap();
    open(&mut d, 5, g2);
    let epoch = d.epoch();
    d.stop();
    assert_eq!(d.landed(at(base, 12), 43, Attach::Failed(Failed::Detached)), 1);
    assert_eq!(landings(&d), Vec::<Value>::new(), "a failure after STOP: nothing landed");
    assert_eq!(d.landed(at(base, 13), 44, Attach::Landed), 1);
    let one = landings(&d);
    assert_eq!(one.len(), 1, "{one:?}");
    let l = &one[0];
    assert_eq!(
        (&l["request_id"], &l["cmd"], &l["rev"], &l["grant"], &l["epoch"], &l["caller"], &l["args"]),
        (
            &json!(rid(4)),
            &json!("session.open"),
            &json!(9),
            &Value::Null,
            &json!(epoch + 1),
            &json!("caller not authenticated"),
            &json!({})
        ),
        "{l}"
    );
    assert_eq!(d.audit().log(w(1), 64, Some(&rid(4)))["entries"].as_array().unwrap().len(), 2, "the call's line and its landing's");
    // A commit after the STOP (Any on again) lands: not after STOP.
    let g3 = d.enable(w(1), [3; 8]).unwrap();
    open(&mut d, 6, g3);
    assert_eq!(d.landed(at(base, 14), 46, Attach::Landed), 1);
    assert_eq!(landings(&d).len(), 1, "committed after the STOP: not audited");
    // Another STOP: 45, committed before both, is audited once.
    d.stop();
    assert_eq!(d.landed(at(base, 15), 45, Attach::Landed), 1);
    let two = landings(&d);
    assert_eq!((two.len(), &two[1]["request_id"], &two[1]["epoch"]), (2, &json!(rid(5)), &json!(epoch + 2)), "{two:?}");
}

/// A key keeps every part of its id (`Key::of`), so `Key::id` gives the
/// id back as it was: what a landing's audit line names. The random part
/// at its shortest, longest and an odd length, with leading zeros; ms 0;
/// a boot with leading zeros.
#[test]
fn a_key_gives_its_id_back() {
    let ids = [
        rid(1),
        rid(0x0400),
        RequestId::mint(Clock { boot: BootTag::parse("00000001").unwrap(), ms: 0 }, [0; 16]),
        RequestId::parse("r1-9c41d2e0-5-0000000000000000").unwrap(),
        RequestId::parse("r1-00000000-1767225600000-ffffffffffffffffffffffffffffffff").unwrap(),
        RequestId::parse("r1-9c41d2e0-10-00ab00000000000000001").unwrap(),
    ];
    for id in ids {
        assert_eq!(Key::of(&id).id().as_ref().map(RequestId::as_str), Some(id.as_str()));
    }
}

/// What a committed answer says, apart from `replayed` and `life`: those
/// two describe this attempt and the transport it came on.
fn answered(v: &Value) -> Value {
    let mut v = v.clone();
    let o = v.as_object_mut().unwrap();
    o.remove("replayed");
    assert!(o.remove("life").is_some(), "{v}");
    v
}

#[test]
fn a_reserved_verb_runs_once_through_the_apps_handler() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let mut v = Verbs { fake: fake(), ran: Vec::new(), commit: false, rev: 7, revs: 0 };
    let send = |d: &mut D, v: &mut Verbs, n: u16| {
        let call = DeskCall {
            request_id: rid(n),
            target: None,
            cmd: Cmd::parse("pane.split").unwrap(),
            args: Map::new(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 5_000,
            window: w(1),
            grant,
            peer_pid: None,
        };
        let now = d.now();
        d.d.turn(now, ToDesk::Call { conn: 3, id: 1, call: Box::new(call), relay_boot: relay(), at: now }, v).unwrap()
    };
    assert_eq!(err(&send(&mut d, &mut v, 1)), (Code::Busy, Some(Why::Gesture)));
    assert_eq!(d.d.table().get(&rid(1)).unwrap().is, Is::Refused(Fault::with(Code::Busy, Why::Gesture)));
    v.commit = true;
    let first = send(&mut d, &mut v, 1).outcome.unwrap();
    assert_eq!(
        (first["result"].clone(), first["target"].clone(), first["rev"].clone(), first.get("replayed").cloned()),
        (json!({ "pane": "p2" }), json!({ "desk": me(), "window": "w1", "pane": "p1" }), json!(8), None),
        "the new pane, the pane split, the rev after"
    );
    let kept = Receipt { rev: 8, target: Ids::new(PaneId::new(1), None), ids: Ids::new(PaneId::new(2), None), ..Receipt::default() };
    assert_eq!(d.d.table().get(&rid(1)).unwrap().is, Is::Committed(kept));
    // The user moves the layout: the view's rev is past the commit's.
    v.rev = 12;
    let revs = v.revs;
    let again = send(&mut d, &mut v, 1).outcome.unwrap();
    assert_eq!(again["replayed"], json!(true));
    assert_eq!(answered(&again), answered(&first), "the same result, target and rev");
    // Committed stays committed when the grant ends: Off, then STOP.
    d.d.disable(w(1));
    let off = send(&mut d, &mut v, 1).outcome.unwrap();
    assert_eq!((answered(&off), off["replayed"].clone()), (answered(&first), json!(true)), "after Off");
    d.d.stop();
    let stopped = send(&mut d, &mut v, 1).outcome.unwrap();
    assert_eq!((answered(&stopped), stopped["replayed"].clone()), (answered(&first), json!(true)), "after STOP");
    assert_eq!(v.ran, vec![format!("pane.split w1 {grant}"); 2], "run twice: refused, then committed; never for a replay");
    assert_eq!(v.revs, revs, "a replay computes no rev: it answers the commit's");
    let log = d.d.audit().log(w(1), 10, None);
    let lines = log["entries"].as_array().unwrap();
    assert_eq!(lines.len(), 5);
    for l in &lines[2..] {
        assert_eq!((l["replayed"].clone(), l["rev"].clone()), (json!(true), json!(8)), "{l}");
    }
}

/// §3.5: "a call not admitted by its deadline answers `cancelled: deadline`:
/// it did not run". Its deadline runs from when the control thread queued
/// it, not from the UI's turn: a call the UI reaches after its deadline is
/// cancelled and never run, its entry Cancelled; the same id resent in time
/// runs once; a commit is replayed however late. Family 1's trace through
/// the relay found a call queued past its deadline run all the same.
#[test]
fn a_call_the_ui_reaches_past_its_deadline_never_runs() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    let mut v = Verbs { fake: fake(), ran: Vec::new(), commit: true, rev: 7, revs: 0 };
    let msg = |n: u16, at: Instant| {
        let call = DeskCall {
            request_id: rid(n),
            target: None,
            cmd: Cmd::parse("pane.split").unwrap(),
            args: Map::new(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 300,
            window: w(1),
            grant,
            peer_pid: None,
        };
        ToDesk::Call { conn: 3, id: u64::from(n), call: Box::new(call), relay_boot: relay(), at }
    };
    let ms = |n: u64| Duration::from_millis(n);
    let t0 = d.base + ms(1_000);
    let on_time = d.d.turn(t0 + ms(300), msg(1, t0), &mut v).unwrap();
    assert!(on_time.outcome.is_ok(), "reached at its deadline: run");
    let late = d.d.turn(t0 + ms(301), msg(2, t0), &mut v).unwrap();
    assert_eq!(err(&late), (Code::Cancelled, Some(Why::Deadline)), "{:?}", late.outcome);
    assert_eq!(d.d.table().get(&rid(2)).unwrap().is, Is::Cancelled(Why::Deadline));
    assert_eq!(v.ran.len(), 1, "the late one never ran");
    let t1 = t0 + ms(2_000);
    let resent = d.d.turn(t1 + ms(10), msg(2, t1), &mut v).unwrap().outcome.unwrap();
    assert_eq!((resent["result"].clone(), resent.get("replayed").cloned()), (json!({ "pane": "p2" }), None), "resent in time: run");
    assert_eq!(v.ran.len(), 2);
    let replay = d.d.turn(t1 + ms(60_000), msg(2, t1), &mut v).unwrap().outcome.unwrap();
    assert_eq!(replay["replayed"], json!(true), "a commit is the receipt, however late");
    assert_eq!(v.ran.len(), 2, "and never runs again");
}

/// The reads' args as the CLI sends them (`--all`, `--last 5`: text) and
/// as `--args` types them, read alike; nothing else guesses a value.
#[test]
fn reads_take_the_clis_text_and_typed_values_alike() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    for (n, all, want) in [(1, json!(true), true), (2, json!("true"), true), (3, json!(false), false), (4, json!("false"), false)] {
        let r = d.call(n, "commands", json!({ "all": all }), grant);
        assert_eq!(r.outcome.unwrap()["result"], json!({ "all": want }), "{all}");
    }
    assert_eq!(d.call(5, "commands", json!({}), grant).outcome.unwrap()["result"], json!({ "all": false }), "absent: false");
    for (n, all) in [(6, json!("yes")), (7, json!(1)), (8, json!("True"))] {
        assert_eq!(err(&d.call(n, "commands", json!({ "all": all }), grant)), (Code::BadParams, None), "{all}");
    }
    for (n, last, want) in [(10, json!(2), 2), (11, json!("2"), 2), (12, json!("1"), 1)] {
        let r = d.call(n, "log", json!({ "last": last }), grant);
        assert_eq!(r.outcome.unwrap()["result"]["entries"].as_array().unwrap().len(), want, "{last}");
    }
    for (n, last) in [(13, json!("")), (14, json!("+2")), (15, json!("2x")), (16, json!(0)), (17, json!(LOG_LAST_MAX + 1)), (18, json!(-1))]
    {
        assert_eq!(err(&d.call(n, "log", json!({ "last": last }), grant)), (Code::BadParams, None), "{last}");
    }
}

/// What a dead id is told: STOP's words for STOP, the grant's for the rest.
#[test]
fn a_dead_id_is_told_why_in_words() {
    let stopped = table::dead(Why::Stopped, None);
    assert!(stopped.message.starts_with("STOP was pressed"), "{}", stopped.message);
    let ended = table::dead(Why::GrantEnded, None);
    assert!(ended.message.starts_with("the grant this id was reserved under has ended"), "{}", ended.message);
    assert!(ended.message.contains("mint a new id"));
}

/// Names the registry could spell are kept (lower case, digits, `_` and
/// `-`, at most 24); any other key is only counted. Inside an arg, two
/// levels: a list in a list, or a map in a map, is its length only; a list
/// of exactly 8 keeps all 8.
#[test]
fn the_audit_keeps_names_and_two_levels_only() {
    let keep = |_: &str, _: &str| false;
    let args = json!({
        "if_rev": 3, "x-y": 1, "k9": 2, "Bad": 1, "9x": 1, "": 1, "a b": 1,
        "abcdefghijklmnopqrstuvwx": 1, "abcdefghijklmnopqrstuvwxy": 1,
    });
    let r = audit::redact(args.as_object().unwrap(), &keep);
    assert_eq!(r, json!({ "abcdefghijklmnopqrstuvwx": 1, "if_rev": 3, "k9": 2, "x-y": 1, "_more": 5 }));
    let r = audit::redact(
        json!({ "l": [[1, 2], { "a": 1 }, 3], "e": [1, 2, 3, 4, 5, 6, 7, 8], "m": { "n": [1] } }).as_object().unwrap(),
        &keep,
    );
    assert_eq!(r, json!({ "e": [1, 2, 3, 4, 5, 6, 7, 8], "l": [{ "len": 2 }, { "len": 1 }, 3], "m": { "n": { "len": 1 } } }));
}

/// A table or ring with something in it isn't empty.
#[test]
fn held_is_not_empty() {
    let mut d = D::new();
    let grant = d.d.enable(w(1), [1; 8]).unwrap();
    assert!(d.d.table().is_empty() && d.d.audit().is_empty());
    let _ = d.call(1, "pane.split", json!({}), grant);
    assert!(!d.d.table().is_empty() && !d.d.audit().is_empty());
}

// ---- the waits (§3.5, §4.4 G2, G4 and G5, §5.3) ----

/// The app, standing in for the waits: each id it ran, in order; `busy`
/// refuses for now (`busy: gesture`, G4), with the lease's end as `again`
/// (G5); a commit's attach is pending on `attach`, if set.
pub(super) struct Waits {
    fake: Fake,
    pub(super) ran: Vec<RequestId>,
    pub(super) busy: bool,
    again: Option<Duration>,
    pub(super) attach: Option<u64>,
    rev: u64,
}

pub(super) fn waits() -> Waits {
    Waits { fake: fake(), ran: Vec::new(), busy: true, again: None, attach: None, rev: 7 }
}

impl Reads for Waits {
    fn known(&self, cmd: &str) -> Known {
        self.fake.known(cmd)
    }

    fn rev(&mut self, _: WindowId) -> u64 {
        self.rev
    }

    fn state(&self, w: WindowId, args: &Map<String, Value>) -> Result<Value, Failure> {
        self.fake.state(w, args)
    }

    fn commands(&self, w: WindowId, all: bool) -> Value {
        self.fake.commands(w, all)
    }

    fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
        self.fake.verbatim(cmd, arg, value)
    }

    fn run(&mut self, _: WindowId, _: GrantId, call: &DeskCall) -> Ran {
        self.ran.push(call.request_id.clone());
        if self.busy {
            let failure = Failure::new(Fault::with(Code::Busy, Why::Gesture), "a drag is under way");
            return Ran::Wait { failure, again: self.again };
        }
        self.rev += 1;
        Ran::Committed(Receipt {
            rev: self.rev,
            target: Ids::new(PaneId::new(1), None),
            ids: Ids::new(PaneId::new(2), TabId::new(5)),
            already_open: false,
            attach: self.attach.map_or(Attach::None, Attach::Pending),
        })
    }
}

/// A desk with Any on, its base, and its grant.
pub(super) fn waiting_desk() -> (Desk, Instant, GrantId) {
    let base = Instant::now();
    let mut d = Desk::new(me(), life(), Arc::new(Fences::new()), base);
    let g = d.enable(w(1), [1; 8]).unwrap();
    (d, base, g)
}

/// `pane.split` as id `n`, frame `frame` on connection `conn`, queued at
/// desk ms `at`, with its `--wait` and deadline.
#[allow(clippy::too_many_arguments, reason = "the frame's parts and its times, as each case sets them")]
fn queued(base: Instant, g: GrantId, n: u16, conn: u64, frame: u64, at: u64, wait_ms: u64, deadline_ms: u64) -> ToDesk {
    let call = DeskCall {
        request_id: rid(n),
        target: None,
        cmd: Cmd::parse("pane.split").unwrap(),
        args: Map::new(),
        if_rev: None,
        wait_ms,
        deadline_ms,
        window: w(1),
        grant: g,
        peer_pid: None,
    };
    ToDesk::Call { conn, id: frame, call: Box::new(call), relay_boot: relay(), at: base + Duration::from_millis(at) }
}

fn at(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

/// Each reply's frame and its code, or `ok`.
pub(super) fn said(rs: &[Reply]) -> Vec<(u64, u64, String)> {
    rs.iter()
        .map(|r| {
            let what = match &r.outcome {
                Ok(_) => "ok".to_string(),
                Err(f) => f.fault.to_string(),
            };
            (r.conn, r.id, what)
        })
        .collect()
}

/// G4 (§4.4): a call refused for now is held, not answered, and hasn't
/// run: its entry is Waiting. Nothing wakes it but its wait's end (the
/// timer's) or an event; once what it waited on clears, it runs and
/// commits, once, answering its frame.
#[test]
fn a_call_refused_for_now_waits_and_runs_once_it_clears() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 100), queued(base, g, 1, 3, 11, 100, 5_000, 15_000), &mut v), None, "held");
    assert_eq!(d.table().get(&rid(1)).map(|e| (e.is, e.waiters)), Some((Is::Waiting, 1)));
    assert!(d.waiting());
    assert_eq!(d.next_wake(), Some(at(base, 5_100)), "its wait's end: the timer's");
    assert!(!d.due(at(base, 5_099)));
    assert!(d.wake(at(base, 2_000), &mut v).is_empty(), "nothing due, nothing runs");
    assert_eq!(v.ran.len(), 1);
    v.busy = false;
    d.poke();
    assert!(d.due(at(base, 2_000)), "an event: due now");
    let rs = d.wake(at(base, 2_000), &mut v);
    assert_eq!(said(&rs), vec![(3, 11, "ok".into())]);
    assert_eq!(rs[0].outcome.as_ref().unwrap()["request_id"], json!(rid(1)));
    assert_eq!(v.ran, vec![rid(1), rid(1)], "run twice: refused for now, then committed");
    assert!(matches!(d.table().get(&rid(1)).unwrap().is, Is::Committed(_)));
    assert!(!d.waiting() && d.next_wake().is_none(), "nothing left to wake");
}

/// What waits, for the app to judge again as its window changes (desk
/// #244, Shady R2): each held call once, a joined waiter's included in
/// its entry's; a call that ran is gone, one a turn.
#[test]
fn the_calls_held_are_listed_each_once_until_they_run() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.parked().count(), 0, "nothing held");
    assert_eq!(d.turn(at(base, 100), queued(base, g, 1, 3, 11, 100, 5_000, 15_000), &mut v), None, "held");
    assert_eq!(d.turn(at(base, 150), queued(base, g, 1, 4, 12, 150, 5_000, 15_000), &mut v), None, "joined");
    assert_eq!(d.turn(at(base, 200), queued(base, g, 2, 3, 13, 200, 5_000, 15_000), &mut v), None, "held");
    let held = |d: &Desk| d.parked().map(|c| c.request_id.clone()).collect::<Vec<_>>();
    assert_eq!(held(&d), vec![rid(1), rid(2)]);
    v.busy = false;
    d.poke();
    assert_eq!(said(&d.wake(at(base, 300), &mut v)), vec![(3, 11, "ok".into()), (4, 12, "ok".into())]);
    assert_eq!(held(&d), vec![rid(2)], "one a turn");
    assert_eq!(said(&d.wake(at(base, 300), &mut v)), vec![(3, 13, "ok".into())]);
    assert!(held(&d).is_empty(), "none left");
}

/// §3.5: the wait ends in `busy`, after one last run at its end (a state
/// that cleared with no event still admits there); the entry is Refused,
/// and a retry is judged afresh. `--wait 0` answers at once, as before.
#[test]
fn a_wait_that_runs_out_is_busy_after_one_last_run() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 1_000, 11_000), &mut v), None);
    assert!(d.wake(at(base, 999), &mut v).is_empty());
    let rs = d.wake(at(base, 1_000), &mut v);
    assert_eq!(said(&rs), vec![(3, 11, "busy: gesture".into())], "its wait's end");
    assert_eq!(v.ran.len(), 2, "one last run at the end");
    assert_eq!(d.table().get(&rid(1)).unwrap().is, Is::Refused(Fault::with(Code::Busy, Why::Gesture)));
    assert!(!d.waiting());
    // The last run admits what cleared with no event.
    assert_eq!(d.turn(at(base, 2_000), queued(base, g, 2, 3, 12, 2_000, 1_000, 11_000), &mut v), None);
    v.busy = false;
    assert_eq!(said(&d.wake(at(base, 3_000), &mut v)), vec![(3, 12, "ok".into())]);
    // No wait: busy at once, never held.
    v.busy = true;
    let r = d.turn(at(base, 4_000), queued(base, g, 3, 3, 13, 4_000, 0, 10_000), &mut v).expect("answered at once");
    assert_eq!(err(&r), (Code::Busy, Some(Why::Gesture)));
    assert!(!d.waiting());
}

/// §3.5: a call not admitted by its deadline answers `cancelled: deadline`
/// (`--timeout` under `--wait`): it never ran, and the same id runs once
/// when resent.
#[test]
fn a_deadline_before_the_waits_end_cancels() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 800), &mut v), None);
    assert_eq!(d.next_wake(), Some(at(base, 800)), "its deadline, the earlier");
    let rs = d.wake(at(base, 800), &mut v);
    assert_eq!(said(&rs), vec![(3, 11, "cancelled: deadline".into())]);
    assert_eq!(d.table().get(&rid(1)).unwrap().is, Is::Cancelled(Why::Deadline));
    assert_eq!(v.ran.len(), 2, "at its deadline, still in time: run once more");
    // Reached only past it: cancelled at once, never run, never held.
    let ran = v.ran.len();
    let r = d.turn(at(base, 1_000), queued(base, g, 2, 3, 12, 0, 5_000, 800), &mut v).expect("answered");
    assert_eq!(err(&r), (Code::Cancelled, Some(Why::Deadline)));
    assert_eq!(v.ran.len(), ran, "past the deadline it never runs");
    assert!(!d.waiting());
    v.busy = false;
    let r = d.turn(at(base, 2_000), queued(base, g, 1, 3, 13, 2_000, 5_000, 15_000), &mut v).expect("runs");
    assert!(r.outcome.is_ok(), "resent: run once");
    // Woken only past every deadline: cancelled, and no last run.
    v.busy = true;
    assert_eq!(d.turn(at(base, 10_000), queued(base, g, 3, 3, 14, 10_000, 5_000, 800), &mut v), None);
    let ran = v.ran.len();
    assert_eq!(said(&d.wake(at(base, 10_801), &mut v)), vec![(3, 14, "cancelled: deadline".into())]);
    assert_eq!(v.ran.len(), ran, "past it, never run");
    // Its wait and its deadline at once: the wait ran out, busy.
    assert_eq!(d.turn(at(base, 12_000), queued(base, g, 4, 3, 15, 12_000, 1_000, 1_000), &mut v), None);
    assert_eq!(said(&d.wake(at(base, 13_000), &mut v)), vec![(3, 15, "busy: gesture".into())]);
}

/// G5's lease ends at a known time: that is the next wake, before the
/// wait's, and the call runs there.
#[test]
fn the_leases_end_is_the_next_wake() {
    let (mut d, base, g) = waiting_desk();
    let mut v = Waits { again: Some(Duration::from_millis(700)), ..waits() };
    assert_eq!(d.turn(at(base, 100), queued(base, g, 1, 3, 11, 100, 5_000, 15_000), &mut v), None);
    assert_eq!(d.next_wake(), Some(at(base, 800)));
    v.busy = false;
    assert!(!d.due(at(base, 799)) && d.due(at(base, 800)));
    assert_eq!(said(&d.wake(at(base, 800), &mut v)), vec![(3, 11, "ok".into())]);
}

/// Family 1's join while Waiting (§3.6): the same id from another CLI
/// joins the entry, held too; one outcome answers both frames, and the
/// call ran once more, not twice.
#[test]
fn a_join_while_waiting_shares_one_outcome() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 15_000), &mut v), None);
    assert_eq!(d.turn(at(base, 500), queued(base, g, 1, 3, 21, 500, 5_000, 15_000), &mut v), None, "joined, held");
    assert_eq!(d.table().get(&rid(1)).unwrap().waiters, 2);
    assert_eq!(v.ran.len(), 1, "a join never runs");
    v.busy = false;
    d.poke();
    let rs = d.wake(at(base, 900), &mut v);
    assert_eq!(said(&rs), vec![(3, 11, "ok".into()), (3, 21, "ok".into())]);
    assert_eq!(rs[0].outcome.as_ref().unwrap()["result"], rs[1].outcome.as_ref().unwrap()["result"]);
    assert_eq!(v.ran.len(), 2);
    // A join with no time to wait: another copy answers, at once.
    v.busy = true;
    assert_eq!(d.turn(at(base, 1_000), queued(base, g, 2, 3, 12, 1_000, 5_000, 15_000), &mut v), None);
    let r = d.turn(at(base, 1_100), queued(base, g, 2, 3, 22, 1_100, 0, 15_000), &mut v).expect("answered");
    assert_eq!(err(&r), (Code::InProgress, None));
    assert_eq!(d.table().get(&rid(2)).map(|e| (e.is, e.waiters)), Some((Is::Waiting, 1)), "the first still waits");
}

/// Family 1's two waiters, one disconnecting (§3.6): its `desk.cancel`
/// withdraws it alone, and the other's attempt lives on and commits. The
/// last one's leaving is `cancelled: disconnected`, and a retry runs once.
#[test]
fn a_waiter_disconnecting_leaves_and_the_last_cancels() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    let cancel = |conn: u64, n: u16, frame: u64| ToDesk::Cancel { conn, cancel: DeskCancel { request_id: rid(n), call: frame } };
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 15_000), &mut v), None);
    assert_eq!(d.turn(at(base, 100), queued(base, g, 1, 4, 21, 100, 5_000, 15_000), &mut v), None);
    assert_eq!(d.turn(at(base, 150), cancel(4, 1, 11), &mut v), None, "frame 11 isn't connection 4's");
    let r = d.turn(at(base, 200), cancel(4, 1, 21), &mut v).expect("its frame answered");
    assert_eq!((r.conn, r.id, err(&r)), (4, 21, (Code::InProgress, None)), "another copy still waits");
    assert_eq!(d.table().get(&rid(1)).map(|e| (e.is, e.waiters)), Some((Is::Waiting, 1)));
    assert_eq!(d.turn(at(base, 250), cancel(4, 1, 21), &mut v), None, "withdrawn already: nothing");
    v.busy = false;
    d.poke();
    assert_eq!(said(&d.wake(at(base, 300), &mut v)), vec![(3, 11, "ok".into())], "the other's attempt lived");
    // The last waiter's leaving.
    v.busy = true;
    assert_eq!(d.turn(at(base, 400), queued(base, g, 2, 3, 12, 400, 5_000, 15_000), &mut v), None);
    let r = d.turn(at(base, 500), cancel(3, 2, 12), &mut v).expect("answered");
    assert_eq!(err(&r), (Code::Cancelled, Some(Why::Disconnected)));
    assert_eq!(d.table().get(&rid(2)).unwrap().is, Is::Cancelled(Why::Disconnected));
    assert!(!d.waiting());
    v.busy = false;
    let ran = v.ran.len();
    let r = d.turn(at(base, 600), queued(base, g, 2, 3, 13, 600, 5_000, 15_000), &mut v).expect("runs");
    assert!(r.outcome.is_ok());
    assert_eq!(v.ran.len(), ran + 1, "run once");
}

/// Family 1's two waiters, one out of time (§3.6): it gets `in_progress`,
/// never `cancelled`, since the attempt may still run; the other waits on
/// and commits; the first one's retry is the true outcome.
#[test]
fn a_waiter_out_of_time_gets_in_progress_then_the_true_outcome() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 1_000, 1_500), &mut v), None);
    assert_eq!(d.turn(at(base, 100), queued(base, g, 1, 3, 21, 100, 5_000, 15_000), &mut v), None);
    assert_eq!(d.next_wake(), Some(at(base, 1_000)), "the first waiter's time");
    let rs = d.wake(at(base, 1_000), &mut v);
    assert_eq!(said(&rs), vec![(3, 11, "in_progress".into())]);
    assert_eq!(d.table().get(&rid(1)).map(|e| (e.is, e.waiters)), Some((Is::Waiting, 1)), "the entry lives");
    assert_eq!(v.ran.len(), 1, "nothing ran for it");
    v.busy = false;
    d.poke();
    assert_eq!(said(&d.wake(at(base, 2_000), &mut v)), vec![(3, 21, "ok".into())]);
    let r = d.turn(at(base, 2_500), queued(base, g, 1, 3, 31, 2_500, 5_000, 15_000), &mut v).expect("the outcome");
    assert_eq!(r.outcome.unwrap()["replayed"], json!(true));
    assert_eq!(v.ran.len(), 2);
}

/// STOP and Off cut a waiting call cleanly (§4.5): its entry is Dead in
/// that turn, every waiter is answered (`cancelled: stopped`, then
/// `grant_ended`) before the lane goes, and it never runs. The desk's
/// connection closing cancels every Waiting entry, retryable.
#[test]
fn stop_off_and_a_closed_connection_cut_waiting_calls() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 15_000), &mut v), None);
    assert_eq!(d.turn(at(base, 10), queued(base, g, 1, 3, 21, 10, 5_000, 15_000), &mut v), None);
    d.stop();
    let rs = d.cut_now(at(base, 20));
    assert_eq!(said(&rs), vec![(3, 11, "cancelled: stopped".into()), (3, 21, "cancelled: stopped".into())]);
    assert!(matches!(d.table().get(&rid(1)).unwrap().is, Is::Dead(Why::Stopped, None)));
    assert!(!d.waiting() && d.wake(at(base, 6_000), &mut v).is_empty(), "the timers find nothing");
    assert_eq!(v.ran.len(), 1, "it never ran again");
    let g2 = d.enable(w(1), [2; 8]).unwrap();
    assert_eq!(d.turn(at(base, 100), queued(base, g2, 2, 3, 12, 100, 5_000, 15_000), &mut v), None);
    d.disable(w(1));
    assert_eq!(said(&d.cut_now(at(base, 110))), vec![(3, 12, "cancelled: grant_ended".into())]);
    // Missed by the cut (a caller that never asks): the next wake answers.
    let g3 = d.enable(w(1), [3; 8]).unwrap();
    assert_eq!(d.turn(at(base, 200), queued(base, g3, 3, 3, 13, 200, 5_000, 15_000), &mut v), None);
    d.stop();
    assert!(d.due(at(base, 210)), "an entry no longer Waiting is due at once");
    assert_eq!(said(&d.wake(at(base, 210), &mut v)), vec![(3, 13, "cancelled: stopped".into())]);
    let g4 = d.enable(w(1), [4; 8]).unwrap();
    assert_eq!(d.turn(at(base, 300), queued(base, g4, 4, 3, 14, 300, 5_000, 15_000), &mut v), None);
    assert_eq!(d.turn(at(base, 310), ToDesk::Closed { conn: 3 }, &mut v), None);
    assert_eq!(d.table().get(&rid(4)).unwrap().is, Is::Cancelled(Why::Disconnected));
    assert!(!d.waiting(), "no one to answer");
}

/// §5.3: one call runs a turn. Two poked entries take two wakes; each
/// wake says what's still due.
#[test]
fn one_waiting_call_runs_a_turn() {
    let (mut d, base, g) = waiting_desk();
    let mut v = waits();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 15_000), &mut v), None);
    assert_eq!(d.turn(at(base, 0), queued(base, g, 2, 3, 12, 0, 5_000, 15_000), &mut v), None);
    v.busy = false;
    d.poke();
    assert_eq!(said(&d.wake(at(base, 100), &mut v)), vec![(3, 11, "ok".into())]);
    assert!(d.due(at(base, 100)), "the other is still due");
    assert_eq!(said(&d.wake(at(base, 100), &mut v)), vec![(3, 12, "ok".into())]);
    assert!(!d.due(at(base, 100)) && !d.waiting());
    // A run that waits again isn't due again in the same instant.
    v.busy = true;
    v.again = Some(Duration::ZERO);
    assert_eq!(d.turn(at(base, 200), queued(base, g, 3, 3, 13, 200, 5_000, 15_000), &mut v), None);
    assert!(!d.due(at(base, 200)), "again: at least a ms on");
}

/// One `--wait` (§3.5; Shady #240's ruling): a call that waited at the
/// gate, then committed, waits for its attach only for what's left of
/// the same wait, never a fresh one; and a wait past 30 s is 30 s.
#[test]
fn the_gate_and_the_attach_share_one_wait_of_at_most_30_s() {
    let (mut d, base, g) = waiting_desk();
    let mut v = Waits { attach: Some(41), ..waits() };
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 15_000), &mut v), None, "held at the gate");
    v.busy = false;
    d.poke();
    assert!(d.wake(at(base, 3_000), &mut v).is_empty(), "committed at 3 s; its reply waits for its attach");
    assert!(matches!(d.table().get(&rid(1)).unwrap().is, Is::Committed(_)));
    assert_eq!(d.next_wake(), Some(at(base, 5_000)), "what's left of the one wait");
    let rs = d.wake(at(base, 5_000), &mut v);
    assert_eq!(said(&rs), vec![(3, 11, "ok".into())]);
    assert_eq!(rs[0].outcome.as_ref().unwrap()["result"]["attach"], json!("pending"));
    v.busy = true;
    assert_eq!(d.turn(at(base, 10_000), queued(base, g, 2, 3, 12, 10_000, 45_000, 60_000), &mut v), None);
    assert_eq!(d.next_wake(), Some(at(base, 40_000)), "30 s, not 45");
}

/// §3.5: `session.open`'s reply waits for its attach to land, within its
/// `--wait`: `landed` once it lands, `pending` if the wait runs out, at
/// once with no wait. A cancel answers it as its receipt stands, and so do
/// STOP and Off: it committed.
#[test]
fn a_commits_reply_waits_for_its_attach() {
    let (mut d, base, g) = waiting_desk();
    let mut v = Waits { busy: false, attach: Some(41), ..waits() };
    let attach = |r: &Reply| r.outcome.as_ref().unwrap()["result"]["attach"].clone();
    assert_eq!(d.turn(at(base, 0), queued(base, g, 1, 3, 11, 0, 5_000, 15_000), &mut v), None, "held for its attach");
    assert!(matches!(d.table().get(&rid(1)).unwrap().is, Is::Committed(_)), "committed in its turn");
    assert!(!d.due(at(base, 100)));
    assert!(d.wake(at(base, 50), &mut v).is_empty(), "nothing landed: still held");
    assert_eq!(d.landed(at(base, 60), 41, Attach::Landed), 1);
    assert!(d.due(at(base, 100)), "landed: due");
    let rs = d.wake(at(base, 100), &mut v);
    assert_eq!((said(&rs), attach(&rs[0])), (vec![(3, 11, "ok".into())], json!("landed")));
    // Not landed within the wait.
    v.attach = Some(42);
    assert_eq!(d.turn(at(base, 1_000), queued(base, g, 2, 3, 12, 1_000, 2_000, 15_000), &mut v), None);
    assert_eq!(d.next_wake(), Some(at(base, 3_000)));
    let rs = d.wake(at(base, 3_000), &mut v);
    assert_eq!(attach(&rs[0]), json!("pending"));
    // No wait: at once.
    v.attach = Some(43);
    let r = d.turn(at(base, 4_000), queued(base, g, 3, 3, 13, 4_000, 0, 15_000), &mut v).expect("at once");
    assert_eq!(attach(&r), json!("pending"));
    // Withdrawn: answered as it stands.
    v.attach = Some(44);
    assert_eq!(d.turn(at(base, 5_000), queued(base, g, 4, 3, 14, 5_000, 5_000, 15_000), &mut v), None);
    let r = d.turn(at(base, 5_100), ToDesk::Cancel { conn: 3, cancel: DeskCancel { request_id: rid(4), call: 14 } }, &mut v).unwrap();
    assert_eq!((r.id, attach(&r)), (14, json!("pending")));
    // STOP: answered now, as it stands; it stays committed.
    v.attach = Some(45);
    assert_eq!(d.turn(at(base, 6_000), queued(base, g, 5, 3, 15, 6_000, 5_000, 15_000), &mut v), None);
    d.stop();
    let rs = d.cut_now(at(base, 6_100));
    assert_eq!((said(&rs), attach(&rs[0])), (vec![(3, 15, "ok".into())], json!("pending")));
    assert!(matches!(d.table().get(&rid(5)).unwrap().is, Is::Committed(_)));
    assert!(!d.waiting());
}
