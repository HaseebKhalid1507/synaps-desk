//! `telemetry.rs`: where the socket is, what its `info` must say, the
//! wire (framing, ids, errors, deadlines, the 4 MiB cap), and a Usage load
//! over it, the fixtures served by a fake socket, against the same load
//! built straight from them, and over the HTTP dash.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::*;

#[test]
fn the_flag_then_a_local_daemons_own_then_the_environment() {
    let run = Path::new("/run/user/1000/synaps");
    let c = |local, profile, flag, env| candidate(local, run, profile, flag, env);
    if !cfg!(unix) {
        assert_eq!(c(true, None, Some("/x.sock"), None), None, "no socket off Unix");
        return;
    }
    assert_eq!(c(true, None, None, None), Some((run.join("synaps-telemetry.sock"), Via::RunDir)));
    assert_eq!(c(true, Some("work"), None, None), Some((run.join("synaps-telemetry-work.sock"), Via::RunDir)));
    assert_eq!(c(true, Some(""), None, None), Some((run.join("synaps-telemetry.sock"), Via::RunDir)), "\"\" is the default");
    // A local daemon's environment is never read (it is a remote's forward).
    assert_eq!(c(true, None, None, Some("/fwd.sock")), Some((run.join("synaps-telemetry.sock"), Via::RunDir)));
    assert_eq!(c(false, None, None, Some(" /fwd.sock ")), Some((PathBuf::from("/fwd.sock"), Via::Env)));
    assert_eq!(c(false, None, Some("/flag.sock"), Some("/fwd.sock")), Some((PathBuf::from("/flag.sock"), Via::Flag)));
    assert_eq!(c(true, None, Some("/flag.sock"), None), Some((PathBuf::from("/flag.sock"), Via::Flag)), "the flag wins locally too");
    assert_eq!(c(false, None, Some("  "), Some("")), None, "blank is none");
    assert_eq!(c(false, None, None, None), None);
    assert_eq!(Via::Env.describe(), "$SYNAPS_TELEMETRY_SOCKET");
}

fn hello_of(v: Value) -> Hello {
    serde_json::from_value(v).unwrap()
}

/// The checks on `info` before a socket is used: its service and
/// protocol; which daemon, by pid, profile and version; whether it writes.
#[test]
fn info_says_what_it_is_and_whom_it_serves() {
    let good = hello_of(
        json!({"service": "synaps-telemetry", "protocol": 1, "daemon": {"pid": 7, "profile": null, "daemon_version": "0.13.0"}, "config_set": "on", "later": {"field": 1}}),
    );
    assert_eq!(good.usable(), Ok(()), "a field it does not know is ignored");
    assert!(good.writes());
    assert_eq!(good.info(), Info { pid: 7, profile: None });
    assert_eq!(good.serving(Some("0.13.0")), Ok(Info { pid: 7, profile: None }));
    assert_eq!(good.serving(None), Ok(Info { pid: 7, profile: None }), "a Welcome with no version: not compared");
    assert_eq!(
        good.serving(Some("0.12.0")).unwrap_err(),
        "synaps-telemetry serves pid 7 (default) version 0.13.0, this daemon says 0.12.0"
    );
    let unsaid = hello_of(json!({"service": "synaps-telemetry", "protocol": 1, "daemon": {"pid": 7}}));
    assert_eq!(unsaid.serving(Some("0.12.0")), Ok(Info { pid: 7, profile: None }), "its version unsaid: not compared");
    assert!(!unsaid.writes(), "config_set unsaid: no writes");
    let mismatch = |v: Value| hello_of(v).usable().unwrap_err();
    assert_eq!(mismatch(json!({"service": "synaps-dash", "protocol": 1})), "not synaps-telemetry (service synaps-dash)");
    assert_eq!(mismatch(json!({"protocol": 1})), "not synaps-telemetry (no service)");
    assert_eq!(mismatch(json!({"service": "synaps-telemetry", "protocol": 2})), "synaps-telemetry protocol 2; this app speaks protocol 1");
    assert_eq!(mismatch(json!({"service": "synaps-telemetry", "protocol": "1"})), "synaps-telemetry did not say its protocol");
    assert_eq!(mismatch(json!({"service": "synaps-telemetry"})), "synaps-telemetry did not say its protocol");
    // A pid that is not one serves nothing.
    for pid in [json!(-1), json!(1.5), json!("7"), json!(u64::MAX)] {
        let h = hello_of(json!({"service": "synaps-telemetry", "protocol": 1, "daemon": {"pid": pid}}));
        assert_eq!(h.info().pid, 0, "{pid}");
        assert!(!h.info().serves(0, None));
    }
}

#[cfg(unix)]
mod wire {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::telemetry::fake::{self, Server};

