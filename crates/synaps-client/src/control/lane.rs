//! The control thread (§5.3), Unix. It runs while some window has Any, off
//! the UI thread, and owns the socket, the framing, the parsing and the
//! arrival and read buckets. It holds no replay state, and never reads the
//! UI: the one thing of the UI's it holds is a `state` read's export, owned
//! and captured in its turn, until it has made that answer
//! ([`Lane::reply_later`]: at most [`LATER_MAX`] of them, weighing at most
//! [`LATER_BYTES`], at once).
//!
//! - **Dial** (§1.3): connect; the server must be this user, asked of the
//!   connection; `hello {role: desk}`; the relay's daemon lifetime must be
//!   this desk's own `Welcome`'s; `desk.hello`; then the first summary at
//!   once. All three go out within the handshake's one deadline (2 s), the
//!   relay's from accept to that first summary.
//! - **Serve:** `desk.call`, `desk.cancel` and `desk.seen` go to the UI, one
//!   message a turn, over a bounded queue ([`super::queue`]) in the order
//!   they came. A full queue answers a call `overloaded` and a `desk.seen`
//!   not at all; a cancel has room past the calls', and one past that ends
//!   the connection (overload's fallback), so none is ever lost. Replies come back in any order
//!   and are written as they come. A reply whose result is made here
//!   ([`Lane::reply_later`]: `state`'s, fitted to its room and made JSON
//!   off the UI's turn) is made as it is taken, in the order the UI's
//!   replies came: one made here holds those queued after it until it is
//!   made. A read's reply keeps its seal in the output until its first
//!   byte is written, and is checked against the fences immediately before
//!   the write that would begin it (§4.5): made or not, a read whose grant
//!   ended first is refused there, its payload never written.
//!   Summaries go on change, at most 4 a second, the newest only.
//! - **Redial:** a lost connection, a `duplicate` or a `wrong_daemon` waits
//!   1 s, doubling to 30 s, then dials again; a handshake through resets
//!   it. A desk table outlives every connection (it is the UI's).
//! - **End:** [`Lane::close`], when the last grant ends. The UI never joins
//!   the thread; it ends at its next wake.

use std::collections::VecDeque;
use std::io::{self, Read as _, Write as _};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cards_spec::control::frame::{self, DeskCall, DeskCancel, DeskHello, DeskSeen, Failure, Frame, Hello, Method, Role, Summary, Welcome};
use cards_spec::control::{Code, FRAME_MAX, Fault, HELLO_MS, PENDING_DESK_MAX, PROTOCOL, REDIAL_MS, RelayBoot, SUMMARY_PER_S, Why};
use serde_json::Value;

use super::bucket::Bucket;
use super::desk::{Reply, ToDesk};
use super::fence::{Fences, Seal};
pub use super::queue::TO_DESK_MAX;
use super::queue::Tx;
use crate::peer::same_user;

/// Every `desk.call` frame, before the UI sees it (§4.5).
pub const ARRIVAL_PER_S: u32 = 40;
/// The reads, at arrival: `state`, `commands`, `log`.
pub const STATE_PER_S: u32 = 10;
pub const COMMANDS_PER_S: u32 = 2;
pub const LOG_PER_S: u32 = 2;

/// Results made here ([`Lane::reply_later`]) pending at once: queued for
/// the thread, taken in its batch, or being made, until each one's line is
/// in the output, or it is dropped unmade.
pub const LATER_MAX: usize = 8;
/// What those pending at once weigh, each as its maker says
/// ([`Lane::reply_later`]'s `weight`: the heap its snapshot holds), at
/// most: the deferred-state allowance, apart from the output's
/// [`PENDING_DESK_MAX`]. One made at a time also has its working memory:
/// its JSON value, at most `state`'s room as text, and its framed line.
pub const LATER_BYTES: usize = 4 * 1024 * 1024;

