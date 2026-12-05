//! synaps-telemetry: the headless synaps-dash's socket (synaps-dash's
//! README, "The socket (protocol 1)"), the channel Usage, the rail's spend
//! and Settings' daemon config read, and Settings writes, for a daemon on
//! this machine or one forwarded to it.
//!
//! Where it is: `--telemetry-socket PATH`; else, for a daemon proven on this
//! machine, its own `<run_dir>/synaps-telemetry[-<profile>].sock`; else
//! `$SYNAPS_TELEMETRY_SOCKET`, a launcher's forward of the remote one
//! (`scripts/synaps-desktop-remote`, in the same `ssh` as `daemon.sock`).
//!
//! The wire: one UTF-8 JSON object per line, on a Unix socket. A connection
//! asks `info` first, then any number of requests, each answered in order.
//! The connect and every read and write end by the caller's deadline. A
//! reply line over 4 MiB (the server's own `max_response_bytes`) is
//! refused, and a reply buffer never has room for more than that and its
//! `\r\n`. A reply that is not this request's (another id, no id, both
//! result and error) leaves the connection out of step: it asks nothing
//! more. A peer's words are shown on one bounded line, and a reply that
//! does not decode is said without what it held. There is no token: the
//! socket is 0600 in the daemon's 0700 run dir, so the filesystem is the
//! gate, as for `daemon.sock`; and, as for that socket, a server that is
//! not this user is refused before a byte is sent.
//!
//! Which daemon it serves: `info`'s `daemon` (pid, profile, version),
//! checked against the `Welcome`'s before any of its config is shown or
//! written ([`crate::views::DashUi::config_gate`]). A socket that is not
//! synaps-telemetry, or speaks another protocol, is not used.
//!
//! Until the headless dash runs everywhere, a find whose socket does not
//! answer falls back to the HTTP dash (`dash.rs`, retired in step 5), and
//! [`Conn`] asks either the same questions: a method and its params, which
//! the dash takes as its `/api/...` path and query.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::dash::{self, ConfigSnapshot, Fail, Info};

/// The socket variable a launcher sets for a remote daemon's forward.
pub const ENV_SOCKET: &str = "SYNAPS_TELEMETRY_SOCKET";
/// `info.service`.
pub const SERVICE: &str = "synaps-telemetry";
/// `info.protocol` this client reads.
pub const PROTOCOL: u64 = 1;
/// A reply line's cap, without its newline (the server's
/// `max_response_bytes`: it answers `too_large` rather than send more).
#[cfg(unix)]
pub const MAX_REPLY: usize = 4 << 20;
/// The most a connection's reply buffer holds, or has room for: the cap
/// and a `\r\n`.
#[cfg(unix)]
const ROOM: usize = MAX_REPLY + 2;
/// A find's `info`: short, a find runs at every `Welcome`.
pub const HELLO: Duration = Duration::from_secs(3);

/// A request's params, in the order the dash's query string takes them.
pub type Params = Vec<(&'static str, Value)>;

/// Where the socket's path came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// The local daemon's own, in its run dir.
    RunDir,
    Flag,
    Env,
}

impl Via {
    pub fn describe(self) -> String {
        match self {
            Via::RunDir => "the daemon's run dir".into(),
            Via::Flag => "--telemetry-socket".into(),
            Via::Env => format!("${ENV_SOCKET}"),
        }
    }
}

/// The socket a daemon's synaps-dash serves in its run dir.
pub fn socket_file(run_dir: &Path, profile: Option<&str>) -> PathBuf {
    run_dir.join(match profile.filter(|p| !p.is_empty()) {
        Some(p) => format!("synaps-telemetry-{p}.sock"),
        None => "synaps-telemetry.sock".into(),
    })
}

/// Where to look: `--telemetry-socket`, else a local daemon's own, else
/// `$SYNAPS_TELEMETRY_SOCKET` (a remote's forward: for a local daemon the
/// environment is never read, as `dash::discover` reads `$SYNAPS_DASH_URL`).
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

/// A path as the views show it.
pub fn shown(path: &Path) -> String {
    crate::named::home_short(&path.display().to_string())
}

/// The socket as a find found it: where, how it was named, and its `info`.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub via: Via,
    pub hello: Hello,
}

impl Found {
    /// The channel it is.
    pub fn channel(&self) -> Channel {
        Channel::Socket(self.path.clone())
    }
}

/// A find's look at the socket `path` (blocking, by [`HELLO`]): it answers
/// `info`, as synaps-telemetry protocol 1. `Err`: why not, in one line
/// (the tests'; a find takes [`seek`]'s word on whether it was there).
#[cfg(test)]
pub fn find(path: &Path, via: Via) -> Result<Found, String> {
    seek(path, via).map_err(|u| u.why)
}

