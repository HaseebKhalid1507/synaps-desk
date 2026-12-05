//! The ACCOUNTS block's percent source: the auth broker, read directly
//! ([`synaps_client::broker`]). Where it is: the desk's setting
//! (`broker.url` and `broker.token_file` in settings.json), else
//! `$SYNAPS_BROKER_URL` with `$SYNAPS_BROKER_TOKEN_FILE`, else the synaps
//! config's `auth.remote_endpoint` and `auth.machine_token` (this profile's),
//! else a local broker (`127.0.0.1:8181`, `~/.synaps-cli/broker/machine.token`).
//! Looked for at each read, so a changed config is followed.
//!
//! One read: the provider list (`/capabilities`: the API keys and a local
//! endpoint, which have no quota), then each account of the report's
//! snapshot (`/usage/snapshot`), in turn, while the page is on screen. A
//! failure is said in fixed words: in full on the source's line, in a word
//! or two in the account's LEFT cells.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use synaps_client::auth_state::AuthStateReport;
use synaps_client::broker::{
    Broker, BrokerError, Discover, Found, Limits, ProviderKind, UsageSnapshot, UsageWindow, UsedPercent, WindowScope, discover,
};

use crate::accounts::{AccountKey, KeyRow, Provenance, Reading, SourceRead, UsageSource, Window, span};

/// The settings file's keys for the desk's own broker.
pub(crate) const URL_SETTING: &str = "broker.url";
pub(crate) const TOKEN_FILE_SETTING: &str = "broker.token_file";

/// The auth broker as a [`UsageSource`].
pub(crate) struct BrokerSource {
    /// The desk's setting.
    pub url: Option<String>,
    pub token_file: Option<PathBuf>,
    /// The synaps base dir and the profile whose config is read.
    pub base: PathBuf,
    pub profile: Option<String>,
    /// The environment (the process's; the tests' own).
    pub env: fn(&str) -> Option<String>,
    pub limits: Limits,
}

impl BrokerSource {
    /// The process's: its settings file's keys, its base dir and profile.
    pub(crate) fn new(settings: Option<&std::path::Path>, base: PathBuf, profile: Option<String>) -> BrokerSource {
        let get = |k: &str| settings.and_then(|p| crate::theme::load_str(p, k));
        BrokerSource {
            url: get(URL_SETTING),
            token_file: get(TOKEN_FILE_SETTING).map(|f| home(&f)),
            base,
            profile,
            env: |k| std::env::var(k).ok(),
            limits: Limits::default(),
        }
    }

    fn broker(&self) -> Result<Broker, BrokerError> {
        let env = self.env;
        let mut b = discover(&Discover {
            url: self.url.as_deref(),
            token_file: self.token_file.as_deref(),
            env: &env,
            base: &self.base,
            profile: self.profile.as_deref(),
        })?;
        b.limits = self.limits;
        Ok(b)
    }
}

/// `~/x` under the home dir; anything else as it is.
fn home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), synaps_client::discovery::home_dir()) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(path),
    }
}

/// How it was found, for the source's line.
fn found(f: Found) -> &'static str {
    match f {
        Found::Setting => "the desk's setting",
        Found::Env => "$SYNAPS_BROKER_URL",
        Found::Config => "the synaps config",
        Found::Local => "a local broker",
    }
}

/// A failure in a LEFT cell's words (each word fits its 64 px column).
pub(crate) fn short(e: BrokerError) -> &'static str {
    match e {
        BrokerError::NotFound | BrokerError::BadUrl | BrokerError::Https | BrokerError::NoTokenFile | BrokerError::ConfigNoToken => {
            "no broker"
        }
        BrokerError::TokenUnreadable => "no token",
        BrokerError::Unreachable => "offline",
        BrokerError::Timeout => "timed out",
        BrokerError::Refused => "token refused",
        BrokerError::Denied => "denied",
        BrokerError::UnknownAccount => "not at broker",
        BrokerError::Unsupported => "not offered",
        BrokerError::Unavailable => "broker busy",
        BrokerError::Upstream => "provider failed",
        BrokerError::Status(_) => "broker error",
        BrokerError::Redirected(_) => "redirect refused",
        BrokerError::TooLarge => "too large",
        BrokerError::Malformed => "bad reply",
        BrokerError::Schema(_) => "newer schema",
        BrokerError::BrokerChanged => "broker changed",
    }
}

/// A window's column: its label from the data (its duration's when the
/// broker gives none), and what it covers when not the whole account
/// (`7d fable`).
fn column(w: &UsageWindow) -> String {
    let label = w.label.trim();
    let base = if label.is_empty() || label == "unknown" {
        match w.duration_secs {
            Some(s) => span(s.saturating_mul(1000)),
            None => w.id.clone(),
        }
    } else {
        label.to_string()
    };
    match &w.scope {
        WindowScope::Account | WindowScope::Other => base,
        WindowScope::Model { model } => format!("{base} {model}"),
        WindowScope::Feature { feature } => format!("{base} {feature}"),
    }
}