    /// A socket answering each request line with `reply(request)` (raw
    /// bytes, newline and all), on each connection.
    fn raw(name: &str, reply: impl Fn(&Value) -> Vec<u8> + std::marker::Send + Sync + 'static) -> (PathBuf, impl Drop) {
        let (path, guard) = fake::nowhere(name);
        let l = UnixListener::bind(&path).unwrap();
        let reply = std::sync::Arc::new(reply);
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(conn) = conn else { return };
                let reply = reply.clone();
                std::thread::spawn(move || {
                    let mut r = std::io::BufReader::new(conn.try_clone().unwrap());
                    let mut w = conn;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        let req: Value = serde_json::from_str(&line).unwrap();
                        if w.write_all(&reply(&req)).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (path, guard)
    }

    fn hello_line(req: &Value) -> Vec<u8> {
        format!("{}\n", json!({"id": req["id"], "result": fake::hello(7, None, "0.13.0", "on")})).into_bytes()
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    /// One connection: `info` first, then each request a line of its own
    /// with its id, method and typed params (none: no `params`), its reply
    /// matched by id.
    #[test]
    fn requests_and_replies_one_line_each_in_order() {
        let s = Server::new("lines", fake::hello(7, None, "0.13.0", "on"), json!({}));
        let (mut link, hello) = Link::open(&s.path, soon()).unwrap();
        assert_eq!(hello.usable(), Ok(()));
        assert_eq!(hello.info(), Info { pid: 7, profile: None });
        let r = link.call("telemetry.spend", &[("bucket", "day".into()), ("group", "host".into()), ("from", 7.into())]).unwrap();
        assert_eq!(r, fake::section("telemetry.spend", &json!({"group": "host"})));
        link.call("config.get", &[]).unwrap();
        let asked = s.with(|s| s.asked.clone());
        assert_eq!(
            asked,
            vec![
                ("info".into(), Value::Null),
                ("telemetry.spend".into(), json!({"bucket": "day", "group": "host", "from": 7})),
                ("config.get".into(), Value::Null),
            ],
            "no params: none sent; `from` an integer"
        );
        assert_eq!(s.with(|s| s.conns), 1, "one connection");
    }

    /// A refusal is the server's answer, in its words (on one bounded
    /// line), and the connection goes on. Only this request's id, or an
    /// id-null error (the server refusing the connection's line), is an
    /// answer; any other reply, or an error without its code, is not, and
    /// the connection, out of step, asks nothing more (Shady #135 P3).
    #[test]
    fn errors_say_the_servers_words() {
        let (path, _g) = raw("errors", |req| {
            let id = req["id"].clone();
            let line = |v: Value| format!("{v}\n").into_bytes();
            let error = |code: &str, message: &str| line(json!({"id": id, "error": {"code": code, "message": message}}));
            match req["method"].as_str().unwrap() {
                "info" => hello_line(req),
                "telemetry.summary" => error("unavailable", "telemetry is starting"),
                "config.set" => error("config_set_off", "config.set is off"),
                "config.get" => {
                    format!("\r\n\n{}\r\n", json!({"id": null, "error": {"code": "overloaded", "message": "too many"}})).into_bytes()
                }
                "words" => error("conflict", "the lock\u{1b}[31m is held\nby SENTINEL_SECOND_LINE"),
                "long" => error("conflict", &"w".repeat(100_000)),
                "telemetry.cache" => line(json!({"id": 999, "result": {}})),
                "foreign.error" => line(json!({"id": 999, "error": {"code": "conflict", "message": "wrong request"}})),
                "string.id" => line(json!({"id": "2", "error": {"code": "conflict", "message": "x"}})),
                "no.id" => line(json!({"error": {"code": "conflict", "message": "x"}})),
                "foreign.both" => line(json!({"id": 999, "result": 1, "error": {"code": "x"}})),
                "null.result" => line(json!({"id": null, "result": 1})),
                "telemetry.agents" => line(json!({"id": id, "result": 1, "error": {}})),
                "no.code" => line(json!({"id": id, "error": {"message": "x"}})),
                "code.number" => line(json!({"id": id, "error": {"code": 7, "message": "x"}})),
                "code.words" => line(json!({"id": id, "error": {"code": "two words", "message": "x"}})),
                "message.object" => line(json!({"id": id, "error": {"code": "x", "message": {"a": 1}}})),
                _ => b"not json\n".to_vec(),
            }
        });
        let open = || Link::open(&path, soon()).unwrap().0;
        let mut l = open();
        assert_eq!(l.call("telemetry.summary", &[]), Err(Fail::Starting("telemetry is starting".into())), "unavailable: starting");
        let off = l.call("config.set", &[("key", "k".into()), ("value", Value::Null)]).unwrap_err();
        assert_eq!(off, Fail::Refused("config_set_off".into(), "config.set is off".into()));
        assert_eq!(off.to_string(), "config.set is off");
        assert!(!off.lost(), "a refusal is an answer");
        assert_eq!(
            l.call("config.get", &[]),
            Err(Fail::Refused("overloaded".into(), "too many".into())),
            "blank lines skipped; an id-null error is the server's refusal"
        );
        // Its words on one line, control characters as spaces, bounded.
        assert_eq!(l.call("words", &[]), Err(Fail::Refused("conflict".into(), "the lock [31m is held …".into())));
        let long = l.call("long", &[]).unwrap_err().to_string();
        assert!(long.chars().count() <= dash::SAID + 2 && long.ends_with(" …"), "{} chars", long.chars().count());
        assert_eq!(l.call("telemetry.summary", &[]), Err(Fail::Starting("telemetry is starting".into())), "still in step");
        for (m, why) in [
            ("telemetry.cache", "a reply to another request"),
            ("foreign.error", "a reply to another request"),
            ("string.id", "a reply to another request"),
            ("foreign.both", "a reply to another request"),
            ("no.id", "a reply without an id"),
            ("null.result", "an id-null reply that is not an error"),
            ("telemetry.agents", "a reply without exactly one of result and error"),
            ("no.code", "an error without its code"),
            ("code.number", "an error without its code"),
            ("code.words", "an error without its code"),
            ("message.object", "an error without its code"),
        ] {
            let mut l = open();
            let want = Err(Fail::Bad(format!("{m}: {why}")));
            assert_eq!(l.call(m, &[]), want, "{m}");
            assert_eq!(l.call("telemetry.summary", &[]), want, "{m}: out of step, nothing more asked");
        }
        let mut l = open();
        assert!(matches!(l.call("telemetry.heatmap", &[]), Err(Fail::Bad(e)) if e.starts_with("telemetry.heatmap: the reply is not JSON")));
    }

    /// A reply that does not decode is said by its class, never by what it
    /// held: `info` as a string, a number as a string (Shady #135 P3).
    #[test]
    fn a_reply_that_does_not_decode_never_says_what_it_held() {
        let (path, _g) = raw("decode", |req| {
            let v = match req["method"].as_str().unwrap() {
                "info" => json!({"id": req["id"], "result": "SENTINEL_PRIVATE_VALUE"}),
                _ => json!({"id": req["id"], "result": {"now": {"spend_today": "SENTINEL_PRIVATE_VALUE"}}}),
            };
            format!("{v}\n").into_bytes()
        });
        let err = find(&path, Via::Env).unwrap_err();
        assert!(!err.contains("SENTINEL"), "{err}");
        assert!(err.ends_with("info: the reply is not the shape this app reads"), "{err}");
        let s = Server::new("decode-field", fake::hello(7, None, "0.13.0", "off"), json!({}));
        let mut c = Channel::Socket(s.path.clone()).open(soon()).unwrap();
        c.call::<Value>("telemetry.summary", &[]).unwrap();
        let (path, _g2) = raw("decode-num", |req| {
            let v = match req["method"].as_str().unwrap() {
                "info" => json!({"id": req["id"], "result": fake::hello(7, None, "0.13.0", "off")}),
                _ => json!({"id": req["id"], "result": {"now": {"spend_today": "SENTINEL_PRIVATE_VALUE"}}}),
            };
            format!("{v}\n").into_bytes()
        });
        let mut c = Channel::Socket(path).open(soon()).unwrap();
        let e = c.call::<crate::usage::Summary>("telemetry.summary", &[]).unwrap_err().to_string();
        assert!(!e.contains("SENTINEL"), "{e}");
        assert!(e.ends_with("telemetry.summary: the reply is not the shape this app reads"), "{e}");
    }

    #[test]
    fn nothing_listening_or_a_close_is_unreachable_and_lost() {
        let (path, _g) = fake::nowhere("absent");
        let e = Link::open(&path, soon()).err().unwrap();
        assert!(matches!(&e, Fail::Unreachable(m) if m.contains("synaps-telemetry.sock: ") && m.contains("No such file")), "{e:?}");
        assert!(e.lost());
        // Accepted, the request read, then closed unanswered: an ssh
        // forward whose remote end is not there.
        let (path, _g) = fake::nowhere("closes");
        let l = UnixListener::bind(&path).unwrap();
        let h = std::thread::spawn(move || {
            let (conn, _) = l.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(conn).read_line(&mut line).unwrap();
            line
        });
        let e = Link::open(&path, soon()).err().unwrap();
        assert!(matches!(&e, Fail::Unreachable(m) if m.ends_with("synaps-telemetry.sock: closed before answering")), "{e:?}");
        assert_eq!(serde_json::from_str::<Value>(&h.join().unwrap()).unwrap(), json!({"id": 1, "method": "info"}), "info, first");
        // Its listener gone, the path left: refused. A find says it in one
        // line, the path once.
        let err = find(&path, Via::Env).unwrap_err();
        assert!(err.contains("synaps-telemetry.sock: Connection refused"), "{err}");
        assert_eq!(err.matches("synaps-telemetry.sock").count(), 1, "{err}");
    }

    /// A server that takes the connection and never answers costs one
    /// deadline: the connect queues on its backlog, the read meets `by`.
    #[test]
    fn a_stalled_socket_times_out_by_the_deadline() {
        let (path, _g) = fake::nowhere("stalls");
        let _l = UnixListener::bind(&path).unwrap();
        let t0 = Instant::now();
        let e = Link::open(&path, Instant::now() + Duration::from_millis(300)).err().unwrap();
        assert!(matches!(&e, Fail::Unreachable(m) if m.ends_with(": timed out")), "{e:?}");
        assert!(t0.elapsed() < Duration::from_millis(1500), "{:?}", t0.elapsed());
        // A deadline already past: nothing sent.
        let e = Link::open(&path, Instant::now()).err().unwrap();
        assert!(matches!(&e, Fail::Unreachable(m) if m.ends_with(": timed out")), "{e:?}");
    }

    /// A listener whose backlog is full and who never accepts (a wedged
    /// server): the connect itself ends by the deadline, as one already
    /// past does, nothing left behind. Red: a blocking connect, which waits
    /// for room in the backlog for as long as the listener lives.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_full_backlog_ends_by_the_deadline_in_the_connect() {
        use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
        use std::os::unix::ffi::OsStrExt as _;
        let (path, _g) = fake::nowhere("backlog");
        // SAFETY: plain data; all-zero is a valid sockaddr_un.
        let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (d, s) in addr.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
            *d = *s as libc::c_char;
        }
        let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
        let sock = |flags: libc::c_int| {
            // SAFETY: socket(2) with constant arguments; the descriptor is
            // owned at once.
            let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | flags, 0) };
            assert!(fd >= 0, "{}", std::io::Error::last_os_error());
            // SAFETY: a new descriptor no one else owns.
            unsafe { OwnedFd::from_raw_fd(fd) }
        };
        let l = sock(0);
        // SAFETY: `addr` is a sockaddr_un of `len` bytes; `l` is a socket.
        assert_eq!(unsafe { libc::bind(l.as_raw_fd(), (&raw const addr).cast(), len) }, 0);
        // SAFETY: a bound socket.
        assert_eq!(unsafe { libc::listen(l.as_raw_fd(), 1) }, 0);
        // Filled: nonblocking connects until one finds no room (EAGAIN).
        let mut queued = Vec::new();
        loop {
            let c = sock(libc::SOCK_NONBLOCK);
            // SAFETY: as for the bind.
            if unsafe { libc::connect(c.as_raw_fd(), (&raw const addr).cast(), len) } != 0 {
                assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(libc::EAGAIN), "the backlog full");
                break;
            }
            queued.push(c);
            assert!(queued.len() < 64, "a backlog of 1 holds a few");
        }
        let open = |by: Instant| {
            let (tx, rx) = std::sync::mpsc::channel();
            let p = path.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Link::open(&p, by).err());
            });
            rx
        };
        let t0 = Instant::now();
        let e = open(Instant::now() + Duration::from_millis(300))
            .recv_timeout(Duration::from_secs(3))
            .unwrap_or_else(|_| panic!("still in the connect after 3 s"))
            .expect("refused");
        assert!(matches!(&e, Fail::Unreachable(m) if m.ends_with("synaps-telemetry.sock: timed out")), "{e:?}");
        assert!(t0.elapsed() < Duration::from_millis(1500), "{:?}", t0.elapsed());
        // A deadline already past: not even a connect.
        let e = open(Instant::now())
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_else(|_| panic!("a deadline already past still connects"))
            .expect("refused");
        assert!(matches!(&e, Fail::Unreachable(m) if m.ends_with(": timed out")), "{e:?}");
        // The listener goes: a connect still blocked on it (red) ends.
        drop(l);
    }

    /// A reply line of up to 4 MiB is read, with `\n` or `\r\n`; one byte
    /// more is refused as it arrives, newline or not (no deadline waited
    /// for). The buffer never has room for more than the cap and a `\r\n`,
    /// whatever the reads' sizes, a read across the cap among them (Shady
    /// #135 P3).
    #[test]
    fn a_reply_over_4_mib_is_refused() {
        fn sized(req: &Value, len: usize, end: &str) -> Vec<u8> {
            let head = format!(r#"{{"id":{},"result":""#, req["id"]);
            let pad = len - head.len() - 2;
            format!("{head}{}\"}}{end}", "x".repeat(pad)).into_bytes()
        }
        let (path, _g) = raw("cap", |req| match req["method"].as_str().unwrap() {
            "info" => hello_line(req),
            "cap-1" => sized(req, MAX_REPLY - 1, "\n"),
            "cap-crlf" => sized(req, MAX_REPLY, "\r\n"),
            "cap-lf" => sized(req, MAX_REPLY, "\n"),
            "cap+1" => sized(req, MAX_REPLY + 1, "\n"),
            "cap+1-crlf" => sized(req, MAX_REPLY + 1, "\r\n"),
            // No newline, the connection left open: a full read past the cap.
            _ => vec![b'x'; MAX_REPLY + (64 << 10)],
        });
        let body = |m: &str| MAX_REPLY - r#"{"id":2,"result":""}"#.len() - usize::from(m == "cap-1");
        for m in ["cap-1", "cap-crlf", "cap-lf"] {
            let (mut l, _) = Link::open(&path, soon()).unwrap();
            let at = l.call(m, &[]).unwrap();
            assert_eq!(at.as_str().unwrap().len(), body(m), "{m}: read");
            assert!(l.peak() <= MAX_REPLY + 2, "{m}: room for {} bytes", l.peak());
        }
        for m in ["cap+1", "cap+1-crlf", "no-newline"] {
            let (mut l, _) = Link::open(&path, soon()).unwrap();
            let t0 = Instant::now();
            assert_eq!(l.call(m, &[]), Err(Fail::Bad("a reply over 4 MiB".into())), "{m}");
            assert!(t0.elapsed() < Duration::from_secs(2), "{m}: as it arrives, {:?}", t0.elapsed());
            assert!(l.peak() <= MAX_REPLY + 2, "{m}: room for {} bytes", l.peak());
        }
    }

    /// A socket that is not synaps-telemetry protocol 1 is refused as it
    /// opens, and lost (looked for again); a find says why.
    #[test]
    fn another_protocol_is_refused_before_anything_is_asked() {
        let mut h = fake::hello(7, None, "0.13.0", "on");
        h["protocol"] = json!(2);
        let s = Server::new("proto", h, json!({}));
        let e = Channel::Socket(s.path.clone()).open(soon()).err().unwrap();
        assert!(e.lost(), "{e:?}");
        assert!(e.to_string().ends_with("synaps-telemetry.sock: synaps-telemetry protocol 2; this app speaks protocol 1"), "{e}");
        assert_eq!(s.methods(), ["info"], "nothing else asked");
        let err = find(&s.path, Via::Flag).unwrap_err();
        assert!(err.ends_with("synaps-telemetry protocol 2; this app speaks protocol 1"), "{err}");
    }

    /// Usage over the socket: one connection, `info` and then the ten
    /// questions and each host's summary; the board is the one the
    /// fixtures give straight, for ALL and one host, all time and 30 days;
    /// today's spend the unfiltered summary's.
    #[test]
    fn a_usage_load_over_the_socket_is_the_fixtures_board() {
        use crate::usage::{Board, Range, Raw, Summary};
        let now = 1_794_654_869_189;
        let fixture = |h: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(format!("{}/fixtures/usage/{h}.json", env!("CARGO_MANIFEST_DIR"))).unwrap())
                .unwrap()
        };
        for (host, range) in [(None, Range::All), (Some("bella"), Range::All), (None, Range::D30), (Some("jade"), Range::D7)] {
            let s = Server::new(&format!("usage-{}", host.unwrap_or("all")), fake::hello(7, None, "0.13.0", "off"), json!({}));
            let (board, today) = crate::views::load_usage(&Channel::Socket(s.path.clone()), host, range, now, &[], soon()).unwrap();
            let mut raw = Raw::from_fixture(&fixture(host.unwrap_or("all"))).unwrap();
            // The chips' series is every host's, whatever the filter; so
            // is Budget's month.
            raw.spend_host = serde_json::from_value(fixture("all")["spend_host"].clone()).unwrap();
            raw.month = raw.spend_host.clone();
            let all: Summary = serde_json::from_value(fixture("all")["summary"].clone()).unwrap();
            if host.is_some() {
                raw.all_now = Some(all.now.clone());
            }
            let chips = ["avante", "bella", "jade"];
            for h in chips {
                let sum: Summary = serde_json::from_value(fixture(h)["summary"].clone()).unwrap();
                let n = &sum.now;
                raw.hosts_now.push(crate::usage::HostNow {
                    host: h.to_string(),
                    last: sum.all.last_ts,
                    live_sessions: n.live_sessions,
                    live_workers: n.live_workers,
                });
                raw.sources.push((h.to_string(), sum.all.last_ts));
            }
            let want = Board::build(&raw, host, range, now);
            assert_eq!(format!("{board:?}"), format!("{want:?}"), "{host:?} {range:?}");
            assert!(!board.cells.is_empty() && board.hosts == chips, "{host:?}: a board");
            assert_eq!(today, all.now.spend_today, "{host:?}: today's spend, every host's");
            assert_eq!(board.budget_burn, all.now.burn_rate_per_hour, "{host:?}: Budget's burn, every host's");
            assert_eq!(s.with(|s| s.conns), 1, "one connection");
            let methods = s.methods();
            let from = range.from(now);
            let mut want_methods = vec!["info".to_string()];
            want_methods.extend(crate::usage::queries(host, from).into_iter().map(|(_, m, _)| m.to_string()));
            want_methods.push("telemetry.spend".into());
            want_methods.extend(chips.iter().map(|_| "telemetry.summary".to_string()));
            if host.is_some() {
                want_methods.push("telemetry.summary".into());
            }
            assert_eq!(methods, want_methods);
            // Each question's params as `queries` has them, typed.
            let asked = s.with(|s| s.asked.clone());
            for (i, (_, m, p)) in crate::usage::queries(host, from).into_iter().enumerate() {
                let want = if p.is_empty() { Value::Null } else { Value::Object(p.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) };
                assert_eq!(asked[i + 1], (m.to_string(), want));
            }
            // Then Budget's month, every host's, from the 1st.
            let n = crate::usage::queries(host, from).len();
            assert_eq!(
                asked[n + 1],
                ("telemetry.spend".to_string(), json!({"bucket": "day", "group": "host", "from": 1_793_505_600_000i64}))
            );
        }
    }

    /// The same load over the HTTP dash (the fallback until every host runs
    /// the socket), the same fixtures served by path: the same board.
    #[test]
    fn the_http_dash_gives_the_same_board() {
        use crate::usage::Range;
        let now = 1_794_654_869_189;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for conn in l.incoming() {
                let Ok(conn) = conn else { return };
                let mut r = std::io::BufReader::new(conn.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                }
                // `/api/telemetry/<name>?k=v…` as the socket's method and params.
                let path = line.split_whitespace().nth(1).unwrap();
                let (name, query) =
                    path.trim_start_matches("/api/telemetry/").split_once('?').unwrap_or((path.trim_start_matches("/api/telemetry/"), ""));
                let params: serde_json::Map<String, Value> =
                    query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), Value::from(v))).collect();
                let body = fake::section(&format!("telemetry.{name}"), &Value::Object(params)).to_string();
                let mut w = conn;
                write!(w, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let dash = Channel::Dash(dash::Target::parse(&format!("http://127.0.0.1:{port}/?token=ab")).unwrap());
        for (host, range) in [(None, Range::All), (Some("bella"), Range::D30)] {
            let s = Server::new(&format!("parity-{}", host.unwrap_or("all")), fake::hello(7, None, "0.13.0", "off"), json!({}));
            let over_socket = crate::views::load_usage(&Channel::Socket(s.path.clone()), host, range, now, &[], soon()).unwrap();
            let over_http = crate::views::load_usage(&dash, host, range, now, &[], soon()).unwrap();
            assert_eq!(format!("{over_http:?}"), format!("{over_socket:?}"), "{host:?} {range:?}");
            assert_eq!(over_http.0.budget_burn, Some(97.6877), "{host:?}: Budget's burn, every host's, over HTTP too");
        }
    }

    /// Settings' calls over the socket: `config.get`, and `config.set`
    /// with its key and value (`None`: `null`), its answer the config
    /// after it.
    #[test]
    fn config_get_and_set_over_the_socket() {
        let s = Server::new("config", fake::hello(7, None, "0.13.0", "on"), json!({"bash_timeout": "120"}));
        let mut c = Channel::Socket(s.path.clone()).open(soon()).unwrap();
        assert_eq!(c.hello().map(Hello::writes), Some(true));
        assert_eq!(c.info(), Ok(Info { pid: 7, profile: None }));
        assert_eq!(c.config().unwrap().value("bash_timeout"), Some("120"));
        assert_eq!(c.config_set("bash_timeout", Some("300")).unwrap().value("bash_timeout"), Some("300"));
        assert_eq!(c.config_set("cache_ttl", None).unwrap().value("cache_ttl"), None);
        assert_eq!(s.sets(), [json!({"key": "bash_timeout", "value": "300"}), json!({"key": "cache_ttl", "value": null})]);
        assert_eq!(s.holds("bash_timeout"), json!("300"));
        s.with(|s| s.refuse = Some(("bad_params".into(), "bash_timeout: expected 1 to 3600".into())));
        assert_eq!(
            c.config_set("bash_timeout", Some("0")).unwrap_err(),
            Fail::Refused("bad_params".into(), "bash_timeout: expected 1 to 3600".into())
        );
        assert_eq!(s.methods(), ["info", "config.get", "config.set", "config.set", "config.set"], "one connection, info once");
    }

    /// This user, as a server is checked against.
    fn me() -> u32 {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }

    /// A server that is not this user is refused before a byte is sent:
    /// the connection taken, nothing asked on it.
    #[test]
    fn a_server_that_isnt_this_user_is_refused_before_a_byte() {
        let s = Server::new("not-us", fake::hello(7, None, "0.13.0", "on"), json!({}));
        let stream = connect_by(&s.path, soon()).unwrap();
        let e = Link::over(stream, &s.path, me() + 1, soon()).err().unwrap();
        let said = format!("synaps-telemetry.sock: served by uid {}, not this user (uid {}); refused", me(), me() + 1);
        assert!(matches!(&e, (Fail::Unreachable(m), false) if m.ends_with(&said)), "{e:?}");
        let t0 = Instant::now();
        while s.with(|s| s.conns) == 0 && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(s.with(|s| s.conns), 1, "the connection was made");
        assert_eq!(s.methods(), Vec::<String>::new(), "a byte was sent to another user's server");
    }

    /// Whose server it is, is asked of the connection (`SO_PEERCRED`,
    /// `getpeereid`), never of the socket's path, which names whatever is
    /// there now (Shady, R2b round 2, P2-2). Connected, the path removed:
    /// the connection's own server, this user, is used still.
    #[test]
    fn the_server_is_the_connections_never_the_paths() {
        let s = Server::new("path-gone", fake::hello(7, None, "0.13.0", "on"), json!({}));
        let stream = connect_by(&s.path, soon()).unwrap();
        std::fs::remove_file(&s.path).unwrap();
        let (mut link, hello) = Link::over(stream, &s.path, me(), soon()).unwrap();
        assert_eq!(hello.info(), Info { pid: 7, profile: None });
        link.call("config.get", &[]).unwrap();
        assert_eq!(s.methods(), ["info", "config.get"]);
    }

    /// The path this user's own live socket, the connection's peer not
    /// this user: refused, whoever owns the path. A socket never connected
    /// has a peer that is no user (`SO_PEERCRED` says uid -1; `getpeereid`
    /// has none to say), and a descriptor that is not a socket has no peer
    /// to ask.
    #[test]
    fn a_peer_that_isnt_this_user_is_refused_though_the_path_is_this_users() {
        use std::os::fd::{FromRawFd as _, OwnedFd};
        use std::os::unix::fs::MetadataExt as _;
        use std::os::unix::net::UnixStream;
        let s = Server::new("ours", fake::hello(7, None, "0.13.0", "on"), json!({}));
        assert_eq!(std::fs::metadata(&s.path).unwrap().uid(), me(), "the path is this user's");
        // SAFETY: no preconditions; the fd, checked, is owned from here.
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: a new socket's fd, open and owned by nothing else.
        let unconnected = UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) });
        let e = Link::over(unconnected, &s.path, me(), soon()).err().unwrap();
        let said = if cfg!(any(target_os = "linux", target_os = "android")) {
            format!("served by uid {}, not this user (uid {}); refused", u32::MAX, me())
        } else {
            "whose socket it is is unknown (".into()
        };
        assert!(matches!(&e, (Fail::Unreachable(m), false) if m.contains(&said)), "{e:?}");
        let (r, _w) = std::io::pipe().unwrap();
        let not_a_socket = UnixStream::from(OwnedFd::from(r));
        let e = Link::over(not_a_socket, &s.path, me(), soon()).err().unwrap();
        assert!(matches!(&e, (Fail::Unreachable(m), false) if m.contains("whose socket it is is unknown (")), "{e:?}");
        assert_eq!(s.with(|s| s.conns), 0, "the path's server was never asked");
    }

    /// A socket that is there but not to be had is not "nothing there", so
    /// no HTTP dash stands in for it ([`stands_in`]): a deadline already
    /// past, and a socket this user may not connect to (as another user's
    /// 0600 one is).
    #[test]
    fn a_socket_there_but_not_to_be_had_is_not_absent() {
        use std::os::unix::fs::PermissionsExt as _;
        let s = Server::new("not-had", fake::hello(7, None, "0.13.0", "on"), json!({}));
        let e = Link::open_at(&s.path, Instant::now()).err().unwrap();
        assert!(matches!(&e, (Fail::Unreachable(m), false) if m.ends_with(": timed out")), "{e:?}");
        if me() != 0 {
            std::fs::set_permissions(&s.path, std::fs::Permissions::from_mode(0o000)).unwrap();
            let u = seek(&s.path, Via::RunDir).unwrap_err();
            assert!(u.why.contains("Permission denied") && !u.absent, "{u:?}");
            assert!(!stands_in(Via::RunDir, &u, false), "{u:?}");
        }
        assert_eq!(s.with(|s| s.conns), 0);
    }
}