/// Why a find did not use a socket, in one line, and whether nothing was
/// there at all: no socket file, or no listener on it (a host without the
/// headless dash yet), not one that answered wrong or not in time.
#[derive(Clone, Debug, PartialEq)]
pub struct Unused {
    pub why: String,
    pub absent: bool,
}

/// [`find`], saying whether the socket was not there at all.
pub fn seek(path: &Path, via: Via) -> Result<Found, Unused> {
    let at = shown(path);
    let (_, hello) = Link::open_at(path, Instant::now() + HELLO).map_err(|(e, absent)| Unused {
        why: match e {
            // Its own line names the path already.
            Fail::Unreachable(why) => why,
            e => format!("{at}: {e}"),
        },
        absent,
    })?;
    hello.usable().map_err(|why| Unused { why: format!("{at}: {why}"), absent: false })?;
    Ok(Found { path: path.to_path_buf(), via, hello })
}

/// May the HTTP dash stand in for a socket a find did not use (`u`, named
/// by `via`)? Only while that socket is not there at all, as on a host
/// still on the old dash; only for the daemon's own run dir's (one named by
/// --telemetry-socket or a launcher's forward is the one meant); and only
/// while no socket has answered for this daemon (`answered`: one that did
/// and went is down, not replaced). Incompatible, wedged or refused: no
/// stand-in, as another store's numbers are never shown in its place. A
/// stand-in is said where its numbers are shown, and each poll looks at the
/// socket again ([`crate::views`]' `dash_tick`).
pub fn stands_in(via: Via, u: &Unused, answered: bool) -> bool {
    via == Via::RunDir && u.absent && !answered
}

// ── info ──────────────────────────────────────────────────────────────────

/// `info`'s result, as far as this client reads it (fields it does not
/// know are ignored: the protocol adds fields without a bump).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hello {
    pub service: String,
    #[serde(deserialize_with = "whole")]
    pub protocol: Option<u64>,
    pub version: String,
    pub daemon: Serves,
    pub telemetry: State,
    /// `on` | `off`: whether `config.set` writes (the daemon's
    /// `extension.synaps-dash.remote_config`).
    pub config_set: String,
}

/// `info.daemon`: the daemon this socket's extension runs under.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Serves {
    #[serde(deserialize_with = "whole")]
    pub pid: Option<u64>,
    pub profile: Option<String>,
    pub daemon_version: Option<String>,
}

/// `info.telemetry`: the store's state (`why` while it is off or starting).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct State {
    pub enabled: bool,
    pub why: Option<String>,
}

/// A whole number, else `None`.
fn whole<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(Value::deserialize(d)?.as_u64())
}

impl Hello {
    /// Its words as the views may show them ([`dash::said_in`]): the names
    /// it gives cut to one short line. A profile cut is then another
    /// profile's: the gate closes, as it should for a name that long.
    #[cfg(unix)]
    fn bounded(mut self) -> Hello {
        let name = |s: &mut String| *s = dash::said_in(s, 64);
        name(&mut self.service);
        name(&mut self.version);
        name(&mut self.config_set);
        if let Some(p) = self.daemon.profile.as_mut() {
            name(p);
        }
        if let Some(v) = self.daemon.daemon_version.as_mut() {
            name(v);
        }
        if let Some(w) = self.telemetry.why.as_mut() {
            *w = dash::said(w);
        }
        self
    }

    /// A socket this client can read: synaps-telemetry, protocol 1.
    pub fn usable(&self) -> Result<(), String> {
        if self.service != SERVICE {
            let said = if self.service.is_empty() { "no service".to_string() } else { format!("service {}", self.service) };
            return Err(format!("not {SERVICE} ({said})"));
        }
        match self.protocol {
            Some(PROTOCOL) => Ok(()),
            Some(p) => Err(format!("{SERVICE} protocol {p}; this app speaks protocol {PROTOCOL}")),
            None => Err(format!("{SERVICE} did not say its protocol")),
        }
    }

    /// The daemon it serves, as the gate reads `/api/info`'s: a pid that
    /// is not one is 0, which serves nothing.
    pub fn info(&self) -> Info {
        Info { pid: self.daemon.pid.and_then(|p| u32::try_from(p).ok()).unwrap_or(0), profile: self.daemon.profile.clone() }
    }

