//! The reader of the pages lane (§7.2, "Reading the two lists: the desk's
//! contract", rules 1 to 12), without I/O.
//!
//! The two lists, the index and the deleted rows, are live keyset walks,
//! not snapshots. What makes a walk whole is the change feed, read from
//! where the walk began (`pages.wait` from the position):
//!
//! 1. One position a connection, `(boot, seq)`: taken from the first reply
//!    of a walk begun with none, moved after that only by a `wait`'s reply
//!    without `reset`.
//! 2. One walk at a time, and no `wait` sent inside one. A wait parked when
//!    a walk starts answers first, and is applied first.
//! 3. Every index reply names this connection's `store` and `boot`, and a
//!    `seq` no lower than the position's (lower: rule 7; another store or
//!    boot: a fault).
//! 4. Gather, then swap: a walk's rows replace the held list whole, when a
//!    reply comes without `next`. A row is matched by its `inc`, never its
//!    id; one whose `inc` is null, or names another row's too, by nothing.
//! 5. Settle from the position: after the swap a `wait` with no timeout;
//!    any entry makes the index stale (one flag, never a queue), and a
//!    stale index is walked again.
//! 6. The deleted rows are walked when needed and only while the index is
//!    settled, and judged by the same `wait`.
//! 7. Starting again (`reset`, a walk's lower `seq`, a new connection): the
//!    position and a walk in hand dropped, both lists stale, and every page
//!    shown read again from the new position (rule 12; what it showed drawn
//!    as last good until then, and while there is no connection); a second
//!    start in a row waits (1 s, doubling to 30 s).
//! 8. Nothing is final before it is settled: an incarnation not held is
//!    unknown until then, not deleted, unless a `gone:true` entry since the
//!    position named it. That evidence is the position's, and goes with it;
//!    it is kept for the pages shown and the last 256 others, and one let
//!    go is unknown again.
//! 9. A walk out of form is the lane's fault: dropped, the connection
//!    closed, the lane retried with its back-off. A walk's 17th reply is the
//!    desk's budget, and no fault: dropped whole, walked again after rule
//!    7's wait.
//! 10. A row's act answers for itself, typed; nothing is sent again by
//!     itself.
//! 11. Everything read is one connection's and one store's: an answer of
//!     an ended connection is dropped unread; another store lets go of all
//!     that was held.
//! 12. A page is read only from a position: none is sent between a start
//!     and its walk's first reply (a change in between is behind the
//!     position, never named), and a read sent before a start stands for
//!     nothing after it. A read is published only if it is what was asked,
//!     and not of a lower `rev` within one `boot`; else the page is held,
//!     and asked again only when the feed names its `inc`, or at a start
//!     (rule 7).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{Value, json};

use super::info::Info;
use super::rows::{GoneRow, IndexRow};

/// A connection's number: everything read is one connection's (rule 11).
pub type Conn = u64;

/// What the reader asks of its driver.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Open connection `conn`: connect, check the server is this user, ask
    /// `info` and check it; then [`Reader::opened`] or [`Reader::failed`].
    Connect(Conn),
    /// Send this request on `conn`.
    Send { conn: Conn, id: u64, method: &'static str, params: Value },
    /// Close `conn`.
    Close(Conn),
}

/// A request's `error`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneError {
    pub code: String,
    pub message: String,
    pub in_ms: Option<u64>,
    pub committed: bool,
}

impl LaneError {
    /// A reply's `error` object.
    pub fn of(v: &Value) -> LaneError {
        LaneError {
            code: v.get("code").and_then(Value::as_str).unwrap_or("").to_string(),
            message: v.get("message").and_then(Value::as_str).unwrap_or("").to_string(),
            in_ms: v.get("in_ms").and_then(Value::as_u64),
            committed: v.get("committed") == Some(&Value::Bool(true)),
        }
    }
}

/// A reply: its `result`, or its `error`.
pub type Answer = Result<Value, LaneError>;

/// Where a list is (rules 5, 6 and 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    /// To be walked: never walked on this connection, or something since
    /// says it differs. What is held draws as last good.
    Stale,
    /// Walked and swapped in; not yet judged by a `wait` from the position.
    Swapped,
    /// Judged: the store's list at the position.
    Settled,
}

/// What the desk may say of an incarnation (rule 8).
#[derive(Clone, Debug, PartialEq)]
pub enum Fate<'a> {
    /// A row of the held index, matched to it (rule 4).
    Listed(&'a IndexRow),
    /// Deleted: a `gone:true` entry named it, or a settled index doesn't
    /// hold it.
    Deleted,
    /// Neither: the index isn't settled, and doesn't hold it.
    Unknown,
}

/// An act on a row (rule 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Trash,
    Restore,
    Purge,
}

impl Act {
    pub fn method(self) -> &'static str {
        match self {
            Act::Trash => "pages.trash",
            Act::Restore => "pages.restore",
            Act::Purge => "pages.purge",
        }
    }
}

