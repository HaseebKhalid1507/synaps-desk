//! One connection's edges, byte by byte (a raw server, not the model): a
//! reply line held to `info`'s limit to the byte, a line refused the moment
//! it passes it, an idle read, a reset, a signal in a read, an error reply,
//! a deadline already past, the socket's descriptor at its edges; and
//! where a socket came from, the window's daemon, and the drive's back-off.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::daemon_of;
use super::model::Model;
use crate::pages::drive::{Drive, Stepped};
use crate::pages::info::Daemon;
use crate::pages::link::{self, Link};
use crate::pages::reader::{Listing, Reader};
use crate::pages::{ENV_SOCKET, FLAG, Via};
use crate::protocol::Welcome;

static N: AtomicUsize = AtomicUsize::new(0);

struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = PathBuf::from(format!("/tmp/sde-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    fn sock(&self) -> PathBuf {
        self.0.join("synaps-pages.sock")
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn daemon() -> Daemon {
    daemon_of(&Model::new())
}

/// `info`'s reply line, its limit `max`.
fn info_line(max: usize) -> String {
    let mut i = Model::new().info();
    i["limits"]["max_response_bytes"] = json!(max);
    format!("{}\n", json!({ "id": 0, "result": i }))
}

/// A reply to request `id` of exactly `n` bytes, its newline not counted.
fn reply_of_len(id: u64, n: usize) -> String {
    let bare = json!({ "id": id, "result": "" }).to_string();
    let pad = n.checked_sub(bare.len()).expect("room for the reply");
    json!({ "id": id, "result": "x".repeat(pad) }).to_string()
}

/// A server for one connection: it answers `info` with limit `max`, then
/// hands the stream (and a reader on it) to `then`.
fn serve(path: &Path, max: usize, then: impl FnOnce(UnixStream, BufReader<UnixStream>) + Send + 'static) {
    let l = UnixListener::bind(path).unwrap();
    std::thread::spawn(move || {
        let Ok((mut s, _)) = l.accept() else { return };
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        s.write_all(info_line(max).as_bytes()).unwrap();
        then(s, r);
    });
}

fn open(path: &Path) -> Link {
    Link::open(path, &daemon(), link::uid(), Instant::now() + Duration::from_secs(3)).unwrap()
}

fn soon(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms)
}

fn line(r: &mut BufReader<UnixStream>) -> Value {
    let mut l = String::new();
    r.read_line(&mut l).unwrap();
    serde_json::from_str(&l).unwrap()
}

/// A reply line of exactly the limit is taken; one byte over is the end of
/// the connection.
#[test]
fn a_reply_line_is_held_to_the_limit_to_the_byte() {
    let t = Tmp::new();
    serve(&t.sock(), 1000, |mut s, mut r| {
        for n in [1000, 1001] {
            let id = line(&mut r)["id"].as_u64().unwrap();
            s.write_all(format!("{}\n", reply_of_len(id, n)).as_bytes()).unwrap();
        }
        std::thread::sleep(Duration::from_secs(2));
    });
    let mut l = open(&t.sock());
    l.send(1, "pages.index", &json!({})).unwrap();
    let (id, bytes, answer) = l.recv(soon(2000)).unwrap().expect("a reply of the limit");
    assert_eq!((id, bytes), (1, 1001));
    assert!(answer.is_ok());
    l.send(2, "pages.index", &json!({})).unwrap();
    let e = l.recv(soon(2000)).unwrap_err();
    assert!(e.contains("over 1000 bytes"), "{e}");
}

/// A line is refused once it passes the limit, before its newline comes;
/// one of exactly the limit whose newline comes later is taken.
#[test]
fn a_line_is_refused_as_it_passes_the_limit_not_at_its_end() {
    let t = Tmp::new();
    serve(&t.sock(), 1000, |mut s, mut r| {
        let id = line(&mut r)["id"].as_u64().unwrap();
        s.write_all(reply_of_len(id, 1000).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        s.write_all(b"\n").unwrap();
        let _ = line(&mut r);
        s.write_all(&vec![b'x'; 5000]).unwrap();
        std::thread::sleep(Duration::from_secs(3));
    });
    let mut l = open(&t.sock());
    l.send(1, "pages.index", &json!({})).unwrap();
    let (id, _, _) = l.recv(soon(2000)).unwrap().expect("the line of the limit, its newline later");
    assert_eq!(id, 1);
    l.send(2, "pages.index", &json!({})).unwrap();
    let start = Instant::now();
    let e = l.recv(soon(2500)).unwrap_err();
    assert!(e.contains("over 1000 bytes"), "{e}");
    assert!(start.elapsed() < Duration::from_millis(1500), "waited for a newline past the limit: {:?}", start.elapsed());
}

/// Nothing by the deadline is no fault: the link is kept, and the reply
/// that comes later is read on it.
#[test]
fn an_idle_read_is_no_fault() {
    let t = Tmp::new();
    serve(&t.sock(), 1 << 20, |mut s, mut r| {
        let id = line(&mut r)["id"].as_u64().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        s.write_all(format!("{}\n", json!({ "id": id, "result": {} })).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_secs(1));
    });
    let mut l = open(&t.sock());
    l.send(7, "pages.wait", &json!({})).unwrap();
    assert_eq!(l.in_flight(), 1);
    assert!(matches!(l.recv(soon(100)), Ok(None)));
    let (id, _, _) = l.recv(soon(2000)).unwrap().expect("the reply after the idle read");
    assert_eq!((id, l.answered(7), l.in_flight()), (7, Some("pages.wait"), 0));
    assert_eq!(l.answered(7), None, "answered twice");
}

/// The far end gone with a request unread (a reset): the end of the link,
/// said as the system says it, at once: Linux says the connection was
/// reset (`ECONNRESET`); macOS ends the stream (seen natively, round 2).
#[test]
fn a_reset_ends_the_link_and_says_so() {
    let t = Tmp::new();
    let (tx, rx) = mpsc::channel();
    serve(&t.sock(), 1 << 20, move |s, r| {
        // The request lands unread; then the far end closes.
        rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        drop((s, r));
    });
    let mut l = open(&t.sock());
    l.send(1, "pages.index", &json!({})).unwrap();
    tx.send(()).unwrap();
    let start = Instant::now();
    let e = l.recv(soon(3000)).unwrap_err();
    let word = if cfg!(target_os = "linux") { "reset" } else { "closed" };
    assert!(e.to_lowercase().contains(word), "{e}");
    assert!(start.elapsed() < Duration::from_millis(2000), "{:?}", start.elapsed());
}

extern "C" fn on_signal(_: libc::c_int) {}

/// A signal in a read (`EINTR`: a socket with a read timeout is never
/// restarted, `SA_RESTART` or not) isn't the end of the link: the read
/// goes on, and the reply after it is read.
#[test]
fn a_signal_in_a_read_doesnt_end_it() {
    // SAFETY: a handler that does nothing, for SIGUSR2, without
    // SA_RESTART; only the thread below is sent it.
    unsafe {
        let mut a: libc::sigaction = std::mem::zeroed();
        a.sa_sigaction = on_signal as *const () as libc::sighandler_t;
        libc::sigemptyset(&mut a.sa_mask);
        assert_eq!(libc::sigaction(libc::SIGUSR2, &a, std::ptr::null_mut()), 0);
    }
    let t = Tmp::new();
    serve(&t.sock(), 1 << 20, |mut s, mut r| {
        let id = line(&mut r)["id"].as_u64().unwrap();
        std::thread::sleep(Duration::from_millis(600));
        s.write_all(format!("{}\n", json!({ "id": id, "result": { "ok": true } })).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_secs(1));
    });
    let mut l = open(&t.sock());
    l.send(3, "pages.get", &json!({})).unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        // SAFETY: this thread's own id.
        tx.send(unsafe { libc::pthread_self() } as usize).unwrap();
        l.recv(soon(3000))
    });
    let me = rx.recv().unwrap() as libc::pthread_t;
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(100));
        // SAFETY: a live thread's id (it reads for up to 3 s).
        assert_eq!(unsafe { libc::pthread_kill(me, libc::SIGUSR2) }, 0);
    }
    let got = reader.join().unwrap();
    assert!(matches!(&got, Ok(Some((3, _, Ok(_))))), "{got:?}");
}

