//! The UI thread's part of the lane (§5.3): it takes one message a turn
//! from the control thread and answers it. It owns the grants (Off or Any
//! per window, never saved), STOP and the epoch, the replay table and the
//! audit, and it builds the three reads, `state`, `commands` and `log`,
//! each sealed with the grant and epoch it was built under so the control
//! thread can drop it if STOP or Off came first (§4.5).
//!
//! **D2a serves no verbs.** A known agent verb is reserved as §3.6 says
//! and handed, in the same turn, to the app's [`Reads::run`], which plans,
//! gates and commits it (D2b) or refuses it; the table keeps what it said.
//! Its default refuses `unsupported: phase`, so an id sent now is judged
//! afresh once the verb exists, under the same rules. No entry stays
//! Waiting past its turn yet, so none is joined and no waiter is held
//! here; D2b's waits (G4) bring both.
//!
//! Nothing here allocates until it is used: a desk whose windows were never
//! switched on holds an empty table and an empty ring (§1.7).

use std::sync::Arc;
use std::time::Instant;

use cards_spec::control::frame::{
    Called, DaemonLife, DeskCall, DeskCancel, DeskSeen, Failure, Life, Reached, Seen, Subject, Summary, WINDOWS_MAX, WindowSummary,
};
use cards_spec::control::target::Chat;
use cards_spec::control::{Code, DeskId, Fault, GrantId, LOG_LAST_MAX, RelayBoot, RequestId, Why, WindowId};
use serde_json::{Map, Value};

use super::audit::{self, Audit, Line};
use super::fence::{Fences, GrantKey, Seal};
use super::table::{Arrival, Attach, Ids, Is, Receipt, Table};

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
    /// Not admitted for now, by something that clears by itself (G4, G5).
    /// Red: refused at once.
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

/// The desk's control state.
pub struct Desk {
    me: DeskId,
    daemon: DaemonLife,
    fences: Arc<Fences>,
    base: Instant,
    grants: [Option<(GrantId, GrantKey)>; WINDOWS_MAX],
    table: Table,
    audit: Audit,
}

