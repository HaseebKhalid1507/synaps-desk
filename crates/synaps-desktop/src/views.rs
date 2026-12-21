//! Settings and Usage as tabs of the centre pane (`usage-design/spec.md`
//! section 1): the gear at the foot of the sessions rail and its menu, the
//! keys that open them, the cached panes they draw in ([`ViewPane`]), and
//! the one channel both read, the daemon's synaps-dash: its socket
//! ([`crate::telemetry`]), else (until every host runs it) its HTTP API
//! ([`crate::dash`]). Found, asked and polled here, off the UI thread. A
//! view draws when an answer changes what it shows, on a filter or value
//! change, and under the pointer; nothing animates.
//!
//! Config is written only when every link is proven ([`DashUi::config_gate`]).
//! Over the socket: it says it serves this daemon (`info`'s pid, profile and
//! version are the `Welcome`'s), and that daemon's config lets it write
//! (`info.config_set`), here or forwarded. Over the HTTP dash: the daemon
//! is on this machine by one rule for every launch ([`locality`]), the dash
//! came from that daemon's own URL file, and it says it serves that daemon
//! (`/api/info`'s pid and profile). Anything unproven is read-only, with
//! the reason shown.

use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::Endpoint;
use synaps_client::discovery::DaemonInfo;

use crate::app::{AppView, OpenSettings, OpenUsage, display, mono};
use crate::dash::{self, ConfigSnapshot, Fail, Info, Source, Target};
use crate::model::{ConnState, Daemon};
use crate::settings_view::Write;
use crate::tabs::Kind;
use crate::telemetry::{self, Channel, Found, Hello};
use crate::theme::Palette;
use crate::usage::{self, Board, Range, Raw};

/// The rail's foot (gear, today's spend).
pub(crate) const FOOT: f32 = 36.;
/// Usage asks again this often while its tab is on screen; the rail's
/// spend today, this often whatever is on screen (not while the window is
/// in the background).
const POLL: Duration = Duration::from_secs(60);
/// A whole Usage load's deadline (each request has its own,
/// [`dash::REQUEST`]).
const LOAD: Duration = Duration::from_secs(45);

/// How this window reached its daemon.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    /// The endpoint the client connects to (`--socket`, `--profile`, the
    /// default daemon). Resolved again at each check: a registry entry can
    /// appear after launch.
    pub endpoint: Option<Endpoint>,
    /// `--dash URL|FILE` (never a token: [`dash::flag_target`]).
    pub dash_flag: Option<String>,
    /// `--telemetry-socket PATH`.
    pub telemetry_flag: Option<String>,
    /// `--control-socket PATH`: app control's relay (§1.3).
    pub control_flag: Option<String>,
}

/// Is the daemon on this machine? One rule for every launch (`--profile`,
/// `$SYNAPS_PROFILE`, the default daemon, `--socket`): exactly one registry
/// entry in this machine's run dir has the `Welcome`'s pid, and it names
/// the socket this window resolves to and the `Welcome`'s profile and
/// version; and that pid is a daemon process here (`daemon_here`). A
/// forward at the conventional path, an empty or stale registry, an
/// unknown pid, two entries for one pid (one is stale): not proven. `Err`:
/// why, in one line.
pub fn locality(
    resolved: Option<&Path>,
    registry: &[DaemonInfo],
    daemon: &Daemon,
    daemon_here: impl Fn(u32) -> bool,
) -> Result<(), String> {
    let pid = daemon.pid;
    if pid == 0 {
        return Err("the daemon did not say its pid".into());
    }
    let Some(socket) = resolved else { return Err("no socket to check".into()) };
    let entry = match registry.iter().filter(|d| d.pid == pid).collect::<Vec<_>>()[..] {
        [] => return Err(format!("no registry entry on this machine has its pid {pid}")),
        [e] => e,
        ref many => return Err(format!("{} registry entries on this machine claim pid {pid} (one is stale)", many.len())),
    };
    if !same_path(&entry.socket_path(), socket) {
        return Err(format!("this machine's registry entry for pid {pid} names another socket"));
    }
    if !dash::same_profile(entry.profile.as_deref(), daemon.profile.as_deref()) {
        return Err(format!(
            "this machine's registry entry for pid {pid} is profile {}, the daemon says {}",
            dash::profile_name(entry.profile.as_deref()),
            dash::profile_name(daemon.profile.as_deref())
        ));
    }
    if entry.daemon_version != daemon.version {
        return Err(format!(
            "this machine's registry entry for pid {pid} is version {}, the daemon says {}",
            if entry.daemon_version.is_empty() { "unknown" } else { &entry.daemon_version },
            daemon.version
        ));
    }
    if !daemon_here(pid) {
        return Err(format!("pid {pid} is not a daemon process on this machine"));
    }
    Ok(())
}

/// [`locality`] of the daemon `daemon` for this window's endpoint, now
/// (blocking: it reads the run dir and `/proc`).
pub(crate) fn daemon_here(launch: &Launch, daemon: &Daemon) -> Result<(), String> {
    let socket = launch.endpoint.as_ref().map(Endpoint::resolve);
    locality(socket.as_deref(), &synaps_client::discovery::list_in(&synaps_client::discovery::run_dir()), daemon, daemon_process)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || canon(a) == canon(b)
}

/// `pid` runs `… daemon …` here, as the dash checks its own parent. Off
/// Linux there is no cheap way to ask (and no dash: it needs `/proc`).
pub fn daemon_process(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.split(|&b| b == 0).any(|a| a == b"daemon"))
    } else {
        true
    }
}

/// The dash as last asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Answer {
    #[default]
    Unknown,
    Up,
    Down(Fail),
}

/// Config requests in order (one channel, many clicks): one write in
/// flight, the latest value per key queued behind it, each request stamped
/// and a reply older than one already applied dropped, no read while a
/// write is out. Queued writes whose gate closed wait, nothing out, for a
/// read to prove it again ([`ConfigOrder::park`]).
#[derive(Default)]
pub(crate) struct ConfigOrder {
    seq: u64,
    seen: u64,
    writing: Option<&'static str>,
    /// The latest value per key, reserved once to [`ConfigOrder::QUEUE`]
    /// (the writable keys).
    queued: Vec<Queued>,
}

