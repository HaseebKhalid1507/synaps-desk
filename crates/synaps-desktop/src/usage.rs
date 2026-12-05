//! Usage without GPUI: the telemetry store's answers (synaps-dash's
//! `/api/telemetry/*`, API v1, `~/Jawz/workspace/synaps-telemetry/API.md`)
//! and everything the view draws from them, built once per arrival
//! (`usage-design/spec.md` sections 3–5), never per frame.
//!
//! Honesty rules: `null` is `—`, never 0; a rate or percentile with no data
//! is a gap in its line, not a dip; sums draw 0. Money is API-equivalent at
//! list price. The `x.*` sums of the design's fixtures are not in API v1:
//! each section draws its v1 fallback and says what it cannot show.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Deserialize;

// ── API v1 bodies ─────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub generated_at: Option<i64>,
    pub now: Now,
    pub all: Totals,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Now {
    pub spend_today: Option<f64>,
    pub burn_rate_per_hour: Option<f64>,
    pub requests_today: Option<u64>,
    pub hit_pct_1h: Option<f64>,
    pub ttft_p50_ms_1h: Option<f64>,
    pub total_p50_ms_1h: Option<f64>,
    pub live_sessions: Option<u64>,
    pub live_workers: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub spend: Option<f64>,
    pub requests: Option<u64>,
    pub sessions: Option<u64>,
    pub first_ts: Option<i64>,
    pub last_ts: Option<i64>,
    pub tokens: TokenCounts,
    pub saved_by_cache: Option<f64>,
    pub saved_by_cache_net: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct TokenCounts {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

impl TokenCounts {
    pub fn sum(&self) -> u64 {
        [self.input, self.output, self.cache_read, self.cache_write].iter().map(|v| v.unwrap_or(0)).sum()
    }
}

/// `spend?bucket=day&group=…`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Spend {
    pub series: Vec<Series>,
    /// `[day, "session" | "request"]`: from that day on, the grain.
    pub grain: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Series {
    pub key: String,
    pub points: Vec<(String, Option<f64>)>,
}

impl Spend {
    /// The first day of request-level data.
    pub fn request_day(&self) -> Option<&str> {
        self.grain.iter().find(|(_, g)| g == "request").map(|(d, _)| d.as_str())
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Agents {
    pub agents: Vec<Agent>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub name: String,
    pub runs: Option<u64>,
    pub requests: Option<u64>,
    pub spend: Option<f64>,
    pub models: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Cache {
    pub daily: Vec<CacheDay>,
    pub miss_reasons: Vec<Miss>,
    pub keepwarm: Keepwarm,
    pub releases: Vec<Release>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CacheDay {
    pub day: String,
    pub hit_pct: Option<f64>,
    pub read: Option<u64>,
    pub write_5m: Option<u64>,
    pub write_1h: Option<u64>,
    pub write_unknown: Option<u64>,
    pub write: Option<u64>,
    pub fresh_input: Option<u64>,
    pub grain: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Miss {
    pub reason: Option<String>,
    pub count: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Keepwarm {
    pub pings: Option<u64>,
    pub cost: Option<f64>,
    pub est_saved: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Release {
    pub tag: String,
    pub ts: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Latency {
    pub daily: Vec<LatencyDay>,
    pub split: Split,
    pub retries: Retries,
    /// `[prompt tokens, total ms]`.
    pub by_context: Vec<(Option<f64>, Option<f64>)>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct LatencyDay {
    pub day: String,
    pub ttft_p50: Option<f64>,
    pub ttft_p95: Option<f64>,
    pub ttft_p99: Option<f64>,
    pub total_p50: Option<f64>,
    pub total_p95: Option<f64>,
    pub n: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Split {
    pub headers_p50: Option<f64>,
    pub first_event_p50: Option<f64>,
    pub stream_p50: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Retries {
    pub requests_with_retry: Option<u64>,
    pub rate_pct: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sessions {
    pub total: Option<u64>,
    pub rows: Vec<SessionRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SessionRow {
    pub id: String,
    pub host: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub created: Option<i64>,
    pub requests: Option<u64>,
    pub spend: Option<f64>,
    pub workers: Option<u64>,
    pub grain: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Heatmap {
    /// `[weekday (Monday 0), hour, requests]`, New York time.
    pub cells: Vec<(usize, usize, u64)>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Health {
    pub stops: Vec<Stop>,
    pub refusal_retries: Option<u64>,
    pub tools_changed_misses: Option<u64>,
    pub ingest: Ingest,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Stop {
    pub stop: Option<String>,
    pub count: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Ingest {
    pub last_run: Option<i64>,
    pub errors: Option<u64>,
    pub bad_lines: Option<u64>,
    pub lost_bytes: Option<u64>,
    pub last_error: Option<String>,
    pub sources: Vec<Source>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Source {
    pub host: String,
    pub kind: String,
    pub path: String,
    pub offset: Option<u64>,
    pub size: Option<u64>,
    pub files: Option<u64>,
}

/// One load: every endpoint for one host filter and range.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    pub summary: Summary,
    pub spend_host: Spend,
    pub spend_model: Spend,
    pub spend_role: Spend,
    pub agents: Agents,
    pub cache: Cache,
    pub latency: Latency,
    pub sessions: Sessions,
    pub heatmap: Heatmap,
    pub health: Health,
    /// `summary?host=<h>` per host chip: its last data in the range.
    pub sources: Vec<(String, Option<i64>)>,
    /// The same summaries' `now`: each host's live counts (Live now's
    /// other hosts).
    pub hosts_now: Vec<HostNow>,
    /// The month's spend by host, every host ([`month_query`]).
    pub month: Spend,
    /// With a host chosen, every host's `now` (Budget's burn); with none,
    /// the summary's is every host's already.
    pub all_now: Option<Now>,
}

impl Raw {
    /// A design fixture (`usage-design/data/<host>.json`): every endpoint's
    /// body under its key.
    pub fn from_fixture(v: &serde_json::Value) -> Result<Raw, String> {
        let get = |k: &str| v.get(k).cloned().unwrap_or(serde_json::Value::Null);
        macro_rules! de {
            ($k:literal) => {
                serde_json::from_value(get($k)).map_err(|e| format!("{}: {e}", $k))?
            };
        }
        Ok(Raw {
            summary: de!("summary"),
            spend_host: de!("spend_host"),
            spend_model: de!("spend_model"),
            spend_role: de!("spend_role"),
            agents: de!("agents"),
            cache: de!("cache"),
            latency: de!("latency"),
            sessions: de!("sessions_by_cost"),
            heatmap: de!("heatmap"),
            health: de!("health"),
            sources: Vec::new(),
            hosts_now: Vec::new(),
            month: de!("spend_host"),
            all_now: None,
        })
    }
}

// ── a live session's tape ─────────────────────────────────────────────────

/// `telemetry.session {id}` (synaps-dash `docs/telemetry-api.md`): one
/// session's row, its request timeline and its workers.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SessionFile {
    pub session: SessionRow,
    pub timeline: Vec<Request>,
    pub workers: Vec<FileWorker>,
}

/// One request on a session's timeline.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Request {
    pub ts: Option<i64>,
    /// Input, cache read and cache write: what its context held.
    pub context_tokens: Option<u64>,
    pub output: Option<u64>,
    pub hit_pct: Option<f64>,
    pub stop: Option<String>,
    /// A worker's, not the session's own.
    pub worker: bool,
    /// Its context fell more than 40 % from the request before.
    pub compaction: bool,
}

/// A session's worker as the store has it: its spend lags one ingest.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct FileWorker {
    pub handle: String,
    pub agent: Option<String>,
    pub spend: Option<f64>,
}

/// The requests a tape keeps (port spec §2 `live`: the last ~80).
pub const TAPE_ROWS: usize = 80;

/// A request on a tape (port spec §2 `tape`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    pub context: u64,
    /// Under 90 % of it read from the cache.
    pub cold: bool,
    /// Cut off at the output limit.
    pub cut: bool,
    pub worker: bool,
    pub compaction: bool,
}

/// A live session's tape: its last [`TAPE_ROWS`] requests, the host the
/// store has it on, and its workers' spend by handle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tape {
    pub marks: Vec<Mark>,
    pub host: Option<String>,
    pub spend: Vec<(String, f64)>,
}

impl Tape {
    pub fn of(f: &SessionFile) -> Tape {
        let from = f.timeline.len().saturating_sub(TAPE_ROWS);
        let marks = f.timeline[from..]
            .iter()
            .map(|r| Mark {
                context: r.context_tokens.unwrap_or(0),
                cold: r.hit_pct.is_some_and(|h| h < 90.),
                cut: r.stop.as_deref() == Some("max_tokens"),
                worker: r.worker,
                compaction: r.compaction,
            })
            .collect();
        Tape {
            marks,
            host: f.session.host.clone().filter(|h| !h.is_empty() && h != "unknown"),
            spend: f.workers.iter().filter_map(|w| Some((w.handle.clone(), w.spend?))).collect(),
        }
    }

    /// Its tallest context (its scale when the window is not known).
    pub fn top(&self) -> u64 {
        self.marks.iter().map(|m| m.context).max().unwrap_or(0)
    }

    /// Worker `handle`'s spend, if the store has it.
    pub fn spent(&self, handle: &str) -> Option<f64> {
        self.spend.iter().find(|(h, _)| h == handle).map(|(_, s)| *s)
    }
}

// ── the selection ─────────────────────────────────────────────────────────

/// The range chips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    D7,
    #[default]
    D30,
    D90,
    All,
}

impl Range {
    pub const ALL: [Range; 4] = [Range::D7, Range::D30, Range::D90, Range::All];

    pub fn key(self) -> &'static str {
        match self {
            Range::D7 => "7d",
            Range::D30 => "30d",
            Range::D90 => "90d",
            Range::All => "all",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Range::D7 => "7D",
            Range::D30 => "30D",
            Range::D90 => "90D",
            Range::All => "ALL",
        }
    }

    /// In words, for assistive technology.
    pub fn words(self) -> &'static str {
        match self {
            Range::D7 => "7 days",
            Range::D30 => "30 days",
            Range::D90 => "90 days",
            Range::All => "All time",
        }
    }

    pub fn parse(s: &str) -> Option<Range> {
        Range::ALL.into_iter().find(|r| r.key().eq_ignore_ascii_case(s) || r.label().eq_ignore_ascii_case(s))
    }

    /// `from` (unix ms) at `now_ms`; `None`: all time.
    pub fn from(self, now_ms: i64) -> Option<i64> {
        let days = match self {
            Range::D7 => 7,
            Range::D30 => 30,
            Range::D90 => 90,
            Range::All => return None,
        };
        Some(now_ms - days * 86_400_000)
    }
}

/// The questions one load asks (`host`: `None` is ALL): each answer's
/// place in [`Raw`], its synaps-telemetry method, and its params in the
/// order the dash's query string takes them. The host chips come from the
/// unfiltered `spend` by host.
pub fn queries(host: Option<&str>, from: Option<i64>) -> Vec<(&'static str, &'static str, crate::telemetry::Params)> {
    use serde_json::Value;
    let p = |extra: &[(&'static str, Value)], with_host: bool| {
        let mut p = extra.to_vec();
        if let (true, Some(h)) = (with_host, host) {
            p.push(("host", Value::from(h)));
        }
        if let Some(f) = from {
            p.push(("from", Value::from(f)));
        }
        p
    };
    let day = |group: &str| [("bucket", Value::from("day")), ("group", Value::from(group))];
    vec![
        ("summary", "telemetry.summary", p(&[], true)),
        ("spend_host", "telemetry.spend", p(&day("host"), false)),
        ("spend_model", "telemetry.spend", p(&day("model"), true)),
        ("spend_role", "telemetry.spend", p(&day("role"), true)),
        ("agents", "telemetry.agents", p(&[], true)),
        ("cache", "telemetry.cache", p(&[], true)),
        ("latency", "telemetry.latency", p(&[], true)),
        ("sessions", "telemetry.sessions", p(&[("sort", Value::from("cost")), ("limit", Value::from(SESSION_ROWS as u64))], true)),
        ("heatmap", "telemetry.heatmap", p(&[], true)),
        ("health", "telemetry.health", p(&[], true)),
    ]
}

/// The Sessions band's rows: the costliest this many.
pub const SESSION_ROWS: usize = 25;

/// A live session's tape asked of the store (`telemetry.session`): its id
/// is the journal's.
pub fn tape_query(journal: &str) -> (&'static str, crate::telemetry::Params) {
    ("telemetry.session", vec![("id", serde_json::Value::from(journal))])
}

/// One host's summary, for the source line ("avante live · bella to ...").
pub fn source_query(host: &str, from: Option<i64>) -> (&'static str, crate::telemetry::Params) {
    let mut p = vec![("host", serde_json::Value::from(host))];
    if let Some(f) = from {
        p.push(("from", serde_json::Value::from(f)));
    }
    ("telemetry.summary", p)
}

/// [`queries`] as the dash's paths.
#[cfg(test)]
pub fn paths(host: Option<&str>, from: Option<i64>) -> Vec<(&'static str, String)> {
    queries(host, from).into_iter().map(|(k, m, p)| (k, crate::telemetry::dash_path(m, &p))).collect()
}

/// [`source_query`] as the dash's path.
#[cfg(test)]
pub fn source_path(host: &str, from: Option<i64>) -> String {
    let (m, p) = source_query(host, from);
    crate::telemetry::dash_path(m, &p)
}

/// A query value, percent-encoded (all but `A-Z a-z 0-9 - . _ ~`).
pub fn query_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ── the ledger's bands and their folds ─────────────────────────────────────

/// A band of the Usage page. Each variant's number is its fold's
/// [`Band::bit`], pinned: never renumber or reorder them (a window's folds
/// would move to other bands). The page's order is [`Band::ALL`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Band {
    Budget = 0,
    Accounts = 1,
    Live = 2,
    Spend = 3,
    Tokens = 4,
    Cache = 5,
    Latency = 6,
    When = 7,
    Hosts = 8,
    Who = 9,
    Sessions = 10,
    Data = 11,
}

impl Band {
    /// The page's order: what is live now first (Haseeb), then a
    /// statement's (port spec §1): the balance, the accounts, the history.
    pub const ALL: [Band; 12] = [
        Band::Live,
        Band::Budget,
        Band::Accounts,
        Band::Spend,
        Band::Tokens,
        Band::Cache,
        Band::Latency,
        Band::When,
        Band::Hosts,
        Band::Who,
        Band::Sessions,
        Band::Data,
    ];

    /// Its key in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Band::Budget => "budget",
            Band::Accounts => "accounts",
            Band::Live => "live",
            Band::Spend => "spend",
            Band::Tokens => "tokens",
            Band::Cache => "cache",
            Band::Latency => "latency",
            Band::When => "when",
            Band::Hosts => "hosts",
            Band::Who => "who",
            Band::Sessions => "sessions",
            Band::Data => "data",
        }
    }

    pub fn parse(key: &str) -> Option<Band> {
        Band::ALL.into_iter().find(|b| b.key() == key)
    }

    /// Budget (the balance) and Live (what is open) never fold.
    pub fn folds(self) -> bool {
        !matches!(self, Band::Budget | Band::Live)
    }

    pub fn bit(self) -> u16 {
        1 << self as u16
    }

    /// Every band that folds, as [`Band::bit`]s.
    pub fn folding() -> u16 {
        Band::ALL.into_iter().filter(|b| b.folds()).fold(0, |m, b| m | b.bit())
    }
}

/// Which bands are folded by hand. A band nobody folded or opened takes
/// its width's default ([`Folds::DEFAULT`]); a choice made by hand wins
/// and is kept (saved with the panels, `usage_folds` in the settings file).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Folds {
    /// The bands chosen by hand.
    pub set: u16,
    /// Of those, the folded ones.
    pub shut: u16,
}

impl Folds {
    /// Under this pane width (px) the history arrives folded.
    pub const NARROW: f32 = 900.;

    /// The default at a width: at 900 px and over only Data arrives folded;
    /// under it, Accounts and every history band but Spend.
    pub fn default_shut(b: Band, narrow: bool) -> bool {
        b.folds() && if narrow { b != Band::Spend } else { b == Band::Data }
    }

    /// Whether `b` is folded at this width.
    pub fn shut(self, b: Band, narrow: bool) -> bool {
        if !b.folds() {
            false
        } else if self.set & b.bit() != 0 {
            self.shut & b.bit() != 0
        } else {
            Folds::default_shut(b, narrow)
        }
    }

    /// `b` set by hand to `shut`.
    pub fn with(self, b: Band, shut: bool) -> Folds {
        if !b.folds() {
            return self;
        }
        Folds { set: self.set | b.bit(), shut: if shut { self.shut | b.bit() } else { self.shut & !b.bit() } }
    }

    /// Its title clicked: the other way from how it is drawn, kept.
    pub fn toggled(self, b: Band, narrow: bool) -> Folds {
        self.with(b, !self.shut(b, narrow))
    }

    /// Every one of `bands` that folds is folded at this width.
    pub fn all_shut(self, bands: &[Band], narrow: bool) -> bool {
        bands.iter().filter(|b| b.folds()).all(|b| self.shut(*b, narrow))
    }

    /// FOLD ALL (`shut`) or OPEN ALL: each band that folds set by hand.
    pub fn all(self, shut: bool) -> Folds {
        Band::ALL.into_iter().fold(self, |f, b| f.with(b, shut))
    }

    /// The bands (as [`Band::bit`]s) set otherwise in `other`.
    pub fn changed(self, other: Folds) -> u16 {
        (self.set ^ other.set) | (self.shut ^ other.shut)
    }

    /// The saved folds `saved` (another window's choices among them) with
    /// `bands` written as this window set them; every other key kept as it
    /// was. Saved as `{"spend": false, "data": true}` (`true`: folded).
    pub fn merged_into(self, saved: Option<&serde_json::Value>, bands: u16) -> serde_json::Value {
        let mut m = saved.and_then(serde_json::Value::as_object).cloned().unwrap_or_default();
        for b in Band::ALL.into_iter().filter(|b| bands & self.set & b.bit() != 0) {
            m.insert(b.key().to_string(), (self.shut & b.bit() != 0).into());
        }
        m.into()
    }

    /// Read back; an unknown band or a value not a bool is skipped.
    pub fn from_json(v: Option<&serde_json::Value>) -> Folds {
        let Some(m) = v.and_then(serde_json::Value::as_object) else { return Folds::default() };
        m.iter().fold(Folds::default(), |f, (k, v)| match (Band::parse(k), v.as_bool()) {
            (Some(b), Some(shut)) => f.with(b, shut),
            _ => f,
        })
    }
}

/// The spend chart's switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpendBy {
    #[default]
    Host,
    Model,
    Role,
}

impl SpendBy {
    pub const ALL: [SpendBy; 3] = [SpendBy::Host, SpendBy::Model, SpendBy::Role];

    /// Its switch's label, tracked capitals.
    pub fn label(self) -> &'static str {
        match self {
            SpendBy::Host => "H O S T",
            SpendBy::Model => "M O D E L",
            SpendBy::Role => "M A I N   /   W O R K E R S",
        }
    }
}

// ── formatting ────────────────────────────────────────────────────────────

pub const NONE: &str = "—";

/// `1234567` → `1,234,567`.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Money: `$4,689` from $1,000, `$522.89` below.
pub fn money(v: f64) -> String {
    if v.abs() >= 1000. {
        let sign = if v < 0. { "-" } else { "" };
        format!("{sign}${}", thousands(v.abs().round() as u64))
    } else {
        format!("${v:.2}")
    }
}

pub fn money_or(v: Option<f64>) -> String {
    v.map(money).unwrap_or_else(|| NONE.into())
}

pub fn count_or(v: Option<u64>) -> String {
    v.map(thousands).unwrap_or_else(|| NONE.into())
}

/// Three significant figures with K, M, B: `22.6B`, `9.28B`, `150M`, `812`.
pub fn tokens(n: u64) -> String {
    let n = n as f64;
    let (v, unit) = match n {
        n if n >= 1e9 => (n / 1e9, "B"),
        n if n >= 1e6 => (n / 1e6, "M"),
        n if n >= 1e3 => (n / 1e3, "K"),
        n => return format!("{n:.0}"),
    };
    format!("{}{unit}", sig3(v))
}

/// A size: `26.5 MB`, `812 B`.
pub fn bytes(n: u64) -> String {
    let t = tokens(n);
    match t.chars().last() {
        Some(u @ ('K' | 'M' | 'B')) => format!(
            "{} {}",
            &t[..t.len() - 1],
            if u == 'B' {
                "GB"
            } else if u == 'M' {
                "MB"
            } else {
                "KB"
            }
        ),
        _ => format!("{t} B"),
    }
}

/// Three significant figures (`1.15`, `32.8`, `150`).
fn sig3(v: f64) -> String {
    if v >= 99.95 {
        format!("{v:.0}")
    } else if v >= 9.995 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

/// Milliseconds as seconds, three significant figures: `1.15 s`.
pub fn secs(ms: f64) -> String {
    let s = ms / 1000.;
    if s < 1. { format!("{:.0} ms", ms) } else { format!("{} s", sig3(s)) }
}

pub fn secs_or(ms: Option<f64>) -> String {
    ms.map(secs).unwrap_or_else(|| NONE.into())
}

pub fn pct(v: f64) -> String {
    format!("{v:.1} %")
}

/// A local day (`2026-11-11`) as `Nov 11`.
pub fn day_label(day: &str) -> String {
    let mut it = day.split('-');
    let (_, m, d) = (it.next(), it.next().and_then(|m| m.parse::<usize>().ok()), it.next().and_then(|d| d.parse::<u32>().ok()));
    match (m, d) {
        (Some(m @ 1..=12), Some(d)) => format!("{} {d}", MONTHS[m - 1]),
        _ => day.to_string(),
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Unix ms as `Nov 14 05:32`, New York time (the store's days are New
/// York's; the desktop carries no time-zone database).
pub fn stamp(ms: i64) -> String {
    let t = ms / 1000 + ny_offset(ms / 1000);
    let (_, m, d) = civil(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{} {d} {:02}:{:02}", MONTHS[(m - 1) as usize], s / 3600, s % 3600 / 60)
}

/// A unix ms as its New York day, `2026-11-14`.
pub fn ny_day(ms: i64) -> String {
    let t = ms / 1000 + ny_offset(ms / 1000);
    let (y, m, d) = civil(t.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// America/New_York's offset at unix time `t` (US rules since 2007: EDT
/// from the second Sunday of March 07:00 UTC to the first Sunday of
/// November 06:00 UTC).
fn ny_offset(t: i64) -> i64 {
    let (y, _, _) = civil(t.div_euclid(86_400));
    let sunday = |m: u32, nth: i64| {
        let first = days_from_civil(y, m, 1);
        let dow = (first + 4).rem_euclid(7); // 0 = Sunday
        first + (7 - dow) % 7 + 7 * (nth - 1)
    };
    let start = sunday(3, 2) * 86_400 + 7 * 3600;
    let end = sunday(11, 1) * 86_400 + 6 * 3600;
    if (start..end).contains(&t) { -4 * 3600 } else { -5 * 3600 }
}

/// Days since 1970-01-01 → (year, month, day) (Hinnant's algorithm).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// How long ago `ms` was, at `now_ms`: `40 s`, `5 min`, `3 h`, `2 d`.
pub fn age(ms: i64, now_ms: i64) -> String {
    let s = ((now_ms - ms) / 1000).max(0);
    match s {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86_400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

// ── what the view draws ───────────────────────────────────────────────────

/// A y axis: linear between `lo` and `hi`, or logarithmic (natural logs of
/// the bounds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    Linear(f64, f64),
    Log(f64, f64),
}

impl Scale {
    /// `v` as 0 (bottom) to 1 (top), clamped.
    pub fn at(self, v: f64) -> f32 {
        let (x, lo, hi) = match self {
            Scale::Linear(lo, hi) => (v, lo, hi),
            Scale::Log(lo, hi) => (v.max(1e-9).ln(), lo, hi),
        };
        if hi <= lo { 0. } else { ((x - lo) / (hi - lo)).clamp(0., 1.) as f32 }
    }

    /// The scale for these lines: from their lowest point to their highest,
    /// logarithmic.
    pub fn log_of(s: &Stack) -> Scale {
        let (lo, hi) = s
            .series
            .iter()
            .flat_map(|l| l.values.iter().flatten())
            .filter(|v| **v > 0.)
            .fold((f64::MAX, 0f64), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        if hi <= 0. { Scale::Log(0., 1.) } else { Scale::Log((lo * 0.8).ln(), (hi * 1.1).ln()) }
    }

    fn bounds(self) -> (f64, f64) {
        match self {
            Scale::Linear(lo, hi) | Scale::Log(lo, hi) => (lo, hi),
        }
    }
}

/// A plot's axes, laid out once per load: its scale, the y ticks (value
/// and label) and the x ticks (day index and label).
#[derive(Clone, Debug)]
pub struct Axes {
    pub scale: Scale,
    pub y: Vec<(f64, String)>,
    pub x: Vec<(usize, String)>,
}

impl Default for Axes {
    fn default() -> Self {
        Axes { scale: Scale::Linear(0., 1.), y: Vec::new(), x: Vec::new() }
    }
}

impl Axes {
    /// From 0 to the stack's max, round ticks.
    fn linear(s: &Stack, fmt: fn(f64) -> String) -> Axes {
        Axes::linear_to(s, s.max, fmt)
    }

    /// From 0 to `top`, round ticks.
    pub fn linear_to(s: &Stack, top: f64, fmt: fn(f64) -> String) -> Axes {
        Axes { scale: Scale::Linear(0., top), y: y_ticks(top, fmt), x: x_ticks(&s.days) }
    }

    /// A fixed floor and ceiling: three ticks.
    fn between(s: &Stack, lo: f64, hi: f64, fmt: fn(f64) -> String) -> Axes {
        let mid = (lo + hi) / 2.;
        Axes { scale: Scale::Linear(lo, hi), y: vec![(lo, fmt(lo)), (mid, fmt(mid)), (hi, fmt(hi))], x: x_ticks(&s.days) }
    }

    /// Logarithmic over the lines' points.
    fn log(s: &Stack, fmt: fn(f64) -> String) -> Axes {
        let scale = Scale::log_of(s);
        let (lo, hi) = scale.bounds();
        Axes { scale, y: log_ticks(lo, hi, fmt), x: x_ticks(&s.days) }
    }

    /// The y ticks as 0..1 of the plot (its grid lines).
    pub fn fracs(&self) -> Vec<f32> {
        self.y.iter().map(|(v, _)| self.scale.at(*v)).collect()
    }
}

/// A stacked daily chart: one value per day per series, `None` a gap.
#[derive(Clone, Debug, Default)]
pub struct Stack {
    pub days: Arc<[String]>,
    pub series: Vec<Line>,
    /// The tallest stack (bars) or the highest point (lines).
    pub max: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub key: String,
    /// `s1`.. by [`crate::theme::Palette::series`].
    pub color: usize,
    pub values: Vec<Option<f64>>,
    pub total: f64,
    /// Its readout with no day under the pointer: the range total (or the
    /// last known day, for values that do not add up), formatted once.
    pub label: String,
}

impl Stack {
    /// Each line's readout label: its total (of the days known; nothing
    /// known, a dash), or (`latest`) its last known day.
    fn labeled(mut self, fmt: fn(f64) -> String, latest: bool) -> Self {
        for l in &mut self.series {
            let last = l.values.iter().rev().flatten().next();
            l.label = match last {
                None => NONE.to_string(),
                Some(v) if latest => fmt(*v),
                Some(_) => fmt(l.total),
            };
        }
        self
    }

    fn finish_bars(mut self) -> Self {
        self.max = (0..self.days.len()).map(|i| self.series.iter().map(|s| s.values[i].unwrap_or(0.)).sum::<f64>()).fold(0., f64::max);
        self
    }

    /// The same series on `axis` (its days among them): a day it has not
    /// got is a gap.
    fn onto(mut self, axis: &Arc<[String]>) -> Self {
        if *self.days == **axis {
            return self;
        }
        let ix: BTreeMap<&str, usize> = axis.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();
        for l in &mut self.series {
            let mut values = vec![None; axis.len()];
            for (d, v) in self.days.iter().zip(&l.values) {
                if let Some(&i) = ix.get(d.as_str()) {
                    values[i] = *v;
                }
            }
            l.values = values;
        }
        self.days = axis.clone();
        self
    }

    /// The day index `x` (0..1 across the plot) falls on.
    pub fn index_at(&self, x: f32) -> Option<usize> {
        let n = self.days.len();
        (n > 0 && (0. ..=1.).contains(&x)).then(|| ((x * n as f32) as usize).min(n - 1))
    }
}

/// A host as its own summary has it now (Live now's other hosts).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostNow {
    pub host: String,
    /// Its last request (ms).
    pub last: Option<i64>,
    pub live_sessions: Option<u64>,
    pub live_workers: Option<u64>,
}

impl HostNow {
    /// Its line in Live now: the sessions and workers the store counts
    /// live on it, else its last request as the source line says it; and
    /// whether it is live (a request in the last 15 minutes).
    pub fn line(&self, now_ms: i64) -> (String, bool) {
        let live = self.last.is_some_and(|t| now_ms - t < 15 * 60_000);
        let text = match (self.live_sessions, self.last) {
            (Some(n), _) => {
                let w = self.live_workers.map_or_else(|| NONE.to_string(), |w| w.to_string());
                format!("{n} session{} · {w} workers", if n == 1 { "" } else { "s" })
            }
            (None, None) => "no data".into(),
            (None, Some(_)) if live => "live".into(),
            (None, Some(t)) => format!("to {}", stamp(t)),
        };
        (text, live)
    }
}

/// A host's line under the header.
#[derive(Clone, Debug)]
pub struct SourceLine {
    pub text: String,
    pub color: usize,
    pub empty: bool,
}

/// The hosts' fixed colours: avante `s1`, bella `s2`, jade `s3`, a fourth
/// `s4`, `unknown` the rest; other hosts after them by rank.
pub fn host_color(host: &str, rank: usize) -> usize {
    match host {
        "avante" => 0,
        "bella" => 1,
        "jade" => 2,
        "unknown" => 5,
        _ => (3 + rank).min(4),
    }
}

/// Everything the Usage view draws for one load.
#[derive(Clone, Debug, Default)]
pub struct Board {
    pub range: Range,
    pub generated_at: Option<i64>,
    pub hosts: Vec<String>,
    pub sources: Vec<SourceLine>,
    /// Each host's summary now (Live now's other hosts).
    pub hosts_now: Vec<HostNow>,
    /// The range's figures (spend, requests, sessions, tokens, cache hit;
    /// first token in the last hour), as the bands and fold lines give
    /// them; the cache band says its hit rate.
    pub cells: Vec<String>,
    /// Host, model, main / worker, and their axes.
    pub spend: [Arc<Stack>; 3],
    pub spend_axes: [Axes; 3],
    /// The day request-level data starts (from the host-filtered series),
    /// as an index into the day axis.
    pub request_ix: [Option<usize>; 3],
    pub prompt: Arc<Stack>,
    pub prompt_axes: Axes,
    pub models: Vec<(String, f64, f64)>,
    pub roles: Vec<(String, f64)>,
    /// The hit rate a day, drawn as what missed: its axes run from the
    /// plot's floor (the worst miss, rounded up, at most [`HIT_FLOOR`]) to
    /// 100 % at the top.
    pub hit: Arc<Stack>,
    pub hit_axes: Axes,
    /// Days whose hit rate is under the plot's floor (drawn at it).
    pub hit_below: usize,
    pub legacy_until: Option<usize>,
    pub releases: Vec<(usize, String)>,
    pub saved: (Option<f64>, Option<f64>),
    /// Cache writes by how long they were kept: 5 min, 1 hour, unknown;
    /// `None` where no day said.
    pub writes: (Option<u64>, Option<u64>, Option<u64>),
    pub keepwarm: Keepwarm,
    pub misses: Vec<(String, u64)>,
    pub ttft: Arc<Stack>,
    pub total: Arc<Stack>,
    pub ttft_axes: Axes,
    pub total_axes: Axes,
    /// A day whose p95 is over this is flagged: twice the median p95.
    pub ttft_hot: f64,
    pub total_hot: f64,
    pub split: String,
    /// Total time against prompt size, binned once.
    pub density: Arc<Density>,
    /// Tokens across (x), total time up (y), both logarithmic.
    pub scatter_axes: (Axes, Axes),
    pub heat: Vec<[u64; 24]>,
    pub heat_max: u64,
    pub agents: Vec<Agent>,
    pub agents_total: f64,
    pub sessions: Vec<SessionRow>,
    pub sessions_total: Option<u64>,
    pub stops: String,
    pub health_line: String,
    pub ingest: Vec<Source>,
    pub ingest_line: String,
    /// What each section cannot show for this host.
    pub notes: Notes,
    /// What each band still says folded.
    pub folded: Folded,
    /// Budget's month to date, and its burn: every host's whatever the
    /// filter.
    pub month: Month,
    pub budget_burn: Option<f64>,
    /// Spend's aside: the now figures.
    pub now: Vec<NowFigure>,
}

/// A sample binned once on arrival: `nx` × `ny` counts (row `j` from the
/// bottom), the largest, and each column's median y (0..1) where it has
/// four points or more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Density {
    pub nx: usize,
    pub ny: usize,
    pub cells: Vec<u32>,
    pub max: u32,
    pub medians: Vec<Option<f32>>,
}

impl Density {
    /// The bins the plot draws (port spec §2: up to 44 × 18).
    pub const NX: usize = 44;
    pub const NY: usize = 18;

    /// `points` (each 0..1 both ways) into `nx` × `ny` bins.
    pub fn bin(points: &[(f32, f32)], nx: usize, ny: usize) -> Density {
        let mut cells = vec![0u32; nx * ny];
        let mut cols: Vec<Vec<f32>> = vec![Vec::new(); nx];
        let at = |v: f32, n: usize| ((v * n as f32).floor().max(0.) as usize).min(n.saturating_sub(1));
        for &(x, y) in points.iter().filter(|p| p.0.is_finite() && p.1.is_finite()) {
            let (i, j) = (at(x, nx), at(y, ny));
            cells[j * nx + i] += 1;
            cols[i].push(y.clamp(0., 1.));
        }
        let medians = cols
            .into_iter()
            .map(|mut c| {
                (c.len() >= 4).then(|| {
                    c.sort_by(f32::total_cmp);
                    c[c.len() / 2]
                })
            })
            .collect();
        Density { nx, ny, max: cells.iter().copied().max().unwrap_or(0), cells, medians }
    }
}

/// One label and value of a folded band's line, with its series square.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub square: Option<usize>,
    pub key: String,
    pub value: String,
}

fn pair(square: Option<usize>, key: impl Into<String>, value: impl Into<String>) -> Pair {
    Pair { square, key: key.into(), value: value.into() }
}

/// What each history band says folded (port spec §2 `fold_line`): the
/// range's totals, formatted once per load.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folded {
    pub spend: Vec<Pair>,
    pub tokens: Vec<Pair>,
    pub cache: Vec<Pair>,
    pub latency: Vec<Pair>,
    pub when: Vec<Pair>,
    pub who: Vec<Pair>,
    pub sessions: Vec<Pair>,
    pub data: Vec<Pair>,
}

/// What [`Folded::of`] reads: the raw load and what the board built.
struct FoldFrom<'a> {
    raw: &'a Raw,
    by_host: &'a Stack,
    prompt: &'a Stack,
    hit: Option<f64>,
    ttft: &'a Stack,
    total: &'a Stack,
    heat: &'a [[u64; 24]],
    models: &'a [(String, f64, f64)],
    roles: &'a [(String, f64)],
    ingest: &'a [Source],
}

/// What a band with nothing in the range says folded.
pub const EMPTY: &str = "No requests in this range.";

impl Folded {
    fn of(f: &FoldFrom) -> Folded {
        let s = &f.raw.summary.all;
        let mut out = Folded { data: data_line(f.raw, f.ingest), ..Folded::default() };
        // Empty only when the store counted none: an unknown count is not
        // none.
        if s.requests == Some(0) && f.by_host.series.iter().all(|l| l.total <= 0.) {
            let none = vec![pair(None, EMPTY, "")];
            return Folded {
                spend: none.clone(),
                tokens: none.clone(),
                cache: none.clone(),
                latency: none.clone(),
                when: none.clone(),
                who: none.clone(),
                sessions: none,
                ..out
            };
        }
        out.spend = f.by_host.series.iter().map(|l| pair(Some(l.color), l.key.clone(), l.label.clone())).collect();
        // Of the days known; nothing known (or no series): a dash.
        let known = f.by_host.series.iter().any(|l| l.values.iter().any(Option::is_some));
        let total = known.then(|| f.by_host.series.iter().map(|l| l.total).sum());
        out.spend.push(pair(None, "total", money_or(total)));
        out.tokens = f.prompt.series.iter().map(|l| pair(Some(l.color), l.key.clone(), l.label.clone())).collect();
        out.tokens.push(pair(None, "output", s.tokens.output.map(tokens).unwrap_or_else(|| NONE.into())));
        out.cache = vec![pair(Some(0), "hit rate", f.hit.map(pct).unwrap_or_else(|| NONE.into()))];
        if let Some(n) = f.raw.cache.keepwarm.pings {
            out.cache.push(pair(None, "keep-warm", format!("{} pings", thousands(n))));
        }
        let mid = |st: &Stack, i: usize| secs_or(median(st.series.get(i).into_iter().flat_map(|l| l.values.iter().copied())));
        out.latency = vec![
            pair(Some(0), "first token p50", mid(f.ttft, 0)),
            pair(None, "p95", mid(f.ttft, 1)),
            pair(Some(1), "total p50", mid(f.total, 0)),
            pair(None, "p95", mid(f.total, 1)),
        ];
        let (mut peak, mut at) = (0, (0, 0));
        for (d, row) in f.heat.iter().enumerate() {
            for (h, &n) in row.iter().enumerate() {
                if n > peak {
                    (peak, at) = (n, (d, h));
                }
            }
        }
        const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        out.when = if peak == 0 {
            vec![pair(None, "busiest hour", NONE)]
        } else {
            vec![
                pair(None, "busiest hour", format!("{} {:02}:00", DAYS[at.0.min(6)], at.1)),
                pair(None, "", format!("{} requests", thousands(peak))),
            ]
        };
        if let Some((name, spend, _)) = f.models.first() {
            out.who.push(pair(Some(0), name.clone(), money(*spend)));
        }
        if let Some(a) =
            f.raw.agents.agents.iter().filter(|a| a.spend.is_some()).max_by(|a, b| a.spend.unwrap_or(0.).total_cmp(&b.spend.unwrap_or(0.)))
        {
            out.who.push(pair(Some(1), a.name.clone(), money_or(a.spend)));
        }
        let roles: f64 = f.roles.iter().map(|r| r.1).sum();
        if let Some(w) = f.roles.iter().find(|r| r.0 == "workers").filter(|_| roles > 0.) {
            out.who.push(pair(None, "workers", format!("{:.0} %", 100. * w.1 / roles)));
        }
        if out.who.is_empty() {
            out.who.push(pair(None, "spend by model", NONE));
        }
        let sessions = &f.raw.sessions;
        out.sessions = vec![pair(None, "sessions", count_or(sessions.total))];
        if let Some(top) =
            sessions.rows.iter().filter(|r| r.spend.is_some()).max_by(|a, b| a.spend.unwrap_or(0.).total_cmp(&b.spend.unwrap_or(0.)))
        {
            let title = top.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| top.id.clone());
            out.sessions.push(pair(None, "costliest", format!("{title} {}", money_or(top.spend))));
        }
        out
    }
}

/// Data's folded line: the sources, how far behind, what could not be read.
/// A source's lag is known when its size and its read point both are: all
/// known, their sum ("none" at 0); none known (or no sources said), a dash;
/// some, the known part and how many are unknown.
fn data_line(raw: &Raw, ingest: &[Source]) -> Vec<Pair> {
    let h = &raw.health.ingest;
    let known: Vec<u64> = ingest.iter().filter_map(|s| Some(s.size?.saturating_sub(s.offset?))).collect();
    let (lag, unknown) = (known.iter().sum::<u64>(), ingest.len() - known.len());
    let sq = (lag > 0).then_some(WARN);
    let behind = match (known.is_empty(), unknown) {
        (true, _) => pair(None, "behind", NONE),
        (false, 0) if lag == 0 => pair(None, "behind", "none"),
        (false, 0) => pair(sq, "behind", bytes(lag)),
        (false, n) => pair(sq, "behind", format!("{} known, {n} {} unknown", bytes(lag), if n == 1 { "source" } else { "sources" })),
    };
    vec![
        pair(None, "sources", thousands(ingest.len() as u64)),
        behind,
        pair(None, "unreadable lines", count_or(h.bad_lines)),
        pair(None, "errors", count_or(h.errors)),
    ]
}

/// A [`Pair`]'s square in `warn_mark`, not a series.
pub const WARN: usize = usize::MAX;

/// Spend's aside (port spec §2 `spend`): today and the last hour, each
/// over its last 14 days on the day axis (`spend`: the spend chart's
/// series; `ttft`, `total`: p50 first).
fn now_figures(raw: &Raw, axis: &[String], spend: &Stack, ttft: &Stack, total: &Stack) -> Vec<NowFigure> {
    let n = &raw.summary.now;
    let tail = |v: Vec<Option<f64>>| v[v.len().saturating_sub(14)..].to_vec();
    let p50 = |s: &Stack| tail(s.series.first().map(|l| l.values.clone()).unwrap_or_default());
    let spent: Vec<Option<f64>> = (0..axis.len())
        .map(|i| {
            let known: Vec<f64> = spend.series.iter().filter_map(|l| l.values.get(i).copied().flatten()).collect();
            (!known.is_empty()).then(|| known.iter().sum())
        })
        .collect();
    let day_note =
        median(spent.iter().map(|v| v.filter(|v| *v > 0.))).map_or_else(|| "none in range".into(), |m| format!("median {}", money(m)));
    let requests = tail(axis.iter().map(|d| raw.latency.daily.iter().find(|x| x.day == *d)?.n.map(|v| v as f64)).collect());
    let hit = tail(axis.iter().map(|d| raw.cache.daily.iter().find(|x| x.day == *d)?.hit_pct.map(|v| (v - 75.).max(0.))).collect());
    let fig = |label, value: String, n, note: &str, strip| NowFigure { label, value, n, note: note.into(), strip };
    let burn = n.burn_rate_per_hour;
    vec![
        fig("spend today", money_or(n.spend_today), n.spend_today, &day_note, tail(spent)),
        fig("burn", burn.map_or_else(|| NONE.into(), |v| format!("{}/h", money(v))), burn, "last hour", Vec::new()),
        fig("requests", count_or(n.requests_today), n.requests_today.map(|v| v as f64), "14 days", requests),
        fig("cache hit", n.hit_pct_1h.map_or_else(|| NONE.into(), pct), n.hit_pct_1h, "last hour", hit),
        fig("first token", secs_or(n.ttft_p50_ms_1h), n.ttft_p50_ms_1h, "p50, last hour", p50(ttft)),
        fig("total time", secs_or(n.total_p50_ms_1h), n.total_p50_ms_1h, "p50, last hour", p50(total)),
    ]
}

/// The middle value of those known (the lower of two middles).
fn median(v: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let mut v: Vec<f64> = v.flatten().filter(|x| x.is_finite()).collect();
    v.sort_by(f64::total_cmp);
    (!v.is_empty()).then(|| v[(v.len() - 1) / 2])
}

#[derive(Clone, Debug, Default)]
pub struct Notes {
    pub spend: String,
    pub tokens: String,
    pub models: String,
    pub cache: String,
    pub latency: String,
    pub activity: String,
    pub agents: String,
    pub sessions: String,
}

/// The union of the days a chart's sources name, in order.
fn days_of<'a>(lists: impl Iterator<Item = &'a str>) -> Vec<String> {
    lists.collect::<BTreeSet<_>>().into_iter().map(str::to_string).collect()
}

/// Series on a shared day axis; the five largest kept, the rest summed
/// as `other` (when `top` is set).
fn stack_of(spend: &Spend, keep: impl Fn(&str) -> bool, top: Option<usize>, color: impl Fn(&str, usize) -> usize) -> Stack {
    // The axis is the kept series' own: a host chip's chart starts at that host's first day.
    let days = days_of(spend.series.iter().filter(|s| keep(&s.key)).flat_map(|s| s.points.iter().map(|p| p.0.as_str())));
    let ix: BTreeMap<&str, usize> = days.iter().enumerate().map(|(i, d)| (d.as_str(), i)).collect();
    let mut lines: Vec<Line> = spend
        .series
        .iter()
        .filter(|s| keep(&s.key))
        .map(|s| {
            let mut values = vec![None; days.len()];
            // An explicit null stays unknown (a gap, a dash), never 0.
            for (d, v) in &s.points {
                values[ix[d.as_str()]] = *v;
            }
            let total = values.iter().map(|v| v.unwrap_or(0.)).sum();
            Line { key: s.key.clone(), color: 0, values, total, label: String::new() }
        })
        .collect();
    lines.sort_by(|a, b| b.total.total_cmp(&a.total));
    if let Some(k) = top.filter(|&k| lines.len() > k) {
        let rest = lines.split_off(k);
        let mut values = vec![None; days.len()];
        for l in &rest {
            for (v, x) in values.iter_mut().zip(&l.values) {
                if let Some(x) = x {
                    *v = Some(v.unwrap_or(0.) + x);
                }
            }
        }
        lines.push(Line { key: "other".into(), color: 5, values, total: rest.iter().map(|l| l.total).sum(), label: String::new() });
    }
    for (rank, l) in lines.iter_mut().enumerate() {
        if l.key != "other" {
            l.color = color(&l.key, rank);
        }
    }
    Stack { days: days.into(), series: lines, max: 0. }.finish_bars()
}

/// Lines (not stacked) on one day axis; the max is the highest point.
fn lines_of(days: Vec<String>, series: Vec<Line>) -> Stack {
    let max = series.iter().flat_map(|s| s.values.iter().flatten().copied()).fold(0., f64::max);
    Stack { days: days.into(), series, max }
}

impl Board {
    /// Everything the view draws, from one load. `hosts`: the chips (the
    /// unfiltered host series, `unknown` never one).
    pub fn build(raw: &Raw, host: Option<&str>, range: Range, now_ms: i64) -> Board {
        let s = &raw.summary.all;
        let hosts: Vec<String> = {
            let mut h: Vec<&Series> = raw.spend_host.series.iter().filter(|s| s.key != "unknown").collect();
            h.sort_by(|a, b| a.key.cmp(&b.key));
            h.into_iter().map(|s| s.key.clone()).collect()
        };
        let rank = |k: &str| hosts.iter().position(|h| h == k).unwrap_or(0);
        // The spend charts.
        let by_host = stack_of(&raw.spend_host, |k| host.is_none_or(|h| h == k), None, |k, _| host_color(k, rank(k).saturating_sub(3)))
            .labeled(money, false);
        let by_model = stack_of(&raw.spend_model, |_| true, Some(5), |_, r| r.min(4)).labeled(money, false);
        let by_role = stack_of(&raw.spend_role, |_| true, None, |k, _| if k == "main" { 0 } else { 1 }).labeled(money, false);
        // One day axis (port spec §1): every day chart on the union of
        // their days, so a day is one vertical line down the page.
        let cache_days: Vec<String> = raw.cache.daily.iter().map(|d| d.day.clone()).collect();
        let lat_days: Vec<String> = raw.latency.daily.iter().map(|d| d.day.clone()).collect();
        let axis: Arc<[String]> = days_of(
            [&by_host.days[..], &by_model.days[..], &by_role.days[..], &cache_days, &lat_days].into_iter().flatten().map(String::as_str),
        )
        .into();
        let (by_host, by_model, by_role) = (by_host.onto(&axis), by_model.onto(&axis), by_role.onto(&axis));
        // The host-filtered series say where request-level data starts
        // (`spend_host` is unfiltered: the chips come from it).
        let request_day = raw.spend_model.request_day().or(raw.spend_role.request_day());
        let request_at = |s: &Stack| request_day.and_then(|d| s.days.iter().position(|x| x.as_str() >= d)).filter(|&i| i > 0);
        let request_ix = [request_at(&by_host), request_at(&by_model), request_at(&by_role)];
        let role_total = |k: &str| by_role.series.iter().find(|l| l.key == k).map(|l| l.total);
        // Cache.
        let cd = &raw.cache.daily;
        // A sum of the days that said (none said: unknown).
        let sum = |f: fn(&CacheDay) -> Option<u64>| {
            let said: Vec<u64> = cd.iter().filter_map(f).collect();
            (!said.is_empty()).then(|| said.iter().sum::<u64>())
        };
        // The hit rate of the days whose read, write and fresh input are
        // all known: an unknown count is no miss.
        let (read, all) = cd
            .iter()
            .filter_map(|d| Some((d.read?, d.read? + d.write? + d.fresh_input?)))
            .fold((0u64, 0u64), |(r, a), (x, y)| (r + x, a + y));
        let hit = (all > 0).then(|| 100. * read as f64 / all as f64);
        let col = |key: &str, color: usize, f: fn(&CacheDay) -> Option<u64>| {
            let values: Vec<Option<f64>> = cd.iter().map(|d| f(d).map(|v| v as f64)).collect();
            Line { key: key.into(), color, total: values.iter().flatten().sum(), values, label: String::new() }
        };
        let prompt = Stack {
            days: cache_days.clone().into(),
            series: vec![col("cache read", 0, |d| d.read), col("cache write", 1, |d| d.write), col("fresh input", 2, |d| d.fresh_input)],
            max: 0.,
        }
        .finish_bars()
        .labeled(token_axis, false)
        .onto(&axis);
        let hit_line = Line {
            key: "hit rate".into(),
            color: 0,
            values: cd.iter().map(|d| d.hit_pct).collect(),
            total: hit.unwrap_or(0.),
            label: String::new(),
        };
        // The miss plot's depth: the worst day's miss, rounded up to a step,
        // never past the floor.
        let worst = cd.iter().filter_map(|d| d.hit_pct).map(|h| 100. - h).fold(0., f64::max);
        let depth = [2., 5., 10., 20., 50.].into_iter().find(|s| *s >= worst).unwrap_or(100. - HIT_FLOOR).min(100. - HIT_FLOOR);
        let floor = 100. - depth;
        let hit_below = cd.iter().filter(|d| d.hit_pct.is_some_and(|v| v < floor)).count();
        let legacy_until = cd.iter().rfind(|d| d.grain == "legacy").and_then(|d| axis.iter().position(|x| *x == d.day)).map(|i| i + 1);
        let releases = raw
            .cache
            .releases
            .iter()
            .filter_map(|r| {
                let day = ny_day(r.ts);
                let i = axis.iter().position(|d| *d >= day)?;
                (cache_days.first().is_some_and(|f| *f <= day)).then(|| (i, r.tag.clone()))
            })
            .collect();
        // Latency.
        let ld = &raw.latency.daily;
        let lat = |key: &str, color: usize, f: fn(&LatencyDay) -> Option<f64>| {
            let values: Vec<Option<f64>> = ld.iter().map(|d| f(d).filter(|v| *v > 0.)).collect();
            Line { key: key.into(), color, total: 0., values, label: String::new() }
        };
        let mut ttft_lines = vec![lat("p50", 0, |d| d.ttft_p50), lat("p95", 0, |d| d.ttft_p95)];
        if ld.iter().any(|d| d.ttft_p99.is_some()) {
            ttft_lines.push(lat("p99", 0, |d| d.ttft_p99));
        }
        let ttft = lines_of(lat_days.clone(), ttft_lines).labeled(secs, true).onto(&axis);
        let total =
            lines_of(lat_days, vec![lat("p50", 1, |d| d.total_p50), lat("p95", 1, |d| d.total_p95)]).labeled(secs, true).onto(&axis);
        let p95 = |s: &Stack| median(s.series.get(1).into_iter().flat_map(|l| l.values.iter().copied()));
        let (ttft_hot, total_hot) = (p95(&ttft).map_or(f64::INFINITY, |m| 2. * m), p95(&total).map_or(f64::INFINITY, |m| 2. * m));
        let sp = &raw.latency.split;
        let split = format!(
            "headers p50 {}  ·  first event p50 {}  ·  stream p50 {}  ·  retries {}",
            secs_or(sp.headers_p50),
            secs_or(sp.first_event_p50),
            secs_or(sp.stream_p50),
            match (raw.latency.retries.requests_with_retry, raw.latency.retries.rate_pct) {
                (Some(n), Some(r)) => format!("{} ({r:.1} %)", thousands(n)),
                (Some(n), None) => thousands(n),
                _ => NONE.into(),
            }
        );
        let pts: Vec<(f64, f64)> =
            raw.latency.by_context.iter().filter_map(|&(t, ms)| Some((t?, ms?))).filter(|(t, ms)| *t > 0. && *ms > 0.).collect();
        let lo_hi = |f: fn(&(f64, f64)) -> f64| {
            let (lo, hi) = pts.iter().map(f).fold((f64::MAX, 0f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
            if pts.is_empty() { (1., 10.) } else { (lo.ln(), hi.ln().max(lo.ln() + 1e-6)) }
        };
        let (xr, yr) = (lo_hi(|p| p.0), lo_hi(|p| p.1));
        let scatter: Vec<(f32, f32)> =
            pts.iter().map(|(t, ms)| (((t.ln() - xr.0) / (xr.1 - xr.0)) as f32, ((ms.ln() - yr.0) / (yr.1 - yr.0)) as f32)).collect();
        let density = Density::bin(&scatter, Density::NX, Density::NY);
        // Activity.
        let mut heat = vec![[0u64; 24]; 7];
        for &(d, h, n) in &raw.heatmap.cells {
            if d < 7 && h < 24 {
                heat[d][h] = n;
            }
        }
        let heat_max = heat.iter().flatten().copied().max().unwrap_or(0);
        // Models (v1: spend only, from the model series).
        let model_total: f64 = raw.spend_model.series.iter().map(|s| s.points.iter().map(|p| p.1.unwrap_or(0.)).sum::<f64>()).sum();
        let mut models: Vec<(String, f64, f64)> = raw
            .spend_model
            .series
            .iter()
            .map(|s| {
                let t: f64 = s.points.iter().map(|p| p.1.unwrap_or(0.)).sum();
                (s.key.clone(), t, if model_total > 0. { t / model_total } else { 0. })
            })
            .filter(|m| m.1 > 0.)
            .collect();
        models.sort_by(|a, b| b.1.total_cmp(&a.1));
        let roles: Vec<(String, f64)> = ["main", "worker"]
            .iter()
            .map(|k| ((if *k == "main" { "main" } else { "workers" }).to_string(), role_total(k).unwrap_or(0.)))
            .collect();
        // The range's figures.
        let tokens_all = s.tokens.sum();
        let now = &raw.summary.now;
        let cells = vec![
            money_or(s.spend),
            count_or(s.requests),
            count_or(s.sessions),
            if s.requests.is_some() || tokens_all > 0 { tokens(tokens_all) } else { NONE.into() },
            hit.map(pct).unwrap_or_else(|| NONE.into()),
            secs_or(now.ttft_p50_ms_1h),
        ];
        // The source line: each host chip's last data in the range.
        let sources = raw
            .sources
            .iter()
            .map(|(h, last)| {
                let (text, empty) = match last {
                    None => (format!("{h} no data in range"), true),
                    Some(t) if now_ms - t < 15 * 60_000 => (format!("{h} live"), false),
                    Some(t) => (format!("{h} to {}", stamp(*t)), false),
                };
                SourceLine { text, color: host_color(h, rank(h).saturating_sub(3)), empty }
            })
            .collect();
        // Agents, sessions, data.
        let agents_total = raw.agents.agents.iter().map(|a| a.spend.unwrap_or(0.)).sum();
        let h = &raw.health;
        let stops = h
            .stops
            .iter()
            .map(|s| format!("{} {}", s.stop.as_deref().unwrap_or("none"), thousands(s.count)))
            .collect::<Vec<_>>()
            .join("  ·  ");
        let health_line =
            format!("refusal retries {}  ·  tools-changed misses {}", count_or(h.refusal_retries), count_or(h.tools_changed_misses));
        let ingest_line = format!(
            "ingest {}  ·  errors {}  ·  bad lines {}  ·  lost bytes {}{}",
            h.ingest.last_run.map(|t| format!("{} ago", age(t, now_ms))).unwrap_or_else(|| NONE.into()),
            count_or(h.ingest.errors),
            count_or(h.ingest.bad_lines),
            count_or(h.ingest.lost_bytes),
            h.ingest.last_error.as_deref().map(|e| format!("  ·  last error: {e}")).unwrap_or_default()
        );
        let mut ingest: Vec<Source> = h.ingest.sources.iter().filter(|x| host.is_none_or(|hh| hh == x.host)).cloned().collect();
        ingest.sort_by(|a, b| (a.host.as_str(), a.kind.as_str()).cmp(&(b.host.as_str(), b.kind.as_str())));
        let notes = notes(host, raw, request_day);
        let folded = Folded::of(&FoldFrom {
            raw,
            by_host: &by_host,
            prompt: &prompt,
            hit,
            ttft: &ttft,
            total: &total,
            heat: &heat,
            models: &models,
            roles: &roles,
            ingest: &ingest,
        });
        let mut hit_stack = lines_of(cache_days, vec![hit_line]).labeled(pct, false).onto(&axis);
        // The range's rate is the counts' (none: a dash), whatever the
        // days' own say.
        if let Some(l) = hit_stack.series.first_mut() {
            l.label = hit.map_or_else(|| NONE.into(), pct);
        }
        let now = now_figures(raw, &axis, &by_host, &ttft, &total);
        let month = Month::of(&raw.month, now_ms, |k| host_color(k, rank(k).saturating_sub(3)));
        let scatter_axes = (
            Axes { scale: Scale::Log(xr.0, xr.1), y: log_ticks(xr.0, xr.1, token_axis), x: Vec::new() },
            Axes { scale: Scale::Log(yr.0, yr.1), y: log_ticks(yr.0, yr.1, secs), x: Vec::new() },
        );
        Board {
            range,
            generated_at: raw.summary.generated_at,
            hosts,
            sources,
            hosts_now: raw.hosts_now.clone(),
            cells,
            spend_axes: [Axes::linear(&by_host, money), Axes::linear(&by_model, money), Axes::linear(&by_role, money)],
            spend: [Arc::new(by_host), Arc::new(by_model), Arc::new(by_role)],
            request_ix,
            prompt_axes: Axes::linear(&prompt, token_axis),
            prompt: Arc::new(prompt),
            models,
            roles,
            hit_axes: Axes::between(&hit_stack, floor, 100., |v| format!("{v:.0} %")),
            hit: Arc::new(hit_stack),
            hit_below,
            legacy_until,
            releases,
            saved: (s.saved_by_cache, s.saved_by_cache_net),
            writes: (sum(|d| d.write_5m), sum(|d| d.write_1h), sum(|d| d.write_unknown)),
            keepwarm: raw.cache.keepwarm.clone(),
            misses: raw.cache.miss_reasons.iter().map(|m| (m.reason.clone().unwrap_or_else(|| "unknown".into()), m.count)).collect(),
            ttft_axes: Axes::log(&ttft, secs),
            total_axes: Axes::log(&total, secs),
            ttft_hot,
            total_hot,
            ttft: Arc::new(ttft),
            total: Arc::new(total),
            split,
            density: Arc::new(density),
            scatter_axes,
            heat,
            heat_max,
            agents: raw.agents.agents.clone(),
            agents_total,
            sessions: raw.sessions.rows.clone(),
            sessions_total: raw.sessions.total,
            stops,
            health_line,
            ingest,
            ingest_line,
            notes,
            folded,
            month,
            budget_burn: match host {
                None => raw.summary.now.burn_rate_per_hour,
                Some(_) => raw.all_now.as_ref().and_then(|n| n.burn_rate_per_hour),
            },
            now,
        }
    }
}

impl Board {
    /// What a folded band says on `day` (port spec §2 `fold_line`): Spend,
    /// Tokens, Cache and Latency that day's figures; the others keep the
    /// range (`None`).
    pub fn folded_on(&self, band: Band, day: &str) -> Option<Vec<Pair>> {
        let get = |s: &Stack, k: usize| s.days.iter().position(|d| d == day).and_then(|i| s.series.get(k)?.values[i]);
        let tok = |k: usize| get(&self.prompt, k).map(|v| tokens(v as u64)).unwrap_or_else(|| NONE.into());
        Some(match band {
            Band::Spend => {
                let s = &self.spend[0];
                let mut out: Vec<Pair> =
                    s.series.iter().enumerate().map(|(k, l)| pair(Some(l.color), l.key.clone(), money_or(get(s, k)))).collect();
                let known: Vec<f64> = (0..s.series.len()).filter_map(|k| get(s, k)).collect();
                out.push(pair(None, "total", money_or((!known.is_empty()).then(|| known.iter().sum()))));
                out
            }
            Band::Tokens => self.prompt.series.iter().enumerate().map(|(k, l)| pair(Some(l.color), l.key.clone(), tok(k))).collect(),
            Band::Cache => vec![
                pair(Some(0), "hit rate", get(&self.hit, 0).map(pct).unwrap_or_else(|| NONE.into())),
                pair(None, "rewritten", tok(1)),
                pair(None, "read", tok(0)),
            ],
            Band::Latency => vec![
                pair(Some(0), "first token p50", secs_or(get(&self.ttft, 0))),
                pair(None, "p95", secs_or(get(&self.ttft, 1))),
                pair(Some(1), "total p50", secs_or(get(&self.total, 0))),
                pair(None, "p95", secs_or(get(&self.total, 1))),
            ],
            _ => return None,
        })
    }

    /// Whether `day` is on the page's day axis.
    pub fn has_day(&self, day: &str) -> bool {
        self.spend[0].days.iter().any(|d| d == day)
    }
}

/// The month to date (port spec §2 `budget`): New York's calendar month,
/// every host whatever the filter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Month {
    /// Its name, its first day, its length, today's date in it and how
    /// much of today has gone (0..1).
    pub name: &'static str,
    pub first: String,
    pub days: u32,
    pub dom: u32,
    pub frac: f64,
    /// A brick a day from the 1st to today, split by host.
    pub bricks: Vec<Brick>,
    /// What it has spent (none: nothing known); `whole`: every host's
    /// every day known (else `spent` is the part known).
    pub spent: Option<f64>,
    pub whole: bool,
    /// A day, over the full days sampled (`sample` of them, the last seven
    /// at most); none with none to go on.
    pub rate: Option<f64>,
    pub sample: usize,
    /// At that rate, the month's end (none: not known).
    pub projected: Option<f64>,
}

/// A day of the month: what each host spent (its colour, dollars), and the
/// sum of what is known (none: nothing).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Brick {
    pub day: String,
    pub parts: Vec<(usize, f64)>,
    pub v: Option<f64>,
}

/// The month against a limit.
#[derive(Clone, Debug, PartialEq)]
pub struct Pace {
    pub limit: f64,
    /// Where an even pace would be today.
    pub even: f64,
    /// A day, for the rest of the month, that still ends under the limit
    /// (none: not known).
    pub allowance: Option<f64>,
    /// The day it falls (past, or at the pace).
    pub limit_day: Option<String>,
    pub state: PaceState,
}

impl Pace {
    /// What the allowance's figure is said to be: at the limit or past it
    /// none is left, and nothing ends under it.
    pub fn allowance_said(&self) -> &'static str {
        match self.allowance {
            None => "spend not known",
            Some(_) if self.state == PaceState::Over => "limit passed",
            Some(a) if a <= 0. => "limit reached",
            Some(_) => "to end under the limit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaceState {
    Under,
    Heading,
    Over,
    /// Not enough known to say.
    Unknown,
}

const MONTH_NAMES: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// Budget's title a month.
const BUDGET_TITLES: [&str; 12] = [
    "J A N U A R Y   B U D G E T",
    "F E B R U A R Y   B U D G E T",
    "M A R C H   B U D G E T",
    "A P R I L   B U D G E T",
    "M A Y   B U D G E T",
    "J U N E   B U D G E T",
    "J U L Y   B U D G E T",
    "A U G U S T   B U D G E T",
    "S E P T E M B E R   B U D G E T",
    "O C T O B E R   B U D G E T",
    "N O V E M B E R   B U D G E T",
    "D E C E M B E R   B U D G E T",
];

impl Month {
    /// The month `now_ms` is in, New York's, from its spend by host
    /// (`color`: a host's series colour).
    pub fn of(spend: &Spend, now_ms: i64, color: impl Fn(&str) -> usize) -> Month {
        let off = ny_offset(now_ms.div_euclid(1000)) * 1000;
        let today = (now_ms + off).div_euclid(86_400_000);
        let (y, m, dom) = civil(today);
        // How much of today has gone: from its midnight to the next, as
        // long as the day is (23 or 25 hours when the clocks change).
        let (start, next) = (ny_midnight(today), ny_midnight(today + 1));
        let frac = ((now_ms - start) as f64 / (next - start) as f64).clamp(0., 1.);
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        let days = (days_from_civil(ny, nm, 1) - days_from_civil(y, m, 1)) as u32;
        // Each host's point a day: a figure, or an explicit null (not
        // known); none sent is nothing spent (a dense series ends at its
        // last day of spend).
        let (bricks, whole): (Vec<Brick>, Vec<bool>) = (1..=dom)
            .map(|d| {
                let day = format!("{y:04}-{m:02}-{d:02}");
                let said: Vec<(usize, Option<f64>)> =
                    spend.series.iter().filter_map(|s| Some((color(&s.key), s.points.iter().find(|p| p.0 == day)?.1))).collect();
                let known: Vec<(usize, f64)> = said.iter().filter_map(|&(c, v)| Some((c, v?))).collect();
                let whole = known.len() == said.len();
                let mut parts: Vec<(usize, f64)> = known.iter().copied().filter(|p| p.1 > 0.).collect();
                parts.sort_by_key(|p| p.0);
                // Every point null: nothing known that day.
                let v = (whole || !known.is_empty()).then(|| known.iter().map(|p| p.1).sum());
                (Brick { v, day, parts }, whole)
            })
            .unzip();
        let whole = whole.iter().all(|w| *w);
        let known: Vec<f64> = bricks.iter().filter_map(|b| b.v).collect();
        let spent = (!known.is_empty()).then(|| known.iter().sum::<f64>());
        // The last seven full days (today is not one), those known; on the
        // 1st there are none.
        let full = &bricks[..bricks.len() - 1];
        let last: Vec<f64> = full[full.len().saturating_sub(7)..].iter().filter_map(|b| b.v).collect();
        let rate = (!last.is_empty()).then(|| last.iter().sum::<f64>() / last.len() as f64);
        let mut month = Month {
            name: MONTH_NAMES[m as usize - 1],
            first: format!("{y:04}-{m:02}-01"),
            days,
            dom,
            frac,
            bricks,
            spent,
            whole,
            rate,
            sample: last.len(),
            projected: None,
        };
        // A forecast only from the whole month and a full day to go on.
        month.projected = spent.zip(rate).filter(|_| whole).map(|(s, r)| s + r * month.left());
        month
    }

    /// What the projection goes on: the last full days, as many as there
    /// are (seven at most).
    pub fn pace_said(&self) -> String {
        match self.sample {
            1 => "the last day's pace".into(),
            n => format!("the last {n} days' pace"),
        }
    }

    /// What the projection goes on, for Budget's note: the full days
    /// there are (as `pace_said`), or why there is none.
    pub fn basis(&self) -> String {
        match self.projected {
            Some(_) => format!("the projection runs at {}.", self.pace_said()),
            None if self.spent.is_none() => "spend not known, so no projection.".into(),
            None if !self.whole => "some spend not known, so no projection.".into(),
            None => "no full day yet, so no projection.".into(),
        }
    }

    /// Its title on Budget's band.
    pub fn title(&self) -> &'static str {
        MONTH_NAMES.iter().position(|m| *m == self.name).map_or(BUDGET_TITLES[0], |i| BUDGET_TITLES[i])
    }

    /// The days left, today's rest among them.
    pub fn left(&self) -> f64 {
        f64::from(self.days) - f64::from(self.dom) + (1. - self.frac)
    }

    /// Day `d` of the month.
    fn date(&self, d: u32) -> String {
        format!("{}{d:02}", &self.first[..8])
    }

    /// Against `limit` (none: no pace): where an even pace is, what a day
    /// may cost to end under it, and the day it falls (the day the month
    /// passed it, or at the last seven days' pace).
    pub fn pace(&self, limit: Option<f64>) -> Option<Pace> {
        let limit = limit.filter(|l| *l > 0.)?;
        // Past it on what is known is past it; under or heading over needs
        // the projection (the whole month, a full day to go on).
        let state = match (self.spent, self.projected) {
            (Some(s), _) if s > limit => PaceState::Over,
            (_, Some(p)) if p > limit => PaceState::Heading,
            (_, Some(_)) => PaceState::Under,
            (_, None) => PaceState::Unknown,
        };
        let limit_day = match state {
            // Part of the month unknown: the day it fell is too.
            PaceState::Over if !self.whole => None,
            PaceState::Over => {
                let mut run = 0.;
                self.bricks
                    .iter()
                    .find(|b| {
                        run += b.v.unwrap_or(0.);
                        run >= limit
                    })
                    .map(|b| day_label(&b.day))
            }
            PaceState::Heading => {
                let (spent, rate) = (self.spent.unwrap_or(0.), self.rate.unwrap_or(0.));
                let d = (f64::from(self.dom) + self.frac + (limit - spent) / rate).floor() as u32;
                Some(day_label(&self.date(d.clamp(self.dom, self.days))))
            }
            PaceState::Under | PaceState::Unknown => None,
        };
        Some(Pace {
            limit,
            even: limit * ((f64::from(self.dom) - 1. + self.frac) / f64::from(self.days)),
            // Past it, none; else what is left, if all of what is spent is
            // known.
            allowance: match self.spent {
                Some(s) if s >= limit => Some(0.),
                Some(s) if self.whole => Some((limit - s) / self.left()),
                _ => None,
            },
            limit_day,
            state,
        })
    }
}

/// New York's midnight on the 1st of the month `now_ms` is in.
pub fn month_from(now_ms: i64) -> i64 {
    let t = now_ms.div_euclid(1000);
    let (y, m, _) = civil((t + ny_offset(t)).div_euclid(86_400));
    ny_midnight(days_from_civil(y, m, 1))
}

/// New York's midnight starting day `day` (days since 1970-01-01), in ms.
fn ny_midnight(day: i64) -> i64 {
    let base = day * 86_400;
    // New York is four or five hours behind: its offset five hours on
    // (before any change of clocks, at 2 am).
    (base - ny_offset(base + 5 * 3600)) * 1000
}

/// The month's spend by host, every host whatever the filter (Budget's
/// question).
pub fn month_query(from: i64) -> (&'static str, crate::telemetry::Params) {
    ("telemetry.spend", vec![("bucket", "day".into()), ("group", "host".into()), ("from", from.into())])
}

/// Spend's allowance rule (port spec §2 `spend`): the allowance a day,
/// drawn for every host over a range of 45 days or less.
pub fn spend_rule(all_hosts: bool, range: Range, allowance: Option<f64>) -> Option<f64> {
    let short = matches!(range, Range::D7 | Range::D30);
    allowance.filter(|a| all_hosts && short && *a > 0.)
}

/// Whole dollars: `$225`, `$7,225`.
pub fn dollars(v: f64) -> String {
    let sign = if v.round() < 0. { "-" } else { "" };
    format!("{sign}${}", thousands(v.abs().round() as u64))
}

/// Why a limit was refused.
pub const LIMIT_REFUSED: &str = "A limit is dollars a month: 7000, $7,500 or 7.5k.";

/// A limit typed in dollars (`7000`, `$7,500`, `7.5k`); empty: none.
pub fn parse_limit(s: &str) -> Result<Option<u32>, &'static str> {
    let t = s.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let t = t.strip_prefix('$').unwrap_or(t).trim();
    let (t, k) = match t.strip_suffix(['k', 'K']) {
        Some(r) => (r, 1000.),
        None => (t, 1.),
    };
    // Whole dollars, in groups of three between commas or ungrouped; then
    // a point and digits, if any. Checked before a comma is dropped.
    let (whole, cents) = match t.split_once('.') {
        Some((w, c)) => (w, Some(c)),
        None => (t, None),
    };
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let groups: Vec<&str> = whole.split(',').collect();
    let grouped =
        digits(groups[0]) && (groups.len() == 1 || (groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3 && digits(g))));
    if !grouped || cents.is_some_and(|c| !digits(c)) {
        return Err(LIMIT_REFUSED);
    }
    let figure = format!("{}.{}", groups.concat(), cents.unwrap_or("0"));
    let v = (figure.parse::<f64>().map_err(|_| LIMIT_REFUSED)? * k).round();
    if !(1. ..=f64::from(u32::MAX)).contains(&v) {
        return Err(LIMIT_REFUSED);
    }
    Ok(Some(v as u32))
}

/// A figure of Spend's aside: what it is, its value, what it is against,
/// and its last 14 days.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowFigure {
    pub label: &'static str,
    /// Its value, and the number (none: not known).
    pub value: String,
    pub n: Option<f64>,
    pub note: String,
    pub strip: Vec<Option<f64>>,
}

/// The hit-rate plot's deepest floor (%): days under it are drawn at it,
/// and counted.
pub const HIT_FLOOR: f64 = 50.;

/// Tokens on an axis.
fn token_axis(v: f64) -> String {
    tokens(v as u64)
}

/// What each section cannot show (spec section 5), from what v1 says:
/// the grain, and which series are empty.
fn notes(host: Option<&str>, raw: &Raw, request_day: Option<&str>) -> Notes {
    let who = host.unwrap_or("these hosts");
    let grain = match request_day {
        Some(d) if raw.spend_model.grain.len() > 1 => {
            format!("Before {} ({who}), spend is session totals on the day each session began, all counted as main.", day_label(d))
        }
        None if !raw.spend_model.series.is_empty() => format!("{who}: session totals only, no request-level data."),
        _ => String::new(),
    };
    let no_ttft = raw.latency.daily.iter().all(|d| d.ttft_p50.is_none());
    let unknown = host == Some("unknown");
    Notes {
        spend: grain,
        tokens: "Output tokens per day need the store's daily totals (not in API v1): prompt tokens only.".into(),
        models: "Requests, tokens, hit rate and latency per model need the store's totals endpoint (not in API v1): spend only.".into(),
        cache: if unknown || raw.cache.daily.is_empty() {
            format!("{who}: no request-level cache data.")
        } else if raw.cache.keepwarm.pings.is_none() {
            format!("{who}: no keep-warm or miss-reason data.")
        } else {
            "Hit rate from cache.daily: Σ read / Σ (read + write + fresh input), over the days that report all three.".into()
        },
        latency: if raw.latency.daily.is_empty() {
            format!("{who}: no request-level latency.")
        } else if no_ttft {
            format!("{who}: no time-to-first-token samples; totals only.")
        } else {
            "TTFT is sampled: older api-log rows carry no first-event time, so its days have fewer samples than requests.".into()
        },
        activity: "Requests and sessions per day need the store's daily totals (not in API v1): the hour grid only.".into(),
        agents:
            "Runs count worker archives as stored: avante's copies of bella's archives count twice (329 runs when measured on 2026-11-14)."
                .into(),
        sessions:
            "MAIN CONVERSATION is session_cost alone; a session's workers are not in it. Sessions belong to the host that began them."
                .into(),
    }
}

/// The scroll offset (GPUI's: 0 at the top, down the page below 0) that
/// brings `top..bottom` (px from the content's top) into a view `view` px
/// tall, moving as little as it can, within `max` of scroll; `None` when
/// it is in view already (or no scroll would show more of it).
pub fn reveal(top: f32, bottom: f32, y: f32, view: f32, max: f32) -> Option<f32> {
    let to = if top + y < 0. {
        -top
    } else if bottom + y > view {
        view - bottom
    } else {
        return None;
    };
    let to = to.clamp(-max.max(0.), 0.);
    (to != y).then_some(to)
}

/// A tracked title as words, for assistive technology (`S P E N D   O V E R`
/// → `Spend over`).
pub fn untracked(s: &str) -> String {
    let words: Vec<String> = s.split("   ").map(|w| w.split(' ').collect::<String>().to_lowercase()).collect();
    let mut out = words.join(" ");
    if let Some(c) = out.get(..1).map(str::to_uppercase) {
        out.replace_range(..1, &c);
    }
    out
}

/// A short host chip label, tracked caps (`A V A N T E`).
pub fn tracked(s: &str) -> String {
    let up = s.to_uppercase();
    let mut out = String::with_capacity(up.len() * 2);
    for (i, c) in up.chars().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Month-start ticks (week starts under 45 days): `(index, label)`.
pub fn x_ticks(days: &[String]) -> Vec<(usize, String)> {
    let weekly = days.len() < 45;
    let mut out = Vec::new();
    for (i, d) in days.iter().enumerate() {
        let start = if weekly {
            let mut it = d.split('-').filter_map(|x| x.parse::<i64>().ok());
            match (it.next(), it.next(), it.next()) {
                (Some(y), Some(m), Some(dd)) => (days_from_civil(y, m as u32, dd as u32) + 3).rem_euclid(7) == 0,
                _ => false,
            }
        } else {
            d.ends_with("-01")
        };
        if start && i > 0 {
            out.push((i, if weekly { day_label(d) } else { day_label(d).split(' ').next().unwrap_or("").to_string() }));
        }
    }
    out
}

/// At most four y ticks from 0 to `max`, on round steps: `(value, label)`.
pub fn y_ticks(max: f64, label: impl Fn(f64) -> String) -> Vec<(f64, String)> {
    if max <= 0. {
        return Vec::new();
    }
    let raw = max / 3.;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1., 2., 2.5, 5., 10.].iter().map(|m| m * mag).find(|s| max / s <= 4.).unwrap_or(10. * mag);
    (1..=4).map(|i| i as f64 * step).filter(|v| *v <= max * 1.0001).map(|v| (v, label(v))).collect()
}

/// Log ticks (1, 10, 100 … of `unit`) inside `lo..hi` (natural logs).
pub fn log_ticks(lo: f64, hi: f64, label: impl Fn(f64) -> String) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    let mut v = 10f64.powf((lo / std::f64::consts::LN_10).floor());
    while v.ln() <= hi && out.len() < 6 {
        if v.ln() >= lo {
            out.push((v, label(v)));
        }
        v *= 10.;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A live session's tape (port spec §2 `tape`): `telemetry.session`'s
    /// last [`TAPE_ROWS`] requests, each its context, whether it was cold
    /// (under 90 % hit), cut off at the output limit, a worker's or a
    /// compaction; the host the store has it on (`unknown` is none), and
    /// its workers' spend, where the store has it. Asked by the journal's
    /// id; the dash takes it in its path.
    #[test]
    fn a_tape_is_a_sessions_last_requests() {
        let rows: Vec<serde_json::Value> = (0..100)
            .map(|i| {
                json!({"ts": i, "context_tokens": 1000 + i, "hit_pct": if i == 97 { 62.5 } else { 99.0 },
                    "stop": if i == 98 { "max_tokens" } else { "tool_use" }, "worker": i == 99, "compaction": i == 96})
            })
            .collect();
        let f: SessionFile = serde_json::from_value(json!({"session": {"id": "j1", "host": "bella"}, "timeline": rows,
            "workers": [{"handle": "sa_1", "agent": "spike", "spend": 2.5}, {"handle": "sa_2", "agent": "shady", "spend": null}]}))
        .unwrap();
        let t = Tape::of(&f);
        assert_eq!(t.marks.len(), TAPE_ROWS, "the last 80");
        assert_eq!(t.marks[0], Mark { context: 1020, ..Mark::default() }, "from the 21st on");
        assert_eq!(
            t.marks[TAPE_ROWS - 4..],
            [
                Mark { context: 1096, compaction: true, ..Mark::default() },
                Mark { context: 1097, cold: true, ..Mark::default() },
                Mark { context: 1098, cut: true, ..Mark::default() },
                Mark { context: 1099, worker: true, ..Mark::default() },
            ]
        );
        assert_eq!((t.host.as_deref(), t.top()), (Some("bella"), 1099));
        assert_eq!((t.spent("sa_1"), t.spent("sa_2"), t.spent("sa_9")), (Some(2.5), None, None), "a dash until the store has it");
        // A figure the store did not have is none; a 90 % hit is not cold.
        let f: SessionFile = serde_json::from_value(json!({"session": {"id": "j2", "host": "unknown"},
            "timeline": [{"context_tokens": null, "hit_pct": null, "stop": null}, {"context_tokens": 5, "hit_pct": 90.0}]}))
        .unwrap();
        let t = Tape::of(&f);
        assert_eq!((t.marks, t.host), (vec![Mark::default(), Mark { context: 5, ..Mark::default() }], None));
        let (m, p) = tape_query("20261113-041207-a1f0");
        assert_eq!((m, crate::telemetry::dash_path(m, &p)), ("telemetry.session", "/api/telemetry/session/20261113-041207-a1f0".into()));
        let (m, p) = tape_query("a b/c");
        assert_eq!(crate::telemetry::dash_path(m, &p), "/api/telemetry/session/a%20b%2Fc", "its id one path segment");
    }

    /// Live now's line for another host: the sessions and workers the
    /// store counts live on it, else its last request as the source line
    /// says it (live within 15 minutes, else when); nothing heard, no data.
    #[test]
    fn a_hosts_line_is_its_counts_or_its_last_request() {
        let now = 1_794_654_869_189;
        let h =
            |last: Option<i64>, s: Option<u64>, w: Option<u64>| HostNow { host: "bella".into(), last, live_sessions: s, live_workers: w };
        assert_eq!(h(Some(now - 60_000), Some(3), Some(5)).line(now), ("3 sessions · 5 workers".into(), true));
        assert_eq!(h(Some(now - 60_000), Some(1), None).line(now), ("1 session · — workers".into(), true));
        assert_eq!(h(Some(now - 14 * 60_000), None, None).line(now), ("live".into(), true), "within 15 minutes");
        let t = now - 15 * 60_000;
        assert_eq!(h(Some(t), None, None).line(now), (format!("to {}", stamp(t)), false), "15 minutes: not live");
        assert_eq!(h(None, None, None).line(now), ("no data".into(), false));
        assert_eq!(h(None, Some(0), Some(0)).line(now), ("0 sessions · 0 workers".into(), false), "counted, nothing heard: not live");
    }

    fn fixture(host: &str) -> Raw {
        let path = format!("{}/fixtures/usage/{host}.json", env!("CARGO_MANIFEST_DIR"));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        Raw::from_fixture(&v).unwrap_or_else(|e| panic!("{host}: {e}"))
    }

    /// `usage-design/spec.md` section 9, all time.
    #[test]
    fn the_fixtures_give_the_specs_numbers() {
        let now = 1_794_654_869_189;
        let cells = |h: &str| {
            let b = Board::build(&fixture(h), (h != "all").then_some(h), Range::All, now);
            b.cells.clone()
        };
        //            spend          requests    sessions  tokens    cache
        let want = [
            ("all", ["$4,689", "162,810", "1,055", "22.6B", "86.1 %"]),
            ("avante", ["$871.51", "34,083", "3", "9.28B", "87.9 %"]),
            ("bella", ["$1,988", "64,162", "430", "6.22B", "85.2 %"]),
            ("jade", ["$1,307", "64,565", "236", "6.96B", "85.7 %"]),
            ("unknown", ["$522.89", NONE, "386", "132M", NONE]),
        ];
        for (h, w) in want {
            assert_eq!(&cells(h)[..5], &w[..], "{h}");
        }
        // Saved by cache, net (Tokens' aside).
        let b = Board::build(&fixture("all"), None, Range::All, now);
        assert_eq!(money_or(b.saved.1), "$4,067");
        assert_eq!(money_or(Board::build(&fixture("bella"), Some("bella"), Range::All, now).saved.1), "$1,890");
        // Workers' share: the role series.
        assert_eq!(
            b.spend[2].series.iter().map(|l| (l.key.as_str(), money(l.total))).collect::<Vec<_>>(),
            [("main", "$4,200".to_string()), ("worker", "$488.32".to_string())]
        );
        // The host series add up to `all`.
        let host_total: f64 = b.spend[0].series.iter().map(|l| l.total).sum();
        assert!((host_total - 4_688.67).abs() < 0.05, "{host_total}");
        assert_eq!(b.hosts, vec!["avante", "bella", "jade"], "unknown is never a chip");
        // The largest day.
        let s = &b.spend[0];
        let (day, v) = (0..s.days.len())
            .map(|i| (i, s.series.iter().map(|l| l.values[i].unwrap_or(0.)).sum::<f64>()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, v)| (s.days[i].clone(), v))
            .unwrap();
        assert_eq!((day.as_str(), money(v)), ("2026-11-11", "$225.02".to_string()));
        assert!((v - 225.02).abs() < 0.01);
        assert!(b.ttft.days.iter().any(|d| d == "2026-11-11"));
        assert_eq!(fixture("all").latency.daily.iter().find(|d| d.day == "2026-11-11").map(|d| d.n), Some(Some(633)));
        // Request-level from 2026-06-12, as the dotted rule, on each stack's own axis.
        for i in 0..3 {
            assert_eq!(b.request_ix[i].map(|ix| b.spend[i].days[ix].as_str()), Some("2026-06-12"), "stack {i}");
        }
        // Formatted once per load: the readout totals and the axes.
        assert_eq!(b.spend[0].series.iter().map(|l| l.total).sum::<f64>().round(), 4_689.);
        assert!(b.spend[0].series.iter().all(|l| l.label == money(l.total)));
        assert!(!b.spend_axes[0].y.is_empty() && b.hit_axes.y.len() == 3);
        // Model view: five and `other`.
        assert_eq!(b.spend[1].series.len(), 6);
        assert_eq!(b.spend[1].series[5].key, "other");
        assert_eq!(b.spend[1].series[0].key, "claude-opus-4-6");
    }

    /// M5: a host chip's HOST chart starts at that host's first day, and
    /// the dotted rule sits on that host's first request-level day there.
    #[test]
    fn a_host_chips_charts_share_its_own_days() {
        let raw = fixture("bella");
        let b = Board::build(&raw, Some("bella"), Range::All, 1_794_654_869_189);
        assert_eq!(b.spend[0].series.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["bella"]);
        assert_eq!(b.spend[0].days.first(), b.spend[1].days.first(), "the HOST axis is bella's, not every host's");
        let day = raw.spend_model.request_day().unwrap();
        for i in 0..3 {
            let ix = b.request_ix[i].unwrap_or_else(|| panic!("stack {i}"));
            assert!(b.spend[i].days[ix].as_str() >= day && b.spend[i].days[ix - 1].as_str() < day, "stack {i}");
        }
        // L10: days under the floor are counted.
        assert_eq!(b.hit_below, raw.cache.daily.iter().filter(|d| d.hit_pct.is_some_and(|v| v < HIT_FLOOR)).count());
    }

    #[test]
    fn nulls_are_dashes_not_zeroes() {
        let jade = Board::build(&fixture("jade"), Some("jade"), Range::All, 1_794_654_869_189);
        // jade has no live numbers: its last hour is unknown.
        assert_eq!(jade.cells[5], NONE);
        assert_eq!(jade.now.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), [NONE; 6], "nothing now");
        // A percentile with no data is a gap, not a zero.
        assert!(jade.ttft.series[0].values.iter().any(Option::is_none));
        assert!(jade.ttft.series[0].values.iter().flatten().all(|v| *v > 0.));
        let unknown = Board::build(&fixture("unknown"), Some("unknown"), Range::All, 1_794_654_869_189);
        assert!(unknown.ttft.series.iter().all(|l| l.values.iter().all(Option::is_none)), "no latency: every day a gap");
        assert!(unknown.notes.latency.contains("no request-level latency"));
    }

    /// An explicit null spend point is a gap, not a zero: its day reads a
    /// dash, and a series with nothing known reads a dash for its total
    /// (folded too); the known days still add up.
    #[test]
    fn a_null_spend_point_is_unknown() {
        let mut raw = fixture("all");
        for s in raw.spend_host.series.iter_mut() {
            match s.key.as_str() {
                "avante" => s.points.last_mut().unwrap().1 = None,
                "jade" => s.points.iter_mut().for_each(|p| p.1 = None),
                _ => {}
            }
        }
        let b = Board::build(&raw, None, Range::All, 1_794_654_869_189);
        let line = |k: &str| b.spend[0].series.iter().find(|l| l.key == k).unwrap().clone();
        let (avante, jade) = (line("avante"), line("jade"));
        assert_eq!(avante.values.last(), Some(&None), "avante's null day: a gap");
        assert!(avante.values.iter().rev().skip(1).any(|v| v.is_some_and(|v| v > 0.)), "the rest known");
        assert!(jade.values.iter().all(Option::is_none), "jade: nothing known");
        assert_eq!(jade.label, NONE, "a total of nothing known: a dash");
        assert_eq!(avante.label, money(avante.values.iter().flatten().sum()), "what is known adds up");
        let folded = |k: &str| b.folded.spend.iter().find(|p| p.key == k).map(|p| p.value.clone());
        assert_eq!(folded("jade").as_deref(), Some(NONE), "folded: a dash");
        assert_eq!(folded("avante"), Some(avante.label.clone()));
    }

    /// A null daily cache count is a gap in its lane, not a zero; the hit
    /// rate counts only the days whose read, write and fresh input are all
    /// known; a write split no day reported is unknown, not 0.
    #[test]
    fn a_null_cache_count_is_unknown() {
        let mut raw = fixture("all");
        let last = raw.cache.daily.last_mut().unwrap();
        last.read = None;
        let b = Board::build(&raw, None, Range::All, 1_794_654_869_189);
        assert_eq!(b.prompt.series[0].key, "cache read");
        assert_eq!(b.prompt.series[0].values.last(), Some(&None), "the null read: a gap");
        let known: Vec<&CacheDay> =
            raw.cache.daily.iter().filter(|d| d.read.is_some() && d.write.is_some() && d.fresh_input.is_some()).collect();
        let (r, d): (u64, u64) =
            known.iter().fold((0, 0), |(r, d), x| (r + x.read.unwrap(), d + x.read.unwrap() + x.write.unwrap() + x.fresh_input.unwrap()));
        assert_eq!(b.cells[4], pct(100. * r as f64 / d as f64), "the hit rate leaves the unknown day out");
        assert_eq!(b.prompt.series[0].label, token_axis(known.iter().map(|x| x.read.unwrap() as f64).sum()));
        // No day split its writes: unknown; some did: what they said.
        for d in raw.cache.daily.iter_mut() {
            d.write_5m = None;
        }
        let b = Board::build(&raw, None, Range::All, 1_794_654_869_189);
        assert_eq!(b.writes.0, None, "5 min writes: none reported");
        assert_eq!(b.writes.1, Some(raw.cache.daily.iter().filter_map(|d| d.write_1h).sum()));
        // A lane nobody reported: a dash for its total.
        for d in raw.cache.daily.iter_mut() {
            d.fresh_input = None;
        }
        let b = Board::build(&raw, None, Range::All, 1_794_654_869_189);
        assert_eq!(b.prompt.series[2].label, NONE);
        assert_eq!(b.folded.tokens.iter().find(|p| p.key == "fresh input").map(|p| p.value.as_str()), Some(NONE));
    }

    /// One day axis (port spec §1): every day chart is on the same days, so
    /// a day is one vertical line down the page; a day one source has not
    /// got is a gap there.
    #[test]
    fn the_charts_share_one_day_axis() {
        for h in ["all", "bella", "jade"] {
            let raw = fixture(h);
            let b = Board::build(&raw, (h != "all").then_some(h), Range::All, 1_794_654_869_189);
            let axis = b.spend[0].days.clone();
            for (what, s) in [
                ("model", &b.spend[1]),
                ("role", &b.spend[2]),
                ("prompt", &b.prompt),
                ("hit", &b.hit),
                ("ttft", &b.ttft),
                ("total", &b.total),
            ] {
                assert_eq!(s.days, axis, "{h}: {what} on the one axis");
            }
            // A cache day sits at its own date, wherever the axis begins.
            let d = raw.cache.daily.last().unwrap();
            let i = axis.iter().position(|x| *x == d.day).unwrap();
            assert_eq!(b.hit.series[0].values[i], d.hit_pct, "{h}: the last cache day in its place");
            if let Some(first) = raw.cache.daily.first().map(|d| d.day.as_str()).filter(|f| *f > axis[0].as_str()) {
                assert_eq!(b.prompt.series[0].values[0], None, "{h}: before the cache's first day ({first}), a gap");
            }
            // The releases and the legacy days on the axis too.
            for (ix, tag) in &b.releases {
                let r = raw.cache.releases.iter().find(|r| &r.tag == tag).unwrap();
                assert!(axis[*ix].as_str() >= ny_day(r.ts).as_str(), "{h}: release {tag}");
            }
        }
    }

    /// A folded band on a day (port spec §2 `fold_line`): Spend, Tokens,
    /// Cache and Latency say that day's figures; the others keep the range.
    #[test]
    fn a_folded_band_follows_the_day() {
        let b = Board::build(&fixture("all"), None, Range::All, 1_794_654_869_189);
        let day = "2026-11-11";
        let i = b.spend[0].days.iter().position(|d| d == day).unwrap();
        let spend = b.folded_on(Band::Spend, day).expect("Spend follows the day");
        for l in &b.spend[0].series {
            assert!(spend.contains(&pair(Some(l.color), l.key.clone(), money_or(l.values[i]))), "{}", l.key);
        }
        assert_eq!(spend.last(), Some(&pair(None, "total", "$225.02")), "the day's total");
        let tokens = b.folded_on(Band::Tokens, day).unwrap();
        assert_eq!(tokens[0], pair(Some(0), "cache read", tokens_or_dash(b.prompt.series[0].values[i])));
        let cache = b.folded_on(Band::Cache, day).unwrap();
        assert_eq!(cache[0], pair(Some(0), "hit rate", b.hit.series[0].values[i].map(pct).unwrap()));
        let lat = b.folded_on(Band::Latency, day).unwrap();
        assert_eq!(lat[0], pair(Some(0), "first token p50", secs_or(b.ttft.series[0].values[i])));
        assert_eq!(lat[2], pair(Some(1), "total p50", secs_or(b.total.series[0].values[i])));
        for band in [Band::When, Band::Who, Band::Sessions, Band::Data, Band::Accounts] {
            assert_eq!(b.folded_on(band, day), None, "{band:?} keeps the range");
        }
        // A day off the axis: each figure a dash.
        let off = b.folded_on(Band::Cache, "1999-01-01").unwrap();
        assert_eq!(off[0].value, NONE);
    }

    fn tokens_or_dash(v: Option<f64>) -> String {
        v.map(|v| tokens(v as u64)).unwrap_or_else(|| NONE.into())
    }

    /// The month to date (port spec §2 `budget`): New York's month, every
    /// host whatever the filter, a brick a day from the 1st to today split
    /// by host; the pace is the last seven full days a day, carried to the
    /// month's end; against a limit, the even pace, the allowance a day
    /// that still ends under it, and where it falls.
    #[test]
    fn the_month_to_date_against_a_limit() {
        let raw = fixture("all");
        let b = Board::build(&raw, Some("bella"), Range::D7, 1_794_654_869_189);
        let m = &b.month;
        assert_eq!((m.name, m.first.as_str(), m.days, m.dom), ("November", "2026-11-01", 30, 14));
        assert!((m.frac - (6. + 14. / 60. + 29.189 / 3600.) / 24.).abs() < 1e-6, "06:14 in New York: {}", m.frac);
        let day = |d: &str| raw.spend_host.series.iter().filter_map(|s| s.points.iter().find(|p| p.0 == d)?.1).sum::<f64>();
        let days: Vec<String> = (1..=14).map(|i| format!("2026-11-{i:02}")).collect();
        assert_eq!(m.bricks.iter().map(|x| x.day.clone()).collect::<Vec<_>>(), days, "a brick a day, the 1st to today, all hosts");
        for x in &m.bricks {
            assert!(
                (x.v.unwrap() - day(&x.day)).abs() < 1e-9 && (x.parts.iter().map(|p| p.1).sum::<f64>() - x.v.unwrap()).abs() < 1e-9,
                "{}",
                x.day
            );
            assert!(x.parts.iter().all(|p| p.1 > 0.), "a part a host that spent");
        }
        let spent: f64 = days.iter().map(|d| day(d)).sum();
        assert!((m.spent.unwrap() - spent).abs() < 1e-6 && m.whole);
        let rate = days[6..13].iter().map(|d| day(d)).sum::<f64>() / 7.;
        assert!(m.sample == 7 && (m.rate.unwrap() - rate).abs() < 1e-6, "the 7th to the 13th: the last seven full days");
        let left = 30. - 14. + (1. - m.frac);
        assert!((m.left() - left).abs() < 1e-9);
        assert!((m.projected.unwrap() - (spent + rate * left)).abs() < 1e-6);
        assert_eq!(m.pace(None), None, "no limit, no pace");
        // Above the projection: under pace.
        let lim = (m.projected.unwrap() * 1.2).round();
        let p = m.pace(Some(lim)).unwrap();
        assert_eq!(p.state, PaceState::Under);
        assert!((p.even - lim * (13. + m.frac) / 30.).abs() < 1e-6);
        assert!((p.allowance.unwrap() - (lim - spent) / left).abs() < 1e-6);
        assert_eq!(p.limit_day, None);
        // Between: heading over, and the day it falls on.
        let lim = ((spent + m.projected.unwrap()) / 2.).round();
        let p = m.pace(Some(lim)).unwrap();
        assert_eq!(p.state, PaceState::Heading);
        let falls = (14. + m.frac + (lim - spent) / rate).floor() as u32;
        assert_eq!(p.limit_day.as_deref(), Some(day_label(&format!("2026-11-{falls:02}")).as_str()));
        // Under what is spent: over, on the day the bricks passed it; no allowance.
        let lim = (spent / 2.).round();
        let p = m.pace(Some(lim)).unwrap();
        assert_eq!((p.state, p.allowance), (PaceState::Over, Some(0.)));
        let mut run = 0.;
        let passed = m.bricks.iter().find(|x| {
            run += x.v.unwrap();
            run >= lim
        });
        assert_eq!(p.limit_day, passed.map(|x| day_label(&x.day)));
        // Asked of the store: the month, every host, from New York's midnight on the 1st.
        assert_eq!(month_from(1_794_654_869_189), 1_793_505_600_000, "Nov 1 00:00 EDT");
        assert_eq!(month_from(1_798_800_000_000), 1_798_779_600_000, "Jan 1 00:00 EST");
        let (method, params) = month_query(1_793_505_600_000);
        assert_eq!(method, "telemetry.spend");
        assert_eq!(params, vec![("bucket", "day".into()), ("group", "host".into()), ("from", 1_793_505_600_000i64.into())]);
    }

    /// Whole dollars, thousands grouped, the sign kept.
    #[test]
    fn whole_dollars() {
        assert_eq!(dollars(225.4), "$225");
        assert_eq!(dollars(7224.6), "$7,225");
        assert_eq!(dollars(-1500.), "-$1,500");
        assert_eq!(dollars(0.), "$0");
    }

    /// A limit typed in dollars: `7000`, `$7,500`, `7.5k`; empty unsets
    /// it; anything else (nothing over 0, not a number) is refused.
    #[test]
    fn a_limit_reads_as_dollars() {
        assert_eq!(parse_limit("7000"), Ok(Some(7000)));
        assert_eq!(parse_limit(" $7,500 "), Ok(Some(7500)));
        assert_eq!(parse_limit("7.5k"), Ok(Some(7500)));
        assert_eq!(parse_limit("12K"), Ok(Some(12000)));
        assert_eq!(parse_limit(""), Ok(None));
        for bad in ["0", "-5", "lots", "7.5.1", "$", "1e9"] {
            assert!(parse_limit(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn formats() {
        assert_eq!((money(4_688.670_2), money(522.89), money(0.)), ("$4,689".into(), "$522.89".into(), "$0.00".into()));
        assert_eq!(
            (tokens(22_592_939_097), tokens(9_284_193_961), tokens(131_971_011), tokens(812)),
            ("22.6B".into(), "9.28B".into(), "132M".into(), "812".into())
        );
        assert_eq!(
            (secs(1150.), secs(4100.), secs(32_800.), secs(860.)),
            ("1.15 s".into(), "4.10 s".into(), "32.8 s".into(), "860 ms".into())
        );
        assert_eq!(thousands(162_810), "162,810");
        assert_eq!(day_label("2026-11-11"), "Nov 11");
        // 2026-11-14 11:14:29 UTC is 06:14 in New York (EST); 2026-07-01 12:00 UTC is 08:00 EDT.
        assert_eq!(stamp(1_794_654_869_189), "Nov 14 06:14");
        assert_eq!(stamp(1_782_907_200_000), "Jul 1 08:00");
        assert_eq!(ny_day(1_794_654_869_189), "2026-11-14");
        assert_eq!(age(0, 125_000), "2 min");
        assert_eq!(Range::parse("30d"), Some(Range::D30));
        assert_eq!(Range::D7.from(8 * 86_400_000), Some(86_400_000));
        assert_eq!(tracked("avante"), "A V A N T E");
    }

    #[test]
    fn paths_carry_host_and_from_except_the_chip_series() {
        let p = paths(Some("bella"), Some(5));
        assert!(p.iter().any(|(k, u)| *k == "summary" && u == "/api/telemetry/summary?host=bella&from=5"));
        assert!(p.iter().any(|(k, u)| *k == "spend_host" && u == "/api/telemetry/spend?bucket=day&group=host&from=5"));
        assert!(p.iter().any(|(k, u)| *k == "sessions" && u == "/api/telemetry/sessions?sort=cost&limit=25&host=bella&from=5"));
        assert_eq!(paths(None, None)[0].1, "/api/telemetry/summary");
        assert_eq!(source_path("jade", None), "/api/telemetry/summary?host=jade");
        // A host name is a query value, encoded.
        assert_eq!(source_path("a b&c=d", Some(1)), "/api/telemetry/summary?host=a%20b%26c%3Dd&from=1");
        assert!(paths(Some("x/y"), None).iter().any(|(_, u)| u == "/api/telemetry/summary?host=x%2Fy"));
    }

    /// The dash is asked what it was asked before the socket: every path,
    /// byte for byte (`9ffcb83`'s `paths`), from the socket's questions.
    #[test]
    fn the_dash_is_asked_the_same_paths_as_before() {
        let t = "/api/telemetry";
        let want = |q: &str, f: &str| {
            [
                ("summary", format!("{t}/summary{q}")),
                ("spend_host", format!("{t}/spend?bucket=day&group=host{f}")),
                ("spend_model", format!("{t}/spend?bucket=day&group=model{}", q.replacen('?', "&", 1))),
                ("spend_role", format!("{t}/spend?bucket=day&group=role{}", q.replacen('?', "&", 1))),
                ("agents", format!("{t}/agents{q}")),
                ("cache", format!("{t}/cache{q}")),
                ("latency", format!("{t}/latency{q}")),
                ("sessions", format!("{t}/sessions?sort=cost&limit=25{}", q.replacen('?', "&", 1))),
                ("heatmap", format!("{t}/heatmap{q}")),
                ("health", format!("{t}/health{q}")),
            ]
            .to_vec()
        };
        assert_eq!(paths(Some("bella"), Some(1_790_000_000_000)), want("?host=bella&from=1790000000000", "&from=1790000000000"));
        assert_eq!(paths(None, None), want("", ""));
        assert_eq!(paths(None, Some(7)), want("?from=7", "&from=7"));
        // The socket's params are typed: `from` and `limit` integers.
        let q = queries(Some("bella"), Some(7));
        let sessions = &q.iter().find(|(k, ..)| *k == "sessions").unwrap().2;
        assert_eq!(
            serde_json::Value::Object(sessions.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()),
            serde_json::json!({"sort": "cost", "limit": 25, "host": "bella", "from": 7})
        );
        assert_eq!(source_query("jade", Some(7)), ("telemetry.summary", vec![("host", "jade".into()), ("from", 7.into())]));
    }

    /// Port spec §1 and §3: at 900 px and over only Data arrives folded;
    /// under it Accounts and every history band but Spend. Budget and Live
    /// never fold.
    #[test]
    fn folds_default_by_width() {
        let f = Folds::default();
        let shut = |narrow: bool| Band::ALL.into_iter().filter(|b| f.shut(*b, narrow)).map(Band::key).collect::<Vec<_>>();
        assert_eq!(shut(false), ["data"]);
        assert_eq!(shut(true), ["accounts", "tokens", "cache", "latency", "when", "hosts", "who", "sessions", "data"]);
        for b in [Band::Budget, Band::Live] {
            assert!(!b.folds() && !f.with(b, true).shut(b, true) && !f.all(true).shut(b, false), "{b:?} never folds");
        }
    }

    /// Haseeb: Live now heads the page, then Budget and Accounts. Only the
    /// order drawn moved: each variant keeps its place, so its fold's bit
    /// is the one it had, and a fold set saved before the change (the
    /// file's keys, or the bits a window held) folds the same bands after.
    #[test]
    fn live_draws_first_and_a_saved_fold_keeps_its_bands() {
        use crate::usage_view::DRAWN;
        assert_eq!(DRAWN[..3], [Band::Live, Band::Budget, Band::Accounts], "the page's order");
        assert_eq!(Band::ALL[..3], [Band::Live, Band::Budget, Band::Accounts]);
        let mut all = Band::ALL.to_vec();
        all.sort_by_key(|b| b.bit());
        assert_eq!(all.len(), 12, "every band once");
        // Every bit as it was before Live moved.
        let was = [
            (Band::Budget, 0),
            (Band::Accounts, 1),
            (Band::Live, 2),
            (Band::Spend, 3),
            (Band::Tokens, 4),
            (Band::Cache, 5),
            (Band::Latency, 6),
            (Band::When, 7),
            (Band::Hosts, 8),
            (Band::Who, 9),
            (Band::Sessions, 10),
            (Band::Data, 11),
        ];
        for (b, n) in was {
            assert_eq!(b.bit(), 1 << n, "{b:?} keeps its bit");
        }
        // Saved before: Accounts and Who folded, Spend and Data opened.
        let file = serde_json::json!({"accounts": true, "spend": false, "who": true, "data": false});
        let f = Folds::from_json(Some(&file));
        let held = Folds { set: 1 << 1 | 1 << 3 | 1 << 9 | 1 << 11, shut: 1 << 1 | 1 << 9 };
        assert_eq!(f, held, "read back as the bits a window held before");
        let shut = |f: Folds, narrow: bool| Band::ALL.into_iter().filter(|b| f.shut(*b, narrow)).map(Band::key).collect::<Vec<_>>();
        assert_eq!(shut(f, false), ["accounts", "who"]);
        assert_eq!(shut(f, true), ["accounts", "tokens", "cache", "latency", "when", "hosts", "who", "sessions"]);
        assert_eq!(f.merged_into(None, u16::MAX), file, "and written back the same");
        assert_eq!(Folds::default().all(true).shut, Band::folding(), "FOLD ALL: the same bands");
        assert_eq!(Band::folding(), 0b1111_1111_1010, "Budget and Live (bits 0 and 2) never fold");
    }

    /// A choice made by hand wins at every width and is kept; the others
    /// still follow the width.
    #[test]
    fn a_hand_choice_wins_and_is_kept() {
        let f = Folds::default().toggled(Band::Spend, true);
        assert!(f.shut(Band::Spend, true) && f.shut(Band::Spend, false), "Spend folded by hand: folded at both widths");
        let f = f.toggled(Band::Data, false);
        assert!(!f.shut(Band::Data, false) && !f.shut(Band::Data, true), "Data opened by hand: open at both");
        assert!(f.shut(Band::Tokens, true) && !f.shut(Band::Tokens, false), "Tokens, never touched: the width's default");
        let f = f.toggled(Band::Spend, false);
        assert!(!f.shut(Band::Spend, true), "opened again by hand");
        assert_eq!((f.set.count_ones(), f.shut), (2, 0));
    }

    /// FOLD ALL folds every band that folds; OPEN ALL opens them; each
    /// becomes a choice by hand.
    #[test]
    fn fold_all_and_open_all() {
        let drawn = [Band::Budget, Band::Accounts, Band::Spend, Band::Data];
        for narrow in [false, true] {
            let f = Folds::default().all(true);
            assert!(f.all_shut(&drawn, narrow) && f.all_shut(&Band::ALL, narrow));
            let f = f.all(false);
            assert!(Band::ALL.into_iter().all(|b| !f.shut(b, narrow)), "all open at {narrow}");
            assert!(!f.all_shut(&drawn, narrow));
        }
        assert!(!Folds::default().all_shut(&drawn, true), "Spend arrives open under 900");
        assert!(Folds::default().with(Band::Spend, true).all_shut(&drawn, true), "the bands drawn decide");
    }

    /// Saved as the bands set by hand, `true` folded; read back the same; an
    /// unknown band, a band that never folds or a value not a bool skipped.
    #[test]
    fn folds_save_and_read_back() {
        let f = Folds::default().with(Band::Tokens, true).with(Band::Data, false);
        // As a save from nothing writes them.
        let json = |f: Folds| f.merged_into(None, u16::MAX);
        assert_eq!(json(f), serde_json::json!({"tokens": true, "data": false}));
        assert_eq!(Folds::from_json(Some(&json(f))), f);
        let odd = serde_json::json!({"tokens": true, "graphs": true, "budget": true, "data": "yes"});
        assert_eq!(Folds::from_json(Some(&odd)), Folds::default().with(Band::Tokens, true));
        assert_eq!(Folds::from_json(Some(&serde_json::json!([1]))), Folds::default());
        assert_eq!(Folds::from_json(None), Folds::default());
        assert_eq!(json(Folds::default()), serde_json::json!({}));
    }

    /// A folded band keeps its number: Spend its hosts and total, Tokens
    /// its lanes, Cache its hit rate, Latency its medians, When its
    /// busiest hour, Who its top model and agent, Sessions its costliest,
    /// Data its sources.
    #[test]
    fn a_folded_band_keeps_its_number() {
        let raw = fixture("all");
        let b = Board::build(&raw, None, Range::All, 1_794_654_869_189);
        let f = &b.folded;
        let kv = |v: &[Pair]| v.iter().map(|p| (p.key.clone(), p.value.clone())).collect::<Vec<_>>();
        let spend = kv(&f.spend);
        assert_eq!(spend.last().unwrap(), &("total".to_string(), "$4,689".to_string()));
        assert_eq!(spend.len(), b.spend[0].series.len() + 1, "a pair a host, then the total");
        assert!(f.spend.iter().zip(&b.spend[0].series).all(|(p, l)| p.square == Some(l.color) && p.value == money(l.total)));
        assert_eq!(kv(&f.tokens).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["cache read", "cache write", "fresh input", "output"]);
        assert_eq!(f.cache[0], pair(Some(0), "hit rate", b.cells[4].clone()));
        assert_eq!(f.latency.len(), 4);
        let mid = median(b.ttft.series[0].values.iter().copied()).unwrap();
        assert_eq!(f.latency[0].value, secs(mid));
        let (d, h) =
            (0..7).flat_map(|d| (0..24).map(move |h| (d, h))).max_by_key(|&(d, h)| (b.heat[d][h], std::cmp::Reverse((d, h)))).unwrap();
        assert!(f.when[0].value.ends_with(&format!("{h:02}:00")), "{:?} at {d} {h}", f.when);
        assert_eq!(f.when[1].value, format!("{} requests", thousands(b.heat_max)));
        assert_eq!(f.who[0].key, b.models[0].0);
        assert!(f.sessions[0].value == count_or(raw.sessions.total) && f.sessions[1].key == "costliest");
        assert_eq!(f.data[0], pair(None, "sources", thousands(b.ingest.len() as u64)));
        // Nothing in range (the store counted none): every history band
        // says so; Data still counts.
        let mut empty = raw.clone();
        empty.summary.all.requests = Some(0);
        for s in [&mut empty.spend_host, &mut empty.spend_model, &mut empty.spend_role] {
            s.series.clear();
        }
        let e = Board::build(&empty, None, Range::D7, 1_794_654_869_189).folded;
        for line in [&e.spend, &e.tokens, &e.cache, &e.latency, &e.when, &e.who, &e.sessions] {
            assert_eq!(line, &vec![pair(None, EMPTY, "")]);
        }
        assert_eq!(e.data, f.data);
    }

    /// An unknown request count is not none: with no spend read either,
    /// no band says "No requests", and Spend's total is a dash; a count
    /// of none with spend in range is not empty either.
    #[test]
    fn an_unknown_count_is_no_claim_of_none() {
        let mut raw = fixture("all");
        raw.summary.all.requests = None;
        for s in [&mut raw.spend_host, &mut raw.spend_model, &mut raw.spend_role] {
            s.series.clear();
        }
        let f = Board::build(&raw, None, Range::D7, 1_794_654_869_189).folded;
        for line in [&f.spend, &f.tokens, &f.cache, &f.latency, &f.when, &f.who, &f.sessions] {
            assert!(line.iter().all(|p| p.key != EMPTY), "{line:?}");
        }
        assert_eq!(f.spend, vec![pair(None, "total", NONE)], "no spend read: no total");
        let mut spent = fixture("all");
        spent.summary.all.requests = Some(0);
        let f = Board::build(&spent, None, Range::All, 1_794_654_869_189).folded;
        assert_eq!(f.spend.last().unwrap(), &pair(None, "total", "$4,689"), "spend in range: not empty");
    }

    /// A fold title's name for assistive technology: words, not letters.
    #[test]
    fn a_tracked_title_reads_as_words() {
        assert_eq!(untracked("S P E N D   O V E R   T I M E"), "Spend over time");
        assert_eq!(untracked("F O L D   A L L"), "Fold all");
        assert_eq!(untracked("D A T A"), "Data");
        assert_eq!(untracked(""), "");
    }

    /// Data's lag folded: a source's lag is known when both its size and
    /// its read point are; all known, the sum (or "none"); none known, a
    /// dash; some, the known part and how many are unknown.
    #[test]
    fn data_lag_is_only_what_is_known() {
        let src = |size: Option<u64>, offset: Option<u64>| Source { size, offset, ..Source::default() };
        let behind = |sources: &[Source]| data_line(&Raw::default(), sources).into_iter().find(|p| p.key == "behind").unwrap();
        assert_eq!(behind(&[src(None, None)]), pair(None, "behind", NONE), "null / null");
        assert_eq!(behind(&[src(Some(900), None)]), pair(None, "behind", NONE), "known size, unknown read point");
        assert_eq!(behind(&[src(None, Some(900))]), pair(None, "behind", NONE), "unknown size");
        assert_eq!(behind(&[]), pair(None, "behind", NONE), "no sources said");
        assert_eq!(behind(&[src(Some(900), Some(900)), src(Some(5), Some(9))]), pair(None, "behind", "none"), "all known, none behind");
        assert_eq!(behind(&[src(Some(900), Some(400)), src(Some(10), Some(10))]), pair(Some(WARN), "behind", "500 B"));
        assert_eq!(
            behind(&[src(Some(900), Some(400)), src(None, Some(10)), src(Some(1), None)]),
            pair(Some(WARN), "behind", "500 B known, 2 sources unknown"),
            "mixed: the known part, and how many are not"
        );
        assert_eq!(behind(&[src(Some(9), Some(9)), src(None, None)]), pair(None, "behind", "0 B known, 1 source unknown"));
    }

    /// The hit rate hangs from 100 % down to the worst day's miss rounded up
    /// to 2, 5, 10, 20 or 50 %; deeper days are drawn at that floor and
    /// counted.
    #[test]
    fn the_miss_plot_is_as_deep_as_the_worst_day() {
        let mut raw = fixture("all");
        let depth = |raw: &Raw| {
            let b = Board::build(raw, None, Range::All, 1_794_654_869_189);
            (b.hit_axes.y.iter().map(|y| y.0).collect::<Vec<_>>(), b.hit_below)
        };
        for d in raw.cache.daily.iter_mut() {
            d.hit_pct = d.hit_pct.map(|_| 99.);
        }
        raw.cache.daily[0].hit_pct = Some(96.5);
        assert_eq!(depth(&raw), (vec![95., 97.5, 100.], 0), "3.5 % missed: 5 % deep");
        raw.cache.daily[0].hit_pct = Some(98.);
        assert_eq!(depth(&raw).0, [98., 99., 100.], "2 % missed: 2 % deep");
        raw.cache.daily[0].hit_pct = Some(20.);
        raw.cache.daily[1].hit_pct = Some(45.);
        assert_eq!(depth(&raw), (vec![HIT_FLOOR, 75., 100.], 2), "past the floor: drawn at 50 %, both counted");
    }

    /// A day is slow when its p95 is over twice the median p95; p99 is
    /// drawn where the store has it (first token only).
    #[test]
    fn a_slow_day_is_twice_the_median_p95() {
        let raw = fixture("all");
        let b = Board::build(&raw, None, Range::All, 1_794_654_869_189);
        let m = median(raw.latency.daily.iter().map(|d| d.ttft_p95.filter(|v| *v > 0.))).unwrap();
        assert_eq!(b.ttft_hot, 2. * m);
        let m = median(raw.latency.daily.iter().map(|d| d.total_p95.filter(|v| *v > 0.))).unwrap();
        assert_eq!(b.total_hot, 2. * m);
        assert_eq!(b.total.series.len(), 2, "no p99 for total time");
        let mut with = raw.clone();
        with.latency.daily[0].ttft_p99 = Some(9_000.);
        let b = Board::build(&with, None, Range::All, 1_794_654_869_189);
        assert_eq!(b.ttft.series.iter().map(|l| l.key.as_str()).collect::<Vec<_>>(), ["p50", "p95", "p99"]);
        assert_eq!(median([None, Some(3.), Some(1.), Some(2.), Some(4.)].into_iter()), Some(2.), "the lower middle");
        assert_eq!(Board::build(&fixture("unknown"), Some("unknown"), Range::All, 0).ttft_hot, f64::INFINITY, "no days: nothing is slow");
    }

    /// A title Tab reaches is scrolled to: in view, nothing moves; under the
    /// view it comes up to the bottom edge, over it down to the top edge,
    /// and never past the page's ends.
    #[test]
    fn reveal_moves_as_little_as_it_can() {
        // A 600 px view at offset -1000 shows 1000..1600 of the page.
        assert_eq!(reveal(1000., 1020., -1000., 600., 5000.), None, "at the top edge: in view");
        assert_eq!(reveal(1580., 1600., -1000., 600., 5000.), None, "at the bottom edge: in view");
        assert_eq!(reveal(1590., 1610., -1000., 600., 5000.), Some(-1010.), "10 px under: 10 px");
        assert_eq!(reveal(2400., 2420., -1000., 600., 5000.), Some(-1820.), "far under: to the bottom edge");
        assert_eq!(reveal(990., 1010., -1000., 600., 5000.), Some(-990.), "10 px over: 10 px");
        assert_eq!(reveal(100., 120., -1000., 600., 5000.), Some(-100.), "far over: to the top edge");
        assert_eq!(reveal(5590., 5610., -1000., 600., 5000.), Some(-5000.), "never past the page's end");
        assert_eq!(reveal(-10., 10., -1000., 600., 5000.), Some(0.), "nor its top");
        assert_eq!(reveal(5590., 5610., -5000., 600., 5000.), None, "at the end already: no move");
    }

    #[test]
    fn ticks() {
        let days: Vec<String> = ["2026-10-30", "2026-10-31", "2026-11-01", "2026-11-02"].iter().map(|s| s.to_string()).collect();
        // Under 45 days: week starts (Monday 2026-11-02).
        assert_eq!(x_ticks(&days), vec![(3, "Nov 2".to_string())]);
        let ys = y_ticks(225.02, money);
        assert!(ys.len() <= 4 && !ys.is_empty() && ys.last().unwrap().0 <= 225.02, "{ys:?}");
        assert_eq!(log_ticks(1f64.ln(), 50_000f64.ln(), |v| format!("{v}")).len(), 5);
    }

    const NOW: i64 = 1_794_654_869_189;

    /// The month's spend with explicit nulls (B1-01): nothing known is no
    /// figure and no forecast, never $0 and under pace; a known 0 is a
    /// month that spent nothing; one host's days unknown leave what the
    /// others spent, said to be part, with no forecast and never under
    /// (over is still said: what is known has passed it).
    #[test]
    fn an_unknown_month_is_no_forecast() {
        let month = |f: &dyn Fn(&str, &mut Option<f64>)| {
            let mut raw = fixture("all");
            for s in raw.month.series.iter_mut() {
                let key = s.key.clone();
                for p in s.points.iter_mut().filter(|p| p.0.starts_with("2026-11")) {
                    f(&key, &mut p.1);
                }
            }
            Board::build(&raw, None, Range::D30, NOW).month
        };
        let m = month(&|_, v| *v = None);
        assert_eq!((m.spent, m.rate, m.projected, m.whole), (None, None, None, false));
        assert!(m.bricks.iter().all(|b| b.v.is_none() && b.parts.is_empty()), "no brick says $0");
        let p = m.pace(Some(1000.)).unwrap();
        assert_eq!((p.state, p.allowance, p.limit_day), (PaceState::Unknown, None, None));
        let m = month(&|_, v| *v = Some(0.));
        assert_eq!((m.spent, m.rate, m.projected, m.whole), (Some(0.), Some(0.), Some(0.), true), "a known 0");
        let p = m.pace(Some(1000.)).unwrap();
        assert_eq!(p.state, PaceState::Under);
        assert!((p.allowance.unwrap() - 1000. / m.left()).abs() < 1e-9);
        let m = month(&|k, v| {
            if k == "jade" {
                *v = None;
            }
        });
        let known: f64 = fixture("all")
            .month
            .series
            .iter()
            .filter(|s| s.key != "jade")
            .flat_map(|s| s.points.iter().filter(|p| p.0.starts_with("2026-11")).filter_map(|p| p.1))
            .sum();
        assert!(!m.whole && (m.spent.unwrap() - known).abs() < 1e-6, "what is known, said to be part: {:?}", m.spent);
        assert_eq!((m.rate.is_some(), m.projected), (true, None), "no forecast from part of the month");
        let p = m.pace(Some(known * 10.)).unwrap();
        assert_eq!((p.state, p.allowance), (PaceState::Unknown, None), "never under, no allowance, on part of it");
        let p = m.pace(Some(known / 2.)).unwrap();
        assert_eq!((p.state, p.allowance, p.limit_day), (PaceState::Over, Some(0.), None), "past it on what is known");
    }

    /// The pace goes on the full days there are (B1-05): on the 1st none,
    /// so no rate and no projection (never a rate of 0); the 2nd to the
    /// 7th the days there are, said; from the 8th the last seven. On
    /// January's 1st December's days are another month's.
    #[test]
    fn the_pace_needs_a_full_day() {
        // $100 a day from November 1st, $10 so far today.
        let spend = |today: &str| -> Spend {
            let mut points = Vec::new();
            let mut d = days_from_civil(2026, 11, 1);
            loop {
                let (y, m, dd) = civil(d);
                let day = format!("{y:04}-{m:02}-{dd:02}");
                if day.as_str() > today {
                    break;
                }
                points.push((day.clone(), Some(if day == today { 10. } else { 100. })));
                d += 1;
            }
            serde_json::from_value(serde_json::json!({"series": [{"key": "avante", "points": points}]})).unwrap()
        };
        // Noon in New York (EST).
        let at = |y: i64, m: u32, d: u32| {
            let today = format!("{y:04}-{m:02}-{d:02}");
            Month::of(&spend(&today), (days_from_civil(y, m, d) * 86_400 + 17 * 3600) * 1000, |_| 0)
        };
        let m = at(2026, 12, 1);
        assert_eq!((m.dom, m.spent, m.sample, m.rate, m.projected), (1, Some(10.), 0, None, None));
        let p = m.pace(Some(1000.)).unwrap();
        assert_eq!(p.state, PaceState::Unknown, "no full day: no pace, never under");
        assert!((p.allowance.unwrap() - 990. / m.left()).abs() < 1e-9, "the allowance is arithmetic, not a forecast");
        assert_eq!(m.pace(Some(5.)).unwrap().state, PaceState::Over, "past it already: said");
        for (d, n, said) in [
            (2, 1, "the last day's pace"),
            (4, 3, "the last 3 days' pace"),
            (8, 7, "the last 7 days' pace"),
            (20, 7, "the last 7 days' pace"),
        ] {
            let m = at(2026, 12, d);
            assert_eq!((m.sample, m.rate), (n, Some(100.)), "Dec {d}");
            assert_eq!(m.pace_said(), said, "Dec {d}");
            assert!((m.projected.unwrap() - (100. * f64::from(d - 1) + 10. + 100. * m.left())).abs() < 1e-6, "Dec {d}");
        }
        let m = at(2027, 1, 1);
        assert_eq!((m.name, m.dom, m.sample, m.projected), ("January", 1, 0, None), "December's days are not January's");
    }

    /// Budget's note says what the projection goes on (Shady R2 P3): the
    /// full days there are, as the forecast says them, or why there is
    /// none.
    #[test]
    fn the_note_says_the_days_the_projection_goes_on() {
        let spend = |today: &str, null: Option<&str>| -> Spend {
            let mut points = Vec::new();
            let mut d = days_from_civil(2026, 12, 1);
            loop {
                let (y, m, dd) = civil(d);
                let day = format!("{y:04}-{m:02}-{dd:02}");
                if day.as_str() > today {
                    break;
                }
                let v = if Some(day.as_str()) == null { None } else { Some(100.) };
                points.push((day.clone(), v));
                d += 1;
            }
            serde_json::from_value(serde_json::json!({"series": [{"key": "avante", "points": points}]})).unwrap()
        };
        let at = |d: u32, null: Option<&str>| {
            let today = format!("2026-12-{d:02}");
            Month::of(&spend(&today, null), (days_from_civil(2026, 12, d) * 86_400 + 17 * 3600) * 1000, |_| 0)
        };
        for (d, said) in [
            (1, "no full day yet, so no projection."),
            (2, "the projection runs at the last day's pace."),
            (4, "the projection runs at the last 3 days' pace."),
            (7, "the projection runs at the last 6 days' pace."),
            (20, "the projection runs at the last 7 days' pace."),
        ] {
            assert_eq!(at(d, None).basis(), said, "Dec {d}");
        }
        assert_eq!(at(20, Some("2026-12-03")).basis(), "some spend not known, so no projection.");
        assert_eq!(at(1, Some("2026-12-01")).basis(), "spend not known, so no projection.");
    }

    /// The allowance says what it is (Shady R2 P3): what a day may cost to
    /// end under the limit; once the month is at the limit or past it, no
    /// promise.
    #[test]
    fn the_allowance_says_what_it_is() {
        let points: Vec<(String, Option<f64>)> = (1..=14).map(|d| (format!("2026-11-{d:02}"), Some(100.))).collect();
        let spend: Spend = serde_json::from_value(serde_json::json!({"series": [{"key": "avante", "points": points}]})).unwrap();
        let m = Month::of(&spend, (days_from_civil(2026, 11, 14) * 86_400 + 17 * 3600) * 1000, |_| 0);
        assert_eq!(m.spent, Some(1400.));
        let p = m.pace(Some(7000.)).unwrap();
        assert!(p.allowance.unwrap() > 0.);
        assert_eq!(p.allowance_said(), "to end under the limit");
        let p = m.pace(Some(1000.)).unwrap();
        assert_eq!((p.state, p.allowance), (PaceState::Over, Some(0.)));
        assert_eq!(p.allowance_said(), "limit passed", "past it: no promise");
        let p = m.pace(Some(1400.)).unwrap();
        assert_eq!(p.allowance, Some(0.));
        assert_eq!(p.allowance_said(), "limit reached", "at it: none left, and not under");
        let mut p = m.pace(Some(7000.)).unwrap();
        p.allowance = None;
        assert_eq!(p.allowance_said(), "spend not known");
    }

    /// How much of today has gone runs on with the clock across a change of
    /// clocks (B1-09): the day they go back is 25 hours, the day they go
    /// forward 23.
    #[test]
    fn the_day_runs_on_across_a_change_of_clocks() {
        let frac = |ms: i64| Month::of(&Spend::default(), ms, |_| 0).frac;
        let utc = |y: i64, m: u32, d: u32, s: i64| (days_from_civil(y, m, d) * 86_400 + s) * 1000;
        // 2026-11-01 01:59:59 EDT, then 01:00:00 EST: two hours gone, of 25.
        let (a, b) = (frac(utc(2026, 11, 1, 5 * 3600 + 3599)), frac(utc(2026, 11, 1, 6 * 3600)));
        assert!((a - 7199. / 90_000.).abs() < 1e-9 && (b - 7200. / 90_000.).abs() < 1e-9, "back: {a} then {b}");
        // 2026-03-08 01:59:59 EST, then 03:00:00 EDT: two hours gone, of 23.
        let (a, b) = (frac(utc(2026, 3, 8, 6 * 3600 + 3599)), frac(utc(2026, 3, 8, 7 * 3600)));
        assert!((a - 7199. / 82_800.).abs() < 1e-9 && (b - 7200. / 82_800.).abs() < 1e-9, "forward: {a} then {b}");
        for (y, m, d, hours) in [(2026, 11, 1, 25), (2026, 3, 8, 23), (2026, 7, 1, 24)] {
            // From local midnight (04:00 or 05:00 UTC) to the next.
            let start = utc(y, m, d, 0) + if (y, m, d) == (2026, 3, 8) { 5 } else { 4 } * 3_600_000;
            let mut last = -1.;
            for i in 0..hours * 6 {
                let f = frac(start + i * 600_000);
                assert!(f > last && (0. ..1.).contains(&f), "{y}-{m}-{d} +{i}0 min: {f} after {last}");
                last = f;
            }
            assert!(frac(start + hours * 3_600_000) < 1e-9, "{y}-{m}-{d}: the next midnight is the next day's start");
        }
    }

    /// A limit's separators are checked before any is dropped (B1-03):
    /// commas only between groups of three, before the point; one point,
    /// digits after it. Anything else is refused, never read as another
    /// amount.
    #[test]
    fn a_limit_is_never_another_amount() {
        for (s, v) in [
            ("7,500", 7500),
            ("$1,234,567", 1_234_567),
            ("1,000.40", 1000),
            ("1,000.50", 1001),
            ("7.5k", 7500),
            ("7,500k", 7_500_000),
            ("$ 12K", 12_000),
            ("999", 999),
        ] {
            assert_eq!(parse_limit(s), Ok(Some(v)), "{s}");
        }
        for bad in [
            "7,5k",
            "1,50",
            "0,50",
            "1.234,56",
            "7,,500",
            ",500",
            "7500,",
            "1,2345",
            "12,34,567",
            "1234,567",
            "1,000,00",
            "7.",
            ".5",
            "1.2.3",
            "7 500",
            "k",
            "$k",
            "1,000.5.0",
        ] {
            assert_eq!(parse_limit(bad), Err(LIMIT_REFUSED), "{bad}");
        }
    }

    /// The range's hit rate is the counts' (B1-04): with no day whose
    /// counts are all known it is not known, a dash, whatever the days'
    /// own rates say; never 0 %.
    #[test]
    fn an_unknown_hit_rate_is_no_zero() {
        let mut raw = fixture("all");
        for d in raw.cache.daily.iter_mut() {
            d.read = None;
        }
        let b = Board::build(&raw, None, Range::D30, NOW);
        assert!(b.hit.series[0].values.iter().any(Option::is_some), "the days' own rates are known");
        assert_eq!(b.hit.series[0].label, NONE, "the range's: a dash");
        let folded = b.folded.cache.iter().find(|x| x.key == "hit rate").map(|x| x.value.clone());
        assert_eq!(folded.as_deref(), Some(NONE), "folded: a dash too");
    }

    /// Budget's burn is every host's whatever the filter, as its month is
    /// (B1-02): with a host chosen the summary's `now` is that host's, and
    /// Spend's burn is; Budget's is every host's, read apart; not read, not
    /// known (never the host's).
    #[test]
    fn budget_burns_every_hosts() {
        let all = fixture("all").summary.now;
        for h in ["avante", "bella", "jade"] {
            let mut raw = fixture(h);
            raw.month = fixture("all").spend_host;
            raw.all_now = Some(all.clone());
            let b = Board::build(&raw, Some(h), Range::D30, NOW);
            assert_eq!(b.budget_burn, all.burn_rate_per_hour, "{h}");
            let spend = b.now.iter().find(|f| f.label == "burn").unwrap().n;
            assert_eq!(spend, raw.summary.now.burn_rate_per_hour, "{h}: Spend's is the host's");
            assert_ne!(spend, b.budget_burn, "{h}: the fixtures tell them apart");
            raw.all_now = None;
            assert_eq!(Board::build(&raw, Some(h), Range::D30, NOW).budget_burn, None, "{h}: not read, not known");
        }
        assert_eq!(Board::build(&fixture("all"), None, Range::D30, NOW).budget_burn, all.burn_rate_per_hour, "ALL: the summary's");
    }

    /// Spend's allowance rule (port spec §2 `spend`): every host, a range
    /// of 45 days or less, an allowance known and over 0.
    #[test]
    fn spend_rules_the_allowance_for_every_host_and_a_short_range() {
        assert_eq!(spend_rule(true, Range::D7, Some(120.)), Some(120.));
        assert_eq!(spend_rule(true, Range::D30, Some(120.)), Some(120.));
        for (all, range, a) in [
            (false, Range::D30, Some(120.)),
            (true, Range::D90, Some(120.)),
            (true, Range::All, Some(120.)),
            (true, Range::D30, None),
            (true, Range::D30, Some(0.)),
        ] {
            assert_eq!(spend_rule(all, range, a), None, "{all} {range:?} {a:?}");
        }
    }
}
