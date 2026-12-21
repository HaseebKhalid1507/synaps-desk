//! The replay table (§3.6): the UI thread's, one entry per request id this
//! desk has reserved, kept H + 2 minutes of the desk's monotonic clock from
//! its reservation. An id commits at most once here, only under the grant
//! the relay pinned for it while that grant is the window's live one, and
//! never after that grant ends.
//!
//! Lookup, by what is found and whether the call is the same `op`:
//!
//! | Found | Same `op` | Other `op` |
//! |---|---|---|
//! | Nothing | charge the reservation bucket; Waiting if the pinned grant is live, else Dead | — |
//! | Waiting | join: one outcome answers every waiter | `conflict` |
//! | Refused or Cancelled, grant live | Waiting again, judged afresh | `conflict` |
//! | Refused or Cancelled, grant ended | Dead: `cancelled: grant_ended`, with `detail.outcome` | `conflict` |
//! | Committed | its receipt again, `replayed` | `conflict` |
//! | Dead | `cancelled` again, with its `why` | `conflict` |
//!
//! At the cap (2,112 entries) a new id gets `overloaded` and no entry; so
//! does one past the Waiting bounds (8 a window, 32 a desk) or the waiter
//! bound (8 an entry). The reservation bucket is per desk, shared across
//! grants: bursts of 20, then 2 a second (§4.5). Refusals refund nothing.

use std::collections::BTreeMap;

use cards_spec::control::frame::{EntryState, Failure, Held};
use cards_spec::control::{
    Code, ENTRIES_MAX, ENTRY_MS, Fault, GrantId, Op, PaneId, RequestId, TabId, WAITERS_MAX, WAITING_PER_DESK, WAITING_PER_WINDOW, Why,
    WindowId,
};
use serde_json::{Map, Value, json};

use super::bucket::Bucket;

/// The reservation bucket (§4.5).
pub const RESERVE_BURST: u32 = 20;
pub const RESERVE_PER_S: u32 = 2;

/// An id as the table keys it: its mint ms, its boot tag, and its random
/// part's length and digits, packed (the text, without keeping it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    ms: u64,
    boot: u32,
    len: u8,
    rand: [u8; 16],
}

impl Key {
    /// The id this key was made of: [`Key::of`] keeps every part of it
    /// (the grammar's boot, ms and random hex, its length too).
    pub fn id(&self) -> Option<RequestId> {
        let rand = u128::from_be_bytes(self.rand);
        RequestId::parse(&format!("r1-{:08x}-{}-{rand:0len$x}", self.boot, self.ms, len = usize::from(self.len))).ok()
    }

    pub fn of(id: &RequestId) -> Key {
        // `r1-<8 hex>-<ms>-<16 to 32 hex>`, as the grammar holds it.
        let mut parts = id.as_str().rsplitn(2, '-');
        let hex = parts.next().unwrap_or("");
        let boot = id.as_str().get(3..11).and_then(|b| u32::from_str_radix(b, 16).ok()).unwrap_or(0);
        let rand = u128::from_str_radix(hex, 16).unwrap_or(0).to_be_bytes();
        Key { ms: id.ms(), boot, len: hex.len() as u8, rand }
    }
}

/// A pane and a tab, either or neither: 16 B, 0 for none (ids count
/// from 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ids {
    pane: u64,
    tab: u64,
}

impl Ids {
    pub fn new(pane: Option<PaneId>, tab: Option<TabId>) -> Ids {
        Ids { pane: pane.map_or(0, PaneId::get), tab: tab.map_or(0, TabId::get) }
    }

    pub fn pane(self) -> Option<PaneId> {
        PaneId::new(self.pane)
    }

    pub fn tab(self) -> Option<TabId> {
        TabId::new(self.tab)
    }
}

/// Why `session.open`'s attach failed (§3.5, §5.5), as its receipt says
/// it: `failed: <why>`. A fixed word, so the receipt stays a fixed record;
/// the daemon's own reason is the desk's log's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// The daemon handed back another chat (a new id).
    Moved,
    /// Its tab moved on before it landed (another tab current, the pane
    /// gone): it was released, and fills nothing.
    Superseded,
    /// The attachment ended before it landed.
    Detached,
}

impl Failed {
    pub fn word(self) -> &'static str {
        match self {
            Failed::Moved => "moved",
            Failed::Superseded => "superseded",
            Failed::Detached => "detached",
        }
    }
}

/// What became of `session.open`'s attach (§3.5): `pending` until it
/// lands, then `landed` or `failed: <why>`. A replay answers it as it is
/// now: the table's entry is told when it lands ([`Table::landed`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attach {
    /// Not `session.open`'s, or the chat was open already: none to say.
    #[default]
    None,
    /// Sent as attach seq `.0`; not landed yet.
    Pending(u64),
    Landed,
    Failed(Failed),
}

