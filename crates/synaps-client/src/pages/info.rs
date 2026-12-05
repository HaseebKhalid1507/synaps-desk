//! What the socket's `info` must say before a byte more is sent (§7.2):
//! `synaps-pages`, protocol 1, serving the daemon this window is attached
//! to (its `Welcome`'s pid and profile). That last check catches a wrong
//! socket (another host's, another profile's). It is a consistency check,
//! not an identity: the identity is `store`.

use serde_json::Value;

use super::{PROTOCOL, SERVICE};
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
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(|s| cut(s, 64));
        let service = text("service").unwrap_or_default();
        if service != SERVICE {
            let said = if service.is_empty() { "no service".to_string() } else { format!("service {service}") };
            return Err(format!("not {SERVICE} ({said})"));
        }
        match v.get("protocol").and_then(Value::as_u64) {
            Some(PROTOCOL) => {}
            Some(p) => return Err(format!("{SERVICE} protocol {p}; this desk speaks protocol {PROTOCOL}")),
            None => return Err(format!("{SERVICE} didn't say its protocol")),
        }
        let pid = v.get("daemon").and_then(|d| d.get("pid")).and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
        let profile = text("profile").filter(|p| !p.is_empty());
        if pid != daemon.pid || profile != daemon.profile {
            return Err(format!(
                "{SERVICE} serves pid {pid} ({}), not this window's daemon, pid {} ({})",
                profile_name(profile.as_deref()),
                daemon.pid,
                profile_name(daemon.profile.as_deref()),
            ));
        }
        let store = text("store").filter(|s| !s.is_empty()).ok_or("info names no store")?;
        let boot = text("boot").filter(|s| !s.is_empty()).ok_or("info names no boot")?;
        let limit = |k: &str| v.get("limits").and_then(|l| l.get(k)).and_then(Value::as_u64);
        let max = limit("max_response_bytes").ok_or("info.limits names no max_response_bytes")?;
        Ok(Info {
            store,
            boot,
            version: text("version").unwrap_or_default(),
            pid,
            profile,
            host: text("host"),
            limits: Limits {
                max_response_bytes: usize::try_from(max).unwrap_or(usize::MAX),
                changes_kept: limit("changes_kept").unwrap_or(256),
                pages_max: limit("pages_max").unwrap_or(64),
                gone_page_max: limit("gone_page_max").unwrap_or(64),
                wait_max_ms: limit("wait_max_ms").unwrap_or(30_000),
            },
            raw: v.clone(),
        })
    }
}

fn profile_name(p: Option<&str>) -> String {
    match p {
        Some(p) => format!("profile {p}"),
        None => "the default profile".into(),
    }
}

/// A name the lane gave, on one line, cut to `n` characters.
fn cut(s: &str, n: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(n).collect()
}
