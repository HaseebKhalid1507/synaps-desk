//! App control's lane, the desk's side wired into the window (D2a-2):
//! the registry glue (D2a-1), and the window's grant, its lane, its turns,
//! STOP and the audit file.
//!
//! - **The grant** (§4.2): Off or Any for this window, switched by the
//!   user alone, never saved. Switching it on mints a grant, shows the
//!   chip and starts the lane; Off and STOP end it in one UI turn.
//! - **Nothing until then** (§1.7): a window whose Any was never on holds
//!   no [`Ctl`]: no thread, socket, timer, table or summary.
//! - **The lane** runs while the window has Any: where to dial is found
//!   off the UI thread ([`synaps_client::control::candidate`]), and the
//!   control thread is started there. Its messages wake the window, which
//!   takes one a turn ([`AppView::control_turn`]) through the desk side's
//!   [`Desk::turn`], with the window as its [`Reads`].
//! - **Ended:** the thread is told to close (never joined); the replay
//!   table and its one timer linger until the newest entry expires, then
//!   the whole [`Ctl`] is freed.
//! - **The audit file** (§4.5): the ring's new lines, appended off the UI
//!   thread to `control-audit.jsonl` beside the settings file, 1 MiB, two
//!   generations.
//!
//! Verbs (D2a-3): [`Reads::run`] hands each one the table lets run to
//! [`AppView::control_run`] (`crate::control_route`), in the same turn.
//!
//! **Waits** (§3.5, §4.4 G2, G4 and G5, §5.3): a verb refused `busy` by
//! a pane or a side that needs the user (G2: `needs_you`), by something
//! under way (G4: `gesture`, `restoring`; `attaching` once a gate gives
//! it) or by the pointer's lease (G5: `pointer`) is [`Ran::Wait`]: the
//! desk holds it and runs it again until its `--wait` is up. Nothing
//! loops and nothing blocks: the window's one timer is armed for the
//! desk's next wake (a waiter's time, the lease's end), and events nudge
//! the pump ([`AppView::control_nudge`]: any update of the window, the
//! pointer's moves and release, a landing). The pump runs a waiting call
//! again only if its verdict changed since it last looked (its plan and
//! the gates judged again, nothing run), or its time came.
#![cfg_attr(not(unix), allow(dead_code, reason = "no control lane on Windows before D6: nothing there takes a turn"))]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};

use cards_spec::control::frame::{DaemonLife, DeskCall, Failure, Summary};
use cards_spec::control::{Code, DeskId, GrantId, HOST_MAX, RequestId, Why as WireWhy, WindowId};
use gpui_kit::*;
use serde_json::{Map, Value};
use synaps_client::control::queue::Rx;
use synaps_client::control::{Desk, Fences, Known, Ran, Reads, Reply, ToDesk};

use crate::app::AppView;
use crate::commands::{Effects, Kind, SPECS, Spec, listing};
use crate::control_route::Verdict;
use crate::control_state::StateRead;

/// A call lights the chip while it runs and this long after (§4.5).
pub(crate) const LIT: Duration = Duration::from_secs(20);
/// A read's dot on the chip.
pub(crate) const READ_DOT: Duration = Duration::from_secs(10);
/// The timer's least wait: whatever it is armed for, it never fires at
/// once (a timer for now would arm another, for ever).
const WAKE_MIN: Duration = Duration::from_millis(1);
/// The audit file, beside the settings file; at this size it becomes
/// the previous generation (`.1`), and a new one starts.
pub(crate) const AUDIT_FILE: &str = "control-audit.jsonl";
pub(crate) const AUDIT_FILE_MAX: u64 = 1 << 20;
/// Lines waiting for the audit file's thread; past it a line is dropped.
const AUDIT_QUEUE: usize = 512;
/// The refusals a call waits out (§3.5, §4.4): G2's, which clears as the
/// user answers, and G4's and G5's, which clear by themselves. Every other
/// refusal answers at once.
pub(crate) const WAITS: [WireWhy; 5] = [WireWhy::NeedsYou, WireWhy::Gesture, WireWhy::Restoring, WireWhy::Attaching, WireWhy::Pointer];

/// A refusal a call waits out: `busy` for one of [`WAITS`].
pub(crate) fn waits(f: &Failure) -> bool {
    f.fault.code() == Code::Busy && f.fault.why().is_some_and(|w| WAITS.contains(&w))
}

/// A waiting call's verdict as it was last looked at: its id, and what it
/// would get if it ran then (`Ok`: it would commit).
type Judged = (RequestId, Verdict);

/// Some waiting call's verdict, among those still waiting, is the buttons
/// not known alone (6b-3: the chip's note).
fn noted(judged: &[Judged], desk: &Desk) -> bool {
    judged.iter().any(|(id, v)| matches!(v, Err((_, true))) && desk.parked().any(|c| c.request_id == *id))
}

/// Why a window can't switch Any on here.
pub(crate) const NO_LANE_OS: &str = "no control lane on this OS yet";
pub(crate) const NO_DAEMON: &str = "not connected to a daemon";

/// This process's one window (F1).
pub(crate) fn w1() -> WindowId {
    WindowId::new(1).expect("1 is a window")
}

/// Where the lane is, for the row and the chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// No window has Any: nothing is looked for.
    Idle,
    /// Being looked for, off the UI thread.
    Finding,
    /// No proven daemon here, and no forward.
    Nowhere,
    /// The thread couldn't start.
    Failed(String),
    /// The thread runs.
    Up,
}

/// The window's app control, from the first time Any is switched on until
/// the last of it expires.
pub(crate) struct Ctl {
    pub(crate) desk: Desk,
    me: DeskId,
    pub(crate) daemon: DaemonLife,
    /// The daemon's host, as the row and the chip name it.
    pub(crate) host: SharedString,
    pub(crate) found: Found,
    #[cfg(unix)]
    lane: Option<synaps_client::control::lane::Lane>,
    rx: Option<Rx>,
    _pump: Option<Task<()>>,
    /// Wakes the pump: the lane's own wake-up.
    pub(crate) wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The waiting calls' verdicts, last looked at.
    judged: Vec<Judged>,
    /// A waiting call is held for the pointer's buttons not known alone
    /// (6b-3): the window says so, and what clears it ([`noted`]). Set as
    /// the waiting calls are looked at, and as any leaves (a turn, STOP,
    /// Off), each of which redraws the window.
    pub(crate) note: bool,
    timer: Option<Task<()>>,
    /// The last verb call (the chip brightens) and the last read (its dot).
    pub(crate) lit: Option<Instant>,
    pub(crate) read: Option<Instant>,
    /// The summary last given the lane.
    pub(crate) summary: Option<Summary>,
    /// Audit lines handed to the file so far, and its thread's queue.
    written: u64,
    file: Option<SyncSender<String>>,
    /// The window's summary given the lane again on any change while
    /// this state lives (§1.6): observed from Any's first switch on, never
    /// before (§1.7: a desk that never enables watches nothing).
    publish: Option<Subscription>,
    /// Tests: replies with no lane to take them.
    #[cfg(test)]
    pub(crate) kept: Vec<Reply>,
    #[cfg(test)]
    pub(crate) inject: Option<synaps_client::control::queue::Tx>,
    /// Tests: how many times the timer has fired.
    #[cfg(test)]
    pub(crate) woke: u32,
}