    /// The daemon it serves, for the one whose `Welcome` said `version`:
    /// `Err` when it says another version (the same pid on another machine,
    /// or a daemon since restarted under it). A version either side left
    /// unsaid is not compared.
    pub fn serving(&self, version: Option<&str>) -> Result<Info, String> {
        let info = self.info();
        let said = |v: Option<&str>| v.map(str::to_string).filter(|v| !v.is_empty());
        if let (Some(theirs), Some(ours)) = (said(self.daemon.daemon_version.as_deref()), said(version))
            && theirs != ours
        {
            return Err(format!(
                "{SERVICE} serves pid {} ({}) version {theirs}, this daemon says {ours}",
                info.pid,
                dash::profile_name(info.profile.as_deref())
            ));
        }
        Ok(info)
    }

    /// `config.set` writes on that daemon.
    pub fn writes(&self) -> bool {
        self.config_set == "on"
    }

    /// May a write go on the connection that said this, to the daemon
    /// `pid`/`profile` whose `Welcome` said `version` (the one Settings'
    /// read proved)? It serves that daemon, and its config lets it write.
    /// `Err`: why not, before anything is sent.
    pub fn writes_for(&self, (pid, profile): (u32, Option<&str>), version: Option<&str>) -> Result<(), String> {
        let i = self.serving(version)?;
        if !i.serves(pid, profile) {
            return Err(format!(
                "synaps-dash's socket serves pid {} ({}), not this daemon's pid {pid} ({})",
                i.pid,
                dash::profile_name(i.profile.as_deref()),
                dash::profile_name(profile),
            ));
        }
        if !self.writes() {
            return Err(WRITES_OFF.into());
        }
        Ok(())
    }
}

/// Why a socket's config is read-only (`info.config_set` is not `on`).
pub const WRITES_OFF: &str =
    "config writes are off on the daemon's synaps-dash (its config's extension.synaps-dash.remote_config = on allows them)";

// ── the channel ───────────────────────────────────────────────────────────

/// Where the store is asked: the socket, or (until step 5) the HTTP dash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    Socket(PathBuf),
    Dash(dash::Target),
}

/// An open [`Channel`]: a socket's connection (its `info` asked as it
/// opened), or the dash with the deadline its requests end by.
pub enum Conn {
    Socket(Box<Link>, Hello),
    Dash(dash::Target, Instant),
}

impl Channel {
    /// The socket's path (`None`: the HTTP dash).
    pub fn socket(&self) -> Option<&Path> {
        match self {
            Channel::Socket(path) => Some(path),
            Channel::Dash(_) => None,
        }
    }

    /// Open it, done by `by`. A socket answers `info` first, and one that
    /// is not synaps-telemetry protocol 1 is refused (nothing else asked).
    pub fn open(&self, by: Instant) -> Result<Conn, Fail> {
        match self {
            Channel::Socket(path) => {
                let (link, hello) = Link::open(path, by)?;
                hello.usable().map_err(|why| Fail::Refused("protocol".into(), format!("{}: {why}", shown(path))))?;
                Ok(Conn::Socket(Box::new(link), hello))
            }
            Channel::Dash(t) => Ok(Conn::Dash(t.clone(), by)),
        }
    }
}

impl Conn {
    /// The socket's `info`, as it opened (the dash has none).
    pub fn hello(&self) -> Option<&Hello> {
        match self {
            Conn::Socket(_, h) => Some(h),
            Conn::Dash(..) => None,
        }
    }

    /// Which daemon it serves: the socket's `info`; the dash's `/api/info`.
    pub fn info(&mut self) -> Result<Info, Fail> {
        match self {
            Conn::Socket(_, h) => Ok(h.info()),
            Conn::Dash(t, by) => dash::get_json_by(t, "/api/info", Some(*by)),
        }
    }

    /// `method` with `params`, its result decoded. The dash takes the
    /// same: a `telemetry.*` method as its `/api/telemetry/*` path and
    /// query ([`dash_path`]), `config.get` and `config.set` as `/api/config`.
    pub fn call<T: DeserializeOwned>(&mut self, method: &str, params: &[(&str, Value)]) -> Result<T, Fail> {
        match self {
            Conn::Socket(link, _) => {
                let v = link.call(method, params)?;
                serde_json::from_value(v).map_err(|e| dash::undecodable(method, &e))
            }
            Conn::Dash(t, by) => {
                let text = match method {
                    "config.get" => dash::get(t, "/api/config", Some(*by))?,
                    "config.set" => {
                        let param = |k: &str| params.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
                        let (key, value) = (param("key").flatten().unwrap_or_default(), param("value").flatten());
                        dash::post_json(t, "/api/config", &dash::config_body(key, value))?
                    }
                    m if m.starts_with("telemetry.") => {
                        let path = dash_path(m, params);
                        let body = dash::get(t, &path, Some(*by))?;
                        return serde_json::from_str(&body).map_err(|e| dash::undecodable(&path, &e));
                    }
                    m => return Err(Fail::Bad(format!("{m}: synaps-dash's HTTP API has no such call"))),
                };
                serde_json::from_str(&text).map_err(|e| dash::undecodable(method, &e))
            }
        }
    }