/// An act's answer, typed (rule 10). Nothing is sent again by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum ActAnswer {
    /// Done: the row after it.
    Done(Value),
    /// A purge, finished (`{removed:true}`).
    Removed,
    /// The row isn't there: its list is stale.
    NotFound(String),
    /// A purge of a page that is live again: the deleted rows are stale.
    NotAllowed(String),
    /// A restore with the store at its pages: the row is right, and
    /// nothing is stale.
    Full { pages_max: u64, message: String },
    /// `unavailable` with `committed: true`: neither done nor undone.
    NotFinished(String),
    /// `unavailable` without `committed`: this request did nothing.
    NotDone(String),
    /// `overloaded` with `in_ms`: a purge that waits on the cap of places.
    Later { in_ms: u64, message: String },
    /// Any other refusal.
    Failed { code: String, message: String },
    /// The connection ended before its answer: whether it was done isn't
    /// known.
    Lost,
}

/// A page read and published (rule 12).
#[derive(Clone, Debug, PartialEq)]
pub struct Published {
    pub boot: String,
    pub rev: u64,
    /// `{ident, page, saved}`, as the lane answered it.
    pub reply: Value,
}

/// What the reader did, counted (the tests', and E1's figures).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Counts {
    /// Requests sent, by method.
    pub sent: BTreeMap<String, u64>,
    /// Connections asked for.
    pub connects: u64,
    /// Rule 7's starts: a new connection, a `reset`, a walk's lower `seq`.
    pub starts: u64,
    /// Walks begun, by list.
    pub index_walks: u64,
    pub gone_walks: u64,
    /// Walks dropped as the lane's fault (rule 9), and over the budget.
    pub faults: u64,
    pub overruns: u64,
    /// Replies of an ended connection, or of a dropped walk, dropped
    /// unread (rule 11).
    pub dropped: u64,
}

impl Counts {
    pub fn of(&self, method: &str) -> u64 {
        self.sent.get(method).copied().unwrap_or(0)
    }

    pub fn requests(&self) -> u64 {
        self.sent.values().sum()
    }
}

/// A walk's replies at most (rule 9): 16 are ample for a store at rest at
/// its caps (the index in five, the deleted rows in seven).
pub const BUDGET: u32 = 16;

/// Deletion evidence kept beyond the pages shown (rule 8): the newest 256
/// incarnations a `gone:true` entry named, a wait's most. A store churning
/// pages faster than the index settles makes no more than this (Shady,
/// round 2, P2-4); one let go is unknown until the index settles.
pub const DELETED_KEPT: usize = 256;

/// A list's walk (rules 2, 4 and 9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    Index,
    Gone,
}

/// A request in flight, by what its answer is for.
#[derive(Clone, Debug)]
enum Req {
    Index { walk: u64 },
    Gone { walk: u64 },
    Wait { settle: bool },
    Get { inc: String },
    Act { n: u64, act: Act, inc: String },
}

#[derive(Debug)]
struct Live {
    conn: Conn,
    info: Info,
    next_id: u64,
    inflight: VecDeque<(u64, Req)>,
}

#[derive(Debug)]
struct Walk {
    serial: u64,
    list: List,
    after: Option<String>,
    replies: u32,
    /// Its next request is sent.
    sent: bool,
    index: Vec<IndexRow>,
    gone: Vec<GoneRow>,
    gone_n: Option<u64>,
    /// An act's answer made the list stale while it ran: stale again once
    /// it is swapped.
    again: bool,
}

#[derive(Debug, Default)]
struct PageState {
    published: Option<Published>,
    held: bool,
    ask: bool,
    inflight: bool,
    /// A start (rule 7) since its last read was answered: what is
    /// published draws as last good until a read sent since answers.
    owed: bool,
    /// A start came while a read was in flight: that read doesn't stand
    /// for the start's, and one more is sent once it answers.
    again: bool,
}

/// The reader. See the module's rules.
#[derive(Debug)]
pub struct Reader {
    park_ms: u64,
    now: u64,
    live: Option<Live>,
    connecting: Option<Conn>,
    next_conn: Conn,
    retry_at: u64,
    /// Connections lost in a row (the lane's back-off), rule 7's starts in
    /// a row, and walks over the budget in a row: each back to none once
    /// the index settles.
    lost: u32,
    streak: u32,
    over: u32,
    walk_at: u64,
    why: Option<String>,
    store: Option<String>,
    pos: Option<(String, u64)>,
    index: Vec<IndexRow>,
    index_state: Listing,
    gone_n: Option<u64>,
    gone: Vec<GoneRow>,
    gone_state: Listing,
    need_gone: bool,
    /// Incarnations a `gone:true` entry named since the index last settled,
    /// and since the position was taken: oldest first, bounded (rule 8).
    deleted: VecDeque<String>,
    walk: Option<Walk>,
    walks: u64,
    pages: BTreeMap<String, PageState>,
    acts: VecDeque<(u64, Act, String)>,
    act_n: u64,
    answered: Vec<(u64, ActAnswer)>,
    out: VecDeque<Out>,
    counts: Counts,
    faults: Vec<String>,
    heard: Vec<Value>,
}

/// The lane's back-off and rule 7's wait: 1 s, doubling to 30 s.
fn backoff(n: u32) -> u64 {
    (1000u64 << n.min(5)).min(30_000)
}

