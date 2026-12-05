//! The reader's tests (§7.2, R2b's gate): where it looks and what `info`
//! must say; the link's checks against sockets of the test's own; and the
//! cases W1 to W29, each the reader against a model of the lane
//! ([`model`]), stepped one reply at a time so the test acts between two.
//! E1, on the real lane, is `tests/pages_e1.rs`.

use std::collections::BTreeSet;

use serde_json::Value;

use super::info::{Daemon, Info};
use super::reader::{Conn, LaneError, Listing, Out, Reader};

mod lifecycle;
// The socket, its peer and `info`: a Unix lane (elsewhere `socket` says
// none, as `pages_need_a_unix` checks).
#[cfg(unix)]
mod looks;
// One connection's edges, byte by byte: a raw server.
#[cfg(unix)]
mod edges;
mod model;
mod reads;
mod walks;

use model::Model;

/// The window's daemon, as the model serves it.
fn daemon_of(m: &Model) -> Daemon {
    Daemon { pid: m.pid, profile: m.profile.clone() }
}

/// An incarnation no store holds: what rule 8 says of one never named.
const PROBE: &str = "pg-ffffffffffffffffffffffff";

/// The reader against the model, stepped by the test.
pub(crate) struct Bench {
    pub r: Reader,
    pub m: Model,
    pub now: u64,
    pub daemon: Daemon,
    /// Connections the reader asked for, opened and not yet closed by it.
    pub open: BTreeSet<Conn>,
    /// Replies delivered, in order: `(conn, method)`.
    pub delivered: Vec<(Conn, String)>,
    /// After each delivered reply (W10's check, where a case sets it).
    pub each: Option<fn(&Bench)>,
}

/// Parked waits in tests ask this long; only `time_out` ends one.
const PARK: u64 = 30_000;

impl Bench {
    pub fn new(m: Model) -> Bench {
        let daemon = daemon_of(&m);
        Bench { r: Reader::new(PARK), m, now: 0, daemon, open: BTreeSet::new(), delivered: Vec::new(), each: None }
    }

    /// A model with these pages made, read and settled, a wait parked.
    pub fn settled(ids: &[&str]) -> Bench {
        let mut m = Model::new();
        for id in ids {
            m.make(id);
        }
        let mut b = Bench::new(m);
        b.run();
        assert_eq!(b.r.index_state(), Listing::Settled, "{:?}", b.r.faults());
        b
    }

    /// The connection now.
    pub fn conn(&self) -> Conn {
        self.r.conn().map(|(c, _)| c).expect("a connection")
    }

    /// Do what the reader asks now: connections, requests, closes.
    pub fn flush(&mut self) {
        for _ in 0..10_000 {
            let Some(out) = self.r.next_out() else { return };
            match out {
                Out::Connect(c) => match self.m.connect(c).and_then(|v| Info::check(&v, &self.daemon)) {
                    Ok(info) => {
                        self.open.insert(c);
                        self.r.opened(c, info);
                    }
                    Err(why) => {
                        self.m.close(c);
                        self.r.failed(c, why);
                    }
                },
                Out::Send { conn, id, method, params } => {
                    assert!(self.open.contains(&conn), "{method} on {conn}, which isn't open");
                    self.m.take(conn, id, method, params);
                }
                Out::Close(c) => {
                    self.open.remove(&c);
                    self.m.close(c);
                }
            }
        }
        panic!("the reader asks without end");
    }

    /// Flush, then deliver one reply of the connection now. `false`: none
    /// to give (nothing asked, or only a parked wait).
    pub fn step(&mut self) -> bool {
        self.flush();
        let Some((c, _)) = self.r.conn() else { return false };
        let delivered = self.deliver(c);
        self.flush();
        delivered
    }

    /// One reply of connection `c`, whichever it is, handed to the reader.
    pub fn deliver(&mut self, c: Conn) -> bool {
        let method = self.m.conns.get(&c).and_then(|q| q.front_method());
        let Some(line) = self.m.answer(c) else { return false };
        let v: Value = serde_json::from_str(&line).unwrap();
        let id = v["id"].as_u64().unwrap();
        let answer = match v.get("error") {
            Some(e) => Err(LaneError::of(e)),
            None => Ok(v["result"].clone()),
        };
        self.delivered.push((c, method.unwrap_or_default()));
        self.r.reply(c, id, line.len(), answer);
        if let Some(f) = self.each {
            f(self);
        }
        true
    }