/// An `error` reply is the lane's answer to that request, typed, and the
/// link goes on; a line with both or neither is the end of it.
#[test]
fn an_error_reply_is_the_lanes_answer() {
    let t = Tmp::new();
    serve(&t.sock(), 1 << 20, |mut s, mut r| {
        let id = line(&mut r)["id"].as_u64().unwrap();
        let e = json!({ "id": id, "error": { "code": "not_found", "message": "no page", "committed": true, "in_ms": 5 } });
        s.write_all(format!("{e}\n").as_bytes()).unwrap();
        let id = line(&mut r)["id"].as_u64().unwrap();
        s.write_all(format!("{}\n", json!({ "id": id, "result": {}, "error": {} })).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_secs(1));
    });
    let mut l = open(&t.sock());
    l.send(4, "pages.get", &json!({})).unwrap();
    match l.recv(soon(2000)) {
        Ok(Some((4, _, Err(e)))) => {
            assert_eq!((e.code.as_str(), e.message.as_str(), e.committed, e.in_ms), ("not_found", "no page", true, Some(5)));
        }
        other => panic!("{other:?}"),
    }
    l.send(5, "pages.get", &json!({})).unwrap();
    let e = l.recv(soon(2000)).unwrap_err();
    assert!(e.contains("exactly one of result and error"), "{e}");
}

