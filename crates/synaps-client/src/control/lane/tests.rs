//! The control thread against a relay of the test's own (family 1, the
//! desk's side): the handshake's order and deadline; a relay of another
//! daemon, `duplicate` and redials on their backoff; calls to the UI and
//! replies in any order; the fences at the write; the buckets; a relay
//! restart; summaries' pace; close; and a server of another user.

use std::io::{BufRead as _, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{Duration, Instant};

use cards_spec::control::frame::{DaemonLife, DeskHello, Failure, Summary, WindowSummary};
use cards_spec::control::{Code, DeskId, Fault, GrantId, RelayBoot, Why, WindowId};
use serde_json::{Value, json};

use super::*;
use crate::control::desk::{Reply, ToDesk};
use crate::control::fence::{Fences, Seal};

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

/// The next connection, within `within`.
fn accept(l: &UnixListener, within: Duration) -> Option<Peer> {
    l.set_nonblocking(true).unwrap();
    let end = Instant::now() + within;
    while Instant::now() < end {
        match l.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                return Some(Peer { r: BufReader::new(s.try_clone().unwrap()), w: s });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

struct T {
    lane: Lane,
    rx: Receiver<ToDesk>,
    fences: Arc<Fences>,
    l: UnixListener,
    path: PathBuf,
    woke: Arc<AtomicUsize>,
}

fn start_with(uid: u32, queue: usize) -> T {
    let path = dir().join("c.sock");
    let l = UnixListener::bind(&path).unwrap();
    let woke = Arc::new(AtomicUsize::new(0));
    let w2 = woke.clone();
    let mut cfg = Config::new(
        path.clone(),
        uid,
        me(),
        Arc::new(move || {
            w2.fetch_add(1, Ordering::SeqCst);
        }),
    );
    cfg.redial = (Duration::from_millis(100), Duration::from_millis(400));
    let fences = Arc::new(Fences::new());
    let (tx, rx) = sync_channel(queue);
    let lane = Lane::start(cfg, fences.clone(), summary(true), tx).unwrap();
    T { lane, rx, fences, l, path, woke }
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

#[test]
fn calls_go_to_the_ui_and_replies_come_back_in_any_order() {
    let t = start();
    let mut p = t.connected();
    p.line(&call(5, "state"));
    p.line(&call(6, "pane.split"));
    p.line(&json!({ "id": 7, "method": "desk.seen", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef" } }));
    p.line(&json!({ "method": "desk.cancel", "params": { "request_id": "r1-9c41d2e0-5000-0123456789abcdef", "call": 6 } }));
    let mut ids = Vec::new();
    for _ in 0..4 {
        match t.next() {
            ToDesk::Call { conn, id, call, relay_boot } => {
                assert_eq!((conn, relay_boot, call.peer_pid), (1, RelayBoot::mint([1; 16]), Some(77)));
                ids.push(format!("call {id} {}", call.cmd.as_str()));
            }
            ToDesk::Seen { conn, id, seen } => ids.push(format!("seen {conn} {id} {}", seen.request_id)),
            ToDesk::Cancel { conn, cancel } => ids.push(format!("cancel {conn} {}", cancel.call)),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(ids, ["call 5 state", "call 6 pane.split", "seen 1 7 r1-9c41d2e0-5000-0123456789abcdef", "cancel 1 6"]);
    assert!(t.woke.load(Ordering::SeqCst) >= 4, "the UI was woken for each");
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
    t.fences.stop();
    t.lane.reply(sealed(3));
    let r = p.read();
    assert_eq!((r["error"]["code"].clone(), r["error"]["why"].clone()), (json!("not_allowed"), json!("stopped")));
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
    let (tx, _rx) = sync_channel(4);
    let mut cfg = Config::new(path.clone(), crate::peer::uid(), me(), Arc::new(|| {}));
    cfg.redial = (Duration::from_millis(50), Duration::from_millis(100));
    let lane = Lane::start(cfg, Arc::new(Fences::new()), summary(true), tx).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert!(matches!(lane.status(), Status::Dialing(w) if w.contains("none.sock")), "{:?}", lane.status());
    let l = UnixListener::bind(&path).unwrap();
    let mut p = accept(&l, Duration::from_secs(2)).expect("there now: dialled");
    let _ = p.through(1, &life());
}