/// How the thread dials.
#[derive(Clone)]
pub struct Config {
    pub path: PathBuf,
    /// The server must be this user (this process's, outside tests).
    pub uid: u32,
    /// This desk: its instance, host label, version and daemon lifetime.
    pub hello: DeskHello,
    pub handshake: Duration,
    /// The first wait before a redial, and the longest.
    pub redial: (Duration, Duration),
    /// Called after each message for the UI: wake its turn.
    pub notify: Arc<dyn Fn() + Send + Sync>,
}

impl Config {
    pub fn new(path: PathBuf, uid: u32, hello: DeskHello, notify: Arc<dyn Fn() + Send + Sync>) -> Config {
        Config {
            path,
            uid,
            hello,
            handshake: Duration::from_millis(HELLO_MS),
            redial: (Duration::from_millis(REDIAL_MS.0), Duration::from_millis(REDIAL_MS.1)),
            notify,
        }
    }
}

/// Where the lane is, for Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not connected; why the last try didn't hold.
    Dialing(String),
    /// Through the handshake with this relay.
    Ready(RelayBoot),
    /// Closed: no window has Any.
    Ended,
}

struct Shared {
    stop: AtomicBool,
    /// Tests: end the relay connection, as a reset would ([`Lane::sever`]).
    /// Not in a build the app ships.
    #[cfg(any(test, feature = "test-support"))]
    sever: AtomicBool,
    out: Mutex<VecDeque<(Reply, Option<Made>)>>,
    /// The results made here pending, and their weight.
    later: Arc<Pending>,
    summary: Mutex<Summary>,
    dirty: AtomicBool,
    status: Mutex<Status>,
    /// Each wait the thread has made: an idle lane waits, never spins.
    waits: AtomicU64,
    /// The most a connection's output has held: never past
    /// `PENDING_DESK_MAX`.
    peak: AtomicUsize,
    /// Replies the thread has taken into a connection's output.
    taken: AtomicU64,
}

/// A reply's result made by the thread as it takes the reply, off the
/// UI's turn (§5.3): `state`'s export, fitted to its room and made JSON.
/// It becomes the answer's `result`, in its key's place.
pub type Later = Box<dyn FnOnce() -> Value + Send>;

/// The results made here pending: how many, and their weight.
#[derive(Default)]
struct Pending(Mutex<(usize, usize)>);

impl Pending {
    /// A place for one of `weight`, if the allowance has it.
    fn admit(self: &Arc<Self>, weight: usize) -> Option<Place> {
        let mut p = self.0.lock().expect("lane");
        if p.0 >= LATER_MAX || p.1.saturating_add(weight) > LATER_BYTES {
            return None;
        }
        *p = (p.0 + 1, p.1 + weight);
        Some(Place { of: self.clone(), weight })
    }

    #[cfg(any(test, feature = "test-support"))]
    fn now(&self) -> (usize, usize) {
        *self.0.lock().expect("lane")
    }
}

/// One result's place in the allowance, given back when it goes, however
/// it goes: made and its line in the output, dropped unmade (its
/// connection gone, the lane ended), or its reply refused.
struct Place {
    of: Arc<Pending>,
    weight: usize,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut p = self.of.0.lock().unwrap_or_else(|e| e.into_inner());
        *p = (p.0 - 1, p.1 - self.weight);
    }
}

/// A result to make, admitted.
struct Made {
    make: Later,
    place: Place,
}

/// The UI's handle on the thread.
pub struct Lane {
    sh: Arc<Shared>,
    wake: UnixStream,
}

