//! The UI thread's part of the lane (§5.3): it takes one message a turn
//! from the control thread and answers it. It owns the grants (Off or Any
//! per window, never saved), STOP and the epoch, the replay table and the
//! audit, and it builds the three reads, `state`, `commands` and `log`,
//! each sealed with the grant and epoch it was built under so the control
//! thread can drop it if STOP or Off came first (§4.5).
//!
//! **Verbs.** A known agent verb is reserved as §3.6 says and handed, in
//! the same turn, to the app's [`Reads::run`], which plans, gates and
//! commits it or refuses it; the table keeps what it said. Its default
//! refuses `unsupported: phase`, so an id sent now is judged afresh once
//! the verb exists, under the same rules.
//!
//! **Waits (§3.5, §4.4 G2, G4 and G5, §5.3).** A call the app refuses for
//! now, by something that clears without the agent ([`Ran::Wait`]), is
//! held: its entry stays Waiting, it has not run, and it runs again when
//! the app wakes the desk ([`Desk::wake`]) until its `--wait` is up. The
//! same id meanwhile joins it, and one outcome answers every waiter. A
//! committed `session.open` whose attach is on its way holds its reply the
//! same way, until the attach lands. No thread, loop or period here: the
//! app's one timer ([`Desk::next_wake`]) and its events ([`Desk::poke`], a
//! landing) wake it, and [`Desk::wake`] runs one call a turn.
//!
//! Nothing here allocates until it is used: a desk whose windows were never
//! switched on holds an empty table and an empty ring (§1.7).

use std::sync::Arc;
use std::time::Instant;

use cards_spec::control::frame::{
    Called, Cmd, DaemonLife, DeskCall, DeskCancel, DeskSeen, Failure, Life, Reached, Seen, Subject, Summary, WINDOWS_MAX, WindowSummary,
};
use cards_spec::control::target::Chat;
use cards_spec::control::{Code, DeskId, Fault, GrantId, LOG_LAST_MAX, RelayBoot, RequestId, WAIT_MAX_MS, Why, WindowId};
use serde_json::{Map, Value};

use super::audit::{self, Audit, Line};
use super::fence::{Fences, GrantKey, Seal};
use super::table::{Arrival, Attach, Entry, Ids, Is, Receipt, Table, dead};

/// The one command whose receipt has an attach ([`Receipt::attach`]): what
/// a landing's audit line names.
const OPEN: &str = "session.open";

/// What the control thread hands the UI, one a turn.
#[derive(Clone, Debug, PartialEq)]
pub enum ToDesk {
    /// A `desk.call` (frame `id`) on relay connection `conn`, queued for
    /// the UI `at`: its deadline runs from then, however long the UI takes
    /// to reach it (§3.5).
    Call { conn: u64, id: u64, call: Box<DeskCall>, relay_boot: RelayBoot, at: Instant },
    /// A `desk.cancel`: one waiter withdrawn.
    Cancel { conn: u64, cancel: DeskCancel },
    /// A `desk.seen` (frame `id`).
    Seen { conn: u64, id: u64, seen: DeskSeen },
    /// Relay connection `conn` ended.
    Closed { conn: u64 },
}

/// One reply for the control thread to write, on the connection it came
/// in on. A read's carries its [`Seal`], checked immediately before the
/// write.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub conn: u64,
    pub id: u64,
    pub outcome: Result<Value, Failure>,
    pub seal: Option<Seal>,
}

/// What the registry says a `cmd` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Read,
    /// It has an agent variant.
    Agent,
    /// The user's alone (`USER_ONLY`, or no agent variant).
    UserOnly,
    /// Not in the registry.
    Unknown,
}

/// What a verb's plan and commit did (D2b's handlers say it).
#[derive(Clone, Debug, PartialEq)]
pub enum Ran {
    /// Committed in this turn: its receipt, which the table keeps whole.
    /// Its `rev` is the view's, computed right after the commit (§2.2).
    Committed(Receipt),
    /// Refused after reservation (a gate, `stale`, `not_found`, …):
    /// nothing changed, and a retry is judged afresh.
    Refused(Failure),
    /// Not admitted for now, by something that clears without the agent
    /// (G2: a pane or a side that needs the user; G4: a gesture, a
    /// restore; G5: the pointer's lease): nothing changed. The desk holds
    /// the call and runs it again until its `--wait` is up,
    /// then answers `failure` (§3.5). `again`: when it clears at the
    /// latest, if the app knows (the lease's end); else an event wakes it
    /// ([`Desk::poke`]).
    Wait { failure: Failure, again: Option<std::time::Duration> },
}

