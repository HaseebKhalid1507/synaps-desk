//! The work budget ([`super::Work`]): a reservation before a job, given
//! back after; refused past the cap; one background job at a time, in
//! order; queued jobs no longer wanted dropped before they start.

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
