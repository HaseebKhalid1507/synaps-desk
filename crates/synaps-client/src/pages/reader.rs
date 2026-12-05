//! The reader of the pages lane (§7.2, "Reading the two lists: the desk's
//! contract", rules 1 to 12), without I/O.

use std::collections::BTreeMap;

use serde_json::Value;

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

/// The reader. See the module's rules.
#[derive(Debug, Default)]
pub struct Reader {
    counts: Counts,
}

impl Reader {
    /// A reader whose parked `wait`s ask `park_ms` (at most 30,000).
    pub fn new(park_ms: u64) -> Reader {
        let _ = park_ms;
        Reader::default()
    }

    /// The clock moved to `now_ms` (the driver's, from its start).
    pub fn tick(&mut self, now_ms: u64) {
        let _ = now_ms;
    }

    /// When a timer next fires (a back-off), if one is set.
    pub fn due(&self) -> Option<u64> {
        None
    }

    /// The next thing to do, if any.
    pub fn next(&mut self) -> Option<Out> {
        None
    }

    /// Connection `conn` is open, and its `info` checked.
    pub fn opened(&mut self, conn: Conn, info: Info) {
        let _ = (conn, info);
    }

    /// Connection `conn` couldn't be opened.
    pub fn failed(&mut self, conn: Conn, why: String) {
        let _ = (conn, why);
    }

    /// Connection `conn` ended.
    pub fn closed(&mut self, conn: Conn, why: String) {
        let _ = (conn, why);
    }

    /// A reply on `conn`: its id, its line's length, and what it said.
    pub fn reply(&mut self, conn: Conn, id: u64, bytes: usize, answer: Answer) {
        let _ = (conn, id, bytes, answer);
    }

    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    /// The feed's entries this reader heard, in order, the last 256 (E1's
    /// and the tests' window on what a `wait` named).
    pub fn heard(&self) -> &[Value] {
        &[]
    }

    /// The faults the lane made (rule 9), in order, last 32.
    pub fn faults(&self) -> &[String] {
        &[]
    }

    /// Why there is no connection now, if there isn't.
    pub fn why(&self) -> Option<&str> {
        None
    }

    /// The connection now, and its `info`.
    pub fn conn(&self) -> Option<(Conn, &Info)> {
        None
    }

    /// The store the held lists are of.
    pub fn store(&self) -> Option<&str> {
        None
    }

    /// Where the next `wait` is from (rule 1).
    pub fn position(&self) -> Option<(&str, u64)> {
        None
    }

    /// The held index, in id order: the last swapped (rule 4).
    pub fn index(&self) -> &[IndexRow] {
        &[]
    }

    pub fn index_state(&self) -> Listing {
        Listing::Stale
    }

    /// `gone_n` as the last index reply said.
    pub fn gone_n(&self) -> Option<u64> {
        None
    }

    /// The held deleted rows, newest first.
    pub fn gone(&self) -> &[GoneRow] {
        &[]
    }

    pub fn gone_state(&self) -> Listing {
        Listing::Stale
    }

    /// The index and the deleted rows are both settled: what a sweep of
    /// local settings waits on (rule 8).
    pub fn both_settled(&self) -> bool {
        false
    }

    /// The deleted rows are needed (Ctrl P's deleted rows, a chip's
    /// `RESTORE`, a sweep), or let go (rule 6).
    pub fn need_gone(&mut self, need: bool) {
        let _ = need;
    }

    /// The index row matched to `inc` (rule 4): none for a null `inc`, or
    /// one two rows name.
    pub fn row(&self, inc: &str) -> Option<&IndexRow> {
        let _ = inc;
        None
    }

    /// The acts offered on a held index row (rule 4: none for a row whose
    /// `inc` is null or names another row's too; rule 10).
    pub fn acts_for(&self, row: &IndexRow) -> Vec<Act> {
        let _ = row;
        Vec::new()
    }

    /// Rule 8.
    pub fn fate(&self, inc: &str) -> Fate<'_> {
        let _ = inc;
        Fate::Unknown
    }

    /// The acts offered on `inc`'s row, of the store now.
    pub fn offers(&self, inc: &str) -> Vec<Act> {
        let _ = inc;
        Vec::new()
    }

    /// Ask `act` of `inc`: its number, whose answer [`Reader::answers`]
    /// gives. `Err`: not offered.
    pub fn act(&mut self, act: Act, inc: &str) -> Result<u64, String> {
        let _ = (act, inc);
        Err("not built".into())
    }

    /// The acts answered since the last call.
    pub fn answers(&mut self) -> Vec<(u64, ActAnswer)> {
        Vec::new()
    }

    /// The desk shows page `inc`: read it, and again as the feed names it.
    pub fn want(&mut self, inc: &str) {
        let _ = inc;
    }

    pub fn unwant(&mut self, inc: &str) {
        let _ = inc;
    }

    /// Page `inc` as last published (rule 12).
    pub fn published(&self, inc: &str) -> Option<&Published> {
        let _ = inc;
        None
    }

    /// Page `inc`'s last read published nothing: it waits on the feed.
    pub fn held(&self, inc: &str) -> bool {
        let _ = inc;
        false
    }
}