/// What the app supplies: the registry, the window's layout reads, and,
/// from D2b, its verbs.
pub trait Reads {
    fn known(&self, cmd: &str) -> Known;
    /// The window's `rev` (§2.2): its layout signature computed now, by the
    /// view that owns it, which bumps `rev` if the signature moved since it
    /// last looked. The desk asks for it when it builds a read's answer;
    /// [`Reads::run`] takes it before admission and right after a commit.
    fn rev(&mut self, window: WindowId) -> u64;
    /// `state`, built now (§3.4), its args checked.
    fn state(&self, window: WindowId, args: &Map<String, Value>) -> Result<Value, Failure>;
    /// `commands`: the registry, with `off` evaluated for the window.
    fn commands(&self, window: WindowId, all: bool) -> Value;
    /// `value` is one of `cmd`'s `arg`'s enum words: the audit shows it.
    fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool;
    /// A verb whose attempt reached [`Arrival::Run`] (a new reservation, or
    /// a Refused or Cancelled entry judged afresh under its live grant),
    /// planned, gated and committed in this UI turn under `grant`, the
    /// window's live one (§4.4). Never for a replay or a joined waiter.
    /// D2a serves none: every verb is refused `unsupported: phase` after
    /// reservation.
    fn run(&mut self, _window: WindowId, _grant: GrantId, call: &DeskCall) -> Ran {
        Ran::Refused(Failure::new(
            Fault::with(Code::Unsupported, Why::Phase),
            format!("{} comes in a later phase of the desk", call.cmd.as_str()),
        ))
    }
}

fn slot(w: WindowId) -> Option<usize> {
    usize::try_from(w.get()).ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < WINDOWS_MAX)
}

fn bad(message: impl Into<String>) -> Failure {
    Failure::new(Fault::plain(Code::BadParams), message)
}

/// A `desk.call` frame not answered yet, and its times, desk ms: when its
/// `--wait` is up, and its deadline (§3.5), both from when the control
/// thread queued it. Its args as the audit keeps them, redacted when it
/// came (§4.6).
#[derive(Clone, Debug)]
struct Waiter {
    conn: u64,
    id: u64,
    call: Box<DeskCall>,
    relay_boot: RelayBoot,
    wait_by: u64,
    by: u64,
    args: Value,
}

impl Waiter {
    /// Its time is up: the earlier of its wait's end and its deadline.
    fn end(&self) -> u64 {
        self.wait_by.min(self.by)
    }
}

/// A Waiting entry held past its turn: its waiters, the first of them the
/// one whose call runs (they share its `op`); when it clears at the
/// latest, if known; whether an event asked for another run.
#[derive(Debug)]
struct Parked {
    waiters: Vec<Waiter>,
    again: Option<u64>,
    poked: bool,
}

impl Parked {
    fn rid(&self) -> &RequestId {
        &self.waiters[0].call.request_id
    }

    /// The latest of its waiters' times.
    fn end(&self) -> u64 {
        self.waiters.iter().map(Waiter::end).max().unwrap_or(0)
    }

    /// The latest of its waiters' deadlines: the entry's (§3.6).
    fn by(&self) -> u64 {
        self.waiters.iter().map(|w| w.by).max().unwrap_or(0)
    }
}

/// The desk's control state.
pub struct Desk {
    me: DeskId,
    daemon: DaemonLife,
    fences: Arc<Fences>,
    base: Instant,
    grants: [Option<(GrantId, GrantKey)>; WINDOWS_MAX],
    table: Table,
    audit: Audit,
    /// Waiting entries held past their turn (at most 32, §5.3).
    parked: Vec<Parked>,
    /// Committed `session.open` replies held for their attach.
    held: Vec<Waiter>,
}

