//! The control thread against a relay of the test's own (family 1, the
//! desk's side): the handshake's order and deadline; a relay of another
//! daemon, `duplicate` and redials on their backoff; calls to the UI and
//! replies in any order; the fences at the write; the buckets; a full
//! queue, and the cancels it still takes; a relay restart; summaries'
//! pace; close; and a server of another user.

use std::io::{BufRead as _, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, TrySendError};
use std::time::{Duration, Instant};

use cards_spec::control::frame::{DaemonLife, DeskCancel, DeskHello, DeskSeen, Failure, Summary, WindowSummary};
use cards_spec::control::{
    CLI_CONNS_MAX, Code, DeskId, Fault, GrantId, HELLO_MS, IN_FLIGHT_MAX, PENDING_DESK_MAX, RelayBoot, Why, WindowId,
};
use serde_json::{Value, json};

use super::*;
use crate::control::desk::{Reply, ToDesk};
use crate::control::fence::{Fences, Seal};
use crate::control::queue::{self, CANCEL_ROOM, Rx};
use crate::control::table::Is;
use crate::control::tests as ui;

fn dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let p = std::env::temp_dir().join(format!("sdc-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn life() -> DaemonLife {
    DaemonLife { boot_id: "b-1".into(), generation: 2, pid: 41 }
}

fn me() -> DeskHello {
    DeskHello { instance: DeskId::mint([7; 16]), host: "bella".into(), version: "0.9".into(), daemon: life() }
}

fn summary(any: bool) -> Summary {
    let w1 = WindowId::new(1).unwrap();
    Summary { windows: vec![WindowSummary { id: w1, any, grant: any.then(|| GrantId::mint([1; 8])), showing: vec![] }] }
}

/// The relay's end of one connection, a line at a time.
struct Peer {
    r: BufReader<UnixStream>,
    w: UnixStream,
}

impl Peer {
    fn read(&mut self) -> Value {
        let mut s = String::new();
        let n = self.r.read_line(&mut s).unwrap();
        assert!(n > 0, "the desk closed");
        serde_json::from_str(&s).unwrap()
    }

    fn line(&mut self, v: &Value) {
        let mut s = v.to_string();
        s.push('\n');
        self.w.write_all(s.as_bytes()).unwrap();
    }

    /// The desk closed its end (and sent nothing more).
    fn closed(&mut self) -> bool {
        let mut s = String::new();
        matches!(self.r.read_line(&mut s), Ok(0))
    }

    /// The relay's side of the handshake: `hello` answered with this
    /// relay's boot and `daemon`, `desk.hello` with `{}`; the first
    /// summary's params.
    fn through(&mut self, boot: u8, daemon: &DaemonLife) -> Value {
        assert_eq!(self.read(), json!({ "id": 0, "method": "hello", "params": { "role": "desk", "protocol": 1 } }));
        self.line(&json!({ "id": 0, "result": welcome(boot, daemon) }));
        let h = self.read();
        assert_eq!(h, json!({ "id": 1, "method": "desk.hello", "params": me() }));
        self.line(&json!({ "id": 1, "result": {} }));
        let s = self.read();
        assert_eq!(s["method"], json!("desk.summary"));
        assert!(s.get("id").is_none(), "a notification");
        s["params"].clone()
    }
}

fn welcome(boot: u8, d: &DaemonLife) -> Value {
    json!({ "relay_boot": RelayBoot::mint([boot; 16]), "features": [], "daemon": { "pid": d.pid, "generation": d.generation, "boot_id": d.boot_id, "profile": null } })
}

/// The next connection, within `within`. Its reads wait 5 s at most:
/// none waits at all on a connection the desk closed before it was
/// accepted (a server refused), which macOS gives no read timeout (XNU's
/// `sosetopt` refuses any option on a socket shut both ways: EINVAL).
fn accept(l: &UnixListener, within: Duration) -> Option<Peer> {
    l.set_nonblocking(true).unwrap();
    let end = Instant::now() + within;
    while Instant::now() < end {
        match l.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false).unwrap();
                match s.set_read_timeout(Some(Duration::from_secs(5))) {
                    Err(e) if cfg!(target_os = "macos") && e.kind() == io::ErrorKind::InvalidInput => {}
                    r => r.unwrap(),
                }
                return Some(Peer { r: BufReader::new(s.try_clone().unwrap()), w: s });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

struct T {
    lane: Lane,
    rx: Rx,
    fences: Arc<Fences>,
    l: UnixListener,
    path: PathBuf,
    woke: Arc<AtomicUsize>,
    /// A wake held at its call (its count, from 1) until let go.
    hold: Arc<Hold>,
    /// One for each wake, once it's made.
    wakes: Receiver<()>,
}

/// The UI's wake with this number (from 1), held in the lane's thread,
/// after its message was sent, until let go ([`Hold::at`]'s guard goes).
#[derive(Default)]
struct Hold {
    at: std::sync::Mutex<Option<usize>>,
    go: std::sync::Condvar,
}

impl Hold {
    fn pass(&self, n: usize) {
        let mut at = self.at.lock().unwrap();
        while *at == Some(n) {
            at = self.go.wait(at).unwrap();
        }
    }

    /// Holds wake `n` until the guard goes, a test's panic included, so the
    /// lane's thread is never left parked.
    fn at(&self, n: usize) -> Held<'_> {
        self.set(Some(n));
        Held(self)
    }

    fn set(&self, at: Option<usize>) {
        // A test's panic while holding the lock mustn't keep the thread
        // parked: the value is still ours to set.
        *self.at.lock().unwrap_or_else(|e| e.into_inner()) = at;
        self.go.notify_all();
    }
}

/// A wake held ([`Hold::at`]); let go when this goes.
struct Held<'a>(&'a Hold);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

fn start_with(uid: u32, calls: usize) -> T {
    start_tuned(uid, (calls, CANCEL_ROOM), Duration::from_millis(HELLO_MS))
}

/// A lane whose queue has `calls` places for calls and `cancels` more.
fn start_queue(calls: usize, cancels: usize) -> T {
    start_tuned(crate::peer::uid(), (calls, cancels), Duration::from_millis(HELLO_MS))
}

fn start_tuned(uid: u32, (calls, cancels): (usize, usize), handshake: Duration) -> T {
    let path = dir().join("c.sock");
    let l = UnixListener::bind(&path).unwrap();
    let woke = Arc::new(AtomicUsize::new(0));
    let w2 = woke.clone();
    let hold = Arc::new(Hold::default());
    let h2 = hold.clone();
    let (wake_tx, wakes) = std::sync::mpsc::channel();
    let mut cfg = Config::new(
        path.clone(),
        uid,
        me(),
        Arc::new(move || {
            h2.pass(w2.load(Ordering::SeqCst) + 1);
            w2.fetch_add(1, Ordering::SeqCst);
            let _ = wake_tx.send(());
        }),
    );
    cfg.redial = (Duration::from_millis(100), Duration::from_millis(400));
    cfg.handshake = handshake;
    let fences = Arc::new(Fences::new());
    let (tx, rx) = queue::with(calls, cancels);
    let lane = Lane::start(cfg, fences.clone(), summary(true), tx).unwrap();
    T { lane, rx, fences, l, path, woke, hold, wakes }
}

fn start() -> T {
    start_with(crate::peer::uid(), TO_DESK_MAX)
}

impl T {
    fn connected(&self) -> Peer {
        let mut p = accept(&self.l, Duration::from_secs(3)).expect("the desk dialled");
        assert_eq!(p.through(1, &life()), serde_json::to_value(summary(true)).unwrap());
        p
    }

    fn next(&self) -> ToDesk {
        self.rx.recv_timeout(Duration::from_secs(5)).expect("a message for the UI")
    }