impl Attach {
    /// As the receipt's `attach` says it; none for [`Attach::None`].
    pub fn word(self) -> Option<String> {
        match self {
            Attach::None => None,
            Attach::Pending(_) => Some("pending".into()),
            Attach::Landed => Some("landed".into()),
            Attach::Failed(f) => Some(format!("failed: {}", f.word())),
        }
    }
}

/// What a commit left (§3.6's receipt), kept whole in its entry so a
/// replay answers what the first answer did, from the same record (its
/// attach as it is now).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receipt {
    /// The window's `rev` right after the commit: the view's layout
    /// signature (§2.2), the calculation [`Reads::rev`] makes, taken in the
    /// commit's turn. A replay answers it as it was.
    ///
    /// [`Reads::rev`]: super::desk::Reads::rev
    pub rev: u64,
    /// The target as the commit resolved it (the answer's `target`).
    pub target: Ids,
    /// The ids the result names, created or used (`pane.split`'s new pane,
    /// `session.open`'s pane and tab).
    pub ids: Ids,
    /// `session.open` and `view.open`: open already, and nothing changed.
    pub already_open: bool,
    /// `session.open`'s attach.
    pub attach: Attach,
}

impl Receipt {
    /// The result, as the first answer and every replay carry it.
    pub fn result(&self) -> Value {
        let mut m = Map::new();
        if let Some(p) = self.ids.pane() {
            m.insert("pane".into(), json!(p));
        }
        if let Some(t) = self.ids.tab() {
            m.insert("tab".into(), json!(t));
        }
        if self.already_open {
            m.insert("already_open".into(), json!(true));
        }
        if let Some(a) = self.attach.word() {
            m.insert("attach".into(), json!(a));
        }
        Value::Object(m)
    }
}

/// An entry's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    /// Reserved, not admitted.
    Waiting,
    /// Refused after reservation (`busy`, `stale`, `not_found`, …).
    Refused(Fault),
    Committed(Receipt),
    /// `deadline` or `disconnected`: a retry is judged afresh.
    Cancelled(Why),
    /// `stopped` or `grant_ended`: terminal. With the outcome it had
    /// before, if it had one.
    Dead(Why, Option<Fault>),
}

impl Is {
    fn state(self) -> EntryState {
        match self {
            Is::Waiting => EntryState::Waiting,
            Is::Refused(_) => EntryState::Refused,
            Is::Committed(_) => EntryState::Committed,
            Is::Cancelled(_) => EntryState::Cancelled,
            Is::Dead(..) => EntryState::Dead,
        }
    }

    /// What a Refused or Cancelled entry said, for a Dead one's
    /// `detail.outcome`.
    fn outcome(self) -> Option<Fault> {
        match self {
            Is::Refused(f) => Some(f),
            Is::Cancelled(w) => Some(Fault::with(Code::Cancelled, w)),
            _ => None,
        }
    }
}

/// One entry: a fixed record, nothing on the heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub op: Op,
    pub grant: GrantId,
    pub window: WindowId,
    pub is: Is,
    /// Waiters on a Waiting entry; 0 otherwise.
    pub waiters: u8,
    /// The latest waiter's deadline, desk ms.
    pub deadline_ms: u64,
    /// Reservation + H + 2 minutes, desk ms.
    pub expires_ms: u64,
    /// The STOPs before its reservation ([`Table::end`] for every grant).
    /// None comes between its reservation and its commit (STOP kills a
    /// Waiting entry): a landing of its attach after a later one is
    /// audited `landed_after_stop` (§4.5).
    pub stops: u64,
}

/// What a call found.
#[derive(Clone, Debug, PartialEq)]
pub enum Arrival {
    /// Reserved, or Waiting again: plan it in this turn.
    Run,
    /// Joined a Waiting entry: its outcome answers this waiter too.
    Joined,
    /// A committed entry's receipt, again (`replayed`).
    Replay(Receipt),
    /// Answered now, and nothing is planned.
    Refuse(Failure),
}

/// The table.
#[derive(Debug)]
pub struct Table {
    entries: BTreeMap<Key, Entry>,
    bucket: Bucket,
    /// The STOPs so far.
    stops: u64,
}

impl Default for Table {
    fn default() -> Self {
        Table { entries: BTreeMap::new(), bucket: Bucket::new(RESERVE_BURST, RESERVE_PER_S), stops: 0 }
    }
}

fn refuse(fault: Fault, message: impl Into<String>) -> Arrival {
    Arrival::Refuse(Failure::new(fault, message))
}