/// A queued daemon write: its key and the latest value (`None` unsets).
type Queued = (&'static str, Option<Box<str>>);

/// PLAN §3.6 Part 2, the daemon write queue: 32 B an entry, plus its value.
const _: () = assert!(std::mem::size_of::<Queued>() == 32);

/// A write to send: its stamp, key and value (`None` unsets).
pub(crate) type Send = (u64, &'static str, Option<String>);

impl ConfigOrder {
    pub(crate) const QUEUE: usize = 22;

    /// A write: `Some` to send now, `None` queued (replacing an older
    /// value for its key).
    pub fn write(&mut self, key: &'static str, value: Option<String>) -> Option<Send> {
        if self.writing.is_some() || !self.queued.is_empty() {
            if self.queued.capacity() == 0 {
                self.queued.reserve_exact(Self::QUEUE);
            }
            self.queued.retain(|q| q.0 != key);
            self.queued.push((key, value.map(String::into_boxed_str)));
            return None;
        }
        self.writing = Some(key);
        self.seq += 1;
        Some((self.seq, key, value))
    }

    /// A read's stamp; `None` while a write is out (its reply is newer).
    pub fn read(&mut self) -> Option<u64> {
        if self.writing.is_some() {
            return None;
        }
        self.seq += 1;
        Some(self.seq)
    }

    /// A reply stamped `seq` landed: apply it (it is the newest yet)?
    pub fn fresh(&mut self, seq: u64) -> bool {
        let fresh = seq > self.seen;
        self.seen = self.seen.max(seq);
        fresh
    }

    /// The write out was answered: whether a newer value for its key is
    /// queued (its row stays "sending"), and the next write to send.
    pub fn written(&mut self) -> (bool, Option<Send>) {
        let key = self.writing.take();
        let newer = key.is_some_and(|k| self.queued.iter().any(|q| q.0 == k));
        (newer, self.resume())
    }

    /// The bytes it holds: its queue's reserve and values.
    #[cfg(test)]
    pub(crate) fn retained(&self) -> usize {
        self.queued.capacity() * std::mem::size_of::<Queued>()
            + self.queued.iter().map(|q| q.1.as_ref().map_or(0, |v| v.len())).sum::<usize>()
    }

    /// Tests: the queue filled directly, behind a write out.
    #[cfg(test)]
    pub(crate) fn fill(&mut self, keys: &[&'static str], value: &str) {
        self.writing = self.writing.or(Some("model"));
        for k in keys {
            let _ = self.write(k, Some(value.to_string()));
        }
    }

    /// Another dash or daemon: every reply on its way is stale and the
    /// queue goes; the write out still ends with [`ConfigOrder::written`].
    pub fn reset(&mut self) {
        self.seen = self.seq;
        self.queued.clear();
    }

    /// The write just taken could not be sent: nothing is out, and what
    /// waited goes (its keys).
    pub fn abandon(&mut self) -> Vec<&'static str> {
        self.writing = None;
        self.queued.drain(..).map(|q| q.0).collect()
    }

    /// The write just taken ([`ConfigOrder::written`]) is not sent yet: it
    /// waits first in the queue, nothing out (a read may go), until
    /// [`ConfigOrder::resume`] or [`ConfigOrder::abandon`].
    pub fn park(&mut self, (_, key, value): Send) {
        self.writing = None;
        self.queued.insert(0, (key, value.map(String::into_boxed_str)));
    }

    /// Writes wait, parked: none is out.
    pub fn parked(&self) -> bool {
        self.writing.is_none() && !self.queued.is_empty()
    }

    /// What waits goes on, nothing out: the first to send.
    pub fn resume(&mut self) -> Option<Send> {
        if !self.parked() {
            return None;
        }
        let (k, v) = self.queued.remove(0);
        self.writing = Some(k);
        self.seq += 1;
        Some((self.seq, k, v.map(String::from)))
    }

    /// What waits to be sent, in order.
    pub fn waiting(&self) -> impl Iterator<Item = (&'static str, Option<&str>)> {
        self.queued.iter().map(|(k, v)| (*k, v.as_deref()))
    }

    #[cfg(test)]
    pub fn writing(&self) -> bool {
        self.writing.is_some()
    }
}

/// The dash channel's state.
#[derive(Default)]
pub(crate) struct DashUi {
    pub launch: Launch,
    /// Its socket, as the last find asked it (`None`: nowhere to look;
    /// `Err`: why it is not used). `Ok`: the channel, and [`DashUi::found`]
    /// is not looked for.
    pub telemetry: Option<Result<Found, String>>,
    /// Its HTTP API, where no socket answers (`None`: nowhere to look;
    /// `Err`: a URL that is not one).
    pub found: Option<Result<(Target, Source), String>>,
    pub answer: Answer,
    pub config: Option<ConfigSnapshot>,
    /// Whose `config` is: what its read's `info` (`/api/info`), or over the
    /// socket its write's own connection, said it serves (`Err`: it did
    /// not say). The two change together only ([`DashUi::own`],
    /// [`DashUi::disown`]): never by a later connection (Shady #135 R2),
    /// nor by a read that got no config (R3). Another daemon's config is
    /// never relabelled.
    pub serves: Option<Result<Info, String>>,
    /// The last read got no config (refused, or not a config): why, as the
    /// gate says it. Read again each poll ([`AppView::ask_today`]).
    unread: Option<String>,
    /// What the socket's newest connection said it serves (a read's, a
    /// write's or the rail's `info`), and that connection's stamp
    /// ([`AppView::hello_stamp`]): an older one's never overrides it. Where
    /// it names another daemon than this one, the config is not this
    /// one's ([`DashUi::whose`]); where it differs from `serves`, the
    /// config is read again.
    said: Option<Result<Info, String>>,
    said_at: u64,
    hellos: u64,
    /// The daemon is on this machine ([`locality`]; `Err`: why not; `None`:
    /// not connected, or not checked yet).
    pub local: Option<Result<(), String>>,
    /// The socket the endpoint resolved to at the last check.
    pub socket: Option<PathBuf>,
    /// `summary.now.spend_today`, all hosts (the rail's foot).
    pub today: Option<f64>,
    /// The `daemon_gen` the channel was found for, and the last one a
    /// `Welcome` started a find for (once per daemon, however it went).
    found_gen: Option<u64>,
    welcomed: Option<u64>,
    /// The daemon (pid, profile, version) a find last found the socket
    /// answering for: from then on, for that daemon, the HTTP dash never
    /// stands in for it ([`telemetry::stands_in`]), however often its
    /// control connection drops and comes back (each a new `daemon_gen`);
    /// another daemon starts afresh (Shady #135 R2).
    answered: Option<Daemon>,
    finding: bool,
    /// The find under way is a poll's second look at a socket not used
    /// ([`AppView::dash_tick`]): Settings' config is not read again for it
    /// unless the channel moved.
    rechecking: bool,
    /// Asked for while a find ran (it runs again after this one).
    refind: bool,
    /// A 401 started a find for the new token; cleared by an answer.
    token_refound: bool,
    /// Asked for while a find, a read or a write ran: done after it.
    want_config: bool,
    want_usage: bool,
    /// Settings' REFERENCE values asked for while the daemon was not proven
    /// here (not known yet, or a check that failed): read as a find says
    /// ([`AppView::dash_found`]).
    want_reference: bool,
    config_asking: bool,
    /// Bumped as the channel moves (another store): what was asked of the
    /// one before is not this one's.
    epoch: u64,
    /// The rail's poll out: its token, and the source it asked (`epoch`,
    /// `daemon_gen`). Only that poll clears it.
    today_out: Option<(u64, (u64, u64))>,
    today_next: u64,
    pub order: ConfigOrder,
    /// Settings' and Usage's holds ([`hold`]): each moves on as its view
    /// lets go of what it showed.
    holds: [u64; 2],
    /// Finds started (the tests': an `--offline` view never probes).
    #[cfg(test)]
    pub finds: u32,
    /// Tests: Settings' REFERENCE reads started outside a find.
    #[cfg(test)]
    pub reference_reads: u32,
    /// A poll fell while the window was in the background: done on return.
    missed_tick: bool,
    pub poll: Option<Task<()>>,
    /// Tests: while up (`Some`), the replies as they land, held at the
    /// gate until [`AppView::let_through`].
    #[cfg(test)]
    pub gate: Option<Vec<Landing>>,
    /// Tests: the rail's poll held at the gate too (else it lands as it
    /// comes, as the gate's other tests count on).
    #[cfg(test)]
    pub gate_rail: bool,
    /// Tests: this machine's Synaps folder, the daemon's, and with it a
    /// synthetic view's finds run: the daemon found here, the channel as it
    /// is, its config read there.
    #[cfg(test)]
    pub base: Option<PathBuf>,
    /// Tests: with [`DashUi::base`], what a synthetic view's find sees in
    /// place of the channel as it is: the dash `discover` finds, and the
    /// socket a candidate names (asked `info` as a real find asks it).
    #[cfg(test)]
    pub sees: Option<Sees>,
}

/// Tests: what a synthetic view's find sees ([`DashUi::sees`]).
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Sees {
    pub dash: Option<Result<(Target, Source), String>>,
    pub socket: Option<(PathBuf, telemetry::Via)>,
}

/// Settings' or Usage's place in [`DashUi::holds`]. What a view shows is
/// asked for under its hold, the view open on screen as it is asked
/// ([`AppView::ticket`]); a reply landing after the view let go of what it
/// showed (folded out of sight, its pane closed: [`AppView::view_shown`])
/// is dropped, whatever is on screen by then.
const fn hold(kind: Kind) -> usize {
    match kind {
        Kind::Usage => 1,
        _ => 0,
    }
}

/// Tests: a reply held at [`DashUi::gate`].
#[cfg(test)]
pub(crate) type Landing = Box<dyn FnOnce(&mut AppView, &mut Context<AppView>)>;

impl DashUi {
    /// Tests: the channel as found for daemon `generation` (a synthetic
    /// view never probes).
    #[cfg(test)]
    pub fn found_now(&mut self, generation: u64) {
        self.found_gen = Some(generation);
    }

    /// Tests: a config read (`asking`) or a find under way, as if one ran;
    /// neither, what waited on them dropped.
    #[cfg(test)]
    pub fn under_way(&mut self, asking: bool, finding: bool) {
        (self.config_asking, self.finding) = (asking, finding);
        if !asking && !finding {
            self.want_config = false;
        }
    }

    /// Tests: a config read waits to run.
    #[cfg(test)]
    pub fn wants_config(&self) -> bool {
        self.want_config
    }

    /// Tests: `kind`'s hold set to `at`.
    #[cfg(test)]
    pub fn hold_at(&mut self, kind: Kind, at: u64) {
        self.holds[hold(kind)] = at;
    }

    /// `kind`'s view let go of what it showed: what was asked for under its
    /// hold drops as it lands. A hold is only compared for equality: it
    /// wraps (it would alias a ticket after 2^64 releases).
    fn release(&mut self, kind: Kind) {
        let h = &mut self.holds[hold(kind)];
        *h = h.wrapping_add(1);
    }

    /// The socket the last find chose, and its `info`.
    pub fn socket(&self) -> Option<&Found> {
        self.telemetry.as_ref().and_then(|r| r.as_ref().ok())
    }

    /// Where the store and config are asked: the socket, else the dash.
    pub fn channel(&self) -> Option<Channel> {
        if let Some(f) = self.socket() {
            return Some(f.channel());
        }
        match &self.found {
            Some(Ok((t, _))) => Some(Channel::Dash(t.clone())),
            _ => None,
        }
    }

    /// The HTTP dash standing in for its socket ([`telemetry::stands_in`]):
    /// where the numbers come from, and why not the socket, as the rail and
    /// Usage say it where they show them.
    pub fn stand_in(&self) -> Option<String> {
        match (&self.telemetry, &self.found) {
            (Some(Err(why)), Some(Ok((_, src)))) => Some(format!("synaps-dash's HTTP API ({}), not its socket: {why}", src.describe())),
            _ => None,
        }
    }

    /// No channel: why, as Usage says it.
    pub fn no_channel(&self) -> String {
        match (&self.found, &self.telemetry) {
            (Some(Err(e)), _) => e.clone(),
            (None, Some(Err(e))) => format!("synaps-dash is not reachable: {e}"),
            _ => "synaps-dash is not reachable: no socket or URL for it".into(),
        }
    }

    pub fn source(&self) -> Option<&Source> {
        match &self.found {
            Some(Ok((_, s))) => Some(s),
            _ => None,
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self.local, Some(Ok(())))
    }

    /// May CONFIG be written to the daemon `daemon` (its `Welcome`'s pid
    /// and profile)? Only when every link is proven: the daemon is on this
    /// machine, the dash is that daemon's own (its URL file, and
    /// `/api/info` names that pid and profile), it answers, and it can lock
    /// the file. `Err`: the first link that is not, in one line.
    pub fn config_gate(&self, daemon: Option<(u32, Option<&str>)>) -> Result<(), String> {
        self.gate_on(daemon, self.whose(daemon), self.config.as_ref(), self.socket().map(|f| &f.hello))
    }

    /// A reply that got a config (a read's, a write's): it and whose it is
    /// (`owner`), as one. Nothing else sets either.
    fn own(&mut self, owner: Result<Info, String>, config: ConfigSnapshot) {
        (self.serves, self.config, self.unread) = (Some(owner), Some(config), None);
    }

    /// No config is proven anyone's: neither it nor whose it is is kept
    /// (Shady #135 R3: a read that got none never leaves an old config
    /// under a new owner, nor under its old one). `unread`: the read that
    /// got none, why.
    fn disown(&mut self, unread: Option<String>) {
        (self.serves, self.config, self.unread) = (None, None, unread);
    }

    /// The gate's word where no config is held: why the last read got
    /// none, else `waiting`.
    fn unread_or(&self, waiting: &str) -> String {
        self.unread.clone().unwrap_or_else(|| waiting.into())
    }

    /// The last read got no config ([`DashUi::unread`]).
    pub(crate) fn unread(&self) -> bool {
        self.unread.is_some()
    }

    /// The socket's newest connection said another daemon than the config
    /// read did ([`DashUi::said`]): that config is not proven this
    /// daemon's now, and is read again.
    pub(crate) fn said_otherwise(&self) -> bool {
        self.serves.is_some() && self.said.is_some() && self.said != self.serves
    }

    /// Whose the config is, for this daemon (`daemon`): its read's `info`
    /// (`serves`), unless the socket's newest connection names another
    /// daemon than this one; then that one. `None`: no read says.
    fn whose(&self, daemon: Option<(u32, Option<&str>)>) -> Option<&Result<Info, String>> {
        let owner = self.serves.as_ref()?;
        let this = |r: &Result<Info, String>| matches!((r, daemon), (Ok(i), Some((pid, profile))) if i.serves(pid, profile));
        match &self.said {
            Some(s) if !this(s) => Some(s),
            _ => Some(owner),
        }
    }

    /// What the dash serves as Settings says it, a read held: the socket's
    /// newest word, else the read's.
    pub fn serving(&self) -> Option<&Result<Info, String>> {
        self.serves.as_ref().map(|owner| self.said.as_ref().unwrap_or(owner))
    }

    /// [`DashUi::config_gate`] on what `info` or `/api/info` said
    /// (`serves`), the config read (`config`) and, over the socket, its
    /// `info` (`hello`): a reply's own, shown or not.
    fn gate_on(
        &self,
        daemon: Option<(u32, Option<&str>)>,
        serves: Option<&Result<Info, String>>,
        config: Option<&ConfigSnapshot>,
        hello: Option<&Hello>,
    ) -> Result<(), String> {
        let Some((pid, profile)) = daemon else { return Err("not connected to a daemon".into()) };
        if let Some(found) = self.socket() {
            return self.socket_gate((pid, profile), serves, config, hello.unwrap_or(&found.hello));
        }
        match &self.local {
            None => return Err("checking where the daemon runs".into()),
            Some(Err(why)) => return Err(format!("the daemon is not provably on this machine: {why}")),
            Some(Ok(())) => {}
        }
        match &self.found {
            Some(Ok((_, Source::UrlFile(_)))) => {}
            Some(Ok((_, src))) => return Err(format!("the dash is {}, not this daemon's own", src.describe())),
            _ => return Err("this daemon has no synaps-dash".into()),
        }
        match serves {
            None => return Err(self.unread_or("asking the dash which daemon it serves")),
            Some(Err(e)) => return Err(format!("the dash did not say which daemon it serves: {e}")),
            Some(Ok(i)) if !i.serves(pid, profile) => {
                return Err(format!(
                    "the dash serves pid {} ({}), not this daemon's pid {pid} ({})",
                    i.pid,
                    dash::profile_name(i.profile.as_deref()),
                    dash::profile_name(profile),
                ));
            }
            Some(Ok(_)) => {}
        }
        if self.answer != Answer::Up {
            return Err("synaps-dash is not answering".into());
        }
        match config {
            None => Err(self.unread_or("the config is not read yet")),
            Some(c) if !c.writable => Err("synaps-dash cannot lock the file".into()),
            Some(_) => Ok(()),
        }
    }

    /// [`DashUi::gate_on`] over the socket: it serves this daemon (pid,
    /// profile; its version, [`Hello::serving`]), it answers, the daemon's
    /// config lets it write, and it can lock the file. Where the daemon
    /// runs is not asked: the socket says which daemon it serves, here or
    /// forwarded, and its config is that daemon's say-so.
    fn socket_gate(
        &self,
        (pid, profile): (u32, Option<&str>),
        serves: Option<&Result<Info, String>>,
        config: Option<&ConfigSnapshot>,
        hello: &Hello,
    ) -> Result<(), String> {
        match serves {
            None => return Err(self.unread_or("asking synaps-dash which daemon it serves")),
            Some(Err(e)) => return Err(e.clone()),
            Some(Ok(i)) if !i.serves(pid, profile) => {
                return Err(format!(
                    "synaps-dash's socket serves pid {} ({}), not this daemon's pid {pid} ({})",
                    i.pid,
                    dash::profile_name(i.profile.as_deref()),
                    dash::profile_name(profile),
                ));
            }
            Some(Ok(_)) => {}
        }
        if self.answer != Answer::Up {
            return Err("synaps-dash is not answering".into());
        }
        if !hello.writes() {
            return Err(telemetry::WRITES_OFF.into());
        }
        match config {
            None => Err(self.unread_or("the config is not read yet")),
            Some(c) if !c.writable => Err("synaps-dash cannot lock the file".into()),
            Some(_) => Ok(()),
        }
    }
}

impl DashUi {
    /// The dash's config as this daemon's: only when `/api/info` names its
    /// pid and profile (`daemon`, from its `Welcome`). Another daemon's
    /// values (avante's dash read for a forwarded jade) are never shown as
    /// this one's.
    pub fn config_of(&self, daemon: Option<(u32, Option<&str>)>) -> Option<&ConfigSnapshot> {
        let (pid, profile) = daemon?;
        match self.whose(daemon) {
            Some(Ok(i)) if i.serves(pid, profile) => self.config.as_ref(),
            _ => None,
        }
    }

    /// A config was read but is not this daemon's ([`DashUi::config_of`]):
    /// whose it is, in one line.
    pub fn config_foreign(&self, daemon: Option<(u32, Option<&str>)>) -> Option<String> {
        daemon?;
        if self.config.is_none() || self.config_of(daemon).is_some() {
            return None;
        }
        Some(match self.whose(daemon) {
            Some(Ok(i)) => format!("the dash serves pid {} ({}), not this daemon", i.pid, dash::profile_name(i.profile.as_deref())),
            // The socket's own words (another version: [`Hello::serving`]).
            Some(Err(e)) if self.socket().is_some() => e.clone(),
            Some(Err(e)) => format!("the dash did not say which daemon it serves: {e}"),
            None => "the dash did not say which daemon it serves".into(),
        })
    }
}

/// One look at this machine, off the UI thread: where the daemon runs,
/// where its dash is, and (local) its config's REFERENCE values.
pub(crate) struct Probe {
    socket: Option<PathBuf>,
    local: Option<Result<(), String>>,
    telemetry: Option<Result<Found, String>>,
    found: Option<Result<(Target, Source), String>>,
    reference: Option<crate::settings_rows::Reference>,
}

/// The environment a find reads: `$SYNAPS_DASH_URL`, `$SYNAPS_TELEMETRY_SOCKET`.
#[derive(Default)]
pub(crate) struct Env {
    pub dash: Option<String>,
    pub socket: Option<String>,
}

impl Env {
    pub fn now() -> Env {
        Env { dash: std::env::var(dash::ENV_DASH).ok(), socket: std::env::var(telemetry::ENV_SOCKET).ok() }
    }
}

/// [`Probe`] for the daemon `daemon` (its `Welcome`); `answered`: a socket
/// answered for it before ([`telemetry::stands_in`]).
pub(crate) fn probe(launch: &Launch, daemon: Option<Daemon>, env: &Env, setting: Option<&str>, answered: bool) -> Probe {
    let (run, base) = (synaps_client::discovery::run_dir(), synaps_client::discovery::base_dir());
    let socket = launch.endpoint.as_ref().map(Endpoint::resolve);
    let profile = daemon.as_ref().and_then(|d| d.profile.clone());
    let mut p = probe_in(&run, &base, socket, launch.dash_flag.as_deref(), daemon, env.dash.as_deref(), setting);
    p.ask_socket(&run, profile.as_deref(), launch.telemetry_flag.as_deref(), env.socket.as_deref(), answered);
    p
}

impl Probe {
    /// The socket, asked `info` ([`telemetry::seek`]): one that answers is
    /// the channel, and the dash is not used. One that does not: the dash
    /// as found stands in only where [`telemetry::stands_in`] says (the run
    /// dir's, not there at all, none answered for this daemon); else there
    /// is no channel, and the views say why.
    fn ask_socket(&mut self, run: &Path, profile: Option<&str>, flag: Option<&str>, env: Option<&str>, answered: bool) {
        let here = matches!(self.local, Some(Ok(())));
        self.use_socket(telemetry::candidate(here, run, profile, flag, env), answered);
    }

    /// [`Probe::ask_socket`] for the candidate `at`.
    fn use_socket(&mut self, at: Option<(PathBuf, telemetry::Via)>, answered: bool) {
        self.telemetry = at.map(|(path, via)| match telemetry::seek(&path, via) {
            Ok(f) => Ok(f),
            Err(u) => {
                if !telemetry::stands_in(via, &u, answered) {
                    self.found = None;
                }
                Err(u.why)
            }
        });
        if matches!(self.telemetry, Some(Ok(_))) {
            self.found = None;
        }
    }
}

/// [`probe`] in run dir `run` and base `base`, for the socket the
/// endpoint resolved to.
fn probe_in(
    run: &Path,
    base: &Path,
    socket: Option<PathBuf>,
    flag: Option<&str>,
    daemon: Option<Daemon>,
    env: Option<&str>,
    setting: Option<&str>,
) -> Probe {
    let local = daemon.as_ref().map(|d| locality(socket.as_deref(), &synaps_client::discovery::list_in(run), d, daemon_process));
    let here = matches!(local, Some(Ok(())));
    let profile = daemon.and_then(|d| d.profile);
    let found = dash::discover(here, run, profile.as_deref(), flag, env, setting);
    let reference = here.then(|| crate::settings::read_reference(base, profile.as_deref()));
    Probe { socket, local, telemetry: None, found, reference }
}

/// One Usage load's outcome.
pub(crate) type Loaded = Result<(Arc<Board>, Option<f64>), Fail>;

/// Everything a Usage load asks, in order, done by `by` (blocking: a
/// background thread).
/// `--offline`'s Usage: `fixtures/usage/<host or all>.json` from the
/// source tree, built at the fixtures' time. None without the tree.
fn demo_board(host: Option<&str>, range: crate::usage::Range) -> Option<crate::usage::Board> {
    let path = format!("{}/fixtures/usage/{}.json", env!("CARGO_MANIFEST_DIR"), host.unwrap_or("all"));
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let mut raw = crate::usage::Raw::from_fixture(&v).ok()?;
    // Live now's other hosts: each host's own summary.
    for h in ["avante", "bella", "jade"] {
        let path = format!("{}/fixtures/usage/{h}.json", env!("CARGO_MANIFEST_DIR"));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        let s: crate::usage::Summary = serde_json::from_value(v["summary"].clone()).ok()?;
        let n = &s.now;
        raw.hosts_now.push(crate::usage::HostNow {
            host: h.into(),
            last: s.all.last_ts,
            live_sessions: n.live_sessions,
            live_workers: n.live_workers,
        });
    }
    // Budget's month is every host's, whatever the filter.
    if host.is_some() {
        let all = format!("{}/fixtures/usage/all.json", env!("CARGO_MANIFEST_DIR"));
        let all: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(all).ok()?).ok()?;
        raw.month = serde_json::from_value(all["spend_host"].clone()).ok()?;
        raw.all_now = serde_json::from_value::<crate::usage::Summary>(all["summary"].clone()).ok().map(|s| s.now);
    }
    Some(crate::usage::Board::build(&raw, host, range, 1_794_654_869_189))
}

pub(crate) fn load_usage(ch: &Channel, host: Option<&str>, range: Range, now_ms: i64, chips: &[String], by: Instant) -> Loaded {
    let from = range.from(now_ms);
    let mut raw = Raw::default();
    // One connection for the whole load (the dash: one request each).
    let mut c = ch.open(by)?;
    for (key, method, params) in usage::queries(host, from) {
        match key {
            "summary" => raw.summary = c.call(method, &params)?,
            "spend_host" => raw.spend_host = c.call(method, &params)?,
            "spend_model" => raw.spend_model = c.call(method, &params)?,
            "spend_role" => raw.spend_role = c.call(method, &params)?,
            "agents" => raw.agents = c.call(method, &params)?,
            "cache" => raw.cache = c.call(method, &params)?,
            "latency" => raw.latency = c.call(method, &params)?,
            "sessions" => raw.sessions = c.call(method, &params)?,
            "heatmap" => raw.heatmap = c.call(method, &params)?,
            "health" => raw.health = c.call(method, &params)?,
            _ => {}
        }
    }
    // Budget's month: every host's, from New York's midnight on the 1st.
    let (method, params) = usage::month_query(usage::month_from(now_ms));
    raw.month = c.call(method, &params)?;
    // The chips: this load's host series, else the last ones known.
    let mut hosts: Vec<String> = raw.spend_host.series.iter().map(|s| s.key.clone()).filter(|k| k != "unknown").collect();
    if hosts.is_empty() {
        hosts = chips.to_vec();
    }
    hosts.sort();
    for h in hosts {
        let (method, params) = usage::source_query(&h, from);
        let s: usage::Summary = c.call(method, &params)?;
        let n = &s.now;
        raw.hosts_now.push(usage::HostNow {
            host: h.clone(),
            last: s.all.last_ts,
            live_sessions: n.live_sessions,
            live_workers: n.live_workers,
        });
        raw.sources.push((h, s.all.last_ts));
    }
    // Every host's `now`, for Budget's burn and the rail's today: with a
    // host chosen, an unfiltered summary's.
    if host.is_some() {
        raw.all_now = c.call::<usage::Summary>("telemetry.summary", &[]).ok().map(|s| s.now);
    }
    let today = if host.is_none() { raw.summary.now.spend_today } else { raw.all_now.as_ref().and_then(|n| n.spend_today) };
    Ok((Arc::new(Board::build(&raw, host, range, now_ms)), today))
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ── the panes ─────────────────────────────────────────────────────────────

/// Settings or Usage, drawn from the AppView's state in a view of its own
/// that GPUI caches, drawn [`apart`] from the AppView's frame: an AppView
/// frame (a session streaming behind it, the rail's poll, the clock)
/// reuses its last paint. It draws again when
/// notified ([`AppView::views_changed`], and [`AppView::view_inputs`] for
/// what it reads of the rest of the app), on a scroll inside it, or when
/// its bounds change.
pub(crate) struct ViewPane {
    app: WeakEntity<AppView>,
    kind: Kind,
    /// Tests: the width its last render laid it out for.
    #[cfg(test)]
    pub(crate) drew: f32,
}

impl ViewPane {
    pub fn new(app: WeakEntity<AppView>, kind: Kind) -> Self {
        ViewPane {
            app,
            kind,
            #[cfg(test)]
            drew: 0.,
        }
    }
}

/// A view pane's slot in what is kept per view pane (its width, its
/// motion's asks): Settings 0, Usage 1.
pub(crate) const fn pane_slot(kind: Kind) -> usize {
    if matches!(kind, Kind::Usage) { 1 } else { 0 }
}

impl Render for ViewPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(all(test, feature = "measure"))]
        crate::measure::rendered(_window, crate::measure::What::Pane);
        let Some(app) = self.app.upgrade() else { return div().into_any_element() };
        let slot = pane_slot(self.kind);
        let me = cx.entity_id();
        let cx: &App = cx;
        let p = crate::theme::palette(cx);
        let vc = ViewCx { view: self.app.clone(), cx };
        let a = app.read(cx);
        #[cfg(test)]
        let at = std::time::Instant::now();
        // Its own pane's width (each view pane is laid out after every
        // pane's draw, Shady #118 round 2).
        let (width, height) = (a.view_width[slot], a.view_height[slot]);
        #[cfg(test)]
        {
            self.drew = width;
        }
        a.fx.pane_begins(slot, me);
        let el = match self.kind {
            Kind::Settings => a.render_settings(width, height, &p, &vc),
            Kind::Usage => a.render_usage(width, &p, &vc),
            Kind::Session | Kind::Worker | Kind::Image | Kind::File => div().into_any_element(),
        };
        a.fx.in_pane(None);
        #[cfg(test)]
        a.fx.pane_ns.set(a.fx.pane_ns.get() + at.elapsed().as_nanos() as u64);
        // Painted after all of it (its list's items are built as it lays
        // out): what moved in it asks for its next frame, the pane's own
        // (`request_animation_frame` notifies the view drawing), with the
        // app's (Shady #118 R2-A2).
        let fx = a.fx.clone();
        div()
            .size_full()
            .child(el)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        if fx.pane_frame(slot) {
                            #[cfg(test)]
                            crate::wakes::note(|| format!("pane {slot}: what moved in it asks the pane's next frame"));
                            window.request_animation_frame();
                        }
                    },
                )
                .absolute()
                .size_0(),
            )
            .into_any_element()
    }
}