    fn status_is(&self, f: impl Fn(&Status) -> bool) -> Status {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            let s = self.lane.status();
            if f(&s) || Instant::now() > end {
                return s;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn call(id: u64, cmd: &str) -> Value {
    json!({ "id": id, "method": "desk.call", "params": {
        "request_id": "r1-9c41d2e0-5000-0123456789abcdef0123456789abcdef", "cmd": cmd, "args": {},
        "wait_ms": 0, "deadline_ms": 5000, "window": "w1", "grant": GrantId::mint([1; 8]), "peer_pid": 77,
    } })
}

#[test]
fn the_handshake_is_hello_desk_hello_and_the_summary_at_once() {
    let t = start();
    let start = Instant::now();
    let _p = t.connected();
    assert!(start.elapsed() < Duration::from_secs(2), "inside the relay's one 2 s deadline");
    assert_eq!(t.status_is(|s| matches!(s, Status::Ready(_))), Status::Ready(RelayBoot::mint([1; 16])));
}

#[test]
fn a_relay_of_another_daemon_is_left_before_desk_hello() {
    let t = start();
    let mut p = accept(&t.l, Duration::from_secs(3)).unwrap();
    assert_eq!(p.read()["method"], json!("hello"));
    let other = DaemonLife { pid: 99, ..life() };
    p.line(&json!({ "id": 0, "result": welcome(1, &other) }));
    assert!(p.closed(), "no desk.hello, no summary");
    let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w.contains("wrong daemon")));
    assert!(matches!(&s, Status::Dialing(w) if w.contains("wrong daemon")), "{s:?}");
    // It tries again on its backoff, and holds this one to its daemon too.
    let _p = t.connected();
}

#[test]
fn refusals_redial_on_a_doubling_backoff() {
    let t = start();
    let mut gaps = Vec::new();
    let mut last = Instant::now();
    for n in 0..3 {
        let mut p = accept(&t.l, Duration::from_secs(3)).unwrap();
        if n > 0 {
            gaps.push(last.elapsed());
        }
        assert_eq!(p.read()["method"], json!("hello"));
        p.line(&json!({ "id": 0, "result": welcome(1, &life()) }));
        assert_eq!(p.read()["method"], json!("desk.hello"));
        p.line(&json!({ "id": 1, "error": { "code": "duplicate", "message": "desktop-07… is connected" } }));
        assert!(p.closed());
        last = Instant::now();
    }
    assert!(gaps[0] >= Duration::from_millis(100) && gaps[1] >= Duration::from_millis(200), "100 ms, then 200: {gaps:?}");
    let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w.contains("duplicate")));
    assert!(matches!(&s, Status::Dialing(w) if w.contains("duplicate")), "{s:?}");
    // Through at last: the backoff starts again from its first wait.
    let p = t.connected();
    drop(p);
    let start = Instant::now();
    let _p = t.connected();
    assert!(start.elapsed() < Duration::from_millis(300), "reset to 100 ms: {:?}", start.elapsed());
}

