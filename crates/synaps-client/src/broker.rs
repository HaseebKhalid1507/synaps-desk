//! The auth broker's read-only HTTP API (SynapsCLI `synaps auth-broker`,
//! `src/cmd/auth_broker.rs`, origin/dev `013d1c4`): its provider list
//! (`GET /capabilities`) and one account's usage snapshot
//! (`GET /usage/snapshot?provider=…&account=…`). Nothing else is reachable
//! from here: the two routes are the only requests this module can build,
//! and both are `GET`.
//!
//! **The machine token is a secret.** It is read from where it is kept (a
//! file, or the synaps config's `auth.machine_token`) at the moment of each
//! request, sent only in that request's `Authorization` header to the
//! endpoint it was found with, and wiped once written. No value here holds
//! it, so no error, `Debug` output or log line can: a [`Broker`] knows the
//! token's *place* ([`TokenSource`]), never the token.
//!
//! **Bounded.** Plain `http://` only (the broker runs `--insecure-http` on
//! a LAN, or on loopback); a 3xx is an error and is never followed; a
//! connect deadline and a total one ([`Limits`]); a body cap (64 KiB; a
//! snapshot is about 1 KiB, the provider list about 3).
//!
//! **Fixed wording.** A [`BrokerError`] says what failed in this module's
//! own words, never the broker's: its error bodies are not read.
//!
//! The snapshot is decoded in part ([`UsageSnapshot`]): its windows and
//! their times. The identity fields (`identity_prefix`, `seat_fingerprint`)
//! and the provider list's accounts (identities, id prefixes, fingerprints)
//! are not decoded at all.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

/// The snapshot JSON shape this module reads (SynapsCLI `usage::SCHEMA_VERSION`).
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

/// A local broker's port (`synaps auth-broker --bind 0.0.0.0:8181`).
pub const LOCAL_PORT: u16 = 8181;

/// A desk's own broker URL (beside [`TOKEN_FILE_ENV`]).
pub const URL_ENV: &str = "SYNAPS_BROKER_URL";
/// The file holding the token for [`URL_ENV`]'s broker.
pub const TOKEN_FILE_ENV: &str = "SYNAPS_BROKER_TOKEN_FILE";

/// A local broker's token file, under the synaps base dir
/// (`--machine-token-file ~/.synaps-cli/broker/machine.token`).
pub const LOCAL_TOKEN_FILE: &str = "broker/machine.token";

/// Deadlines and the body cap for one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// To resolve the host and connect.
    pub connect: Duration,
    /// For the whole request, connect included.
    pub total: Duration,
    /// The most body read; more is [`BrokerError::TooLarge`].
    pub max_body: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { connect: Duration::from_secs(3), total: Duration::from_secs(10), max_body: 64 * 1024 }
    }
}

/// The most response head read (status line and headers).
const MAX_HEAD: usize = 16 * 1024;

/// What went wrong, in this module's words. Holds no token, no broker
/// words, no path: a status code at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrokerError {
    /// No broker found: no desk setting, no [`URL_ENV`], no
    /// `auth.remote_endpoint` in the synaps config, no local token file.
    NotFound,
    /// The broker URL is not `http://host[:port]`.
    BadUrl,
    /// An `https://` broker: not read yet.
    Https,
    /// A broker URL was given without a token file.
    NoTokenFile,
    /// The synaps config names a broker without `auth.machine_token`.
    ConfigNoToken,
    /// The token could not be read where it is kept (or is not one).
    TokenUnreadable,
    /// The broker could not be reached (no such host, nothing listening,
    /// the connection dropped).
    Unreachable,
    /// No answer within the deadline.
    Timeout,
    /// 401: the broker refused the machine token.
    Refused,
    /// 403: the broker is not set up for this.
    Denied,
    /// 404: the broker has no such account.
    UnknownAccount,
    /// 400: the broker does not read this (an unknown provider, one with no
    /// usage adapter).
    Unsupported,
    /// 503: no account available.
    Unavailable,
    /// 502: the broker's read of the provider failed.
    Upstream,
    /// Another status.
    Status(u16),
    /// 3xx: not followed.
    Redirected(u16),
    /// A body over [`Limits::max_body`].
    TooLarge,
    /// Not HTTP, not JSON, or not the shape.
    Malformed,
    /// A snapshot of another schema version.
    Schema(u32),
    /// The synaps config names another broker (or none) than the one this
    /// read found: nothing sent, the broker looked for again.
    BrokerChanged,
}