/// A snapshot's windows, with when each resets, how long it is, what it
/// covers and the provider's word for it. A percent the broker could not
/// read is unknown (`not given`), never 0.
pub(crate) fn reading(s: &UsageSnapshot) -> Reading {
    let windows = s
        .windows
        .iter()
        .map(|w| {
            let used = match w.used_percent {
                UsedPercent::Valid { percent } => Some(percent),
                UsedPercent::Unknown { .. } | UsedPercent::Other => None,
            };
            Window {
                label: column(w),
                used_percent: used,
                limit_reached: w.limit_reached,
                unknown: used.is_none().then_some("not given"),
                reset_at_ms: w.reset_at,
                duration_secs: w.duration_secs,
                scope: w.scope.clone(),
                severity: w.limit_status.as_ref().and_then(|l| l.severity),
            }
        })
        .collect();
    Reading::Windows { observed_at_ms: Some(s.observed_at), plan: s.plan.clone(), credits: credits(s), windows }
}

/// A snapshot's credits and banked resets in words (`credits 51,884 ·
/// banked resets 2`), as given: display only, never capacity.
pub(crate) fn credits(s: &UsageSnapshot) -> Option<String> {
    let mut out = Vec::new();
    match &s.credits {
        Some(c) if c.unlimited == Some(true) => out.push("credits unlimited".to_string()),
        Some(c) if c.has_credits == Some(false) => out.push("no credits".to_string()),
        Some(c) => {
            if let Some(r) = c.remaining.filter(|r| r.is_finite() && *r >= 0.) {
                out.push(format!("credits {}", thousands(r.floor() as u64)));
            }
        }
        None => {}
    }
    if let Some(n) = s.banked_resets.as_ref().and_then(|b| b.available_count) {
        out.push(format!("banked resets {n}"));
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

/// `51884` as `51,884`.
fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Nothing read: every account of the report unknown for `e`.
fn failed(from: Option<String>, e: BrokerError, report: &AuthStateReport) -> SourceRead {
    SourceRead {
        provenance: Provenance { from, failed: Some(e.to_string()), keys: None, unconfigured: 0 },
        readings: report.accounts.iter().map(|a| (AccountKey::of(a), Reading::Unknown(short(e)))).collect(),
        cancelled: false,
    }
}

const CANCELLED: SourceRead =
    SourceRead { provenance: Provenance { from: None, failed: None, keys: None, unconfigured: 0 }, readings: Vec::new(), cancelled: true };

impl UsageSource for BrokerSource {
    /// A broker the synaps config stops naming mid-read is refused at its
    /// next request (no token is sent to it), and the broker is looked for
    /// again: once; changed again, the read says so.
    fn read(&self, report: &AuthStateReport, shown: &AtomicBool) -> SourceRead {
        for _ in 0..2 {
            if let Some(read) = self.read_once(report, shown) {
                return read;
            }
        }
        failed(None, BrokerError::BrokerChanged, report)
    }
}

impl BrokerSource {
    /// One read of the broker found now; `None`: the config names another
    /// broker by now. The page is checked before each request and after
    /// each (the last one's answer included): gone, nothing lands.
    fn read_once(&self, report: &AuthStateReport, shown: &AtomicBool) -> Option<SourceRead> {
        let on = || shown.load(Ordering::Relaxed);
        if !on() {
            return Some(CANCELLED);
        }
        let broker = match self.broker() {
            Ok(b) => b,
            Err(e) => return Some(failed(None, e, report)),
        };
        let from = format!("{} ({})", broker.url, found(broker.found));
        let caps = broker.capabilities();
        if !on() {
            return Some(CANCELLED);
        }
        let caps = match caps {
            Ok(c) => c,
            Err(BrokerError::BrokerChanged) => return None,
            Err(e) => return Some(failed(Some(from), e, report)),
        };
        let mut readings = Vec::with_capacity(report.accounts.len());
        for a in &report.accounts {
            if !on() {
                return Some(CANCELLED);
            }
            let r = match broker.usage_snapshot(&a.provider, &a.label) {
                Ok(s) => reading(&s),
                Err(BrokerError::BrokerChanged) => return None,
                Err(e) => Reading::Unknown(short(e)),
            };
            readings.push((AccountKey::of(a), r));
        }
        if !on() {
            return Some(CANCELLED);
        }
        let keys = caps
            .providers
            .iter()
            .filter(|c| c.configured)
            .filter_map(|c| {
                let kind = match c.kind {
                    ProviderKind::StaticKey => "API key",
                    ProviderKind::LocalEndpoint => "local endpoint",
                    ProviderKind::OAuth | ProviderKind::Unknown => return None,
                };
                Some(KeyRow { name: c.name.clone(), kind })
            })
            .collect();
        let unconfigured = caps.providers.iter().filter(|c| !c.configured).count();
        Some(SourceRead {
            provenance: Provenance { from: Some(from), failed: None, keys: Some(keys), unconfigured },
            readings,
            cancelled: false,
        })
    }
}

#[cfg(test)]
#[path = "broker_source_tests.rs"]
pub(crate) mod tests;