/// However the window's control goes, its grants end before its lane is
/// let go ([`Ctl::teardown`]).
impl Drop for Ctl {
    fn drop(&mut self) {
        self.teardown();
    }
}

impl Ctl {
    fn new(me: DeskId, daemon: DaemonLife, now: Instant) -> Ctl {
        Ctl {
            desk: Desk::new(me, daemon.clone(), Arc::new(Fences::new()), now),
            me,
            daemon,
            host: daemon_host(),
            found: Found::Idle,
            #[cfg(unix)]
            lane: None,
            rx: None,
            _pump: None,
            wake: None,
            judged: Vec::new(),
            note: false,
            timer: None,
            lit: None,
            read: None,
            summary: None,
            written: 0,
            file: None,
            publish: None,
            #[cfg(test)]
            kept: Vec::new(),
            #[cfg(test)]
            inject: None,
            #[cfg(test)]
            woke: 0,
        }
    }

    /// A reply, to the lane that brought its call.
    fn send(&mut self, r: Reply) {
        self.answer(r, None);
    }

    /// A reply, to the lane that brought its call; `state`'s read, if it is
    /// `state`'s answer, made its `result` there as the lane's thread takes
    /// it, off the window's (§5.3), within the lane's allowance for them
    /// (past it, `overloaded`, its read dropped now).
    fn answer(&mut self, r: Reply, state: Option<StateRead>) {
        #[cfg(unix)]
        if let Some(l) = &self.lane {
            match state {
                Some(s) => {
                    let weight = s.weight();
                    // The budget's telemetry: each made there, timed.
                    #[cfg(feature = "control-budget")]
                    let later: synaps_client::control::lane::Later = Box::new(move || crate::control_budget::made(move || s.value()));
                    #[cfg(not(feature = "control-budget"))]
                    let later: synaps_client::control::lane::Later = Box::new(move || s.value());
                    l.reply_later(r, weight, later);
                }
                None => l.reply(r),
            }
            return;
        }
        // Tests, with no lane: made on a thread of their own, as the lane's
        // would make it.
        #[cfg(test)]
        {
            let mut r = r;
            if let (Some(s), Ok(answer)) = (state, r.outcome.as_mut()) {
                answer["result"] = std::thread::spawn(move || s.value()).join().expect("made");
            }
            self.kept.push(r);
        }
        #[cfg(not(test))]
        drop((r, state));
    }

    /// The pump, woken if a call waits or a reply is held: it looks again.
    pub(crate) fn nudge(&self) {
        if self.desk.waiting()
            && let Some(w) = &self.wake
        {
            w();
        }
    }

    /// Attach `seq` landed as `attach` at `now`, told outside any turn (the
    /// daemon's answer, a release): the receipts waiting on it say so, a
    /// reply held for it is due (the pump, woken), and an audit line it
    /// makes (a landing after STOP, §4.5) goes to the file's queue now, as
    /// a turn's settle would hand it on: no turn may follow, STOP having
    /// closed the lane (Shady #273 B1). The queue is the file's own,
    /// bounded and never waited on.
    pub(crate) fn landed(&mut self, now: Instant, seq: u64, attach: synaps_client::control::table::Attach) {
        self.desk.landed(now, seq, attach);
        self.audit_out();
        self.nudge();
    }

    /// The window's control goes (the window closes, the app quits, or this
    /// state is freed): every grant ends in the fences first, as Off ends
    /// one, so a read made under it and not yet begun is refused at its
    /// write, never written; then the lane is told to close. Nothing is
    /// joined or flushed (§4.5).
    pub(crate) fn teardown(&mut self) {
        self.desk.teardown();
        self.close();
    }

    /// The lane: told to close at its next wake, never joined. The pump
    /// goes first, so the thread's last wake (its connection closed) wakes
    /// nothing.
    fn close(&mut self) {
        self._pump = None;
        self.wake = None;
        self.rx = None;
        #[cfg(unix)]
        if let Some(l) = self.lane.take() {
            l.close();
        }
        self.summary = None;
        self.found = Found::Idle;
    }

    /// The ring's new lines, to the file's thread (started on the first).
    fn audit_out(&mut self) {
        let pushed = self.desk.audit().pushed();
        if pushed == self.written {
            return;
        }
        if self.file.is_none() {
            self.file = audit_file(crate::theme::settings_path().map(|p| p.with_file_name(AUDIT_FILE)));
        }
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        if let Some(tx) = &self.file {
            for l in self.desk.audit().since(self.written) {
                let mut v = l.to_json();
                v["at"] = at.into();
                v["desk"] = Value::String(self.me.to_string());
                let _ = tx.try_send(v.to_string());
            }
        }
        self.written = pushed;
    }

    /// The chip is lit (a call within [`LIT`]) / shows a read's dot.
    pub(crate) fn lit_at(&self, now: Instant) -> bool {
        self.lit.is_some_and(|t| now < t + LIT)
    }

    pub(crate) fn dot_at(&self, now: Instant) -> bool {
        self.read.is_some_and(|t| now < t + READ_DOT)
    }

    /// The lane as the row says it.
    pub(crate) fn words(&self) -> String {
        let host = &self.host;
        match &self.found {
            Found::Idle => String::new(),
            Found::Finding => format!("looking for the control lane on {host}"),
            Found::Nowhere => format!("no control lane on {host}"),
            Found::Failed(e) => format!("no control lane on {host}: {e}"),
            #[cfg(unix)]
            Found::Up => match self.lane.as_ref().map(synaps_client::control::lane::Lane::status) {
                Some(synaps_client::control::lane::Status::Ready(_)) => format!("connected to the control lane on {host}"),
                Some(synaps_client::control::lane::Status::Dialing(why)) if why != "dialing" => {
                    format!("no control lane on {host}: {why}; trying again")
                }
                _ => format!("connecting to the control lane on {host}"),
            },
            #[cfg(not(unix))]
            Found::Up => String::new(),
        }
    }
}

/// The audit file's thread: appends each line, and at [`AUDIT_FILE_MAX`]
/// moves the file to `.1` (the previous generation, replaced) and starts
/// another. It ends when the window's control state does. A file it
/// can't open drops what it was given: the audit is a record, not
/// forensics (§4.5), and the ring still holds it.
fn audit_file(path: Option<PathBuf>) -> Option<SyncSender<String>> {
    let path = path?;
    let (tx, rx) = sync_channel::<String>(AUDIT_QUEUE);
    std::thread::Builder::new()
        .name("synaps-desk audit".into())
        .spawn(move || {
            use std::io::Write as _;
            // The settings folder, made if the settings were never saved.
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let open = || std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
            let mut f = open();
            let mut size = std::fs::metadata(&path).map_or(0, |m| m.len());
            for line in rx {
                let n = line.len() as u64 + 1;
                if size > 0 && size + n > AUDIT_FILE_MAX {
                    drop(f.take());
                    let _ = std::fs::rename(&path, path.with_extension("jsonl.1"));
                    f = open();
                    size = 0;
                }
                if let Some(file) = f.as_mut()
                    && writeln!(file, "{line}").is_ok()
                {
                    size += n;
                }
            }
        })
        .ok()?;
    Some(tx)
}

