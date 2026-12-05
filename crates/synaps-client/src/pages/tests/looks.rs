//! Where the reader looks, and what it holds a socket to before it is used
//! (§7.2, R2b's gate): a wrong host, profile and socket; a peer that isn't
//! the user; no service on the far end; a cold restart; a stale forward;
//! and a remote window never reads a local service.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::model::Model;
use super::{Bench, daemon_of};
use crate::pages::drive::{Drive, Stepped};
use crate::pages::info::{Daemon, Info};
use crate::pages::link::{self, Link};
use crate::pages::reader::{Fate, Listing, Reader};
use crate::pages::{Via, candidate, socket_file};

static N: AtomicUsize = AtomicUsize::new(0);

/// A private folder of the test's own, short enough for a socket's path.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Tmp {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = PathBuf::from(format!("/tmp/sdp-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn the_daemon() -> Daemon {
    daemon_of(&Model::new())
}

#[test]
fn the_flag_then_a_local_daemons_own_then_the_environment() {
    let run = Path::new("/run/user/1000");
    let at = |p: &str, via| Some((PathBuf::from(p), via));
    // The flag first, whatever else there is.
    assert_eq!(candidate(true, run, None, Some("/f.sock"), Some("/e.sock")), at("/f.sock", Via::Flag));
    assert_eq!(candidate(false, run, Some("work"), Some(" /f.sock "), None), at("/f.sock", Via::Flag));
    // A daemon proven here: its run dir's, by profile; the environment is
    // never read.
    assert_eq!(candidate(true, run, None, None, Some("/e.sock")), at("/run/user/1000/synaps-pages.sock", Via::RunDir));
    assert_eq!(candidate(true, run, Some("work"), None, None), at("/run/user/1000/synaps-pages-work.sock", Via::RunDir));
    assert_eq!(candidate(true, run, Some(""), Some("  "), None), at("/run/user/1000/synaps-pages.sock", Via::RunDir));
    // A remote daemon: the forward, or nothing. Never this machine's own.
    assert_eq!(candidate(false, run, None, None, Some("/e.sock")), at("/e.sock", Via::Env));
    assert_eq!(candidate(false, run, Some("work"), None, None), None);
    assert_eq!(candidate(false, run, None, None, Some(" ")), None);
    assert_eq!(socket_file(run, Some("work")), PathBuf::from("/run/user/1000/synaps-pages-work.sock"));
}

#[test]
fn info_says_what_it_is_and_whom_it_serves() {
    let m = Model::new();
    let d = the_daemon();
    let good = m.info();
    let i = Info::check(&good, &d).unwrap();
    assert_eq!((i.store.as_str(), i.boot.as_str(), i.pid, i.profile.as_deref()), (m.store.as_str(), "b-1", m.pid, None));
    assert_eq!((i.limits.max_response_bytes, i.limits.changes_kept, i.limits.pages_max), (1 << 20, 256, 64));
    let with = |k: &str, v: Value| {
        let mut x = good.clone();
        x[k] = v;
        Info::check(&x, &d).unwrap_err()
    };
    // A wrong socket: another service, another protocol, or none said.
    assert!(with("service", json!("synaps-telemetry")).contains("not synaps-pages"));
    assert!(with("protocol", json!(2)).contains("protocol 2"));
    assert!(with("protocol", Value::Null).contains("protocol"));
    // A wrong host's daemon (another pid), or another profile's.
    assert!(with("daemon", json!({ "pid": 7 })).contains("pid 7"));
    assert!(with("profile", json!("work")).contains("work"));
    let mut named = d.clone();
    named.profile = Some("work".into());
    assert!(Info::check(&good, &named).unwrap_err().contains("work"));
    assert_eq!(Info::check(&with_profile(&good, json!("")), &d).map(|i| i.profile), Ok(None), "an empty profile is the default");
    // What the reader needs, there.
    for k in ["store", "boot"] {
        assert!(with(k, Value::Null).contains(k), "{k}");
    }
    let mut x = good.clone();
    x["limits"]["max_response_bytes"] = Value::Null;
    assert!(Info::check(&x, &d).unwrap_err().contains("max_response_bytes"));
}

fn with_profile(v: &Value, p: Value) -> Value {
    let mut x = v.clone();
    x["profile"] = p;
    x
}

/// A socket of the test's own: each connection's lines handed to `answer`,
/// its bytes counted.
struct Fake {
    got: Arc<Mutex<Vec<String>>>,
    accepted: Arc<AtomicUsize>,
}