    /// Step until nothing is left to give, timers aside. The clock doesn't
    /// move here, and at one instant a reader walks a few times at most (a
    /// walk dropped, over its budget or started again a second time, waits):
    /// past 64 it walks without end, said now rather than never.
    pub fn run(&mut self) {
        let walks = |b: &Bench| b.r.counts().index_walks + b.r.counts().gone_walks;
        let before = walks(self);
        for _ in 0..100_000 {
            assert!(walks(self) - before <= 64, "the reader walks without end at {} ms: {:?}", self.now, self.r.faults());
            if !self.step() {
                self.flush();
                let Some((c, _)) = self.r.conn() else { return };
                if !self.m.ready(c) {
                    return;
                }
            }
        }
        panic!("no end of replies");
    }

    /// The clock moves `ms`; timers due fire, and what follows runs.
    pub fn advance(&mut self, ms: u64) {
        self.now += ms;
        self.r.tick(self.now);
        self.run();
    }

    /// Run, letting every timer fire, up to `ms` of clock.
    pub fn run_for(&mut self, ms: u64) {
        let end = self.now + ms;
        self.run();
        while let Some(due) = self.r.due().filter(|d| *d <= end) {
            // A timer is later than the clock, or it never fires.
            assert!(due > self.now, "a timer due at {due} ms, the clock at {} ms", self.now);
            self.now = due;
            self.r.tick(self.now);
            self.run();
        }
        self.now = end;
        self.r.tick(end);
        self.run();
    }

    /// The parked wait times out.
    pub fn time_out(&mut self) {
        let c = self.conn();
        self.m.time_out(c);
        self.run();
    }

    /// The connection drops under the reader.
    pub fn drop_conn(&mut self) -> Conn {
        let c = self.conn();
        self.open.remove(&c);
        self.r.closed(c, "the lane closed the connection".into());
        c
    }

    /// The held index's ids, in order.
    pub fn ids(&self) -> Vec<String> {
        self.r.index().iter().map(|r| r.id.clone()).collect()
    }

    pub fn row(&self, id: &str) -> Value {
        self.r.index().iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no row {id}: {:?}", self.ids())).raw.clone()
    }

    /// The held deleted rows' incarnations, newest first.
    pub fn gone_incs(&self) -> Vec<String> {
        self.r.gone().iter().map(|g| g.inc.clone()).collect()
    }

    /// Requests the reader sent of `method`.
    pub fn sent(&self, method: &str) -> u64 {
        self.r.counts().of(method)
    }
}

impl model::MConn {
    fn front_method(&self) -> Option<String> {
        self.front().map(|(_, m, _)| m.clone())
    }
}

/// W10's check after every reply: an incarnation never named reads
/// unknown, never deleted, while the index isn't settled; and "both
/// settled" holds only while both are.
pub(crate) fn unknown_until_settled(b: &Bench) {
    use super::reader::Fate;
    if b.r.index_state() != Listing::Settled {
        assert_eq!(b.r.fate(PROBE), Fate::Unknown, "an incarnation the list doesn't hold read as deleted before it settled");
    } else {
        assert_eq!(b.r.fate(PROBE), Fate::Deleted);
    }
    let both = b.r.index_state() == Listing::Settled && b.r.gone_state() == Listing::Settled;
    assert_eq!(b.r.both_settled(), both, "both settled, said wrongly");
}

/// `n` ids that sort as their numbers: `p000`, `p001`, …
fn ids(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("p{i:03}")).collect()
}

fn refs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// Off a Unix there is no lane to look for: no flag, run dir or variable
/// names a socket (§7.2: pages need a Unix).
#[cfg(not(unix))]
#[test]
fn pages_need_a_unix() {
    let run = std::path::Path::new("C:/run");
    for (local, flag, env) in [(true, Some("C:/a.sock"), None), (true, None, None), (false, None, Some("C:/b.sock"))] {
        assert_eq!(super::candidate(local, run, None, flag, env), None);
    }
}