/// A string as a message may hold it: one line, at most 200 characters.
fn said(s: &str) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    match one.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

impl Reader {
    /// A reader whose parked `wait`s ask `park_ms` (at most 30,000).
    pub fn new(park_ms: u64) -> Reader {
        Reader {
            park_ms: park_ms.min(30_000),
            now: 0,
            live: None,
            connecting: None,
            next_conn: 1,
            retry_at: 0,
            lost: 0,
            streak: 0,
            over: 0,
            walk_at: 0,
            why: None,
            store: None,
            pos: None,
            index: Vec::new(),
            index_state: Listing::Stale,
            gone_n: None,
            gone: Vec::new(),
            gone_state: Listing::Stale,
            need_gone: false,
            deleted: VecDeque::new(),
            walk: None,
            walks: 0,
            pages: BTreeMap::new(),
            acts: VecDeque::new(),
            act_n: 0,
            answered: Vec::new(),
            out: VecDeque::new(),
            counts: Counts::default(),
            faults: Vec::new(),
            heard: Vec::new(),
        }
    }

    /// The clock moved to `now_ms` (the driver's, from its start).
    pub fn tick(&mut self, now_ms: u64) {
        self.now = self.now.max(now_ms);
    }

    /// When a timer next fires (a back-off), if one is set.
    pub fn due(&self) -> Option<u64> {
        let t = match &self.live {
            None if self.connecting.is_none() => Some(self.retry_at),
            None => None,
            Some(_) if self.walk.is_none() && self.wants_walk() => Some(self.walk_at),
            Some(_) => None,
        };
        t.filter(|t| *t > self.now)
    }

    fn wants_walk(&self) -> bool {
        self.index_state == Listing::Stale || (self.need_gone && self.index_state == Listing::Settled && self.gone_state == Listing::Stale)
    }

    /// The next thing to do, if any.
    pub fn next_out(&mut self) -> Option<Out> {
        if self.out.is_empty() {
            self.plan();
        }
        self.out.pop_front()
    }

    /// What is owed now (rules 2, 5, 6, 10 and 12).
    fn plan(&mut self) {
        if self.live.is_none() {
            if self.connecting.is_none() && self.now >= self.retry_at {
                let c = self.next_conn;
                self.next_conn += 1;
                self.connecting = Some(c);
                self.counts.connects += 1;
                self.out.push_back(Out::Connect(c));
            }
            return;
        }
        // Acts ride anywhere, a walk's requests between; reads too, but
        // only from a position (rule 12): a start's wait for its walk's
        // first reply (Shady, round 2, P2-R2-1).
        while let Some((n, act, inc)) = self.acts.pop_front() {
            let params = json!({ "inc": inc });
            self.send(Req::Act { n, act, inc }, act.method(), params);
        }
        let from = self.pos.is_some();
        let asks: Vec<String> = self.pages.iter().filter(|(_, p)| from && p.ask && !p.inflight).map(|(i, _)| i.clone()).collect();
        for inc in asks {
            if let Some(p) = self.pages.get_mut(&inc) {
                p.ask = false;
                p.inflight = true;
            }
            let params = json!({ "inc": inc });
            self.send(Req::Get { inc }, "pages.get", params);
        }
        if let Some(w) = &self.walk {
            if !w.sent {
                self.send_walk();
            }
            return;
        }
        if self.in_flight(|r| matches!(r, Req::Wait { settle: true })) {
            return;
        }
        match self.index_state {
            Listing::Stale => {
                if self.now >= self.walk_at {
                    self.begin(List::Index);
                }
                return;
            }
            Listing::Swapped => return self.send_wait(true),
            Listing::Settled => {}
        }
        if self.need_gone {
            match self.gone_state {
                Listing::Stale => {
                    if self.now >= self.walk_at {
                        self.begin(List::Gone);
                    }
                    return;
                }
                Listing::Swapped => return self.send_wait(true),
                Listing::Settled => {}
            }
        }
        if self.pos.is_some() && !self.in_flight(|r| matches!(r, Req::Wait { .. })) {
            self.send_wait(false);
        }
    }

    fn in_flight(&self, f: impl Fn(&Req) -> bool) -> bool {
        self.live.as_ref().is_some_and(|l| l.inflight.iter().any(|(_, r)| f(r)))
    }

    fn send(&mut self, req: Req, method: &'static str, params: Value) {
        let Some(live) = self.live.as_mut() else { return };
        let id = live.next_id;
        live.next_id += 1;
        live.inflight.push_back((id, req));
        *self.counts.sent.entry(method.to_string()).or_default() += 1;
        self.out.push_back(Out::Send { conn: live.conn, id, method, params });
    }

    fn send_wait(&mut self, settle: bool) {
        let Some((boot, seq)) = self.pos.clone() else { return };
        let timeout = if settle { 0 } else { self.park_ms };
        self.send(Req::Wait { settle }, "pages.wait", json!({ "since": { "boot": boot, "seq": seq }, "timeout_ms": timeout }));
    }