fn fake(path: &Path, answer: impl Fn(&Value) -> Option<Value> + Send + Sync + 'static) -> Fake {
    let l = UnixListener::bind(path).unwrap();
    let got = Arc::new(Mutex::new(Vec::new()));
    let accepted = Arc::new(AtomicUsize::new(0));
    let (g, a) = (got.clone(), accepted.clone());
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(s) = s else { return };
            a.fetch_add(1, Ordering::SeqCst);
            let (g, answer) = (g.clone(), answer.clone());
            std::thread::spawn(move || {
                let mut w = s.try_clone().unwrap();
                for line in BufReader::new(s).lines() {
                    let Ok(line) = line else { return };
                    g.lock().unwrap().push(line.clone());
                    let req: Value = serde_json::from_str(&line).unwrap();
                    match answer(&req) {
                        Some(r) => {
                            if w.write_all(format!("{}\n", json!({ "id": req["id"], "result": r })).as_bytes()).is_err() {
                                return;
                            }
                        }
                        None => return,
                    }
                }
            });
        }
    });
    Fake { got, accepted }
}

fn by() -> Instant {
    Instant::now() + Duration::from_secs(3)
}

#[test]
fn a_socket_that_answers_as_the_lane_is_used() {
    let t = Tmp::new();
    let p = t.at("synaps-pages.sock");
    let info = Model::new().info();
    let _f = fake(&p, move |r| (r["method"] == "info").then(|| info.clone()));
    let l = Link::open(&p, &the_daemon(), link::uid(), by()).unwrap();
    assert_eq!(l.info.boot, "b-1");
}

#[test]
fn a_peer_that_isnt_the_user_is_refused_before_a_byte() {
    let t = Tmp::new();
    let p = t.at("synaps-pages.sock");
    let info = Model::new().info();
    let f = fake(&p, move |_| Some(info.clone()));
    let e = Link::open(&p, &the_daemon(), link::uid() + 1, by()).err().unwrap();
    assert!(e.why.contains("not this user"), "{e:?}");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(f.accepted.load(Ordering::SeqCst), 1);
    assert!(f.got.lock().unwrap().is_empty(), "a byte was sent to another user's socket");
}

/// Shady, round 2, P2-2: whose server it is, is asked of the connection
/// (`SO_PEERCRED`, `getpeereid`), never of the socket's path, which names
/// whatever is there now. Connected, the path removed: the connection's
/// own server is this user's still. A file put at the path: another uid
/// expected is refused still. And a descriptor that isn't a socket has no
/// peer to ask: refused, whoever owns the path.
#[test]
fn the_peer_is_the_connections_never_the_paths() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    let t = Tmp::new();
    let p = t.at("synaps-pages.sock");
    let _l = UnixListener::bind(&p).unwrap();
    let s = UnixStream::connect(&p).unwrap();
    std::fs::remove_file(&p).unwrap();
    assert_eq!(link::same_user(&s, &p, link::uid()), Ok(()), "the path gone, the connection's own server was refused");
    std::fs::write(&p, b"a file by the socket's name").unwrap();
    let e = link::same_user(&s, &p, link::uid() + 1).unwrap_err();
    assert!(e.contains("not this user"), "{e}");
    let (r, _w) = std::io::pipe().unwrap();
    let not_a_socket = UnixStream::from(OwnedFd::from(r));
    let e = link::same_user(&not_a_socket, &p, link::uid()).unwrap_err();
    assert!(e.starts_with("whose socket it is is unknown"), "{e}");
}

#[test]
fn a_wrong_socket_host_or_profile_is_not_used() {
    let t = Tmp::new();
    for (name, info) in [
        ("telemetry", json!({ "service": "synaps-telemetry", "protocol": 1, "version": "x", "daemon": { "pid": 4242 } })),
        ("host", with_daemon(Model::new().info(), json!({ "pid": 9 }))),
        ("profile", with_profile(&Model::new().info(), json!("work"))),
    ] {
        let p = t.at(&format!("{name}.sock"));
        let _f = fake(&p, move |_| Some(info.clone()));
        let e = Link::open(&p, &the_daemon(), link::uid(), by()).err().unwrap();
        assert!(!e.nothing_there, "{name}: {e:?}");
        assert!(
            e.why.contains(match name {
                "telemetry" => "not synaps-pages",
                "host" => "pid 9",
                _ => "work",
            }),
            "{name}: {e:?}"
        );
    }
}

fn with_daemon(mut v: Value, d: Value) -> Value {
    v["daemon"] = d;
    v
}