impl Desk {
    /// `me` and `daemon` are this process's instance and its daemon's
    /// lifetime (`Welcome`); `base` starts the desk's ms.
    pub fn new(me: DeskId, daemon: DaemonLife, fences: Arc<Fences>, base: Instant) -> Desk {
        Desk {
            me,
            daemon,
            fences,
            base,
            grants: [None; WINDOWS_MAX],
            table: Table::new(),
            audit: Audit::new(),
            parked: Vec::new(),
            held: Vec::new(),
        }
    }

    fn ms(&self, now: Instant) -> u64 {
        u64::try_from(now.saturating_duration_since(self.base).as_millis()).unwrap_or(u64::MAX)
    }

    pub fn fences(&self) -> &Arc<Fences> {
        &self.fences
    }

    pub fn table(&self) -> &Table {
        &self.table
    }

    pub fn audit(&self) -> &Audit {
        &self.audit
    }

    /// Tests: the table, to fill to its cap ([`Table::fill`]).
    #[cfg(any(test, feature = "test-support"))]
    pub fn table_mut(&mut self) -> &mut Table {
        &mut self.table
    }

    /// Attach seq `seq` landed as `attach`, at `now`: the receipts waiting
    /// on it say so (§3.5), and a replay answers it as it is now. A reply
    /// held for it is due: the next [`Desk::wake`] answers it. Its landing,
    /// committed before a STOP, is audited `landed_after_stop` (§4.5): one
    /// line each, the request it lands, `session.open` (the one command
    /// whose receipt has an attach), its rev. Nothing else a landing does
    /// is audited: a failure lands nothing, and Off is not STOP.
    pub fn landed(&mut self, now: Instant, seq: u64, attach: Attach) -> usize {
        if attach == Attach::Landed {
            let ms = self.ms(now);
            for (request_id, window, rev) in self.table.after_stop(seq) {
                self.audit.push(Line {
                    at_ms: ms,
                    window,
                    grant: self.grant(window),
                    epoch: self.fences.epoch(),
                    request_id,
                    pid: None,
                    cmd: Cmd::parse(OPEN).expect("a command"),
                    args: Value::Object(Map::new()),
                    outcome: None,
                    replayed: false,
                    rev: Some(rev),
                    landed_after_stop: true,
                });
            }
        }
        self.table.landed(seq, attach)
    }

    pub fn epoch(&self) -> u64 {
        self.fences.epoch()
    }

    /// The window's live grant: Any is on.
    pub fn grant(&self, w: WindowId) -> Option<GrantId> {
        self.grants[slot(w)?].map(|(g, _)| g)
    }

    /// Some window has Any: the lane is wanted.
    pub fn any(&self) -> bool {
        self.grants.iter().any(Option::is_some)
    }

    /// The user switched Any on for `w` (§4.2): a grant minted from
    /// `random`, stored for the control thread. Already on: its grant.
    /// `None`: no such window.
    pub fn enable(&mut self, w: WindowId, mut random: [u8; 8]) -> Option<GrantId> {
        let i = slot(w)?;
        if let Some((g, _)) = self.grants[i] {
            return Some(g);
        }
        if random == [0; 8] {
            random[0] = 1;
        }
        let g = GrantId::mint(random);
        let key = u64::from_le_bytes(random);
        self.grants[i] = Some((g, key));
        self.fences.set(w, Some(key));
        Some(g)
    }

    /// The user switched `w` off: its grant ends, and its Waiting and
    /// Refused entries die (`grant_ended`).
    pub fn disable(&mut self, w: WindowId) {
        let Some(i) = slot(w) else { return };
        let Some((g, _)) = self.grants[i].take() else { return };
        self.fences.set(w, None);
        self.table.end(Some(g), Why::GrantEnded);
    }

    /// The desk's owner goes (its window closes, the app quits): every
    /// grant ends as Off ends one, stored in the fences, before its lane is
    /// let go (§4.5). A read made under one and not yet begun is refused
    /// `grant_ended` at the write that would begin it, its payload never
    /// written; one already begun is finished whole, as at Off.
    pub fn teardown(&mut self) {
        for n in 1..=WINDOWS_MAX as u64 {
            if let Some(w) = WindowId::new(n) {
                self.disable(w);
            }
        }
    }