    fn begin(&mut self, list: List) {
        self.walks += 1;
        match list {
            List::Index => self.counts.index_walks += 1,
            List::Gone => self.counts.gone_walks += 1,
        }
        self.walk = Some(Walk {
            serial: self.walks,
            list,
            after: None,
            replies: 0,
            sent: false,
            index: Vec::new(),
            gone: Vec::new(),
            gone_n: None,
            again: false,
        });
        self.send_walk();
    }

    fn send_walk(&mut self) {
        let Some(w) = self.walk.as_mut() else { return };
        w.sent = true;
        let (serial, after) = (w.serial, w.after.clone());
        match w.list {
            List::Index => {
                let params = match after {
                    Some(a) => json!({ "after": a }),
                    None => json!({}),
                };
                self.send(Req::Index { walk: serial }, "pages.index", params);
            }
            List::Gone => {
                let limit = self.live.as_ref().map_or(64, |l| l.info.limits.gone_page_max.clamp(1, 64));
                let mut params = json!({ "limit": limit });
                if let Some(a) = after {
                    params["after"] = json!(a);
                }
                self.send(Req::Gone { walk: serial }, "pages.gone", params);
            }
        }
    }

    // ── what comes back ─────────────────────────────────────────────────

    /// Connection `conn` is open, and its `info` checked: rule 7's start,
    /// and rule 11's store.
    pub fn opened(&mut self, conn: Conn, info: Info) {
        if self.connecting != Some(conn) {
            return;
        }
        self.connecting = None;
        self.why = None;
        if self.store.as_ref().is_some_and(|s| *s != info.store) {
            // Another store: nothing held is this one's.
            self.index.clear();
            self.gone.clear();
            self.gone_n = None;
            self.deleted.clear();
            self.pages.clear();
            self.acts.clear();
        }
        self.store = Some(info.store.clone());
        self.index_state = Listing::Stale;
        self.gone_state = Listing::Stale;
        self.pos = None;
        self.walk = None;
        self.deleted.clear();
        // An ended connection's reads are dropped unread (rule 11): each
        // page is asked on this one.
        for p in self.pages.values_mut() {
            p.ask = true;
            p.inflight = false;
            p.again = false;
            p.owed = true;
        }
        self.counts.starts += 1;
        self.streak += 1;
        self.walk_at = self.now;
        self.live = Some(Live { conn, info, next_id: 1, inflight: VecDeque::new() });
    }

    /// Connection `conn` couldn't be opened.
    pub fn failed(&mut self, conn: Conn, why: String) {
        if self.connecting != Some(conn) {
            return;
        }
        self.connecting = None;
        self.why = Some(said(&why));
        self.retry_at = self.now + backoff(self.lost);
        self.lost += 1;
    }

    /// Connection `conn` ended.
    pub fn closed(&mut self, conn: Conn, why: String) {
        if self.live.as_ref().is_some_and(|l| l.conn == conn) {
            self.lose(why);
        }
    }

    /// The connection is over: what was in hand goes with it (rule 11),
    /// and the lane is retried with its back-off.
    fn lose(&mut self, why: String) {
        let Some(live) = self.live.take() else { return };
        // An act in flight is answered `Lost` (rule 10: never sent again
        // by itself). A read in flight needs nothing here: the next
        // connection asks every page again (`opened`, rule 12). Until it
        // answers, what is shown is last good (Shady, round 2, P3-R2-2).
        for (_, r) in live.inflight {
            if let Req::Act { n, .. } = r {
                self.answered.push((n, ActAnswer::Lost));
            }
        }
        for p in self.pages.values_mut() {
            p.owed = true;
        }
        self.walk = None;
        self.pos = None;
        self.index_state = Listing::Stale;
        self.gone_state = Listing::Stale;
        self.why = Some(said(&why));
        self.retry_at = self.now + backoff(self.lost);
        self.lost += 1;
    }

    /// The lane's fault (rule 9): the connection closed, and retried.
    fn fault(&mut self, why: String) {
        let Some(conn) = self.live.as_ref().map(|l| l.conn) else { return };
        self.counts.faults += 1;
        self.faults.push(said(&why));
        if self.faults.len() > 32 {
            self.faults.remove(0);
        }
        self.out.push_back(Out::Close(conn));
        self.lose(why);
    }

    /// Rule 7 on this connection: the position and a walk in hand dropped,
    /// both lists stale; a second start in a row waits. What the entries
    /// since the position said goes with it: the deletion evidence, and
    /// what they'd have named to read. So every page shown is read again
    /// ("after a reset … reads what it shows again", Shady, round 2, P2-1),
    /// from the new position (rule 12), a read in flight never sent twice,
    /// and never taken for this one.
    fn start_again(&mut self) {
        self.counts.starts += 1;
        self.pos = None;
        self.walk = None;
        self.index_state = Listing::Stale;
        self.gone_state = Listing::Stale;
        self.deleted.clear();
        for p in self.pages.values_mut() {
            p.owed = true;
            if p.inflight {
                p.again = true;
            } else {
                p.ask = true;
            }
        }
        self.walk_at = self.now + if self.streak == 0 { 0 } else { backoff(self.streak - 1) };
        self.streak += 1;
    }

