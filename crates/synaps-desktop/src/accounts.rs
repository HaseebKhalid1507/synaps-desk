//! The Usage page's ACCOUNTS block without GPUI: every account the
//! daemon's auth broker lists (`AuthState`, `synaps auth state`), what it
//! remembers about each, and how much of each usage window is left.
//!
//! The broker's report has no percentages. Those come from a
//! [`UsageSource`] (the auth broker's `/usage/snapshot`,
//! [`crate::broker_source`]), one window per column. A cell it could not
//! fill is `—` with why (`— stale`, `— token refused`): unknown, never
//! capacity. A snapshot older than [`STALE_MS`] is unknown.
//!
//! What is shown is built once per arrival ([`Table`]), never per frame;
//! its ages are as of the report (`generated_at_ms`, the daemon's clock).
//! It is asked for when the page comes on screen and every [`POLL`] while
//! it stays there ([`Accounts::shown`]); the source reads as the page comes
//! and every [`READ_EVERY`] while it stays ([`Accounts::read_due`]); neither
//! while it is hidden.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use synaps_client::auth_state::{
    AUTH_STATE_SCHEMA_VERSION, AccountState, AuthStateReport, IdentityKind, ObservationFailure, ObservedOutcome, SelectionState,
};
use synaps_client::broker::{Severity, WindowScope};
use synaps_client::{AuthStateError, AuthStateQuery};

use crate::accounts_model::{self as model, Facts, Line, Login, Tally, Zone, ago, clock, countdown};

/// How often the report is asked for while the page is on screen.
pub(crate) const POLL: Duration = Duration::from_secs(60);

/// How often the source reads while the page is on screen (on the report
/// that lands then: within half a [`POLL`] of it).
pub(crate) const READ_EVERY: Duration = Duration::from_secs(300);

/// A snapshot older than this, as of the report, is unknown.
pub(crate) const STALE_MS: u64 = 10 * 60 * 1000;

/// How far ahead of the report a snapshot may be (another host's clock)
/// before it is unknown too.
pub(crate) const SKEW_MS: u64 = 2 * 60 * 1000;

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

// The seam a percent source plugs into ([`UsageSource`]).

/// One usage window, as a percent source read it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Window {
    /// Its short label (`5h`, `7d`, `7d fable`), from the source's data:
    /// the column it fills.
    pub label: String,
    /// Used, 0..=100; `None`: the source could not say.
    pub used_percent: Option<f64>,
    /// The provider says this window is used up.
    pub limit_reached: Option<bool>,
    /// Why there is no percent (fixed words: `not given`); `None`: none
    /// said.
    pub unknown: Option<&'static str>,
    /// When it resets, epoch ms (the provider's own instant; never rolled
    /// forward here); `None`: not given.
    pub reset_at_ms: Option<u64>,
    /// How long it is; `None`: not given (no time rail, no pace).
    pub duration_secs: Option<u64>,
    /// What it covers: the account, or one model or feature.
    pub scope: WindowScope,
    /// The provider's word for how close it is (`critical`: red).
    pub severity: Option<Severity>,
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
pub(crate) enum Reading {
    /// Its windows, in the source's order, as observed at
    /// `observed_at_ms` (epoch ms; `None`: the source gives no time), and
    /// its plan (`pro`) where the provider names one, and its credits in
    /// words (`credits 51,884 · banked resets 2`) where it gives them.
    Windows { observed_at_ms: Option<u64>, plan: Option<String>, credits: Option<String>, windows: Vec<Window> },
    /// The source could not read it: why, in fixed words short enough for
    /// a LEFT cell (`token refused`, `offline`), drawn `— why`.
    Unknown(&'static str),
}

/// One provider with no quota to read (an API key, a local endpoint).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyRow {
    /// Its name (`Groq`).
    pub name: String,
    /// `API key`, `local endpoint`.
    pub kind: &'static str,
}