    /// STOP, in one UI turn (§4.5): every grant ends and the epoch moves,
    /// stored where the control thread reads them; every Waiting or
    /// Refused entry is Dead (`stopped`). Committed ones stay done.
    pub fn stop(&mut self) {
        self.grants = [None; WINDOWS_MAX];
        self.fences.stop();
        self.table.end(None, Why::Stopped);
    }

    /// The summary the relay is sent (§1.4): each window with Any, its
    /// grant and the chats it shows; each other window, Off and showing
    /// nothing.
    pub fn summary(&self, windows: &[(WindowId, Vec<Chat>)]) -> Summary {
        let windows = windows
            .iter()
            .take(WINDOWS_MAX)
            .map(|(w, showing)| {
                let grant = self.grant(*w);
                let showing = if grant.is_some() {
                    showing.iter().take(cards_spec::control::frame::SHOWING_MAX).cloned().collect()
                } else {
                    Vec::new()
                };
                WindowSummary { id: *w, any: grant.is_some(), grant, showing }
            })
            .collect();
        Summary { windows }
    }

    /// Entries whose time is up go; the next expiry, for the UI's one
    /// timer (none while the table is empty).
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let ms = self.ms(now);
        self.table.expire(ms);
        self.table.next_expiry().map(|at| self.base + std::time::Duration::from_millis(at))
    }

    /// One message, in this UI turn.
    pub fn turn(&mut self, now: Instant, msg: ToDesk, reads: &mut dyn Reads) -> Option<Reply> {
        let ms = self.ms(now);
        match msg {
            ToDesk::Call { conn, id, call, relay_boot, at } => {
                // Queued no later than taken (a clock other than the
                // desk's can't put it in the future).
                let queued = self.ms(at).min(ms);
                let wait_by = queued.saturating_add(call.wait_ms.min(WAIT_MAX_MS));
                let by = queued.saturating_add(call.deadline_ms);
                let args = audit::redact(&call.args, &|arg: &str, value: &str| reads.verbatim(call.cmd.as_str(), arg, value));
                self.call(ms, Waiter { conn, id, call, relay_boot, wait_by, by, args }, reads)
            }
            ToDesk::Cancel { conn, cancel } => self.cancel(ms, conn, &cancel.request_id, cancel.call),
            ToDesk::Seen { conn, id, seen } => {
                self.table.expire(ms);
                let s = Seen { state: self.table.held(&seen.request_id) };
                Some(Reply { conn, id, outcome: Ok(serde_json::to_value(s).expect("serializes")), seal: None })
            }
            ToDesk::Closed { .. } => {
                // Every Waiting entry is `cancelled: disconnected`; its
                // waiters, and the replies held, had no other way out (one
                // relay connection at a time: they were all its).
                self.table.disconnected();
                self.parked.clear();
                self.held.clear();
                None
            }
        }
    }

    /// One call, from waiter `w`: answered now, or held (a verb that waits).
    fn call(&mut self, ms: u64, w: Waiter, reads: &mut dyn Reads) -> Option<Reply> {
        let wn = w.call.window;
        let cmd = w.call.cmd.as_str();
        let known = if w.call.cmd.is_read() { Known::Read } else { reads.known(cmd) };
        let (outcome, seal, rev) = match known {
            Known::Agent => {
                let live = self.grant(wn);
                return self.verb(ms, w, live, reads);
            }
            Known::Unknown => (
                Err(Failure::new(Fault::plain(Code::BadParams), format!("{cmd} isn't a command here; synaps-desk commands lists them"))),
                None,
                None,
            ),
            Known::UserOnly => (
                Err(Failure::new(Fault::with(Code::NotAllowed, Why::UserOnly), format!("{cmd} is the user's own: agents can't run it"))),
                None,
                None,
            ),
            Known::Read => match self.read(wn, &w.call, &*reads) {
                Ok((result, seal)) => {
                    let rev = reads.rev(wn);
                    (Ok(self.called(&w.call, w.relay_boot, rev, Ids::default(), result, false)), Some(seal), Some(rev))
                }
                Err(f) => (Err(f), None, None),
            },
        };
        self.audit_line(ms, &w, outcome.as_ref().err().map(|f| f.fault), false, rev);
        Some(Reply { conn: w.conn, id: w.id, outcome, seal })
    }

    fn audit_line(&mut self, ms: u64, w: &Waiter, outcome: Option<Fault>, replayed: bool, rev: Option<u64>) {
        self.audit.push(Line {
            at_ms: ms,
            window: w.call.window,
            grant: self.grant(w.call.window),
            epoch: self.fences.epoch(),
            request_id: w.call.request_id.clone(),
            pid: w.call.peer_pid,
            cmd: w.call.cmd.clone(),
            args: w.args.clone(),
            outcome,
            replayed,
            rev,
            landed_after_stop: false,
        });
    }

    /// A verb's answer to waiter `w`, audited: its receipt (and whether a
    /// replay), or its refusal.
    fn answer(&mut self, ms: u64, w: &Waiter, got: Result<(Receipt, bool), Failure>) -> Reply {
        let (outcome, replayed, rev) = match got {
            Ok((r, replayed)) => (Ok(self.called(&w.call, w.relay_boot, r.rev, r.target, r.result(), replayed)), replayed, Some(r.rev)),
            Err(f) => (Err(f), false, None),
        };
        self.audit_line(ms, w, outcome.as_ref().err().map(|f| f.fault), replayed, rev);
        Reply { conn: w.conn, id: w.id, outcome, seal: None }
    }

    /// A read, under the window's live grant, which must be the one the
    /// relay routed it under. Reads are never reserved (§3.6).
    fn read(&self, w: WindowId, call: &DeskCall, reads: &dyn Reads) -> Result<(Value, Seal), Failure> {
        let Some((g, key)) = slot(w).and_then(|i| self.grants[i]) else {
            return Err(Failure::new(
                Fault::with(Code::NotAllowed, Why::Off),
                "agents can't drive this window: the user hasn't let any caller control it (Ctrl+K, Agent control…)",
            ));
        };
        if g != call.grant {
            return Err(Failure::new(Fault::with(Code::NotAllowed, Why::GrantEnded), "the grant this call was routed under has ended"));
        }
        let a = &call.args;
        let result = match call.cmd.as_str() {
            "state" => reads.state(w, a)?,
            "commands" => {
                only(a, &["all"])?;
                reads.commands(w, flag(a, "all")?)
            }
            "log" => {
                only(a, &["last", "request_id"])?;
                let last = int(a, "last", 1, u64::from(LOG_LAST_MAX))?.map_or(audit::LAST_DEFAULT, |n| n as usize);
                let rid = match a.get("request_id") {
                    None => None,
                    Some(Value::String(s)) => {
                        Some(RequestId::parse(s).map_err(|_| bad("request_id: a request id (synaps-desk request-id)"))?)
                    }
                    Some(_) => return Err(bad("request_id: a request id (synaps-desk request-id)")),
                };
                self.audit.log(w, last, rid.as_ref())
            }
            other => return Err(Failure::new(Fault::plain(Code::Internal), format!("{other} isn't a read"))),
        };
        Ok((result, Seal { window: w, grant: key, epoch: self.fences.epoch() }))
    }

    /// A verb: its entry looked up or reserved (§3.6); a reserved one run
    /// by the app in this turn, unless the turn came after its deadline
    /// (§3.5: then it never runs, and is Cancelled). One record answers
    /// the commit and every replay. A call that waits, or a waiter that
    /// joins one, is held: no answer yet.
    fn verb(&mut self, ms: u64, w: Waiter, live: Option<GrantId>, reads: &mut dyn Reads) -> Option<Reply> {
        let c = &w.call;
        match self.table.arrive(ms, &c.request_id, c.call().op(), c.window, c.grant, live, w.by) {
            Arrival::Run if ms > w.by => {
                self.table.settle(&c.request_id, Is::Cancelled(Why::Deadline));
                Some(self.answer(ms, &w, Err(late())))
            }
            // One waiter: one answer at most.
            Arrival::Run => self.attempt(ms, Parked { waiters: vec![w], again: None, poked: false }, reads).pop(),
            Arrival::Joined => match self.parked.iter().position(|p| p.rid() == &w.call.request_id) {
                Some(i) if w.end() > ms => {
                    self.parked[i].waiters.push(w);
                    None
                }
                // No time to wait: another copy of the id answers.
                _ => {
                    self.table.leave(&w.call.request_id, Why::Deadline);
                    Some(self.answer(ms, &w, Err(in_progress())))
                }
            },
            Arrival::Replay(r) => Some(self.answer(ms, &w, Ok((r, true)))),
            Arrival::Refuse(f) => Some(self.answer(ms, &w, Err(f))),
        }
    }

    /// One run of a Waiting entry's call, in this turn: its outcome kept
    /// and answered to every waiter, or the entry held to wait on while a
    /// waiter has time left. A commit whose attach is on its way holds
    /// each waiter's reply while that waiter has time left (§3.5).
    fn attempt(&mut self, ms: u64, mut p: Parked, reads: &mut dyn Reads) -> Vec<Reply> {
        let call = p.waiters[0].call.clone();
        let outcome = match reads.run(call.window, call.grant, &call) {
            Ran::Committed(r) => {
                self.table.settle(&call.request_id, Is::Committed(r));
                let mut out = Vec::new();
                for w in p.waiters {
                    if matches!(r.attach, Attach::Pending(_)) && w.end() > ms {
                        self.held.push(w);
                    } else {
                        out.push(self.answer(ms, &w, Ok((r, false))));
                    }
                }
                return out;
            }
            Ran::Refused(f) => f,
            Ran::Wait { failure, again } => {
                if p.end() > ms {
                    let d = again.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX).max(1));
                    p.again = d.map(|d| ms.saturating_add(d));
                    p.poked = false;
                    self.parked.push(p);
                    return Vec::new();
                }
                // Its last run: a waiter whose deadline came before its
                // wait's end was not admitted by its deadline.
                let last = p.waiters.iter().max_by_key(|w| w.end()).expect("a waiter");
                if last.by < last.wait_by {
                    self.table.settle(&call.request_id, Is::Cancelled(Why::Deadline));
                    return p.waiters.iter().map(|w| self.answer(ms, w, Err(late()))).collect();
                }
                failure
            }
        };
        self.table.settle(&call.request_id, Is::Refused(outcome.fault));
        p.waiters.iter().map(|w| self.answer(ms, w, Err(outcome.clone()))).collect()
    }

    /// Something a waiting call waits on may have cleared (G4's or G5's
    /// inputs changed): the next [`Desk::wake`]s run each again.
    pub fn poke(&mut self) {
        for p in &mut self.parked {
            p.poked = true;
        }
    }

    /// Calls are waiting, or replies are held.
    pub fn waiting(&self) -> bool {
        !self.parked.is_empty() || !self.held.is_empty()
    }

    /// The calls held waiting (§5.3), each once: the call its entry runs.
    /// The app judges each again as its window changes, and pokes when a
    /// verdict changed ([`Desk::poke`]).
    pub fn parked(&self) -> impl Iterator<Item = &DeskCall> {
        self.parked.iter().filter_map(|p| p.waiters.first()).map(|w| &*w.call)
    }

    /// When [`Desk::wake`] next has work, desk ms: now for a poked entry, an
    /// entry no longer Waiting, a held reply whose attach landed or whose
    /// grant ended; else the earliest waiter's time, entry's `again` or held
    /// reply's time. None while nothing waits.
    fn due_ms(&self) -> Option<u64> {
        let parked = self.parked.iter().map(|p| {
            let gone = self.table.get(p.rid()).is_none_or(|e| e.is != Is::Waiting);
            let first = p.waiters.iter().map(Waiter::end).min().unwrap_or(0);
            if p.poked || gone { 0 } else { p.again.map_or(first, |a| a.min(first)) }
        });
        let held = self.held.iter().map(|w| if self.pending(w) { w.end() } else { 0 });
        parked.chain(held).min()
    }

    /// A held reply still waits for its attach, under its live grant.
    fn pending(&self, w: &Waiter) -> bool {
        let pending =
            matches!(self.table.get(&w.call.request_id).map(|e| e.is), Some(Is::Committed(r)) if matches!(r.attach, Attach::Pending(_)));
        pending && self.grant(w.call.window) == Some(w.call.grant)
    }

    /// When the app should wake the desk next ([`Desk::wake`]), if anything
    /// waits: its one timer (§5.3).
    pub fn next_wake(&self) -> Option<Instant> {
        self.due_ms().map(|at| self.base + std::time::Duration::from_millis(at))
    }

    /// [`Desk::wake`] has work at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.due_ms().is_some_and(|at| at <= self.ms(now))
    }

    /// The waits, in this UI turn: every held reply and waiter whose time
    /// is up, or whose entry ended (STOP, Off), answered; then at most one
    /// call run again (§5.3: one a turn), the first one due. A waiter whose
    /// time is up while another still waits gets `in_progress`, and the
    /// entry lives; when every waiter's time is up the call runs once more,
    /// in time, and its outcome answers (§3.5).
    pub fn wake(&mut self, now: Instant, reads: &mut dyn Reads) -> Vec<Reply> {
        let ms = self.ms(now);
        let mut out = self.cut(ms);
        for w in std::mem::take(&mut self.held) {
            if self.pending(&w) && w.end() > ms {
                self.held.push(w);
            } else if let Some(Is::Committed(r)) = self.table.get(&w.call.request_id).map(|e| e.is) {
                out.push(self.answer(ms, &w, Ok((r, false))));
            }
        }
        let mut ran = false;
        for mut p in std::mem::take(&mut self.parked) {
            if p.end() > ms {
                let (gone, keep): (Vec<Waiter>, Vec<Waiter>) = p.waiters.into_iter().partition(|w| w.end() <= ms);
                p.waiters = keep;
                for w in gone {
                    self.table.leave(&w.call.request_id, Why::Deadline);
                    out.push(self.answer(ms, &w, Err(in_progress())));
                }
            }
            let due = p.poked || p.again.is_some_and(|a| a <= ms) || p.end() <= ms;
            if ran || !due {
                self.parked.push(p);
            } else if p.end() <= ms && ms > p.by() {
                self.table.settle(p.rid(), Is::Cancelled(Why::Deadline));
                out.extend(p.waiters.iter().map(|w| self.answer(ms, w, Err(late()))));
            } else {
                ran = true;
                out.extend(self.attempt(ms, p, reads));
            }
        }
        out
    }

    /// Waiters whose entry left Waiting another way (STOP, Off), and held
    /// replies whose grant ended, answered now: as the entry stands, so a
    /// Dead one says why it never ran, and a commit is its receipt.
    fn cut(&mut self, ms: u64) -> Vec<Reply> {
        let mut out = Vec::new();
        for p in std::mem::take(&mut self.parked) {
            match self.table.get(p.rid()).copied() {
                Some(Entry { is: Is::Waiting, .. }) => self.parked.push(p),
                e => out.extend(p.waiters.iter().map(|w| self.answer(ms, w, told(e)))),
            }
        }
        for w in std::mem::take(&mut self.held) {
            match self.table.get(&w.call.request_id).map(|e| e.is) {
                Some(Is::Committed(r)) if self.grant(w.call.window) != Some(w.call.grant) => out.push(self.answer(ms, &w, Ok((r, false)))),
                _ => self.held.push(w),
            }
        }
        out
    }

    /// STOP or Off just ended a grant: its waiters and held replies answered
    /// now, in the same UI turn, before the lane is told to close (§4.5).
    pub fn cut_now(&mut self, now: Instant) -> Vec<Reply> {
        let ms = self.ms(now);
        self.cut(ms)
    }

    /// `desk.cancel`: the waiter of frame `call` on connection `conn` is
    /// withdrawn (its CLI closed). A held reply answers as its receipt
    /// stands; a waiting one leaves, and the last one's leaving cancels the
    /// entry (`cancelled: disconnected`, retryable), else another copy of
    /// the id still waits (`in_progress`). The relay drops the answer.
    fn cancel(&mut self, ms: u64, conn: u64, rid: &RequestId, call: u64) -> Option<Reply> {
        let mine = |w: &Waiter| w.conn == conn && w.id == call && &w.call.request_id == rid;
        if let Some(i) = self.held.iter().position(mine) {
            let w = self.held.remove(i);
            let e = self.table.get(rid).copied();
            return Some(self.answer(ms, &w, told(e)));
        }
        let pi = self.parked.iter().position(|p| p.waiters.iter().any(mine))?;
        let p = &mut self.parked[pi];
        let w = p.waiters.remove(p.waiters.iter().position(mine).expect("found"));
        if p.waiters.is_empty() {
            self.parked.remove(pi);
        }
        let f = if self.table.leave(rid, Why::Disconnected) { disconnected() } else { in_progress() };
        Some(self.answer(ms, &w, Err(f)))
    }

    /// An answer: a read's, or a verb's from its receipt (`target`, `rev`
    /// and `result` as the commit left them, first time or replayed).
    fn called(&self, call: &DeskCall, relay_boot: RelayBoot, rev: u64, target: Ids, result: Value, replayed: bool) -> Value {
        let c = Called {
            request_id: call.request_id.clone(),
            target: Reached { desk: self.me, window: call.window, pane: target.pane(), tab: target.tab() },
            rev,
            result: Value::Null,
            subject: Subject::Any,
            grant: call.grant,
            replayed,
            life: Life { daemon: self.daemon.clone(), relay_boot, desk_epoch: self.fences.epoch() },
        };
        // The result moved in, in its key's place: `to_value` would copy it
        // node by node (`state`'s, up to 60 KiB) and drop the original.
        let mut v = serde_json::to_value(c).expect("serializes");
        v["result"] = result;
        v
    }
}