impl Lane {
    /// Start the thread, with the summary to send first. Messages for the
    /// UI go to `to_desk` ([`super::queue::to_desk`]'s).
    pub fn start(cfg: Config, fences: Arc<Fences>, summary: Summary, to_desk: Tx) -> io::Result<Lane> {
        let (wake, wake_r) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        wake_r.set_nonblocking(true)?;
        let sh = Arc::new(Shared {
            stop: AtomicBool::new(false),
            #[cfg(any(test, feature = "test-support"))]
            sever: AtomicBool::new(false),
            out: Mutex::new(VecDeque::new()),
            later: Arc::default(),
            summary: Mutex::new(summary),
            dirty: AtomicBool::new(false),
            status: Mutex::new(Status::Dialing("dialing".into())),
            waits: AtomicU64::new(0),
            peak: AtomicUsize::new(0),
            taken: AtomicU64::new(0),
        });
        let sh2 = sh.clone();
        std::thread::Builder::new().name("synaps-desk control".into()).spawn(move || run(&sh2, &cfg, &fences, &to_desk, &wake_r))?;
        Ok(Lane { sh, wake })
    }

    fn poke(&self) {
        let _ = (&self.wake).write(&[1]);
    }

    /// Write `r` when its turn comes; dropped if its connection is gone.
    pub fn reply(&self, r: Reply) {
        self.queue(r, None);
    }

    /// Write `r` when its turn comes, its answer's `result` made by `later`
    /// on this thread as it is taken, off the UI's turn (§5.3). Dropped,
    /// `later` never run, if the thread already knows its connection is
    /// gone (retired, or another's). A close it hasn't seen yet doesn't
    /// stop it: made, it goes with that connection, never written to the
    /// next. `weight`: the heap `later` holds, bytes.
    ///
    /// Never blocks: past the allowance ([`LATER_MAX`] pending, or
    /// [`LATER_BYTES`] of weight), `later` is dropped now, unmade, and an
    /// `overloaded` answer for `r`'s id is queued in its place (false): the
    /// refusal is chosen at once, and written in its turn, behind the
    /// replies queued before it. It carries nothing of the window, so it
    /// has no seal. A read is never reserved: the same id sent again is
    /// read afresh.
    pub fn reply_later(&self, r: Reply, weight: usize, later: Later) -> bool {
        match self.sh.later.admit(weight) {
            Some(place) => {
                self.queue(r, Some(Made { make: later, place }));
                true
            }
            None => {
                drop(later);
                let f =
                    Failure::new(Fault::plain(Code::Overloaded), "the desk is still making its earlier state answers; resend the same id");
                self.queue(Reply { outcome: Err(f), seal: None, ..r }, None);
                false
            }
        }
    }

    fn queue(&self, r: Reply, made: Option<Made>) {
        self.sh.out.lock().expect("lane").push_back((r, made));
        self.poke();
    }

    /// The results made here pending, and their weight (tests: within the
    /// allowance, and given back however each goes).
    #[cfg(any(test, feature = "test-support"))]
    pub fn later(&self) -> (usize, usize) {
        self.sh.later.now()
    }

    /// The newest summary, sent at most 4 a second.
    pub fn summary(&self, s: Summary) {
        *self.sh.summary.lock().expect("lane") = s;
        self.sh.dirty.store(true, Ordering::SeqCst);
        self.poke();
    }

    /// How many times the thread has waited (tests: it never spins).
    #[cfg(test)]
    pub(crate) fn waits(&self) -> u64 {
        self.sh.waits.load(Ordering::SeqCst)
    }

    /// The most a connection's output has held (tests: within its bound).
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.sh.peak.load(Ordering::SeqCst)
    }

    /// How many replies the thread has taken into its output (tests: a
    /// reply is past the UI's queue, waiting for the socket).
    #[cfg(test)]
    pub(crate) fn taken(&self) -> u64 {
        self.sh.taken.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> Status {
        self.sh.status.lock().expect("lane").clone()
    }

    /// Tests: the relay connection ends at the thread's next wake, as a
    /// reset would end it, and the thread dials again.
    #[cfg(any(test, feature = "test-support"))]
    pub fn sever(&self) {
        self.sh.sever.store(true, Ordering::SeqCst);
        self.poke();
    }

    /// End the lane: the thread closes the socket at its next wake.
    pub fn close(&self) {
        self.sh.stop.store(true, Ordering::SeqCst);
        self.poke();
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.close();
    }
}