    /// `config.get`: the daemon's config.
    pub fn config(&mut self) -> Result<ConfigSnapshot, Fail> {
        self.call("config.get", &[])
    }

    /// `config.set {key, value}` (`None` unsets): the config after it.
    pub fn config_set(&mut self, key: &str, value: Option<&str>) -> Result<ConfigSnapshot, Fail> {
        self.call("config.set", &[("key", key.into()), ("value", value.map_or(Value::Null, Value::from))])
    }
}

/// A `telemetry.*` method and its params as the dash's path and query:
/// `/api/telemetry/<name>?k=v&…`, in the params' order, strings
/// percent-encoded.
pub fn dash_path(method: &str, params: &[(&str, Value)]) -> String {
    let name = method.strip_prefix("telemetry.").unwrap_or(method);
    // A session is a path segment (`/api/telemetry/session/:id`).
    let seg = (name == "session").then(|| params.iter().find(|(k, _)| *k == "id")).flatten();
    if let Some((_, id)) = seg {
        let id = id.as_str().map_or_else(|| id.to_string(), str::to_string);
        return format!("/api/telemetry/session/{}", crate::usage::query_value(&id));
    }
    let q: Vec<String> = params
        .iter()
        .map(|(k, v)| match v {
            Value::String(s) => format!("{k}={}", crate::usage::query_value(s)),
            v => format!("{k}={v}"),
        })
        .collect();
    if q.is_empty() { format!("/api/telemetry/{name}") } else { format!("/api/telemetry/{name}?{}", q.join("&")) }
}

// ── the socket ────────────────────────────────────────────────────────────

/// One connection to the socket: requests sent one at a time, each read
/// to its reply line, all by one deadline.
#[cfg(unix)]
pub struct Link {
    stream: std::os::unix::net::UnixStream,
    /// Bytes read past the last reply line.
    got: Vec<u8>,
    next: u64,
    by: Instant,
    at: String,
    /// What ended it: after a reply it could not match to its request (or
    /// none, in time), the connection is out of step and asks nothing more.
    dead: Option<Box<Fail>>,
    /// Tests: the most the reply buffer ever held room for.
    #[cfg(test)]
    peak: usize,
}

/// Off Unix there is no socket: a find never names one ([`candidate`] is
/// only asked on Unix), and one given is unreachable.
#[cfg(not(unix))]
pub struct Link;

#[cfg(not(unix))]
impl Link {
    pub fn open(path: &Path, _by: Instant) -> Result<(Link, Hello), Fail> {
        Err(Fail::Unreachable(format!("{}: Unix sockets only", shown(path))))
    }

    fn open_at(path: &Path, by: Instant) -> Result<(Link, Hello), (Fail, bool)> {
        Self::open(path, by).map_err(|e| (e, true))
    }

    pub fn call(&mut self, _method: &str, _params: &[(&str, Value)]) -> Result<Value, Fail> {
        Err(Fail::Unreachable("Unix sockets only".into()))
    }
}

#[cfg(unix)]
impl Link {
    /// Connect, check the server is this user, and ask `info`, all by
    /// `by`: the connect too ([`connect_by`]), as a listener whose backlog
    /// is full holds a blocking one for as long as it lives.
    pub fn open(path: &Path, by: Instant) -> Result<(Link, Hello), Fail> {
        Self::open_at(path, by).map_err(|(e, _)| e)
    }