/// Each call, `desk.seen` and `desk.cancel` reaches the UI and wakes it;
/// replies come back in the order the UI makes them. The wakes are waited
/// for one by one: the thread makes each just after its message is sent
/// ([`the_ui_is_woken_once_its_message_is_there`]).
#[test]
fn calls_go_to_the_ui_and_replies_come_back_in_any_order() {
    let t = start();
    let mut p = t.connected();
    while t.wakes.try_recv().is_ok() {}
    p.line(&call(5, "state"));
    p.line(&call(6, "pane.split"));
    p.line(&json!({ "id": 7, "method": "desk.seen", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef" } }));
    p.line(&json!({ "method": "desk.cancel", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef", "call": 6 } }));
    let mut ids = Vec::new();
    for _ in 0..4 {
        match t.next() {
            ToDesk::Call { conn, id, call, relay_boot, .. } => {
                assert_eq!((conn, relay_boot, call.peer_pid), (1, RelayBoot::mint([1; 16]), Some(77)));
                ids.push(format!("call {id} {}", call.cmd.as_str()));
            }
            ToDesk::Seen { conn, id, seen } => ids.push(format!("seen {conn} {id} {}", seen.request_id)),
            ToDesk::Cancel { conn, cancel } => ids.push(format!("cancel {conn} {}", cancel.call)),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(ids, ["call 5 state", "call 6 pane.split", "seen 1 7 r1-9c41d2e0-5000-0123456789abcdef", "cancel 1 6"]);
    for n in 1..=4 {
        t.wakes.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("the UI was woken for each: wake {n} never came"));
    }
    t.lane.reply(Reply { conn: 1, id: 6, outcome: Err(Failure::new(Fault::with(Code::Busy, Why::NeedsYou), "later")), seal: None });
    t.lane.reply(Reply { conn: 1, id: 5, outcome: Ok(json!({ "ok": 5 })), seal: None });
    t.lane.reply(Reply { conn: 9, id: 8, outcome: Ok(json!({})), seal: None });
    assert_eq!(p.read(), json!({ "id": 6, "error": { "code": "busy", "why": "needs_you", "message": "later" } }));
    assert_eq!(p.read(), json!({ "id": 5, "result": { "ok": 5 } }));
    // Refused at the thread, and nothing reaches the UI.
    p.line(&json!({ "id": 10, "method": "desk.call", "params": { "cmd": "state" } }));
    assert_eq!(p.read()["error"]["code"], json!("bad_params"), "the reply for another connection was never written");
    p.line(&json!({ "id": 11, "method": "info" }));
    assert_eq!(p.read(), json!({ "id": 11, "error": { "code": "unknown_method", "message": "a desk isn't sent info" } }));
    p.line(&json!({ "id": 12, "method": "desk.seen", "params": { "request_id": 3 } }));
    assert_eq!(p.read()["error"]["code"], json!("bad_params"));
    p.raw(b"nope\n");
    assert_eq!(p.read()["error"]["code"], json!("bad_request"));
    assert!(t.rx.try_recv().is_err());
}

/// D2's 8a, round 4 (§5.3): a reply whose result is made here
/// ([`Lane::reply_later`]: `state`'s, fitted to its room and made JSON) is
/// made on the thread as it is taken, never on the UI's, and written
/// whole, its result in its key's place. One for another connection is
/// dropped unmade; a refusal has no result to make.
#[test]
fn a_result_made_here_is_made_on_the_thread_and_written_whole() {
    let t = start();
    let mut p = t.connected();
    let ui = std::thread::current().id();
    let (made_tx, made) = std::sync::mpsc::channel();
    let later = |n: u64, made_tx: std::sync::mpsc::Sender<(u64, std::thread::ThreadId)>| -> Later {
        Box::new(move || {
            let _ = made_tx.send((n, std::thread::current().id()));
            json!({ "panes": [{ "id": "p1", "n": n }] })
        })
    };
    let answer = json!({ "request_id": "r1", "rev": 7, "result": null, "subject": "any" });
    t.lane.reply_later(Reply { conn: 9, id: 4, outcome: Ok(answer.clone()), seal: None }, 64, later(4, made_tx.clone()));
    let busy = Failure::new(Fault::with(Code::Busy, Why::NeedsYou), "later");
    t.lane.reply_later(Reply { conn: 1, id: 5, outcome: Err(busy), seal: None }, 64, later(5, made_tx.clone()));
    t.lane.reply_later(Reply { conn: 1, id: 6, outcome: Ok(answer), seal: None }, 64, later(6, made_tx));
    assert_eq!(p.read(), json!({ "id": 5, "error": { "code": "busy", "why": "needs_you", "message": "later" } }));
    let whole = json!({ "request_id": "r1", "rev": 7, "result": { "panes": [{ "id": "p1", "n": 6 }] }, "subject": "any" });
    assert_eq!(p.read(), json!({ "id": 6, "result": whole }));
    let (n, on) = made.recv_timeout(Duration::from_secs(5)).expect("made");
    assert_eq!(n, 6, "only this connection's answer made");
    assert_ne!(on, ui, "made on the lane's thread");
    assert!(made.recv_timeout(Duration::from_millis(200)).is_err(), "the other connection's, and the refusal's, never made");
}

/// A result made here, held as it is made, until let go: it says it has
/// begun, then waits.
struct Making {
    begun: Receiver<()>,
    go: std::sync::mpsc::Sender<()>,
}

impl Making {
    /// A [`Later`] that says it has begun, waits to be let go, then makes
    /// `v`; `token` held until then, as a snapshot is.
    fn new(v: Value, token: Arc<()>) -> (Making, Later) {
        let (begun_tx, begun) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel::<()>();
        let later: Later = Box::new(move || {
            let _ = begun_tx.send(());
            let _ = go_rx.recv_timeout(Duration::from_secs(10));
            drop(token);
            v
        });
        (Making { begun, go }, later)
    }

    /// The thread is making it now.
    fn begun(&self) {
        self.begun.recv_timeout(Duration::from_secs(5)).expect("being made on the thread");
    }

    fn go(&self) {
        let _ = self.go.send(());
    }
}

fn answer(conn: u64, id: u64, seal: Option<Seal>) -> Reply {
    Reply { conn, id, outcome: Ok(json!({ "request_id": "r1", "result": null })), seal }
}

/// Shady #254 R3-4: a result made here holds the UI's replies queued after
/// it until it is made, and says what was captured when it was queued,
/// whatever the UI does meanwhile: the answers go in the order the UI gave
/// them.
#[test]
fn a_result_being_made_holds_the_replies_after_it_and_says_what_was_captured() {
    let t = start();
    let mut p = t.connected();
    let ui = Arc::new(std::sync::Mutex::new(1u64));
    // Captured now, in the UI's turn: the snapshot is the result's own.
    let rev = *ui.lock().unwrap();
    let (m, later) = Making::new(json!({ "rev": rev }), Arc::new(()));
    assert!(t.lane.reply_later(answer(1, 1, None), 64, later));
    m.begun();
    // The UI moves on, and a later verb's reply comes.
    *ui.lock().unwrap() = 2;
    t.lane.reply(Reply { conn: 1, id: 2, outcome: Ok(json!({ "done": true })), seal: None });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(readable(&p), 0, "nothing written while the earlier one is made");
    m.go();
    assert_eq!(p.read(), json!({ "id": 1, "result": { "request_id": "r1", "result": { "rev": 1 } } }), "as captured");
    assert_eq!(p.read(), json!({ "id": 2, "result": { "done": true } }), "then the later reply");
    until("the allowance given back", || t.lane.later() == (0, 0));
}

/// Shady #254 R3-1: the results made here pending at once (queued, taken,
/// or being made) are bounded: [`LATER_MAX`] of them, [`LATER_BYTES`] of
/// weight. Past either, the reply is `overloaded` for its id at once, in
/// its place in the order, its result never made and its snapshot dropped
/// then. Each place is given back once its line is in the output.
#[test]
fn results_made_here_are_bounded_and_past_the_bound_overloaded() {
    let t = start();
    let mut p = t.connected();
    let token = Arc::new(());
    let quick = |n: u64, token: &Arc<()>| -> Later {
        let token = token.clone();
        Box::new(move || {
            drop(token);
            json!({ "n": n })
        })
    };
    // The first held as it is made: the rest wait behind it.
    let (m, later) = Making::new(json!({ "n": 1 }), token.clone());
    assert!(t.lane.reply_later(answer(1, 1, None), 10, later));
    m.begun();
    for id in 2..=LATER_MAX as u64 {
        assert!(t.lane.reply_later(answer(1, id, None), 10, quick(id, &token)), "{id}: within the allowance");
    }
    assert_eq!(t.lane.later(), (LATER_MAX, LATER_MAX * 10));
    let held = Arc::strong_count(&token);
    assert!(!t.lane.reply_later(answer(1, 100, None), 10, quick(100, &token)), "past the count");
    assert_eq!(Arc::strong_count(&token), held, "its snapshot dropped at once, unmade");
    assert_eq!(t.lane.later(), (LATER_MAX, LATER_MAX * 10), "and not counted");
    m.go();
    for id in 1..=LATER_MAX as u64 {
        assert_eq!(p.read(), json!({ "id": id, "result": { "request_id": "r1", "result": { "n": id } } }));
    }
    let r = p.read();
    assert_eq!((&r["id"], &r["error"]["code"]), (&json!(100), &json!("overloaded")), "{r}");
    assert_eq!(r["error"]["message"], json!("the desk is still making its earlier state answers; resend the same id"));
    until("every place given back", || t.lane.later() == (0, 0));
    assert_eq!(Arc::strong_count(&token), 1, "every snapshot gone");

    // By weight: to the allowance exactly, 4 MiB (§5.3), and no further.
    const MIB4: usize = 4 * 1024 * 1024;
    let (m, later) = Making::new(json!({ "n": 201 }), token.clone());
    assert!(t.lane.reply_later(answer(1, 201, None), MIB4 - 5, later));
    m.begun();
    assert!(!t.lane.reply_later(answer(1, 202, None), 6, quick(202, &token)), "past the weight");
    assert!(t.lane.reply_later(answer(1, 203, None), 5, quick(203, &token)), "to the weight exactly");
    assert_eq!(t.lane.later(), (2, MIB4));
    m.go();
    assert_eq!(p.read()["id"], json!(201));
    assert_eq!(p.read()["error"]["code"], json!("overloaded"));
    assert_eq!(p.read(), json!({ "id": 203, "result": { "request_id": "r1", "result": { "n": 203 } } }));
    until("every place given back", || t.lane.later() == (0, 0));
    assert_eq!(Arc::strong_count(&token), 1, "every snapshot gone");
}

/// Shady #254 R4: a read past the allowance is answered `overloaded`, an
/// error that carries nothing of the window: it has no seal, so it is
/// written as it is, whatever the fences say by its write. The read it
/// stood for had one: a grant ended meanwhile doesn't turn its answer into
/// `not_allowed`, and the caller is told to resend, which the grant's end
/// then refuses where reads are admitted.
#[test]
fn an_overloaded_reads_answer_has_no_seal_and_is_written_as_it_is() {
    let t = start();
    let mut p = t.connected();
    let w1 = WindowId::new(1).unwrap();
    t.fences.set(w1, Some(5));
    let seal = Seal { window: w1, grant: 5, epoch: t.fences.epoch() };
    // The allowance's weight taken by one held as it is made.
    let (m, later) = Making::new(json!({ "n": 1 }), Arc::new(()));
    assert!(t.lane.reply_later(answer(1, 1, None), LATER_BYTES, later));
    m.begun();
    let token = Arc::new(());
    let held = token.clone();
    let never: Later = Box::new(move || {
        drop(held);
        json!({ "panes": "SENTINEL" })
    });
    assert!(!t.lane.reply_later(answer(1, 2, Some(seal)), 1, never), "past the weight");
    assert_eq!(Arc::strong_count(&token), 1, "its snapshot dropped at once");
    // Its answer waits behind the one being made; the grant ends first.
    assert_eq!(revoke(&t.fences, w1, false), Why::GrantEnded);
    m.go();
    assert_eq!(p.read(), json!({ "id": 1, "result": { "request_id": "r1", "result": { "n": 1 } } }), "unsealed: written");
    let r = p.read();
    assert_eq!((&r["id"], &r["error"]["code"], r["error"].get("why")), (&json!(2), &json!("overloaded"), None), "{r}");
    assert!(!r.to_string().contains("SENTINEL"), "never made: {r}");
    until("every place given back", || t.lane.later() == (0, 0));
}

/// Shady #254 R3-4: STOP or Off while a read's result is being made: made,
/// it is refused at the write that would begin it, its payload never
/// written.
#[test]
fn a_read_being_made_when_stop_or_off_comes_is_refused_at_its_write() {
    let t = start();
    let mut p = t.connected();
    let w1 = WindowId::new(1).unwrap();
    for (id, stop) in [(1, false), (2, true)] {
        t.fences.set(w1, Some(5));
        let seal = Seal { window: w1, grant: 5, epoch: t.fences.epoch() };
        let (m, later) = Making::new(json!({ "panes": "SENTINEL-made" }), Arc::new(()));
        assert!(t.lane.reply_later(answer(1, id, Some(seal)), 64, later));
        m.begun();
        revoke(&t.fences, w1, stop);
        m.go();
        let r = p.read();
        let why = if stop { "stopped" } else { "grant_ended" };
        assert_eq!((&r["id"], &r["error"]["code"], &r["error"]["why"]), (&json!(id), &json!("not_allowed"), &json!(why)), "{r}");
        assert!(!r.to_string().contains("SENTINEL"), "the payload never written: {r}");
        until("the allowance given back", || t.lane.later() == (0, 0));
    }
}

/// Shady #254 R3-4: the connection ends while a result is made (the socket
/// closed under it, not yet seen): made, it is dropped with that
/// connection, never written to the next, and its place given back.
#[test]
fn a_result_being_made_when_its_connection_ends_goes_with_it() {
    let t = start();
    let p = t.connected();
    let token = Arc::new(());
    let (m, later) = Making::new(json!({ "panes": "SENTINEL-old" }), token.clone());
    assert!(t.lane.reply_later(answer(1, 1, None), 64, later));
    m.begun();
    drop(p);
    m.go();
    assert_eq!(t.next(), ToDesk::Closed { conn: 1 });
    let mut p = accept(&t.l, Duration::from_secs(3)).expect("dialled again");
    p.through(1, &life());
    until("its place given back", || t.lane.later() == (0, 0));
    assert_eq!(Arc::strong_count(&token), 1, "its snapshot gone");
    t.lane.reply(Reply { conn: 2, id: 9, outcome: Ok(json!({ "done": true })), seal: None });
    assert_eq!(p.read(), json!({ "id": 9, "result": { "done": true } }), "nothing of the old connection's first");
}

/// Shady #254 R3-2: the desk's owner goes (its window closes) while a read
/// made under its grant is being made: the desk's teardown ends the grant
/// in the fences, then the lane is let go, as `Ctl`'s does. Made, the read
/// is refused `grant_ended` at its write, its payload never written; then
/// the lane ends.
#[test]
fn the_desks_teardown_refuses_a_read_being_made_and_the_lane_ends() {
    let t = start();
    let T { lane, fences, l, .. } = t;
    let mut p = accept(&l, Duration::from_secs(3)).expect("the desk dialled");
    p.through(1, &life());
    let mut desk = crate::control::desk::Desk::new(DeskId::mint([7; 16]), life(), fences.clone(), Instant::now());
    let w1 = WindowId::new(1).unwrap();
    desk.enable(w1, [3; 8]).expect("Any");
    let seal = Seal { window: w1, grant: u64::from_le_bytes([3; 8]), epoch: fences.epoch() };
    let token = Arc::new(());
    let (m, later) = Making::new(json!({ "panes": "SENTINEL-closed" }), token.clone());
    assert!(lane.reply_later(answer(1, 1, Some(seal)), 64, later));
    m.begun();
    desk.teardown();
    drop(lane);
    m.go();
    let r = p.read();
    assert_eq!((&r["id"], &r["error"]["code"], &r["error"]["why"]), (&json!(1), &json!("not_allowed"), &json!("grant_ended")), "{r}");
    assert!(!r.to_string().contains("SENTINEL"), "the payload never written: {r}");
    assert!(p.closed(), "then the lane ended");
    assert_eq!(fences.grant(w1), None);
    let by = Instant::now() + Duration::from_secs(3);
    while Arc::strong_count(&token) > 1 {
        assert!(Instant::now() < by, "the snapshot never went");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The UI is woken once its message is there, never before (a wake taken
/// first would find nothing, and be lost). The interleaving behind
/// [`calls_go_to_the_ui_and_replies_come_back_in_any_order`]'s flake (CI
/// 50483916809), forced: the fourth message has reached the UI while its
/// wake is held in the lane's thread; let go, it comes.
#[test]
fn the_ui_is_woken_once_its_message_is_there() {
    let t = start();
    let mut p = t.connected();
    let base = t.woke.load(Ordering::SeqCst);
    let held = t.hold.at(base + 4);
    p.line(&call(5, "state"));
    p.line(&call(6, "pane.split"));
    p.line(&json!({ "id": 7, "method": "desk.seen", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef" } }));
    p.line(&json!({ "method": "desk.cancel", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef", "call": 6 } }));
    for _ in 0..4 {
        t.next();
    }
    assert_eq!(t.woke.load(Ordering::SeqCst), base + 3, "the fourth message is there, its wake not yet made");
    drop(held);
    let by = Instant::now() + Duration::from_secs(5);
    while t.woke.load(Ordering::SeqCst) < base + 4 {
        t.wakes.recv_timeout(by.saturating_duration_since(Instant::now())).expect("the fourth wake, once let go");
    }
    assert_eq!(t.woke.load(Ordering::SeqCst), base + 4);
}

/// A test that panics while a wake is held lets it go as it unwinds: the
/// lane's thread isn't left parked.
#[test]
fn a_held_wake_is_let_go_by_a_panic() {
    let t = start();
    let mut p = t.connected();
    while t.wakes.try_recv().is_ok() {}
    let base = t.woke.load(Ordering::SeqCst);
    let hold = t.hold.clone();
    let r = std::panic::catch_unwind(move || {
        let _held = hold.at(base + 1);
        panic!("a test's assertion");
    });
    assert!(r.is_err());
    p.line(&call(5, "state"));
    t.next();
    t.wakes.recv_timeout(Duration::from_secs(5)).expect("the wake, not parked");
}

impl Peer {
    fn raw(&mut self, b: &[u8]) {
        self.w.write_all(b).unwrap();
    }
}

#[test]
fn a_read_is_checked_at_the_fence_as_it_is_written() {
    let t = start();
    let mut p = t.connected();
    let w1 = WindowId::new(1).unwrap();
    t.fences.set(w1, Some(5));
    let sealed = |id| Reply {
        conn: 1,
        id,
        outcome: Ok(json!({ "result": "SENTINEL-layout" })),
        seal: Some(Seal { window: w1, grant: 5, epoch: 0 }),
    };
    t.lane.reply(sealed(1));
    assert_eq!(p.read(), json!({ "id": 1, "result": { "result": "SENTINEL-layout" } }), "the seal holds: written");
    t.fences.set(w1, Some(6));
    t.lane.reply(sealed(2));
    let r = p.read();
    assert_eq!((r["error"]["code"].clone(), r["error"]["why"].clone()), (json!("not_allowed"), json!("grant_ended")));
    assert_eq!(r["error"]["message"], json!("agents may no longer drive this window: nothing was read out"));
    t.fences.stop();
    t.lane.reply(sealed(3));
    let r = p.read();
    assert_eq!((r["error"]["code"].clone(), r["error"]["why"].clone()), (json!("not_allowed"), json!("stopped")));
    assert_eq!(r["error"]["message"], json!("STOP was pressed before this read was written: nothing was read out"));
    assert!(!r.to_string().contains("SENTINEL"), "the payload is dropped");
    // Not a read: no seal, written as it is.
    t.lane.reply(Reply { conn: 1, id: 4, outcome: Ok(json!({ "done": true })), seal: None });
    assert_eq!(p.read(), json!({ "id": 4, "result": { "done": true } }));
}

#[test]
fn arrivals_are_bucketed_before_the_ui_sees_them() {
    let t = start();
    let mut p = t.connected();
    for id in 0..ARRIVAL_PER_S as u64 + 1 {
        p.line(&call(id, "pane.split"));
    }
    let r = p.read();
    assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (json!(ARRIVAL_PER_S), json!("rate_limited")), "{r}");
    assert!(r["error"]["retry_ms"].as_u64().unwrap() <= 25, "{r}");
    for _ in 0..ARRIVAL_PER_S {
        assert!(matches!(t.next(), ToDesk::Call { .. }));
    }
    assert!(t.rx.try_recv().is_err(), "the 41st never reached the UI");
    // 40 a second: one more in 25 ms, on the desk's clock.
    std::thread::sleep(Duration::from_millis(60));
    p.line(&call(99, "pane.split"));
    assert!(matches!(t.next(), ToDesk::Call { id: 99, .. }), "refilled");
}

#[test]
fn each_read_has_its_own_bucket() {
    let t = start();
    let mut p = t.connected();
    for id in 0..=STATE_PER_S as u64 {
        p.line(&call(id, "state"));
    }
    let r = p.read();
    assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (json!(STATE_PER_S), json!("rate_limited")));
    for (i, cmd) in ["commands", "log"].iter().enumerate() {
        let base = 100 + 10 * i as u64;
        for id in base..base + 3 {
            p.line(&call(id, cmd));
        }
        let r = p.read();
        assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (json!(base + 2), json!("rate_limited")), "{cmd}: 2 a second");
    }
    for _ in 0..STATE_PER_S + 4 {
        assert!(matches!(t.next(), ToDesk::Call { .. }));
    }
    assert!(t.rx.try_recv().is_err());
}

#[test]
fn a_full_ui_queue_is_overloaded_at_the_thread() {
    let t = start_with(crate::peer::uid(), 2);
    let mut p = t.connected();
    for id in 0..3 {
        p.line(&call(id, "pane.split"));
    }
    let r = p.read();
    assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (json!(2), json!("overloaded")));
    // A question it can't queue goes unanswered: the relay counts that as
    // not here.
    p.line(&json!({ "id": 9, "method": "desk.seen", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef" } }));
    std::thread::sleep(Duration::from_millis(200));
    let _ = (t.next(), t.next());
    p.line(&call(4, "pane.split"));
    assert!(matches!(t.next(), ToDesk::Call { id: 4, .. }), "the seen took no room and got no answer");
}

/// A `desk.call` for the desk in [`ui::waiting_desk`]: id `n`, frame
/// `id`, with its `--wait`.
fn waiter(id: u64, n: u16, g: GrantId, wait_ms: u64) -> Value {
    json!({ "id": id, "method": "desk.call", "params": {
        "request_id": ui::rid(n), "cmd": "pane.split", "args": {}, "wait_ms": wait_ms, "deadline_ms": 60_000,
        "window": "w1", "grant": g, "peer_pid": 77,
    } })
}

/// The relay withdraws frame `call`'s waiter of id `n` (its CLI closed).
fn cancel(n: u16, call: u64) -> Value {
    json!({ "method": "desk.cancel", "params": { "request_id": ui::rid(n), "call": call } })
}

fn overloaded(p: &mut Peer, id: u64) {
    let r = p.read();
    assert_eq!((r["id"].clone(), r["error"]["code"].clone()), (json!(id), json!("overloaded")), "{r}");
}

/// §5.3: the queue the lane starts with, its calls' places full, takes a
/// cancel for every call the relay may have in flight, on every CLI
/// connection, each withdrawn once: none is lost. One more finds no room,
/// so the queue's memory is bounded. That bounds what is queued at once,
/// not what a relay sends: one that keeps every limit can get here under
/// overload (a deadline frees its place as it sends the cancel), and the
/// connection's end is then the fallback. All of it reaches the UI in the
/// order it came.
#[test]
fn a_full_queue_takes_a_cancel_for_every_call_in_flight_and_no_more() {
    let (tx, rx) = queue::to_desk();
    let seen = |id: usize| ToDesk::Seen { conn: 1, id: id as u64, seen: DeskSeen { request_id: ui::rid(1) } };
    let cancel = |call: usize| ToDesk::Cancel { conn: 1, cancel: DeskCancel { request_id: ui::rid(1), call: call as u64 } };
    for id in 0..TO_DESK_MAX {
        tx.try_send(seen(id)).expect("a call's place");
    }
    assert!(matches!(tx.try_send(seen(TO_DESK_MAX)), Err(TrySendError::Full(_))), "the calls' places are full");
    let in_flight = CLI_CONNS_MAX * IN_FLIGHT_MAX;
    for call in 0..in_flight {
        tx.try_send(cancel(call)).expect("room for every call in flight");
    }
    assert!(matches!(tx.try_send(cancel(in_flight)), Err(TrySendError::Full(_))), "one more: no room");
    for id in 0..TO_DESK_MAX {
        assert!(matches!(rx.try_recv(), Ok(ToDesk::Seen { id: i, .. }) if i == id as u64), "seen {id}");
    }
    for call in 0..in_flight {
        assert!(matches!(rx.try_recv(), Ok(ToDesk::Cancel { cancel: c, .. }) if c.call == call as u64), "cancel {call}");
    }
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
}

/// Shady #240 B2 (§3.6, §5.3): cancels the relay sends while the UI's
/// queue is full of calls still reach the desk, behind those calls, in
/// the order the frames came. One of two waiters withdrawn leaves the
/// other waiting, and its attempt still runs; an id's last waiter
/// withdrawn cancels it, and nothing of it runs later; a committed call's
/// reply waiter withdrawn is answered its receipt, still committed.
#[test]
fn cancels_reach_the_desk_through_a_full_queue() {
    let t = start_with(crate::peer::uid(), 3);
    let mut p = t.connected();
    let (mut d, _, g) = ui::waiting_desk();
    let mut v = ui::waits();
    (v.busy, v.attach) = (false, Some(41));
    // Id 1 commits, its reply held for its attach; id 2 (two waiters) and
    // id 3 wait out a gesture.
    p.line(&waiter(11, 1, g, 30_000));
    assert_eq!(d.turn(Instant::now(), t.next(), &mut v), None, "held for its attach");
    (v.busy, v.attach) = (true, None);
    for (id, n) in [(21, 2), (22, 2), (31, 3)] {
        p.line(&waiter(id, n, g, 30_000));
        assert_eq!(d.turn(Instant::now(), t.next(), &mut v), None, "frame {id} waits");
    }
    // The UI behind: three calls fill the queue. The CLIs of frames 11,
    // 21 and 31 close. A call after that is still overloaded: the cancels
    // took none of the calls' places (and the thread has handled them).
    for (id, n) in [(41, 4), (42, 5), (43, 6)] {
        p.line(&waiter(id, n, g, 0));
    }
    for (n, call) in [(1, 11), (2, 21), (3, 31)] {
        p.line(&cancel(n, call));
    }
    p.line(&waiter(44, 7, g, 0));
    overloaded(&mut p, 44);
    // The UI catches up: the calls, then the cancels.
    for id in [41, 42, 43] {
        let m = t.next();
        assert!(matches!(&m, ToDesk::Call { id: i, .. } if *i == id), "{m:?}");
        assert!(d.turn(Instant::now(), m, &mut v).is_some(), "busy at once: no wait");
    }
    let mut told = Vec::new();
    for _ in 0..3 {
        let m = t.next();
        assert!(matches!(m, ToDesk::Cancel { conn: 1, .. }), "{m:?}");
        told.push(d.turn(Instant::now(), m, &mut v).expect("its frame answered"));
    }
    assert!(t.rx.try_recv().is_err(), "nothing else");
    assert_eq!(told[0].id, 11);
    assert_eq!(told[0].outcome.as_ref().unwrap()["result"]["attach"], json!("pending"), "its receipt as it stands");
    assert!(matches!(d.table().get(&ui::rid(1)).unwrap().is, Is::Committed(_)), "still committed");
    assert_eq!((told[1].id, ui::err(&told[1])), (21, (Code::InProgress, None)), "another waiter of id 2 waits on");
    assert_eq!(d.table().get(&ui::rid(2)).map(|e| (e.is, e.waiters)), Some((Is::Waiting, 1)));
    assert_eq!((told[2].id, ui::err(&told[2])), (31, (Code::Cancelled, Some(Why::Disconnected))), "id 3's last waiter");
    assert_eq!(d.table().get(&ui::rid(3)).unwrap().is, Is::Cancelled(Why::Disconnected));
    // The gesture ends: id 2's attempt runs, once; id 3's never does.
    v.busy = false;
    d.poke();
    let ran = v.ran.len();
    assert_eq!(ui::said(&d.wake(Instant::now(), &mut v)), vec![(1, 22, "ok".into())]);
    assert_eq!(v.ran[ran..], [ui::rid(2)], "id 2 once, id 3 never");
    assert!(!d.waiting());
}

/// Past its room a cancel would be lost, so the connection ends instead
/// (fail-closed, overload's fallback; the relay may have kept every limit):
/// the UI is told, behind what's queued, and every call still waiting is
/// cancelled; nothing of it runs. The calls' places are
/// free again on the next connection.
#[test]
fn a_cancel_past_its_room_ends_the_connection_and_every_waiting_call() {
    let t = start_queue(2, 3);
    let mut p = t.connected();
    let (mut d, _, g) = ui::waiting_desk();
    let mut v = ui::waits();
    p.line(&waiter(11, 1, g, 30_000));
    assert_eq!(d.turn(Instant::now(), t.next(), &mut v), None, "id 1 waits");
    // Five cancels of frames the desk doesn't hold, in the cancels' room
    // and the calls' places: the queue is full, and a call has no place.
    for call in 100..105 {
        p.line(&cancel(9, call));
    }
    p.line(&waiter(12, 2, g, 0));
    overloaded(&mut p, 12);
    p.line(&cancel(9, 105));
    assert!(p.closed(), "no room for it: the desk ended the connection");
    for _ in 0..5 {
        let m = t.next();
        assert!(matches!(m, ToDesk::Cancel { .. }), "{m:?}");
        assert_eq!(d.turn(Instant::now(), m, &mut v), None, "no such waiter");
    }
    let m = t.next();
    assert_eq!(m, ToDesk::Closed { conn: 1 });
    assert_eq!(d.turn(Instant::now(), m, &mut v), None);
    assert_eq!(d.table().get(&ui::rid(1)).unwrap().is, Is::Cancelled(Why::Disconnected));
    assert!(!d.waiting());
    v.busy = false;
    d.poke();
    assert!(d.wake(Instant::now(), &mut v).is_empty());
    assert_eq!(v.ran, [ui::rid(1)], "its first attempt alone");
    // Dialled again: two calls have their places, a third doesn't.
    let mut p = t.connected();
    for id in [21, 22, 23] {
        p.line(&waiter(id, 3, g, 0));
    }
    overloaded(&mut p, 23);
    for id in [21, 22] {
        assert!(matches!(t.next(), ToDesk::Call { conn: 2, id: i, .. } if i == id));
    }
}

/// Closing with the queue full still ends the thread (§5.3): the UI drops
/// its end as it closes the lane (`Ctl::close`), so the connection's last
/// word, which waits for room, waits for no one.
#[test]
fn closing_with_a_full_queue_ends_the_thread() {
    let t = start_queue(2, 2);
    let mut p = t.connected();
    let g = GrantId::mint([1; 8]);
    for id in [11, 12] {
        p.line(&waiter(id, 1, g, 0));
    }
    for call in [11, 12] {
        p.line(&cancel(1, call));
    }
    p.line(&waiter(13, 1, g, 0));
    overloaded(&mut p, 13);
    let T { lane, rx, .. } = t;
    drop(rx);
    lane.close();
    assert!(p.closed(), "the connection closed");
    let by = Instant::now() + Duration::from_secs(3);
    while lane.status() != Status::Ended {
        assert!(Instant::now() < by, "{:?}", lane.status());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_relay_restart_is_redialled_and_the_ui_told() {
    let t = start();
    let p = t.connected();
    drop(p);
    assert_eq!(t.next(), ToDesk::Closed { conn: 1 });
    // The relay reloads: a new boot on the same path.
    std::fs::remove_file(&t.path).unwrap();
    let l = UnixListener::bind(&t.path).unwrap();
    let mut p = accept(&l, Duration::from_secs(3)).expect("redialled");
    p.through(2, &life());
    assert_eq!(t.status_is(|s| *s == Status::Ready(RelayBoot::mint([2; 16]))), Status::Ready(RelayBoot::mint([2; 16])));
    t.lane.reply(Reply { conn: 1, id: 5, outcome: Ok(json!({ "stale": true })), seal: None });
    p.line(&call(6, "state"));
    match t.next() {
        ToDesk::Call { conn, id, relay_boot, .. } => assert_eq!((conn, id, relay_boot), (2, 6, RelayBoot::mint([2; 16]))),
        other => panic!("{other:?}"),
    }
    t.lane.reply(Reply { conn: 2, id: 6, outcome: Ok(json!({ "fresh": true })), seal: None });
    assert_eq!(p.read(), json!({ "id": 6, "result": { "fresh": true } }), "the old connection's reply never reached this one");
}

/// Tests' sever: the connection ends as a reset would end it, the UI is
/// told, and the lane dials the same relay again (family 3's desk
/// disconnect).
#[test]
fn a_severed_connection_is_told_and_dialled_again() {
    let t = start();
    let mut p = t.connected();
    t.lane.sever();
    assert_eq!(t.next(), ToDesk::Closed { conn: 1 });
    assert!(p.closed(), "the relay's end closed");
    let mut p = accept(&t.l, Duration::from_secs(3)).expect("dialled again");
    p.through(1, &life());
    p.line(&call(4, "state"));
    match t.next() {
        ToDesk::Call { conn, id, .. } => assert_eq!((conn, id), (2, 4), "a connection of its own"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn summaries_go_on_change_at_most_four_a_second_newest_only() {
    let t = start();
    let mut p = t.connected();
    let start = Instant::now();
    for any in [false, true, false] {
        t.lane.summary(summary(any));
    }
    let s = p.read();
    assert_eq!(s, json!({ "method": "desk.summary", "params": summary(false) }), "the newest only");
    assert!(start.elapsed() >= Duration::from_millis(200), "250 ms after the first: {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_millis(600), "and no later: {:?}", start.elapsed());
    p.w.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
    let mut more = String::new();
    assert!(p.r.read_line(&mut more).is_err(), "nothing changed since: nothing sent ({more})");
}

#[test]
fn close_ends_the_lane_and_it_never_redials() {
    let t = start();
    let mut p = t.connected();
    t.lane.close();
    assert!(p.closed());
    assert_eq!(t.status_is(|s| *s == Status::Ended), Status::Ended);
    assert!(accept(&t.l, Duration::from_millis(400)).is_none(), "no redial");
    assert_eq!(t.next(), ToDesk::Closed { conn: 1 });
}

#[test]
fn dropping_the_handle_closes_the_lane() {
    let t = start();
    let mut p = t.connected();
    let T { lane, l, .. } = t;
    drop(lane);
    assert!(p.closed());
    assert!(accept(&l, Duration::from_millis(400)).is_none());
}

#[test]
fn a_server_of_another_user_is_refused_before_a_byte() {
    let t = start_with(crate::peer::uid().wrapping_add(1), TO_DESK_MAX);
    let mut p = accept(&t.l, Duration::from_secs(3)).unwrap();
    assert!(p.closed(), "not even hello");
    let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w.contains("not this user")));
    assert!(matches!(&s, Status::Dialing(w) if w.contains("not this user")), "{s:?}");
}

#[test]
fn a_missing_socket_is_dialled_again_on_the_backoff() {
    let path = dir().join("none.sock");
    let (tx, _rx) = queue::with(4, 4);
    let mut cfg = Config::new(path.clone(), crate::peer::uid(), me(), Arc::new(|| {}));
    cfg.redial = (Duration::from_millis(50), Duration::from_millis(100));
    let lane = Lane::start(cfg, Arc::new(Fences::new()), summary(true), tx).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(matches!(lane.status(), Status::Dialing(w) if w.contains("none.sock")), "{:?}", lane.status());
    // 50, 100, 100 ms: one wait each, never a spin.
    assert!(lane.waits() <= 8, "{} waits in 300 ms", lane.waits());
    let l = UnixListener::bind(&path).unwrap();
    let mut p = accept(&l, Duration::from_secs(2)).expect("there now: dialled");
    let _ = p.through(1, &life());
}

/// A change late in the pace waits only what is left of it.
#[test]
fn a_summary_waits_only_what_is_left_of_its_pace() {
    let t = start();
    let mut p = t.connected();
    std::thread::sleep(Duration::from_millis(200));
    let start = Instant::now();
    t.lane.summary(summary(false));
    assert_eq!(p.read()["method"], json!("desk.summary"));
    assert!(start.elapsed() < Duration::from_millis(250), "50 ms were left: {:?}", start.elapsed());
}

/// Idle, the thread waits on its socket and its wake-ups; it never spins,
/// with a reply written, a summary paced, or nothing to do.
#[test]
fn an_idle_lane_waits_and_never_spins() {
    let t = start();
    let mut p = t.connected();
    t.lane.reply(Reply { conn: 1, id: 5, outcome: Ok(json!({})), seal: None });
    assert_eq!(p.read()["id"], json!(5));
    let before = t.lane.waits();
    t.lane.summary(summary(false));
    let _ = p.read();
    assert!(t.lane.waits() - before <= 4, "{} waits for one paced summary", t.lane.waits() - before);
    let before = t.lane.waits();
    std::thread::sleep(Duration::from_millis(400));
    assert!(t.lane.waits() - before <= 1, "{} waits in 400 ms idle", t.lane.waits() - before);
}

/// The handshake reads a line to a frame (`FRAME_MAX` with its newline)
/// and not a byte past it: at a frame's length with no newline, the relay
/// is left at once, however the bytes arrive.
#[test]
fn a_hello_line_is_read_to_a_frame_and_no_further() {
    let hello = |first: usize, then: &[u8]| {
        let t = start();
        let mut p = accept(&t.l, Duration::from_secs(3)).unwrap();
        let _ = p.read();
        let at = Instant::now();
        p.raw(&vec![b' '; first]);
        std::thread::sleep(Duration::from_millis(150));
        p.raw(then);
        let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w != "dialing"));
        let Status::Dialing(why) = s else { panic!("{s:?}") };
        (why, at.elapsed())
    };
    let (why, _) = hello(FRAME_MAX - 1, b"\n");
    assert!(why.contains("isn't a frame"), "a frame's length: read to its end ({why})");
    for (first, then) in [(FRAME_MAX - 1, &b"  "[..]), (FRAME_MAX, &b""[..])] {
        let (why, took) = hello(first, then);
        assert!(why.contains("too long"), "{first}: {why}");
        assert!(took < Duration::from_millis(1_500), "{first}: at once, not at the deadline");
    }
}

#[test]
fn a_hello_answered_under_another_id_is_left() {
    let t = start();
    let mut p = accept(&t.l, Duration::from_secs(3)).unwrap();
    let _ = p.read();
    p.line(&json!({ "id": 5, "result": welcome(1, &life()) }));
    assert!(p.closed());
    let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w != "dialing"));
    assert!(matches!(&s, Status::Dialing(w) if w.contains("something else")), "{s:?}");
}

/// A relay silent through the handshake's deadline is left at it.
#[test]
fn a_silent_relay_is_left_at_the_handshakes_deadline() {
    let t = start_tuned(crate::peer::uid(), (TO_DESK_MAX, CANCEL_ROOM), Duration::from_millis(300));
    let mut p = accept(&t.l, Duration::from_secs(3)).unwrap();
    let _ = p.read();
    let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w != "dialing"));
    assert!(matches!(&s, Status::Dialing(w) if w == "the relay didn't answer in time"), "{s:?}");
}

/// A relay that goes with the desk's bytes unread resets the connection
/// (Linux); the desk says so, in the handshake and after it.
#[cfg(target_os = "linux")]
#[test]
fn a_reset_is_told_as_one() {
    let t = start();
    let p = accept(&t.l, Duration::from_secs(3)).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    drop(p);
    let s = t.status_is(|s| matches!(s, Status::Dialing(w) if w != "dialing"));
    assert!(matches!(&s, Status::Dialing(w) if w.starts_with("the handshake: ")), "{s:?}");
    let t = start();
    let p = t.connected();
    t.lane.summary(summary(false));
    std::thread::sleep(Duration::from_millis(400));
    drop(p);
    let s = t.status_is(|s| matches!(s, Status::Dialing(_)));
    assert!(matches!(&s, Status::Dialing(w) if w.starts_with("reading from the relay: ")), "{s:?}");
}

/// After the handshake too: a line to a frame is read and answered, and
/// a call at a frame's length reaches the UI whole; a frame's length with
/// no newline ends the connection at once, however the bytes arrive.
#[test]
fn a_line_is_read_to_a_frame_and_no_further() {
    let t = start();
    let mut p = t.connected();
    p.raw(&vec![b'x'; FRAME_MAX - 1]);
    std::thread::sleep(Duration::from_millis(150));
    p.raw(b"\n");
    assert_eq!(p.read()["error"]["code"], json!("bad_request"), "refused, and the connection kept");
    let mut c = call(7, "pane.split");
    let pad = FRAME_MAX - (c.to_string().len() + 1) - r#""text":"""#.len();
    c["params"]["args"]["text"] = json!("y".repeat(pad));
    assert_eq!(c.to_string().len() + 1, FRAME_MAX, "a frame at its largest");
    p.line(&c);
    match t.next() {
        ToDesk::Call { id, call, .. } => assert_eq!((id, call.args["text"].as_str().map(str::len)), (7, Some(pad))),
        other => panic!("{other:?}"),
    }
    for (first, then) in [(FRAME_MAX - 1, &b"xx"[..]), (FRAME_MAX, &b""[..])] {
        let t = start();
        let mut p = t.connected();
        let at = Instant::now();
        p.raw(&vec![b'x'; first]);
        std::thread::sleep(Duration::from_millis(150));
        p.raw(then);
        assert!(p.closed(), "{first}");
        assert!(at.elapsed() < Duration::from_millis(1_000), "{first}: at once");
        let s = t.status_is(|s| matches!(s, Status::Dialing(_)));
        assert!(matches!(&s, Status::Dialing(w) if w.contains("over the limit")), "{first}: {s:?}");
    }
}

/// A relay that doesn't read: replies queue to the desk's bound of 4 MiB,
/// then each is `overloaded` for its own id instead; once it reads, every
/// one arrives, in order. The replies all arrive between two of the
/// thread's passes, so one pass judges them all, whatever the socket takes
/// meanwhile: exactly those that fit in 4 MiB are whole.
#[test]
fn a_relay_not_reading_gets_its_replies_then_overloaded() {
    let t = start();
    let mut p = t.connected();
    let pad = "x".repeat(64 * 1024);
    let n = PENDING_DESK_MAX / pad.len() + 16;
    burst(&t, 0..n as u64, &pad);
    until("the pass taken", || t.lane.taken() == n as u64);
    let fit = fitting(&pad, 0);
    assert!(fit < n, "{fit} of {n}: some don't fit");
    let whole = read_all(&mut p, n);
    assert_eq!(whole, (0..fit).collect::<Vec<_>>(), "the {fit} that fit, whole; the rest overloaded");
    assert!(t.lane.peak() <= PENDING_DESK_MAX, "{} B held", t.lane.peak());
}

/// The interleaving behind that test's flake (CI attempt 1 of 50475536001
/// and 50482231031): a pass refuses the last of its replies, its write
/// moves lines into the socket, and a reply arriving after that finds the
/// room and is whole. Each reply is judged by the room at its time; ids
/// stay in order. The socket holds what the next reply needs: what the
/// first pass left held ([`Lane::peak`], before its first write), less
/// the bound, plus that reply's line: under 4 KiB (checked), where a
/// macOS Unix socket takes 8 KiB (`net.local.stream.sendspace`), never a
/// whole 64 KiB line.
#[test]
fn a_reply_finding_room_the_socket_freed_is_whole() {
    let t = start();
    let mut p = t.connected();
    let pad = "x".repeat(64 * 1024);
    let n = PENDING_DESK_MAX / pad.len() + 16;
    let first = PENDING_DESK_MAX / pad.len() + 4;
    burst(&t, 0..first as u64, &pad);
    until("the first pass taken and written", || t.lane.taken() == first as u64 && readable(&p) > 0);
    let line = frame::reply(first as u64, Ok::<&Value, &Failure>(&json!({ "pad": pad }))).len();
    let need = (t.lane.peak() + line).saturating_sub(PENDING_DESK_MAX);
    assert!(need > 0 && need < 4096, "the next reply needs {need} B of the socket");
    until("the socket holding what the next reply needs", || readable(&p) >= need);
    burst(&t, first as u64..n as u64, &pad);
    until("the rest taken", || t.lane.taken() == n as u64);
    let fit = fitting(&pad, 0);
    let whole = read_all(&mut p, n);
    assert_eq!(whole[..fit], (0..fit).collect::<Vec<_>>()[..], "the first pass: those that fit, whole");
    assert_eq!(whole.get(fit).copied(), Some(first), "{fit}..{first} refused; then the room the socket freed: {whole:?}");
    assert!(t.lane.peak() <= PENDING_DESK_MAX, "{} B held", t.lane.peak());
}

/// How many of the replies from `from` on, each `pad` long, fit in an
/// empty output's 4 MiB.
fn fitting(pad: &str, from: u64) -> usize {
    let v = json!({ "pad": pad });
    let (mut held, mut id) = (0, from);
    loop {
        let line = frame::reply(id, Ok::<&Value, &Failure>(&v)).len();
        if held + line > PENDING_DESK_MAX {
            return (id - from) as usize;
        }
        held += line;
        id += 1;
    }
}

/// The relay reads `n` replies at last: each in id order, each whole or
/// `overloaded`. The ids of the whole ones.
fn read_all(p: &mut Peer, n: usize) -> Vec<usize> {
    let mut whole = Vec::new();
    for id in 0..n {
        let r = p.read();
        assert_eq!(r["id"], json!(id));
        if r.get("result").is_some() {
            whole.push(id);
        } else {
            assert_eq!(r["error"]["code"], json!("overloaded"), "{id}");
        }
    }
    whole
}

/// Replies for `ids`, each `pad` long, put where the thread takes them in
/// one go: they all arrive between two of its passes.
fn burst(t: &T, ids: std::ops::Range<u64>, pad: &str) {
    t.lane.sh.out.lock().unwrap().extend(ids.map(|id| (Reply { conn: 1, id, outcome: Ok(json!({ "pad": pad })), seal: None }, None)));
    t.lane.poke();
}

/// The bytes the desk's socket holds for the relay to read.
fn readable(p: &Peer) -> usize {
    use std::os::fd::AsRawFd as _;
    let mut n: libc::c_int = 0;
    // SAFETY: FIONREAD writes one int, ours, for a socket we hold open.
    let r = unsafe { libc::ioctl(p.w.as_raw_fd(), libc::FIONREAD, &mut n) };
    assert_eq!(r, 0, "FIONREAD");
    n as usize
}

/// Waits (3 s at most) until `f` holds.
fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(3);
    while !f() {
        assert!(Instant::now() < end, "{what}: not within 3 s");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A relay that never reads: once even an `overloaded` line won't fit in
/// the desk's 4 MiB, the desk leaves it (what the socket held arrives,
/// its last line perhaps cut, then the end).
#[test]
fn a_relay_that_never_reads_is_left_once_even_a_refusal_wont_fit() {
    let t = start();
    let mut p = t.connected();
    let (big, small) = ("x".repeat(64 * 1024), "x".repeat(2 * 1024));
    let n = PENDING_DESK_MAX / big.len() + 200;
    for id in 0..n as u64 {
        let pad = if (id as usize) < PENDING_DESK_MAX / big.len() { &big } else { &small };
        t.lane.reply(Reply { conn: 1, id, outcome: Ok(json!({ "pad": pad })), seal: None });
    }
    std::thread::sleep(Duration::from_millis(500));
    let s = t.status_is(|s| matches!(s, Status::Dialing(_)));
    assert!(matches!(&s, Status::Dialing(w) if w == "the relay isn't reading"), "{s:?}");
    let mut got = 0;
    let mut line = String::new();
    while p.r.read_line(&mut line).unwrap() > 0 {
        if !line.ends_with('\n') {
            // A line the socket held part of, cut where the desk left.
            break;
        }
        let r: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(r["id"], json!(got));
        got += 1;
        line.clear();
    }
    assert!(got < n, "{got} of {n}, then the end");
    assert!(t.lane.peak() > PENDING_DESK_MAX - 2 * 1024 && t.lane.peak() <= PENDING_DESK_MAX, "{} B held at most", t.lane.peak());
}

// ---- the fence at the write (§4.5): output the socket hasn't taken ----

/// A socket of the test's own: each write takes at most `room` bytes
/// across the slices it is handed (0: `WouldBlock`, no progress), or fails
/// with `fail`.
#[derive(Default)]
struct Sock {
    took: Vec<u8>,
    room: usize,
    fail: Option<io::ErrorKind>,
}

impl io::Write for Sock {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.write_vectored(&[io::IoSlice::new(b)])
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        if let Some(k) = self.fail {
            return Err(k.into());
        }
        if self.room == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let mut n = 0;
        for b in bufs {
            let take = (self.room - n).min(b.len());
            self.took.extend_from_slice(&b[..take]);
            n += take;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const SECRET: &str = "SENTINEL-read-7f3a";

fn sealed_line(id: u64, secret: &str) -> String {
    frame::reply(id, Ok(&json!({ "state": secret })))
}

/// Revoke as `stop` says: STOP, or the window switched Off.
fn revoke(f: &Fences, w1: WindowId, stop: bool) -> Why {
    if stop {
        f.stop();
        Why::Stopped
    } else {
        f.set(w1, None);
        Why::GrantEnded
    }
}

/// Write until the output is empty, the socket taking all it is handed.
fn drained(o: &mut Out, s: &mut Sock, f: &Fences) -> Vec<Value> {
    s.room = usize::MAX;
    for _ in 0..4 {
        o.write(s, f).unwrap();
    }
    assert_eq!(o.len(), 0);
    let text = String::from_utf8(std::mem::take(&mut s.took)).unwrap();
    assert!(text.ends_with('\n'));
    text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"))).collect()
}

/// A read waiting behind output the socket hasn't taken is checked when
/// its own write would begin, not when it was queued: Off or STOP while it
/// waits, through writes that make no progress and one that takes only
/// part of the line before it, and its payload never goes; its refusal
/// goes in its place, for its id, and the line before it whole.
#[test]
fn a_read_behind_unwritten_output_is_checked_when_its_write_begins() {
    let w1 = WindowId::new(1).unwrap();
    for stop in [false, true] {
        let f = Fences::new();
        f.set(w1, Some(5));
        let seal = Seal { window: w1, grant: 5, epoch: f.epoch() };
        let before = frame::reply(1, Ok(&json!({ "pad": "x".repeat(1_000) })));
        let read = sealed_line(2, SECRET);
        let mut o = Out::default();
        o.push(before.clone(), None);
        o.push(read.clone(), Some((2, seal)));
        assert_eq!(o.len(), before.len() + read.len());
        let mut s = Sock::default();
        o.write(&mut s, &f).unwrap();
        assert_eq!((s.took.len(), o.len()), (0, before.len() + read.len()), "no progress");
        s.room = 100;
        o.write(&mut s, &f).unwrap();
        assert_eq!((s.took.len(), o.len()), (100, before.len() + read.len() - 100), "part of the line before it");
        let why = revoke(&f, w1, stop);
        s.room = 0;
        o.write(&mut s, &f).unwrap();
        assert_eq!(o.len(), before.len() - 100 + revoked(2, why).len(), "the read's line is its refusal now");
        let got = drained(&mut o, &mut s, &f);
        assert!(!Value::from(got.clone()).to_string().contains(SECRET), "{stop}: the payload never goes");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], serde_json::from_str::<Value>(&before).unwrap(), "the line before it, whole");
        assert_eq!(got[1], serde_json::from_str::<Value>(&revoked(2, why)).unwrap());
        assert_eq!(
            (got[1]["id"].clone(), got[1]["error"]["code"].clone(), got[1]["error"]["why"].clone()),
            (json!(2), json!("not_allowed"), json!(why.as_str()))
        );
    }
}

/// A read whose first byte went before the revoke is finished whole: its
/// check came before the store, so it is ordered before STOP or Off (§4.5),
/// and a refusal spliced into it would break the frame. The read behind
/// it, not begun, is refused; and a read that is first in line but not
/// begun is refused too.
#[test]
fn a_read_begun_before_the_revoke_is_finished_whole() {
    let w1 = WindowId::new(1).unwrap();
    for stop in [false, true] {
        let f = Fences::new();
        f.set(w1, Some(5));
        let seal = Seal { window: w1, grant: 5, epoch: f.epoch() };
        let (a, b) = (sealed_line(2, SECRET), sealed_line(3, "SENTINEL-second"));
        let mut o = Out::default();
        o.push(a.clone(), Some((2, seal)));
        o.push(b.clone(), Some((3, seal)));
        let mut s = Sock { room: 10, ..Sock::default() };
        o.write(&mut s, &f).unwrap();
        assert_eq!(s.took, a.as_bytes()[..10].to_vec(), "begun");
        let why = revoke(&f, w1, stop);
        let got = drained(&mut o, &mut s, &f);
        assert_eq!(got.len(), 2, "{stop}");
        assert_eq!(got[0], serde_json::from_str::<Value>(&a).unwrap(), "the begun read, whole");
        assert_eq!(got[1]["error"]["why"], json!(why.as_str()), "the one behind it, refused");
        // First in line and not begun: refused.
        let f = Fences::new();
        f.set(w1, Some(5));
        let mut o = Out::default();
        o.push(a.clone(), Some((2, Seal { window: w1, grant: 5, epoch: f.epoch() })));
        let why = revoke(&f, w1, stop);
        let got = drained(&mut o, &mut s, &f);
        assert_eq!((got.len(), got[0]["id"].clone(), got[0]["error"]["why"].clone()), (1, json!(2), json!(why.as_str())));
    }
}

/// A write that takes exactly the first line leaves the next one unbegun,
/// and so checked at its own write.
#[test]
fn a_line_written_exactly_leaves_the_next_unbegun() {
    let w1 = WindowId::new(1).unwrap();
    let f = Fences::new();
    f.set(w1, Some(5));
    let a = frame::reply(1, Ok(&json!({ "done": true })));
    let b = sealed_line(2, SECRET);
    let mut o = Out::default();
    o.push(a.clone(), None);
    o.push(b.clone(), Some((2, Seal { window: w1, grant: 5, epoch: f.epoch() })));
    let mut s = Sock { room: a.len(), ..Sock::default() };
    o.write(&mut s, &f).unwrap();
    assert_eq!((s.took.clone(), o.lines.len(), o.sent, o.len()), (a.clone().into_bytes(), 1, 0, b.len()));
    s.took.clear();
    f.set(w1, None);
    let got = drained(&mut o, &mut s, &f);
    assert_eq!((got.len(), got[0]["error"]["why"].clone()), (1, json!("grant_ended")));
}

/// `WouldBlock` and `Interrupted` write nothing and hold everything; any
/// other error is the connection's, passed up as it is.
#[test]
fn a_hard_write_error_is_the_connections_end() {
    for (k, soft) in [
        (io::ErrorKind::WouldBlock, true),
        (io::ErrorKind::Interrupted, true),
        (io::ErrorKind::BrokenPipe, false),
        (io::ErrorKind::ConnectionReset, false),
    ] {
        let f = Fences::new();
        let mut o = Out::default();
        o.push("{}\n".into(), None);
        let mut s = Sock { room: 64, fail: Some(k), ..Sock::default() };
        match o.write(&mut s, &f) {
            Ok(()) => assert!(soft, "{k:?} is the end"),
            Err(e) => assert_eq!((soft, e.kind()), (false, k)),
        }
        assert_eq!(o.len(), 3, "{k:?}: nothing written");
    }
}

/// Through a real socket the relay isn't reading: a read the thread has
/// taken into its output, behind more than the socket holds, then Off or
/// STOP. When the relay reads, everything before it arrives whole and the
/// read is refused; its payload never goes.
#[test]
fn a_read_queued_behind_backpressure_is_refused_after_the_revoke() {
    let w1 = WindowId::new(1).unwrap();
    for stop in [false, true] {
        let t = start();
        let mut p = t.connected();
        t.fences.set(w1, Some(5));
        let seal = Seal { window: w1, grant: 5, epoch: t.fences.epoch() };
        let pad = "x".repeat(60_000);
        let n = 20u64;
        for id in 0..n {
            t.lane.reply(Reply { conn: 1, id, outcome: Ok(json!({ "pad": pad })), seal: None });
        }
        t.lane.reply(Reply { conn: 1, id: n, outcome: Ok(json!({ "state": SECRET })), seal: Some(seal) });
        let end = Instant::now() + Duration::from_secs(5);
        while t.lane.taken() < n + 1 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(t.lane.taken(), n + 1, "the read is in the thread's output");
        let why = revoke(&t.fences, w1, stop);
        for id in 0..n {
            let r = p.read();
            assert_eq!((r["id"].clone(), r["result"]["pad"].as_str().map(str::len)), (json!(id), Some(pad.len())), "{stop}");
        }
        let mut line = String::new();
        p.r.read_line(&mut line).unwrap();
        assert!(!line.contains(SECRET), "{stop}: the payload never goes");
        let r: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(
            (r["id"].clone(), r["error"]["code"].clone(), r["error"]["why"].clone()),
            (json!(n), json!("not_allowed"), json!(why.as_str()))
        );
    }
}