fn set_status(sh: &Shared, s: Status) {
    *sh.status.lock().expect("lane") = s;
}

/// The buckets, per desk: they outlive connections.
struct Buckets {
    base: Instant,
    arrival: Bucket,
    reads: [Bucket; 3],
}

impl Buckets {
    fn ms(&self) -> u64 {
        u64::try_from(self.base.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

fn run(sh: &Shared, cfg: &Config, fences: &Fences, tx: &Tx, wake: &UnixStream) {
    let mut backoff = cfg.redial.0;
    let mut conn = 0u64;
    let mut b = Buckets {
        base: Instant::now(),
        arrival: Bucket::new(ARRIVAL_PER_S, ARRIVAL_PER_S),
        reads: [Bucket::new(STATE_PER_S, STATE_PER_S), Bucket::new(COMMANDS_PER_S, COMMANDS_PER_S), Bucket::new(LOG_PER_S, LOG_PER_S)],
    };
    while !sh.stop.load(Ordering::SeqCst) {
        match dial(sh, cfg) {
            Ok((stream, welcome, got)) => {
                // Each connection through its handshake has its own number:
                // a reply made for one is never written to another.
                conn += 1;
                backoff = cfg.redial.0;
                set_status(sh, Status::Ready(welcome.relay_boot));
                let mut live = Live { conn, s: stream, got, out: Out::default(), relay_boot: welcome.relay_boot };
                let why = serve(sh, cfg, fences, tx, wake, &mut live, &mut b);
                // Closed now: the UI is told when its queue has room.
                drop(live);
                if tx.send(ToDesk::Closed { conn }).is_err() {
                    break;
                }
                (cfg.notify)();
                set_status(sh, Status::Dialing(why));
            }
            Err(why) => set_status(sh, Status::Dialing(why)),
        }
        // Replies for a connection that's gone go with it.
        sh.out.lock().expect("lane").clear();
        if sh.stop.load(Ordering::SeqCst) {
            break;
        }
        nap(sh, wake, backoff);
        backoff = (backoff * 2).min(cfg.redial.1);
    }
    set_status(sh, Status::Ended);
}

/// Wait `d`, or until closed.
fn nap(sh: &Shared, wake: &UnixStream, d: Duration) {
    let end = Instant::now() + d;
    while !sh.stop.load(Ordering::SeqCst) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        let mut p = [pollfd(wake, libc::POLLIN)];
        wait(sh, &mut p, ms_of(left));
        drain(wake);
    }
}

fn ms_of(d: Duration) -> i32 {
    i32::try_from(d.as_millis()).unwrap_or(i32::MAX).max(1)
}

/// Take the wake-ups waiting: one read of up to 4 KiB of them. Any left
/// wake the next wait at once, and are taken then.
fn drain(wake: &UnixStream) {
    let _ = (&*wake).read(&mut [0u8; 4_096]);
}

fn pollfd(fd: &impl AsRawFd, events: libc::c_short) -> libc::pollfd {
    libc::pollfd { fd: fd.as_raw_fd(), events, revents: 0 }
}

/// `poll`, counted: each fd's `revents`, left 0 if it fails or times out.
fn wait(sh: &Shared, fds: &mut [libc::pollfd], timeout_ms: i32) {
    sh.waits.fetch_add(1, Ordering::SeqCst);
    // SAFETY: `fds` is a live slice of pollfds, its length as given.
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
}

/// The handshake, by one deadline: the stream, the relay's welcome, and
/// any bytes read past it.
fn dial(sh: &Shared, cfg: &Config) -> Result<(UnixStream, Welcome, Vec<u8>), String> {
    let at = cfg.path.display().to_string();
    let by = Instant::now() + cfg.handshake;
    let mut s = UnixStream::connect(&cfg.path).map_err(|e| format!("{at}: {e}"))?;
    same_user(&s, cfg.uid).map_err(|e| format!("{at}: {e}"))?;
    let mut got = Vec::new();
    send_by(&mut s, &frame::request(0, Method::Hello, &Hello { role: Role::Desk, protocol: PROTOCOL }), by)?;
    let w: Welcome = match reply_by(&mut s, &mut got, 0, by)? {
        Ok(Value::Object(o)) => frame::params(&o).map_err(|e| format!("the relay's hello: {e}"))?,
        Ok(_) => return Err("the relay's hello isn't an object".into()),
        Err(f) => return Err(format!("the relay refused hello: {} ({})", f.fault, f.message)),
    };
    let theirs = w.daemon.life();
    if theirs != cfg.hello.daemon {
        return Err(format!(
            "wrong daemon: the relay serves pid {} generation {}, and this desk's daemon is pid {} generation {}",
            theirs.pid, theirs.generation, cfg.hello.daemon.pid, cfg.hello.daemon.generation
        ));
    }
    send_by(&mut s, &frame::request(1, Method::DeskHello, &cfg.hello), by)?;
    if let Err(f) = reply_by(&mut s, &mut got, 1, by)? {
        return Err(format!("the relay refused desk.hello: {} ({})", f.fault, f.message));
    }
    sh.dirty.store(false, Ordering::SeqCst);
    let first = sh.summary.lock().expect("lane").clone();
    send_by(&mut s, &frame::notification(Method::DeskSummary, &first), by)?;
    Ok((s, w, got))
}

fn send_by(s: &mut UnixStream, line: &str, by: Instant) -> Result<(), String> {
    let left = by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or("the handshake ran out of time")?;
    s.set_write_timeout(Some(left)).map_err(|e| e.to_string())?;
    s.write_all(line.as_bytes()).map_err(|e| format!("the handshake: {e}"))
}

/// The reply to request `want`, by `by`.
fn reply_by(s: &mut UnixStream, got: &mut Vec<u8>, want: u64, by: Instant) -> Result<Result<Value, Failure>, String> {
    loop {
        let line = match take_line(got) {
            Some(l) => l,
            None => {
                // A frame is at most FRAME_MAX with its newline: this many
                // with none yet can't be one (the relay's own rule, §5.3).
                if got.len() >= FRAME_MAX {
                    return Err("the relay's line is too long".into());
                }
                let left = by.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or("the relay didn't answer in time")?;
                s.set_read_timeout(Some(left)).map_err(|e| e.to_string())?;
                let mut buf = [0u8; 8192];
                match s.read(&mut buf) {
                    Ok(0) => return Err("the relay closed the connection".into()),
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                    // A signal, or the read's timeout: the deadline says.
                    Err(e) if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                    Err(e) => return Err(format!("the handshake: {e}")),
                }
                continue;
            }
        };
        return match Frame::parse(&line) {
            Ok(Frame::Reply { id, outcome }) if id == want => Ok(outcome),
            Ok(_) => Err("the relay sent something else in the handshake".into()),
            Err(r) => Err(format!("the relay's line isn't a frame: {}", r.message)),
        };
    }
}

/// The next whole line, without its newline.
fn take_line(got: &mut Vec<u8>) -> Option<Vec<u8>> {
    let i = got.iter().position(|&b| b == b'\n')?;
    let mut line: Vec<u8> = got.drain(..=i).collect();
    line.pop();
    Some(line)
}

/// A line waiting for the socket. A read's keeps its frame id and seal
/// until its first byte is written.
struct Line {
    text: String,
    read: Option<(u64, Seal)>,
}

/// Lines handed to one write at most.
const BATCH: usize = 64;

/// A connection's output, in order: whole lines, the first perhaps partly
/// written.
#[derive(Default)]
struct Out {
    lines: VecDeque<Line>,
    /// Bytes of the first line already written.
    sent: usize,
    /// Bytes held, not yet written.
    len: usize,
}

impl Out {
    fn push(&mut self, text: String, read: Option<(u64, Seal)>) {
        self.len += text.len();
        self.lines.push_back(Line { text, read });
    }

    fn len(&self) -> usize {
        self.len
    }

    fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// One write of what's waiting: as much as the socket takes of the
    /// first `BATCH` lines. Each line this write may begin is checked at
    /// its fence first, immediately before the write (§4.5): a read whose
    /// grant has ended since (STOP, Off) is replaced whole by its refusal,
    /// for its id, and its payload never goes. A line already begun is
    /// finished as it is: its check came before its first byte, so it is
    /// ordered before the revoke, and a refusal spliced into it would break
    /// the frame. `WouldBlock` and `Interrupted` write nothing; any other
    /// error is the connection's end.
    fn write(&mut self, w: &mut impl io::Write, fences: &Fences) -> io::Result<()> {
        let begun = self.sent > 0;
        for (i, l) in self.lines.iter_mut().take(BATCH).enumerate() {
            if i == 0 && begun {
                continue;
            }
            if let Some((id, seal)) = l.read
                && let Err(why) = fences.check(&seal)
            {
                let text = revoked(id, why);
                self.len = self.len - l.text.len() + text.len();
                *l = Line { text, read: None };
            }
        }
        let n = {
            let mut bufs = [io::IoSlice::new(&[]); BATCH];
            let k = self.lines.len().min(BATCH);
            for (i, l) in self.lines.iter().take(k).enumerate() {
                let from = if i == 0 { self.sent } else { 0 };
                bufs[i] = io::IoSlice::new(&l.text.as_bytes()[from..]);
            }
            match w.write_vectored(&bufs[..k]) {
                Ok(n) => n,
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => return Ok(()),
                Err(e) => return Err(e),
            }
        };
        self.advance(n);
        Ok(())
    }

    /// `n` bytes went: the lines they finish go, and the one they end
    /// inside, if any, is begun.
    fn advance(&mut self, mut n: usize) {
        self.len -= n;
        while n > 0 {
            let left = self.lines[0].text.len() - self.sent;
            if n < left {
                self.sent += n;
                return;
            }
            n -= left;
            self.sent = 0;
            self.lines.pop_front();
        }
    }
}

/// A read's line once its grant has ended: `not_allowed: stopped` or
/// `grant_ended`, for its id, and nothing of what it read.
fn revoked(id: u64, why: Why) -> String {
    let message = if why == Why::Stopped {
        "STOP was pressed before this read was written: nothing was read out"
    } else {
        "agents may no longer drive this window: nothing was read out"
    };
    frame::reply(id, Err::<&Value, _>(&Failure::new(Fault::with(Code::NotAllowed, why), message)))
}

/// One connection through its handshake.
struct Live {
    conn: u64,
    s: UnixStream,
    got: Vec<u8>,
    out: Out,
    relay_boot: RelayBoot,
}

impl Live {
    /// Queue a reply line (a read's with its seal), or, past the desk's
    /// bound, an `overloaded` one for the same id. False: not even that
    /// fits (the relay isn't reading), and the connection ends.
    fn reply(&mut self, id: u64, line: String, seal: Option<Seal>) -> bool {
        if self.out.len() + line.len() <= PENDING_DESK_MAX {
            self.out.push(line, seal.map(|s| (id, s)));
            return true;
        }
        let f = Failure::new(Fault::plain(Code::Overloaded), "the desk's output is full; resend the same id");
        let small = frame::reply(id, Err::<&Value, _>(&f));
        if self.out.len() + small.len() <= PENDING_DESK_MAX {
            self.out.push(small, None);
            return true;
        }
        false
    }

    fn fail(&mut self, id: u64, f: &Failure) -> bool {
        self.reply(id, frame::reply(id, Err::<&Value, _>(f)), None)
    }
}

/// Serve one connection until it ends or the lane closes: why it ended.
fn serve(sh: &Shared, cfg: &Config, fences: &Fences, tx: &Tx, wake: &UnixStream, c: &mut Live, b: &mut Buckets) -> String {
    if let Err(e) = c.s.set_nonblocking(true) {
        return e.to_string();
    }
    let pace = Duration::from_millis(1_000 / u64::from(SUMMARY_PER_S));
    let mut last_summary = Instant::now();
    loop {
        while let Some(line) = take_line(&mut c.got) {
            match handle(&line, cfg, tx, c, b) {
                Ok(()) => {}
                Err(why) => return why,
            }
        }
        if c.got.len() >= FRAME_MAX {
            return "the relay sent a line over the limit".into();
        }
        if !queue_replies(sh, c) {
            return "the relay isn't reading".into();
        }
        let mut timeout = -1;
        if sh.dirty.load(Ordering::SeqCst) {
            let since = last_summary.elapsed();
            if since >= pace {
                sh.dirty.store(false, Ordering::SeqCst);
                let s = sh.summary.lock().expect("lane").clone();
                c.out.push(frame::notification(Method::DeskSummary, &s), None);
                last_summary = Instant::now();
            } else {
                timeout = ms_of(pace - since);
            }
        }
        sh.peak.fetch_max(c.out.len(), Ordering::SeqCst);
        if !c.out.is_empty()
            && let Err(e) = c.out.write(&mut c.s, fences)
        {
            return format!("writing to the relay: {e}");
        }
        // Closed: the replies already made went out above if the socket
        // took them.
        if sh.stop.load(Ordering::SeqCst) {
            return "closed: no window lets agents drive it".into();
        }
        #[cfg(any(test, feature = "test-support"))]
        if sh.sever.swap(false, Ordering::SeqCst) {
            return "severed".into();
        }
        let mut p = [pollfd(&c.s, if c.out.is_empty() { libc::POLLIN } else { libc::POLLIN | libc::POLLOUT }), pollfd(wake, libc::POLLIN)];
        wait(sh, &mut p, timeout);
        if p[1].revents != 0 {
            drain(wake);
        }
        // Anything on the socket: read what there is (none is WouldBlock).
        if p[0].revents != 0 {
            let mut buf = [0u8; 16_384];
            match c.s.read(&mut buf) {
                Ok(0) => return "the relay closed the connection".into(),
                Ok(n) => c.got.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(e) => return format!("reading from the relay: {e}"),
            }
        }
    }
}

/// The UI's replies, queued in the order they came; a read's with its
/// seal, checked when its write begins ([`Out::write`]). A result made
/// here is made now, outside the lock, and its place in the allowance
/// given back once its line is in the output. Another connection's, and
/// any left when this one ends, go unmade.
fn queue_replies(sh: &Shared, c: &mut Live) -> bool {
    let replies: Vec<(Reply, Option<Made>)> = sh.out.lock().expect("lane").drain(..).collect();
    let conn = c.conn;
    for (mut r, made) in replies.into_iter().filter(|(r, _)| r.conn == conn) {
        let _place = made.map(|Made { make, place }| {
            if let Ok(answer) = r.outcome.as_mut() {
                answer["result"] = make();
            }
            place
        });
        let line = match &r.outcome {
            Ok(v) => frame::reply(r.id, Ok(v)),
            Err(f) => frame::reply(r.id, Err::<&Value, _>(f)),
        };
        let queued = c.reply(r.id, line, r.seal);
        sh.taken.fetch_add(1, Ordering::SeqCst);
        sh.peak.fetch_max(c.out.len(), Ordering::SeqCst);
        if !queued {
            return false;
        }
    }
    true
}

fn limited(c: &mut Live, id: u64, ms: u64, what: &str) -> bool {
    let mut f = Failure::new(Fault::plain(Code::RateLimited), format!("{what}; retry after {ms} ms"));
    f.extra.insert("retry_ms".into(), Value::from(ms));
    c.fail(id, &f)
}

/// One frame from the relay. `Err`: the connection ends, and why.
fn handle(line: &[u8], cfg: &Config, tx: &Tx, c: &mut Live, b: &mut Buckets) -> Result<(), String> {
    let full = || "the relay isn't reading".to_string();
    let gone = || "the desk's UI is gone".to_string();
    match Frame::parse(line) {
        Err(r) => {
            if !c.reply(r.id.unwrap_or(0), frame::refusal(&r), None) {
                return Err(full());
            }
        }
        Ok(Frame::Request { id, method: Method::DeskCall, params }) => {
            let call: DeskCall = match frame::params(&params) {
                Ok(call) => call,
                Err(e) => {
                    return if c.fail(id, &Failure::new(Fault::plain(Code::BadParams), e.to_string())) { Ok(()) } else { Err(full()) };
                }
            };
            let now = b.ms();
            if let Err(ms) = b.arrival.take(now) {
                return if limited(c, id, ms, "at most 40 calls a second reach a desk") { Ok(()) } else { Err(full()) };
            }
            let read = match call.cmd.as_str() {
                "state" => Some((0, "state: at most 10 a second")),
                "commands" => Some((1, "commands: at most 2 a second")),
                "log" => Some((2, "log: at most 2 a second")),
                _ => None,
            };
            if let Some((i, what)) = read
                && let Err(ms) = b.reads[i].take(now)
            {
                return if limited(c, id, ms, what) { Ok(()) } else { Err(full()) };
            }
            match tx.try_send(ToDesk::Call { conn: c.conn, id, call: Box::new(call), relay_boot: c.relay_boot, at: Instant::now() }) {
                Ok(()) => (cfg.notify)(),
                Err(TrySendError::Full(_)) => {
                    let f = Failure::new(Fault::plain(Code::Overloaded), "the desk has too many calls queued; resend the same id");
                    if !c.fail(id, &f) {
                        return Err(full());
                    }
                }
                Err(TrySendError::Disconnected(_)) => return Err(gone()),
            }
        }
        Ok(Frame::Request { id, method: Method::DeskSeen, params }) => match frame::params::<DeskSeen>(&params) {
            // Not queued: unanswered, which the relay counts as not here.
            Ok(seen) => match tx.try_send(ToDesk::Seen { conn: c.conn, id, seen }) {
                Ok(()) => (cfg.notify)(),
                Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => return Err(gone()),
            },
            Err(e) => {
                if !c.fail(id, &Failure::new(Fault::plain(Code::BadParams), e.to_string())) {
                    return Err(full());
                }
            }
        },
        Ok(Frame::Notification { method: Method::DeskCancel, params }) => {
            if let Ok(cancel) = frame::params::<DeskCancel>(&params) {
                match tx.try_send(ToDesk::Cancel { conn: c.conn, cancel }) {
                    Ok(()) => (cfg.notify)(),
                    // Lost, a withdrawn waiter could still run: the
                    // connection ends instead, and the UI, told, cancels
                    // every call still waiting (Shady #240 B2).
                    Err(TrySendError::Full(_)) => return Err("more cancels than the desk's queue has room for".into()),
                    Err(TrySendError::Disconnected(_)) => return Err(gone()),
                }
            }
        }
        Ok(Frame::Request { id, method, .. }) => {
            let f = Failure::new(Fault::plain(Code::UnknownMethod), format!("a desk isn't sent {method}"));
            if !c.fail(id, &f) {
                return Err(full());
            }
        }
        Ok(Frame::Notification { .. } | Frame::Reply { .. }) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests;