/// The daemon's host as the row names it (§4.2): the launcher's, for a
/// daemon it forwards from another machine; else this machine's.
pub(crate) fn daemon_host() -> SharedString {
    daemon_host_in(std::env::var(crate::model_list::ENV_HOST).ok())
}

/// [`daemon_host`], the launcher's host being `remote`.
fn daemon_host_in(remote: Option<String>) -> SharedString {
    remote.map(|h| host_label(&h)).filter(|h| !h.is_empty()).unwrap_or_else(desk_host).into()
}

/// This machine's host label, in the wire's grammar (`desk.hello`'s
/// `host`): letters, digits, `.`, `_` and `-`, at most 64 bytes.
pub(crate) fn desk_host() -> String {
    let h = host_label(&hostname().unwrap_or_default());
    if h.is_empty() { "desk".into() } else { h }
}

pub(crate) fn host_label(s: &str) -> String {
    s.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).take(HOST_MAX).collect()
}

fn hostname() -> Option<String> {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: the buffer is ours, and its length is what's passed.
        let r = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        (r == 0).then(|| String::from_utf8(buf[..end].to_vec()).ok()).flatten()
    }
    #[cfg(not(unix))]
    std::env::var("COMPUTERNAME").ok()
}

/// Eight bytes the OS's hasher keys make hard to guess: a grant (§4.2).
fn random8() -> [u8; 8] {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.write_u32(std::process::id());
    h.finish().to_le_bytes()
}

/// The lane's wake-up for the window's pump: what the lane's thread calls
/// once it has queued a message, and what the pump awaits. It holds one:
/// wakes coalesce, and the pump takes every queued message after each.
pub(crate) fn lane_wake() -> (Arc<dyn Fn() + Send + Sync>, async_channel::Receiver<()>) {
    let (wake, woken) = async_channel::bounded::<()>(1);
    let notify = move || {
        let _ = wake.try_send(());
    };
    (Arc::new(notify), woken)
}

/// The window, as the desk side reads and drives it in a turn.
struct Here<'a, 'b> {
    v: &'a mut AppView,
    grant: Option<GrantId>,
    window: &'a mut Window,
    cx: &'a mut Context<'b, AppView>,
    /// `state`'s read in this turn ([`Reads::state`]), for its answer.
    state: std::cell::Cell<Option<StateRead>>,
}

impl Reads for Here<'_, '_> {
    fn known(&self, cmd: &str) -> Known {
        known(cmd)
    }

    fn rev(&mut self, _: WindowId) -> u64 {
        self.v.rev()
    }

    /// Read now; fitted and made JSON as the lane's thread takes its
    /// answer, off this turn (§5.3, [`Ctl::answer`]). Until then the
    /// answer's `result` is null.
    fn state(&self, _: WindowId, args: &Map<String, Value>) -> Result<Value, Failure> {
        let read = self.v.control_state_read(&self.v.ctl_names, self.grant, args, self.window, self.cx)?;
        self.state.set(Some(read));
        Ok(Value::Null)
    }

    fn run(&mut self, _: WindowId, _: GrantId, call: &DeskCall) -> Ran {
        match self.v.control_run(call, self.window, self.cx) {
            Ok(r) => Ran::Committed(r),
            Err(f) if waits(&f) => {
                // G5 clears at the lease's end (a held button is G4's,
                // which comes first); buttons not known, on X11, when its
                // probe may be asked again (`AppView::lane_reask`, as this
                // call is refused again); the rest when an event says so.
                let now = Instant::now();
                let again = match f.fault.why() {
                    Some(WireWhy::Pointer) => self.v.lane.lease_left(now),
                    Some(WireWhy::Gesture) => self.v.lane.reask_at().map(|t| t.saturating_duration_since(now)),
                    _ => None,
                };
                Ran::Wait { failure: f, again }
            }
            Err(f) => Ran::Refused(f),
        }
    }

    fn commands(&self, _: WindowId, all: bool) -> Value {
        commands(all, |id| self.v.command_off(id))
    }

    fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
        verbatim(cmd, arg, value)
    }
}

impl AppView {
    /// This window has Any.
    pub(crate) fn control_on(&self) -> bool {
        self.ctl.as_ref().is_some_and(|c| c.desk.grant(w1()).is_some())
    }

    /// Who this desk is and its daemon's lifetime: the client's, once its
    /// `Welcome` came.
    fn control_identity(&self) -> Option<(DeskId, DaemonLife)> {
        let found = self.client.as_ref().and_then(|c| {
            let l = c.life()?;
            Some((DeskId::parse(c.instance())?, DaemonLife { boot_id: l.boot_id, generation: l.generation, pid: l.pid }))
        });
        // Tests: the synthetic transport has no `Welcome`.
        #[cfg(test)]
        let found = found.or_else(|| test_daemon::DAEMON.with(|d| d.borrow().clone()));
        // The turn budget's harness: its own, with no daemon.
        #[cfg(all(feature = "control-budget", unix))]
        let found = found.or_else(crate::control_budget::identity);
        found
    }

