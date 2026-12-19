//! A window's PDF demand against fake helpers (`p3b-source.md` §5, §6, §9
//! "Views and jobs"): views' `want`, the 48-job table, the mailbox and its
//! bound, no resurrection, and what outlives a window.

use std::sync::Weak;
use std::time::{Duration, Instant};

use super::*;
use crate::pdf_host::{Budget, DocSource, Reaper, Retire, Status};
use crate::pdf_proto as proto;
use crate::pdf_test_roles::config;
use crate::wirefiles::Lend;
use crate::work::Work;

fn service(role: &str) -> Service {
    Service::start(config(role), Duration::from_secs(60), Reaper::new(Duration::from_secs(2)), Budget::new(1 << 40), Budget::new(1 << 40))
        .unwrap()
}

fn status(svc: &Service) -> Status {
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Status(tx));
    rx.recv_timeout(Duration::from_secs(10)).unwrap()
}

/// A render's charge, `w × h` RGBA, from a budget of its own.
fn paid(w: u16, h: u16) -> Charge {
    Budget::new(1 << 40).take(4 * u64::from(w) * u64::from(h)).expect("room")
}

fn bytes(id: u32) -> DocBytes {
    DocBytes { doc: id, gen_: 1, bytes: vec![1, 2, 3].into() }
}

/// A wire source of its own, with a handle that says when its last lend
/// is gone.
fn wire(id: u32) -> (DocBytes, Weak<String>) {
    let (src, weak) = Lend::detached("AQID".into());
    (DocBytes { doc: id, gen_: 1, bytes: DocSource::Wire { src, len: 3 } }, weak)
}

/// Holds the supervisor in a job, once it's there, until the returned
/// sender says go (or drops).
fn hold(svc: &Service) -> mpsc::Sender<()> {
    let (go, wait) = mpsc::channel();
    let (held, there) = mpsc::channel();
    svc.send(Job::Hold { held, go: wait });
    there.recv_timeout(Duration::from_secs(10)).expect("held");
    go
}

/// A wire source past the wire's max (its length is the check's).
fn too_large(id: u32) -> DocBytes {
    let (src, _) = Lend::detached("AAAA".into());
    DocBytes { doc: id, gen_: 1, bytes: DocSource::Wire { src, len: proto::DOC_MAX + 1 } }
}

fn ready<T: std::fmt::Debug>(g: Got<T>) -> Result<T, PdfError> {
    match g {
        Got::Ready(r) => r,
        other => panic!("not ready: {other:?}"),
    }
}

fn discarded<T: std::fmt::Debug>(g: Got<T>) {
    assert!(matches!(g, Got::Discarded), "not discarded: {g:?}");
}

/// §6: a view closed and the document reopened before the old reply: the
/// old job, still queued, is answered `Closed` unrun and discarded; the
/// new view's answer is used.
#[test]
fn a_view_closed_and_reopened_before_its_reply_discards_the_late_one() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reach = svc.reach((1, 1));
    let go = hold(&svc);
    let v1 = jobs.view();
    let first = v1.id();
    // Run, it would leave a failure record: past the wire's max.
    let old = jobs.open(&svc, &v1, &mut reach, too_large(1)).unwrap();
    drop(v1);
    let v2 = jobs.view();
    assert_ne!(v2.id(), first, "a view id is never reused");
    let new = jobs.open(&svc, &v2, &mut reach, bytes(1)).unwrap();
    go.send(()).unwrap();
    discarded(old.wait());
    assert_eq!(ready(new.wait()).unwrap().sizes.len(), 1);
    assert_eq!(status(&svc).failed, 0, "the closed view's Open never ran");
    assert_eq!(jobs.outstanding(), 0);
}