impl std::fmt::Display for BrokerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(
                f,
                "no auth broker found (no desk setting, no ${URL_ENV}, no auth.remote_endpoint in the synaps config, no local broker token)"
            ),
            Self::BadUrl => write!(f, "the broker URL is not http://host[:port]"),
            Self::Https => write!(f, "an https broker is not read yet"),
            Self::NoTokenFile => write!(f, "a broker URL without a token file"),
            Self::ConfigNoToken => write!(f, "the synaps config names a broker without auth.machine_token"),
            Self::TokenUnreadable => write!(f, "the machine token could not be read"),
            Self::Unreachable => write!(f, "the broker could not be reached"),
            Self::Timeout => write!(f, "the broker did not answer in time"),
            Self::Refused => write!(f, "the broker refused the machine token (HTTP 401)"),
            Self::Denied => write!(f, "the broker is not set up for this (HTTP 403)"),
            Self::UnknownAccount => write!(f, "the broker has no such account (HTTP 404)"),
            Self::Unsupported => write!(f, "the broker does not read this (HTTP 400)"),
            Self::Unavailable => write!(f, "no account available at the broker (HTTP 503)"),
            Self::Upstream => write!(f, "the broker's read of the provider failed (HTTP 502)"),
            Self::Status(s) => write!(f, "the broker answered HTTP {s}"),
            Self::Redirected(s) => write!(f, "the broker redirected (HTTP {s}); not followed"),
            Self::TooLarge => write!(f, "the broker's reply was too large"),
            Self::Malformed => write!(f, "the broker's reply was not understood"),
            Self::Schema(v) => write!(f, "a usage snapshot of schema {v}; this build reads {SNAPSHOT_SCHEMA_VERSION}"),
            Self::BrokerChanged => write!(f, "the synaps config named another broker during the read"),
        }
    }
}

impl std::error::Error for BrokerError {}

/// Where a broker listens: an `http://host[:port]` URL's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerUrl {
    host: String,
    port: u16,
}

impl BrokerUrl {
    /// `http://host[:port][/]`: a name, an IPv4 address or a bracketed
    /// IPv6 one; port 80 when none. No user, path, query or fragment.
    pub fn parse(url: &str) -> Result<BrokerUrl, BrokerError> {
        let url = url.trim();
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("https://") {
            return Err(BrokerError::Https);
        }
        let rest = if lower.starts_with("http://") { &url[7..] } else { return Err(BrokerError::BadUrl) };
        let authority = rest.strip_suffix('/').unwrap_or(rest);
        if authority.is_empty()
            || authority.contains(['/', '?', '#', '@', '\\'])
            || authority.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(BrokerError::BadUrl);
        }
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (addr, after) = v6.split_once(']').ok_or(BrokerError::BadUrl)?;
            addr.parse::<std::net::Ipv6Addr>().map_err(|_| BrokerError::BadUrl)?;
            let port = match after {
                "" => None,
                p => Some(p.strip_prefix(':').ok_or(BrokerError::BadUrl)?),
            };
            (format!("[{addr}]"), port)
        } else {
            let (host, port) = match authority.split_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (authority, None),
            };
            if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
                return Err(BrokerError::BadUrl);
            }
            (host.to_ascii_lowercase(), port)
        };
        let port = match port {
            None => 80,
            Some(p) if !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) => {
                p.parse::<u16>().ok().filter(|&n| n > 0).ok_or(BrokerError::BadUrl)?
            }
            Some(_) => return Err(BrokerError::BadUrl),
        };
        Ok(BrokerUrl { host, port })
    }

    /// A local broker: `127.0.0.1:8181`.
    pub fn local() -> BrokerUrl {
        BrokerUrl { host: "127.0.0.1".into(), port: LOCAL_PORT }
    }

    /// Its host (an IPv6 address bracketed).
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    fn ip(&self) -> Option<IpAddr> {
        self.host.trim_start_matches('[').trim_end_matches(']').parse().ok()
    }
}

/// `host:port`: what a screen may say of where it read from.
impl std::fmt::Display for BrokerUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

/// Where the machine token is kept. It is read from there at the moment of
/// each request; this holds the place, never the token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenSource {
    /// A file holding the token (surrounding whitespace dropped).
    File(PathBuf),
    /// A synaps config file's `auth.machine_token`.
    Config(PathBuf),
}

/// A token read for one request: wiped as it goes, shown by nothing.
struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        std::hint::black_box(&bytes);
    }
}