/// A deadline already past: the socket is never connected to, and the
/// reason says so.
#[test]
fn a_deadline_already_past_is_not_in_time() {
    let t = Tmp::new();
    let _l = UnixListener::bind(t.sock()).unwrap();
    let u = Link::open(&t.sock(), &daemon(), link::uid(), Instant::now()).err().unwrap();
    assert_eq!(u.why, format!("{}: not in time", t.sock().display()));
    assert!(!u.nothing_there);
}

/// What each place a socket came from is called, as the desk says it.
#[test]
fn where_a_socket_came_from_is_said() {
    assert_eq!(Via::Flag.describe(), FLAG);
    assert_eq!(Via::RunDir.describe(), "the daemon's run dir");
    assert_eq!(Via::Env.describe(), format!("${ENV_SOCKET}"));
    assert_eq!(FLAG, "--pages-socket");
    assert_eq!(ENV_SOCKET, "SYNAPS_PAGES_SOCKET");
}

/// The window's daemon from its `welcome`: an empty profile name is the
/// default profile, and a name is kept.
#[test]
fn the_windows_daemon_is_its_welcomes() {
    let w = |profile: Option<&str>| Welcome {
        protocol_version: 3,
        daemon_version: "0.13.0".into(),
        pid: 4242,
        profile: profile.map(str::to_string),
        sessions: Vec::new(),
        rejected_sessions: 0,
        generation: 1,
        features: Vec::new(),
        boot_id: String::new(),
    };
    for (given, want) in [(None, None), (Some(""), None), (Some("work"), Some("work"))] {
        let d = Daemon::of(&w(given));
        assert_eq!((d.pid, d.profile.as_deref()), (4242, want), "{given:?}");
    }
}