/// §6: hiding bumps `want`; a render queued before is superseded
/// (answered unrun, discarded); shown again, new demand is used.
#[test]
fn a_hidden_views_queued_render_is_superseded_and_showing_it_renders() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reach = svc.reach((1, 1));
    let v = jobs.view();
    ready(jobs.open(&svc, &v, &mut reach, bytes(1)).unwrap().wait()).unwrap();
    let go = hold(&svc);
    let before = jobs.render(&svc, &v, &mut reach, bytes(1), 0, 1.0, 10, 10, paid(10, 10)).unwrap();
    // Not answered while the supervisor is held: still waiting, its slot kept.
    let Got::Waiting(before) = before.take() else { panic!("answered while held") };
    assert_eq!(jobs.outstanding(), 1);
    let seq = v.bump();
    assert_eq!(seq, 1);
    go.send(()).unwrap();
    discarded(before.wait());
    let after = jobs.render(&svc, &v, &mut reach, bytes(1), 0, 1.0, 10, 10, paid(10, 10)).unwrap();
    assert!(ready(after.wait()).is_ok());
    status(&svc);
    assert_eq!(jobs.outstanding(), 0);
}

/// R228-01: a render pays for its box with the charge it brings; one
/// short of it is refused (`NoBudget`) before it's sent, and remembered
/// as nothing: paid in full, the same page renders.
#[test]
fn a_render_paid_short_of_its_box_is_refused() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reach = svc.reach((1, 1));
    let v = jobs.view();
    ready(jobs.open(&svc, &v, &mut reach, bytes(1)).unwrap().wait()).unwrap();
    let short = jobs.render(&svc, &v, &mut reach, bytes(1), 0, 1.0, 10, 10, paid(10, 9)).unwrap();
    assert_eq!(ready(short.wait()).err(), Some(PdfError::NoBudget));
    let full = jobs.render(&svc, &v, &mut reach, bytes(1), 0, 1.0, 10, 10, paid(10, 10)).unwrap();
    assert!(ready(full.wait()).is_ok());
}

/// §6: two views of one source, one closed: the other's demand stands.
#[test]
fn two_views_of_one_source_one_closed() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reach = svc.reach((1, 1));
    let (a, b) = (jobs.view(), jobs.view());
    let go = hold(&svc);
    let ra = jobs.open(&svc, &a, &mut reach, bytes(1)).unwrap();
    let rb = jobs.open(&svc, &b, &mut reach, bytes(1)).unwrap();
    a.close();
    go.send(()).unwrap();
    discarded(ra.wait());
    assert!(ready(rb.wait()).is_ok());
}

/// Shady #215 (R215-01): a closed view sends nothing. Its Open and Render
/// are refused `Unsent::Closed`, not `Full` (never retried), before a slot
/// is taken or the source reached: each source's lend dropped at once, no
/// job or answer holding its `want`, the helper untouched. Another view
/// of the source still sends.
#[test]
fn a_closed_view_sends_nothing() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reach = svc.reach((1, 1));
    let (closed, other) = (jobs.view(), jobs.view());
    closed.close();
    let (d, lend) = wire(1);
    assert_eq!(jobs.open(&svc, &closed, &mut reach, d).err(), Some(Unsent::Closed), "Open");
    assert!(lend.upgrade().is_none(), "Open: its lend dropped at once");
    let (d, lend) = wire(1);
    assert_eq!(jobs.render(&svc, &closed, &mut reach, d, 0, 1.0, 8, 8, paid(8, 8)).err(), Some(Unsent::Closed), "Render");
    assert!(lend.upgrade().is_none(), "Render: its lend dropped at once");
    assert_eq!((jobs.outstanding(), closed.holders()), (0, 1), "no slot; its want held by it alone");
    reach.close();
    assert_eq!(svc.mail_len(), 0, "never reached: no Close");
    let s = status(&svc);
    assert_eq!((s.spawns, s.docs, s.failed), (0, 0, 0), "the helper untouched");
    let a = jobs.open(&svc, &other, &mut reach, bytes(1)).expect("another view sends");
    assert_eq!(ready(a.wait()).map(|i| i.sizes.len()), Ok(1));
    // The job's slot goes as the supervisor drops it, after its reply:
    // past a round trip, it has.
    status(&svc);
    assert_eq!(jobs.outstanding(), 0);
}

