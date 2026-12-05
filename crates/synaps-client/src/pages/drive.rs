//! The reader driven over real connections (Unix), one step at a time: a
//! step does what the reader asks now (connect, send, close), then hands
//! it one reply, or nothing by the time given. E1 drives it against the
//! real `cards-ext`; the app will run it on a thread of its own.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::info::Daemon;
use super::link::Link;
use super::reader::{Conn, Out, Reader};

/// `info` by this, from the connect (as the desk's telemetry asks it).
const HELLO: Duration = Duration::from_secs(3);

/// What a step did.
#[derive(Clone, Debug, PartialEq)]
pub enum Stepped {
    Opened(Conn),
    Failed(Conn, String),
    /// A reply handed to the reader: its connection, id, the method it
    /// answered, and its line's length.
    Reply {
        conn: Conn,
        id: u64,
        method: String,
        bytes: usize,
    },
    Closed(Conn, String),
    /// Nothing came by the time given.
    Idle,
}

/// The reader, and its connections to one socket.
pub struct Drive {
    pub reader: Reader,
    pub path: PathBuf,
    pub daemon: Daemon,
    uid: u32,
    start: Instant,
    links: BTreeMap<Conn, Link>,
    /// Each request in flight's method, by connection and id.
    methods: BTreeMap<(Conn, u64), &'static str>,
}

impl Drive {
    pub fn new(path: PathBuf, daemon: Daemon, reader: Reader) -> Drive {
        Drive { reader, path, daemon, uid: super::link::uid(), start: Instant::now(), links: BTreeMap::new(), methods: BTreeMap::new() }
    }

    /// Tests: the server must run as `uid`.
    pub fn as_uid(mut self, uid: u32) -> Drive {
        self.uid = uid;
        self
    }

    /// Milliseconds since this drive began: the reader's clock.
    pub fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// One step, waiting at most `wait` for a reply.
    pub fn step(&mut self, wait: Duration) -> Stepped {
        self.reader.tick(self.now_ms());
        while let Some(out) = self.reader.next_out() {
            match out {
                Out::Connect(c) => {
                    return match Link::open(&self.path, &self.daemon, self.uid, Instant::now() + HELLO) {
                        Ok(l) => {
                            let info = l.info.clone();
                            self.links.insert(c, l);
                            self.reader.opened(c, info);
                            Stepped::Opened(c)
                        }
                        Err(u) => {
                            self.reader.failed(c, u.why.clone());
                            Stepped::Failed(c, u.why)
                        }
                    };
                }
                Out::Send { conn, id, method, params } => {
                    let Some(l) = self.links.get_mut(&conn) else { continue };
                    if let Err(e) = l.send(id, method, &params) {
                        let why = format!("{}: {e}", self.path.display());
                        self.links.remove(&conn);
                        self.reader.closed(conn, why.clone());
                        return Stepped::Closed(conn, why);
                    }
                    self.methods.insert((conn, id), method);
                }
                Out::Close(c) => {
                    self.links.remove(&c);
                    self.methods.retain(|(k, _), _| *k != c);
                }
            }
        }
        let until_due = self.reader.due().map(|d| Duration::from_millis(d.saturating_sub(self.now_ms())));
        let wait = until_due.map_or(wait, |d| d.min(wait));
        let Some((c, _)) = self.reader.conn() else {
            std::thread::sleep(wait);
            return Stepped::Idle;
        };
        let Some(l) = self.links.get_mut(&c) else {
            self.reader.closed(c, "no link".into());
            return Stepped::Closed(c, "no link".into());
        };
        match l.recv(Instant::now() + wait) {
            Ok(Some((id, bytes, answer))) => {
                let method = self.methods.remove(&(c, id)).unwrap_or_default().to_string();
                self.reader.tick(self.now_ms());
                self.reader.reply(c, id, bytes, answer);
                Stepped::Reply { conn: c, id, method, bytes }
            }
            Ok(None) => Stepped::Idle,
            Err(why) => {
                self.links.remove(&c);
                self.methods.retain(|(k, _), _| *k != c);
                self.reader.closed(c, why.clone());
                Stepped::Closed(c, why)
            }
        }
    }
}