    /// Why this window can't have Any now, if it can't.
    pub(crate) fn control_off_why(&self) -> Option<&'static str> {
        if !cfg!(unix) {
            Some(NO_LANE_OS)
        } else if self.control_identity().is_none() {
            Some(NO_DAEMON)
        } else {
            None
        }
    }

    /// The user switched Any on for this window (§4.2): a grant, the chip,
    /// and the lane looked for.
    pub(crate) fn control_any(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<GrantId, &'static str> {
        if let Some(why) = self.control_off_why() {
            return Err(why);
        }
        let (me, daemon) = self.control_identity().ok_or(NO_DAEMON)?;
        // A table left from another daemon's lifetime, its grants all
        // ended: a fresh start.
        if self.ctl.as_ref().is_some_and(|c| c.daemon != daemon && !c.desk.any()) {
            self.ctl = None;
        }
        let now = cx.background_executor().now();
        // G4's press, G5's pointer and re-aim's, watched from now on.
        self.lane_watch(cx);
        let ctl = self.ctl.get_or_insert_with(|| Box::new(Ctl::new(me, daemon, now)));
        if ctl.publish.is_none() {
            ctl.publish = Some(cx.observe_self(|v, _| v.control_publish()));
        }
        let g = ctl.desk.enable(w1(), random8()).ok_or(NO_DAEMON)?;
        ctl.host = daemon_host();
        self.control_dial(window, cx);
        self.control_settle(cx);
        Ok(g)
    }

    /// The user switched this window's Any off: its grant ends (§4.5).
    pub(crate) fn control_off(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if let Some(c) = self.ctl.as_mut() {
            c.desk.disable(w1());
            // Its waiting calls answered, never run, before the lane goes.
            for r in c.desk.cut_now(now) {
                c.send(r);
            }
            c.note = noted(&c.judged, &c.desk);
        }
        self.control_settle(cx);
    }

    /// The window closes, or the app quits: its control ends at once,
    /// its grants first ([`Ctl::teardown`]).
    pub(crate) fn control_teardown(&mut self) {
        if let Some(c) = self.ctl.as_mut() {
            c.teardown();
        }
    }

    /// STOP (§4.5), in this one UI turn: every grant ends and the epoch
    /// moves; Waiting and Refused entries die; the lane is told to close.
    pub(crate) fn control_stop(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(c) = self.ctl.as_mut() else { return };
        c.desk.stop();
        // Its waiting calls answered `cancelled: stopped`, never run, and
        // its held replies as their receipts stand, before the lane goes.
        for r in c.desk.cut_now(now) {
            c.send(r);
        }
        c.note = noted(&c.judged, &c.desk);
        self.control_settle(cx);
    }

    /// After a grant changed or a turn ran: the lane closed if no window
    /// has Any, the summary given, the audit's new lines written, the
    /// timer to the next expiry, and everything freed once nothing is
    /// left to expire.
    fn control_settle(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.ctl.as_mut() else { return };
        if !c.desk.any() {
            c.close();
        }
        self.control_publish();
        let Some(c) = self.ctl.as_mut() else { return };
        c.audit_out();
        self.control_timer(cx);
        cx.notify();
    }

    /// The summary given the lane again if it changed (§1.6): after a
    /// control turn, and after any update of the window while the lane is
    /// up (the user's tabs, panes and chats too: `AppView::new` observes
    /// it). Nothing while there's no lane: it never starts one, or a
    /// timer. The lane sends the latest at most 4 times a second.
    pub(crate) fn control_publish(&mut self) {
        self.control_nudge();
        #[cfg(unix)]
        {
            use cards_spec::control::target::Chat;
            if self.ctl.as_ref().is_none_or(|c| c.lane.is_none()) {
                return;
            }
            let showing: Vec<Chat> = if self.control_on() {
                self.panes.iter().filter_map(|p| self.tabs_of(p).current()?.session.as_deref().and_then(Chat::parse)).collect()
            } else {
                Vec::new()
            };
            let Some(c) = self.ctl.as_mut() else { return };
            let Some(l) = &c.lane else { return };
            let s = c.desk.summary(&[(w1(), showing)]);
            if c.summary.as_ref() != Some(&s) {
                l.summary(s.clone());
                c.summary = Some(s);
            }
        }
    }

    /// The pump looks again, if a call waits or a reply is held (§5.3):
    /// what a waiting call waits on may have cleared. Cheap, and nothing
    /// without a waiting call.
    pub(crate) fn control_nudge(&self) {
        if let Some(c) = &self.ctl {
            c.nudge();
        }
    }

    /// The one timer: the table's next expiry, the desk's next wake (a
    /// waiter's time, the lease's end), or (while the chip is up) its light
    /// or dot going out. None due and no grant: the control state is freed.
    fn control_timer(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(c) = self.ctl.as_mut() else { return };
        let chip = c.desk.any();
        let light = [c.lit.map(|t| t + LIT), c.read.map(|t| t + READ_DOT)].into_iter().flatten().filter(|_| chip);
        let next = c.desk.tick(now).into_iter().chain(c.desk.next_wake()).chain(light).filter(|t| *t > now).min();
        match next {
            Some(at) => {
                c.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(at.saturating_duration_since(now).max(WAKE_MIN)).await;
                    let _ = this.update(cx, |v, cx| {
                        #[cfg(test)]
                        if let Some(c) = v.ctl.as_mut() {
                            c.woke += 1;
                        }
                        v.control_timer(cx);
                        v.control_nudge();
                        cx.notify();
                    });
                }));
            }
            None if !c.desk.any() && c.desk.table().is_empty() && !c.desk.waiting() => {
                // The last of it is gone (§1.7, Stopped): nothing lingers.
                c.audit_out();
                self.ctl = None;
            }
            None => c.timer = None,
        }
    }

    /// Where to dial, found off the UI thread, then the lane started.
    fn control_dial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.ctl.as_mut() else { return };
        if c.found != Found::Idle {
            return;
        }
        c.found = Found::Finding;
        let launch = self.dash.launch.clone();
        let daemon = self.model.daemon.clone();
        let env = std::env::var(synaps_client::control::ENV_SOCKET).ok();
        cx.spawn_in(window, async move |this, cx| {
            let at = cx
                .background_spawn(async move {
                    let local = daemon.as_ref().is_some_and(|d| crate::views::daemon_here(&launch, d).is_ok());
                    let profile = daemon.as_ref().and_then(|d| d.profile.clone());
                    let run = synaps_client::discovery::run_dir();
                    synaps_client::control::candidate(local, &run, profile.as_deref(), launch.control_flag.as_deref(), env.as_deref())
                })
                .await;
            let _ = this.update_in(cx, |v, window, cx| v.control_found(at.map(|(p, _)| p), window, cx));
        })
        .detach();
    }

    /// The lane's socket is `at` (none: nowhere): the thread started, its
    /// messages waking this window's turns.
    fn control_found(&mut self, at: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.ctl.as_mut() else { return };
        if c.found != Found::Finding {
            return;
        }
        if !c.desk.any() {
            c.found = Found::Idle;
            return;
        }
        let Some(path) = at else {
            c.found = Found::Nowhere;
            cx.notify();
            return;
        };
        #[cfg(unix)]
        {
            use synaps_client::control::lane::{Config, Lane};
            let (tx, rx) = synaps_client::control::queue::to_desk();
            let (notify, woken) = lane_wake();
            let hello = cards_spec::control::frame::DeskHello {
                instance: c.me,
                host: desk_host(),
                version: env!("CARGO_PKG_VERSION").into(),
                daemon: c.daemon.clone(),
            };
            c.wake = Some(notify.clone());
            let cfg = Config::new(path, synaps_client::peer::uid(), hello, notify);
            match Lane::start(cfg, c.desk.fences().clone(), c.desk.summary(&[]), tx) {
                Ok(lane) => {
                    c.lane = Some(lane);
                    c.rx = Some(rx);
                    c.found = Found::Up;
                    c._pump = Some(cx.spawn_in(window, async move |this, cx| {
                        while woken.recv().await.is_ok() {
                            // One message a turn; the next after a yield. The
                            // turn budget's harness times each turn whole.
                            loop {
                                #[cfg(feature = "control-budget")]
                                let t = crate::control_budget::start();
                                let took = this.update_in(cx, |v, window, cx| v.control_turn(window, cx));
                                #[cfg(feature = "control-budget")]
                                crate::control_budget::end(t, &took);
                                let Ok(true) = took else { break };
                                cx.background_executor().timer(Duration::ZERO).await;
                            }
                        }
                    }));
                }
                Err(e) => c.found = Found::Failed(e.to_string()),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (path, window);
            c.found = Found::Failed(NO_LANE_OS.into());
        }
        self.control_settle(cx);
    }

    /// One message from the lane, or else the desk's waits, in this UI turn
    /// (§5.3): whether there was anything to do. The waits run when their
    /// time came, or when a waiting call's verdict changed since the last
    /// look: each (at most `WAITING_PER_WINDOW`) aimed, planned and judged
    /// by the gates again as the window is now, nothing run
    /// ([`AppView::control_verdict`]), so whatever its plan or a gate reads
    /// is what it waits on (Shady #244 R2). A call that still can't run
    /// changes nothing.
    pub(crate) fn control_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mut c) = self.ctl.take() else { return false };
        let now = cx.background_executor().now();
        if c.desk.waiting() {
            let judged: Vec<Judged> =
                c.desk.parked().map(|call| (call.request_id.clone(), self.control_verdict(call, window, cx))).collect();
            if c.judged != judged {
                c.judged = judged;
                c.note = noted(&c.judged, &c.desk);
                c.desk.poke();
            }
        }
        let msg = c.rx.as_ref().and_then(|rx| rx.try_recv().ok());
        #[cfg(all(feature = "control-budget", unix))]
        crate::control_budget::message(msg.as_ref(), if c.desk.waiting() { c.judged.len() } else { 0 });
        if msg.is_none() && !c.desk.due(now) {
            self.ctl = Some(c);
            return false;
        }
        let read = match &msg {
            Some(ToDesk::Call { call, .. }) => Some(call.cmd.is_read()),
            _ => None,
        };
        let call = match &msg {
            Some(ToDesk::Call { conn, id, .. }) => Some((*conn, *id)),
            _ => None,
        };
        self.control_names();
        let grant = c.desk.grant(w1());
        self.ctl_landed = Some(Vec::new());
        let mut here = Here { v: &mut *self, grant, window: &mut *window, cx: &mut *cx, state: std::cell::Cell::new(None) };
        let replies: Vec<Reply> = match msg {
            Some(msg) => c.desk.turn(now, msg, &mut here).into_iter().collect(),
            None => c.desk.wake(now, &mut here),
        };
        // `state`'s read, for its call's answer: a read never waits, so
        // only a call's turn reads it.
        let state = here.state.take();
        debug_assert!(state.is_none() || call.is_some(), "state read in a turn with no call");
        let mut state = state.zip(call);
        // What landed meanwhile, in the table before any replay reads it;
        // an audit line it makes goes to the file with this turn's settle.
        for (seq, attach) in self.ctl_landed.take().unwrap_or_default() {
            c.desk.landed(now, seq, attach);
        }
        match read {
            Some(true) => c.read = Some(now),
            Some(false) => c.lit = Some(now),
            None if !replies.is_empty() => c.lit = Some(now),
            None => {}
        }
        for r in replies {
            let its = state.take_if(|(_, call)| *call == (r.conn, r.id)).map(|(s, _)| s);
            c.answer(r, its);
        }
        debug_assert!(state.is_none(), "state's read went with its answer");
        // Those answered, cancelled or out of time wait no more.
        c.note = noted(&c.judged, &c.desk);
        self.ctl = Some(c);
        // A call that waits on notifies too: the nudge that follows finds
        // nothing changed, and runs nothing.
        self.control_settle(cx);
        true
    }

    /// Tests: the lane's wake-ups go unheard (its pump dropped), and its
    /// messages wait for `control_turn` to be called by hand. The test
    /// scheduler takes no wake from another thread, and the lane's thread
    /// wakes the pump with each call.
    #[cfg(test)]
    pub(crate) fn control_by_hand(&mut self) {
        if let Some(c) = self.ctl.as_mut() {
            c._pump = None;
        }
    }

    /// Tests: a channel standing in for the lane's thread.
    #[cfg(test)]
    pub(crate) fn control_inject(&mut self) -> synaps_client::control::queue::Tx {
        let c = self.ctl.as_mut().expect("Any is on");
        if let Some(tx) = &c.inject {
            return tx.clone();
        }
        let (tx, rx) = synaps_client::control::queue::to_desk();
        c.rx = Some(rx);
        c.inject = Some(tx.clone());
        tx
    }

    /// Tests: the audit file's queue, its far end the test's (Shady #273
    /// B1): the lines handed to the file from now on, as its thread would
    /// take them, bounded as its is.
    #[cfg(test)]
    pub(crate) fn control_audit_tap(&mut self) -> std::sync::mpsc::Receiver<String> {
        let c = self.ctl.as_mut().expect("Any is on");
        let (tx, rx) = sync_channel(AUDIT_QUEUE);
        c.file = Some(tx);
        rx
    }

    /// Tests: the lane is gone (STOP, the last grant's Off): no lane, no
    /// pump, nothing to wake one, no call or reply waiting.
    #[cfg(test)]
    pub(crate) fn control_lane_gone(&self) -> bool {
        self.ctl.as_ref().is_some_and(|c| {
            #[cfg(unix)]
            if c.lane.is_some() {
                return false;
            }
            c._pump.is_none() && c.wake.is_none() && c.rx.is_none() && !c.desk.waiting()
        })
    }
}

