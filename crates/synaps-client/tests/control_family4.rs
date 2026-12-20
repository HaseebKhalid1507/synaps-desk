//! D2's trace family 4, the transport half (app-control DESIGN §6),
//! through the pinned relay and its CLI (`control_harness`): a duplicate
//! hello; a desk of another daemon's lifetime; desk ids sharing a prefix;
//! a peer that never reads. Each against the real desk (a `Desk` and its
//! `Lane`), which must keep its place and its answers throughout. The
//! temporal half (`rev` and `--if-rev`, R3-3's traces, two mutations
//! before a frame, a pane made anew, STOP's one turn with every queue
//! full) is the window's (`control_trace4_ui_tests`), with the real pump
//! (`control_pump_tests`). Two launchers on one host each get a folder of
//! their own, and each one's end cleans up only its own
//! (`scripts/synaps-desktop-remote-test.sh`, run by CI's `ci` job).

mod control_harness;

#[cfg(unix)]
mod unix {
    use std::os::fd::AsRawFd as _;

    use super::control_harness::relay::*;

    /// A desk's connection played by hand: `hello`, then `desk.hello` as
    /// `instance` of `daemon`.
    struct Hand {
        r: BufReader<UnixStream>,
        w: UnixStream,
    }

    impl Hand {
        /// Its connection, and the relay's answer to `desk.hello`.
        fn dial(sock: &Path, instance: DeskId, daemon: DaemonLife) -> (Hand, Value) {
            let s = UnixStream::connect(sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut h = Hand { r: BufReader::new(s.try_clone().unwrap()), w: s };
            h.send(&frame::request(0, Method::Hello, &json!({ "role": "desk", "protocol": 1 })));
            let hi = h.read().expect("hello's answer");
            assert!(hi.get("result").is_some(), "{hi}");
            let hello = DeskHello { instance, host: "hand".into(), version: "family-4".into(), daemon };
            h.send(&frame::request(1, Method::DeskHello, &hello));
            let answer = h.read().expect("desk.hello's answer");
            (h, answer)
        }

        fn send(&mut self, line: &str) {
            self.w.write_all(lf(line).as_bytes()).unwrap();
        }

        /// The next line; `None` once the relay closed it.
        fn read(&mut self) -> Option<Value> {
            let mut got = String::new();
            match self.r.read_line(&mut got) {
                Ok(0) => None,
                Ok(_) => Some(serde_json::from_str(&got).unwrap()),
                Err(e) => panic!("nothing from the relay: {e}"),
            }
        }
    }

