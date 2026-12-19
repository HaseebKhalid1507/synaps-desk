//! Open files' work (DESIGN §9.1): every job's scratch in one budget per
//! window, [`FILE_WORK_BYTES`], reserved from its input's size before the
//! job allocates and given back when it ends. A job the budget can't take
//! is refused, never started (its caller says so honestly). No GPUI.
//!
//! - **Jobs:** an edit's projection (its one build copy, Shady #175 P3) and
//!   a version's highlight preparation ([`crate::filetext::prepare`]).
//! - **Not a job:** a retained output's capture
//!   ([`crate::wirefiles::Wire`]): what it assembles across text parts, its
//!   prefix or its framing's tail (at most 1 MiB), held as a [`Guard`] for
//!   that moment on the UI thread, before the ledger evicts anything for
//!   it (R203-05); refused, the capture is.
//! - **One at a time** off the UI thread ([`Work::next`]): a job waits its
//!   turn in order; one queued for a version no longer wanted is dropped
//!   before it starts ([`Work::cancel`]).
//! - **At rest** nothing is held: every reservation is given back.
//! - **A guard** ([`Guard`]) is a reservation that its job's memory owns:
//!   given back when it is dropped, on whatever thread drops it, after
//!   what it covers (a job's memory and its guard drop together, the
//!   guard last), never when the UI stops wanting the job. Exchanged
//!   between a job's phases at once ([`Guard::exchange`]): what the
//!   budget holds never passes its cap, whichever thread takes or gives
//!   back.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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

/// A reservation its job's memory owns: given back when dropped, on
/// whatever thread drops it ([`Work::guard`]).
#[derive(Debug)]
#[must_use = "a guard holds its reservation until it is dropped"]
pub(crate) struct Guard {
    bytes: usize,
    cap: usize,
    ledger: Arc<Ledger>,
}

impl Guard {
    /// What it holds.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Exchanged for `bytes`, at once: what it holds given back and
    /// `bytes` taken, if that fits beside what else is held (fewer bytes
    /// always do); else nothing changes (`false`).
    pub(crate) fn exchange(&mut self, bytes: usize) -> bool {
        let ok = self.ledger.change(self.cap, self.bytes, bytes, 0);
        if ok {
            self.bytes = bytes;
        }
        ok
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.ledger.change(self.cap, self.bytes, 0, 0);
    }
}

/// A budget's handle for another thread: it takes guards and nothing else
/// ([`Work::handle`]), so the PDF supervisor reserves an Open's stream
/// buffer from its window's budget (`p3b-source.md` §5).
#[cfg_attr(not(all(feature = "pdf", target_os = "linux")), allow(dead_code))]
#[derive(Clone, Debug)]
pub(crate) struct Reserve {
    cap: usize,
    ledger: Arc<Ledger>,
}

#[cfg_attr(not(all(feature = "pdf", target_os = "linux")), allow(dead_code))]
impl Reserve {
    /// A budget of its own, of `cap` (a supervisor with no window's).
    pub(crate) fn own(cap: usize) -> Self {
        Reserve { cap, ledger: Arc::default() }
    }

    /// `bytes` held till the guard drops, if they fit beside what else
    /// is held.
    pub(crate) fn guard(&self, bytes: usize) -> Option<Guard> {
        self.ledger.change(self.cap, 0, bytes, 0).then(|| Guard { bytes, cap: self.cap, ledger: self.ledger.clone() })
    }

    /// Tests: a handle on what it holds ([`Witness`]).
    #[cfg(test)]
    pub(crate) fn witness(&self) -> Witness {
        Witness(self.ledger.clone())
    }
}

/// What a budget holds, and the most it held at once: shared with its
/// guards, changed by whichever thread takes or gives back.
#[derive(Debug, Default)]
struct Ledger {
    held: AtomicUsize,
    peak: AtomicUsize,
    /// Tests: each change's heap, as [`Work::watch`] asked.
    #[cfg(test)]
    watch: std::sync::Mutex<Option<Watch>>,
}

