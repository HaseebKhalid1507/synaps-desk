//! The control thread's queue to the UI (§5.3): one queue, in the order
//! the frames came, so a `desk.cancel` is never taken before the call it
//! withdraws.
//!
//! Calls and `desk.seen`s have [`TO_DESK_MAX`] places; a full queue
//! answers a call `overloaded` and a `desk.seen` not at all, at the thread.
//! Past those places there is room for [`CANCEL_ROOM`] cancels, so a full
//! queue never loses one: a waiter withdrawn while the UI is behind is
//! withdrawn when the UI gets there. That room bounds the cancels queued
//! at once, not those a connection sends over its life: a relay that keeps
//! every limit can still fill it under overload (a deadline frees the
//! relay's place as it sends the cancel, before the UI takes it). Past it
//! the connection ends (the lane's fail-closed, a fallback for overload,
//! not a sign of a bad peer), and the UI, told, cancels every call still
//! waiting.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SendError, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::time::Duration;

use cards_spec::control::{CLI_CONNS_MAX, IN_FLIGHT_MAX};

use super::desk::ToDesk;

/// Calls and `desk.seen`s waiting for the UI's turns.
pub const TO_DESK_MAX: usize = 64;
/// Cancels past them: room to withdraw, at once, every call a relay may
/// have in flight on every CLI connection (§5.3), each once. A bound on
/// the cancels queued at a time, not on how many a connection sends.
pub const CANCEL_ROOM: usize = CLI_CONNS_MAX * IN_FLIGHT_MAX;

/// The queue: its two ends.
pub fn to_desk() -> (Tx, Rx) {
    with(TO_DESK_MAX, CANCEL_ROOM)
}

/// A queue with `calls` places for calls and `desk.seen`s, and `cancels`
/// more for cancels (tests: small ones).
pub fn with(calls: usize, cancels: usize) -> (Tx, Rx) {
    let (tx, rx) = sync_channel(calls + cancels);
    let queued = Arc::new(AtomicUsize::new(0));
    (Tx { tx, queued: queued.clone(), calls }, Rx { rx, queued })
}

/// A call or a `desk.seen`: what takes one of the calls' places.
fn counted(m: &ToDesk) -> bool {
    matches!(m, ToDesk::Call { .. } | ToDesk::Seen { .. })
}

/// The control thread's end.
#[derive(Clone)]
pub struct Tx {
    tx: SyncSender<ToDesk>,
    /// Calls and `desk.seen`s in the queue.
    queued: Arc<AtomicUsize>,
    calls: usize,
}

impl Tx {
    /// `m`, if there's room for it: a call or a `desk.seen` in the calls'
    /// places, a cancel in any.
    pub fn try_send(&self, m: ToDesk) -> Result<(), TrySendError<ToDesk>> {
        let counted = counted(&m);
        let place = |n: usize| (n < self.calls).then_some(n + 1);
        if counted && self.queued.try_update(Ordering::SeqCst, Ordering::SeqCst, place).is_err() {
            return Err(TrySendError::Full(m));
        }
        self.tx.try_send(m).inspect_err(|_| {
            if counted {
                self.queued.fetch_sub(1, Ordering::SeqCst);
            }
        })
    }

    /// `m`, waiting for room: a connection's end (the thread waits, never
    /// the UI), and tests.
    pub fn send(&self, m: ToDesk) -> Result<(), SendError<ToDesk>> {
        let counted = counted(&m);
        if counted {
            self.queued.fetch_add(1, Ordering::SeqCst);
        }
        self.tx.send(m).inspect_err(|_| {
            if counted {
                self.queued.fetch_sub(1, Ordering::SeqCst);
            }
        })
    }
}

/// The UI's end.
pub struct Rx {
    rx: Receiver<ToDesk>,
    queued: Arc<AtomicUsize>,
}

impl Rx {
    /// The next message, if there's one.
    pub fn try_recv(&self) -> Result<ToDesk, TryRecvError> {
        self.rx.try_recv().inspect(|m| self.took(m))
    }

    /// The next message, within `d`.
    pub fn recv_timeout(&self, d: Duration) -> Result<ToDesk, RecvTimeoutError> {
        self.rx.recv_timeout(d).inspect(|m| self.took(m))
    }

    fn took(&self, m: &ToDesk) {
        if counted(m) {
            self.queued.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