    /// The index settled: every back-off back to none.
    fn index_settled(&mut self) {
        self.index_state = Listing::Settled;
        self.deleted.clear();
        self.lost = 0;
        self.streak = 0;
        self.over = 0;
    }

    /// A reply on `conn`: its id, its line's length, and what it said.
    pub fn reply(&mut self, conn: Conn, id: u64, bytes: usize, answer: Answer) {
        let Some(live) = self.live.as_mut().filter(|l| l.conn == conn) else {
            self.counts.dropped += 1;
            return;
        };
        let max = live.info.limits.max_response_bytes;
        let Some((want, req)) = live.inflight.pop_front() else {
            return self.fault(format!("a reply to request {id}, and none was asked"));
        };
        if want != id {
            return self.fault(format!("a reply to request {id}, where {want} was next"));
        }
        if bytes.saturating_sub(1) > max {
            return self.fault(format!("a reply line of {bytes} bytes, over the {max} info allows"));
        }
        match req {
            Req::Index { walk } => self.on_index(walk, answer),
            Req::Gone { walk } => self.on_gone(walk, answer),
            Req::Wait { .. } => self.on_wait(answer),
            Req::Get { inc } => self.on_get(inc, answer),
            Req::Act { n, act, inc } => self.on_act(n, act, &inc, answer),
        }
    }

    fn info(&self) -> Option<&Info> {
        self.live.as_ref().map(|l| &l.info)
    }

    /// The walk this answer is of, if it is the one in hand; an answer of a
    /// walk dropped is dropped unread.
    fn walk_of(&mut self, serial: u64) -> bool {
        if self.walk.as_ref().is_some_and(|w| w.serial == serial) {
            return true;
        }
        self.counts.dropped += 1;
        false
    }

    fn over_budget(&mut self) {
        self.walk = None;
        self.counts.overruns += 1;
        self.walk_at = self.now + backoff(self.over);
        self.over += 1;
    }

    fn on_index(&mut self, serial: u64, answer: Answer) {
        if !self.walk_of(serial) {
            return;
        }
        let v = match answer {
            Ok(v) => v,
            Err(e) => return self.fault(format!("pages.index: {} ({})", e.code, e.message)),
        };
        let Some(info) = self.info() else { return };
        let (store, boot) = (info.store.clone(), info.boot.clone());
        if v.get("store").and_then(Value::as_str) != Some(store.as_str()) {
            return self.fault(format!("pages.index: another store than info's ({})", v["store"]));
        }
        if v.get("boot").and_then(Value::as_str) != Some(boot.as_str()) {
            return self.fault(format!("pages.index: another boot than info's ({})", v["boot"]));
        }
        let Some(seq) = v.get("seq").and_then(Value::as_u64) else {
            return self.fault("pages.index: no seq".into());
        };
        match &self.pos {
            None => self.pos = Some((boot, seq)),
            Some((_, p)) if seq < *p => return self.start_again(),
            Some(_) => {}
        }
        let Some(rows) = v.get("pages").and_then(Value::as_array) else {
            return self.fault("pages.index: no pages".into());
        };
        let next = match v.get("next") {
            None | Some(Value::Null) => None,
            Some(Value::String(n)) => Some(n.clone()),
            Some(n) => return self.fault(format!("pages.index: a next that isn't an id ({n})")),
        };
        let w = self.walk.as_mut().expect("the walk");
        let mut last = w.after.clone();
        let mut got = Vec::with_capacity(rows.len());
        for r in rows {
            let row = match IndexRow::parse(r) {
                Ok(row) => row,
                Err(e) => return self.fault(format!("pages.index: a row {e}")),
            };
            if last.as_ref().is_some_and(|l| row.id.as_bytes() <= l.as_bytes()) {
                return self.fault(format!("pages.index: row {} isn't after {}", row.id, last.unwrap_or_default()));
            }
            last = Some(row.id.clone());
            got.push(row);
        }
        if let Some(n) = &next {
            if got.is_empty() {
                return self.fault("pages.index: a next and no row".into());
            }
            if Some(n) != last.as_ref() {
                return self.fault(format!("pages.index: next {n} isn't the last row's id"));
            }
        }
        let w = self.walk.as_mut().expect("the walk");
        w.index.extend(got);
        w.replies += 1;
        w.gone_n = v.get("gone_n").and_then(Value::as_u64);
        if next.is_some() {
            if w.replies >= BUDGET {
                return self.over_budget();
            }
            w.after = next;
            w.sent = false;
            return;
        }
        let w = self.walk.take().expect("the walk");
        self.index = w.index;
        self.gone_n = w.gone_n;
        self.index_state = if w.again { Listing::Stale } else { Listing::Swapped };
    }

