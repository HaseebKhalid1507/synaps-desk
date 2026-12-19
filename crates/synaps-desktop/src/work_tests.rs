//! The work budget ([`super::Work`]): a reservation before a job, given
//! back after; refused past the cap; one background job at a time, in
//! order; queued jobs no longer wanted dropped before they start. A guard
//! given back when dropped, on whatever thread; exchanged at once; the
//! aggregate never past the cap with guards on many threads.

use super::*;

#[test]
fn a_job_is_reserved_before_it_starts_and_refused_past_the_cap() {
    let mut w: Work<u32> = Work::with_cap(100);
    let a = w.reserve(60).expect("fits");
    assert_eq!((w.held(), w.peak()), (60, 60));
    assert!(w.reserve(41).is_none(), "past the cap: refused");
    assert_eq!(w.refused, 1);
    let b = w.reserve(40).expect("exactly the room left");
    assert_eq!((w.held(), w.peak()), (100, 100));
    assert!(w.reserve(1).is_none());
    w.release(a);
    assert_eq!(w.held(), 40);
    w.release(b);
    assert_eq!((w.held(), w.peak()), (0, 100), "at rest nothing is held; the peak is kept");
    assert!(w.reserve(100).is_some_and(|j| j.bytes() == 100));
    assert_eq!(Work::<u32>::default().cap, FILE_WORK_BYTES);
}

#[test]
fn background_jobs_run_one_at_a_time_in_order() {
    let mut w: Work<&str> = Work::with_cap(100);
    w.queue("a", 30);
    w.queue("b", 30);
    w.queue("a", 30);
    assert_eq!(w.queued(), 2, "the same job is queued once");
    let Some(Ok((k, ja))) = w.next() else { panic!("a starts") };
    assert_eq!((k, w.running(), w.held()), ("a", Some(&"a"), 30));
    w.queue("a", 30);
    assert_eq!(w.queued(), 1, "nor queued again while it runs");
    assert!(w.next().is_none(), "one at a time");
    w.done(&"a", ja);
    assert_eq!((w.running(), w.held()), (None, 0));
    let Some(Ok((k, jb))) = w.next() else { panic!("b starts") };
    assert_eq!(k, "b");
    w.done(&"b", jb);
    assert!(w.next().is_none(), "nothing left");
}

#[test]
fn a_queued_job_the_budget_cannot_take_is_refused_not_stalled() {
    let mut w: Work<&str> = Work::with_cap(100);
    let held = w.reserve(90).unwrap();
    w.queue("big", 50);
    w.queue("small", 10);
    assert_eq!(w.next(), Some(Err("big")), "refused, dropped");
    let Some(Ok((k, j))) = w.next() else { panic!("the next starts") };
    assert_eq!((k, w.held()), ("small", 100));
    w.done(&"small", j);
    w.release(held);
    assert_eq!(w.held(), 0);
}

#[test]
fn queued_jobs_no_longer_wanted_go_before_they_start() {
    let mut w: Work<u32> = Work::with_cap(100);
    for k in 0..5 {
        w.queue(k, 10);
    }
    w.cancel(|k| k % 2 == 0);
    let mut ran = Vec::new();
    while let Some(Ok((k, j))) = w.next() {
        ran.push(k);
        w.done(&k, j);
    }
    assert_eq!(ran, [0, 2, 4]);
    // `done` for a job not running gives back its scratch all the same.
    let j = w.reserve(7).unwrap();
    w.done(&99, j);
    assert_eq!(w.held(), 0);
}

/// R178-04: a job asked for again while it waits keeps its place, its
/// reservation the latest asked for (smaller to larger): what it reserves
/// when it starts is what its input now needs, refused if that's past the
/// room.
#[test]
fn a_waiting_job_asked_again_reserves_the_latest() {
    let mut w: Work<&str> = Work::with_cap(100);
    w.queue("blocker", 10);
    let Some(Ok((_, blocker))) = w.next() else { panic!("the blocker runs") };
    w.queue("tones", 20);
    w.queue("other", 5);
    w.queue("tones", 60);
    assert_eq!(w.queued(), 2, "one each, in place");
    w.done(&"blocker", blocker);
    let Some(Ok((k, j))) = w.next() else { panic!("tones start") };
    assert_eq!((k, j.bytes(), w.held()), ("tones", 60, 60), "the latest asked for");
    w.done(&"tones", j);
    let Some(Ok((_, j))) = w.next() else { panic!("other starts") };
    w.done(&"other", j);
    // Grown past the room while it waited: refused when it would start.
    let held = w.reserve(50).unwrap();
    w.queue("tones", 40);
    w.queue("tones", 51);
    assert_eq!(w.next(), Some(Err("tones")), "refused at its latest size");
    w.queue("tones", 30);
    w.queue("tones", 10);
    let Some(Ok((_, j))) = w.next() else { panic!("and smaller again: fits") };
    assert_eq!(j.bytes(), 10);
    w.done(&"tones", j);
    w.release(held);
    assert_eq!(w.held(), 0);
}

