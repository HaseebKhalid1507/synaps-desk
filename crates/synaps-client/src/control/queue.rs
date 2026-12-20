//! The control thread's queue to the UI (§5.3), in the order the frames
//! came. Red: a queue of `calls` places alone, as before.

use std::sync::mpsc::{Receiver, RecvTimeoutError, SendError, SyncSender, TryRecvError, TrySendError, sync_channel};
use std::time::Duration;

use cards_spec::control::{CLI_CONNS_MAX, IN_FLIGHT_MAX};

use super::desk::ToDesk;

/// Calls and `desk.seen`s waiting for the UI's turns.
pub const TO_DESK_MAX: usize = 64;
/// Cancels past them.
pub const CANCEL_ROOM: usize = CLI_CONNS_MAX * IN_FLIGHT_MAX;

/// The queue: its two ends.
pub fn to_desk() -> (Tx, Rx) {
    with(TO_DESK_MAX, CANCEL_ROOM)
}

/// A queue with `calls` places (red: and no room for cancels).
pub fn with(calls: usize, _cancels: usize) -> (Tx, Rx) {
    let (tx, rx) = sync_channel(calls);
    (Tx { tx }, Rx { rx })
}

/// The control thread's end.
#[derive(Clone)]
pub struct Tx {
    tx: SyncSender<ToDesk>,
}

impl Tx {
    pub fn try_send(&self, m: ToDesk) -> Result<(), TrySendError<ToDesk>> {
        self.tx.try_send(m)
    }

    pub fn send(&self, m: ToDesk) -> Result<(), SendError<ToDesk>> {
        self.tx.send(m)
    }
}

/// The UI's end.
pub struct Rx {
    rx: Receiver<ToDesk>,
}

impl Rx {
    pub fn try_recv(&self) -> Result<ToDesk, TryRecvError> {
        self.rx.try_recv()
    }

    pub fn recv_timeout(&self, d: Duration) -> Result<ToDesk, RecvTimeoutError> {
        self.rx.recv_timeout(d)
    }
}