impl TokenSource {
    /// The token for a request to `url`. A config's token is taken only
    /// with the endpoint beside it in the same read of the file, and only
    /// while that endpoint is still `url`: a config that names another
    /// broker (or none) by now is [`BrokerError::BrokerChanged`], and
    /// nothing is sent. A token file is the broker's it was found with.
    fn read(&self, url: &BrokerUrl) -> Result<Secret, BrokerError> {
        let text = match self {
            TokenSource::File(p) | TokenSource::Config(p) => Secret(std::fs::read_to_string(p).map_err(|_| BrokerError::TokenUnreadable)?),
        };
        let token = match self {
            TokenSource::File(_) => text.0.trim(),
            TokenSource::Config(_) => {
                match config_value(&text.0, "auth.remote_endpoint").map(BrokerUrl::parse) {
                    Some(Ok(named)) if named == *url => {}
                    _ => return Err(BrokerError::BrokerChanged),
                }
                config_value(&text.0, "auth.machine_token").ok_or(BrokerError::TokenUnreadable)?
            }
        };
        // A header value: printable ASCII, no space (nothing to inject).
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(BrokerError::TokenUnreadable);
        }
        Ok(Secret(token.to_string()))
    }
}

/// The value of `key` in a synaps config (`key = value` lines, `#`
/// comments, the last line for a key wins as synaps reads it); blank:
/// none.
pub fn config_value<'a>(config: &'a str, key: &str) -> Option<&'a str> {
    let mut found = None;
    for line in config.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            found = Some(v.trim());
        }
    }
    found.filter(|v| !v.is_empty())
}

/// How a broker was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// The desk's own setting.
    Setting,
    /// [`URL_ENV`] and [`TOKEN_FILE_ENV`].
    Env,
    /// The synaps config's `auth.remote_endpoint` and `auth.machine_token`.
    Config,
    /// A local broker's token file.
    Local,
}

/// Where to look for a broker ([`discover`]).
pub struct Discover<'a> {
    /// The desk's setting: a URL and the token's file.
    pub url: Option<&'a str>,
    pub token_file: Option<&'a Path>,
    /// The environment ([`URL_ENV`], [`TOKEN_FILE_ENV`]).
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// The synaps base dir and the active profile.
    pub base: &'a Path,
    pub profile: Option<&'a str>,
}

/// The synaps config a profile reads: `<base>/<profile>/config` when it
/// exists, else `<base>/config` (SynapsCLI `config::resolve_read_path`).
pub fn config_path(base: &Path, profile: Option<&str>) -> PathBuf {
    profile
        .filter(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains(['/', '\\']))
        .map(|p| base.join(p).join("config"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| base.join("config"))
}

/// The broker to read, in order: the desk's setting; [`URL_ENV`] with
/// [`TOKEN_FILE_ENV`]; the synaps config's `auth.remote_endpoint` with its
/// `auth.machine_token`; a local broker (`127.0.0.1:8181`) whose token file
/// is there. The first that names a broker is the one: a broken one is its
/// error, not the next.
pub fn discover(d: &Discover) -> Result<Broker, BrokerError> {
    let blank = |s: &str| s.trim().is_empty();
    if let Some(url) = d.url.filter(|u| !blank(u)) {
        let file = d.token_file.filter(|p| !p.as_os_str().is_empty()).ok_or(BrokerError::NoTokenFile)?;
        return Ok(Broker::new(BrokerUrl::parse(url)?, TokenSource::File(file.to_path_buf()), Found::Setting));
    }
    if let Some(url) = (d.env)(URL_ENV).filter(|u| !blank(u)) {
        let file = (d.env)(TOKEN_FILE_ENV).filter(|p| !blank(p)).ok_or(BrokerError::NoTokenFile)?;
        return Ok(Broker::new(BrokerUrl::parse(&url)?, TokenSource::File(PathBuf::from(file)), Found::Env));
    }
    let config = config_path(d.base, d.profile);
    let text = std::fs::read_to_string(&config).unwrap_or_default();
    if let Some(url) = config_value(&text, "auth.remote_endpoint") {
        if config_value(&text, "auth.machine_token").is_none() {
            return Err(BrokerError::ConfigNoToken);
        }
        return Ok(Broker::new(BrokerUrl::parse(url)?, TokenSource::Config(config), Found::Config));
    }
    let local = d.base.join(LOCAL_TOKEN_FILE);
    if local.is_file() {
        return Ok(Broker::new(BrokerUrl::local(), TokenSource::File(local), Found::Local));
    }
    Err(BrokerError::NotFound)
}

/// One provider the broker knows (`GET /capabilities`). Its `accounts`
/// (identities, account id prefixes, seat fingerprints) are not decoded.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Capability {
    /// Its id (`anthropic`, `groq`).
    pub key: String,
    /// Its name (`Claude`, `Groq`).
    pub name: String,
    pub kind: ProviderKind,
    /// A credential is stored for it.
    #[serde(default)]
    pub configured: bool,
}