/// A view's pane, drawn apart from the AppView's own draw (PLAN §3.6, the
/// stream gate): laid out in its place in the AppView's tree, its prepaint
/// and paint deferred to the window's root, clipped where it stands.
///
/// A cached view that draws afresh draws every cached view inside it
/// afresh too: GPUI sets `window.refreshing` while it does (gpui-pre
/// 0.3.12 `view.rs:570`, read by the cache check at `:558`). So the pane
/// can't be a cached view inside the AppView's frame: each AppView frame
/// (the rail's, a session streaming behind the view) would draw it again.
/// A deferred draw is prepainted from the root (`window.rs:4104`, out of
/// every view's draw), so the pane's cache holds unless the pane itself
/// was notified, and it keeps its place in the AppView's dispatch tree
/// (`defer_draw` records the parent node, `window.rs:4753`): focus, keys
/// and actions go through the AppView as before.
///
/// Deferred, it paints after the whole tree, as a menu does, first of all
/// ([`crate::beat::z::APART`]): under the beat layer, every menu and the
/// palette. What the AppView draws over a pane (the side panels'
/// and dividers' grabs, the drop layer) is deferred over the beat layer
/// ([`over_panes`]), so it stays on top of the pane and the glyphs.
///
/// Clipped where it stands for the pointer too ([`Masked`]): a split's
/// growing pane is laid out at its landed size, its share clipping it, and
/// what the share hides takes no click, hover or wheel (Shady #118 R2-A1).
pub(crate) struct Apart {
    child: Option<AnyElement>,
    mask: Rc<Cell<Option<ContentMask<Pixels>>>>,
}

/// `child` drawn apart ([`Apart`]).
pub(crate) fn apart(child: impl IntoElement) -> Apart {
    let mask = Rc::new(Cell::new(None));
    Apart { child: Some(Masked { child: child.into_any_element(), mask: mask.clone() }.into_any_element()), mask }
}

/// `child`, a subtree owned by `handle` in GPUI's dispatch tree: the
/// handle set on its own node at prepaint (`Window::set_focus_handle`,
/// gpui-pre 0.3.15 `window.rs:5937–5943`, as `track_focus` does), without
/// `track_focus`'s mouse-down that would give the handle the keys. Every
/// element drawn in `child` is under that node, deferred ones included
/// (a deferred draw goes back to the node it was deferred from,
/// `window.rs:4968`, `:4351`), so `handle.contains_focused` says whether
/// the keys are anywhere in it, in the frame last drawn, whatever took
/// them: a field, a button, a text view's selection (app-control G1's
/// side and rows rules, [`crate::app::AppView::world`]). The handle
/// itself is never focused. The lane's owners only, once it watches
/// ([`crate::app::AppView::lane_owned`]).
pub(crate) fn owned(handle: &FocusHandle, child: impl IntoElement) -> AnyElement {
    Owned { handle: handle.clone(), child: child.into_any_element() }.into_any_element()
}

struct Owned {
    handle: FocusHandle,
    child: AnyElement,
}

impl Element for Owned {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_focus_handle(&self.handle, cx);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// A deferred draw under the clip it was deferred from, in its prepaint as
/// in its paint. GPUI restores a deferred draw's content mask only to paint
/// it (gpui-pre 0.3.12 `window.rs:4184–4217`), not to prepaint it
/// (`:4104–4177`: offsets, rem size and text style only), and a hitbox
/// keeps the mask it was inserted under (`insert_hitbox`, `:5545–5557`;
/// `hit_test` intersects with it, `:1169–1184`). Under the mask, the
/// pane's cached view also takes it into its cache key (`view.rs:546–554`):
/// a clip that moves draws it again, one that holds reuses it.
struct Masked {
    child: AnyElement,
    /// The content mask where the [`Apart`] stood, set as it defers this.
    mask: Rc<Cell<Option<ContentMask<Pixels>>>>,
}

impl Element for Masked {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(self.mask.get(), |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(self.mask.get(), |window| self.child.paint(window, cx));
    }
}

/// What the AppView draws over the panes, deferred over a pane drawn
/// [`apart`] (as it was drawn after it in the tree) and over the beat
/// layer: a glyph under the drop preview is tinted by its veil and hidden
/// by its label's backing (Shady #120 R3-P2-1).
pub(crate) fn over_panes(el: impl IntoElement) -> AnyElement {
    deferred(el).with_priority(crate::beat::z::OVER).into_any_element()
}

impl Element for Apart {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.as_mut().expect("an element is laid out once").request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let child = self.child.take().expect("an element is prepainted once");
        let (at, mask) = (window.element_offset(), window.content_mask());
        self.mask.set(Some(mask));
        window.defer_draw(child, at, crate::beat::z::APART, Some(mask));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

/// What a pane's render has in place of the AppView's `Context`: the app,
/// read-only, and listeners that run on the AppView.
pub(crate) struct ViewCx<'a> {
    view: WeakEntity<AppView>,
    cx: &'a App,
}

impl<'a> ViewCx<'a> {
    /// The pane's context where its render isn't: a list's item, built in
    /// its layout.
    pub(crate) fn new(view: WeakEntity<AppView>, cx: &'a App) -> Self {
        ViewCx { view, cx }
    }

    /// The app, for a closure that outlives the render.
    pub(crate) fn weak(&self) -> WeakEntity<AppView> {
        self.view.clone()
    }
}

impl Deref for ViewCx<'_> {
    type Target = App;

    fn deref(&self) -> &App {
        self.cx
    }
}

impl ViewCx<'_> {
    /// As `Context::listener`, on the AppView.
    pub fn listener<E: ?Sized>(
        &self,
        f: impl Fn(&mut AppView, &E, &mut Window, &mut Context<AppView>) + 'static,
    ) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let view = self.view.clone();
        move |e, window, cx| {
            let _ = view.update(cx, |v, cx| f(v, e, window, cx));
        }
    }
}

/// The gear: a 6 px hollow square with a 2 px tooth centred on each side,
/// 12 px in all, drawn from rectangles like the state glyphs. `hover`: its
/// colour while the pointer is on the `gear` group.
pub(crate) fn gear(color: Hsla, hover: Option<Hsla>) -> Div {
    let tooth = |x: f32, y: f32| {
        div().absolute().left(px(x)).top(px(y)).size(px(2.)).bg(color).when_some(hover, |d, h| d.group_hover("gear", move |s| s.bg(h)))
    };
    div()
        .relative()
        .size(px(12.))
        .flex_none()
        .child(
            div()
                .absolute()
                .left(px(3.))
                .top(px(3.))
                .size(px(6.))
                .border_1()
                .border_color(color)
                .when_some(hover, |d, h| d.group_hover("gear", move |s| s.border_color(h))),
        )
        .child(tooth(5., 1.))
        .child(tooth(5., 9.))
        .child(tooth(1., 5.))
        .child(tooth(9., 5.))
}

/// Usage's tab glyph: three bars.
pub(crate) fn bars_glyph(color: Hsla) -> Div {
    let bar = |x: f32, h: f32| div().absolute().left(px(x)).bottom(px(1.)).w(px(2.)).h(px(h)).bg(color);
    div().relative().size(px(10.)).flex_none().child(bar(1., 4.)).child(bar(4., 8.)).child(bar(7., 6.))
}

