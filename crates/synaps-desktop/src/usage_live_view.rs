//! Usage's Live now band drawn (Ledger port spec §2 `live`): the sessions
//! not at rest on the daemon this window is attached to
//! ([`crate::usage_live`]), each with its tape from the store, and the
//! other hosts a line each.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app::AppView;
use crate::usage::Tape;
use crate::usage_live::Live;

/// A session that sent more since its tape was asked has it asked again
/// at most this often (a turn's end asks at once).
pub(crate) const TAPE_EVERY: Duration = Duration::from_secs(30);

/// A live session's tape as held: what the store said (or why not), when
/// it was asked, and the list's messages and busy for the session then.
#[derive(Clone, Debug)]
pub(crate) struct Held {
    pub at: Instant,
    pub messages: usize,
    pub busy: bool,
    pub got: Option<Result<Arc<Tape>, String>>,
}

impl AppView {
    /// The band's data, now.
    pub(crate) fn live_now(&self) -> Live {
        Live::default()
    }

    /// Tests: what Live now drew, said.
    #[cfg(test)]
    pub(crate) fn live_said(&self) -> Vec<String> {
        self.usage.said.borrow().clone()
    }
}