/// No service on the far end: no socket file; a stale forward's file with
/// no listener; a forward whose far end has no service (it takes the
/// connection and ends it); one that says nothing by the deadline.
#[test]
fn no_service_on_the_far_end_is_said_and_nothing_else_is_tried() {
    let t = Tmp::new();
    let d = the_daemon();
    let none = Link::open(&t.at("none.sock"), &d, link::uid(), by()).err().unwrap();
    assert!(none.nothing_there, "{none:?}");
    let stale = t.at("stale.sock");
    drop(UnixListener::bind(&stale).unwrap());
    assert!(stale.exists());
    let e = Link::open(&stale, &d, link::uid(), by()).err().unwrap();
    assert!(e.nothing_there, "a stale forward: {e:?}");
    let far = t.at("far.sock");
    let _f = fake(&far, |_| None);
    let e = Link::open(&far, &d, link::uid(), by()).err().unwrap();
    assert!(e.why.contains("closed"), "{e:?}");
    let silent = t.at("silent.sock");
    let l = UnixListener::bind(&silent).unwrap();
    let held = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 64];
        let _ = s.read(&mut b);
        std::thread::sleep(Duration::from_millis(700));
    });
    let start = Instant::now();
    let e = Link::open(&silent, &d, link::uid(), Instant::now() + Duration::from_millis(300)).err().unwrap();
    assert!(start.elapsed() < Duration::from_millis(650), "past its deadline: {:?}", start.elapsed());
    assert!(e.why.contains("in time"), "{e:?}");
    held.join().unwrap();
}

/// A remote window never reads a local service: with no forward there is
/// no candidate, though this machine's run dir has a live lane; and with a
/// dead forward the reader never turns to it.
#[test]
fn a_remote_window_never_reads_a_local_service() {
    let t = Tmp::new();
    let local = socket_file(&t.0, None);
    let info = Model::new().info();
    let f = fake(&local, move |_| Some(info.clone()));
    assert_eq!(candidate(false, &t.0, None, None, None), None);
    let forward = t.at("synaps-pages-avante.sock");
    drop(UnixListener::bind(&forward).unwrap());
    let (path, via) = candidate(false, &t.0, None, None, Some(forward.to_str().unwrap())).unwrap();
    assert_eq!((path.as_path(), via), (forward.as_path(), Via::Env));
    let mut d = Drive::new(path, the_daemon(), Reader::new(1000));
    for _ in 0..3 {
        let s = d.step(Duration::from_millis(10));
        assert!(matches!(s, Stepped::Failed(..) | Stepped::Idle), "{s:?}");
    }
    assert!(d.reader.why().is_some_and(|w| w.contains("avante")), "{:?}", d.reader.why());
    assert_eq!(f.accepted.load(Ordering::SeqCst), 0, "the local lane was read");
}

/// The reader over a real socket to the end: `info`, a walk, the wait
/// that settles it, and a parked wait.
#[test]
fn the_drive_walks_a_socket_and_settles() {
    let t = Tmp::new();
    let p = t.at("synaps-pages.sock");
    let m = Arc::new(Mutex::new(Model::new()));
    m.lock().unwrap().make("a");
    let mm = m.clone();
    let _f = fake(&p, move |r| {
        let mut m = mm.lock().unwrap();
        if r["method"] == "info" {
            return Some(m.info());
        }
        m.take(1, r["id"].as_u64().unwrap(), r["method"].as_str().unwrap(), r["params"].clone());
        // A parked wait: answered at its timeout, here at once.
        let line = m.answer(1).or_else(|| {
            m.time_out(1);
            m.answer(1)
        })?;
        let v: Value = serde_json::from_str(&line).unwrap();
        Some(v["result"].clone())
    });
    let mut d = Drive::new(p.clone(), the_daemon(), Reader::new(200));
    let mut steps = Vec::new();
    for _ in 0..8 {
        steps.push(d.step(Duration::from_millis(100)));
        if d.reader.index_state() == Listing::Settled {
            break;
        }
    }
    assert_eq!(d.reader.index_state(), Listing::Settled, "{steps:?} {:?}", d.reader.faults());
    assert_eq!(d.reader.index().len(), 1);
    assert!(matches!(steps[0], Stepped::Opened(1)), "{steps:?}");
}

/// A cold restart: the lane comes back under a new `boot`, for the daemon
/// that restarted (another pid). Until the window has that daemon's
/// `Welcome`, the new `info` serves another daemon and isn't used; the held
/// rows draw as last good, and nothing is said to be deleted. Once it has,
/// the same store's rows are kept until the new walk settles them.
#[test]
fn a_cold_restart_is_the_same_store_read_again() {
    let mut b = Bench::settled(&["a", "b"]);
    let a = b.m.inc("a");
    let gone = b.m.inc("b");
    b.drop_conn();
    b.m.restart("b-2");
    b.m.pid = 5151;
    b.m.delete("b");
    b.run_for(5_000);
    assert!(b.r.conn().is_none());
    assert!(b.r.why().is_some_and(|w| w.contains("pid 5151")), "{:?}", b.r.why());
    assert_eq!(b.ids(), ["a", "b"], "the held rows are last good");
    assert_eq!(b.r.fate(&gone), Fate::Listed(&b.r.index()[1]));
    b.daemon.pid = 5151;
    b.run_for(60_000);
    assert_eq!(b.r.conn().map(|(_, i)| i.boot.as_str()), Some("b-2"));
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.ids(), ["a"]);
    assert_eq!(b.r.fate(&gone), Fate::Deleted);
    assert!(matches!(b.r.fate(&a), Fate::Listed(_)));
}