/// How a provider is signed in to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// OAuth accounts (the broker reads their usage).
    OAuth,
    /// An API key: no quota to read.
    StaticKey,
    /// A local endpoint.
    LocalEndpoint,
    /// A newer broker's kind.
    #[serde(other)]
    Unknown,
}

/// The provider list: each row that decodes, and how many did not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub providers: Vec<Capability>,
    pub rejected: usize,
}

/// One account's usage, as the broker last read it (SynapsCLI
/// `usage::UsageSnapshot`, in part).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct UsageSnapshot {
    pub schema_version: u32,
    pub provider: String,
    pub account: String,
    /// When the provider's answer was received, epoch ms: authoritative
    /// for staleness.
    pub observed_at: u64,
    /// The provider's plan name (`pro`, `max`), when it gives one.
    #[serde(default)]
    pub plan: Option<String>,
    /// The provider says the account is used up.
    #[serde(default)]
    pub limit_reached: Option<bool>,
    /// A spend control tripped (as used up).
    #[serde(default)]
    pub spend_control_reached: Option<bool>,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    /// Credits beside the windows (Codex): display only, never capacity;
    /// a shape this build does not know is none.
    #[serde(default, deserialize_with = "lenient")]
    pub credits: Option<Credits>,
    /// Resets held in the bank (Codex); a shape not known is none.
    #[serde(default, deserialize_with = "lenient")]
    pub banked_resets: Option<BankedResets>,
}

/// A snapshot's credits (SynapsCLI `usage::Credits`, in part).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Credits {
    #[serde(default)]
    pub has_credits: Option<bool>,
    #[serde(default)]
    pub unlimited: Option<bool>,
    #[serde(default)]
    pub remaining: Option<f64>,
}

/// A snapshot's banked resets (SynapsCLI `usage::BankedResets`, in part).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct BankedResets {
    #[serde(default)]
    pub available_count: Option<u64>,
}

/// A field that decodes as `T` or is none: an unknown shape never fails
/// the snapshot it is in.
fn lenient<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).ok())
}

/// One quota window (SynapsCLI `usage::UsageWindow`, in part).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct UsageWindow {
    /// The provider's id for it (`five_hour`, `primary`).
    pub id: String,
    /// Its short label (`5h`, `7d`), from its duration.
    pub label: String,
    pub scope: WindowScope,
    #[serde(default)]
    pub duration_secs: Option<u64>,
    pub used_percent: UsedPercent,
    /// When it resets, epoch ms.
    #[serde(default)]
    pub reset_at: Option<u64>,
    #[serde(default)]
    pub limit_reached: Option<bool>,
    /// The provider's own words about this limit (Anthropic `limits[]`):
    /// display only, never capacity.
    #[serde(default)]
    pub limit_status: Option<LimitStatus>,
}

/// A provider's own words about one limit (SynapsCLI `usage::LimitStatus`,
/// in part: its `name` is not decoded).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LimitStatus {
    #[serde(default)]
    pub severity: Option<Severity>,
    /// This limit is the one that binds (at any level: not a sign it is
    /// used up).
    #[serde(default)]
    pub active: Option<bool>,
}

/// A limit's severity, in the provider's vocabulary (lowercased by the
/// broker); a word this build does not know is `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Normal,
    Warning,
    Critical,
    #[serde(other)]
    Other,
}

/// What a window applies to.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WindowScope {
    Account,
    Model {
        model: String,
    },
    Feature {
        feature: String,
    },
    /// A newer broker's scope.
    #[serde(other)]
    Other,
}

/// How much of a window is used: a valid percent, or unknown and why (the
/// broker's fixed vocabulary: `missing`, `null`, `not a number`, `out of
/// range`, `limit is zero`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UsedPercent {
    Valid {
        percent: f64,
    },
    Unknown {
        reason: String,
    },
    #[serde(other)]
    Other,
}