    fn on_gone(&mut self, serial: u64, answer: Answer) {
        if !self.walk_of(serial) {
            return;
        }
        let v = match answer {
            Ok(v) => v,
            Err(e) => return self.fault(format!("pages.gone: {} ({})", e.code, e.message)),
        };
        let limit = self.info().map_or(64, |i| i.limits.gone_page_max.clamp(1, 64)) as usize;
        let Some(rows) = v.get("gone").and_then(Value::as_array) else {
            return self.fault("pages.gone: no rows".into());
        };
        if rows.len() > limit {
            return self.fault(format!("pages.gone: {} rows, over its limit {limit}", rows.len()));
        }
        let next = match v.get("next") {
            None | Some(Value::Null) => None,
            Some(Value::String(n)) => Some(n.clone()),
            Some(n) => return self.fault(format!("pages.gone: a next that isn't a cursor ({n})")),
        };
        let w = self.walk.as_mut().expect("the walk");
        let mut last = w.gone.last().map(|g| (g.at_ms, g.inc.clone()));
        let mut got = Vec::with_capacity(rows.len());
        for r in rows {
            let row = match GoneRow::parse(r) {
                Ok(row) => row,
                Err(e) => return self.fault(format!("pages.gone: a row {e}")),
            };
            if last.as_ref().is_some_and(|(ms, inc)| (row.at_ms, row.inc.as_str()) >= (*ms, inc.as_str())) {
                return self.fault(format!("pages.gone: row {}.{} isn't below the one before it", row.at_ms, row.inc));
            }
            last = Some((row.at_ms, row.inc.clone()));
            got.push(row);
        }
        if next.is_some() && got.is_empty() {
            return self.fault("pages.gone: a next and no row".into());
        }
        let w = self.walk.as_mut().expect("the walk");
        for row in got {
            // An incarnation twice in one walk: the later row stands.
            w.gone.retain(|g| g.inc != row.inc);
            w.gone.push(row);
        }
        w.replies += 1;
        if next.is_some() {
            if w.replies >= BUDGET {
                return self.over_budget();
            }
            w.after = next;
            w.sent = false;
            return;
        }
        let w = self.walk.take().expect("the walk");
        self.gone = w.gone;
        self.gone_state = if w.again { Listing::Stale } else { Listing::Swapped };
    }

    /// A `wait`'s answer (rules 1, 5, 6, 7 and 12).
    fn on_wait(&mut self, answer: Answer) {
        let v = match answer {
            Ok(v) => v,
            Err(e) => return self.fault(format!("pages.wait: {} ({})", e.code, e.message)),
        };
        if v.get("reset") == Some(&Value::Bool(true)) {
            return self.start_again();
        }
        let Some(boot) = self.info().map(|i| i.boot.clone()) else { return };
        if v.get("boot").and_then(Value::as_str) != Some(boot.as_str()) {
            return self.fault(format!("pages.wait: another boot than info's ({})", v["boot"]));
        }
        let Some(seq) = v.get("seq").and_then(Value::as_u64) else {
            return self.fault("pages.wait: no seq".into());
        };
        if self.pos.as_ref().is_some_and(|(_, p)| seq < *p) {
            return self.start_again();
        }
        self.pos = Some((boot, seq));
        let entries = v.get("pages").and_then(Value::as_array).cloned().unwrap_or_default();
        // A wait parked when a walk began is answered first: every read of
        // that walk comes after it, so the walk stands over its list.
        let walking = self.walk.as_ref().map(|w| w.list);
        let (mut index_stale, mut gone_stale) = (false, false);
        let mut named = BTreeSet::new();
        for e in &entries {
            self.heard.push(e.clone());
            index_stale = true;
            let inc = e.get("inc").and_then(Value::as_str);
            if e.get("gone") == Some(&Value::Bool(true)) {
                gone_stale = true;
                if let Some(inc) = inc {
                    self.index.retain(|r| r.inc.as_deref() != Some(inc));
                    self.deleted_by(inc);
                }
            } else if let Some(inc) = inc {
                if self.gone.iter().any(|g| g.inc == inc) {
                    gone_stale = true;
                }
                self.deleted.retain(|d| d != inc);
                named.insert(inc.to_string());
            }
        }
        for s in v.get("saved").and_then(Value::as_array).into_iter().flatten() {
            if let Some(inc) = s.get("inc").and_then(Value::as_str) {
                named.insert(inc.to_string());
            }
        }
        if self.heard.len() > 256 {
            let n = self.heard.len() - 256;
            self.heard.drain(..n);
        }
        if index_stale && walking != Some(List::Index) {
            self.index_state = Listing::Stale;
        }
        if !index_stale && walking.is_none() && self.index_state == Listing::Swapped {
            self.index_settled();
        }
        if walking != Some(List::Gone) {
            if gone_stale {
                self.gone_state = Listing::Stale;
            } else if self.gone_state == Listing::Swapped {
                self.gone_state = Listing::Settled;
            }
        }
        for inc in named {
            if let Some(p) = self.pages.get_mut(&inc)
                && !p.inflight
            {
                p.ask = true;
            }
        }
    }

    /// A read's answer (rule 12): published whole, or the page held.
    fn on_get(&mut self, inc: String, answer: Answer) {
        let Some(boot) = self.info().map(|i| i.boot.clone()) else { return };
        let Some(p) = self.pages.get_mut(&inc) else { return };
        p.inflight = false;
        if std::mem::take(&mut p.again) {
            p.ask = true;
        } else {
            p.owed = false;
        }
        let read = answer.ok().and_then(|v| checked(&v, &inc).ok().map(|rev| (v, rev)));
        match read {
            Some((v, rev)) if !p.published.as_ref().is_some_and(|was| was.boot == boot && rev < was.rev) => {
                p.published = Some(Published { boot, rev, reply: v });
                p.held = false;
            }
            _ => p.held = true,
        }
    }