    /// [`Link::open`], and whether nothing was there: no socket file, or no
    /// listener on it.
    fn open_at(path: &Path, by: Instant) -> Result<(Link, Hello), (Fail, bool)> {
        use std::io::ErrorKind;
        let stream = connect_by(path, by).map_err(|e| {
            let nothing_there = matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused);
            (Fail::Unreachable(format!("{}: {}", shown(path), said_io(&e))), nothing_there)
        })?;
        // SAFETY: geteuid has no preconditions and cannot fail.
        Self::over(stream, path, unsafe { libc::geteuid() }, by)
    }

    /// [`Link::open_at`] over a connection to `path` made: its server
    /// checked to be `me` before a byte is sent, then `info`.
    fn over(stream: std::os::unix::net::UnixStream, path: &Path, me: u32, by: Instant) -> Result<(Link, Hello), (Fail, bool)> {
        let at = shown(path);
        same_user(&stream, path, me).map_err(|e| (Fail::Unreachable(format!("{at}: {e}")), false))?;
        let mut link = Link {
            stream,
            got: Vec::new(),
            next: 1,
            by,
            at: at.clone(),
            dead: None,
            #[cfg(test)]
            peak: 0,
        };
        let v = link.call("info", &[]).map_err(|e| (e, false))?;
        let hello = serde_json::from_value::<Hello>(v).map_err(|e| (dash::undecodable("info", &e), false))?;
        Ok((link, hello.bounded()))
    }

    /// One request, its reply's `result` (`Err`: its `error`, or no reply).
    /// A refusal leaves the connection as it was; anything else (no reply in
    /// time, a reply not its own) ends it ([`Link::dead`]).
    pub fn call(&mut self, method: &str, params: &[(&str, Value)]) -> Result<Value, Fail> {
        if let Some(e) = &self.dead {
            return Err((**e).clone());
        }
        let r = self.ask(method, params);
        if let Err(e) = &r
            && !matches!(e, Fail::Refused(..) | Fail::Starting(_))
        {
            self.dead = Some(Box::new(e.clone()));
        }
        r
    }

    /// Tests: the most the reply buffer held room for.
    #[cfg(test)]
    pub fn peak(&self) -> usize {
        self.peak
    }

    fn ask(&mut self, method: &str, params: &[(&str, Value)]) -> Result<Value, Fail> {
        use std::io::Write as _;
        let id = self.next;
        self.next += 1;
        let mut req = serde_json::json!({ "id": id, "method": method });
        if !params.is_empty() {
            req["params"] = Value::Object(params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect());
        }
        let mut line = req.to_string();
        line.push('\n');
        let left = self.left()?;
        self.stream.set_write_timeout(Some(left)).map_err(|e| self.gone(e))?;
        self.stream.write_all(line.as_bytes()).map_err(|e| self.gone(e))?;
        let reply = self.read_line()?;
        let v: Value = serde_json::from_slice(&reply).map_err(|e| dash::undecodable(method, &e))?;
        let bad = |why: &str| Err(Fail::Bad(format!("{method}: {why}")));
        // The envelope first: this request's id, or null (the server
        // refusing the connection's line, then closing it), and exactly one
        // of result and error; an error with its code.
        let (result, error) = (v.get("result"), v.get("error"));
        match v.get("id") {
            None => return bad("a reply without an id"),
            Some(Value::Null) if result.is_none() && error.is_some() => {}
            Some(Value::Null) => return bad("an id-null reply that is not an error"),
            Some(i) if i.as_u64() != Some(id) => return bad("a reply to another request"),
            Some(_) => {}
        }
        match (result, error) {
            (Some(r), None) => Ok(r.clone()),
            (None, Some(e)) => Err(refusal(e).unwrap_or_else(|| Fail::Bad(format!("{method}: an error without its code")))),
            _ => bad("a reply without exactly one of result and error"),
        }
    }

    /// The next reply line, without its newline (blank lines skipped). The
    /// buffer never holds, nor has room for, more than the cap and a
    /// `\r\n` ([`ROOM`]): each read takes at most the room left, the
    /// buffer grows by doubling up to that and no further, and a line that
    /// ends the buffer is handed on in it, not copied.
    fn read_line(&mut self) -> Result<Vec<u8>, Fail> {
        use std::io::Read as _;
        let over = || Fail::Bad(format!("a reply over {} MiB", MAX_REPLY >> 20));
        let mut from = 0;
        loop {
            if let Some(i) = self.got[from..].iter().position(|&b| b == b'\n') {
                let end = from + i;
                let mut line = if end + 1 == self.got.len() { std::mem::take(&mut self.got) } else { self.got.drain(..=end).collect() };
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if line.len() > MAX_REPLY {
                    return Err(over());
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    from = 0;
                    continue;
                }
                return Ok(line);
            }
            from = self.got.len();
            // No newline in the room a line has: over the cap.
            let room = ROOM.saturating_sub(self.got.len());
            if room == 0 {
                return Err(over());
            }
            let left = self.left()?;
            self.stream.set_read_timeout(Some(left)).map_err(|e| self.gone(e))?;
            let had = self.got.len();
            let want = had + room.min(64 << 10);
            if self.got.capacity() < want {
                let to = (self.got.capacity() * 2).clamp(want, ROOM);
                self.got.reserve_exact(to - had);
            }
            #[cfg(test)]
            {
                self.peak = self.peak.max(self.got.capacity());
            }
            self.got.resize(want, 0);
            let read = self.stream.read(&mut self.got[had..]);
            self.got.truncate(had + read.as_ref().map_or(0, |n| *n));
            match read {
                Ok(0) => return Err(Fail::Unreachable(format!("{}: closed before answering", self.at))),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(self.gone(e)),
            }
        }
    }

    /// The time left before the deadline, or the error that it is over.
    fn left(&self) -> Result<Duration, Fail> {
        self.by
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| Fail::Unreachable(format!("{}: timed out", self.at)))
    }

    fn gone(&self, e: std::io::Error) -> Fail {
        Fail::Unreachable(format!("{}: {}", self.at, said_io(&e)))
    }
}