/// Shady #215 (R215-01): `CLOSED` is never a wanted seq, even against
/// itself. Jobs sent at `CLOSED` (as only a caller past the table could)
/// are dropped unrun, their replies never sent; an answer at `CLOSED` is
/// discarded, whatever came back. Every slot is given back.
#[test]
fn closed_is_never_wanted_by_the_supervisor_or_an_answer() {
    let svc = service("fake:ok");
    let jobs = Jobs::default();
    let want = Arc::new(AtomicU64::new(CLOSED));
    let at_closed = |job: Job| Job::For { want: want.clone(), seq: CLOSED, _slot: jobs.slot().expect("a slot"), job: Box::new(job) };
    // Run, the Open would leave a failure record; either would spawn.
    let (open_tx, open_rx) = mpsc::channel();
    svc.send(at_closed(Job::Open(too_large(1), open_tx)));
    let (render_tx, render_rx) = mpsc::channel();
    svc.send(at_closed(Job::Render { doc: bytes(2), page: 0, scale: 1.0, box_w: 8, box_h: 8, reply: render_tx, charge: None }));
    let s = status(&svc);
    assert_eq!((s.spawns, s.failed), (0, 0), "neither ran");
    assert!(matches!(open_rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)), "the Open dropped unrun");
    assert!(matches!(render_rx.try_recv(), Err(mpsc::TryRecvError::Disconnected)), "the Render dropped unrun");
    assert_eq!(jobs.outstanding(), 0, "their slots back");
    let (tx, rx) = mpsc::channel();
    tx.send(Ok(7_u32)).unwrap();
    discarded(Answer { rx, want: want.clone(), seq: CLOSED, _slot: jobs.slot().expect("a slot") }.take());
    assert_eq!((jobs.outstanding(), Arc::strong_count(&want)), (0, 1));
}

/// §5–§6 bounds, while nothing is consumed: the table holds at most 48
/// (the 49th waits), and every Close, Retry and Gone posted meanwhile
/// coalesces into one entry a token, with one `Control` in the channel.
/// A view's `want` is held by it and its jobs and answers alone.
#[test]
fn the_table_holds_48_and_control_coalesces_while_nothing_is_consumed() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let go = hold(&svc);
    let v = jobs.view();
    let mut reaches: Vec<Reach> = (1..=4).map(|d| svc.reach((d, 1))).collect();
    let mut answers = Vec::new();
    for i in 0..PDF_JOBS_MAX {
        let r = &mut reaches[i % 4];
        let d = bytes(i as u32 % 4 + 1);
        answers.push(jobs.open(&svc, &v, r, d).expect("a slot"));
        assert_eq!(jobs.outstanding(), i + 1);
    }
    assert_eq!(jobs.open(&svc, &v, &mut reaches[0], bytes(1)).err(), Some(Unsent::Full), "the 49th waits");
    assert_eq!(jobs.render(&svc, &v, &mut reaches[0], bytes(1), 0, 1.0, 1, 1, paid(1, 1)).err(), Some(Unsent::Full));
    assert_eq!(jobs.outstanding(), PDF_JOBS_MAX);
    assert_eq!(v.holders(), 1 + 2 * PDF_JOBS_MAX, "the view, each job, each answer");
    for _ in 0..1000 {
        for r in &mut reaches {
            r.sent();
            r.close();
            r.retry();
        }
    }
    assert_eq!(svc.mail_len(), 4, "one entry a token");
    assert_eq!(svc.pokes(), 1, "one Control in the channel");
    reaches.pop().unwrap().gone();
    assert_eq!(svc.mail_len(), 4);
    // Answers dropped unread keep their slots while their jobs are queued:
    // the queue and the unconsumed answers hold 48 between them.
    drop(answers.drain(..PDF_JOBS_MAX / 2).collect::<Vec<_>>());
    assert_eq!(jobs.outstanding(), PDF_JOBS_MAX, "their jobs still queued");
    assert_eq!(jobs.open(&svc, &v, &mut reaches[0], bytes(1)).err(), Some(Unsent::Full), "still full");
    go.send(()).unwrap();
    for a in answers {
        assert!(ready(a.wait()).is_ok());
    }
    let s = status(&svc);
    assert_eq!(jobs.outstanding(), 0, "every job ended and every answer taken or dropped");
    assert_eq!(svc.mail_len(), 0, "taken");
    assert!(s.docs <= proto::DOCS_OPEN);
    drop(v);
}

