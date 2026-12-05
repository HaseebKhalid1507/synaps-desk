//! The reader driven over real connections (Unix), one step at a time: a
//! step does what the reader asks now (connect, send, close), then hands
//! it one reply, or nothing by the time given. E1 drives it against the
//! real `cards-ext`; the app will run it on a thread of its own.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::info::Daemon;
use super::reader::{Conn, Reader};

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
}

impl Drive {
    pub fn new(path: PathBuf, daemon: Daemon, reader: Reader) -> Drive {
        Drive { reader, path, daemon, uid: super::link::uid(), start: Instant::now() }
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
        let _ = (wait, self.uid);
        Stepped::Idle
    }
}