    /// A `gone:true` entry named `inc` (rule 8): kept as the newest, and
    /// past [`DELETED_KEPT`] the oldest not shown let go.
    fn deleted_by(&mut self, inc: &str) {
        self.deleted.retain(|d| d != inc);
        self.deleted.push_back(inc.to_string());
        self.trim_deleted();
    }

    /// Past [`DELETED_KEPT`] incarnations not shown, the oldest let go: as
    /// one is heard, and as a page is no longer shown (Shady, round 2,
    /// P3-R2-1).
    fn trim_deleted(&mut self) {
        let shown = |d: &String| self.pages.contains_key(d);
        let mut others = self.deleted.iter().filter(|d| !shown(d)).count();
        while others > DELETED_KEPT {
            let Some(i) = self.deleted.iter().position(|d| !shown(d)) else { break };
            self.deleted.remove(i);
            others -= 1;
        }
    }

    fn stale(&mut self, list: List) {
        if let Some(w) = self.walk.as_mut().filter(|w| w.list == list) {
            w.again = true;
            return;
        }
        match list {
            List::Index => self.index_state = Listing::Stale,
            List::Gone => self.gone_state = Listing::Stale,
        }
    }

    /// An act's answer, typed (rule 10).
    fn on_act(&mut self, n: u64, act: Act, inc: &str, answer: Answer) {
        let _ = inc;
        let list = if act == Act::Trash { List::Index } else { List::Gone };
        let a = match answer {
            Ok(v) if act == Act::Purge && v.get("removed") == Some(&Value::Bool(true)) => ActAnswer::Removed,
            Ok(v) => ActAnswer::Done(v),
            Err(e) => match (e.code.as_str(), act) {
                ("not_found", _) => {
                    self.stale(list);
                    ActAnswer::NotFound(said(&e.message))
                }
                ("not_allowed", Act::Purge) => {
                    self.stale(List::Gone);
                    ActAnswer::NotAllowed(said(&e.message))
                }
                ("full", Act::Restore) => {
                    ActAnswer::Full { pages_max: self.info().map_or(64, |i| i.limits.pages_max), message: said(&e.message) }
                }
                ("unavailable", _) if e.committed => ActAnswer::NotFinished(said(&e.message)),
                ("unavailable", _) => ActAnswer::NotDone(said(&e.message)),
                ("overloaded", _) if e.in_ms.is_some() => ActAnswer::Later { in_ms: e.in_ms.unwrap_or(0), message: said(&e.message) },
                (code, _) => ActAnswer::Failed { code: said(code), message: said(&e.message) },
            },
        };
        self.answered.push((n, a));
    }

    // ── what the desk reads ─────────────────────────────────────────────

    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    /// The feed's entries this reader heard, in order, the last 256 (E1's
    /// and the tests' window on what a `wait` named).
    pub fn heard(&self) -> &[Value] {
        &self.heard
    }

    /// The faults the lane made (rule 9), in order, last 32.
    pub fn faults(&self) -> &[String] {
        &self.faults
    }

    /// Why there is no connection now, if there isn't.
    pub fn why(&self) -> Option<&str> {
        if self.live.is_some() { None } else { self.why.as_deref() }
    }

    /// The connection now, and its `info`.
    pub fn conn(&self) -> Option<(Conn, &Info)> {
        self.live.as_ref().map(|l| (l.conn, &l.info))
    }

    /// The store the held lists are of.
    pub fn store(&self) -> Option<&str> {
        self.store.as_deref()
    }

    /// Where the next `wait` is from (rule 1).
    pub fn position(&self) -> Option<(&str, u64)> {
        self.pos.as_ref().map(|(b, s)| (b.as_str(), *s))
    }

    /// The held index, in id order: the last swapped (rule 4).
    pub fn index(&self) -> &[IndexRow] {
        &self.index
    }

    pub fn index_state(&self) -> Listing {
        self.index_state
    }

    /// `gone_n` as the last index walk said.
    pub fn gone_n(&self) -> Option<u64> {
        self.gone_n
    }

    /// The held deleted rows, newest first.
    pub fn gone(&self) -> &[GoneRow] {
        &self.gone
    }

    pub fn gone_state(&self) -> Listing {
        self.gone_state
    }

    /// The index and the deleted rows are both settled: what a sweep of
    /// local settings waits on (rule 8).
    pub fn both_settled(&self) -> bool {
        self.index_state == Listing::Settled && self.gone_state == Listing::Settled
    }

    /// The deleted rows are needed (Ctrl P's deleted rows, a chip's
    /// `RESTORE`, a sweep), or let go (rule 6).
    pub fn need_gone(&mut self, need: bool) {
        if need == self.need_gone {
            return;
        }
        self.need_gone = need;
        if !need {
            self.gone.clear();
            self.gone_state = Listing::Stale;
            if self.walk.as_ref().is_some_and(|w| w.list == List::Gone) {
                self.walk = None;
            }
        }
    }