/// No lane yet: the drive tries again after the lane's back-off, by its
/// own clock, and finds it; each reply says what it answered, and what a
/// closed connection asked goes with it.
#[test]
fn the_drive_finds_a_lane_that_comes_later() {
    let t = Tmp::new();
    let mut d = Drive::new(t.sock(), daemon(), Reader::new(200));
    assert!(matches!(d.step(Duration::from_millis(10)), Stepped::Failed(1, _)));
    assert_eq!(d.in_flight(), 0, "no connection, nothing in flight");
    let m = std::sync::Arc::new(std::sync::Mutex::new(Model::new()));
    m.lock().unwrap().make("a");
    let l = UnixListener::bind(t.sock()).unwrap();
    std::thread::spawn(move || {
        let Ok((s, _)) = l.accept() else { return };
        let mut w = s.try_clone().unwrap();
        for line in BufReader::new(s).lines() {
            let Ok(line) = line else { return };
            let req: Value = serde_json::from_str(&line).unwrap();
            let mut g = m.lock().unwrap();
            let out = if req["method"] == "info" {
                format!("{}\n", json!({ "id": req["id"], "result": g.info() }))
            } else {
                g.take(1, req["id"].as_u64().unwrap(), req["method"].as_str().unwrap(), req["params"].clone());
                let a = match g.answer(1) {
                    Some(a) => Some(a),
                    // A parked wait: answered at its timeout, a second on.
                    None => {
                        drop(g);
                        std::thread::sleep(Duration::from_secs(1));
                        g = m.lock().unwrap();
                        g.time_out(1);
                        g.answer(1)
                    }
                };
                match a {
                    Some(a) => format!("{}\n", a.trim_end()),
                    None => return,
                }
            };
            if w.write_all(out.as_bytes()).is_err() {
                return;
            }
        }
    });
    let start = Instant::now();
    let mut steps = Vec::new();
    while d.reader.index_state() != Listing::Settled && start.elapsed() < Duration::from_secs(4) {
        steps.push(d.step(Duration::from_millis(100)));
    }
    assert_eq!(d.reader.index_state(), Listing::Settled, "{steps:?}");
    let opened = start.elapsed();
    assert!(steps.iter().any(|s| matches!(s, Stepped::Opened(2))), "{steps:?}");
    assert!(opened >= Duration::from_millis(700), "tried again before its back-off: {opened:?}");
    let methods: Vec<&str> = steps
        .iter()
        .filter_map(|s| match s {
            Stepped::Reply { method, .. } => Some(method.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(&methods[..2], ["pages.index", "pages.wait"], "{steps:?}");
    // The parked wait is in flight on the connection now.
    let _ = d.step(Duration::from_millis(10));
    assert_eq!(d.in_flight(), 1, "{steps:?}");
}

/// A path no `sockaddr_un` holds whole (empty, as long as the target's
/// `sun_path` or longer, or a NUL in it) is never tried: never cut to one
/// that is, and connected to. The longest is a byte under `sun_path`: 107
/// bytes on Linux, 103 on macOS (Shady, round 2, P2-3).
#[test]
fn a_path_that_isnt_a_socket_path_is_never_tried() {
    use std::os::unix::ffi::OsStrExt as _;
    let t = Tmp::new();
    // SAFETY: plain data; all-zero is a valid sockaddr_un.
    let most = unsafe { std::mem::zeroed::<libc::sockaddr_un>() }.sun_path.len() - 1;
    // A socket at the longest a path can be.
    let dir = t.0.display().to_string();
    let name = "s".repeat(most - dir.len() - 1);
    let at = t.0.join(&name);
    assert_eq!(at.as_os_str().len(), most);
    let _l = UnixListener::bind(&at).unwrap();
    let longer = PathBuf::from(format!("{}x", at.display()));
    let nul = PathBuf::from(std::ffi::OsStr::from_bytes(format!("{}\0x", at.display()).as_bytes()));
    for p in [PathBuf::new(), longer, nul] {
        let u = Link::open(&p, &daemon(), link::uid(), soon(1000)).err().unwrap();
        assert!(u.why.ends_with(": not a socket path (empty, too long, or a NUL in it)"), "{:?}: {}", p, u.why);
    }
}

/// A socket at a long path (100 bytes) is connected to by its whole path.
#[test]
fn a_long_socket_path_is_connected_to_whole() {
    let t = Tmp::new();
    let dir = t.0.display().to_string();
    let at = t.0.join("l".repeat(100 - dir.len() - 1));
    assert_eq!(at.as_os_str().len(), 100);
    serve(&at, 1 << 20, |_, _| std::thread::sleep(Duration::from_secs(1)));
    assert_eq!(open(&at).info.boot, "b-1");
}

/// The child [`run_alone`] made for test `name` is this process.
fn alone(name: &str) -> bool {
    std::env::var(ALONE).is_ok_and(|n| n == name)
}

const ALONE: &str = "SYNAPS_PAGES_TEST_ALONE";

/// Run this module's test `name` again in a child of this test binary,
/// alone, with `env` set, and assert it passed: for a case that changes
/// the process's own descriptors, limits or signal handlers.
fn run_alone(name: &str, env: &[(&str, &std::ffi::OsStr)]) {
    let test = format!("{}::{name}", module_path!().split_once("::").unwrap().1);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([test.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(ALONE, name)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && said.contains(" 1 passed;"), "the child: {said}");
}

/// The socket's descriptor at its edges (`connect_to`'s `fd < 0`): fd 0
/// is a socket's like any other, and a process with no descriptor left is
/// told so (`EMFILE`), never handed `-1` as a socket. Both change the
/// process's own descriptors, so the client runs in a child of this test
/// binary, alone; its server runs here, in another descriptor table, so
/// only the link can take fd 0 there (Shady, round 2, P3-2), and the test
/// asks the link's own descriptor, not whether fd 0 is a socket.
#[test]
fn fd_0_is_a_socket_like_any_and_no_fd_left_is_said() {
    const AT: &str = "SYNAPS_PAGES_TEST_AT";
    let name = "fd_0_is_a_socket_like_any_and_no_fd_left_is_said";
    if !alone(name) {
        let t = Tmp::new();
        serve(&t.sock(), 1 << 20, |_, _| std::thread::sleep(Duration::from_secs(5)));
        return run_alone(name, &[(AT, t.sock().as_os_str())]);
    }
    let sock = PathBuf::from(std::env::var_os(AT).unwrap());
    // SAFETY: this child's stdin, never read: this test is all it runs.
    assert_eq!(unsafe { libc::close(0) }, 0);
    let l = open(&sock);
    assert_eq!(l.fd(), 0, "the link isn't on fd 0");
    assert_eq!(l.info.boot, "b-1");
    drop(l);
    let mut was = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: rlimit structs of this test's own; the limit put back below.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut was), 0);
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: 0, rlim_max: was.rlim_max }), 0);
    }
    let why = Link::open(&sock, &daemon(), link::uid(), soon(1000)).err().map(|u| u.why);
    // SAFETY: as above.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &was) }, 0);
    assert_eq!(why, Some(format!("{}: {}", sock.display(), std::io::Error::from_raw_os_error(libc::EMFILE))));
}