/// Tests: the daemon a window's synthetic client stands for (`None`: not
/// connected), this thread's.
#[cfg(test)]
pub(crate) mod test_daemon {
    use std::cell::RefCell;

    use cards_spec::control::DeskId;
    use cards_spec::control::frame::DaemonLife;

    thread_local! {
        pub(crate) static DAEMON: RefCell<Option<(DeskId, DaemonLife)>> =
            RefCell::new(Some((DeskId::mint([7; 16]), life("b-test"))));
    }

    pub(crate) fn life(boot: &str) -> DaemonLife {
        DaemonLife { boot_id: boot.into(), generation: 1, pid: 1 }
    }

    pub(crate) fn set(d: Option<(DeskId, DaemonLife)>) {
        DAEMON.with(|x| *x.borrow_mut() = d);
    }
}

/// What the registry says `cmd` is: a read, an agent verb, the user's
/// alone, or nothing it knows.
pub(crate) fn known(cmd: &str) -> Known {
    SPECS.iter().find(|s| s.id == cmd).map_or(Known::Unknown, kind)
}

/// A Spec's kind: the user's alone if it says so or has no agent
/// version; else a read if it only reads; else an agent verb.
fn kind(s: &Spec) -> Known {
    if s.effects.has(Effects::USER_ONLY) || s.agent.is_none() {
        Known::UserOnly
    } else if s.effects == Effects::READ {
        Known::Read
    } else {
        Known::Agent
    }
}