/// §6's bound, at L = 16,384 and J = 48: tokens alive at a take that then
/// die, and tokens first reached by jobs sent after it. The shared map
/// never holds more than L + J = 16,432 entries, nor a batch taken more,
/// so the two together at most 32,864. Nothing posted is lost.
#[test]
fn the_mailbox_holds_at_most_16432_entries() {
    const L: u32 = 16_384;
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let v = jobs.view();
    // L tokens alive, each reached; each posts its Close.
    let mut alive: Vec<Reach> = (1..=L).map(|d| svc.reach((d, 1))).collect();
    let go = hold(&svc);
    for r in &mut alive {
        r.sent();
        r.close();
    }
    assert_eq!(svc.mail_len(), L as usize);
    go.send(()).unwrap();
    status(&svc);
    assert_eq!(svc.mail_len(), 0, "taken, detached");
    // After that take: all L die, and J new tokens are first reached by
    // jobs sent since, each closed.
    let go = hold(&svc);
    for r in alive.drain(..) {
        r.gone();
    }
    let mut new: Vec<Reach> = (L + 1..=L + PDF_JOBS_MAX as u32).map(|d| svc.reach((d, 1))).collect();
    let mut answers = Vec::new();
    for (i, r) in new.iter_mut().enumerate() {
        let d = bytes(L + 1 + i as u32);
        answers.push(jobs.open(&svc, &v, r, d).expect("a slot"));
        r.close();
    }
    assert_eq!(jobs.open(&svc, &v, &mut new[0], bytes(1)).err(), Some(Unsent::Full), "J is the table's");
    assert_eq!(svc.mail_len(), L as usize + PDF_JOBS_MAX, "L + J");
    assert!(svc.mail_len() <= 16_432);
    // More of the same coalesces: never more entries.
    for r in &mut new {
        r.retry();
        r.sent();
        r.close();
    }
    assert_eq!(svc.mail_len(), 16_432);
    go.send(()).unwrap();
    for a in answers {
        drop(a.wait());
    }
    let s = status(&svc);
    assert_eq!(svc.mail_len(), 0);
    assert_eq!(svc.batch_peak(), 16_432, "the largest batch, L + J");
    assert!(svc.batch_peak() + 16_432 <= 32_864);
    assert_eq!(s.failed, 0);
    assert_eq!(svc.pokes(), 0, "no Control left in the channel");
}

/// §6: `gone` absorbs close and retry; nothing merges back past it.
#[test]
fn gone_absorbs_close_and_retry() {
    let mut r = Retire { close: true, retry: true, gone: false };
    r.merge(Retire { gone: true, ..Retire::default() });
    assert_eq!(r, Retire { close: false, retry: false, gone: true });
    r.merge(Retire { close: true, retry: true, gone: false });
    assert_eq!(r, Retire { close: false, retry: false, gone: true }, "nothing after Gone");
    let mut c = Retire::default();
    c.merge(Retire { close: true, ..Retire::default() });
    c.merge(Retire { retry: true, ..Retire::default() });
    assert_eq!(c, Retire { close: true, retry: true, gone: false });
}

/// §6, no resurrection: a token's Gone closes it in the helper and drops
/// its failure records; it consumes its `Reach`, so nothing more can be
/// posted for it. A Close of a token never reached posts nothing.
#[test]
fn a_gone_token_is_closed_its_failures_dropped_and_nothing_follows() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let v = jobs.view();
    let mut reach = svc.reach((7, 1));
    let mut idle = svc.reach((8, 1));
    idle.close();
    assert_eq!(svc.mail_len(), 0, "never reached: no Close");
    // A failure record: past the wire's max, the helper untouched.
    assert_eq!(ready(jobs.open(&svc, &v, &mut reach, too_large(7)).unwrap().wait()).map(drop), Err(PdfError::TooLarge));
    ready(jobs.open(&svc, &v, &mut reach, bytes(7)).unwrap().wait()).map(drop).expect_err("remembered");
    assert_eq!(status(&svc).failed, 1);
    reach.gone();
    let s = status(&svc);
    assert_eq!((s.failed, s.docs, svc.mail_len()), (0, 0, 0));
    // A new token of it would be a new `doc`; the old one has no Reach.
    drop(idle);
}