/// An I/O error as a find says it (a deadline met: `timed out`).
#[cfg(unix)]
fn said_io(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "timed out".to_string(),
        _ => e.to_string(),
    }
}

/// A connection to the socket at `path`, made by `by` and never past it:
/// a nonblocking connect, tried again while the listener's backlog is full
/// (`EAGAIN`: a wedged server that never accepts), and waited on while it
/// is under way (`EINPROGRESS`, where a platform says so). A deadline
/// already past is met before anything is tried. Blocking once made (each
/// read and write has its own timeout, the time left).
#[cfg(unix)]
pub(crate) fn connect_by(path: &Path, by: Instant) -> std::io::Result<std::os::unix::net::UnixStream> {
    use std::io::{Error, ErrorKind};
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::OsStrExt as _;
    let left = || by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| Error::from(ErrorKind::TimedOut));
    left()?;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: plain data; all-zero is a valid sockaddr_un.
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(Error::new(ErrorKind::InvalidInput, "not a socket path (empty, too long, or a NUL in it)"));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (d, s) in addr.sun_path.iter_mut().zip(bytes) {
        *d = *s as libc::c_char;
    }
    let len = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    // SAFETY: socket(2) with constant arguments.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: a new descriptor no one else owns; closed with this.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let raw = fd.as_raw_fd();
    // SAFETY: fcntl(2) on a descriptor this owns.
    let set = unsafe {
        libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) == 0 && {
            let flags = libc::fcntl(raw, libc::F_GETFL);
            flags >= 0 && libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
        }
    };
    if !set {
        return Err(Error::last_os_error());
    }
    loop {
        // SAFETY: `addr` is a sockaddr_un of at least `len` bytes.
        if unsafe { libc::connect(raw, (&raw const addr).cast(), len) } == 0 {
            break;
        }
        let e = Error::last_os_error();
        match e.raw_os_error() {
            // The backlog full: room again, by `by`.
            Some(libc::EAGAIN) => std::thread::sleep(left()?.min(Duration::from_millis(10))),
            Some(libc::EINPROGRESS | libc::EINTR | libc::EALREADY) => {
                writable_by(raw, by)?;
                let mut err: libc::c_int = 0;
                let mut n = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
                // SAFETY: SO_ERROR into a c_int of `n` bytes.
                let r = unsafe { libc::getsockopt(raw, libc::SOL_SOCKET, libc::SO_ERROR, (&raw mut err).cast(), &mut n) };
                if r != 0 {
                    return Err(Error::last_os_error());
                }
                if err != 0 {
                    return Err(Error::from_raw_os_error(err));
                }
                break;
            }
            _ => return Err(e),
        }
    }
    let s = std::os::unix::net::UnixStream::from(fd);
    s.set_nonblocking(false)?;
    Ok(s)
}

/// `fd` writable (its connect done), by `by`.
#[cfg(unix)]
fn writable_by(fd: std::os::fd::RawFd, by: Instant) -> std::io::Result<()> {
    loop {
        let left = by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or(std::io::ErrorKind::TimedOut)?;
        let mut p = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
        let ms = left.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        // SAFETY: one pollfd, as told.
        match unsafe { libc::poll(&mut p, 1, ms) } {
            n if n > 0 => return Ok(()),
            0 => {}
            _ => {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
        }
    }
}

/// An `error` object as a [`Fail`]: `unavailable` (telemetry off or
/// starting) as [`Fail::Starting`], any other code as [`Fail::Refused`].
/// Its code a short plain word, its message (if any) a string, shown as
/// the server's words on one bounded line ([`dash::said`]); else `None`.
#[cfg(unix)]
fn refusal(e: &Value) -> Option<Fail> {
    let code = e
        .get("code")?
        .as_str()
        .filter(|c| !c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')))?;
    let message = match e.get("message") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(m)) => dash::said(m),
        Some(_) => return None,
    };
    Some(match code {
        "unavailable" => Fail::Starting(message),
        _ if message.is_empty() => Fail::Refused(code.into(), code.into()),
        _ => Fail::Refused(code.into(), message),
    })
}