impl Desk {
    /// `me` and `daemon` are this process's instance and its daemon's
    /// lifetime (`Welcome`); `base` starts the desk's ms.
    pub fn new(me: DeskId, daemon: DaemonLife, fences: Arc<Fences>, base: Instant) -> Desk {
        Desk { me, daemon, fences, base, grants: [None; WINDOWS_MAX], table: Table::new(), audit: Audit::new() }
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

    /// Attach seq `seq` landed as `attach`: the receipts waiting on it say
    /// so (§3.5), and a replay answers it as it is now.
    pub fn landed(&mut self, seq: u64, attach: Attach) -> usize {
        self.table.landed(seq, attach)
    }

    /// Red: the waits' shapes, nothing held yet.
    pub fn poke(&mut self) {}

    pub fn waiting(&self) -> bool {
        false
    }

    pub fn next_wake(&self) -> Option<Instant> {
        None
    }

    pub fn due(&self, _: Instant) -> bool {
        false
    }

    pub fn wake(&mut self, _: Instant, _: &mut dyn Reads) -> Vec<Reply> {
        Vec::new()
    }

    pub fn cut_now(&mut self, _: Instant) -> Vec<Reply> {
        Vec::new()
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
                let by = self.ms(at).saturating_add(call.deadline_ms);
                Some(self.call(ms, by, conn, id, &call, relay_boot, reads))
            }
            ToDesk::Cancel { cancel, .. } => {
                // D2a holds no waiter past its turn: the call it names was
                // answered then. An entry still Waiting loses this waiter.
                self.table.leave(&cancel.request_id, Why::Disconnected);
                None
            }
            ToDesk::Seen { conn, id, seen } => {
                self.table.expire(ms);
                let s = Seen { state: self.table.held(&seen.request_id) };
                Some(Reply { conn, id, outcome: Ok(serde_json::to_value(s).expect("serializes")), seal: None })
            }
            ToDesk::Closed { .. } => {
                self.table.disconnected();
                None
            }
        }
    }

    /// `by`: the call's deadline, desk ms.
    #[allow(clippy::too_many_arguments, reason = "the message's parts, and the turn's clock and the call's deadline on it")]
    fn call(&mut self, ms: u64, by: u64, conn: u64, id: u64, call: &DeskCall, relay_boot: RelayBoot, reads: &mut dyn Reads) -> Reply {
        let w = call.window;
        let live = self.grant(w);
        let cmd = call.cmd.as_str();
        let known = if call.cmd.is_read() { Known::Read } else { reads.known(cmd) };
        let (outcome, seal, replayed, rev) = match known {
            Known::Unknown => (
                Err(Failure::new(Fault::plain(Code::BadParams), format!("{cmd} isn't a command here; synaps-desk commands lists them"))),
                None,
                false,
                None,
            ),
            Known::UserOnly => (
                Err(Failure::new(Fault::with(Code::NotAllowed, Why::UserOnly), format!("{cmd} is the user's own: agents can't run it"))),
                None,
                false,
                None,
            ),
            Known::Read => match self.read(w, call, &*reads) {
                Ok((result, seal)) => {
                    let rev = reads.rev(w);
                    (Ok(self.called(call, relay_boot, rev, Ids::default(), result, false)), Some(seal), false, Some(rev))
                }
                Err(f) => (Err(f), None, false, None),
            },
            Known::Agent => match self.verb(ms, by, call, live, reads) {
                Ok((r, replayed)) => {
                    (Ok(self.called(call, relay_boot, r.rev, r.target, r.result(), replayed)), None, replayed, Some(r.rev))
                }
                Err(f) => (Err(f), None, false, None),
            },
        };
        self.audit.push(Line {
            at_ms: ms,
            window: w,
            grant: live,
            epoch: self.fences.epoch(),
            request_id: call.request_id.clone(),
            pid: call.peer_pid,
            cmd: call.cmd.clone(),
            args: audit::redact(&call.args, &|arg: &str, value: &str| reads.verbatim(cmd, arg, value)),
            outcome: outcome.as_ref().err().map(|f| f.fault),
            replayed,
            rev,
        });
        Reply { conn, id, outcome, seal }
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
    /// by the app in this turn, its outcome kept, unless the turn came after
    /// its deadline `by` (§3.5: then it never runs, and is Cancelled). The
    /// receipt, and whether it is a replay: one record answers the commit
    /// and every replay.
    fn verb(
        &mut self,
        ms: u64,
        by: u64,
        call: &DeskCall,
        live: Option<GrantId>,
        reads: &mut dyn Reads,
    ) -> Result<(Receipt, bool), Failure> {
        match self.table.arrive(ms, &call.request_id, call.call().op(), call.window, call.grant, live, by) {
            Arrival::Run if ms > by => {
                self.table.settle(&call.request_id, Is::Cancelled(Why::Deadline));
                Err(Failure::new(
                    Fault::with(Code::Cancelled, Why::Deadline),
                    "the desk reached this call only after its deadline: it never ran; resend the same id",
                ))
            }
            Arrival::Run => match reads.run(call.window, call.grant, call) {
                Ran::Committed(receipt) => {
                    self.table.settle(&call.request_id, Is::Committed(receipt));
                    Ok((receipt, false))
                }
                Ran::Refused(f) | Ran::Wait { failure: f, .. } => {
                    self.table.settle(&call.request_id, Is::Refused(f.fault));
                    Err(f)
                }
            },
            Arrival::Joined => Err(Failure::new(Fault::plain(Code::InProgress), "this id is being planned; resend the same id")),
            Arrival::Replay(r) => Ok((r, true)),
            Arrival::Refuse(f) => Err(f),
        }
    }

    /// An answer: a read's, or a verb's from its receipt (`target`, `rev`
    /// and `result` as the commit left them, first time or replayed).
    fn called(&self, call: &DeskCall, relay_boot: RelayBoot, rev: u64, target: Ids, result: Value, replayed: bool) -> Value {
        let c = Called {
            request_id: call.request_id.clone(),
            target: Reached { desk: self.me, window: call.window, pane: target.pane(), tab: target.tab() },
            rev,
            result,
            subject: Subject::Any,
            grant: call.grant,
            replayed,
            life: Life { daemon: self.daemon.clone(), relay_boot, desk_epoch: self.fences.epoch() },
        };
        serde_json::to_value(c).expect("serializes")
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