    /// `ours`' id with its last half otherwise: the same first 16 hex.
    fn twin(ours: DeskId) -> DeskId {
        let hex = ours.hex();
        let mut b = [0u8; 16];
        for (i, x) in b.iter_mut().enumerate() {
            *x = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        for x in &mut b[8..] {
            *x ^= 0xff;
        }
        DeskId::mint(b)
    }

    /// The socket's peer has shut it both ways (`POLLHUP`), within
    /// `within`, with nothing read from it.
    fn hung_up(s: &UnixStream, within: Duration) -> bool {
        let by = Instant::now() + within;
        loop {
            let mut p = libc::pollfd { fd: s.as_raw_fd(), events: 0, revents: 0 };
            // SAFETY: one valid pollfd, for the call's length.
            let n = unsafe { libc::poll(&mut p, 1, 100) };
            if n > 0 && p.revents & libc::POLLHUP != 0 {
                return true;
            }
            if Instant::now() >= by {
                return false;
            }
        }
    }

    pub(super) fn family4(ext_bin: &Path, cli_bin: &Path) -> Vec<String> {
        let home = Home::new();
        daemon(&home);
        let cli = Cli { bin: cli_bin.into(), sock: home.sock(), home: home.dir.clone() };
        let mut run = Run { home, bins: (ext_bin.into(), cli_bin.into()), cli, lines: Vec::new() };
        let mut ext = Ext::start(&run.home, &run.bins.0);
        let mut ui = Ui::start(&run.home.sock(), 1);
        ui.ready();
        let g = ui.any();
        run.cli.routed(&mut ui, g);
        let ours = ui.me;
        let boot = ui.boot;
        // Ours answers each call, and keeps its place: the same relay, the
        // same connection.
        let still_ours = |r: &Run, ui: &mut Ui, what: &str| {
            let a = r.cli.attempt(ui, &["state"]);
            a.is("ok", what);
            assert_eq!(a.out["target"]["desk"], json!(ours), "{what}: {}", a.out);
            assert_eq!(ui.lane().status(), Status::Ready(boot.expect("a relay")), "{what}: ours kept its connection");
        };

        run.case("duplicate_hello", |r| {
            let (dup, answer) = Hand::dial(&r.home.sock(), ours, life());
            assert_eq!(answer["error"]["code"], json!("duplicate"), "{answer}");
            // The relay asks ours whether it's alive (`desk.seen`); it
            // answers in its turn, so it stays.
            still_ours(r, &mut ui, "after a duplicate hello");
            drop(dup);
        });

        run.case("wrong_daemon", |r| {
            let other = DaemonLife { boot_id: "0123456789abcdef".into(), generation: 1, pid: 1 };
            let (mut h, answer) = Hand::dial(&r.home.sock(), DeskId::mint([9; 16]), other);
            assert_eq!(answer["error"]["code"], json!("wrong_daemon"), "{answer}");
            assert!(h.read().is_none(), "closed");
            still_ours(r, &mut ui, "after another daemon's desk");
        });

        run.case("desk_ids_sharing_a_prefix", |r| {
            let twin = twin(ours);
            assert_eq!(twin.hex()[..16], ours.hex()[..16], "a shared prefix");
            let (mut h, answer) = Hand::dial(&r.home.sock(), twin, life());
            assert_eq!(answer["result"], json!({}), "{answer}");
            h.send(&frame::notification(Method::DeskSummary, &Summary { windows: vec![] }));
            let shared = &ours.hex()[..8];
            r.cli.attempt(&mut ui, &["--desk", shared, "state"]).is("ambiguous", "a prefix both share");
            let a = r.cli.attempt(&mut ui, &["--desk", &ours.hex()[..20], "state"]);
            a.is("ok", "a prefix only ours has");
            assert_eq!(a.out["target"]["desk"], json!(ours));
            // With no `--desk`: the only desk with an Any window.
            still_ours(r, &mut ui, "beside a twin with no Any window");
            drop(h);
        });

        run.case("a_peer_that_never_reads", |r| {
            // A CLI that asks and never reads: `info`, which the relay
            // answers itself, until it stops reading it (its answers held
            // at their bound, §5.3).
            let mut peer = idle(&r.home.sock());
            peer.set_nonblocking(true).unwrap();
            let ask = lf(&frame::request(7, Method::Info, &json!({})));
            let mut asked = 0usize;
            let mut stuck_since: Option<Instant> = None;
            let by = Instant::now() + Duration::from_secs(30);
            loop {
                match peer.write(ask.as_bytes()) {
                    Ok(n) => {
                        assert_eq!(n, ask.len(), "whole frames");
                        asked += 1;
                        stuck_since = None;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        let since = *stuck_since.get_or_insert_with(Instant::now);
                        if since.elapsed() >= Duration::from_secs(1) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("the relay closed the peer before it stopped reading it: {e} ({asked} asked)"),
                }
                assert!(Instant::now() < by, "the relay read every one of {asked}: no backpressure");
            }
            assert!(asked > 1_000, "stopped reading after {asked}");
            // Neither the relay nor ours is held up by it.
            for n in 0..3 {
                still_ours(r, &mut ui, &format!("beside a peer that never reads ({n})"));
            }
            // Not reading for NOT_READING_MS: the relay ends it.
            assert!(hung_up(&peer, Duration::from_secs(45)), "the relay never ended a peer that never reads");
            still_ours(r, &mut ui, "after it ended");
        });

        ext.stop(&run.home);
        ui.close();
        run.lines
    }
}

fn main() {
    #[cfg(unix)]
    let family: Option<control_harness::runner::Family> = Some(unix::family4);
    #[cfg(not(unix))]
    let family = None;
    control_harness::runner::main("control_family4", "family4", family);
}