#[test]
fn a_method_and_its_params_as_the_dashs_path() {
    assert_eq!(dash_path("telemetry.summary", &[]), "/api/telemetry/summary");
    assert_eq!(
        dash_path("telemetry.sessions", &[("sort", "cost".into()), ("limit", 25.into()), ("host", "a b&c".into())]),
        "/api/telemetry/sessions?sort=cost&limit=25&host=a%20b%26c"
    );
}

/// The launcher's tunnel (`scripts/synaps-desktop-remote`), its `ssh` a
/// stand-in: an ssh that makes the daemon's forward and dies before the
/// others (the app never started, exit 1), an app that exits 23 (kept),
/// and a tunnel that dies while the app runs. On every exit every
/// forward's path is gone (Shady #135 P3: an ssh already dead stopped the
/// cleanup before them). The pages lane's forward (agent pages §7.2, R2b)
/// and app control's (its §1.3, D2) are carried through the whole life as
/// telemetry's is: named by profile at the host's end, forwarded on the
/// same `ssh`, waited for, given the app as `$SYNAPS_PAGES_SOCKET` and
/// `$SYNAPS_DESK_CONTROL_SOCKET`. All four local ends are in a folder of
/// the launch's own (0700, under the run dir; app control's §1.7, F12):
/// every exit removes that folder, and another launch's is never touched.
#[cfg(target_os = "linux")]
#[test]
fn the_launchers_tunnel_leaves_nothing_behind_on_any_exit() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/synaps-desktop-remote");
    let d = std::env::temp_dir().join(format!("sd-tel-launch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (bin, run) = (d.join("bin"), d.join("run"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&run).unwrap();
    let write = |name: &str, text: &str| {
        let p = bin.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    // `echo $HOME` answered; a `-N` tunnel binds its forwards' local ends
    // as $SSH_MODE says.
    write(
        "ssh",
        r#"#!/bin/bash
[[ " $* " == *" -N "* ]] || { echo /home/remote; exit 0; }
socks=(); prev=
for a in "$@"; do [ "$prev" = -L ] && socks+=("${a%%:*}"); prev=$a; done
mk() { python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$1"; }
printf '%s\n' "$@" > "$(dirname "$0")/ssh-args"
case "$SSH_MODE" in
  partial) mk "${socks[0]}"; exit 255 ;;
  dies) for s in "${socks[@]}"; do mk "$s"; done; sleep 0.5; exit 255 ;;
  *) for s in "${socks[@]}"; do mk "$s"; done; exec sleep 60 ;;
esac
"#,
    );
    let app = write(
        "app",
        r#"#!/bin/bash
echo "$SYNAPS_TELEMETRY_SOCKET $SYNAPS_PAGES_SOCKET $SYNAPS_DESK_CONTROL_SOCKET $* $(stat -c %a "$(dirname "$SYNAPS_PAGES_SOCKET")")" > "$(dirname "$0")/app-ran"
sleep "${APP_WAIT:-0}"
exit "${APP_STATUS:-0}"
"#,
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    // Another launch's folder, its forward live: never touched.
    let other = run.join("synaps-desktop-remote.OTHER1");
    std::fs::create_dir_all(&other).unwrap();
    let _held = std::os::unix::net::UnixListener::bind(other.join("daemon.sock")).unwrap();
    let launches = || {
        let mut v: Vec<String> = std::fs::read_dir(&run).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    };
    let launch = |mode: &str, wait: &str, status: &str, profile: Option<&str>| {
        let _ = std::fs::remove_file(bin.join("app-ran"));
        let mut c = Command::new("bash");
        c.arg(&script)
            .arg("h")
            .env("PATH", &path)
            .env("XDG_RUNTIME_DIR", &run)
            .env("SYNAPS_DESKTOP_BIN", &app)
            .env("SSH_MODE", mode)
            .env("APP_WAIT", wait)
            .env("APP_STATUS", status);
        match profile {
            Some(p) => c.env("SYNAPS_PROFILE", p),
            None => c.env_remove("SYNAPS_PROFILE"),
        };
        let out = c.output().unwrap();
        let said = std::fs::read_to_string(bin.join("app-ran")).ok();
        let args = std::fs::read_to_string(bin.join("ssh-args")).unwrap();
        (out, said, args)
    };
    // What the app was told: four paths in one folder of this launch's,
    // 0700, and the args.
    let told = |said: &str| -> (PathBuf, String) {
        let w: Vec<&str> = said.split_whitespace().collect();
        let folder = Path::new(w[0]).parent().unwrap().to_path_buf();
        assert_eq!(folder.parent(), Some(run.as_path()), "{said}");
        assert!(folder.file_name().unwrap().to_string_lossy().starts_with("synaps-desktop-remote."), "{said}");
        let at = |n: &str| folder.join(n).display().to_string();
        assert_eq!(
            w,
            [at("telemetry.sock"), at("pages.sock"), at("control.sock"), "--socket".into(), at("daemon.sock"), "700".into()],
            "{said}"
        );
        (folder.clone(), at("control.sock"))
    };
    for (mode, wait, status, want, ran) in [("partial", "0", "0", 1, false), ("", "0", "23", 23, true), ("dies", "1.5", "0", 0, true)] {
        let (out, said, args) = launch(mode, wait, status, None);
        let at = if mode.is_empty() { "app exits 23" } else { mode };
        assert_eq!(out.status.code(), Some(want), "{at}: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(said.is_some(), ran, "{at}: the app run");
        if let Some(said) = said {
            let (folder, control) = told(&said);
            for (local, remote) in [("pages", "synaps-pages"), ("telemetry", "synaps-telemetry"), ("daemon", "daemon")] {
                let f = format!("{}:/home/remote/.synaps-cli/run/{remote}.sock", folder.join(format!("{local}.sock")).display());
                assert!(args.lines().any(|a| a == f), "{at}: the {local} forward isn't on the tunnel: {args}");
            }
            let f = format!("{control}:/home/remote/.synaps-cli/run/synaps-desk-control.sock");
            assert!(args.lines().any(|a| a == f), "{at}: the control forward isn't on the tunnel: {args}");
        }
        assert_eq!(launches(), ["synaps-desktop-remote.OTHER1"], "{at}: this launch's folder gone, the other's kept");
        assert!(other.join("daemon.sock").exists(), "{at}");
    }
    // A profile's: the forwards name it at the host's end.
    let (out, said, args) = launch("", "0", "0", Some("work"));
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let (_, control) = told(&said.unwrap());
    assert!(args.lines().any(|a| a == format!("{control}:/home/remote/.synaps-cli/run/synaps-desk-control-work.sock")), "{args}");
    assert!(args.lines().any(|a| a.ends_with(":/home/remote/.synaps-cli/run/synaps-pages-work.sock")), "{args}");
    assert_eq!(launches(), ["synaps-desktop-remote.OTHER1"]);
    let _ = std::fs::remove_dir_all(&d);
}
