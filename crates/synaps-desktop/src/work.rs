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
        self.bytes
    }
}

/// Red (slice 3's tests first): a guard in name only. Never exchanged,
/// never given back.
#[derive(Debug)]
#[must_use]
pub(crate) struct Guard {
    bytes: usize,
}

impl Guard {
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn exchange(&mut self, _bytes: usize) -> bool {
        false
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
        self.held
    }

    /// The most held at once.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }

    /// `bytes` of scratch for a job starting now, or `None`: refused (it
    /// doesn't fit beside what other jobs hold).
    pub(crate) fn reserve(&mut self, bytes: usize) -> Option<Job> {
        if bytes > self.cap - self.held {
            self.refused += 1;
            return None;
        }
        self.held += bytes;
        self.peak = self.peak.max(self.held);
        Some(Job { bytes })
    }

    /// Red: [`Work::reserve`] as a [`Guard`].
    pub(crate) fn guard(&mut self, bytes: usize) -> Option<Guard> {
        self.reserve(bytes).map(|j| Guard { bytes: j.bytes })
    }

    /// Red: nothing watched.
    #[cfg(test)]
    pub(crate) fn watch(&self, _account: usize, _n: usize) {}

    /// Red: nothing seen.
    #[cfg(test)]
    pub(crate) fn seen(&self) -> Vec<(isize, usize)> {
        Vec::new()
    }

    /// `bytes` a job's input owns from the moment it's taken (a
    /// document's source out of its event, R187-06), charged till the job
    /// ends: taken only with room beside it for `then` more (the scratch
    /// it reserves as it starts). `None`: refused, nothing charged.
    pub(crate) fn hold(&mut self, bytes: usize, then: usize) -> Option<Job> {
        if bytes.saturating_add(then) > self.cap - self.held {
            self.refused += 1;
            return None;
        }
        self.held += bytes;
        self.peak = self.peak.max(self.held);
        Some(Job { bytes })
    }

    /// A job ended: its scratch given back.
    pub(crate) fn release(&mut self, job: Job) {
        self.held -= job.bytes;
    }

    /// A background job for `key` (its scratch `bytes`), queued unless the
    /// same is running. Queued already: in its place, its scratch the
    /// latest asked for (its input is too, R178-04).
    pub(crate) fn queue(&mut self, key: K, bytes: usize) {
        if self.running.as_ref() == Some(&key) {
            return;
        }
        match self.queue.iter_mut().find(|(k, _)| *k == key) {
            Some((_, b)) => *b = bytes,
            None => self.queue.push_back((key, bytes)),
        }
    }

    /// The next background job to start, its scratch reserved: none while
    /// one runs. One the budget can't take now is refused and dropped
    /// (`Err`), so the queue never stalls behind it.
    pub(crate) fn next(&mut self) -> Option<Result<(K, Job), K>> {
        if self.running.is_some() {
            return None;
        }
        let (key, bytes) = self.queue.pop_front()?;
        Some(match self.reserve(bytes) {
            Some(job) => {
                self.running = Some(key.clone());
                Ok((key, job))
            }
            None => Err(key),
        })
    }

    /// The background job for `key` ended (or was dropped): its scratch
    /// given back, the next may start.
    pub(crate) fn done(&mut self, key: &K, job: Job) {
        if self.running.as_ref() == Some(key) {
            self.running = None;
        }
        self.release(job);
    }

    /// Queued jobs no longer wanted go before they start.
    pub(crate) fn cancel(&mut self, wanted: impl Fn(&K) -> bool) {
        self.queue.retain(|(k, _)| wanted(k));
    }

    /// Jobs waiting.
    pub(crate) fn queued(&self) -> usize {
        self.queue.len()
    }

    /// The job running (tests).
    #[cfg(test)]
    pub(crate) fn running(&self) -> Option<&K> {
        self.running.as_ref()
    }
}

#[cfg(test)]
#[path = "work_tests.rs"]
mod tests;