/// `cancelled` with its reason, and, for an entry that had an outcome
/// before it died, that outcome as `detail.outcome`.
pub fn dead(why: Why, before: Option<Fault>) -> Failure {
    let message = match why {
        Why::Stopped => "STOP was pressed on this window: this id never ran and never will",
        _ => {
            "the grant this id was reserved under has ended: it never ran and never will; mint a new id once agents may drive the window again"
        }
    };
    let mut f = Failure::new(Fault::with(Code::Cancelled, why), message);
    if let Some(b) = before {
        f.extra.insert("detail".into(), json!({ "outcome": b.to_string() }));
    }
    f
}

impl Table {
    pub fn new() -> Self {
        Table::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: &RequestId) -> Option<&Entry> {
        self.entries.get(&Key::of(id))
    }

    /// How many entries are Waiting: in `window`, and in all.
    fn waiting(&self, window: WindowId) -> (usize, usize) {
        let mut mine = 0;
        let mut all = 0;
        for e in self.entries.values().filter(|e| e.is == Is::Waiting) {
            all += 1;
            mine += usize::from(e.window == window);
        }
        (mine, all)
    }

    fn room_to_wait(&self, window: WindowId) -> Result<(), Failure> {
        let (mine, all) = self.waiting(window);
        if mine >= WAITING_PER_WINDOW || all >= WAITING_PER_DESK {
            return Err(Failure::new(
                Fault::plain(Code::Overloaded),
                format!("at most {WAITING_PER_WINDOW} calls wait in a window and {WAITING_PER_DESK} on a desk; resend the same id later"),
            ));
        }
        Ok(())
    }

    /// One `desk.call` that isn't a read, at `now_ms` (desk ms): `op` is
    /// the call's, `window` and `grant` what the relay pinned, `live` the
    /// window's grant now, and `deadline_ms` when its waiter's time is up.
    #[allow(clippy::too_many_arguments, reason = "the call's id and op, and what the relay pinned for it, as §3.6 reads them")]
    pub fn arrive(
        &mut self,
        now_ms: u64,
        id: &RequestId,
        op: Op,
        window: WindowId,
        grant: GrantId,
        live: Option<GrantId>,
        deadline_ms: u64,
    ) -> Arrival {
        self.expire(now_ms);
        let key = Key::of(id);
        let Some(e) = self.entries.get(&key).copied() else {
            if self.entries.len() >= ENTRIES_MAX {
                return refuse(Fault::plain(Code::Overloaded), format!("the desk holds {ENTRIES_MAX} request ids; try again later"));
            }
            let live = live == Some(grant);
            if live && let Err(f) = self.room_to_wait(window) {
                return Arrival::Refuse(f);
            }
            if let Err(ms) = self.bucket.take(now_ms) {
                let mut f = Failure::new(
                    Fault::plain(Code::RateLimited),
                    format!("at most {RESERVE_BURST} new ids at once, then {RESERVE_PER_S} a second; retry after {ms} ms"),
                );
                f.extra.insert("retry_ms".into(), json!(ms));
                return Arrival::Refuse(f);
            }
            let is = if live { Is::Waiting } else { Is::Dead(Why::GrantEnded, None) };
            let entry = Entry {
                op,
                grant,
                window,
                is,
                stops: self.stops,
                waiters: u8::from(live),
                deadline_ms,
                expires_ms: now_ms.saturating_add(ENTRY_MS),
            };
            self.entries.insert(key, entry);
            return if live { Arrival::Run } else { Arrival::Refuse(dead(Why::GrantEnded, None)) };
        };
        if e.op != op {
            return refuse(
                Fault::plain(Code::Conflict),
                "this id is bound to another call (command, args, --if-rev or target); read state and log --request-id before minting a new one",
            );
        }
        match e.is {
            Is::Waiting => {
                if usize::from(e.waiters) >= WAITERS_MAX {
                    return refuse(Fault::plain(Code::Overloaded), format!("at most {WAITERS_MAX} waiters on one id; resend later"));
                }
                let entry = self.entries.get_mut(&key).expect("found");
                entry.waiters += 1;
                entry.deadline_ms = e.deadline_ms.max(deadline_ms);
                Arrival::Joined
            }
            Is::Refused(_) | Is::Cancelled(_) if live == Some(e.grant) => {
                if let Err(f) = self.room_to_wait(e.window) {
                    return Arrival::Refuse(f);
                }
                let entry = self.entries.get_mut(&key).expect("found");
                entry.is = Is::Waiting;
                entry.waiters = 1;
                entry.deadline_ms = deadline_ms;
                Arrival::Run
            }
            Is::Refused(_) | Is::Cancelled(_) => {
                let before = e.is.outcome();
                let entry = self.entries.get_mut(&key).expect("found");
                entry.is = Is::Dead(Why::GrantEnded, before);
                entry.waiters = 0;
                Arrival::Refuse(dead(Why::GrantEnded, before))
            }
            Is::Committed(r) => Arrival::Replay(r),
            Is::Dead(why, before) => Arrival::Refuse(dead(why, before)),
        }
    }