/// The view keys: Ctrl+, Settings, Ctrl+Shift+U Usage (Cmd on macOS), and
/// Ctrl+Alt+U for Usage on Linux: IBus takes Ctrl+Shift+U for Unicode
/// entry while a text field has the focus. Never on Windows, where
/// Ctrl+Alt is AltGr and types a character on some layouts. view.open's
/// rows in the registry ([`crate::commands::SETTINGS`], `USAGE`).
pub(crate) const fn view_keys(mac: bool, linux: bool) -> (&'static str, &'static str, Option<&'static str>) {
    use crate::commands::{Os, SETTINGS, USAGE};
    let os = match (mac, linux) {
        (true, _) => Os::Mac,
        (false, true) => Os::Linux,
        (false, false) => Os::Windows,
    };
    let usage = USAGE.keys.on(os);
    (SETTINGS.keys.on(os)[0], usage[0], if usage.len() > 1 { Some(usage[1]) } else { None })
}

/// How the menu writes them (both of Usage's on Linux).
fn key_names() -> (&'static str, &'static str) {
    if cfg!(target_os = "macos") {
        ("Cmd+,", "Cmd+Shift+U")
    } else if cfg!(target_os = "linux") {
        ("Ctrl+,", "Ctrl+Shift+U · Ctrl+Alt+U")
    } else {
        ("Ctrl+,", "Ctrl+Shift+U")
    }
}

/// What decides [`AppView::view_shown`]: the focused pane's view and its
/// views open; Settings, then Usage: open in a pane on screen (any tab),
/// and its visible tab there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) focused: (Option<Kind>, usize),
    open: [bool; 2],
    visible: [bool; 2],
    /// The images the image tabs on screen show (their hashes, summed):
    /// one going lets its whole image go ([`AppView::release_viewer`]).
    images: u64,
}

impl AppView {
    // ── opening the views ──────────────────────────────────────────────

    /// Open (or focus) Settings or Usage, at the end of the tab strip.
    pub(crate) fn open_view(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.gear_menu = false;
        // Split panes: one of each per window (split.md §0, its cached pane
        // is drawn in one place); opened again, the pane that holds it is
        // focused.
        if let Some(id) = self.panes.rest.iter().find(|p| p.parked.tabs.iter().any(|t| t.kind == kind)).map(|p| p.id) {
            self.focus_quiet(id);
        }
        if self.model.tabs.open_view(kind) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
    }

    /// The pane `kind` draws in.
    pub(crate) fn pane(&self, kind: Kind) -> &Entity<ViewPane> {
        if kind == Kind::Usage { &self.usage_pane } else { &self.settings_pane }
    }

    /// What Settings or Usage shows changed: its pane draws again (and the
    /// AppView, for the rail's foot and the tab strip).
    #[cfg_attr(test, track_caller)]
    pub(crate) fn views_changed(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            let at = std::panic::Location::caller();
            crate::wakes::note(|| format!("views_changed (both panes told) at {at}"));
        }
        self.settings.touch();
        for p in [self.settings_pane.clone(), self.usage_pane.clone()] {
            p.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    /// What the visible view reads of the app outside its own state (the
    /// daemon, the current session, the panels, the live sessions), as one
    /// number: when it changes, the cached pane draws again. Nothing in it
    /// changes at a stream's rate.
    pub(crate) fn view_inputs(&self, kind: Kind) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (kind as u8, self.model.daemon_gen, self.synthetic).hash(&mut h);
        self.model.daemon.as_ref().map(|d| (&d.version, &d.profile, d.pid)).hash(&mut h);
        match kind {
            Kind::Settings => {
                // Its own pane's session ([`AppView::settings_session`]).
                let (tab, live) = self.settings_session();
                std::mem::discriminant(&self.model.conn).hash(&mut h);
                self.model.lives[live].active.as_ref().map(|a| &a.session_id).hash(&mut h);
                tab.map(|t| (t.id, &t.label)).hash(&mut h);
                (self.model.lives[live].transcript.title(), self.model.active_name(live)).hash(&mut h);
                // The system prompt by its allocation, not its text (nit 7:
                // never hashed whole each frame); a new view is a new one.
                self.model.lives[live]
                    .stats
                    .view
                    .as_ref()
                    .map(|v| {
                        let prompt = v.system_prompt.as_ref().map(|p| (Arc::as_ptr(p).cast::<u8>() as usize, p.len()));
                        (
                            &v.model,
                            &v.effort,
                            v.context_window,
                            &v.compaction_model,
                            (v.api_retries, v.subagent_timeout, v.max_tool_output, v.bash_timeout, v.bash_max_timeout),
                            prompt,
                        )
                    })
                    .hash(&mut h);
                self.model.lives[live].stats.warm.as_ref().map(|w| &w.mode).hash(&mut h);
                (self.panels, self.theme_source, self.accent_source, self.theme_follows_config).hash(&mut h);
            }
            Kind::Usage => {
                self.model.sessions.iter().for_each(|s| s.id.hash(&mut h));
                self.usage_live_key(&mut h);
            }
            Kind::Session | Kind::Worker | Kind::Image | Kind::File => {}
        }
        h.finish()
    }

    /// What [`Self::view_shown`] follows, as of this frame's layout (its
    /// fold decided): the focused pane's view and how many views it has
    /// open, and Settings' and Usage's place on screen.
    pub(crate) fn shown(&self) -> Shown {
        let focused = (self.model.tabs.view(), self.model.tabs.iter().filter(|t| t.kind != Kind::Session).count());
        let kinds = [Kind::Settings, Kind::Usage];
        let images = self
            .tabs_on_screen()
            .filter_map(|t| t.visible()?.image.as_ref().map(|i| i.hash))
            .fold(0u64, |a, h| a.wrapping_add(h.rotate_left(7) ^ 0x5bd1_e995));
        Shown { focused, open: kinds.map(|k| self.open_on_screen(k)), visible: kinds.map(|k| self.visible_on_screen(k)), images }
    }

    /// A view came on screen or went, or a tab closed (after the frame that
    /// showed it, never inside a render; `opened`: the focused pane's view
    /// or views changed): what a closed view showed goes, and what one on
    /// screen shows is asked for again if stale. A view's goes only when no
    /// pane on screen has it open: a split's other pane may show it.
    pub(crate) fn view_shown(&mut self, opened: bool, cx: &mut Context<Self>) {
        // Let go of: a reply asked for before drops as it lands (its hold
        // moved on), and a load waiting for one (a selection) or for a find
        // is not made.
        if !self.open_on_screen(Kind::Usage) {
            let u = &mut self.usage;
            (u.board, u.error, u.fetched, u.hover, u.queued) = (None, None, None, None, false);
            self.dash.want_usage = false;
            self.dash.release(Kind::Usage);
        }
        if !self.open_on_screen(Kind::Settings) {
            // Out of sight, what it read goes, as before; the tab closed,
            // its whole view (its rows, list, find and open row) with it.
            self.settings.release_reads();
            if !self.open_in_a_pane(Kind::Settings) {
                self.settings.drop_view();
            }
            self.dash.disown(None);
            self.dash.release(Kind::Settings);
        }
        // Each opening reads the daemon's place, URL file and config again,
        // and the receipts in the file; shown in a pane not focused (an
        // unfold, a pane closed), Settings reads what it has not: its config,
        // its REFERENCE values.
        if opened && self.model.tabs.view() == Some(Kind::Settings) {
            self.dash.found_gen = None;
            self.dash.want_config = true;
            self.dash_find(cx);
            self.read_receipts(cx);
        } else if self.visible_on_screen(Kind::Settings) {
            if self.dash.config.is_none() {
                self.reread_config(cx);
            }
            if !self.settings.has_reference() {
                self.read_reference(cx);
            }
        }
        if self.visible_on_screen(Kind::Usage) {
            // Live now's view, made as Usage first shows (a window that
            // never shows Usage has none: the root draws it only then).
            if self.usage_live.is_none() {
                let (me, place) = (cx.entity().downgrade(), self.live_place.clone());
                self.usage_live = Some(cx.new(|_| crate::usage_live_view::LiveBand::new(me, place)));
            }
            let stale = self.usage.fetched.is_none_or(|t| t.elapsed() >= POLL);
            if stale || self.usage.board.is_none() {
                self.usage_load(cx);
            }
            self.usage_live_due(cx);
        } else {
            self.usage_tick = None;
        }
        self.accounts_follow(cx);
        self.views_changed(cx);
    }

    // ── the channel ────────────────────────────────────────────────────

    /// The daemon's pid and profile, while connected to it (its last
    /// `Welcome` says nothing about a daemon being reconnected to).
    fn daemon_id(&self) -> Option<(u32, Option<&str>)> {
        self.model.daemon.as_ref().filter(|_| matches!(self.model.conn, ConnState::Connected(_))).map(|d| (d.pid, d.profile.as_deref()))
    }

    /// May CONFIG be written ([`DashUi::config_gate`])? `Err`: why not.
    pub(crate) fn config_gate(&self) -> Result<(), String> {
        self.dash.config_gate(self.daemon_id())
    }

    /// The dash's config, when it is this daemon's ([`DashUi::config_of`]).
    pub(crate) fn shown_config(&self) -> Option<&ConfigSnapshot> {
        self.dash.config_of(self.daemon_id())
    }

    /// Whose config `c` is, for its receipts: the daemon (its socket and
    /// profile) and the file (PLAN §2.2's `<d>`). Not its pid: a cold start
    /// is the same daemon's.
    pub(crate) fn config_owner(&self, c: &ConfigSnapshot) -> [u8; 8] {
        let profile = self.model.daemon.as_ref().and_then(|d| d.profile.as_deref());
        crate::settings_saved::daemon_id(self.dash.socket.as_deref(), profile, Some(c.write_path.as_str()))
    }

    /// Whose config the dash has, when not this daemon's.
    pub(crate) fn config_foreign(&self) -> Option<String> {
        self.dash.config_foreign(self.daemon_id())
    }

    /// The channel must be found (again) first: never yet for this daemon,
    /// or (`retry`) it did not answer last time.
    pub(crate) fn dash_stale(&self, retry: bool) -> bool {
        self.dash.finding || self.dash.found_gen != Some(self.model.daemon_gen) || (retry && matches!(self.dash.answer, Answer::Down(_)))
    }