/// §6: 10,000 open and close cycles over a few tokens: no closed set, and
/// `DocInfo`, failure records, the mailbox and the table stay bounded.
#[test]
fn ten_thousand_open_close_cycles_stay_bounded() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reaches: Vec<Reach> = (1..=5).map(|d| svc.reach((d, 1))).collect();
    for i in 0..10_000 {
        let v = jobs.view();
        let r = &mut reaches[i % 5];
        let d = bytes(i as u32 % 5 + 1);
        let a = jobs.open(&svc, &v, r, d).unwrap();
        if i % 2 == 0 {
            assert!(ready(a.wait()).is_ok());
        } else {
            drop(a);
        }
        drop(v);
        r.close();
        // An answer dropped unread keeps its slot till its job ends.
        assert!(jobs.outstanding() <= 2);
        assert!(svc.mail_len() <= 5);
    }
    let s = status(&svc);
    assert!(s.docs <= proto::DOCS_OPEN, "{}", s.docs);
    assert_eq!((s.failed, s.spawns, jobs.outstanding()), (0, 1, 0));
}

/// §5 "After the window": the supervisor held in an operation, Opens and
/// Renders of distinct wire sources queued behind it, the window gone.
/// Their sources outlive it (at most the table's 48 jobs), until the
/// supervisor sees shutdown and exits: then every lend drops, every
/// answer reads `Closed`, and the work budget is back to nothing.
#[test]
fn jobs_queued_when_the_window_goes_are_released_when_its_supervisor_exits() {
    let work: Work<u32> = Work::with_cap(64 << 20);
    let svc = Service::start_with(
        config("fake:ok"),
        Duration::from_secs(60),
        Reaper::new(Duration::from_secs(2)),
        Budget::new(1 << 40),
        Budget::new(1 << 40),
        work.handle(),
    )
    .unwrap();
    let mut jobs = Jobs::default();
    let v = jobs.view();
    let go = hold(&svc);
    let (mut weaks, mut answers, mut opens) = (Vec::new(), Vec::new(), Vec::new());
    for id in 1..=PDF_JOBS_MAX as u32 {
        let mut reach = svc.reach((id, 1));
        let (d, weak) = wire(id);
        weaks.push(weak);
        if id % 2 == 0 {
            answers.push(jobs.render(&svc, &v, &mut reach, d, 0, 1.0, 8, 8, paid(8, 8)).unwrap());
        } else {
            opens.push(jobs.open(&svc, &v, &mut reach, d).unwrap());
        }
    }
    let (d, extra) = wire(99);
    assert_eq!(jobs.open(&svc, &v, &mut svc.reach((99, 1)), d).err(), Some(Unsent::Full), "the table is full");
    assert!(extra.upgrade().is_none(), "refused, its lend dropped at once");
    assert_eq!(jobs.outstanding(), PDF_JOBS_MAX, "no more outlive it than the table holds");
    drop(svc);
    assert!(weaks.iter().all(|w| w.upgrade().is_some()), "held by their queued jobs");
    go.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while weaks.iter().any(|w| w.upgrade().is_some()) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(weaks.iter().all(|w| w.upgrade().is_none()), "released as the supervisor exits");
    for a in answers {
        assert_eq!(ready(a.wait()).map(drop), Err(PdfError::Closed));
    }
    for a in opens {
        assert_eq!(ready(a.wait()).map(drop), Err(PdfError::Closed));
    }
    assert_eq!((jobs.outstanding(), work.held()), (0, 0));
}