    /// A Waiting entry's outcome: it answers every waiter, and the entry
    /// keeps it. `Is::Waiting` and `Is::Dead` aren't outcomes of a plan.
    pub fn settle(&mut self, id: &RequestId, is: Is) {
        if matches!(is, Is::Waiting | Is::Dead(..)) {
            return;
        }
        if let Some(e) = self.entries.get_mut(&Key::of(id)).filter(|e| e.is == Is::Waiting) {
            e.is = is;
            e.waiters = 0;
        }
    }

    /// One waiter leaves a Waiting entry (its connection closed, or its
    /// deadline passed). The last one's leaving cancels the entry with
    /// `why`. True if the entry is now Cancelled.
    pub fn leave(&mut self, id: &RequestId, why: Why) -> bool {
        let Some(e) = self.entries.get_mut(&Key::of(id)).filter(|e| e.is == Is::Waiting) else { return false };
        e.waiters = e.waiters.saturating_sub(1);
        if e.waiters > 0 {
            return false;
        }
        e.is = Is::Cancelled(why);
        true
    }

    /// The desk's connection to the relay ended: every Waiting entry is
    /// `cancelled: disconnected`, retryable.
    pub fn disconnected(&mut self) {
        for e in self.entries.values_mut().filter(|e| e.is == Is::Waiting) {
            e.is = Is::Cancelled(Why::Disconnected);
            e.waiters = 0;
        }
    }

    /// A grant ended (`why`: `stopped` for STOP, `grant_ended` for Off):
    /// its Waiting and Refused entries die. Committed ones stay committed;
    /// Cancelled ones die at their next lookup. `None`: every grant (STOP).
    pub fn end(&mut self, grant: Option<GrantId>, why: Why) {
        if grant.is_none() {
            self.stops += 1;
        }
        for e in self.entries.values_mut().filter(|e| grant.is_none_or(|g| e.grant == g)) {
            if matches!(e.is, Is::Waiting | Is::Refused(_)) {
                e.is = Is::Dead(why, e.is.outcome());
                e.waiters = 0;
            }
        }
    }

    /// `desk.seen`'s answer: the entry's state, window and grant.
    pub fn held(&self, id: &RequestId) -> Option<Held> {
        self.get(id).map(|e| Held { is: e.is.state(), window: e.window, grant: e.grant })
    }

    /// Entries whose time is up at `now_ms` go.
    pub fn expire(&mut self, now_ms: u64) {
        self.entries.retain(|_, e| e.expires_ms > now_ms);
        if self.entries.is_empty() {
            // An emptied map keeps its root node: let it go too.
            self.entries = BTreeMap::new();
        }
    }

    /// Attach seq `seq` landed as `attach`: every committed receipt still
    /// waiting on it says so from now on, first answer or replay. How many
    /// did.
    /// The committed entries waiting on attach seq `seq` that a STOP came
    /// after: each one's id, window and rev (§4.5's `landed_after_stop`).
    pub fn after_stop(&self, seq: u64) -> Vec<(RequestId, WindowId, u64)> {
        self.entries
            .iter()
            .filter_map(|(k, e)| match e.is {
                Is::Committed(r) if r.attach == Attach::Pending(seq) && e.stops < self.stops => Some((k.id()?, e.window, r.rev)),
                _ => None,
            })
            .collect()
    }

    pub fn landed(&mut self, seq: u64, attach: Attach) -> usize {
        let mut n = 0;
        for e in self.entries.values_mut() {
            if let Is::Committed(r) = &mut e.is
                && r.attach == Attach::Pending(seq)
            {
                r.attach = attach;
                n += 1;
            }
        }
        n
    }

    /// When the next entry expires, if any is held: the UI's one expiry
    /// timer, and none while the table is empty (§1.7).
    pub fn next_expiry(&self) -> Option<u64> {
        self.entries.values().map(|e| e.expires_ms).min()
    }

    /// Fill with `n` entries like `e`, past the reservation bucket (which
    /// holds the table to 2,060 at once): the cap, as a test measures it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fill(&mut self, n: usize, e: Entry) {
        for i in 0..n {
            let mut rand = [0u8; 16];
            rand[..8].copy_from_slice(&(i as u64).to_be_bytes());
            self.entries.insert(Key { ms: i as u64, boot: 1, len: 32, rand }, e);
        }
    }
}