    /// Look again for the daemon's place and its dash ([`probe`], off the
    /// UI thread): at a new `Welcome`, when the dash URL setting changed,
    /// when Settings opens, or when the dash did not answer. What waited on
    /// it runs after ([`AppView::dash_found`]). Never for `--offline`.
    pub(crate) fn dash_find(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.dash.finds += 1;
        }
        if self.synthetic {
            // Tests: the daemon found here, the channel as it is, this
            // machine's config read at `base`.
            #[cfg(test)]
            if let Some(base) = self.dash.base.clone() {
                let (found, telemetry) = (self.dash.found.clone(), self.dash.telemetry.clone());
                let profile = self.model.daemon.as_ref().and_then(|d| d.profile.clone());
                let sees = self.dash.sees.clone();
                let answered = self.socket_answered();
                return self.find_with(
                    move || {
                        let reference = Some(crate::settings::read_reference(&base, profile.as_deref()));
                        match sees {
                            Some(s) => {
                                let mut p = Probe { socket: None, local: Some(Ok(())), telemetry: None, found: s.dash, reference };
                                p.use_socket(s.socket, answered);
                                p
                            }
                            None => Probe { socket: None, local: Some(Ok(())), telemetry, found, reference },
                        }
                    },
                    cx,
                );
            }
            return;
        }
        let launch = self.dash.launch.clone();
        let daemon = self.model.daemon.clone();
        let setting = self.app_settings.dash_url.clone();
        let answered = self.socket_answered();
        self.find_with(move || probe(&launch, daemon, &Env::now(), setting.as_deref(), answered), cx);
    }

    /// A socket answered for this daemon (pid, profile, version), over
    /// this control connection or an earlier one ([`DashUi::answered`]).
    fn socket_answered(&self) -> bool {
        self.model.daemon.is_some() && self.dash.answered == self.model.daemon
    }

    /// A connection's stamp, taken as it is asked for: whose `info` is the
    /// newer ([`Self::socket_said`]).
    fn hello_stamp(&mut self) -> u64 {
        self.dash.hellos += 1;
        self.dash.hellos
    }

    /// [`Self::dash_find`]'s look, `look` off the UI thread.
    fn find_with(&mut self, look: impl FnOnce() -> Probe + std::marker::Send + 'static, cx: &mut Context<Self>) {
        if self.dash.finding {
            self.dash.refind = true;
            return;
        }
        self.dash.finding = true;
        let (g, ticket) = (self.model.daemon_gen, self.ticket(Kind::Settings));
        cx.spawn(async move |this, cx| {
            let p = cx.background_spawn(async move { look() }).await;
            let _ = this.update(cx, |v, cx| {
                v.lands(
                    move |v, cx| {
                        v.dash.finding = false;
                        // What it looked at changed meanwhile: look again.
                        if v.model.daemon_gen != g || std::mem::take(&mut v.dash.refind) {
                            return v.dash_find(cx);
                        }
                        v.dash.found_gen = Some(g);
                        v.dash_found(p, ticket, cx);
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// A reply lands: `apply` now (tests: held while the gate is up).
    fn lands(&mut self, apply: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(held) = self.dash.gate.as_mut() {
            held.push(Box::new(apply));
            return;
        }
        apply(self, cx)
    }

    /// The rail's poll lands: now, or (tests that ask, [`DashUi::gate_rail`])
    /// held at the gate as [`Self::lands`] holds the others.
    fn rail_lands(&mut self, apply: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        #[cfg(test)]
        if self.dash.gate_rail {
            return self.lands(apply, cx);
        }
        apply(self, cx)
    }

    /// Tests: the replies held at the gate land, in order (the gate stays
    /// as it is).
    #[cfg(test)]
    pub(crate) fn let_through(&mut self, cx: &mut Context<Self>) {
        let held = self.dash.gate.as_mut().map(std::mem::take).unwrap_or_default();
        for apply in held {
            apply(self, cx);
        }
    }

    /// A Welcome came (the daemon is new, or back): find its channel, once
    /// (a dash that fails is looked for again by the poll, not each batch).
    pub(crate) fn dash_on_welcome(&mut self, cx: &mut Context<Self>) {
        let g = self.model.daemon_gen;
        if self.model.daemon.is_some() && self.dash.welcomed != Some(g) {
            self.dash.welcomed = Some(g);
            self.dash_find(cx);
        }
    }

    /// Find the dash again now (its URL setting changed).
    pub(crate) fn dash_refind(&mut self, cx: &mut Context<Self>) {
        self.dash.found_gen = None;
        self.dash.want_config = true;
        self.dash_find(cx);
    }

    /// A probe's answer: another dash or daemon drops all the old one said;
    /// then what waited on it. Its REFERENCE values are Settings', asked
    /// for under `ticket`.
    fn dash_found(&mut self, p: Probe, ticket: Option<u64>, cx: &mut Context<Self>) {
        // The socket chosen, by where it is (its `info` is asked again at
        // each read), or the dash.
        let place = |t: &Option<Result<Found, String>>| t.as_ref().and_then(|r| r.as_ref().ok()).map(|f| (f.path.clone(), f.via));
        let moved = p.found != self.dash.found || place(&p.telemetry) != place(&self.dash.telemetry);
        if moved || p.local != self.dash.local {
            self.dash.disown(None);
            self.dash.said = None;
            self.dash.answer = Answer::Unknown;
            self.dash.order.reset();
            self.settings.clear_writes();
        }
        if moved {
            self.usage_store_moved();
        }
        if matches!(self.dash.answer, Answer::Down(_)) {
            // Asked again below.
            self.dash.answer = Answer::Unknown;
        }
        if matches!(p.telemetry, Some(Ok(_))) {
            self.dash.answered = self.model.daemon.clone();
        }
        let recheck = std::mem::take(&mut self.dash.rechecking);
        (self.dash.telemetry, self.dash.found, self.dash.local) = (p.telemetry, p.found, p.local);
        if self.holds(Kind::Settings, ticket) {
            self.settings.set_reference(p.reference);
        }
        if p.socket.is_some() {
            self.dash.socket = p.socket;
        }
        // Settings' REFERENCE values, asked for before this find proved the
        // daemon here, and not brought by it (asked for under a hold
        // Settings let go of since).
        if std::mem::take(&mut self.dash.want_reference) && !self.settings.has_reference() {
            self.read_reference(cx);
        }
        let view = self.model.tabs.view();
        if std::mem::take(&mut self.dash.want_config) || (view == Some(Kind::Settings) && (moved || !recheck)) {
            self.ask_config(cx);
        }
        if std::mem::take(&mut self.dash.want_usage) || (view == Some(Kind::Usage) && self.usage.board.is_none()) {
            self.usage_load(cx);
        } else {
            self.ask_today(cx);
        }
        self.views_changed(cx);
    }

    /// The channel answered (`Ok`) or not: what Settings and the rail say.
    /// A refusal (telemetry off, a 4xx) is an answer: the dash is up.
    fn dash_said(&mut self, r: Result<(), &Fail>, cx: &mut Context<Self>) {
        let down = r.is_err_and(Fail::lost);
        self.dash.answer = match r {
            Err(e) if down => Answer::Down(e.clone()),
            _ => Answer::Up,
        };
        if !down {
            self.dash.token_refound = false;
            return;
        }
        // Settings falls back to its no-dash state; the token is new at
        // each daemon start, so look for it again next time.
        self.dash.disown(None);
        self.dash.said = None;
        self.dash.found_gen = None;
        // N-L4: a dash restarted under the same daemon (an extension
        // reload) wrote its new token already: read it now, once (a URL
        // file still stale waits for the poll).
        if matches!(r, Err(Fail::Token)) && !std::mem::replace(&mut self.dash.token_refound, true) {
            self.dash_find(cx);
        }
    }

    /// A failure as the views say it: a URL with no token says where one
    /// comes from.
    pub(crate) fn fail_text(&self, e: &Fail) -> String {
        match (e, self.dash.source()) {
            (Fail::NoToken, Some(Source::Setting)) => {
                "dash_url has no token: paste the URL with ?token= (kept for this run) or set $SYNAPS_DASH_URL".into()
            }
            (Fail::NoToken, Some(Source::Flag)) => {
                "--dash has no token: pass the dash's URL file (--dash FILE) or set $SYNAPS_DASH_URL".into()
            }
            _ => e.to_string(),
        }
    }

    /// `info` and `config.get` (the dash: `/api/info`, `/api/config`):
    /// which daemon it serves, and the config. Not while a write is out
    /// (its reply is newer). Not from another dash than a local daemon's
    /// own (`--dash` pointed at another machine's): Settings then shows the
    /// local file, read-only. A socket says which daemon it serves itself.
    pub(crate) fn ask_config(&mut self, cx: &mut Context<Self>) {
        if self.dash_stale(false) {
            self.dash.want_config = true;
            return self.dash_find(cx);
        }
        let Some(ch) = self.dash.channel() else { return };
        if self.dash.socket().is_none() && self.dash.is_local() && !matches!(self.dash.source(), Some(Source::UrlFile(_))) {
            return;
        }
        if self.dash.config_asking {
            self.dash.want_config = true;
            return;
        }
        let Some(seq) = self.dash.order.read() else {
            self.dash.want_config = true;
            return;
        };
        self.dash.config_asking = true;
        let ticket = self.ticket(Kind::Settings);
        let (on, at) = (ch.socket().map(Path::to_path_buf), self.hello_stamp());
        cx.spawn(async move |this, cx| {
            let (info, hello, got) = cx
                .background_spawn(async move {
                    match ch.open(Instant::now() + dash::REQUEST) {
                        Ok(mut c) => (c.info(), c.hello().cloned(), c.config()),
                        Err(e) => (Err(e.clone()), None, Err(e)),
                    }
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.lands(
                    move |v, cx| {
                        v.dash.config_asking = false;
                        let held = v.holds(Kind::Settings, ticket);
                        if v.dash.order.fresh(seq) {
                            let version = v.model.daemon.as_ref().map(|d| d.version.clone());
                            let serves = match &hello {
                                Some(h) => h.serving(version.as_deref()),
                                None => info.map_err(|e| v.fail_text(&e)),
                            };
                            // The socket's `info` as it is now (`config_set`):
                            // the connection's, not the config's owner.
                            if let (Some(path), Some(h)) = (&on, &hello) {
                                v.socket_said(path, h.clone(), at);
                            }
                            match &got {
                                Ok(_) => v.dash_said(Ok(()), cx),
                                Err(e) => v.dash_said(Err(e), cx),
                            }
                            // A read that got no config: no config is this
                            // or any daemon's now (Shady #135 R3), and the
                            // gate says why (a lost channel let go of both
                            // above, and says it is not answering).
                            if let (true, Err(e)) = (held, &got)
                                && !e.lost()
                            {
                                let why = format!("the config could not be read: {}", v.fail_text(e));
                                v.dash.disown(Some(why));
                            }
                            // Parked writes take this reply as their proof,
                            // shown or not.
                            let proof = v
                                .dash
                                .order
                                .parked()
                                .then(|| v.dash.gate_on(v.daemon_id(), Some(&serves), got.as_ref().ok(), hello.as_ref()));
                            // Its config and whose it is, as one.
                            if let (true, Ok(c)) = (held, got) {
                                v.dash.own(serves, c);
                            }
                            if let Some(proof) = proof {
                                v.settle_writes(proof, held, cx);
                            }
                        }
                        // A newer connection named another daemon meanwhile.
                        if v.dash.said_otherwise() {
                            v.dash.want_config = true;
                        }
                        if std::mem::take(&mut v.dash.want_config) {
                            v.ask_config(cx);
                        }
                        v.views_changed(cx);
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// `POST /api/config {key, value}` (`None` unsets), when the gate is
    /// open: the control shows the new value dimmed until the reply; the
    /// reply is the new snapshot, rendered as is; a refusal puts the dash's
    /// message under the row. One write at a time, in the order made.
    pub(crate) fn config_write(&mut self, key: &'static str, value: Option<String>, cx: &mut Context<Self>) {
        if self.config_gate().is_err() {
            return;
        }
        self.settings.write(key, Write::sending(&crate::settings::shown(key, value.as_deref())));
        if let Some(send) = self.dash.order.write(key, value) {
            self.send_write(send, cx);
        }
        self.views_changed(cx);
    }

    fn send_write(&mut self, (seq, key, value): Send, cx: &mut Context<Self>) {
        let Some(ch) = self.dash.channel() else {
            // Never: the gate it passed needs a channel.
            self.dash.order.abandon();
            return;
        };
        let ticket = self.ticket(Kind::Settings);
        // The daemon this is sent to, as its receipt's owner (with the
        // reply's own writePath): not whichever the window shows when the
        // reply lands (Shady #116 A6).
        let to = (self.dash.socket.clone(), self.model.daemon.as_ref().and_then(|d| d.profile.clone()));
        // The daemon Settings' read proved (the gate this passed): over the
        // socket, the write's own connection must serve it, its config
        // letting it write, or nothing is sent (Shady #135 P1). That
        // connection's `info` comes back either way ([`AppView::socket_said`]).
        let want = self.daemon_id().map(|(pid, profile)| (pid, profile.map(str::to_string)));
        let version = self.model.daemon.as_ref().map(|d| d.version.clone());
        let (on, at, sent_to) = (ch.socket().map(Path::to_path_buf), self.hello_stamp(), version.clone());
        #[cfg(test)]
        let gate = crate::settings_saved::gate::post_taken();
        cx.spawn(async move |this, cx| {
            let sent = value.clone();
            let (hello, got) = cx
                .background_spawn(async move {
                    let mut c = match ch.open(Instant::now() + dash::REQUEST) {
                        Ok(c) => c,
                        Err(e) => return (None, Err(e)),
                    };
                    let hello = c.hello().cloned();
                    if let Some(h) = &hello {
                        let ok = match &want {
                            Some((pid, profile)) => h.writes_for((*pid, profile.as_deref()), version.as_deref()),
                            None => Err("not connected to a daemon".into()),
                        };
                        if let Err(why) = ok {
                            return (hello, Err(Fail::Refused("not_sent".into(), format!("not sent: {why}"))));
                        }
                    }
                    let got = c.config_set(key, value.as_deref());
                    // Off since this connection's `info` (a reload between):
                    // the server's word is the newer.
                    let hello = match (&got, hello) {
                        (Err(Fail::Refused(code, _)), Some(mut h)) if code == "config_set_off" => {
                            h.config_set = "off".into();
                            Some(h)
                        }
                        (_, h) => h,
                    };
                    (hello, got)
                })
                .await;
            // The dash's answer is the moment a daemon value was saved.
            let at_ms = crate::settings_saved::now_ms();
            #[cfg(test)]
            if let Some(g) = gate {
                let _ = g.recv().await;
            }
            let _ = this.update(cx, |v, cx| {
                v.lands(
                    move |v, cx| {
                        // Whose its reply is: its own connection's `info`
                        // (which let it go), as its config's owner.
                        let owner = hello.as_ref().map(|h| h.serving(sent_to.as_deref()));
                        if let (Some(path), Some(h)) = (&on, hello) {
                            v.socket_said(path, h, at);
                        }
                        let (newer, next) = v.dash.order.written();
                        // A save only if the reply holds what was sent: the
                        // dash reads the file again for it, after its lock,
                        // and another writer's value can be there. Its
                        // receipt is due: written by the next app write, or by
                        // its own, whatever the display's order says of the
                        // reply, and whether or not Settings let go meanwhile
                        // (PLAN §2.2).
                        if let Ok(c) = &got
                            && c.exposes(key)
                            && c.value(key) == sent.as_deref()
                        {
                            let d = crate::settings_saved::daemon_id(to.0.as_deref(), to.1.as_deref(), Some(c.write_path.as_str()));
                            v.settings.wrote.put(crate::settings_saved::Receipt::daemon(d, key, sent.as_deref(), at_ms));
                            v.arm_receipts_save(cx);
                        }
                        // Settings let go meanwhile: its config and its row's
                        // refusal are not shown.
                        let held = v.holds(Kind::Settings, ticket);
                        if v.dash.order.fresh(seq) {
                            match got {
                                Ok(c) => {
                                    v.dash_said(Ok(()), cx);
                                    // Its owner with it: over the socket, its
                                    // own connection's; the HTTP dash's, the
                                    // read's (its URL and token, which a write
                                    // never changes). None known (a lost
                                    // channel let go of it): not kept.
                                    if held && let Some(owner) = owner.or_else(|| v.dash.serves.clone()) {
                                        v.dash.own(owner, c);
                                    }
                                    if !newer {
                                        v.settings.unwrite(key);
                                    }
                                }
                                Err(e) => {
                                    if e.lost() {
                                        v.dash_said(Err(&e), cx);
                                    }
                                    if held && !newer {
                                        let why = v.fail_text(&e);
                                        v.settings.write(key, Write::refused(&why));
                                    }
                                }
                            }
                        }
                        match next {
                            Some(n) if v.config_gate().is_ok() => v.send_write(n, cx),
                            Some(n) => {
                                // The gate closed meanwhile (Settings let go of
                                // what proved it, or the dash said it is down):
                                // what waited is parked for a read to prove it
                                // again ([`AppView::settle_writes`]).
                                v.dash.order.park(n);
                                v.dash.want_config = true;
                            }
                            None => {}
                        }
                        // Every end of a write: the read that waited on it,
                        // or one a newer connection naming another daemon
                        // asks for.
                        if v.dash.said_otherwise() {
                            v.dash.want_config = true;
                        }
                        if std::mem::take(&mut v.dash.want_config) {
                            v.ask_config(cx);
                        }
                        v.views_changed(cx);
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// A socket connection's `info` as it opened (a read's, a write's, the
    /// rail's), at `path`, stamped `at` as it was asked for
    /// ([`Self::hello_stamp`]): the gate's `config_set` from now on, and
    /// what the socket serves now ([`DashUi::said`]): where that is another
    /// daemon, the gate closes and the config is not shown as this one's.
    /// It never says whose a config read is (Shady #135 R2): that is the
    /// read's own. Not for a socket no longer the channel, nor older than
    /// one already said.
    fn socket_said(&mut self, path: &Path, h: Hello, at: u64) {
        let version = self.model.daemon.as_ref().map(|d| d.version.clone());
        let Some(Ok(f)) = self.dash.telemetry.as_mut() else { return };
        if f.path != path || at < self.dash.said_at {
            return;
        }
        self.dash.said_at = at;
        self.dash.said = Some(h.serving(version.as_deref()));
        f.hello = h;
    }

    /// Tests: the daemon queue's write out answered ([`ConfigOrder::fill`]),
    /// what waited behind it sent.
    #[cfg(test)]
    pub(crate) fn resume_config_queue(&mut self, cx: &mut Context<Self>) {
        if let (_, Some(next)) = self.dash.order.written() {
            self.send_write(next, cx);
        }
    }

    /// Parked writes ([`ConfigOrder::park`]) and a read's `proof` of the
    /// gate (its reply's own): proven, they go on, their rows sending again
    /// in a Settings that holds the read; not, in a Settings that holds it,
    /// they go, and their rows say why. A Settings let go of shows nothing:
    /// they wait for a read it holds (shown again, it reads).
    fn settle_writes(&mut self, proof: Result<(), String>, held: bool, cx: &mut Context<Self>) {
        match proof {
            Ok(()) => {
                if held {
                    let rows: Vec<_> = self.dash.order.waiting().map(|(k, v)| (k, crate::settings::shown(k, v))).collect();
                    for (k, shown) in rows {
                        self.settings.write(k, Write::sending(&shown));
                    }
                }
                if let Some(n) = self.dash.order.resume() {
                    self.send_write(n, cx);
                }
            }
            Err(why) if held => {
                let why = format!("not sent: {why}");
                for k in self.dash.order.abandon() {
                    self.settings.write(k, Write::refused(&why));
                }
            }
            Err(_) => {}
        }
    }

    /// A Usage load for the chips as they are now. One at a time: a newer
    /// selection waits for the one running, then loads.
    pub(crate) fn usage_load(&mut self, cx: &mut Context<Self>) {
        #[cfg(test)]
        {
            self.usage.loads += 1;
        }
        if self.synthetic && !self.usage.loads_live() {
            // The demo's Usage (re-gate 4): the design fixtures, where the
            // source tree is (a dev build), at the fixtures' own time.
            match demo_board(self.usage.host.as_deref(), self.usage.range) {
                Some(board) => {
                    self.usage.error = None;
                    self.usage.clear_paths();
                    self.set_usage_board(std::sync::Arc::new(board), cx);
                }
                None => self.usage.error = Some("offline: no synaps-dash".into()),
            }
            return self.views_changed(cx);
        }
        if self.dash_stale(true) {
            self.dash.want_usage = true;
            return self.dash_find(cx);
        }
        let Some(ch) = self.dash.channel() else {
            // Shown only by a Usage on screen (a load is asked for under its
            // hold, [`AppView::ticket`]).
            if self.ticket(Kind::Usage).is_some() {
                self.usage.error = Some(self.dash.no_channel());
            }
            return self.views_changed(cx);
        };
        if self.usage.loading {
            self.usage.queued = true;
            return;
        }
        let (g, host, range, chips) = (self.usage.generation, self.usage.host.clone(), self.usage.range, self.usage.chips.clone());
        let ticket = self.ticket(Kind::Usage);
        self.usage.loading = true;
        self.views_changed(cx);
        let want = (host.clone(), range);
        cx.spawn(async move |this, cx| {
            let by = Instant::now() + LOAD;
            let got = cx.background_spawn(async move { load_usage(&ch, host.as_deref(), range, now_ms(), &chips, by) }).await;
            let _ = this.update(cx, |v, cx| {
                v.lands(
                    move |v, cx| {
                        v.usage.loading = false;
                        // Usage let go meanwhile, another dash, or the chips
                        // moved: not this one's (loaded again for the last two).
                        let held = v.holds(Kind::Usage, ticket);
                        let current = held && v.usage.generation == g && (v.usage.host.clone(), v.usage.range) == want;
                        if current {
                            v.usage.fetched = Some(Instant::now());
                            match got {
                                Ok((board, today)) => {
                                    v.dash_said(Ok(()), cx);
                                    if !board.hosts.is_empty() {
                                        v.usage.chips = board.hosts.clone();
                                        // A saved host the store no longer has: ALL.
                                        if v.usage.host.as_ref().is_some_and(|h| !board.hosts.contains(h)) {
                                            v.usage.host = None;
                                            v.usage.queued = true;
                                        }
                                    }
                                    v.usage.error = None;
                                    v.usage.clear_paths();
                                    v.set_usage_board(board, cx);
                                    v.dash.today = today;
                                    // The store's ingest on: Live's missed
                                    // tapes asked again.
                                    v.usage.tapes_caught_up = true;
                                    v.usage_live_due(cx);
                                }
                                Err(e) => {
                                    v.dash_said(Err(&e), cx);
                                    v.usage.error = Some(v.fail_text(&e));
                                }
                            }
                        }
                        if std::mem::take(&mut v.usage.queued) || (held && !current) {
                            v.usage_load(cx);
                        }
                        v.views_changed(cx);
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// The rail's spend today: one small request, and a frame only if what
    /// it shows changed.
    pub(crate) fn ask_today(&mut self, cx: &mut Context<Self>) {
        let Some(ch) = self.dash.channel() else {
            if self.dash.today.take().is_some() {
                cx.notify();
            }
            return;
        };
        // Its source: the channel as found, for this daemon. A poll out for
        // another source (the channel moved since) does not hold this one
        // off, and its reply or failure, whenever it lands, touches nothing
        // (Shady #135 P2).
        let source = (self.dash.epoch, self.model.daemon_gen);
        if self.dash.today_out.is_some_and(|(_, s)| s == source) {
            return;
        }
        self.dash.today_next = self.dash.today_next.wrapping_add(1);
        let token = self.dash.today_next;
        self.dash.today_out = Some((token, source));
        let (on, at) = (ch.socket().map(Path::to_path_buf), self.hello_stamp());
        cx.spawn(async move |this, cx| {
            let (hello, got) = cx
                .background_spawn(async move {
                    let mut c = match ch.open(Instant::now() + dash::REQUEST) {
                        Ok(c) => c,
                        Err(e) => return (None, Err(e)),
                    };
                    let hello = c.hello().cloned();
                    (hello, c.call::<usage::Summary>("telemetry.summary", &[]).map(|s| s.now.spend_today))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.rail_lands(
                    move |v, cx| {
                        // A newer poll owns the busy state.
                        if v.dash.today_out.map(|(t, _)| t) != Some(token) {
                            return;
                        }
                        v.dash.today_out = None;
                        if (v.dash.epoch, v.model.daemon_gen) != source {
                            // Asked of a source since replaced: the current one's.
                            return v.ask_today(cx);
                        }
                        if let (Some(path), Some(h)) = (&on, hello) {
                            v.socket_said(path, h, at);
                        }
                        // Another daemon than Settings' read, or a read that
                        // got no config: read again (once a poll; a read
                        // that fails asks for none itself).
                        if v.dash.said_otherwise() || v.dash.unread() {
                            v.reread_config(cx);
                        }
                        let today = got.as_ref().ok().copied().flatten();
                        let before = v.dash.answer.clone();
                        match &got {
                            Ok(_) => v.dash_said(Ok(()), cx),
                            Err(e) => v.dash_said(Err(e), cx),
                        }
                        if v.dash.answer != before {
                            v.views_changed(cx);
                        } else if today != v.dash.today {
                            cx.notify();
                        }
                        v.dash.today = today;
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// Every [`POLL`]: Usage again while it is on screen, else the rail's
    /// spend today; nothing while the window is in the background (done on
    /// its return) or for `--offline`. The first find is the `Welcome`'s.
    pub(crate) fn start_dash_poll(&mut self, cx: &mut Context<Self>) {
        if self.synthetic {
            return;
        }
        self.dash.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                if this.update(cx, |v, cx| v.dash_tick(cx)).is_err() {
                    return;
                }
            }
        }));
    }

    pub(crate) fn dash_tick(&mut self, cx: &mut Context<Self>) {
        if !self.window_active {
            self.dash.missed_tick = true;
            return;
        }
        // A socket a find named and did not use (not there yet, gone,
        // another protocol): looked at again each poll, and taken as it
        // answers, whether the HTTP dash stands in meanwhile or nothing
        // does (Shady #135 P2).
        let stale = self.dash_stale(true);
        if stale || matches!(self.dash.telemetry, Some(Err(_))) {
            if self.model.tabs.view() == Some(Kind::Usage) {
                self.dash.want_usage = true;
            }
            self.dash.rechecking = !stale && !self.dash.finding;
            return self.dash_find(cx);
        }
        if self.model.tabs.view() == Some(Kind::Usage) {
            if !self.usage.loading {
                self.usage_load(cx);
            }
        } else {
            self.ask_today(cx);
        }
    }

    /// The window came to the front: a poll it missed runs now.
    pub(crate) fn window_activated(&mut self, active: bool, cx: &mut Context<Self>) {
        self.window_active = active;
        // The window's focus gone: a block press ends (its release may
        // never come here).
        if !active {
            self.lease_unpress(cx);
        }
        if active && std::mem::take(&mut self.dash.missed_tick) {
            self.dash_tick(cx);
        }
        // A save that failed is tried again as the window comes back.
        if active {
            self.retry_saves(cx);
        }
        // Idle exit's comparison is the dash's to read again, Settings on
        // screen in any pane (one refresh: `/api/info`, then the config; a
        // find under way reads it as it ends).
        if active && self.visible_on_screen(Kind::Settings) {
            self.reread_config(cx);
        }
    }

    /// Settings' config read again: as a find under way ends, or now (a
    /// read under way takes it on after it).
    fn reread_config(&mut self, cx: &mut Context<Self>) {
        if self.dash.finding {
            self.dash.want_config = true;
        } else {
            self.ask_config(cx);
        }
    }

    /// Settings' REFERENCE values read again, a local daemon's (off the UI
    /// thread; a find reads them too, [`probe`]), for a Settings on screen.
    /// The daemon not proven here (where it runs not known yet, or a check
    /// that failed, a find to correct it): read as a find says.
    fn read_reference(&mut self, cx: &mut Context<Self>) {
        let (Some(base), Some(hold)) = (self.base_dir(), self.ticket(Kind::Settings)) else { return };
        if !self.dash.is_local() {
            self.dash.want_reference = true;
            return;
        }
        #[cfg(test)]
        {
            self.dash.reference_reads += 1;
        }
        let ticket = Some(hold);
        let profile = self.model.daemon.as_ref().and_then(|d| d.profile.clone());
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { crate::settings::read_reference(&base, profile.as_deref()) }).await;
            let _ = this.update(cx, |v, cx| {
                v.lands(
                    move |v, cx| {
                        if v.holds(Kind::Settings, ticket) {
                            v.settings.set_reference(Some(r));
                            v.views_changed(cx);
                        }
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// This machine's Synaps folder (tests: [`DashUi::base`], none
    /// without it).
    fn base_dir(&self) -> Option<PathBuf> {
        #[cfg(test)]
        return self.dash.base.clone();
        #[cfg(not(test))]
        Some(synaps_client::discovery::base_dir())
    }

    /// Another store: its numbers never stand under this one's header.
    pub(crate) fn usage_store_moved(&mut self) {
        let u = &mut self.usage;
        (u.board, u.error, u.fetched, u.hover) = (None, None, None, None);
        // Live's tapes were the other store's (a round out lands nowhere).
        u.tapes.clear();
        u.tapes_out = false;
        u.generation = u.generation.wrapping_add(1);
        self.dash.today = None;
        self.dash.epoch = self.dash.epoch.wrapping_add(1);
    }

    /// The store's epoch (a reply asked of another is not its).
    pub(crate) fn dash_epoch(&self) -> u64 {
        self.dash.epoch
    }

    /// The hold a request for Usage is made under.
    pub(crate) fn usage_ticket(&self) -> Option<u64> {
        self.ticket(Kind::Usage)
    }

    /// The hold a request for `kind`'s view is made under ([`hold`]):
    /// `None`, the view not open on screen (nothing it asks for is shown).
    fn ticket(&self, kind: Kind) -> Option<u64> {
        self.open_on_screen(kind).then_some(self.dash.holds[hold(kind)])
    }

    /// A reply asked for under `ticket` lands: `kind`'s view has held what
    /// it shows since (it is still the view's).
    fn holds(&self, kind: Kind, ticket: Option<u64>) -> bool {
        ticket == Some(self.dash.holds[hold(kind)])
    }

    /// `kind` is a pane's visible tab, that pane on screen. Open behind
    /// another tab, it isn't.
    pub(crate) fn visible_on_screen(&self, kind: Kind) -> bool {
        self.tabs_on_screen().any(|t| t.view() == Some(kind))
    }

    /// `kind` is open in a pane on screen: its visible tab, or behind another.
    fn open_on_screen(&self, kind: Kind) -> bool {
        self.tabs_on_screen().any(|t| t.iter().any(|t| t.kind == kind))
    }

    /// `kind` is open in any pane, on screen or folded out of sight.
    pub(crate) fn open_in_a_pane(&self, kind: Kind) -> bool {
        self.panes
            .iter()
            .map(|p| if p.id == self.panes.cur.id { &self.model.tabs } else { &p.parked.tabs })
            .any(|t| t.iter().any(|t| t.kind == kind))
    }

    /// The tabs of each pane on screen: every pane split, the focused one
    /// folded.
    pub(crate) fn tabs_on_screen(&self) -> impl Iterator<Item = &crate::tabs::Tabs> {
        let folded = !self.panes.shown_split();
        self.panes
            .iter()
            .filter(move |p| !folded || p.id == self.panes.focused)
            .map(|p| if p.id == self.panes.cur.id { &self.model.tabs } else { &p.parked.tabs })
    }

    // ── the gear ───────────────────────────────────────────────────────

    /// The rail's foot: the gear (its menu), and today's spend (Usage).
    pub(crate) fn render_foot(&self, p: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let on = self.model.tabs.view().is_some();
        let today = self.dash.today.filter(|_| self.dash.answer == Answer::Up);
        // The HTTP dash standing in: said beside its number, why in the tip.
        let via = self.dash.stand_in();
        let tip: SharedString = match &via {
            Some(v) => format!("Spend today, all hosts, from {v} · open Usage").into(),
            None => "Spend today, all hosts · open Usage".into(),
        };
        h_flex()
            .h(px(FOOT))
            .flex_none()
            .px(px(22.))
            .items_center()
            .border_t_1()
            .border_color(p.hair)
            .bg(p.chrome)
            .child(self.gear_button(on, p, cx))
            .child(div().flex_1())
            .when_some(today, |d, t| {
                d.child(
                    h_flex()
                        .id("foot-today")
                        .gap(px(8.))
                        .items_baseline()
                        .cursor_pointer()
                        .child(mono(usage::money(t), 12., p.cost_ch))
                        .child(display("T O D A Y", 12., p.dim_ch))
                        .when_some(via, |d, via| d.child(mono("HTTP", 12., p.warn).debug_selector(move || format!("rail-today-via {via}"))))
                        .tooltip(move |window, cx| crate::overlay::tip_key(tip.clone(), &OpenUsage, window, cx))
                        .on_click(cx.listener(|this, _, _, cx| this.open_view(Kind::Usage, cx))),
                )
            })
    }

    /// The folded rail's foot: the gear alone.
    pub(crate) fn render_strip_foot(&self, p: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let on = self.model.tabs.view().is_some();
        v_flex()
            .w_full()
            .h(px(FOOT))
            .flex_none()
            .items_center()
            .justify_center()
            .border_t_1()
            .border_color(p.hair)
            .child(self.gear_button(on, p, cx))
    }

    fn gear_button(&self, on: bool, p: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let (rest, hover) = (if on { p.you_bar } else { p.dim_ch }, if on { p.you_bar } else { p.prose_ch });
        div()
            .id("gear")
            .group("gear")
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(gear(rest, Some(hover)))
            .tooltip(|window, cx| crate::overlay::tip("Settings and Usage", window, cx))
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                let dismissed = this.gear_dismissed.take();
                if let ClickEvent::Mouse(m) = ev
                    && dismissed == Some(m.down.position)
                {
                    return;
                }
                this.gear_menu = !this.gear_menu;
                cx.notify();
            }))
    }

    /// The gear's menu, above it: a [`crate::menu::Menu`] of two items with
    /// their keys, drawn as every menu is.
    pub(crate) fn render_gear_menu(&self, folded: bool, p: &Palette, cx: &Context<Self>) -> impl IntoElement {
        use crate::menu::{At, Item, Menu};
        let (ks, ku) = key_names();
        let items = vec![Item::new(Kind::Settings, "Settings").key(ks), Item::new(Kind::Usage, "Usage").key(ku)];
        let menu = Menu::new(items, At::Point(Point::default()), false);
        // Above the gear: it rises from below (fluid.md §3.10).
        let phase = match self.gear_leaving.filter(|_| !self.gear_menu) {
            Some(at) => crate::menu::Phase::leave(&self.fx, at, 1.).unwrap_or(crate::menu::Phase { strength: 0., dy: 0., live: false }),
            None => crate::menu::Phase::enter(&self.fx, self.gear_at, 1.),
        };
        let pick = |this: &mut AppView, kind, _, _: &mut Window, cx: &mut Context<AppView>| this.open_view(kind, cx);
        let close = |this: &mut AppView, ev: &MouseDownEvent| {
            this.gear_dismissed = Some(ev.position);
            this.gear_menu = false;
        };
        div()
            .absolute()
            .left(px(if folded { 6. } else { 14. }))
            .bottom(px(FOOT + 4.))
            .child(crate::menu::render("gear-menu", &menu, p, pick, close, phase, &self.fx, cx).w(px(300.)))
    }
}

/// The actions' fallbacks when the view does not have the focus (as the
/// tab keys': [`crate::app`]).
pub(crate) fn view_fallbacks(view: WeakEntity<AppView>, window: AnyWindowHandle, cx: &mut App) {
    let v = view.clone();
    cx.on_action(move |_: &OpenSettings, cx| {
        if !crate::app::dispatching(window, cx) {
            return cx.propagate();
        }
        let _ = v.update(cx, |v, cx| v.open_view(Kind::Settings, cx));
    });
    cx.on_action(move |_: &OpenUsage, cx| {
        if !crate::app::dispatching(window, cx) {
            return cx.propagate();
        }
        let _ = view.update(cx, |v, cx| v.open_view(Kind::Usage, cx));
    });
}
#[cfg(test)]
mod tests {
    // Not `super::*`: gpui_kit's `test` attribute would shadow the built-in.
    use super::{Answer, ConfigOrder, DashUi, locality, probe_in, view_keys};
    use crate::dash::{ConfigSnapshot, Fail, Info, Source, Target};
    use crate::model::Daemon;
    use crate::telemetry::{self, Channel, Found, Hello};
    use std::path::{Path, PathBuf};
    use synaps_client::discovery::DaemonInfo;

    fn info(pid: u32, socket: &str) -> DaemonInfo {
        entry(pid, socket, None, "0.11.1")
    }

    fn entry(pid: u32, socket: &str, profile: Option<&str>, version: &str) -> DaemonInfo {
        serde_json::from_value(
            serde_json::json!({"pid": pid, "protocol_version": 3, "daemon_version": version, "profile": profile, "socket": socket}),
        )
        .unwrap()
    }

    /// A `Welcome` from the default daemon, version 0.11.1.
    fn daemon(pid: u32) -> Daemon {
        Daemon { version: "0.11.1".into(), profile: None, pid }
    }

    const YES: fn(u32) -> bool = |_| true;

    /// H2: one rule for every launch kind: a registry entry with the
    /// Welcome's pid and the resolved socket, of a daemon process here.
    #[test]
    fn local_is_a_registry_entry_with_this_pid_and_socket() {
        let sock = Path::new("/run/x/daemon.sock");
        let reg = [info(7, "/run/x/daemon.sock")];
        assert_eq!(locality(Some(sock), &reg, &daemon(7), YES), Ok(()));
        // An empty registry is never local, whatever the launch was.
        assert!(locality(Some(sock), &[], &daemon(7), YES).unwrap_err().contains("no registry entry"));
        // The ssh-forward recipe: a forward at the conventional path. The
        // remote's pid is in no entry here (or a stale entry has another pid).
        assert!(locality(Some(sock), &[info(4242, "/run/x/daemon.sock")], &daemon(7), YES).unwrap_err().contains("pid 7"));
        // The pid is a registry's, but for another socket (a forward placed elsewhere).
        let fwd = Path::new("/tmp/avante.sock");
        assert!(locality(Some(fwd), &reg, &daemon(7), YES).unwrap_err().contains("another socket"));
        // A stale entry whose pid happens to match: not a daemon process here.
        assert!(locality(Some(sock), &reg, &daemon(7), |_| false).unwrap_err().contains("not a daemon process"));
        // An older daemon that says no pid.
        assert!(locality(Some(sock), &[info(0, "/run/x/daemon.sock")], &daemon(0), YES).is_err());
        assert!(locality(None, &reg, &daemon(7), YES).is_err());
    }

    /// N-L3: the pid alone does not bind. A crashed default daemon's stale
    /// `daemon.json` (pid Q, `run/daemon.sock`), Q reused by a local
    /// `--profile work` daemon (its own `daemon-work.json`, pid Q), and a
    /// forward at `run/daemon.sock` to a remote whose pid is also Q: two
    /// entries claim Q, so not proven. With one entry, its profile and
    /// version must be the `Welcome`'s.
    #[test]
    fn local_needs_one_entry_with_the_welcomes_profile_and_version() {
        let sock = Path::new("/run/x/daemon.sock");
        let stale = entry(9, "/run/x/daemon.sock", None, "0.11.1");
        let work = entry(9, "/run/x/daemon-work.sock", Some("work"), "0.11.1");
        let why = locality(Some(sock), &[stale.clone(), work.clone()], &daemon(9), YES).unwrap_err();
        assert_eq!(why, "2 registry entries on this machine claim pid 9 (one is stale)");
        // One entry: the profile must be the Welcome's (none and "" are the default).
        let named = Daemon { profile: Some("work".into()), ..daemon(9) };
        let w = Path::new("/run/x/daemon-work.sock");
        assert_eq!(locality(Some(w), std::slice::from_ref(&work), &named, YES), Ok(()));
        let why = locality(Some(sock), &[entry(9, "/run/x/daemon.sock", Some("work"), "0.11.1")], &daemon(9), YES).unwrap_err();
        assert_eq!(why, "this machine's registry entry for pid 9 is profile work, the daemon says default");
        assert_eq!(locality(Some(sock), &[entry(9, "/run/x/daemon.sock", Some(""), "0.11.1")], &daemon(9), YES), Ok(()));
        // And its version (an entry with none, from an older daemon: not proven).
        let why = locality(Some(sock), &[entry(9, "/run/x/daemon.sock", None, "0.10.0")], &daemon(9), YES).unwrap_err();
        assert_eq!(why, "this machine's registry entry for pid 9 is version 0.10.0, the daemon says 0.11.1");
        let old: DaemonInfo =
            serde_json::from_value(serde_json::json!({"pid": 9, "protocol_version": 3, "socket": "/run/x/daemon.sock"})).unwrap();
        assert!(locality(Some(sock), &[old], &daemon(9), YES).unwrap_err().contains("version unknown"));
        assert_eq!(locality(Some(sock), &[stale], &daemon(9), YES), Ok(()));
    }

    /// The probe on a real run dir: a forward put at the conventional
    /// `run/daemon-p.sock` with no registry entry (the spec's ssh recipe;
    /// with the remote's URL file copied next to it) is remote, and neither
    /// that URL file nor the local config is read; with this process's own
    /// entry for that socket it is proven only if the pid is a daemon here.
    #[test]
    fn a_forward_at_the_conventional_path_is_remote() {
        let dir = std::env::temp_dir().join(format!("sd-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("synaps-dash-p.url"), "http://127.0.0.1:7801/?token=ab\n").unwrap();
        let sock = dir.join("daemon-p.sock");
        let me = std::process::id();
        let welcome = Daemon { version: "0.11.1".into(), profile: Some("p".into()), pid: me };
        let probe = |flag: Option<&str>| probe_in(&dir, &dir, Some(sock.clone()), flag, Some(welcome.clone()), None, None);
        let p = probe(None);
        assert!(p.local.as_ref().unwrap().as_ref().unwrap_err().contains("no registry entry"), "{:?}", p.local);
        assert!(p.found.is_none() && p.reference.is_none(), "a remote daemon's URL file and config are never read");
        // `--dash` still serves Usage for it (read-only: the gate's source check).
        assert!(matches!(probe(Some("http://127.0.0.1:7717")).found, Some(Ok((_, Source::Flag)))));
        // An empty registry dir: the same.
        std::fs::write(dir.join("daemon-q.json"), "not json").unwrap();
        assert!(probe(None).local.unwrap().is_err());
        // This process's own entry for that socket.
        let entry = serde_json::json!({"pid": me, "protocol_version": 3, "daemon_version": "0.11.1", "profile": "p", "socket": sock});
        std::fs::write(dir.join("daemon-p.json"), entry.to_string()).unwrap();
        let p = probe(None);
        if cfg!(target_os = "linux") {
            // The test binary is no `daemon` process: proven not local.
            assert!(p.local.unwrap().unwrap_err().contains("not a daemon process"));
        } else {
            assert_eq!(p.local, Some(Ok(())));
            assert!(matches!(p.found, Some(Ok((_, Source::UrlFile(_))))));
            assert!(p.reference.unwrap().values.unwrap().is_empty());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    fn target(url: &str) -> Target {
        Target::parse(url).unwrap()
    }

    /// A dash every link of which is proven: the gate is open.
    fn proven() -> DashUi {
        DashUi {
            local: Some(Ok(())),
            found: Some(Ok((target("http://127.0.0.1:7801/?token=ab"), Source::UrlFile(PathBuf::from("/run/synaps-dash-p.url"))))),
            serves: Some(Ok(Info { pid: 7, profile: Some("p".into()) })),
            answer: Answer::Up,
            config: Some(ConfigSnapshot { writable: true, ..Default::default() }),
            ..Default::default()
        }
    }

    /// H1 + H2: config is writable only when every link is proven; each
    /// unproven link says so.
    #[test]
    fn config_is_writable_only_when_every_link_is_proven() {
        let me = Some((7, Some("p")));
        assert_eq!(proven().config_gate(me), Ok(()));
        let why = |d: DashUi, daemon: Option<(u32, Option<&str>)>| d.config_gate(daemon).unwrap_err();
        assert!(why(proven(), None).contains("not connected"));
        // The daemon is not provably here.
        assert!(why(DashUi { local: None, ..proven() }, me).contains("checking"));
        assert!(
            why(DashUi { local: Some(Err("no registry entry on this machine has its pid 7".into())), ..proven() }, me)
                .contains("not provably on this machine: no registry entry")
        );
        // A local daemon with `--dash` (avante's dash from bella): read-only, always.
        let flag = DashUi { found: Some(Ok((target("http://127.0.0.1:7717/?token=ab"), Source::Flag))), ..proven() };
        assert_eq!(why(flag, me), "the dash is --dash, not this daemon's own");
        for src in [Source::Env, Source::Setting] {
            let d = DashUi { found: Some(Ok((target("http://127.0.0.1:7717/?token=ab"), src))), ..proven() };
            assert!(why(d, me).contains("not this daemon's own"));
        }
        assert!(why(DashUi { found: None, ..proven() }, me).contains("no synaps-dash"));
        // The URL file's dash serves another daemon (a copied URL file, a
        // stale one), or does not say.
        let other = DashUi { serves: Some(Ok(Info { pid: 8, profile: Some("p".into()) })), ..proven() };
        assert_eq!(why(other, me), "the dash serves pid 8 (p), not this daemon's pid 7 (p)");
        let profile = DashUi { serves: Some(Ok(Info { pid: 7, profile: None })), ..proven() };
        assert!(why(profile, me).contains("(default), not this daemon's pid 7 (p)"));
        assert!(why(DashUi { serves: None, ..proven() }, me).contains("asking"));
        assert!(why(DashUi { serves: Some(Err("401".into())), ..proven() }, me).contains("did not say"));
        // Down, not read, or no lock.
        assert!(why(DashUi { answer: Answer::Down(Fail::Token), ..proven() }, me).contains("not answering"));
        assert!(why(DashUi { config: None, ..proven() }, me).contains("not read"));
        assert!(why(DashUi { config: Some(ConfigSnapshot::default()), ..proven() }, me).contains("cannot lock"));
        // The default daemon: no profile on either side.
        let default = DashUi { serves: Some(Ok(Info { pid: 7, profile: None })), ..proven() };
        assert_eq!(default.config_gate(Some((7, None))), Ok(()));
        assert_eq!(
            DashUi { serves: Some(Ok(Info { pid: 7, profile: Some(String::new()) })), ..proven() }.config_gate(Some((7, None))),
            Ok(())
        );
        // A pid of 0 (an older daemon) never matches.
        let zero = DashUi { serves: Some(Ok(Info { pid: 0, profile: None })), ..proven() };
        assert!(zero.config_gate(Some((0, None))).is_err());
    }

    /// A socket answering `info` for the daemon `pid` (`profile`, version
    /// 0.13.0), its writes `config_set`.
    fn socket(pid: u64, profile: Option<&str>, config_set: &str) -> Found {
        let hello: Hello = serde_json::from_value(serde_json::json!({
            "service": "synaps-telemetry", "protocol": 1,
            "daemon": {"pid": pid, "profile": profile, "daemon_version": "0.13.0"}, "config_set": config_set
        }))
        .unwrap();
        Found { path: PathBuf::from("/run/user/1000/synaps-telemetry-avante.sock"), via: telemetry::Via::Env, hello }
    }

    /// Every link of the socket's gate proven, for a daemon on another
    /// machine (its socket forwarded): the gate is open.
    fn proven_socket() -> DashUi {
        DashUi {
            local: Some(Err("no registry entry on this machine has its pid 7".into())),
            telemetry: Some(Ok(socket(7, Some("p"), "on"))),
            serves: Some(Ok(Info { pid: 7, profile: Some("p".into()) })),
            answer: Answer::Up,
            config: Some(ConfigSnapshot { writable: true, ..Default::default() }),
            ..Default::default()
        }
    }

    /// The socket's gate: the daemon its `info` names (pid, profile and
    /// version: [`Hello::serving`]), its daemon's say-so for writes
    /// (`config_set`), its answer and the file's lock; not where the
    /// daemon runs. Each mismatch says so in one line.
    #[test]
    fn the_sockets_gate_is_its_info_not_where_the_daemon_runs() {
        let me = Some((7, Some("p")));
        let why = |d: DashUi| d.config_gate(me).unwrap_err();
        assert_eq!(proven_socket().config_gate(me), Ok(()), "a remote daemon's config writes over its socket");
        assert_eq!(DashUi { local: Some(Ok(())), ..proven_socket() }.config_gate(me), Ok(()), "a local one's too");
        assert_eq!(DashUi { local: None, ..proven_socket() }.config_gate(me), Ok(()), "where it runs is not asked");
        assert!(proven_socket().config_gate(None).unwrap_err().contains("not connected"));
        // Another daemon: its pid, its profile, its version.
        assert_eq!(
            why(DashUi { serves: Some(Ok(Info { pid: 8, profile: Some("p".into()) })), ..proven_socket() }),
            "synaps-dash's socket serves pid 8 (p), not this daemon's pid 7 (p)"
        );
        assert_eq!(
            why(DashUi { serves: Some(Ok(Info { pid: 7, profile: None })), ..proven_socket() }),
            "synaps-dash's socket serves pid 7 (default), not this daemon's pid 7 (p)"
        );
        let version = socket(7, Some("p"), "on").hello.serving(Some("0.12.0"));
        assert_eq!(
            why(DashUi { serves: Some(version), ..proven_socket() }),
            "synaps-telemetry serves pid 7 (p) version 0.13.0, this daemon says 0.12.0"
        );
        assert_eq!(why(DashUi { serves: None, ..proven_socket() }), "asking synaps-dash which daemon it serves");
        assert_eq!(
            why(DashUi { serves: Some(Ok(Info { pid: 0, profile: None })), ..proven_socket() }).split(',').next(),
            Some("synaps-dash's socket serves pid 0 (default)")
        );
        // Its daemon's config says no.
        assert_eq!(why(DashUi { telemetry: Some(Ok(socket(7, Some("p"), "off"))), ..proven_socket() }), telemetry::WRITES_OFF);
        // A read's own `info` is its proof (a parked write's), not the one
        // the find had.
        let d = proven_socket();
        let off = socket(7, Some("p"), "off").hello;
        assert_eq!(d.gate_on(me, d.serves.as_ref(), d.config.as_ref(), Some(&off)), Err(telemetry::WRITES_OFF.into()));
        // Down, not read, or no lock.
        assert!(why(DashUi { answer: Answer::Down(Fail::Unreachable("x".into())), ..proven_socket() }).contains("not answering"));
        assert!(why(DashUi { config: None, ..proven_socket() }).contains("not read"));
        assert!(why(DashUi { config: Some(ConfigSnapshot::default()), ..proven_socket() }).contains("cannot lock"));
        // A socket that did not answer is not the channel: the dash's gate,
        // as it was (a remote daemon's dash, read-only).
        assert_eq!(DashUi { telemetry: Some(Err("closed before answering".into())), ..proven() }.config_gate(me), Ok(()));
        let remote_dash = DashUi { telemetry: Some(Err("x".into())), local: Some(Err("not here".into())), ..proven() };
        assert!(why(remote_dash).contains("not provably on this machine"));
    }

    /// A socket's config is shown only for the daemon it serves; another's
    /// says whose.
    #[test]
    fn a_sockets_config_shows_only_for_its_daemon() {
        let me = Some((7, Some("p")));
        assert!(proven_socket().config_of(me).is_some() && proven_socket().config_foreign(me).is_none());
        let other = DashUi { serves: Some(Ok(Info { pid: 8, profile: Some("p".into()) })), ..proven_socket() };
        assert!(other.config_of(me).is_none());
        assert_eq!(other.config_foreign(me).unwrap(), "the dash serves pid 8 (p), not this daemon");
        let version = DashUi { serves: Some(socket(7, Some("p"), "on").hello.serving(Some("0.12.0"))), ..proven_socket() };
        assert!(version.config_of(me).is_none());
        assert_eq!(version.config_foreign(me).unwrap(), "synaps-telemetry serves pid 7 (p) version 0.13.0, this daemon says 0.12.0");
    }

    /// The channel: the socket that answered, else the dash; with neither,
    /// what Usage says.
    #[test]
    fn the_socket_first_then_the_dash() {
        let sock = Channel::Socket(PathBuf::from("/run/user/1000/synaps-telemetry-avante.sock"));
        assert_eq!(proven_socket().channel(), Some(sock));
        assert_eq!(
            DashUi { telemetry: Some(Err("x".into())), ..proven() }.channel(),
            Some(Channel::Dash(target("http://127.0.0.1:7801/?token=ab")))
        );
        let gone = "~/.synaps-cli/run/synaps-telemetry.sock: No such file or directory (os error 2)";
        let none = DashUi { telemetry: Some(Err(gone.into())), ..DashUi::default() };
        assert_eq!(none.channel(), None);
        assert_eq!(none.no_channel(), format!("synaps-dash is not reachable: {gone}"));
        assert_eq!(DashUi::default().no_channel(), "synaps-dash is not reachable: no socket or URL for it");
        assert_eq!(
            DashUi { found: Some(Err("bad host".into())), telemetry: Some(Err(gone.into())), ..DashUi::default() }.no_channel(),
            "bad host"
        );
    }

    /// A find: a socket that answers `info` as synaps-telemetry protocol 1
    /// is the channel, and the dash is not used; one that does not (none
    /// there, another protocol) leaves the dash as found, and says why.
    #[cfg(unix)]
    #[test]
    fn a_find_takes_the_socket_that_answers_else_the_dash() {
        use super::Probe;
        use crate::telemetry::fake::{self, Server};
        let dash = || Some(Ok((target("http://127.0.0.1:7801/?token=ab"), Source::UrlFile(PathBuf::from("/run/synaps-dash.url")))));
        let probe = |local: bool| Probe {
            socket: None,
            local: Some(if local { Ok(()) } else { Err("remote".into()) }),
            telemetry: None,
            found: dash(),
            reference: None,
        };
        let (empty, _g) = fake::nowhere("probe-run");
        let run = empty.parent().unwrap();
        // A remote daemon's forward that answers: the socket.
        let s = Server::new("probe", fake::hello(7, None, "0.13.0", "on"), serde_json::json!({}));
        let env = s.path.display().to_string();
        let mut p = probe(false);
        p.ask_socket(run, None, None, Some(&env), false);
        assert!(
            matches!(&p.telemetry, Some(Ok(f)) if f.via == telemetry::Via::Env && f.path == s.path && f.hello.writes()),
            "{:?}",
            p.telemetry
        );
        assert!(p.found.is_none(), "the dash is not used");
        // `--telemetry-socket`, for a local daemon too.
        let mut p = probe(true);
        p.ask_socket(run, None, Some(&env), None, false);
        assert!(matches!(&p.telemetry, Some(Ok(f)) if f.via == telemetry::Via::Flag));
        // A local daemon with no socket in its run dir (its dash not yet the
        // headless one): the dash stands in, and why. Its environment is
        // not read.
        let mut p = probe(true);
        p.ask_socket(run, None, None, Some(&env), false);
        assert!(matches!(&p.telemetry, Some(Err(e)) if e.contains("synaps-telemetry.sock: No such file")), "{:?}", p.telemetry);
        assert_eq!(p.found, dash());
        // The same, once a socket answered for this daemon: down, no
        // stand-in (Shady #135 P2).
        let mut p = probe(true);
        p.ask_socket(run, None, None, Some(&env), true);
        assert!(matches!(&p.telemetry, Some(Err(_))) && p.found.is_none(), "{:?}", p.found);
        // Another protocol: not used, and nothing stands in for it (a
        // forward, or the run dir's: there, not ours).
        let mut h = fake::hello(7, None, "0.13.0", "on");
        h["protocol"] = 2.into();
        let two = Server::new("probe-two", h, serde_json::json!({}));
        let mut p = probe(false);
        p.ask_socket(run, None, None, Some(&two.path.display().to_string()), false);
        assert!(matches!(&p.telemetry, Some(Err(e)) if e.ends_with("protocol 2; this app speaks protocol 1")), "{:?}", p.telemetry);
        assert!(p.found.is_none(), "{:?}", p.found);
        let mut p = probe(true);
        p.ask_socket(two.path.parent().unwrap(), None, None, None, false);
        assert!(matches!(&p.telemetry, Some(Err(e)) if e.ends_with("protocol 2; this app speaks protocol 1")), "{:?}", p.telemetry);
        assert!(p.found.is_none(), "{:?}", p.found);
        // A forward named and not there: the one meant, no stand-in.
        let mut p = probe(false);
        p.ask_socket(run, None, None, Some(&empty.display().to_string()), false);
        assert!(matches!(&p.telemetry, Some(Err(e)) if e.contains("No such file")) && p.found.is_none(), "{:?}", p.found);
        // A remote daemon and no forward named: nothing asked.
        let mut p = probe(false);
        p.ask_socket(run, None, None, None, false);
        assert!(p.telemetry.is_none() && p.found == dash());
    }

    /// N-M1: a dash's config shows as this daemon's only when `/api/info`
    /// names its pid and profile. Avante's dash read for a forwarded jade
    /// (or any dash serving another daemon) shows `—`, and says whose it is.
    #[test]
    fn config_shows_only_for_the_daemon_the_dash_serves() {
        let me = Some((7, Some("p")));
        // The daemon's own dash (local, or a remote's own forwarded): shown.
        assert!(proven().config_of(me).is_some() && proven().config_foreign(me).is_none());
        let remote = DashUi {
            local: Some(Err("no registry entry on this machine has its pid 7".into())),
            found: Some(Ok((target("http://127.0.0.1:7717/?token=ab"), Source::Flag))),
            ..proven()
        };
        assert!(remote.config_of(me).is_some(), "a remote's own dash: read-only, but its values are this daemon's");
        // Another daemon's dash: never shown, and the line says whose.
        let avante = DashUi { serves: Some(Ok(Info { pid: 4242, profile: None })), ..remote };
        assert!(avante.config_of(me).is_none());
        assert_eq!(avante.config_foreign(me).as_deref(), Some("the dash serves pid 4242 (default), not this daemon"));
        let other_profile = DashUi { serves: Some(Ok(Info { pid: 7, profile: Some("work".into()) })), ..proven() };
        assert!(other_profile.config_of(me).is_none());
        assert_eq!(other_profile.config_foreign(me).as_deref(), Some("the dash serves pid 7 (work), not this daemon"));
        // A dash that does not say (an older one, a refusal): not shown either.
        for serves in [None, Some(Err("404".to_string()))] {
            let d = DashUi { serves, ..proven() };
            assert!(d.config_of(me).is_none());
            assert!(d.config_foreign(me).unwrap().starts_with("the dash did not say which daemon it serves"));
        }
        // Nothing read: nothing to say. Not connected: nothing is this daemon's.
        assert_eq!(DashUi { config: None, ..proven() }.config_foreign(me), None);
        assert!(proven().config_of(None).is_none());
    }

    /// M2: one write in flight, the latest value per key queued, replies
    /// applied in request order, no read while a write is out.
    #[test]
    fn config_requests_apply_in_the_order_made() {
        let mut o = ConfigOrder::default();
        let get = o.read().unwrap();
        // Two quick picks on one key, and another key.
        let first = o.write("cache_ttl", Some("1h".into())).unwrap();
        assert!(o.write("cache_ttl", Some("5m".into())).is_none() && o.write("api_retries", Some("4".into())).is_none());
        assert!(o.write("cache_ttl", Some("hybrid".into())).is_none(), "replaces the queued 5m");
        assert!(o.read().is_none() && o.writing(), "no read while a write is out");
        // The write's reply lands first, then the older read's: dropped.
        assert!(o.fresh(first.0));
        assert!(!o.fresh(get), "a snapshot older than one applied");
        let (newer, next) = o.written();
        assert!(newer, "cache_ttl stays sending: a newer value is queued");
        // In the order of the latest picks: api_retries, then cache_ttl's last value.
        let next = next.unwrap();
        assert_eq!((next.1, next.2.as_deref()), ("api_retries", Some("4")));
        assert!(o.fresh(next.0));
        let (newer, next) = o.written();
        assert!(!newer);
        let next = next.unwrap();
        assert_eq!((next.1, next.2.as_deref()), ("cache_ttl", Some("hybrid")), "never the older 5m");
        assert!(o.fresh(next.0));
        assert!(o.written() == (false, None) && !o.writing());
        // Another dash: what was on its way is stale, the queue goes.
        let w = o.write("bash_timeout", Some("9".into())).unwrap();
        assert!(o.write("bash_timeout", Some("10".into())).is_none());
        o.reset();
        assert!(!o.fresh(w.0));
        assert_eq!(o.written(), (false, None));
    }

    /// Round 4 (Shady #113, P2-2): a queued write whose gate closed waits,
    /// parked, nothing out: a read goes, a new write queues behind it, and
    /// it resumes in order or goes whole.
    #[test]
    fn parked_writes_wait_for_a_read_then_go_on_in_order() {
        let mut o = ConfigOrder::default();
        let a = o.write("cache_ttl", Some("1h".into())).unwrap();
        assert!(o.write("api_retries", Some("4".into())).is_none());
        assert!(o.fresh(a.0));
        let (_, next) = o.written();
        o.park(next.unwrap());
        assert!(o.parked() && !o.writing(), "parked: nothing out");
        let get = o.read().expect("a read goes while writes are parked");
        assert!(o.write("cache_ttl", Some("5m".into())).is_none(), "a new write queues behind the parked");
        assert_eq!(o.waiting().collect::<Vec<_>>(), [("api_retries", Some("4")), ("cache_ttl", Some("5m"))]);
        assert!(o.fresh(get));
        let n = o.resume().unwrap();
        assert_eq!((n.1, n.2.as_deref()), ("api_retries", Some("4")), "the parked first");
        assert!(o.writing() && !o.parked() && o.resume().is_none(), "one out");
        assert!(o.fresh(n.0));
        let (_, next) = o.written();
        o.park(next.unwrap());
        assert_eq!(o.abandon(), ["cache_ttl"], "what waited goes, its keys said");
        assert!(!o.parked() && !o.writing() && o.resume().is_none());
    }

    #[test]
    fn view_keys_parse() {
        for (mac, linux) in [(false, true), (false, false), (true, false)] {
            let (a, b, c) = view_keys(mac, linux);
            assert_eq!(c.is_some(), linux, "Ctrl+Alt+U on Linux only (AltGr on Windows)");
            for k in [Some(a), Some(b), c].into_iter().flatten() {
                gpui_kit::Keystroke::parse(k).unwrap_or_else(|e| panic!("{k}: {e:?}"));
            }
        }
    }
}