/// A listener at `path` whose backlog is full: connects never accepted,
/// made until one is refused, and that refusal's errno (Linux: `EAGAIN`).
/// Its backlog asked as 1, as XNU makes 0 its most (round 2: on macOS two
/// connects didn't fill a backlog of 0).
fn full_backlog(path: &Path) -> (UnixListener, Vec<std::os::fd::OwnedFd>, i32) {
    use std::os::fd::AsRawFd as _;
    let l = UnixListener::bind(path).unwrap();
    // SAFETY: a listening socket this owns; its backlog made small.
    assert_eq!(unsafe { libc::listen(l.as_raw_fd(), 1) }, 0);
    let mut held = Vec::new();
    for _ in 0..64 {
        match nonblocking_connect(path) {
            Ok(s) => held.push(s),
            Err(full) => return (l, held, full),
        }
    }
    panic!("64 connects, and the backlog isn't full");
}

/// A lane that never accepts (its backlog full) is left by the deadline,
/// never waited on past it: `EAGAIN` (Linux's) is tried again to the
/// deadline, not blocked in; any other refusal is said at once.
#[test]
fn a_lane_that_never_accepts_is_left_by_its_deadline() {
    let t = Tmp::new();
    let (l, held, full) = full_backlog(&t.sock());
    #[cfg(target_os = "linux")]
    assert_eq!(full, libc::EAGAIN, "Linux's full backlog");
    let (tx, rx) = mpsc::channel();
    let p = t.sock();
    std::thread::spawn(move || {
        let start = Instant::now();
        let r = Link::open(&p, &daemon(), link::uid(), soon(300)).err().map(|u| u.why);
        let _ = tx.send((r, start.elapsed()));
    });
    let (why, took) = rx.recv_timeout(Duration::from_secs(3)).expect("blocked in a connect past its deadline");
    let said = if full == libc::EAGAIN { "not in time".to_string() } else { std::io::Error::from_raw_os_error(full).to_string() };
    assert_eq!(why, Some(format!("{}: {said}", t.sock().display())));
    assert!(took < Duration::from_millis(1000), "{took:?}");
    drop((held, l));
}

/// A connect that never waits: its errno once the listener's backlog is
/// full. Portable (Shady, round 2, P2-3): `socket` checked before its
/// descriptor is owned, and made nonblocking by `fcntl`, not Linux's
/// `SOCK_NONBLOCK`.
fn nonblocking_connect(path: &Path) -> Result<std::os::fd::OwnedFd, i32> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::OsStrExt as _;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: plain data; all-zero is a valid sockaddr_un.
    let mut a: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    assert!(bytes.len() < a.sun_path.len());
    a.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (d, s) in a.sun_path.iter_mut().zip(bytes) {
        *d = *s as libc::c_char;
    }
    let len = (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1) as libc::socklen_t;
    // SAFETY: socket(2) with constant arguments.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    assert!(fd >= 0, "socket: {}", std::io::Error::last_os_error());
    // SAFETY: a new descriptor, checked above; owned from here.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: fcntl(2) and connect(2) on a descriptor this owns, with an
    // address of at least `len` bytes.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        assert!(flags >= 0 && libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) == 0);
        if libc::connect(fd.as_raw_fd(), (&raw const a).cast(), len) == 0 {
            return Ok(fd);
        }
    }
    Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

