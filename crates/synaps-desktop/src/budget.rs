//! A byte budget, and charges against it that follow what they pay for:
//! dropped with it, wherever that is. The PDF helpers' (`pdf_host`), and
//! a window's viewers' ([`crate::images::VIEWER_BYTES`]): its image
//! viewers' decodes and its PDFs' rasters, each from before it's made
//! until it's let go of (P3b-1c-2, R228-01). A viewers' budget wakes its
//! window when room comes back after it refused some ([`Budget::waking`]).

use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub(crate) struct Budget {
    pub(crate) cap: u64,
    state: Mutex<State>,
    /// Told once each time room comes back after a refusal.
    wake: Option<async_channel::Sender<()>>,
}

#[derive(Debug, Default)]
struct State {
    used: u64,
    /// A take was refused, and nothing has been let go of since.
    refused: bool,
}

/// Bytes held from a [`Budget`] until dropped.
#[derive(Debug)]
pub(crate) struct Charge {
    budget: Arc<Budget>,
    bytes: u64,
}

impl Budget {
    #[cfg_attr(not(any(test, all(feature = "pdf", target_os = "linux"))), allow(dead_code))]
    pub(crate) fn new(cap: u64) -> Arc<Self> {
        Arc::new(Budget { cap, state: Mutex::default(), wake: None })
    }

    /// One whose release after a refusal is told on its receiver, once
    /// till the next refusal: what was refused can be asked for again.
    pub(crate) fn waking(cap: u64) -> (Arc<Self>, async_channel::Receiver<()>) {
        let (tx, rx) = async_channel::bounded(1);
        (Arc::new(Budget { cap, state: Mutex::default(), wake: Some(tx) }), rx)
    }

    /// `bytes` held, if they fit.
    pub(crate) fn take(self: &Arc<Self>, bytes: u64) -> Option<Charge> {
        let mut st = self.lock();
        match st.used.checked_add(bytes).filter(|&n| n <= self.cap) {
            Some(next) => {
                st.used = next;
                Some(Charge { budget: self.clone(), bytes })
            }
            None => {
                st.refused = true;
                None
            }
        }
    }

    /// A take was refused, and nothing has been let go of since.
    pub(crate) fn waits(&self) -> bool {
        self.lock().refused
    }

    /// What its charges hold now (tests).
    #[cfg(test)]
    pub(crate) fn used(&self) -> u64 {
        self.lock().used
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `bytes` let go of; a refusal since the last is told.
    fn release(&self, bytes: u64) {
        let mut st = self.lock();
        st.used -= bytes;
        if std::mem::take(&mut st.refused)
            && let Some(w) = &self.wake
        {
            let _ = w.try_send(());
        }
    }
}

impl Charge {
    #[cfg_attr(not(all(feature = "pdf", target_os = "linux")), allow(dead_code))]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Made `to`, if that's less: what it pays for came out smaller.
    pub(crate) fn shrink(&mut self, to: u64) {
        if to <= self.bytes {
            self.budget.release(self.bytes - to);
            self.bytes = to;
        }
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A take that fits is held till dropped; one that doesn't is refused,
    /// and the next release after it is told once (not before, not again
    /// till another refusal).
    #[test]
    fn a_release_after_a_refusal_is_told_once() {
        let (b, woken) = Budget::waking(10);
        let mut a = b.take(6).expect("fits");
        assert_eq!(b.used(), 6);
        let c = b.take(4).expect("fits, to the byte");
        drop(c);
        assert!(woken.try_recv().is_err(), "nothing was refused");
        assert!(!b.waits());
        assert!(b.take(5).is_none(), "past its cap");
        assert!(b.waits());
        assert_eq!(b.used(), 6);
        a.shrink(2);
        assert_eq!(b.used(), 2);
        assert!(woken.try_recv().is_ok() && !b.waits(), "room back after a refusal");
        drop(a);
        assert_eq!(b.used(), 0);
        assert!(woken.try_recv().is_err(), "told once");
        let quiet = Budget::new(1);
        assert!(quiet.take(2).is_none());
        drop(quiet.take(1));
        assert_eq!(quiet.used(), 0);
    }

    /// A shrink to its own size lets nothing go: what was refused stays
    /// waiting, untold (a wake there would ask for it again for nothing).
    #[test]
    fn a_shrink_to_its_size_lets_nothing_go() {
        let (b, woken) = Budget::waking(10);
        let mut a = b.take(6).expect("fits");
        assert!(b.take(5).is_none());
        a.shrink(6);
        assert_eq!((a.bytes(), b.used()), (6, 6));
        assert!(b.waits(), "still refused");
        assert!(woken.try_recv().is_err(), "nothing came back");
        a.shrink(7);
        assert_eq!((a.bytes(), b.used()), (6, 6), "never grown");
        assert!(b.waits() && woken.try_recv().is_err());
        a.shrink(5);
        assert_eq!((a.bytes(), b.used()), (5, 5));
        assert!(woken.try_recv().is_ok() && !b.waits(), "a byte back");
    }
}
