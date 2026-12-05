//! One connection to the pages socket (Unix): connect by a deadline, check
//! the server is this user before a byte is sent, ask `info` and check it,
//! then lines out and lines in, in order.

use std::io;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use super::info::{Daemon, Info};
use super::reader::Answer;

/// Why a socket wasn't used, and whether nothing was there at all (no
/// socket file, or no listener on it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unused {
    pub why: String,
    pub nothing_there: bool,
}

/// One connection, its `info` checked.
pub struct Link {
    #[allow(dead_code)]
    stream: UnixStream,
    pub info: Info,
}

impl Link {
    /// Connect to `path` by `by`, check the server runs as `uid` (this
    /// user's, outside tests), ask `info`, and hold it to `daemon`.
    pub fn open(path: &Path, daemon: &Daemon, uid: u32, by: Instant) -> Result<Link, Unused> {
        let _ = (path, daemon, uid, by);
        Err(Unused { why: "not built".into(), nothing_there: false })
    }

    /// Send one request line.
    pub fn send(&mut self, id: u64, method: &str, params: &Value) -> io::Result<()> {
        let _ = (id, method, params);
        Err(io::Error::other("not built"))
    }

    /// The next reply line by `by`: its id, its length and what it said.
    /// `Ok(None)`: none by then. `Err`: the connection is over (closed, a
    /// line that isn't a reply, a line over the limit), in one line.
    pub fn recv(&mut self, by: Instant) -> Result<Option<(u64, usize, Answer)>, String> {
        let _ = by;
        Err("not built".into())
    }
}

/// This process's user.
pub fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}