/// What a source said beside its readings.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Provenance {
    /// Where it read: a host and port, and how it was found
    /// (`192.168.1.187:8181 (the synaps config)`); never a token.
    pub from: Option<String>,
    /// Why it read nothing (fixed words).
    pub failed: Option<String>,
    /// The configured providers with no quota to read; `None`: not read.
    pub keys: Option<Vec<KeyRow>>,
    /// How many providers it knows that have no credential.
    pub unconfigured: usize,
}

/// One read by a source.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SourceRead {
    pub provenance: Provenance,
    /// A reading per account it could say anything about; one it leaves
    /// out keeps what it had.
    pub readings: Vec<(AccountKey, Reading)>,
    /// The page went before it finished: nothing of it lands.
    pub cancelled: bool,
}

/// Where each account's usage windows come from (the auth broker's
/// `/usage/snapshot`, [`crate::broker_source::BrokerSource`]). Called off
/// the UI thread with the report just landed; it may block. `shown`: the
/// page is still on screen; once it is not, the source asks nothing more.
pub(crate) trait UsageSource: Send + Sync {
    fn read(&self, report: &AuthStateReport, shown: &AtomicBool) -> SourceRead;
}

/// How a cell reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Dim,
    Warn,
    Err,
    /// All is well (the header's ALL WITHIN PACE).
    Ok,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub text: String,
    pub tone: Tone,
}

fn cell(text: impl Into<String>, tone: Tone) -> Cell {
    Cell { text: text.into(), tone }
}

/// The last automatic pick for one provider and model.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub provider: String,
    pub model: String,
    pub what: Cell,
    pub age: String,
}

/// What the band shows, built once per arrival (a report, a source's
/// read), as of the report: its logins tightest first, the resets strip
/// over them, what needs attention, and what is under them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Table {
    /// Which build it is: one more each time the band is built again (a
    /// report, a source's read), never reused, so what is cached of a
    /// table is never taken for a later one's (an address can be).
    pub rev: u64,
    /// As of when (the report's `generated_at_ms`, the daemon's clock).
    pub now_ms: u64,
    pub logins: Vec<Login>,
    /// The window columns, across every login: the account's by length,
    /// then each model's or feature's.
    pub columns: Vec<String>,
    /// The resets strip's rows (none: no login has a reset to show).
    pub strip: Vec<model::Row>,
    /// What needs attention (`1 COOLING DOWN`).
    pub tally: Vec<Tally>,
    /// The source read nothing: the broker is not answering.
    pub down: bool,
    pub picks: Vec<Pick>,
    /// The source's configured providers with no quota to read.
    pub keys: Vec<KeyRow>,
    /// Whether they were read (not: their count is `—`, never 0).
    pub keys_read: bool,
    /// Lines above the logins: what the report could not show.
    pub notes: Vec<String>,
    /// Lines under them: where the windows came from, or why not.
    pub source: Vec<Cell>,
    /// Why every window is `—`, when none was read.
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