    /// The index row matched to `inc` (rule 4): none for a null `inc`, or
    /// one two rows name.
    pub fn row(&self, inc: &str) -> Option<&IndexRow> {
        let mut it = self.index.iter().filter(|r| r.inc.as_deref() == Some(inc));
        let first = it.next()?;
        if it.next().is_some() { None } else { Some(first) }
    }

    /// The acts offered on a held index row (rule 4: none for a row whose
    /// `inc` is null or names another row's too; rule 10).
    pub fn acts_for(&self, row: &IndexRow) -> Vec<Act> {
        match row.inc.as_deref().and_then(|i| self.row(i)) {
            Some(r) if r.id == row.id && self.live.is_some() && matches!(r.state.as_str(), "live" | "damaged") => vec![Act::Trash],
            _ => Vec::new(),
        }
    }

    /// Rule 8.
    pub fn fate(&self, inc: &str) -> Fate<'_> {
        if let Some(r) = self.row(inc) {
            return Fate::Listed(r);
        }
        if self.deleted.iter().any(|d| d == inc) {
            return Fate::Deleted;
        }
        if self.index_state == Listing::Settled && !self.index.iter().any(|r| r.inc.as_deref() == Some(inc)) {
            return Fate::Deleted;
        }
        Fate::Unknown
    }

    /// The acts offered on `inc`'s rows, of the store now.
    pub fn offers(&self, inc: &str) -> Vec<Act> {
        if self.live.is_none() {
            return Vec::new();
        }
        let mut v = self.row(inc).map(|r| self.acts_for(r)).unwrap_or_default();
        if self.gone.iter().any(|g| g.inc == inc) {
            v.extend([Act::Restore, Act::Purge]);
        }
        v
    }

    /// Ask `act` of `inc`: its number, whose answer [`Reader::answers`]
    /// gives. `Err`: not offered.
    pub fn act(&mut self, act: Act, inc: &str) -> Result<u64, String> {
        if !self.offers(inc).contains(&act) {
            return Err(format!("{} isn't offered on {inc}", act.method()));
        }
        self.act_n += 1;
        self.acts.push_back((self.act_n, act, inc.to_string()));
        Ok(self.act_n)
    }

    /// The acts answered since the last call.
    pub fn answers(&mut self) -> Vec<(u64, ActAnswer)> {
        std::mem::take(&mut self.answered)
    }

    /// The desk shows page `inc`: read it, and again as the feed names it.
    pub fn want(&mut self, inc: &str) {
        let p = self.pages.entry(inc.to_string()).or_default();
        if p.published.is_none() && !p.inflight && !p.held {
            p.ask = true;
        }
    }

    /// The desk no longer shows page `inc`: its publication let go, and
    /// any deletion evidence kept for it within rule 8's bound.
    pub fn unwant(&mut self, inc: &str) {
        self.pages.remove(inc);
        self.trim_deleted();
    }

    /// Page `inc` as last published (rule 12).
    pub fn published(&self, inc: &str) -> Option<&Published> {
        self.pages.get(inc).and_then(|p| p.published.as_ref())
    }

    /// Page `inc`'s last read published nothing: it waits on the feed.
    pub fn held(&self, inc: &str) -> bool {
        self.pages.get(inc).is_some_and(|p| p.held)
    }

    /// Page `inc`'s publication draws as last good, stepped down: held, or
    /// owed a read since a start (rule 7) or the connection's end that
    /// hasn't answered yet (with no connection, always).
    pub fn last_good(&self, inc: &str) -> bool {
        self.pages.get(inc).is_some_and(|p| p.published.is_some() && (p.held || p.owed))
    }

    /// Deletion evidence held (rule 8): the tests' measure of its bound.
    #[cfg(test)]
    pub(crate) fn deleted_kept(&self) -> usize {
        self.deleted.len()
    }
}

/// A `pages.get` reply held to what was asked (rule 12): its `ident` is
/// `inc`'s, its page names that identity's `id`, `inc` and `owner`, and its
/// kept values, if any, name that `inc`. Each record as cards reads it
/// (`cards_spec::page::record`). `Ok`: the page's `rev`.
fn checked(v: &Value, inc: &str) -> Result<u64, String> {
    use cards_spec::page::record::{Ident, Saved, page};
    let ident = Ident::parse(v.get("ident").unwrap_or(&Value::Null)).map_err(|e| format!("ident: {e}"))?;
    if ident.inc.to_string() != inc {
        return Err(format!("the identity is {}, not {inc}", ident.inc));
    }
    let p = page(v.get("page").unwrap_or(&Value::Null)).map_err(|e| format!("page: {e}"))?;
    if p.id != ident.id || p.inc != ident.inc || p.owner != ident.owner {
        return Err("the page isn't that identity's".into());
    }
    match v.get("saved") {
        None | Some(Value::Null) => {}
        Some(s) => {
            let s = Saved::parse(s).map_err(|e| format!("saved: {e}"))?;
            if s.inc != ident.inc {
                return Err(format!("the kept values are {}'s", s.inc));
            }
        }
    }
    Ok(u64::from(p.rev))
}