/// The server is this user (`SO_PEERCRED`), as the daemon client checks
/// `daemon.sock`'s: the run dir's 0700 does not hold under a
/// `SYNAPS_RUNTIME_DIR` that is shared. Elsewhere on Unix, the socket
/// file's owner.
#[cfg(unix)]
fn same_user(s: &std::os::unix::net::UnixStream, path: &Path, me: u32) -> Result<(), String> {
    let server = peer_uid(s, path).map_err(|e| format!("whose socket it is is unknown ({e})"))?;
    if server != me {
        return Err(format!("served by uid {server}, not this user (uid {me}); refused"));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(s: &std::os::unix::net::UnixStream, _path: &Path) -> std::io::Result<u32> {
    use std::os::fd::AsRawFd as _;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a connected socket's fd, and `cred` and `len` sized for
    // SO_PEERCRED's `ucred`.
    let r = unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) };
    if r == 0 { Ok(cred.uid) } else { Err(std::io::Error::last_os_error()) }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn peer_uid(_s: &std::os::unix::net::UnixStream, path: &Path) -> std::io::Result<u32> {
    use std::os::unix::fs::MetadataExt as _;
    Ok(std::fs::metadata(path)?.uid())
}

#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod tests;

/// A fake synaps-telemetry socket for the tests: `info` (the test's
/// [`Hello`]), `config.get`/`config.set` over a config of its own, and
/// every `telemetry.*` answered from the demo's store
/// (`fixtures/usage/<host or all>.json`). It keeps each request it took.
#[cfg(all(test, unix))]
pub(crate) mod fake {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    pub struct Server {
        pub path: PathBuf,
        dir: PathBuf,
        state: Arc<Mutex<Served>>,
    }

    #[derive(Default)]
    pub struct Served {
        pub hello: Value,
        pub values: serde_json::Map<String, Value>,
        /// `config.set`'s refusal (code, message), while set.
        pub refuse: Option<(String, String)>,
        /// `config.get`'s reply in place of the config, while set: its
        /// `error` (a refusal) or a `result` that is not a config.
        pub get: Option<Value>,
        /// Every request: its method and params.
        pub asked: Vec<(String, Value)>,
        /// Connections taken.
        pub conns: usize,
    }

    /// `info` for a daemon `pid` (`profile`, `version`), writes `on`.
    pub fn hello(pid: u32, profile: Option<&str>, version: &str, config_set: &str) -> Value {
        json!({
            "service": "synaps-telemetry", "protocol": 1, "version": "0.2.0",
            "daemon": {"pid": pid, "profile": profile, "daemon_version": version, "protocol_version": 3},
            "telemetry": {"enabled": true, "why": null}, "config_set": config_set,
            "limits": {"max_response_bytes": 4194304}, "methods": ["info", "config.get", "config.set"]
        })
    }

    fn fixture(host: &str) -> Value {
        let text = match host {
            "avante" => include_str!("../fixtures/usage/avante.json"),
            "bella" => include_str!("../fixtures/usage/bella.json"),
            "jade" => include_str!("../fixtures/usage/jade.json"),
            "unknown" => include_str!("../fixtures/usage/unknown.json"),
            _ => include_str!("../fixtures/usage/all.json"),
        };
        serde_json::from_str(text).expect("a fixture")
    }

    /// The section of the demo's store `method` with `params` asks for.
    pub fn section(method: &str, params: &Value) -> Value {
        let host = params.get("host").and_then(Value::as_str).unwrap_or("all");
        let key = match (method, params.get("group").and_then(Value::as_str)) {
            ("telemetry.spend", Some(g)) => format!("spend_{g}"),
            ("telemetry.spend", None) => "spend_model".into(),
            ("telemetry.sessions", _) => "sessions_by_cost".into(),
            (m, _) => m.trim_start_matches("telemetry.").to_string(),
        };
        fixture(host)[key].clone()
    }

    impl Server {
        pub fn new(name: &str, hello: Value, values: Value) -> Server {
            let dir = std::env::temp_dir().join(format!("sd-tel-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a dir");
            let path = dir.join("synaps-telemetry.sock");
            let l = UnixListener::bind(&path).expect("a socket");
            let state =
                Arc::new(Mutex::new(Served { hello, values: values.as_object().cloned().unwrap_or_default(), ..Default::default() }));
            let s = state.clone();
            std::thread::spawn(move || {
                for conn in l.incoming() {
                    let Ok(conn) = conn else { return };
                    s.lock().unwrap().conns += 1;
                    let s = s.clone();
                    std::thread::spawn(move || serve(conn, &s));
                }
            });
            Server { path, dir, state }
        }

        pub fn with<R>(&self, f: impl FnOnce(&mut Served) -> R) -> R {
            f(&mut self.state.lock().unwrap())
        }

        /// The methods asked, in order.
        pub fn methods(&self) -> Vec<String> {
            self.with(|s| s.asked.iter().map(|(m, _)| m.clone()).collect())
        }

        /// What `config.set` carried, in order.
        pub fn sets(&self) -> Vec<Value> {
            self.with(|s| s.asked.iter().filter(|(m, _)| m == "config.set").map(|(_, p)| p.clone()).collect())
        }

        pub fn holds(&self, key: &str) -> Value {
            self.with(|s| s.values.get(key).cloned().unwrap_or(Value::Null))
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn config(s: &Served) -> Value {
        json!({"profile": null, "path": "~/.synaps-cli/config", "writePath": "~/.synaps-cli/config", "writable": true,
               "values": s.values, "pending": [], "reloadCmd": "synaps daemon reload", "idleExitRunning": null,
               "plugins": [], "providers": []})
    }

    fn serve(conn: std::os::unix::net::UnixStream, state: &Mutex<Served>) -> Option<()> {
        let mut r = std::io::BufReader::new(conn.try_clone().ok()?);
        let mut w = conn;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).ok()? == 0 {
                return Some(());
            }
            let req: Value = serde_json::from_str(line.trim()).ok()?;
            let (id, method) = (req["id"].clone(), req["method"].as_str().unwrap_or_default().to_string());
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let reply = {
                let mut s = state.lock().unwrap();
                s.asked.push((method.clone(), params.clone()));
                let refused = |code: &str, message: &str| json!({"id": id, "error": {"code": code, "message": message}});
                match method.as_str() {
                    "info" => json!({"id": id, "result": s.hello}),
                    "config.get" => match s.get.clone() {
                        Some(Value::Object(mut reply)) => {
                            reply.insert("id".into(), id);
                            Value::Object(reply)
                        }
                        _ => json!({"id": id, "result": config(&s)}),
                    },
                    "config.set" => match s.refuse.clone() {
                        Some((code, message)) => refused(&code, &message),
                        None if s.hello["config_set"] != "on" => refused("config_set_off", "config.set is off"),
                        None => {
                            let key = params["key"].as_str().unwrap_or_default().to_string();
                            s.values.insert(key, params["value"].clone());
                            json!({"id": id, "result": config(&s)})
                        }
                    },
                    m if m.starts_with("telemetry.") => json!({"id": id, "result": section(m, &params)}),
                    _ => refused("unknown_method", "no such method"),
                }
            };
            writeln!(w, "{reply}").ok()?;
        }
    }

    /// A fake HTTP dash (synaps-dash's old API) on loopback, over a store
    /// of its own: every `/api/telemetry/*` answered from jade's demo store
    /// whatever its host, its summary's spend today `today`. Told apart
    /// from the socket's (every host's) by both.
    pub fn http(today: f64) -> crate::dash::Target {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = l.local_addr().expect("its port").port();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(conn) = conn else { return };
                std::thread::spawn(move || http_answer(conn, today));
            }
        });
        crate::dash::Target::parse(&format!("http://127.0.0.1:{port}/?token=ab")).expect("a URL")
    }

    fn http_answer(conn: std::net::TcpStream, today: f64) -> Option<()> {
        let mut r = std::io::BufReader::new(conn.try_clone().ok()?);
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).ok()? == 0 || h.trim().is_empty() {
                break;
            }
        }
        let path = line.split_whitespace().nth(1)?;
        let name = path.trim_start_matches("/api/telemetry/").split('?').next()?;
        let mut body = section(&format!("telemetry.{name}"), &json!({"host": "jade"}));
        if name == "summary" {
            body["now"]["spend_today"] = json!(today);
        }
        let body = body.to_string();
        let mut w = conn;
        write!(w, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()
    }

    /// A path no server listens on (its dir is gone with the guard).
    pub fn nowhere(name: &str) -> (PathBuf, impl Drop) {
        struct Gone(PathBuf);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("sd-tel-none-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a dir");
        (dir.join("synaps-telemetry.sock"), Gone(dir))
    }
}
