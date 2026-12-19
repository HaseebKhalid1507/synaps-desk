//! A window's PDF demand (`p3b-source.md` §5–§6): its views, each with
//! what it wants now; at most [`PDF_JOBS_MAX`] jobs outstanding, each slot
//! held from its send until its job has ended and its answer has been
//! taken or discarded. No GPUI. Its caller is the window's viewers
//! ([`crate::pdf_window`]).
#![cfg_attr(not(test), allow(dead_code))]

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use crate::pdf_host::{Charge, DocBytes, DocInfo, Job, PdfError, Raster, Reach, Service};

/// Open and Render jobs sent and not yet answered and consumed, a window.
pub(crate) const PDF_JOBS_MAX: usize = 48;
/// A closed view's `want`: never a job's wanted seq (see [`wanted`]).
pub(crate) const CLOSED: u64 = u64::MAX;

/// A job sent at `seq` for a view whose `want` this is: still wanted,
/// so run by the supervisor and used by its answer. Never at
/// [`CLOSED`], even against itself (Shady #215, R215-01).
pub(crate) fn wanted(want: &AtomicU64, seq: u64) -> bool {
    seq != CLOSED && want.load(Ordering::Acquire) == seq
}

/// A view (a tab's viewer instance): its id, never reused in its window,
/// and what it wants now, its `seq` or [`CLOSED`]. Each of its jobs has a
/// clone of `want`; one dequeued when `want` has moved on is answered
/// [`PdfError::Closed`], unrun. Closed, it sends nothing
/// ([`Unsent::Closed`]). Dropped, it's closed.
pub(crate) struct View {
    id: u64,
    want: Arc<AtomicU64>,
}

impl View {
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn seq(&self) -> u64 {
        self.want.load(Ordering::Acquire)
    }

    /// Hidden, or a newer plan: what it wanted before is superseded.
    pub(crate) fn bump(&self) -> u64 {
        let _ = self.want.try_update(Ordering::AcqRel, Ordering::Acquire, |s| s.checked_add(1).filter(|&n| n < CLOSED));
        self.seq()
    }

    /// Closed: nothing is sent; its queued jobs are answered unrun.
    pub(crate) fn close(&self) {
        self.want.store(CLOSED, Ordering::Release);
    }

    /// Tests: its `want`'s holders (it and its jobs and answers).
    #[cfg(test)]
    pub(crate) fn holders(&self) -> usize {
        Arc::strong_count(&self.want)
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.close();
    }
}

/// Why a job wasn't sent.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unsent {
    /// The table is full: the demand waits, sent once a slot is back.
    Full,
    /// Its view is closed: nothing is ever sent for it, so never retried.
    Closed,
}

/// A window's outstanding jobs: views made here, and a slot a job.
#[derive(Debug, Default)]
pub(crate) struct Jobs {
    used: Arc<AtomicUsize>,
    views: u64,
}

/// A job's slot, held by the job and by its answer: given back once both
/// are dropped (the job ended, answered or unrun; its answer taken or
/// discarded), on whatever thread. So the supervisor's queue and the
/// answers not yet consumed hold at most [`PDF_JOBS_MAX`] between them.
#[derive(Clone, Debug)]
pub(crate) struct Slot {
    _held: Arc<Taken>,
}

#[derive(Debug)]
struct Taken(Arc<AtomicUsize>);

impl Drop for Taken {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Jobs {
    pub(crate) fn view(&mut self) -> View {
        self.views += 1;
        View { id: self.views, want: Arc::new(AtomicU64::new(0)) }
    }

    /// Jobs sent that haven't ended, or whose answers haven't been taken
    /// or discarded.
    pub(crate) fn outstanding(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    fn slot(&self) -> Option<Slot> {
        self.used.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < PDF_JOBS_MAX).then_some(n + 1)).ok()?;
        Some(Slot { _held: Arc::new(Taken(self.used.clone())) })
    }

    fn send<T>(
        &self,
        svc: &Service,
        v: &View,
        reach: &mut Reach,
        job: impl FnOnce(mpsc::Sender<Result<T, PdfError>>) -> Job,
    ) -> Result<Answer<T>, Unsent> {
        // Closed: refused before a slot is taken or the source reached.
        let seq = v.seq();
        if seq == CLOSED {
            return Err(Unsent::Closed);
        }
        let slot = self.slot().ok_or(Unsent::Full)?;
        let (tx, rx) = mpsc::channel();
        svc.send(Job::For { want: v.want.clone(), seq, _slot: slot.clone(), job: Box::new(job(tx)) });
        reach.sent();
        Ok(Answer { rx, want: v.want.clone(), seq, _slot: slot })
    }

    /// `d` opened for `v`. Not sent ([`Unsent`]), `d` is dropped at once.
    pub(crate) fn open(&self, svc: &Service, v: &View, reach: &mut Reach, d: DocBytes) -> Result<Answer<DocInfo>, Unsent> {
        self.send(svc, v, reach, |tx| Job::Open(d, tx))
    }

    /// Page `page` of `d` rendered for `v`, its bytes paid by `charge`
    /// (R228-01: its window's viewers' budget, reserved by the caller).
    /// Not sent ([`Unsent`]), `d` and `charge` are dropped at once.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render(
        &self,
        svc: &Service,
        v: &View,
        reach: &mut Reach,
        d: DocBytes,
        page: u32,
        scale: f32,
        box_w: u16,
        box_h: u16,
        charge: Charge,
    ) -> Result<Answer<Raster>, Unsent> {
        self.send(svc, v, reach, |reply| Job::Render { doc: d, page, scale, box_w, box_h, reply, charge: Some(charge) })
    }
}

/// A job's answer, awaited: its slot held till it's taken or dropped.
#[derive(Debug)]
pub(crate) struct Answer<T> {
    rx: mpsc::Receiver<Result<T, PdfError>>,
    want: Arc<AtomicU64>,
    seq: u64,
    _slot: Slot,
}

/// What [`Answer::take`] found.
#[derive(Debug)]
pub(crate) enum Got<T> {
    /// For its view at the seq it was sent: used. A reply never sent (the
    /// supervisor gone) reads as [`PdfError::Closed`].
    Ready(Result<T, PdfError>),
    /// Its view moved on or closed: dropped (a raster's charge and every
    /// lend with it), its slot back.
    Discarded,
    Waiting(Answer<T>),
}

impl<T> Answer<T> {
    pub(crate) fn take(self) -> Got<T> {
        match self.rx.try_recv() {
            Ok(r) => self.got(r),
            Err(mpsc::TryRecvError::Disconnected) => self.got(Err(PdfError::Closed)),
            Err(mpsc::TryRecvError::Empty) => Got::Waiting(self),
        }
    }

    fn got(self, r: Result<T, PdfError>) -> Got<T> {
        if wanted(&self.want, self.seq) { Got::Ready(r) } else { Got::Discarded }
    }

    /// Tests: waits for its answer (10 s at most).
    #[cfg(test)]
    pub(crate) fn wait(self) -> Got<T> {
        match self.rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(r) => self.got(r),
            Err(mpsc::RecvTimeoutError::Disconnected) => self.got(Err(PdfError::Closed)),
            Err(mpsc::RecvTimeoutError::Timeout) => Got::Waiting(self),
        }
    }
}

#[cfg(test)]
#[path = "pdf_jobs_tests.rs"]
mod tests;