/// A full backlog is tried again until the deadline, not given up at once:
/// room made in it before then, the connect gets through. That is Linux's
/// (`EAGAIN`); a platform that refuses a full backlog is said at once, and
/// the lane's back-off tries it again (the drive's).
#[test]
fn a_full_backlog_is_tried_again_until_there_is_room() {
    let t = Tmp::new();
    let (l, held, full) = full_backlog(&t.sock());
    #[cfg(target_os = "linux")]
    assert_eq!(full, libc::EAGAIN, "Linux's full backlog");
    if full != libc::EAGAIN {
        let start = Instant::now();
        let why = Link::open(&t.sock(), &daemon(), link::uid(), soon(3000)).err().map(|u| u.why);
        assert_eq!(why, Some(format!("{}: {}", t.sock().display(), std::io::Error::from_raw_os_error(full))));
        assert!(start.elapsed() < Duration::from_millis(1000), "{:?}", start.elapsed());
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        // Room: the queued connects accepted and let go; then ours, its
        // `info` answered.
        let mut n = held.len();
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            if n > 0 {
                n -= 1;
                drop(s);
                continue;
            }
            let mut line = String::new();
            BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
            s.write_all(info_line(1 << 20).as_bytes()).unwrap();
            std::thread::sleep(Duration::from_secs(1));
            return;
        }
    });
    let start = Instant::now();
    let l = Link::open(&t.sock(), &daemon(), link::uid(), soon(3000)).unwrap();
    assert_eq!(l.info.boot, "b-1");
    assert!(start.elapsed() >= Duration::from_millis(150), "connected while the backlog was full: {:?}", start.elapsed());
}

/// A socket pair, its first end full: not writable until the second
/// reads.
fn full_pair() -> (UnixStream, UnixStream) {
    let (a, b) = UnixStream::pair().unwrap();
    a.set_nonblocking(true).unwrap();
    b.set_nonblocking(true).unwrap();
    let chunk = [0u8; 4096];
    loop {
        match (&a).write(&chunk) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return (a, b),
            Err(e) => panic!("filling a pair: {e}"),
        }
    }
}

/// All `b` holds, read.
fn drain(b: &UnixStream) {
    use std::io::Read as _;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match (&*b).read(&mut buf) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
            Err(e) => panic!("draining a pair: {e}"),
        }
    }
}

/// `writable_by`, the wait for a connect under way (Shady, round 2, P3-4):
/// a writable descriptor, at once; one with no room, `TimedOut` at its
/// deadline and not before; a deadline already past, `TimedOut` at once;
/// room made before the deadline, writable then.
#[test]
fn writable_by_waits_for_room_until_its_deadline() {
    use std::os::fd::AsRawFd as _;
    let (a, _b) = UnixStream::pair().unwrap();
    let start = Instant::now();
    link::writable_by(a.as_raw_fd(), soon(2000)).unwrap();
    assert!(start.elapsed() < Duration::from_millis(1000), "{:?}", start.elapsed());
    let (a, b) = full_pair();
    let start = Instant::now();
    let e = link::writable_by(a.as_raw_fd(), soon(150)).unwrap_err();
    let took = start.elapsed();
    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
    assert!(took >= Duration::from_millis(140), "given up before its deadline: {took:?}");
    let e = link::writable_by(a.as_raw_fd(), Instant::now()).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
    let reader = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drain(&b);
        b
    });
    let start = Instant::now();
    link::writable_by(a.as_raw_fd(), soon(5000)).unwrap();
    let took = start.elapsed();
    assert!(took >= Duration::from_millis(80) && took < Duration::from_millis(4000), "{took:?}");
    drop(reader.join());
}