/// The `commands` read: the registry as `fixtures/commands.json` gives it,
/// with each Spec's `off` evaluated for the target (§3.1): why it can't run
/// there now ([`AppView::command_off`]), else null; without `--all`, the
/// Specs an agent may run.
pub(crate) fn commands(all: bool, off: impl Fn(&str) -> Option<&'static str>) -> Value {
    let Value::Array(specs) = pick(listing(), all) else { unreachable!("the listing is an array") };
    let with_off = |mut s: Value| {
        let why = s["id"].as_str().and_then(&off);
        s["off"] = why.into();
        s
    };
    Value::Array(specs.into_iter().map(with_off).collect())
}

/// A listing's Specs: all of them, or those with an agent version.
fn pick(listing: Value, all: bool) -> Value {
    let Value::Array(specs) = listing else { unreachable!("the listing is an array") };
    Value::Array(specs.into_iter().filter(|s| all || !s["agent"].is_null()).collect())
}

/// `value` is one of `cmd`'s `arg`'s enum words.
pub(crate) fn verbatim(cmd: &str, arg: &str, value: &str) -> bool {
    let Some(spec) = SPECS.iter().find(|s| s.id == cmd) else { return false };
    spec.args.iter().any(|a| a.name == arg && matches!(a.kind, Kind::OneOf(words) if words.contains(&value)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use cards_spec::control::frame::{BOOT_ID_MAX, Cmd, DaemonLife, DeskCall, Failure, WINDOWS_MAX, reply};
    use cards_spec::control::{BootTag, Clock, Code, DeskId, Fault, GrantId, RelayBoot, RequestId, STATE_MAX, Why, WindowId};
    use serde_json::{Map, Value, json};
    use synaps_client::control::{Desk, Fences, Known, Reads, ToDesk};

    use crate::commands::{AgentVariant, Effects, Spec};
    use crate::control_state::ROOM;

    /// The refusals a call waits out (§3.5, §4.4): `busy` for G2's, G4's
    /// and G5's reasons alone; every other `busy` (unsent text, no room,
    /// the fold) at once, and every other code: the focused pane
    /// (`not_allowed`), `stale`, `not_found`.
    #[test]
    fn the_control_waits_are_g2s_g4s_and_g5s_busy_alone() {
        let f = |fault: Fault| super::waits(&Failure::new(fault, "x"));
        for why in [Why::NeedsYou, Why::Gesture, Why::Restoring, Why::Attaching, Why::Pointer] {
            assert!(f(Fault::with(Code::Busy, why)), "{why}");
        }
        for why in [Why::UnsentText, Why::NoRoom, Why::Fold] {
            assert!(!f(Fault::with(Code::Busy, why)), "{why}");
        }
        assert!(!f(Fault::with(Code::NotAllowed, Why::FocusedPane)));
        assert!(!f(Fault::plain(Code::Stale)) && !f(Fault::plain(Code::NotFound)));
    }

    struct Registry;

    impl Reads for Registry {
        fn known(&self, cmd: &str) -> Known {
            super::known(cmd)
        }

        fn rev(&mut self, _: WindowId) -> u64 {
            1
        }

        fn state(&self, _: WindowId, _: &Map<String, Value>) -> Result<Value, Failure> {
            Err(Failure::new(Fault::with(Code::Unsupported, Why::Phase), "D2a-2"))
        }

        fn commands(&self, _: WindowId, all: bool) -> Value {
            super::commands(all, |_| None)
        }

        fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
            super::verbatim(cmd, arg, value)
        }
    }

    /// A window whose `state` is a string exactly [`ROOM`] long, its
    /// `rev` the largest there is.
    struct AtRoom;

    impl Reads for AtRoom {
        fn known(&self, cmd: &str) -> Known {
            super::known(cmd)
        }

        fn rev(&mut self, _: WindowId) -> u64 {
            u64::MAX
        }

        fn state(&self, _: WindowId, _: &Map<String, Value>) -> Result<Value, Failure> {
            Ok(Value::String("x".repeat(ROOM - 2)))
        }

        fn commands(&self, _: WindowId, all: bool) -> Value {
            super::commands(all, |_| None)
        }

        fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
            super::verbatim(cmd, arg, value)
        }
    }

    /// A state at its room, in the widest frame the desk puts round it
    /// (every id, count and the daemon's boot id at their longest, the
    /// last window the desk takes), is a
    /// reply line within `STATE_MAX`, its newline included.
    #[test]
    fn a_state_at_its_room_is_a_reply_within_state_max() {
        let base = Instant::now();
        let life = DaemonLife { boot_id: "b".repeat(BOOT_ID_MAX), generation: u64::MAX, pid: u32::MAX };
        let mut desk = Desk::new(DeskId::mint([7; 16]), life, Arc::new(Fences::new()), base);
        let w = WindowId::new(WINDOWS_MAX as u64).unwrap();
        let grant: GrantId = desk.enable(w, [3; 8]).unwrap();
        let call = DeskCall {
            request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: u64::MAX }, [1; 16]),
            target: None,
            cmd: Cmd::parse("state").unwrap(),
            args: Map::new(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 1_000,
            window: w,
            grant,
            peer_pid: None,
        };
        let at = base + Duration::from_millis(1);
        let msg = ToDesk::Call { conn: u64::MAX, id: u64::MAX, call: Box::new(call), relay_boot: RelayBoot::mint([2; 16]), at };
        let r = desk.turn(at, msg, &mut AtRoom).unwrap();
        let out = r.outcome.unwrap();
        assert_eq!(serde_json::to_string(&out["result"]).unwrap().len(), ROOM);
        let line = reply(r.id, Ok(&out));
        assert!(line.len() <= STATE_MAX, "{} bytes", line.len());
    }

    /// A fresh directory of this test's own.
    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("synaps-audit-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The lines the audit file's thread has written, in the file and its
    /// previous generation, once `want` of them are there (10 s at most).
    fn written(path: &std::path::Path, want: usize) -> (usize, usize) {
        let lines = |p: &std::path::Path| std::fs::read_to_string(p).map_or(0, |t| t.lines().count());
        let old = path.with_extension("jsonl.1");
        let by = Instant::now() + Duration::from_secs(10);
        while lines(path) + lines(&old) < want && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(20));
        }
        // What's still on its way would show in another 100 ms.
        std::thread::sleep(Duration::from_millis(100));
        (lines(&old), lines(path))
    }

    /// The roll is exact: lines filling 1 MiB to the byte stay in the
    /// file; the next one starts a new file. A first line past 1 MiB is
    /// written to the fresh file, with no previous generation made.
    #[test]
    fn the_audit_file_rolls_exactly_at_1_mib() {
        let d = dir("exact");
        let path = d.join(super::AUDIT_FILE);
        let tx = super::audit_file(Some(path.clone())).unwrap();
        let line = "y".repeat(1023);
        for _ in 0..1_024 {
            tx.send(line.clone()).unwrap();
        }
        assert_eq!(written(&path, 1_024), (0, 1_024), "1,024 lines of 1,024 B: exactly 1 MiB, kept");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), super::AUDIT_FILE_MAX);
        tx.send(line).unwrap();
        assert_eq!(written(&path, 1_025), (1_024, 1));
        drop(tx);
        let d = dir("big");
        // Its folder not made yet (the settings never saved): made.
        let path = d.join("synaps-desktop").join(super::AUDIT_FILE);
        let tx = super::audit_file(Some(path.clone())).unwrap();
        tx.send("z".repeat(super::AUDIT_FILE_MAX as usize + 10)).unwrap();
        assert_eq!(written(&path, 1), (0, 1));
        assert!(!path.with_extension("jsonl.1").exists(), "nothing to roll");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The chip's light and dot: on from the call for exactly 20 s and
    /// 10 s; the lane in words as the row says it.
    #[test]
    fn the_chips_light_and_the_lanes_words() {
        let t = Instant::now();
        let mut c = super::Ctl::new(DeskId::mint([3; 16]), super::test_daemon::life("b"), t);
        assert!(!c.lit_at(t) && !c.dot_at(t), "nothing yet");
        (c.lit, c.read) = (Some(t), Some(t));
        let ns = Duration::from_nanos(1);
        assert!(c.lit_at(t) && c.lit_at(t + super::LIT - ns) && !c.lit_at(t + super::LIT));
        assert!(c.dot_at(t) && c.dot_at(t + super::READ_DOT - ns) && !c.dot_at(t + super::READ_DOT));
        c.host = "bella".into();
        let mut said = Vec::new();
        for f in [super::Found::Idle, super::Found::Finding, super::Found::Nowhere, super::Found::Failed("no room".into())] {
            c.found = f;
            said.push(c.words());
        }
        assert_eq!(said, ["", "looking for the control lane on bella", "no control lane on bella", "no control lane on bella: no room"]);
    }

    /// The host a row names: the launcher's for a daemon it forwards (in
    /// the wire's grammar), else this machine's, which is the OS's name.
    #[test]
    fn the_daemons_host_is_the_launchers_else_this_machines() {
        let here = super::desk_host();
        assert_eq!(super::daemon_host_in(Some(" bella\n".into())).as_ref(), "bella");
        assert_eq!(super::daemon_host_in(Some(" \n".into())).as_ref(), here);
        assert_eq!(super::daemon_host_in(None).as_ref(), here);
        let os = super::hostname().expect("the OS names this machine");
        assert!(!os.is_empty() && !os.contains('\0'), "{os:?}");
        assert_eq!(here, super::host_label(&os));
        #[cfg(target_os = "linux")]
        assert_eq!(os, std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap().trim());
    }

    /// A lane that can't be reached: the row says why, and that it keeps
    /// trying.
    #[cfg(unix)]
    #[test]
    fn a_lane_out_of_reach_says_why() {
        use cards_spec::control::frame::DeskHello;
        use synaps_client::control::lane::{Config, Lane};
        let d = dir("gone");
        let me = DeskId::mint([3; 16]);
        let life = super::test_daemon::life("b");
        let mut c = super::Ctl::new(me, life.clone(), Instant::now());
        let hello = DeskHello { instance: me, host: "desk".into(), version: "0".into(), daemon: life };
        let cfg = Config::new(d.join("none.sock"), synaps_client::peer::uid(), hello, Arc::new(|| {}));
        let (tx, _rx) = synaps_client::control::queue::with(8, 8);
        c.lane = Some(Lane::start(cfg, c.desk.fences().clone(), c.desk.summary(&[]), tx).unwrap());
        (c.found, c.host) = (super::Found::Up, "bella".into());
        let by = Instant::now() + Duration::from_secs(5);
        while !c.words().ends_with("; trying again") && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(10));
        }
        let said = c.words();
        assert!(said.starts_with("no control lane on bella: ") && said.ends_with("; trying again"), "{said}");
        c.close();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A grant's eight bytes are fresh each time.
    #[test]
    fn grants_are_fresh() {
        let (a, b) = (super::random8(), super::random8());
        assert_ne!(a, b);
        assert!(a != [0; 8] && a != [1; 8]);
    }

    /// §4.5: the audit file's thread appends each line; at 1 MiB the file
    /// becomes the previous generation (one kept) and a new one starts;
    /// neither is ever past 1 MiB.
    #[test]
    fn the_audit_file_rolls_at_1_mib_and_keeps_two() {
        let dir = dir("roll");
        let path = dir.join(super::AUDIT_FILE);
        let tx = super::audit_file(Some(path.clone())).expect("a thread");
        let line = "x".repeat(999);
        for _ in 0..1_100 {
            tx.send(line.clone()).unwrap();
        }
        drop(tx);
        let old = path.with_extension("jsonl.1");
        let lines = |p: &std::path::Path| std::fs::read_to_string(p).map_or(0, |t| t.lines().count());
        let by = Instant::now() + Duration::from_secs(10);
        while lines(&path) + lines(&old) < 1_100 && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(20));
        }
        // 1,000 B a line: 1,048 fill the first MiB.
        assert_eq!((lines(&old), lines(&path)), (1_048, 52));
        for p in [&path, &old] {
            assert!(std::fs::metadata(p).unwrap().len() <= super::AUDIT_FILE_MAX, "{p:?}");
        }
        // No settings path: no file, nothing started.
        assert!(super::audit_file(None).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The host a row names and `desk.hello` says: the wire's grammar.
    #[test]
    fn a_host_label_is_the_wires() {
        assert_eq!(super::host_label(" avante\n"), "avante");
        assert_eq!(super::host_label("bella.local"), "bella.local");
        assert_eq!(super::host_label("a b/c;d"), "abcd");
        assert_eq!(super::host_label(&"h".repeat(100)).len(), cards_spec::control::HOST_MAX);
        assert!(!super::desk_host().is_empty());
    }

    /// Every kind, on Specs of the test's own (today's registry has no
    /// user-only Spec, and every Spec has an agent version).
    #[test]
    fn a_specs_kind_is_its_effects_and_agent_version() {
        let spec = |effects, agent: Option<Effects>| Spec {
            id: "x.y",
            title: "",
            summary: "",
            args: &[],
            effects,
            agent: agent.map(|effects| AgentVariant { effects, how: "" }),
            rows: &[],
        };
        assert_eq!(super::kind(&spec(Effects::READ, Some(Effects::READ))), Known::Read);
        assert_eq!(super::kind(&spec(Effects::LAYOUT, Some(Effects::LAYOUT))), Known::Agent);
        assert_eq!(super::kind(&spec(Effects::LAYOUT.and(Effects::USER_ONLY), Some(Effects::LAYOUT))), Known::UserOnly);
        assert_eq!(super::kind(&spec(Effects::READ.and(Effects::USER_ONLY), Some(Effects::READ))), Known::UserOnly);
        assert_eq!(super::kind(&spec(Effects::LAYOUT, None)), Known::UserOnly, "no agent version");
        assert_eq!(super::kind(&spec(Effects::READ, None)), Known::UserOnly);
        let listing = json!([{ "id": "a", "agent": { "how": "" } }, { "id": "b", "agent": null }]);
        assert_eq!(super::pick(listing.clone(), true), listing);
        assert_eq!(super::pick(listing, false), json!([{ "id": "a", "agent": { "how": "" } }]), "an agent's: those it may run");
    }

    #[test]
    fn the_registry_says_what_each_command_is() {
        assert_eq!(super::known("pane.split"), Known::Agent);
        assert_eq!(super::known("session.open"), Known::Agent);
        for read in ["state", "commands", "log"] {
            assert_eq!(super::known(read), Known::Read, "{read}");
        }
        assert_eq!(super::known("chat.send"), Known::Unknown);
        assert!(super::verbatim("pane.split", "side", "right"));
        assert!(!super::verbatim("pane.split", "side", "left"), "not one of its words");
        assert!(!super::verbatim("pane.split", "pane", "right"), "another arg's kind");
        assert!(!super::verbatim("session.open", "chat", "zero-1"), "a chat's name is free text");
        assert!(!super::verbatim("nope", "side", "right"));
    }

    /// The lane's `commands` read, through the desk side's turn, is the
    /// registry's golden listing, each Spec with its `off` (null: nothing
    /// off here).
    #[test]
    fn the_commands_read_is_the_registry() {
        let listed: Value = serde_json::from_str(include_str!("../fixtures/commands.json")).unwrap();
        let Value::Array(specs) = listed else { panic!("the listing is an array") };
        let on = |mut s: Value| {
            s.as_object_mut().unwrap().insert("off".into(), Value::Null);
            s
        };
        let golden = Value::Array(specs.into_iter().map(on).collect());
        assert_eq!(super::commands(true, |_| None), golden);
        // Off where the window says so; the rest null.
        let off = super::commands(true, |id| (id == "pane.close").then_some("one pane"));
        let offs: Vec<(&str, &Value)> = off.as_array().unwrap().iter().map(|s| (s["id"].as_str().unwrap(), &s["off"])).collect();
        assert!(offs.iter().all(|(id, why)| **why == if *id == "pane.close" { json!("one pane") } else { Value::Null }), "{offs:?}");
        let base = Instant::now();
        let life = DaemonLife { boot_id: "b-1".into(), generation: 2, pid: 41 };
        let mut desk = Desk::new(DeskId::mint([7; 16]), life, Arc::new(Fences::new()), base);
        let w1 = WindowId::new(1).unwrap();
        let grant: GrantId = desk.enable(w1, [3; 8]).unwrap();
        let call = DeskCall {
            request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 5 }, [1; 16]),
            target: None,
            cmd: Cmd::parse("commands").unwrap(),
            args: json!({ "all": true }).as_object().unwrap().clone(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 1_000,
            window: w1,
            grant,
            peer_pid: None,
        };
        let at = base + Duration::from_millis(1);
        let msg = ToDesk::Call { conn: 1, id: 1, call: Box::new(call), relay_boot: RelayBoot::mint([2; 16]), at };
        let r = desk.turn(at, msg, &mut Registry).unwrap();
        assert_eq!(r.outcome.unwrap()["result"], golden);
        assert!(r.seal.is_some(), "sealed: dropped at the write if the grant ends first");
    }

    /// The real wake path, outside gpui's test scheduler (it refuses a wake
    /// from another thread, so no UI test can leave the window's pump to a
    /// live lane): a lane on a real socket queues each of the relay's calls,
    /// then wakes through [`super::lane_wake`], the seam the pump awaits.
    /// The wake finds its call already queued; after a burst, every call is
    /// queued and a wake is pending, so the pump's drain takes them all.
    #[cfg(unix)]
    #[test]
    fn the_lanes_wake_finds_its_calls_queued() {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::os::unix::net::UnixListener;

        use cards_spec::control::frame::{DeskHello, Summary};
        use synaps_client::control::lane::{Config, Lane};

        let dir = std::env::temp_dir().join(format!("synaps-control-wake-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.sock");
        let l = UnixListener::bind(&path).unwrap();
        l.set_nonblocking(true).unwrap();
        let life = DaemonLife { boot_id: "b-1".into(), generation: 2, pid: 41 };
        let (notify, woken) = super::lane_wake();
        let (tx, rx) = synaps_client::control::queue::to_desk();
        let hello = DeskHello { instance: DeskId::mint([7; 16]), host: "desk".into(), version: "0".into(), daemon: life.clone() };
        let cfg = Config::new(path, synaps_client::peer::uid(), hello, notify);
        let lane = Lane::start(cfg, Arc::new(Fences::new()), Summary { windows: vec![] }, tx).unwrap();
        let by = Instant::now() + Duration::from_secs(5);
        let s = loop {
            match l.accept() {
                Ok((s, _)) => break s,
                Err(_) if Instant::now() < by => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("never dialed: {e}"),
            }
        };
        s.set_nonblocking(false).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut w = s;
        let mut read = || {
            let mut line = String::new();
            assert!(r.read_line(&mut line).unwrap() > 0, "the lane closed");
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let mut send = |v: Value| w.write_all(format!("{v}\n").as_bytes()).unwrap();
        assert_eq!(read()["method"], "hello");
        let daemon = json!({ "pid": life.pid, "generation": life.generation, "boot_id": life.boot_id, "profile": null });
        send(json!({ "id": 0, "result": { "relay_boot": RelayBoot::mint([5; 16]), "features": [], "daemon": daemon } }));
        assert_eq!(read()["method"], "desk.hello");
        send(json!({ "id": 1, "result": {} }));
        assert_eq!(read()["method"], "desk.summary");
        assert!(woken.try_recv().is_err(), "no wake before a call");
        let call = |n: u8| {
            let c = DeskCall {
                request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 5 }, [n; 16]),
                target: None,
                cmd: Cmd::parse("pane.split").unwrap(),
                args: Map::new(),
                if_rev: None,
                wait_ms: 0,
                deadline_ms: 1_000,
                window: WindowId::new(1).unwrap(),
                grant: GrantId::mint([3; 8]),
                peer_pid: None,
            };
            json!({ "id": 10 + u64::from(n), "method": "desk.call", "params": c })
        };
        let woke = |within: Duration| {
            let by = Instant::now() + within;
            loop {
                if woken.try_recv().is_ok() {
                    return true;
                }
                if Instant::now() >= by {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        send(call(1));
        assert!(woke(Duration::from_secs(5)), "the call woke the pump");
        match rx.try_recv() {
            Ok(ToDesk::Call { id, .. }) => assert_eq!(id, 11, "the call, queued before its wake"),
            other => panic!("woken with nothing queued: {other:?}"),
        }
        for n in 2..=4 {
            send(call(n));
        }
        let mut got = Vec::new();
        let by = Instant::now() + Duration::from_secs(5);
        while got.len() < 3 && Instant::now() < by {
            match rx.try_recv() {
                Ok(ToDesk::Call { id, .. }) => got.push(id),
                Ok(m) => panic!("{m:?}"),
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(got, [12, 13, 14], "a burst: every call queued, in order");
        assert!(woke(Duration::from_secs(5)), "and a wake pending for them");
        drop(lane);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
