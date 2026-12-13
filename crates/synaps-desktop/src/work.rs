//! Open files' work (DESIGN §9.1): every job's scratch in one budget per
//! window, [`FILE_WORK_BYTES`], reserved from its input's size before the
//! job allocates and given back when it ends. A job the budget can't take
//! is refused, never started (its caller says so honestly). No GPUI.
//!
//! - **Jobs:** an edit's projection (its one build copy, Shady #175 P3) and
//!   a version's highlight preparation ([`crate::filetext::prepare`]).
//! - **One at a time** off the UI thread ([`Work::next`]): a job waits its
//!   turn in order; one queued for a version no longer wanted is dropped
//!   before it starts ([`Work::cancel`]).
//! - **At rest** nothing is held: every reservation is given back.
#![allow(dead_code, unused_variables, unused_imports, unused_mut, reason = "red: P1b's stubs")]

use std::collections::VecDeque;

/// Per window: all open files' scratch at once.
pub(crate) const FILE_WORK_BYTES: usize = 64 << 20;

/// A reservation: given back by [`Work::release`], once.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "a reservation is given back with `Work::release`"]
pub(crate) struct Job {
    bytes: usize,
}

impl Job {
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        todo!()
    }
}

/// The window's work budget and its queue of background jobs, by key
/// (`K`: what the job is for, so a queued one can be cancelled).
#[derive(Debug)]
pub(crate) struct Work<K> {
    cap: usize,
    held: usize,
    peak: usize,
    /// Background jobs waiting their turn: what each is for, and its
    /// reservation's size.
    queue: VecDeque<(K, usize)>,
    /// The background job running, if one is.
    running: Option<K>,
    /// Jobs refused for room (tests, measurements).
    pub(crate) refused: u64,
}

impl<K: PartialEq + Clone> Default for Work<K> {
    fn default() -> Self {
        Self::with_cap(FILE_WORK_BYTES)
    }
}

impl<K: PartialEq + Clone> Work<K> {
    pub(crate) fn with_cap(cap: usize) -> Self {
        Work { cap, held: 0, peak: 0, queue: VecDeque::new(), running: None, refused: 0 }
    }

    /// Scratch held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        todo!()
    }

    /// The most held at once.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        todo!()
    }

    /// `bytes` of scratch for a job starting now, or `None`: refused (it
    /// doesn't fit beside what other jobs hold).
    pub(crate) fn reserve(&mut self, bytes: usize) -> Option<Job> {
        todo!()
    }

    /// A job ended: its scratch given back.
    pub(crate) fn release(&mut self, job: Job) {
        todo!()
    }

    /// A background job for `key` (its scratch `bytes`), queued unless the
    /// same is queued or running.
    pub(crate) fn queue(&mut self, key: K, bytes: usize) {
        todo!()
    }

    /// The next background job to start, its scratch reserved: none while
    /// one runs. One the budget can't take now is refused and dropped
    /// (`Err`), so the queue never stalls behind it.
    pub(crate) fn next(&mut self) -> Option<Result<(K, Job), K>> {
        todo!()
    }

    /// The background job for `key` ended (or was dropped): its scratch
    /// given back, the next may start.
    pub(crate) fn done(&mut self, key: &K, job: Job) {
        todo!()
    }

    /// Queued jobs no longer wanted go before they start.
    pub(crate) fn cancel(&mut self, wanted: impl Fn(&K) -> bool) {
        todo!()
    }

    /// Jobs waiting (tests).
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        todo!()
    }

    /// The job running (tests).
    #[cfg(test)]
    pub(crate) fn running(&self) -> Option<&K> {
        todo!()
    }
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
