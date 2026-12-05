//! The pages lane's reader (agent pages, `pages/1`: synaps-cards
//! `docs/pages.md` §7.2, R2b of §10): where the desk looks for the `cards`
//! extension's socket, the checks before it is used, and the reader of its
//! two lists, the index and the deleted rows, by §7.2's twelve rules. No UI
//! yet, and nothing in the app starts it: pages are off.
//!
//! - [`candidate`]: where it looks, in §7.2's order and no other.
//! - [`info`]: what the socket's `info` must say before it is used.
//! - [`reader`]: the reader, without I/O. It says what to send
//!   ([`reader::Out`]) and is told what came back, one reply at a time, so a
//!   test can act between two replies, against a model of the lane or the
//!   real one.
//! - [`link`] and [`drive`] (Unix): one connection to the socket, and the
//!   reader driven over it.
//!
//! The extension's side is synaps-cards' `cards-ext` (`page/lane.rs`); its
//! framing is synaps-telemetry's (one JSON object a line, answered in
//! order), as the desk's `telemetry.rs` reads it.

use std::path::{Path, PathBuf};

#[cfg(unix)]
pub mod drive;
pub mod info;
#[cfg(unix)]
pub mod link;
pub mod reader;
pub mod rows;

pub use info::{Daemon, Info, Limits};
pub use reader::{Act, ActAnswer, Answer, Conn, Counts, Fate, LaneError, Listing, Out, Published, Reader};
pub use rows::{GoneRow, IndexRow};

/// `info.service`.
pub const SERVICE: &str = "synaps-pages";
/// `info.protocol`: the one this reader speaks.
pub const PROTOCOL: u64 = 1;
/// A launcher's forward of a remote daemon's socket
/// (`scripts/synaps-desktop-remote`).
pub const ENV_SOCKET: &str = "SYNAPS_PAGES_SOCKET";
/// The flag that names the socket outright.
pub const FLAG: &str = "--pages-socket";

/// Where the socket's path came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// `--pages-socket PATH`.
    Flag,
    /// A daemon proven on this machine: its run dir's socket.
    RunDir,
    /// `$SYNAPS_PAGES_SOCKET`: a launcher's forward.
    Env,
}

impl Via {
    pub fn describe(self) -> String {
        match self {
            Via::Flag => FLAG.into(),
            Via::RunDir => "the daemon's run dir".into(),
            Via::Env => format!("${ENV_SOCKET}"),
        }
    }
}

/// The socket a profile's daemon's `cards` serves in its run dir:
/// `synaps-pages.sock`, or `synaps-pages-<profile>.sock`.
pub fn socket_file(run_dir: &Path, profile: Option<&str>) -> PathBuf {
    run_dir.join(match profile.filter(|p| !p.is_empty()) {
        Some(p) => format!("{SERVICE}-{p}.sock"),
        None => format!("{SERVICE}.sock"),
    })
}

/// Where to look (§7.2), in this order and no other: `--pages-socket`;
/// else, for a daemon proven on this machine (`local`), its run dir's
/// socket, and the environment is never read; else `$SYNAPS_PAGES_SOCKET`.
/// For a remote daemon the local run dir is never read: no forward is no
/// pages, never this machine's own. Unix only.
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
