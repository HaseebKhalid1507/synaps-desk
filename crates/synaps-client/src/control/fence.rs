//! The fences (§4.5, §5.3): each window's live grant and the desk's epoch,
//! stored by the UI thread, read by the control thread immediately before
//! it writes a read's reply. A reply built under a grant that has since
//! ended is dropped: the caller gets `not_allowed: stopped` (STOP moved the
//! epoch) or `grant_ended` (the window was switched off), never the
//! payload. A write whose check came before the store is ordered before
//! STOP, which is its linearization point.

use std::sync::atomic::{AtomicU64, Ordering};

use cards_spec::control::frame::WINDOWS_MAX;
use cards_spec::control::{Why, WindowId};

/// A grant as the fences hold it: its 64 random bits, never 0 (0 is no
/// grant).
pub type GrantKey = u64;

/// What a read was built under: the window, its grant, the epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seal {
    pub window: WindowId,
    pub grant: GrantKey,
    pub epoch: u64,
}

/// One desk process's fences: its epoch, and one grant slot per window
/// (`w1` is slot 0).
#[derive(Debug, Default)]
pub struct Fences {
    epoch: AtomicU64,
    grants: [AtomicU64; WINDOWS_MAX],
}

fn slot(w: WindowId) -> Option<usize> {
    usize::try_from(w.get()).ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < WINDOWS_MAX)
}

impl Fences {
    pub fn new() -> Self {
        Fences::default()
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// The window's live grant, if it has Any.
    pub fn grant(&self, w: WindowId) -> Option<GrantKey> {
        let g = self.grants[slot(w)?].load(Ordering::SeqCst);
        (g != 0).then_some(g)
    }

    /// The UI's store: the window's grant now (`None`: Off).
    pub(crate) fn set(&self, w: WindowId, g: Option<GrantKey>) {
        if let Some(i) = slot(w) {
            self.grants[i].store(g.unwrap_or(0), Ordering::SeqCst);
        }
    }

    /// STOP's store: every grant ends, then the epoch moves.
    pub(crate) fn stop(&self) {
        for g in &self.grants {
            g.store(0, Ordering::SeqCst);
        }
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    /// The control thread's check, immediately before writing: the seal
    /// still holds, or why not.
    pub fn check(&self, seal: &Seal) -> Result<(), Why> {
        if self.epoch() != seal.epoch {
            return Err(Why::Stopped);
        }
        if self.grant(seal.window) != Some(seal.grant) {
            return Err(Why::GrantEnded);
        }
        Ok(())
    }
}