impl Ledger {
    /// `back` given back and `add` taken at once, if what is held then,
    /// with room for `then` more, fits in `cap` (else nothing changes).
    fn change(&self, cap: usize, back: usize, add: usize, then: usize) -> bool {
        let next = |h: usize| (h - back).checked_add(add).filter(|n| n.saturating_add(then) <= cap);
        let Ok(was) = self.held.try_update(Ordering::AcqRel, Ordering::Acquire, next) else { return false };
        let now = was - back + add;
        self.peak.fetch_max(now, Ordering::AcqRel);
        #[cfg(test)]
        if let Some(w) = self.watch.lock().expect("the watch").as_mut()
            && w.seen.len() < w.seen.capacity()
        {
            w.seen.push((crate::heap::held_by(w.account), now));
        }
        true
    }
}

/// Tests: what a budget holds, read through a handle of its own (it
/// outlives the window whose budget it is).
#[cfg(test)]
pub(crate) struct Witness(Arc<Ledger>);

#[cfg(test)]
impl Witness {
    pub(crate) fn held(&self) -> usize {
        self.0.held.load(Ordering::Acquire)
    }

    /// The most it held at once.
    #[cfg_attr(not(all(feature = "pdf", target_os = "linux")), allow(dead_code))]
    pub(crate) fn peak(&self) -> usize {
        self.0.peak.load(Ordering::Acquire)
    }
}

/// Tests: an account's heap ([`crate::heap::held_by`]) and what the
/// budget held, after each change.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct Watch {
    pub(crate) account: usize,
    pub(crate) seen: Vec<(isize, usize)>,
}

/// The window's work budget and its queue of background jobs, by key
/// (`K`: what the job is for, so a queued one can be cancelled).
#[derive(Debug)]
pub(crate) struct Work<K> {
    cap: usize,
    ledger: Arc<Ledger>,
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
        Work { cap, ledger: Arc::default(), queue: VecDeque::new(), running: None, refused: 0 }
    }

    /// Scratch held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.ledger.held.load(Ordering::Acquire)
    }

    /// The most held at once.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.ledger.peak.load(Ordering::Acquire)
    }

    /// Tests: a handle on what it holds, of its own ([`Witness`]).
    #[cfg(test)]
    pub(crate) fn witness(&self) -> Witness {
        Witness(self.ledger.clone())
    }

    /// Its handle for another thread: guards from this same budget. (Its
    /// window's supervisor takes it in P3b-1b slice 3b.)
    #[cfg_attr(not(all(test, feature = "pdf", target_os = "linux")), allow(dead_code))]
    pub(crate) fn handle(&self) -> Reserve {
        Reserve { cap: self.cap, ledger: self.ledger.clone() }
    }

    /// Tests: from now on, after each change, `account`'s heap and what
    /// is held (at most `n` changes).
    #[cfg(test)]
    pub(crate) fn watch(&self, account: usize, n: usize) {
        *self.ledger.watch.lock().expect("the watch") = Some(Watch { account, seen: Vec::with_capacity(n) });
    }

    /// Tests: what [`Work::watch`] saw.
    #[cfg(test)]
    pub(crate) fn seen(&self) -> Vec<(isize, usize)> {
        self.ledger.watch.lock().expect("the watch").as_ref().map(|w| w.seen.clone()).unwrap_or_default()
    }

    /// `bytes` of scratch for a job starting now, or `None`: refused (it
    /// doesn't fit beside what other jobs hold).
    pub(crate) fn reserve(&mut self, bytes: usize) -> Option<Job> {
        if !self.ledger.change(self.cap, 0, bytes, 0) {
            self.refused += 1;
            return None;
        }
        Some(Job { bytes })
    }

    /// [`Work::reserve`], as a [`Guard`]: given back when dropped.
    pub(crate) fn guard(&mut self, bytes: usize) -> Option<Guard> {
        if !self.ledger.change(self.cap, 0, bytes, 0) {
            self.refused += 1;
            return None;
        }
        Some(Guard { bytes, cap: self.cap, ledger: self.ledger.clone() })
    }

    /// `bytes` a job's input owns from the moment it's taken (a
    /// document's source out of its event, R187-06), charged till the job
    /// ends: taken only with room beside it for `then` more (the scratch
    /// it reserves as it starts). `None`: refused, nothing charged.
    pub(crate) fn hold(&mut self, bytes: usize, then: usize) -> Option<Job> {
        if !self.ledger.change(self.cap, 0, bytes, then) {
            self.refused += 1;
            return None;
        }
        Some(Job { bytes })
    }

    /// A job ended: its scratch given back.
    pub(crate) fn release(&mut self, job: Job) {
        self.ledger.change(self.cap, job.bytes, 0, 0);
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
