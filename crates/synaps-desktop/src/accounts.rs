//! The Usage page's ACCOUNTS block without GPUI: every account the
//! daemon's auth broker lists (`AuthState`, `synaps auth state`), what it
//! remembers about each, and how much of each usage window is left.
//!
//! The broker's report has no percentages. Those come from a
//! [`UsageSource`], and none is wired yet: every LEFT cell is `—`, which
//! means unknown, never capacity. A source fills the cells when it lands,
//! one window per column.
//!
//! What is shown is built once per arrival ([`Table`]), never per frame;
//! its ages are as of the report (`generated_at_ms`, the daemon's clock).
//! It is asked for when the page comes on screen and every [`POLL`] while
//! it stays there ([`Accounts::shown`], [`Accounts::tick`]); never while it
//! is hidden.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use synaps_client::auth_state::{
    AUTH_STATE_SCHEMA_VERSION, AccountState, AuthStateReport, IdentityKind, ObservationFailure, ObservedOutcome, SelectionState,
};
use synaps_client::{AuthStateError, AuthStateQuery};

/// How often the report is asked for while the page is on screen.
pub(crate) const POLL: Duration = Duration::from_secs(60);

/// Unknown: never 0, never full.
pub(crate) const NONE: &str = "—";

/// One account, as the broker lists it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct AccountKey {
    pub provider: String,
    pub label: String,
}

impl AccountKey {
    pub(crate) fn of(a: &AccountState) -> Self {
        AccountKey { provider: a.provider.clone(), label: a.label.clone() }
    }
}

// The seam a percent source plugs into ([`UsageSource`]): no source is
// wired yet, so the app builds none of these (the tests do).

/// One usage window, as a percent source read it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Window {
    /// Its short label (`5h`, `7d`, `7d sonnet`): the column it fills.
    pub label: String,
    /// Used, 0..=100; `None`: the source could not say.
    pub used_percent: Option<f64>,
    /// The provider says this window is used up.
    pub limit_reached: Option<bool>,
}

impl Window {
    /// What is left, 0..=100; `None`: unknown (never capacity). A window
    /// the provider says is used up has nothing left, whatever its percent.
    pub(crate) fn left(&self) -> Option<f64> {
        if self.limit_reached == Some(true) {
            return Some(0.);
        }
        self.used_percent.filter(|u| u.is_finite()).map(|u| (100. - u).clamp(0., 100.))
    }
}

/// What a percent source knows of one account.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum Reading {
    /// Its windows, in the source's order.
    Windows(Vec<Window>),
    /// The source could not read it (why, for the tooltip of a later
    /// round; drawn `—`).
    Unknown(String),
}

/// Where each account's usage windows come from: the broker's
/// `/usage/snapshot` with the machine token, or a snapshot the daemon sends
/// beside its report. Neither is wired yet. Called off the UI thread with
/// the report just landed; it may block.
pub(crate) trait UsageSource: Send + Sync {
    /// A reading per account it can say anything about; one it leaves out
    /// stays unknown.
    fn read(&self, report: &AuthStateReport) -> Vec<(AccountKey, Reading)>;
}

/// How a cell reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Dim,
    Warn,
    Err,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub text: String,
    pub tone: Tone,
}

fn cell(text: impl Into<String>, tone: Tone) -> Cell {
    Cell { text: text.into(), tone }
}

/// One account's row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub provider: String,
    pub label: String,
    /// `rotating` (or a newer daemon's kind); `None` when stable.
    pub identity: Option<&'static str>,
    pub token: Cell,
    pub cooldown: Cell,
    pub read: Cell,
    /// One per [`Table::windows`] column: `—` unknown, `""` a window this
    /// account does not have (its source read others).
    pub left: Vec<Cell>,
}

/// The last automatic pick for one provider and model.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub provider: String,
    pub model: String,
    pub what: Cell,
    pub age: String,
}

/// What the block shows, built once per arrival.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Table {
    pub rows: Vec<Row>,
    /// The LEFT columns: every window a source read, in first-seen order;
    /// none yet (no source): one column, `LEFT`.
    pub windows: Vec<String>,
    pub picks: Vec<Pick>,
    /// Lines under the title: the report's provenance and anything it
    /// could not show.
    pub notes: Vec<String>,
    /// Why every LEFT cell is `—`, when no window was read.
    pub left_note: Option<String>,
}

/// `12s`, `6m`, `3h13m`, `2d04h` (as `synaps auth state` writes them).
pub(crate) fn span(ms: u64) -> String {
    match ms / 1000 {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
        s => format!("{}d{:02}h", s / 86_400, (s % 86_400) / 3600),
    }
}

/// `12s ago` (or `in 3s`, a clock that moved backwards).
fn ago(now: u64, at: u64) -> String {
    if at <= now { format!("{} ago", span(now - at)) } else { format!("in {}", span(at - now)) }
}