/// §6 order: a Close posted before the next job is sent is applied before
/// that job runs (the map is taken first), so a reopen re-streams: its
/// `DocInfo` gone first, then made again by the new Open. A Retry posted
/// the same way clears a remembered failure before the next Open.
#[test]
fn control_posted_before_a_job_is_applied_before_it_runs() {
    let svc = service("fake:ok");
    let mut jobs = Jobs::default();
    let mut reach = svc.reach((1, 1));
    let v = jobs.view();
    ready(jobs.open(&svc, &v, &mut reach, bytes(1)).unwrap().wait()).unwrap();
    assert_eq!(status(&svc).docs, 1);
    reach.close();
    assert_eq!(status(&svc).docs, 0, "closed before the next job ran");
    ready(jobs.open(&svc, &v, &mut reach, bytes(1)).unwrap().wait()).unwrap();
    assert_eq!(status(&svc).docs, 1, "re-streamed");
    // A remembered failure, then a Retry posted before the next Open.
    let mut other = svc.reach((2, 1));
    ready(jobs.open(&svc, &v, &mut other, too_large(2)).unwrap().wait()).map(drop).expect_err("too large");
    ready(jobs.open(&svc, &v, &mut other, bytes(2)).unwrap().wait()).map(drop).expect_err("remembered");
    other.retry();
    ready(jobs.open(&svc, &v, &mut other, bytes(2)).unwrap().wait()).expect("retried");
    assert_eq!(status(&svc).failed, 0);
}

/// §6: a bump never makes a view's `want` `CLOSED` (it stops one short),
/// and never reopens a closed view; ids are never reused.
#[test]
fn a_bump_never_closes_or_reopens_a_view() {
    let mut jobs = Jobs::default();
    let ids: Vec<u64> = (0..3).map(|_| jobs.view().id()).collect();
    assert_eq!(ids, [1, 2, 3]);
    let v = View { id: 9, want: Arc::new(std::sync::atomic::AtomicU64::new(CLOSED - 2)) };
    assert_eq!(v.bump(), CLOSED - 1);
    assert_eq!(v.bump(), CLOSED - 1, "never CLOSED by a bump");
    v.close();
    assert_eq!(v.bump(), CLOSED, "a closed view stays closed");
}

/// §6: one `Control` in the channel at most. A take before another job
/// leaves the poke set while its `Control` is still queued, so a post
/// then sends no second one; only that `Control`'s own take clears it.
#[test]
fn a_take_before_another_job_leaves_the_poke_while_its_control_is_queued() {
    let svc = service("fake:ok");
    let mut r = svc.reach((1, 1));
    let go = hold(&svc);
    let (go2, wait2) = mpsc::channel();
    let (held2, there2) = mpsc::channel();
    svc.send(Job::Hold { held: held2, go: wait2 });
    r.sent();
    r.close();
    assert_eq!(svc.pokes(), 1, "its Control queued behind the second hold");
    go.send(()).unwrap();
    there2.recv_timeout(Duration::from_secs(10)).expect("held again");
    assert_eq!(svc.mail_len(), 0, "taken before the second hold ran");
    r.retry();
    assert_eq!((svc.mail_len(), svc.pokes()), (1, 1), "no second Control");
    go2.send(()).unwrap();
    status(&svc);
    assert_eq!((svc.mail_len(), svc.pokes()), (0, 0));
}

/// The tests' resurrection count (`Service::resurrected`) sees what the
/// ledger's one `Reach` a live source rules out: an entry taken for a
/// token after its Gone was (here posted by a second `Reach` of it,
/// which only a test makes: `Service::reach` doesn't refuse one).
#[test]
fn an_entry_taken_after_its_tokens_gone_is_counted() {
    let svc = service("fake:ok");
    let first = svc.reach((1, 1));
    let mut again = svc.reach((1, 1));
    first.gone();
    status(&svc);
    assert_eq!((svc.resurrected(), svc.mail_len()), (0, 0), "its Gone taken");
    again.sent();
    again.close();
    status(&svc);
    assert_eq!(svc.resurrected(), 1);
    assert_eq!(svc.reaches((1, 1)), 2);
}
