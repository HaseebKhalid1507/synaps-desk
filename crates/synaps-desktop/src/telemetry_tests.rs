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
    /// bytes, newline and all), on one connection.
    fn raw(name: &str, reply: impl Fn(&Value) -> Vec<u8> + std::marker::Send + 'static) -> (PathBuf, impl Drop) {
        let (path, guard) = fake::nowhere(name);
        let l = UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let Ok((conn, _)) = l.accept() else { return };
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

    #[test]
    fn errors_say_the_servers_words() {
        let (path, _g) = raw("errors", |req| {
            let error = |code: &str, message: &str| format!("{}\n", json!({"id": req["id"], "error": {"code": code, "message": message}}));
            match req["method"].as_str().unwrap() {
                "info" => hello_line(req),
                "telemetry.summary" => error("unavailable", "telemetry is starting").into_bytes(),
                "config.set" => error("config_set_off", "config.set is off").into_bytes(),
                "config.get" => {
                    format!("\r\n\n{}\r\n", json!({"id": null, "error": {"code": "overloaded", "message": "too many"}})).into_bytes()
                }
                "telemetry.cache" => format!("{}\n", json!({"id": 999, "result": {}})).into_bytes(),
                "telemetry.agents" => format!("{}\n", json!({"id": req["id"], "result": 1, "error": {}})).into_bytes(),
                _ => b"not json\n".to_vec(),
            }
        });
        let (mut l, _) = Link::open(&path, soon()).unwrap();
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
        assert_eq!(l.call("telemetry.cache", &[]), Err(Fail::Bad("telemetry.cache: a reply to another request".into())));
        assert_eq!(
            l.call("telemetry.agents", &[]),
            Err(Fail::Bad("telemetry.agents: a reply without exactly one of result and error".into()))
        );
        assert!(matches!(l.call("telemetry.heatmap", &[]), Err(Fail::Bad(e)) if e.starts_with("telemetry.heatmap: the reply is not JSON")));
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

    /// A reply line of 4 MiB is read; one byte more is refused, as it
    /// arrives (never held past the cap plus a `\r`).
    #[test]
    fn a_reply_over_4_mib_is_refused() {
        fn sized(req: &Value, len: usize, end: &str) -> Vec<u8> {
            let head = format!(r#"{{"id":{},"result":""#, req["id"]);
            let pad = len - head.len() - 2;
            format!("{head}{}\"}}{end}", "x".repeat(pad)).into_bytes()
        }
        let (path, _g) = raw("cap", |req| match req["method"].as_str().unwrap() {
            "info" => hello_line(req),
            "telemetry.summary" => sized(req, MAX_REPLY, "\r\n"),
            _ => sized(req, MAX_REPLY + 1, "\n"),
        });
        let (mut l, _) = Link::open(&path, soon()).unwrap();
        let at = l.call("telemetry.summary", &[]).unwrap();
        assert_eq!(at.as_str().unwrap().len(), MAX_REPLY - r#"{"id":2,"result":""}"#.len(), "exactly the cap, with a \\r: read");
        assert_eq!(l.call("telemetry.latency", &[]), Err(Fail::Bad("a reply over 4 MiB".into())));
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
            // The chips' series is every host's, whatever the filter.
            raw.spend_host = serde_json::from_value(fixture("all")["spend_host"].clone()).unwrap();
            let chips = ["avante", "bella", "jade"];
            for h in chips {
                let sum: Summary = serde_json::from_value(fixture(h)["summary"].clone()).unwrap();
                raw.sources.push((h.to_string(), sum.all.last_ts));
            }
            let want = Board::build(&raw, host, range, now);
            assert_eq!(format!("{board:?}"), format!("{want:?}"), "{host:?} {range:?}");
            assert!(!board.cells.is_empty() && board.hosts == chips, "{host:?}: a board");
            let all: Summary = serde_json::from_value(fixture("all")["summary"].clone()).unwrap();
            assert_eq!(today, all.now.spend_today, "{host:?}: today's spend, every host's");
            assert_eq!(s.with(|s| s.conns), 1, "one connection");
            let methods = s.methods();
            let from = range.from(now);
            let mut want_methods = vec!["info".to_string()];
            want_methods.extend(crate::usage::queries(host, from).into_iter().map(|(_, m, _)| m.to_string()));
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
}

#[test]
fn a_method_and_its_params_as_the_dashs_path() {
    assert_eq!(dash_path("telemetry.summary", &[]), "/api/telemetry/summary");
    assert_eq!(
        dash_path("telemetry.sessions", &[("sort", "cost".into()), ("limit", 25.into()), ("host", "a b&c".into())]),
        "/api/telemetry/sessions?sort=cost&limit=25&host=a%20b%26c"
    );
}