/// `usage_rate_limited 429, retry 120s`.
fn failure(f: &ObservationFailure) -> String {
    let mut s = f.kind.as_str().to_string();
    if let Some(h) = f.http_status {
        s.push_str(&format!(" {h}"));
    }
    if let Some(r) = f.retry_after_s {
        s.push_str(&format!(", retry {r}s"));
    }
    s
}

fn token(a: &AccountState, now: u64) -> Cell {
    if let Some(h) = &a.refresh_hold {
        return cell(format!("refresh held: {}", failure(&h.failure)), Tone::Err);
    }
    match a.access_expires_ms {
        Some(t) if t > now => cell(format!("expires in {}", span(t - now)), Tone::Plain),
        Some(_) => cell("expired, refreshed on use", Tone::Dim),
        None => cell("expiry unknown", Tone::Dim),
    }
}

fn cooldown(a: &AccountState, now: u64) -> Cell {
    let mut parts = Vec::new();
    if let Some(c) = &a.cooldown {
        parts.push(format!("{} left ({})", span(c.until_ms.saturating_sub(now)), c.reason.as_str()));
    }
    for c in &a.model_cooldowns {
        parts.push(format!("{} {} left", c.model.as_deref().unwrap_or("a model"), span(c.until_ms.saturating_sub(now))));
    }
    if parts.is_empty() { cell("none", Tone::Dim) } else { cell(parts.join("; "), Tone::Warn) }
}

fn read(a: &AccountState, now: u64) -> Cell {
    match &a.last_usage {
        None => cell("not read yet", Tone::Dim),
        Some(ObservedOutcome { at_ms, failure: None }) => cell(format!("ok · {}", ago(now, *at_ms)), Tone::Plain),
        Some(ObservedOutcome { at_ms, failure: Some(f) }) => {
            let last_ok = match a.last_usage_ok_ms {
                Some(ok) => format!(" (last ok {})", ago(now, ok)),
                None => " (never ok)".into(),
            };
            cell(format!("{} · {}{last_ok}", failure(f), ago(now, *at_ms)), Tone::Err)
        }
    }
}

fn pick(s: &SelectionState, now: u64) -> Pick {
    let what = match (&s.chosen, &s.failure, &s.vend_failure) {
        (Some(label), _, Some(f)) => cell(format!("{label}, token not vended: {}", failure(f)), Tone::Err),
        (Some(label), _, None) => cell(label.clone(), Tone::Plain),
        (None, Some(f), _) => {
            let accounts: Vec<String> = f.accounts.iter().map(|a| format!("{} {}", a.account, a.kind.as_str())).collect();
            let more = if accounts.is_empty() { String::new() } else { format!(" ({})", accounts.join(", ")) };
            cell(format!("none: {}{more}", f.kind.as_str()), Tone::Err)
        }
        (None, None, _) => cell("none", Tone::Err),
    };
    Pick { provider: s.provider.clone(), model: s.model.clone().unwrap_or_else(|| "any model".into()), what, age: ago(now, s.at_ms) }
}

impl Table {
    /// The block for `report` and what a source read (`readings`);
    /// `rejected`: rows of it that did not decode; `wired`: a source is.
    pub(crate) fn build(report: &AuthStateReport, rejected: usize, readings: &BTreeMap<AccountKey, Reading>, wired: bool) -> Table {
        let now = report.generated_at_ms;
        let mut windows: Vec<String> = Vec::new();
        for a in &report.accounts {
            if let Some(Reading::Windows(ws)) = readings.get(&AccountKey::of(a)) {
                for w in ws {
                    if !windows.contains(&w.label) {
                        windows.push(w.label.clone());
                    }
                }
            }
        }
        let rows = report
            .accounts
            .iter()
            .map(|a| {
                let left = match readings.get(&AccountKey::of(a)) {
                    Some(Reading::Windows(ws)) => windows
                        .iter()
                        .map(|label| match ws.iter().find(|w| &w.label == label) {
                            Some(w) => match w.left() {
                                Some(l) => cell(format!("{l:.0} %"), if l <= 0. { Tone::Err } else { Tone::Plain }),
                                None => cell(NONE, Tone::Dim),
                            },
                            None => cell("", Tone::Dim),
                        })
                        .collect(),
                    _ => (0..windows.len().max(1)).map(|_| cell(NONE, Tone::Dim)).collect(),
                };
                Row {
                    provider: a.provider.clone(),
                    label: a.label.clone(),
                    identity: (a.identity != IdentityKind::Stable).then_some(a.identity.as_str()),
                    token: token(a, now),
                    cooldown: cooldown(a, now),
                    read: read(a, now),
                    left,
                }
            })
            .collect();
        let mut notes = Vec::new();
        if !report.live {
            notes.push("Not the running daemon's broker: nothing it remembers is shown.".to_string());
        } else if !report.broker_active {
            notes.push("The daemon's broker has served no request yet: nothing is recorded.".to_string());
        }
        if report.schema_version != AUTH_STATE_SCHEMA_VERSION {
            notes.push(format!(
                "The daemon's report is version {}; this build reads version {AUTH_STATE_SCHEMA_VERSION}.",
                report.schema_version
            ));
        }
        if rejected > 0 {
            notes.push(format!("{rejected} rows of the report did not decode (not shown)."));
        }
        if report.accounts.is_empty() {
            notes.push("No stored accounts.".to_string());
        }
        let left_note = windows.is_empty().then(|| {
            if wired {
                "No account's usage could be read: LEFT is —, unknown, never capacity.".to_string()
            } else {
                "LEFT is — until a usage source is wired (the broker's usage snapshot): unknown, never capacity.".to_string()
            }
        });
        Table { rows, windows, picks: report.selections.iter().map(|s| pick(s, now)).collect(), notes, left_note }
    }
}