/// What a login says beside its windows: its read, its token, its
/// cooldowns, a held refresh, a failed read.
fn facts(a: &AccountState, plan: Option<String>, now: u64, z: Zone) -> Facts {
    let held = a.refresh_hold.as_ref();
    let mut lines = Vec::new();
    let cooling = a.cooldown.as_ref().filter(|c| c.until_ms > now).map(|c| {
        let (until, left) = (format!("cooling down until {}", clock(now, c.until_ms, z)), countdown(c.until_ms - now));
        lines.push(Line { text: until.clone(), more: format!("{left} left · {}", c.reason.as_str()), tone: Tone::Warn });
        format!("{until} · {left}")
    });
    for c in a.model_cooldowns.iter().filter(|c| c.until_ms > now) {
        lines.push(Line {
            text: format!("{} is cooling down until {}", c.model.as_deref().unwrap_or("a model"), clock(now, c.until_ms, z)),
            more: format!("{} left", countdown(c.until_ms - now)),
            tone: Tone::Warn,
        });
    }
    if let Some(h) = held {
        lines.push(Line {
            text: format!("refresh held: {}", failure(&h.failure)),
            more: "sign in again: synaps login".into(),
            tone: Tone::Err,
        });
    }
    let read = match &a.last_usage {
        None => cell("not read yet", Tone::Dim),
        Some(ObservedOutcome { at_ms, failure: None }) => cell(format!("read {}", ago(now, *at_ms)), Tone::Dim),
        Some(ObservedOutcome { at_ms, failure: Some(f) }) => {
            if held.is_none() {
                let ok = match a.last_usage_ok_ms {
                    Some(ok) => format!("last ok {}", ago(now, ok)),
                    None => "never ok".into(),
                };
                lines.push(Line { text: format!("usage read failed {}: {}", ago(now, *at_ms), failure(f)), more: ok, tone: Tone::Err });
            }
            cell(format!("read failed {}", ago(now, *at_ms)), Tone::Err)
        }
    };
    let token = held.is_none().then(|| match a.access_expires_ms {
        Some(t) if t > now => cell(format!("token {}", countdown(t - now)), Tone::Dim),
        Some(_) => cell("token expired, refreshed on use", Tone::Dim),
        None => cell("token expiry unknown", Tone::Dim),
    });
    Facts {
        key: AccountKey::of(a),
        identity: (a.identity != IdentityKind::Stable).then_some(a.identity.as_str()),
        plan,
        read,
        token,
        lines,
        held: held.is_some(),
        cooling,
        credits: None,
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

/// A snapshot observed at `at` is too old as of `now` (or too far ahead).
pub(crate) fn stale(now: u64, at: u64) -> bool {
    now.saturating_sub(at) > STALE_MS || at.saturating_sub(now) > SKEW_MS
}

impl Table {
    /// The band for `report` and what a source read (`readings`, and what
    /// it said beside them: `provenance`), its clocks in the system's
    /// zone; `rejected`: rows of it that did not decode; `wired`: a source
    /// is.
    #[cfg(test)]
    pub(crate) fn build(
        report: &AuthStateReport,
        rejected: usize,
        readings: &BTreeMap<AccountKey, Reading>,
        wired: bool,
        provenance: Option<&Provenance>,
    ) -> Table {
        Self::build_in(report, rejected, readings, wired, provenance, Zone::Local)
    }

    /// As [`Table::build`], its clocks read in `zone`.
    pub(crate) fn build_in(
        report: &AuthStateReport,
        rejected: usize,
        readings: &BTreeMap<AccountKey, Reading>,
        wired: bool,
        provenance: Option<&Provenance>,
        zone: Zone,
    ) -> Table {
        let now = report.generated_at_ms;
        let down = provenance.is_some_and(|p| p.failed.is_some());
        let mut logins: Vec<Login> = report
            .accounts
            .iter()
            .map(|a| {
                let reading = readings.get(&AccountKey::of(a));
                let plan = match reading {
                    Some(Reading::Windows { plan, .. }) => plan.clone(),
                    _ => None,
                };
                // Credits are figures: none of a stale snapshot's.
                let credits = match reading {
                    Some(Reading::Windows { observed_at_ms, credits, .. }) if !observed_at_ms.is_some_and(|at| stale(now, at)) => {
                        credits.clone()
                    }
                    _ => None,
                };
                let labels = |ws: &[Window]| ws.iter().map(|w| (w.label.clone(), w.scope == WindowScope::Account)).collect();
                let windows = match reading {
                    // Stale is unknown: the old figures are not shown.
                    Some(Reading::Windows { observed_at_ms: Some(at), windows, .. }) if stale(now, *at) => {
                        Err((labels(windows), "stale".to_string()))
                    }
                    Some(Reading::Windows { observed_at_ms, windows, .. }) => Ok((windows.as_slice(), observed_at_ms.unwrap_or(now))),
                    Some(Reading::Unknown(why)) => Err((Vec::new(), why.to_string())),
                    None => Err((Vec::new(), "not read".to_string())),
                };
                model::login(Facts { credits, ..facts(a, plan, now, zone) }, windows, now, zone)
            })
            .collect();
        model::sort(&mut logins);
        model::name(&mut logins);
        let mut columns: Vec<(bool, u64, String)> = Vec::new();
        for w in logins.iter().flat_map(|l| &l.wins) {
            let k = model::order_key(w.account, w.dur_ms, &w.label);
            if !columns.iter().any(|c| c.2 == k.2) {
                columns.push(k);
            }
        }
        columns.sort();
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
        let (mut keys, mut source) = (Vec::new(), Vec::new());
        if let Some(p) = provenance {
            match (&p.from, &p.failed) {
                (Some(from), None) => source.push(cell(format!("Usage windows from the auth broker at {from}."), Tone::Dim)),
                (Some(from), Some(why)) => source.push(cell(format!("Usage windows: the auth broker at {from}: {why}."), Tone::Err)),
                (None, Some(why)) => source.push(cell(format!("Usage windows: {why}."), Tone::Err)),
                (None, None) => {}
            }
            keys = p.keys.clone().unwrap_or_default();
            if p.unconfigured > 0 {
                source.push(cell(format!("{} more providers at the broker have no credential (not shown).", p.unconfigured), Tone::Dim));
            }
        }
        let read = logins.iter().any(|l| l.wins.iter().any(|w| w.why.is_none() || w.reset_ms.is_some()));
        let left_note = (!read && !logins.is_empty()).then(|| match (wired, provenance) {
            (false, _) => {
                "What is left is — until a usage source is wired (the broker's usage snapshot): unknown, never capacity.".to_string()
            }
            (true, None) => "What is left is — until the auth broker's snapshots are read: unknown, never capacity.".to_string(),
            (true, Some(_)) => "No account's usage could be read: what is left is —, unknown, never capacity.".to_string(),
        });
        Table {
            rev: 0,
            now_ms: now,
            strip: model::strip(&logins, now, zone),
            tally: model::tally(&logins, down),
            columns: columns.into_iter().map(|c| c.2).collect(),
            logins,
            down,
            picks: report.selections.iter().map(|s| pick(s, now)).collect(),
            keys,
            keys_read: provenance.is_some_and(|p| p.keys.is_some()),
            notes,
            source,
            left_note,
        }
    }
}

/// The strip laid for one table (its [`Table::rev`]) at one width.
#[derive(Debug)]
pub(crate) struct Settled {
    key: (u64, u32),
    rows: Arc<Vec<model::Laid>>,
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
    /// The percent source (none in the tests unless they set one, nor in
    /// the demo).
    pub source: Option<Arc<dyn UsageSource>>,
    /// What it read, by account.
    pub readings: BTreeMap<AccountKey, Reading>,
    /// What it said beside them, as of its last read that landed.
    pub provenance: Option<Provenance>,
    /// When its last read began since the page came on screen; `None`: it
    /// reads on the next report.
    pub read_at: Option<Instant>,
    /// A read is in flight.
    pub reading: bool,
    /// On screen, for a read in flight: once not, it asks nothing more.
    pub live: Arc<AtomicBool>,
    /// Which report a source's read is of: one per report landed and per
    /// connection, so a read that finishes after a later one (or after the
    /// daemon changed) is dropped (Shady #136, before a source is wired).
    pub generation: u64,
    /// The zone its clocks are read in (the system's; a fixed one in the
    /// tests and stills).
    pub zone: Zone,
    /// Logins opened or folded by hand, and OPEN ALL.
    pub open: BTreeMap<AccountKey, bool>,
    pub all: bool,
    /// The login pointed at (on the strip or in the band): lit.
    pub lit: Option<AccountKey>,
    /// The builds of the band so far (the last table's [`Table::rev`]).
    pub rev: u64,
    /// The table last drawn (its [`Table::rev`]), and the strip laid for
    /// it at a width: laid once per table and width, never per frame.
    pub drawn: std::cell::Cell<u64>,
    pub settled: std::cell::RefCell<Option<Settled>>,
    /// The asks sent (tests).
    #[cfg(test)]
    pub asks: usize,
    /// The reads begun (tests).
    #[cfg(test)]
    pub reads: usize,
    /// The block's draws (tests).
    #[cfg(test)]
    pub draws: std::cell::Cell<usize>,
    /// The strip's labels placed (tests).
    #[cfg(test)]
    pub settles: std::cell::Cell<usize>,
}

impl Accounts {
    /// The query: every provider's accounts, nothing cleared.
    pub(crate) fn query() -> AuthStateQuery {
        AuthStateQuery::default()
    }

    /// The page is (`on`) or is not on screen now.
    pub(crate) fn shown(&mut self, on: bool) -> Shown {
        self.live.store(on, Ordering::Relaxed);
        match (std::mem::replace(&mut self.on, on), on) {
            (false, true) => {
                self.read_at = None;
                Shown::Opened
            }
            (true, false) => {
                // A read under way lands nothing now, even once the page
                // is back: its generation is gone.
                self.generation += 1;
                Shown::Hidden
            }
            _ => Shown::Same,
        }
    }

    /// Should the source read the report just landed, at `now`? Only on
    /// screen, one at a time: as the page comes, then every [`READ_EVERY`]
    /// (on the report within half a [`POLL`] of it). `true` marks it begun.
    pub(crate) fn read_due(&mut self, now: Instant) -> bool {
        if self.source.is_none() || !self.on || self.reading {
            return false;
        }
        if self.read_at.is_some_and(|t| now.saturating_duration_since(t) + POLL / 2 < READ_EVERY) {
            return false;
        }
        self.read_at = Some(now);
        self.reading = true;
        #[cfg(test)]
        {
            self.reads += 1;
        }
        true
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

    /// A report came: the table again. `Some(generation)`: a source is
    /// wired; when it reads this report ([`Accounts::read_due`]), its read
    /// is handed back with that ([`Accounts::readings_landed`]).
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

    /// A source's read of the report of `generation`; `false`: of an
    /// earlier one, or cut short as the page went: dropped, and the next
    /// report is read again.
    pub(crate) fn readings_landed(&mut self, generation: u64, read: SourceRead) -> bool {
        self.reading = false;
        if generation != self.generation || read.cancelled {
            self.read_at = None;
            return false;
        }
        self.readings.extend(read.readings);
        self.provenance = Some(read.provenance);
        self.rebuild();
        true
    }

    fn rebuild(&mut self) {
        let wired = self.source.is_some();
        self.table = self
            .report
            .as_ref()
            .map(|(r, rejected)| Arc::new(Table::build_in(r, *rejected, &self.readings, wired, self.provenance.as_ref(), self.zone)));
    }

    /// The strip of `t` laid on clocks `w` px wide, NOW's label `now_w()`
    /// px wide (measured only when laid): once per table and width.
    pub(crate) fn settled(&self, t: &Table, w: f32, now_w: impl FnOnce() -> f32) -> Arc<Vec<model::Laid>> {
        let key = (t as *const Table as usize as u64, w.to_bits());
        if let Some(s) = self.settled.borrow().as_ref().filter(|s| s.key == key) {
            return s.rows.clone();
        }
        let now_w = now_w();
        let rows = Arc::new(t.strip.iter().map(|r| model::lay(r, w, now_w)).collect::<Vec<_>>());
        #[cfg(test)]
        {
            self.settles.set(self.settles.get() + 1);
        }
        *self.settled.borrow_mut() = Some(Settled { key, rows: rows.clone() });
        rows
    }

    /// A login's name clicked: opened, or folded to a line.
    pub(crate) fn toggle(&mut self, key: &AccountKey, open: bool) {
        self.open.insert(key.clone(), !open);
    }

    /// OPEN ALL (or FOLD THE QUIET): every login set so, none by hand.
    pub(crate) fn open_all(&mut self) {
        self.all = !self.all;
        self.open.clear();
    }

    /// The pointer is over a login's mark or block (`None`: over neither):
    /// `true`, the lit login changed.
    pub(crate) fn point(&mut self, key: Option<AccountKey>) -> bool {
        if self.lit == key {
            return false;
        }
        self.lit = key;
        true
    }

    /// The table drawn now is not the one drawn last: a read or a report
    /// landed (its changed figures are lit).
    pub(crate) fn landed_since_drawn(&self) -> bool {
        let now = self.table.as_ref().map_or(0, |t| Arc::as_ptr(t) as usize as u64);
        let was = self.drawn.replace(now);
        was != 0 && now != 0 && was != now
    }
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