/// A route: the only requests there are.
enum Route<'a> {
    Capabilities,
    Snapshot { provider: &'a str, account: &'a str },
}

/// `s` with everything but RFC 3986's unreserved bytes percent-encoded.
fn query_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl Route<'_> {
    fn target(&self) -> String {
        match self {
            Route::Capabilities => "/capabilities".into(),
            Route::Snapshot { provider, account } => {
                format!("/usage/snapshot?provider={}&account={}", query_value(provider), query_value(account))
            }
        }
    }
}

/// A broker, where its token is kept, and the limits of a request to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broker {
    pub url: BrokerUrl,
    pub token: TokenSource,
    pub found: Found,
    pub limits: Limits,
}

impl Broker {
    pub fn new(url: BrokerUrl, token: TokenSource, found: Found) -> Broker {
        Broker { url, token, found, limits: Limits::default() }
    }

    /// `GET /capabilities`.
    pub fn capabilities(&self) -> Result<Capabilities, BrokerError> {
        let body = self.get(&Route::Capabilities)?;
        let rows: Vec<Value> = serde_json::from_slice(&body).map_err(|_| BrokerError::Malformed)?;
        let total = rows.len();
        let providers: Vec<Capability> = rows.into_iter().filter_map(|r| serde_json::from_value(r).ok()).collect();
        Ok(Capabilities { rejected: total - providers.len(), providers })
    }

    /// `GET /usage/snapshot` for one account.
    pub fn usage_snapshot(&self, provider: &str, account: &str) -> Result<UsageSnapshot, BrokerError> {
        let body = self.get(&Route::Snapshot { provider, account })?;
        let v: Value = serde_json::from_slice(&body).map_err(|_| BrokerError::Malformed)?;
        match v.get("schema_version").and_then(Value::as_u64) {
            Some(n) if n == u64::from(SNAPSHOT_SCHEMA_VERSION) => {}
            Some(n) => return Err(BrokerError::Schema(u32::try_from(n).unwrap_or(u32::MAX))),
            None => return Err(BrokerError::Malformed),
        }
        let s: UsageSnapshot = serde_json::from_value(v).map_err(|_| BrokerError::Malformed)?;
        if s.provider != provider || s.account != account {
            return Err(BrokerError::Malformed);
        }
        Ok(s)
    }

    /// One `GET`: the token read now, sent in the header only, wiped after.
    fn get(&self, route: &Route) -> Result<Vec<u8>, BrokerError> {
        let deadline = Instant::now() + self.limits.total;
        let target = route.target();
        let token = self.token.read(&self.url)?;
        let mut stream = connect(&self.url, self.limits.connect, deadline)?;
        let request = Secret(format!(
            "GET {target} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}\r\nAccept: application/json\r\nUser-Agent: synaps-desktop\r\nConnection: close\r\n\r\n",
            self.url, token.0
        ));
        drop(token);
        stream.set_write_timeout(Some(left(deadline)?)).map_err(|_| BrokerError::Unreachable)?;
        stream.write_all(request.0.as_bytes()).map_err(io_error)?;
        drop(request);
        response(&mut stream, deadline, self.limits.max_body)
    }
}

/// What is left of `deadline`; none: [`BrokerError::Timeout`].
fn left(deadline: Instant) -> Result<Duration, BrokerError> {
    deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or(BrokerError::Timeout)
}

fn io_error(e: std::io::Error) -> BrokerError {
    match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => BrokerError::Timeout,
        _ => BrokerError::Unreachable,
    }
}

/// Resolve and connect within `connect` (and `deadline`). A name resolves
/// on a thread of its own, so a resolver that hangs costs the deadline,
/// no more.
fn connect(url: &BrokerUrl, connect: Duration, deadline: Instant) -> Result<TcpStream, BrokerError> {
    let by = deadline.min(Instant::now() + connect);
    let addrs: Vec<SocketAddr> = match url.ip() {
        Some(ip) => vec![SocketAddr::new(ip, url.port)],
        None => {
            let (tx, rx) = std::sync::mpsc::channel();
            let (host, port) = (url.host.clone(), url.port);
            std::thread::spawn(move || {
                let _ = tx.send((host.as_str(), port).to_socket_addrs().map(|a| a.collect::<Vec<_>>()));
            });
            match rx.recv_timeout(left(by)?) {
                Ok(Ok(a)) => a,
                Ok(Err(_)) => return Err(BrokerError::Unreachable),
                Err(_) => return Err(BrokerError::Timeout),
            }
        }
    };
    let mut last = BrokerError::Unreachable;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, left(by)?) {
            Ok(s) => return Ok(s),
            Err(e) => last = io_error(e),
        }
    }
    Err(last)
}