/// What the block's state does next after the page came or went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// It came on screen: ask now, and every [`POLL`] from now.
    Opened,
    /// It went: no more asks, the timer goes.
    Hidden,
    Same,
}

/// The ACCOUNTS block's state (on the app view).
#[derive(Default)]
pub(crate) struct Accounts {
    /// The last report and its rejected rows.
    pub report: Option<(Arc<AuthStateReport>, usize)>,
    pub table: Option<Arc<Table>>,
    /// Why the last ask got no report (kept beside the last table).
    pub error: Option<String>,
    /// An ask is in flight (the daemon answers each one).
    pub asking: bool,
    /// On screen when last looked.
    pub on: bool,
    /// The percent source (none yet).
    pub source: Option<Arc<dyn UsageSource>>,
    /// What it read, by account.
    pub readings: BTreeMap<AccountKey, Reading>,
    /// Which report a source's read is of: one per report landed and per
    /// connection, so a read that finishes after a later one (or after the
    /// daemon changed) is dropped (Shady #136, before a source is wired).
    pub generation: u64,
    /// The asks sent (tests).
    #[cfg(test)]
    pub asks: usize,
    /// The block's draws (tests).
    #[cfg(test)]
    pub draws: std::cell::Cell<usize>,
}

impl Accounts {
    /// The query: every provider's accounts, nothing cleared.
    pub(crate) fn query() -> AuthStateQuery {
        AuthStateQuery::default()
    }

    /// The page is (`on`) or is not on screen now.
    pub(crate) fn shown(&mut self, on: bool) -> Shown {
        match (std::mem::replace(&mut self.on, on), on) {
            (false, true) => Shown::Opened,
            (true, false) => Shown::Hidden,
            _ => Shown::Same,
        }
    }

    /// Ask now? Only on screen, one at a time.
    pub(crate) fn ask(&mut self) -> bool {
        if !self.on || self.asking {
            return false;
        }
        self.asking = true;
        #[cfg(test)]
        {
            self.asks += 1;
        }
        true
    }

    /// The ask could not be sent.
    pub(crate) fn not_sent(&mut self, why: &str) {
        self.asking = false;
        self.error = Some(why.to_string());
    }

    /// A report came: the table again. `Some(generation)`: a source
    /// should read it, its readings handed back with that
    /// ([`Accounts::readings_landed`]).
    pub(crate) fn landed(&mut self, report: AuthStateReport, rejected: usize) -> Option<u64> {
        self.generation += 1;
        self.asking = false;
        self.error = None;
        // Accounts gone from the list take their readings with them.
        self.readings.retain(|k, _| report.accounts.iter().any(|a| AccountKey::of(a) == *k));
        self.report = Some((Arc::new(report), rejected));
        self.rebuild();
        self.source.is_some().then_some(self.generation)
    }

    /// A new connection (a reconnect, a reload, another daemon): a read of
    /// a report from before it is dropped as it lands.
    pub(crate) fn connected(&mut self) {
        self.generation += 1;
    }

    /// No report: why, beside the last table. A daemon that predates the
    /// frame has no accounts to show, so that table goes.
    pub(crate) fn failed(&mut self, e: &AuthStateError) {
        self.asking = false;
        self.error = Some(match e {
            AuthStateError::DaemonPredates { daemon_version } => {
                self.report = None;
                self.table = None;
                self.readings.clear();
                format!("This daemon ({daemon_version}) predates account state (`synaps auth state`): update Synaps to list accounts here.")
            }
            other => format!("Accounts: {other}."),
        });
    }

    /// A source's readings for the report of `generation`; `false`: of an
    /// earlier one, dropped.
    pub(crate) fn readings_landed(&mut self, generation: u64, readings: Vec<(AccountKey, Reading)>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.readings.extend(readings);
        self.rebuild();
        true
    }

    fn rebuild(&mut self) {
        let wired = self.source.is_some();
        self.table = self.report.as_ref().map(|(r, rejected)| Arc::new(Table::build(r, *rejected, &self.readings, wired)));
    }
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