/// A guard holds its reservation until it is dropped, on whatever thread
/// drops it; it is exchanged at once, never past the cap beside what else
/// is held, and one refused leaves it as it was.
#[test]
fn a_guard_is_given_back_when_dropped_wherever_that_is() {
    let mut w: Work<u32> = Work::with_cap(100);
    let mut g = w.guard(60).expect("fits");
    assert_eq!((w.held(), g.bytes()), (60, 60));
    assert!(w.guard(41).is_none(), "past the cap: refused");
    assert_eq!((w.refused, w.held()), (1, 60));
    let other = w.reserve(30).expect("fits beside it");
    assert!(!g.exchange(71), "past the cap beside the other's 30");
    assert_eq!((w.held(), g.bytes()), (90, 60), "as it was");
    assert!(g.exchange(70), "exactly the room");
    assert_eq!((w.held(), w.peak()), (100, 100));
    assert!(g.exchange(5), "less always fits");
    assert_eq!((w.held(), g.bytes()), (35, 5));
    assert!(w.hold(65, 1).is_none() && w.hold(65, 0).is_some_and(|j| j.bytes() == 65), "a hold, with room for what follows");
    assert_eq!(w.held(), 100);
    std::thread::spawn(move || drop(g)).join().expect("dropped there");
    assert_eq!(w.held(), 95, "given back on the thread that dropped it");
    w.release(other);
    assert_eq!(w.held(), 65);
    let g = w.guard(35).expect("the rest");
    assert!(w.reserve(1).is_none());
    drop(g);
    assert_eq!((w.held(), w.peak()), (65, 100));
}

/// The tests' watch keeps at most the changes it was given room for (it
/// never grows, so it allocates nothing while it watches).
#[test]
fn the_watch_keeps_at_most_what_it_has_room_for() {
    let mut w: Work<u32> = Work::with_cap(100);
    w.watch(0, 2);
    for _ in 0..3 {
        let j = w.reserve(10).expect("fits");
        w.release(j);
    }
    assert_eq!(w.seen(), [(0, 10), (0, 0)], "the first two changes");
}

/// Guards on many threads at once, each exchanged up and down and dropped
/// there, while this thread reserves and gives back beside them: what the
/// budget holds never passes its cap, and once all are dropped nothing is
/// held.
#[test]
fn the_aggregate_holds_with_guards_on_many_threads() {
    const CAP: usize = 1000;
    let mut w: Work<u32> = Work::with_cap(CAP);
    let guards: Vec<Guard> = (0..8).map(|_| w.guard(10).expect("fits")).collect();
    let workers: Vec<_> = guards
        .into_iter()
        .enumerate()
        .map(|(i, mut g)| {
            std::thread::spawn(move || {
                let mut took = 0;
                for n in 0..20_000usize {
                    let want = (n * 7919 + i * 104_729) % 400;
                    if g.exchange(want) {
                        took += 1;
                        assert_eq!(g.bytes(), want);
                    }
                }
                drop(g);
                took
            })
        })
        .collect();
    let mut mine = 0;
    for n in 0..20_000usize {
        if let Some(j) = w.reserve(n % 300) {
            mine += 1;
            assert!(w.held() <= CAP);
            w.release(j);
        }
    }
    let took: usize = workers.into_iter().map(|t| t.join().expect("a worker")).sum();
    assert!(took > 0 && mine > 0, "{took} exchanges, {mine} reservations");
    assert!(w.peak() <= CAP, "{} held at once", w.peak());
    assert_eq!(w.held(), 0, "all given back");
}

/// A handle is the same budget (`p3b-source.md` §5): its guards and the
/// window's reservations share one cap, on any thread, and go back on drop.
#[test]
fn a_handle_reserves_from_its_windows_budget() {
    let mut w: Work<u32> = Work::with_cap(100);
    let h = w.handle();
    let job = w.reserve(60).expect("fits");
    assert!(h.guard(41).is_none(), "past the window's room");
    let g = std::thread::spawn(move || h.guard(40)).join().unwrap().expect("its room");
    assert_eq!(w.held(), 100);
    assert!(w.reserve(1).is_none(), "the handle's guard counted");
    drop(g);
    w.release(job);
    assert_eq!(w.held(), 0);
}