/// Read more into `buf` before `deadline`; `0`: the broker closed.
fn more(stream: &mut TcpStream, buf: &mut Vec<u8>, deadline: Instant) -> Result<usize, BrokerError> {
    stream.set_read_timeout(Some(left(deadline)?)).map_err(|_| BrokerError::Unreachable)?;
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                return Ok(n);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error(e)),
        }
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The response: its status first (anything but 200 is an error, its body
/// unread), then a body of at most `max` bytes (by `Content-Length`,
/// chunked, or to the close).
fn response(stream: &mut TcpStream, deadline: Instant, max: usize) -> Result<Vec<u8>, BrokerError> {
    let mut buf = Vec::new();
    let end = loop {
        if let Some(i) = find(&buf, b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD || more(stream, &mut buf, deadline)? == 0 {
            return Err(BrokerError::Malformed);
        }
    };
    let head = std::str::from_utf8(&buf[..end]).map_err(|_| BrokerError::Malformed)?;
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let code: u16 = match status.split(' ').collect::<Vec<_>>()[..] {
        [v, code, ..] if v.starts_with("HTTP/1.") && code.len() == 3 => code.parse().map_err(|_| BrokerError::Malformed)?,
        _ => return Err(BrokerError::Malformed),
    };
    match code {
        200 => {}
        300..=399 => return Err(BrokerError::Redirected(code)),
        400 => return Err(BrokerError::Unsupported),
        401 => return Err(BrokerError::Refused),
        403 => return Err(BrokerError::Denied),
        404 => return Err(BrokerError::UnknownAccount),
        502 => return Err(BrokerError::Upstream),
        503 => return Err(BrokerError::Unavailable),
        c => return Err(BrokerError::Status(c)),
    }
    let (mut length, mut chunked) = (None, false);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if name == "content-length" {
            length = Some(value.parse::<usize>().map_err(|_| BrokerError::Malformed)?);
        } else if name == "transfer-encoding" {
            chunked = value.to_ascii_lowercase().split(',').any(|t| t.trim() == "chunked");
        }
    }
    let mut body = buf.split_off(end + 4);
    if chunked {
        return dechunk(stream, body, deadline, max);
    }
    match length {
        Some(n) if n > max => Err(BrokerError::TooLarge),
        Some(n) => {
            while body.len() < n {
                if more(stream, &mut body, deadline)? == 0 {
                    return Err(BrokerError::Malformed);
                }
            }
            body.truncate(n);
            Ok(body)
        }
        None => {
            while body.len() <= max {
                if more(stream, &mut body, deadline)? == 0 {
                    return Ok(body);
                }
            }
            Err(BrokerError::TooLarge)
        }
    }
}

/// A chunked body, decoded, at most `max` bytes.
fn dechunk(stream: &mut TcpStream, mut raw: Vec<u8>, deadline: Instant, max: usize) -> Result<Vec<u8>, BrokerError> {
    let mut body = Vec::new();
    loop {
        let line = loop {
            if let Some(i) = find(&raw, b"\r\n") {
                break i;
            }
            if raw.len() > 1024 || more(stream, &mut raw, deadline)? == 0 {
                return Err(BrokerError::Malformed);
            }
        };
        let size = std::str::from_utf8(&raw[..line]).ok().and_then(|s| usize::from_str_radix(s.split(';').next()?.trim(), 16).ok());
        let size = size.ok_or(BrokerError::Malformed)?;
        if size == 0 {
            return Ok(body);
        }
        // The size is the broker's: bounded by what is left of the cap
        // before it is added to anything (`body` never holds more than
        // `max`, so `start + size + 2` is at most `line + max + 4`).
        if size > max.saturating_sub(body.len()) {
            return Err(BrokerError::TooLarge);
        }
        let start = line + 2;
        let end = start.checked_add(size).ok_or(BrokerError::TooLarge)?;
        let next = end.checked_add(2).ok_or(BrokerError::TooLarge)?;
        while raw.len() < next {
            if more(stream, &mut raw, deadline)? == 0 {
                return Err(BrokerError::Malformed);
            }
        }
        if raw.get(end..next) != Some(b"\r\n".as_slice()) {
            return Err(BrokerError::Malformed);
        }
        body.extend_from_slice(&raw[start..end]);
        raw.drain(..next);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake;
