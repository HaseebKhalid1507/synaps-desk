//! What the socket's `info` must say before a byte more is sent (§7.2):
//! `synaps-pages`, protocol 1, serving the daemon this window is attached
//! to (its `Welcome`'s pid and profile). That last check catches a wrong
//! socket (another host's, another profile's). It is a consistency check,
//! not an identity: the identity is `store`.

use serde_json::Value;

use crate::protocol::Welcome;

/// The daemon this window is attached to, as its `Welcome` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Daemon {
    pub pid: u32,
    /// `None` for the default profile (an empty name is none).
    pub profile: Option<String>,
}

impl Daemon {
    pub fn of(w: &Welcome) -> Daemon {
        Daemon { pid: w.pid, profile: w.profile.clone().filter(|p| !p.is_empty()) }
    }
}

/// `info.limits`, as far as this reader uses them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// A reply line's most: a line over it is the lane's fault (rule 9).
    pub max_response_bytes: usize,
    /// The changes a `wait` can answer from (256).
    pub changes_kept: u64,
    /// The store's pages (64): a restore's `full` names it.
    pub pages_max: u64,
    /// `pages.gone`'s `limit`, at most (64).
    pub gone_page_max: u64,
    /// A `wait`'s `timeout_ms`, at most (30,000).
    pub wait_max_ms: u64,
}

/// A socket's `info`, checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub store: String,
    pub boot: String,
    pub version: String,
    pub pid: u32,
    pub profile: Option<String>,
    pub host: Option<String>,
    pub limits: Limits,
    /// As it came.
    pub raw: Value,
}

impl Info {
    /// `info`'s result, held to the daemon `daemon`. `Err`: why it isn't
    /// used, in one line.
    pub fn check(v: &Value, daemon: &Daemon) -> Result<Info, String> {
        let _ = (v, daemon);
        Err("not built".into())
    }
}