/// `cancelled: deadline`: it never ran, and the same id may be resent.
fn late() -> Failure {
    Failure::new(
        Fault::with(Code::Cancelled, Why::Deadline),
        "the desk reached this call only after its deadline: it never ran; resend the same id",
    )
}

/// `in_progress`: another copy of the id still waits.
fn in_progress() -> Failure {
    Failure::new(Fault::plain(Code::InProgress), "another copy of this id is still waiting; resend the same id for its outcome")
}

/// `cancelled: disconnected`: it never ran, and may be resent.
fn disconnected() -> Failure {
    Failure::new(
        Fault::with(Code::Cancelled, Why::Disconnected),
        "its last waiter's connection closed before it ran: it never ran; resend the same id",
    )
}

/// What an entry a waiter no longer waits on tells it: a held reply's
/// receipt, or why a cut one never ran (STOP, Off). Nothing else ends a
/// wait with its waiters still held.
fn told(e: Option<Entry>) -> Result<(Receipt, bool), Failure> {
    match e.map(|e| e.is) {
        Some(Is::Committed(r)) => Ok((r, false)),
        Some(Is::Dead(w, before)) => Err(dead(w, before)),
        _ => Err(in_progress()),
    }
}

/// Every key is one of `allowed`.
fn only(a: &Map<String, Value>, allowed: &[&str]) -> Result<(), Failure> {
    match a.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("{k}: not an arg of this command"))),
        None => Ok(()),
    }
}

/// A flag: absent is false; `true`/`false`, or the CLI's spelling of them.
fn flag(a: &Map<String, Value>, name: &str) -> Result<bool, Failure> {
    match a.get(name) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(s)) if s == "true" => Ok(true),
        Some(Value::String(s)) if s == "false" => Ok(false),
        Some(_) => Err(bad(format!("{name}: true or false"))),
    }
}

/// A whole number in `lo..=hi`, as a number or the CLI's decimal text.
fn int(a: &Map<String, Value>, name: &str, lo: u64, hi: u64) -> Result<Option<u64>, Failure> {
    let n = match a.get(name) {
        None => return Ok(None),
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().ok(),
        Some(_) => None,
    };
    match n {
        Some(n) if (lo..=hi).contains(&n) => Ok(Some(n)),
        _ => Err(bad(format!("{name}: a whole number from {lo} to {hi}"))),
    }
}

#[cfg(test)]
mod tests;