/// A signal in the wait for room (`EINTR`) is waited through, never said
/// as the connect's failure (Shady, round 2, P3-4). It sets a signal's
/// handler, so it runs in a child, alone.
#[test]
fn a_signal_in_the_wait_for_room_is_waited_through() {
    use std::os::fd::AsRawFd as _;
    extern "C" fn nothing(_: libc::c_int) {}
    let name = "a_signal_in_the_wait_for_room_is_waited_through";
    if !alone(name) {
        return run_alone(name, &[]);
    }
    // SAFETY: a handler that does nothing, without SA_RESTART, for a signal
    // nothing else in this child uses.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = nothing as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::sigemptyset(&mut sa.sa_mask);
        assert_eq!(libc::sigaction(libc::SIGUSR2, &sa, std::ptr::null_mut()), 0);
    }
    let (a, b) = full_pair();
    let (tx, rx) = mpsc::channel();
    let waiter = std::thread::spawn(move || {
        // SAFETY: pthread_self has no preconditions.
        tx.send(unsafe { libc::pthread_self() }).unwrap();
        (link::writable_by(a.as_raw_fd(), soon(5000)), a)
    });
    let tid = rx.recv().unwrap();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        // SAFETY: the waiter, alive until it is joined below.
        assert_eq!(unsafe { libc::pthread_kill(tid, libc::SIGUSR2) }, 0);
    }
    drain(&b);
    let (r, _a) = waiter.join().unwrap();
    r.expect("a signal ended the wait");
}

/// A wait for room whose `poll` fails is said at once, never waited on
/// to its deadline (Shady, round 2, P3-4). On Linux one descriptor over a
/// descriptor limit of none is `EINVAL`; the limit is the process's own,
/// so it runs in a child, alone.
#[cfg(target_os = "linux")]
#[test]
fn a_wait_for_room_that_fails_is_said_at_once() {
    use std::os::fd::AsRawFd as _;
    let name = "a_wait_for_room_that_fails_is_said_at_once";
    if !alone(name) {
        return run_alone(name, &[]);
    }
    let (a, _b) = full_pair();
    let mut was = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    let start = Instant::now();
    // SAFETY: rlimit structs of this test's own; the limit put back below.
    let r = unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut was), 0);
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &libc::rlimit { rlim_cur: 0, rlim_max: was.rlim_max }), 0);
        let r = link::writable_by(a.as_raw_fd(), soon(2000));
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &was), 0);
        r
    };
    let took = start.elapsed();
    assert_eq!(r.map_err(|e| e.raw_os_error()), Err(Some(libc::EINVAL)));
    assert!(took < Duration::from_millis(1000), "waited on a poll that failed: {took:?}");
}

/// A connect under way (`EINPROGRESS`) is waited on, and its `SO_ERROR`
/// said (Shady, round 2, P3-4). A Unix socket's connect never says it on
/// Linux; TCP's to this host does, every time (asked first, so this is a
/// test of that arm and not of nothing). It is waited on and made, and a
/// byte goes through; to a port nobody listens on, it is refused.
#[test]
fn a_connect_under_way_is_waited_on_and_its_error_said() {
    use std::io::Read as _;
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    fn v4(port: u16) -> libc::sockaddr_in {
        // SAFETY: plain data; all-zero is a valid sockaddr_in.
        let mut a: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        a.sin_family = libc::AF_INET as libc::sa_family_t;
        a.sin_port = port.to_be();
        a.sin_addr.s_addr = u32::from(Ipv4Addr::LOCALHOST).to_be();
        a
    }
    let len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let at = v4(l.local_addr().unwrap().port());
    // SAFETY: a socket of this test's own, checked, then owned; `at` is a
    // sockaddr_in of `len` bytes.
    let (said, probe) = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        assert!(fd >= 0, "socket: {}", std::io::Error::last_os_error());
        let fd = OwnedFd::from_raw_fd(fd);
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        assert!(flags >= 0 && libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) == 0);
        let r = libc::connect(fd.as_raw_fd(), (&raw const at).cast(), len);
        ((r, std::io::Error::last_os_error().raw_os_error()), fd)
    };
    assert_eq!(said, (-1, Some(libc::EINPROGRESS)), "this host's TCP connect isn't under way when it returns");
    // The probe held until it is accepted, so the accept can't wait on a
    // connect let go half made.
    drop(l.accept());
    drop(probe);
    let fd = link::connect_to(libc::AF_INET, &at, len, soon(3000)).unwrap();
    let (mut peer, _) = l.accept().unwrap();
    let mut s = TcpStream::from(fd);
    s.set_nonblocking(false).unwrap();
    s.write_all(b"x").unwrap();
    let mut one = [0u8; 1];
    peer.read_exact(&mut one).unwrap();
    assert_eq!(&one, b"x");
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
    let e = link::connect_to(libc::AF_INET, &v4(closed), len, soon(3000)).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::ConnectionRefused, "{e}");
}
