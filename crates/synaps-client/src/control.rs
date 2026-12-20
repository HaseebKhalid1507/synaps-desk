//! App control's desk side (synaps-cards `docs/control.md` v4.1, D2a): the
//! desk's end of the control lane, with the reads and no verbs. Nothing in
//! the app starts it yet: Any is never on, so no thread, socket, timer or
//! table exists (§1.7).
//!
//! - [`candidate`]: where the desk looks for the relay's socket (§1.3), in
//!   pages' order and no other.
//! - [`fence`]: each window's live grant and the desk's epoch, as the UI
//!   last stored them; the control thread checks them immediately before
//!   it writes a read's reply (§4.5).
//! - [`table`]: the replay table (§3.6), the UI thread's: one entry per
//!   request id, its lookup, its waiters, STOP's and Off's transitions, its
//!   cap and its reservation bucket.
//! - [`audit`]: one line per call, allowed or refused, in a ring; the `log`
//!   read (§4.5, §4.6).
//! - [`desk`]: the UI thread's part, one message a turn: grants (Off or Any
//!   per window, never saved), STOP and the epoch, the table, the audit,
//!   and the three reads `state`, `commands` and `log`.
//! - [`queue`]: the control thread's queue to the UI, in the order the
//!   frames came: calls in their places, and room past them for cancels.
//! - [`lane`] (Unix): the control thread. It dials the relay, says `hello`,
//!   `desk.hello` and the first summary at once, holds the relay to this
//!   desk's daemon, takes `desk.call`, `desk.cancel` and `desk.seen` to the
//!   UI, writes replies in any order, sends summaries on change at most 4 a
//!   second, and redials from 1 s doubling to 30 s.
//!
//! The relay is synaps-cards' `cards-ext` (`control/`); every frame and
//! bound is `cards_spec::control`'s, the same code the relay runs.

use std::path::{Path, PathBuf};

pub mod audit;
mod bucket;
pub mod desk;
pub mod fence;
#[cfg(unix)]
pub mod lane;
pub mod queue;
pub mod table;

pub use cards_spec::control as spec;
pub use desk::{Desk, Known, Ran, Reads, Reply, ToDesk};
pub use fence::{Fences, Seal};

/// The flag that names the socket outright.
pub const FLAG: &str = "--control-socket";
/// A launcher's forward of a remote daemon's lane.
pub const ENV_SOCKET: &str = spec::SOCKET_ENV;

/// Where the socket's path came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// `--control-socket PATH`.
    Flag,
    /// A daemon proven on this machine: its run dir's socket.
    RunDir,
    /// `$SYNAPS_DESK_CONTROL_SOCKET`: a launcher's forward.
    Env,
}

/// The socket a profile's daemon's `cards` serves in its run dir:
/// `synaps-desk-control.sock`, or `synaps-desk-control-<profile>.sock`.
pub fn socket_file(run_dir: &Path, profile: Option<&str>) -> PathBuf {
    run_dir.join(match profile.filter(|p| !p.is_empty()) {
        Some(p) => format!("{}-{p}.sock", spec::SOCKET),
        None => format!("{}.sock", spec::SOCKET),
    })
}

/// Where to look (§1.3), in pages' order and no other: `--control-socket`;
/// else, for a daemon proven on this machine (`local`), its run dir's
/// socket, and the environment is never read; else
/// `$SYNAPS_DESK_CONTROL_SOCKET`. For a remote daemon the local run dir is
/// never read. Unix only: Windows has no lane before D6.
pub fn candidate(local: bool, run_dir: &Path, profile: Option<&str>, flag: Option<&str>, env: Option<&str>) -> Option<(PathBuf, Via)> {
    if !cfg!(unix) {
        return None;
    }
    let given = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = given(flag) {
        return Some((p, Via::Flag));
    }
    if local {
        return Some((socket_file(run_dir, profile), Via::RunDir));
    }
    given(env).map(|p| (p, Via::Env))
}

#[cfg(test)]
mod tests;
