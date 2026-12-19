//! D2's trace family 1 (app-control DESIGN §6): retry and routing, through
//! the pinned relay (`cards-ext`, built from the commit the desk's
//! `cards-spec` pin names) and its CLI, every attempt a separate
//! `synaps-desk` process. The desk is this crate's own: a [`Desk`] and its
//! [`Lane`] dialing the relay's socket, the UI thread played here one turn
//! at a time, with the app's handler standing in as [`Win`]: it counts what
//! runs, commits and refuses as each case tells it.
//!
//! The two binaries are named by `DESK_PINNED_CARDS_BIN` (the folder that
//! holds both). Without it the family is reported skipped, by name and
//! reason, and never counted as passed; run by its name without it, it
//! fails. CI's `control traces` job builds them from the pin and runs it.
//!
//! The daemon and the host are played as E1 plays them (`pages_e1.rs`): a
//! home of its own, the registration record and the pinned daemon's
//! `welcome` (its `boot_id` the desk's daemon lifetime), and `cards-ext` as
//! this process's child with `control` on. A relay reload is that child
//! ended and started again.
//!
//! Every case asserts §3.6's exact code, in the CLI's JSON and as its exit
//! (`Code::exit`), and at most one commit per id; the run ends by checking
//! that over every id the desks ran. Not here, because no entry waits past
//! its turn before D2b's G4 waits: a join while Waiting, and two waiters
//! (one disconnecting, one out of time).

#[cfg(unix)]
mod unix {
    use std::collections::{BTreeMap, HashMap};
    use std::fs;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
    use std::time::{Duration, Instant};

    use cards_spec::control::frame::{self, DaemonLife, DeskHello, EntryState, Failure, Held, Method, Seen, Summary};
    use cards_spec::control::{Code, DeskId, Fault, GrantId, HORIZON_MS, PaneId, RelayBoot, Why, WindowId};
    use serde_json::{Value, json};
    use synaps_client::control::lane::{Config, Lane, Status, TO_DESK_MAX};
    use synaps_client::control::table::{Ids, Receipt};
    use synaps_client::control::{Desk, Fences, Known, Ran, Reads, ToDesk};

    /// The pinned daemon's `boot_id` (`tests/fixtures/pages/welcome.json`).
    const BOOT_ID: &str = "63abd944d0dc4b25";

    fn life() -> DaemonLife {
        DaemonLife { boot_id: BOOT_ID.into(), generation: 1, pid: std::process::id() }
    }

    fn w1() -> WindowId {
        WindowId::new(1).unwrap()
    }

    /// A bounded wait: `done` checked until it holds or `within` is spent,
    /// for what has no event to wait on (a file appearing).
    fn within<T>(within: Duration, what: &str, mut done: impl FnMut() -> Option<T>) -> T {
        let by = Instant::now() + within;
        loop {
            if let Some(v) = done() {
                return v;
            }
            assert!(Instant::now() < by, "{what}: not within {within:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    // ── a home, the daemon and the host ─────────────────────────────────

    struct Home {
        dir: PathBuf,
    }

    impl Home {
        fn new() -> Home {
            let dir = PathBuf::from(format!("/tmp/sdf1-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let h = Home { dir };
            for d in [h.run(), h.dir.join(".synaps-cli/plugins/cards"), h.dir.join("xdg")] {
                fs::create_dir_all(&d).unwrap();
            }
            fs::set_permissions(h.run(), fs::Permissions::from_mode(0o700)).unwrap();
            h
        }

        fn run(&self) -> PathBuf {
            self.dir.join(".synaps-cli/run")
        }

        fn sock(&self) -> PathBuf {
            self.run().join("synaps-desk-control.sock")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                let _ = fs::remove_dir_all(&self.dir);
            }
        }
    }

    /// The registration record, and `daemon.sock` answering each `hello`
    /// with the pinned daemon's `welcome`, as this process.
    fn daemon(home: &Home) {
        let me = std::process::id();
        let sock = home.run().join("daemon.sock");
        let rec = json!({
            "pid": me, "protocol_version": 3, "daemon_version": "0.13.0", "profile": null,
            "started_at": "2026-12-04T15:27:42.518409509Z", "socket": sock, "exe": "/usr/bin/synaps", "generation": 1,
        });
        let tmp = home.run().join(".daemon.json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&rec).unwrap()).unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&tmp, home.run().join("daemon.json")).unwrap();
        let raw = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pages/welcome.json")).unwrap();
        let w: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(w["boot_id"], BOOT_ID);
        let theirs = w["pid"].as_u64().unwrap();
        let mut w = raw.trim_end().replacen(&format!("\"pid\":{theirs}"), &format!("\"pid\":{me}"), 1);
        w.push('\n');
        let l = UnixListener::bind(&sock).unwrap();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let w = w.clone();
                std::thread::spawn(move || {
                    let mut line = String::new();
                    let _ = BufReader::new(&s).read_line(&mut line);
                    let _ = s.write_all(w.as_bytes());
                });
            }
        });
    }

    /// `cards-ext`, the relay's process.
    struct Ext {
        child: Child,
        stdin: Option<ChildStdin>,
        stdout: BufReader<ChildStdout>,
    }

    impl Ext {
        /// In a cleared environment with the host's variables, `initialize`d
        /// with `control` on; its control socket bound.
        fn start(home: &Home, exe: &Path) -> Ext {
            let _ = fs::remove_file(home.sock());
            let mut cmd = Command::new(exe);
            cmd.env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("LANG", "C.UTF-8").env("TERM", "dumb");
            cmd.env("XDG_RUNTIME_DIR", home.dir.join("xdg")).env("HOME", &home.dir);
            let mut child =
                cmd.current_dir(&home.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
            let stdin = child.stdin.take();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            let mut e = Ext { child, stdin, stdout };
            let plugin = home.dir.join(".synaps-cli/plugins/cards");
            let r = e.request(
                "initialize",
                json!({
                    "synaps_version": "0.13.0", "extension_protocol_version": 1, "plugin_id": "cards", "plugin_root": plugin,
                    "config": { "control": true }, "features": [],
                }),
            );
            assert!(r.get("result").is_some(), "initialize: {r}");
            within(Duration::from_secs(15), "the control socket bound", || home.sock().exists().then_some(()));
            e
        }

        fn request(&mut self, method: &str, params: Value) -> Value {
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
            let stdin = self.stdin.as_mut().unwrap();
            write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            stdin.flush().unwrap();
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert!(self.stdout.read_line(&mut line).unwrap() > 0, "cards-ext closed its output");
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    len = n.parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            self.stdout.read_exact(&mut body).unwrap();
            serde_json::from_slice(&body).unwrap()
        }

        /// The end of its input, as a reload ends it: it exits, and its
        /// socket goes.
        fn stop(&mut self, home: &Home) {
            drop(self.stdin.take());
            within(Duration::from_secs(10), "cards-ext exited at the end of its input", || self.child.try_wait().unwrap());
            within(Duration::from_secs(5), "the control socket gone", || (!home.sock().exists()).then_some(()));
        }
    }

    impl Drop for Ext {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    // ── the desk, its UI thread played here ─────────────────────────────

    /// The app's handler, standing in: every id it ran, the ones it
    /// committed, and what it refuses.
    #[derive(Default)]
    struct Win {
        rev: u64,
        ran: Vec<String>,
        committed: Vec<String>,
        refuse: HashMap<String, Failure>,
        /// Refuse every verb not named in `refuse` `busy: gesture`.
        busy: bool,
    }

    impl Reads for Win {
        fn known(&self, cmd: &str) -> Known {
            match cmd {
                "pane.split" | "pane.close" | "panel.set" | "scroll.to" => Known::Agent,
                _ => Known::Unknown,
            }
        }

        fn rev(&mut self, _: WindowId) -> u64 {
            self.rev
        }

        fn state(&self, _: WindowId, _: &serde_json::Map<String, Value>) -> Result<Value, Failure> {
            Ok(json!({ "panes": [] }))
        }

        fn commands(&self, _: WindowId, _: bool) -> Value {
            json!({ "commands": [] })
        }

        fn verbatim(&self, _: &str, _: &str, _: &str) -> bool {
            true
        }

        fn run(&mut self, _: WindowId, _: GrantId, call: &frame::DeskCall) -> Ran {
            let id = call.request_id.as_str().to_string();
            self.ran.push(id.clone());
            if let Some(f) = self.refuse.get(&id) {
                return Ran::Refused(f.clone());
            }
            if self.busy {
                return Ran::Refused(Failure::new(Fault::with(Code::Busy, Why::Gesture), "a drag is under way"));
            }
            self.rev += 1;
            self.committed.push(id);
            Ran::Committed(Receipt {
                rev: self.rev,
                target: Ids::new(PaneId::new(1), None),
                ids: Ids::new(PaneId::new(self.rev + 1), None),
            })
        }
    }

    /// One desk process: its instance, its control state and its lane.
    struct Ui {
        me: DeskId,
        desk: Desk,
        lane: Option<Lane>,
        rx: Receiver<ToDesk>,
        win: Win,
        grants: u8,
        /// The relay it last reached.
        boot: Option<RelayBoot>,
    }

    impl Ui {
        fn start(sock: &Path, seed: u8) -> Ui {
            let me = DeskId::mint([seed; 16]);
            let desk = Desk::new(me, life(), Arc::new(Fences::new()), Instant::now());
            let (tx, rx) = sync_channel(TO_DESK_MAX);
            let hello = DeskHello { instance: me, host: "desk".into(), version: "family-1".into(), daemon: life() };
            let mut cfg = Config::new(sock.into(), synaps_client::peer::uid(), hello, Arc::new(|| {}));
            cfg.redial = (Duration::from_millis(50), Duration::from_millis(200));
            let summary = desk.summary(&[(w1(), Vec::new())]);
            let lane = Lane::start(cfg, desk.fences().clone(), summary, tx).unwrap();
            Ui { me, desk, lane: Some(lane), rx, win: Win::default(), grants: seed.wrapping_mul(16), boot: None }
        }

        fn lane(&self) -> &Lane {
            self.lane.as_ref().expect("the lane")
        }

        fn publish(&self) {
            self.lane().summary(self.desk.summary(&[(w1(), Vec::new())]));
        }

        /// The user switches Any on: a new grant.
        fn any(&mut self) -> GrantId {
            self.grants = self.grants.wrapping_add(1);
            let g = self.desk.enable(w1(), [self.grants; 8]).unwrap();
            self.publish();
            g
        }

        fn stop(&mut self) {
            self.desk.stop();
            self.publish();
        }

        /// One message, in one UI turn.
        fn turn(&mut self, msg: ToDesk) {
            if let Some(r) = self.desk.turn(Instant::now(), msg, &mut self.win) {
                self.lane().reply(r);
            }
        }

        /// A turn for the next message, if one comes within `wait`.
        fn pump(&mut self, wait: Duration) {
            match self.rx.recv_timeout(wait) {
                Ok(m) => self.turn(m),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => panic!("the lane's thread is gone"),
            }
        }

        /// Turns for whatever comes until `t`: a UI busy until then.
        fn busy_until(&mut self, t: Instant) {
            while let Some(left) = t.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
                self.pump(left);
            }
        }

        /// The next `desk.call`, not yet taken: the UI hasn't reached it.
        /// Other messages are turned meanwhile.
        fn next_call(&mut self, within: Duration) -> ToDesk {
            let by = Instant::now() + within;
            loop {
                let left = by.checked_duration_since(Instant::now()).expect("no desk.call came");
                match self.rx.recv_timeout(left) {
                    Ok(m @ ToDesk::Call { .. }) => return m,
                    Ok(m) => self.turn(m),
                    Err(e) => panic!("no desk.call came: {e:?}"),
                }
            }
        }

        /// Through the handshake with a relay other than the last one it
        /// reached: the first, or the one a reload started.
        fn ready(&mut self) {
            let by = Instant::now() + Duration::from_secs(15);
            loop {
                if let Status::Ready(b) = self.lane().status()
                    && Some(b) != self.boot
                {
                    self.boot = Some(b);
                    return;
                }
                assert!(Instant::now() < by, "the desk never reached the relay: {:?}", self.lane().status());
                self.pump(Duration::from_millis(10));
            }
        }

        /// The desk process ends.
        fn close(mut self) {
            if let Some(l) = self.lane.take() {
                l.close();
            }
        }
    }

    // ── the CLI ─────────────────────────────────────────────────────────

    /// One `synaps-desk` process's answer.
    struct Attempt {
        exit: i32,
        out: Value,
    }

    impl Attempt {
        /// `ok`, or the error's code with its reason (`why`, or `detail` for
        /// `unknown_outcome`).
        fn said(&self) -> String {
            if self.out["ok"] == true {
                return "ok".into();
            }
            let e = &self.out["error"];
            let code = e["code"].as_str().unwrap_or("?").to_string();
            match e["why"].as_str().or(e["detail"].as_str()) {
                Some(w) => format!("{code}: {w}"),
                None => code,
            }
        }

        /// The answer is `want`, and the exit is its code's (§3.5).
        fn is(&self, want: &str, what: &str) -> &Self {
            assert_eq!(self.said(), want, "{what}: {}", self.out);
            let exit = match want {
                "ok" => 0,
                w => i32::from(Code::parse(w.split(':').next().unwrap()).expect("a code").exit()),
            };
            assert_eq!(self.exit, exit, "{what}: {want}'s exit, {}", self.out);
            self
        }

        /// The relay refused it before any desk saw it: no desk named.
        fn desk_named(&self) -> bool {
            self.out["target"]["desk"].is_string()
        }

        fn rid(&self) -> String {
            self.out["request_id"].as_str().expect("an id").to_string()
        }
    }

    struct Cli {
        bin: PathBuf,
        sock: PathBuf,
        home: PathBuf,
    }

    impl Cli {
        fn spawn(&self, args: &[&str]) -> Child {
            let mut c = Command::new(&self.bin);
            c.env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("HOME", &self.home);
            c.env("SYNAPS_DESK_CONTROL_SOCKET", &self.sock);
            c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap()
        }

        /// `synaps-desk request-id`: one id, for resending across processes.
        fn mint(&self) -> String {
            let out = Command::new(&self.bin).arg("request-id").env_clear().env("HOME", &self.home).output().unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        }

        /// A process run to its end, the desk taking its turns meanwhile.
        fn attempt(&self, ui: &mut Ui, args: &[&str]) -> Attempt {
            let c = self.spawn(args);
            ended(ui, c)
        }

        /// `state` until the relay routes it under `g`: the summary with
        /// `g` has landed, so `g` is stamped (§3.6's birth rule) and an id
        /// minted from now is born under it.
        fn routed(&self, ui: &mut Ui, g: GrantId) {
            let by = Instant::now() + Duration::from_secs(10);
            loop {
                let a = self.attempt(ui, &["state"]);
                if a.out["ok"] == true && a.out["grant"] == json!(g) {
                    return;
                }
                assert!(Instant::now() < by, "the relay never routed under {g}: {}", a.out);
            }
        }
    }

    /// `c` run to its end (at most 20 s), the desk taking its turns.
    fn ended(ui: &mut Ui, mut c: Child) -> Attempt {
        let by = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = c.try_wait().unwrap() {
                let mut s = String::new();
                c.stdout.take().unwrap().read_to_string(&mut s).unwrap();
                let out = serde_json::from_str(s.trim()).unwrap_or_else(|e| panic!("not JSON ({e}): {s:?}"));
                return Attempt { exit: status.code().expect("an exit"), out };
            }
            assert!(Instant::now() < by, "synaps-desk never ended");
            ui.pump(Duration::from_millis(5));
        }
    }

    // ── a desk played by hand ───────────────────────────────────────────

    /// A second desk that says it holds every id it is asked of: two real
    /// desks can't both hold one (§3.6's claim), so only a played one shows
    /// the relay's `several_desks`.
    struct Played {
        s: UnixStream,
        id: DeskId,
    }

    impl Played {
        fn dial(sock: &Path, seed: u8) -> Played {
            let id = DeskId::mint([seed; 16]);
            let s = UnixStream::connect(sock).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s.try_clone().unwrap();
            let line = |w: &mut UnixStream, r: &mut BufReader<UnixStream>, l: String| {
                w.write_all(lf(&l).as_bytes()).unwrap();
                let mut got = String::new();
                r.read_line(&mut got).unwrap();
                serde_json::from_str::<Value>(&got).unwrap()
            };
            let hi = line(&mut w, &mut r, frame::request(0, Method::Hello, &json!({ "role": "desk", "protocol": 1 })));
            assert!(hi.get("result").is_some(), "{hi}");
            let hello = DeskHello { instance: id, host: "played".into(), version: "family-1".into(), daemon: life() };
            let ok = line(&mut w, &mut r, frame::request(1, Method::DeskHello, &hello));
            assert_eq!(ok["result"], json!({}), "{ok}");
            w.write_all(lf(&frame::notification(Method::DeskSummary, &Summary { windows: vec![] })).as_bytes()).unwrap();
            let grant = GrantId::mint([seed; 8]);
            std::thread::spawn(move || {
                for l in r.lines() {
                    let Ok(l) = l else { return };
                    let Ok(v) = serde_json::from_str::<Value>(&l) else { return };
                    if v["method"] == "desk.seen" {
                        let held = Seen { state: Some(Held { is: EntryState::Committed, window: w1(), grant }) };
                        let answer = frame::reply(v["id"].as_u64().unwrap(), Ok(&held));
                        if w.write_all(lf(&answer).as_bytes()).is_err() {
                            return;
                        }
                    }
                }
            });
            Played { s, id }
        }
    }

    impl Drop for Played {
        fn drop(&mut self) {
            let _ = self.s.shutdown(std::net::Shutdown::Both);
        }
    }

    /// One frame's line, ending in its one newline.
    fn lf(frame: &str) -> String {
        format!("{}\n", frame.trim_end())
    }

    /// A CLI connection through its `hello`, held open.
    fn idle(sock: &Path) -> UnixStream {
        let mut s = UnixStream::connect(sock).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(lf(&frame::request(0, Method::Hello, &json!({ "role": "cli", "protocol": 1 }))).as_bytes()).unwrap();
        let mut got = String::new();
        BufReader::new(s.try_clone().unwrap()).read_line(&mut got).unwrap();
        assert!(got.contains("relay_boot"), "{got}");
        s
    }

    /// `--desk`'s selector for `d`: its first 8 hex.
    fn short(d: DeskId) -> String {
        d.hex()[..8].to_string()
    }

    // ── the run ─────────────────────────────────────────────────────────

    struct Run {
        home: Home,
        bins: (PathBuf, PathBuf),
        cli: Cli,
        lines: Vec<String>,
    }

    impl Run {
        fn case(&mut self, name: &str, f: impl FnOnce(&mut Run)) {
            f(self);
            self.lines.push(format!("case {name} ... ok"));
            println!("case {name} ... ok");
        }
    }

    /// The split every case runs, `args` before it.
    fn split<'a>(args: &[&'a str]) -> Vec<&'a str> {
        let mut v = args.to_vec();
        v.extend(["pane", "split", "--side", "right"]);
        v
    }

    fn family1(ext_bin: &Path, cli_bin: &Path) -> Vec<String> {
        let home = Home::new();
        daemon(&home);
        let cli = Cli { bin: cli_bin.into(), sock: home.sock(), home: home.dir.clone() };
        let mut run = Run { home, bins: (ext_bin.into(), cli_bin.into()), cli, lines: Vec::new() };
        let mut ext = Ext::start(&run.home, &run.bins.0);
        let mut ui = Ui::start(&run.home.sock(), 1);
        ui.ready();
        let g = ui.any();
        run.cli.routed(&mut ui, g);
        let mut ids = BTreeMap::new();

        run.case("lost_reply", |r| {
            let x = r.cli.mint();
            let args = split(&["--request-id", &x]);
            let mut c = r.cli.spawn(&args);
            let held = ui.next_call(Duration::from_secs(10));
            // The reply's reader goes before the UI reaches the call.
            c.kill().unwrap();
            c.wait().unwrap();
            ui.turn(held);
            assert_eq!(ui.win.committed, std::slice::from_ref(&x), "committed, its reply lost");
            let a = r.cli.attempt(&mut ui, &args);
            a.is("ok", "the resend");
            assert_eq!(
                (a.out["replayed"].clone(), a.out["result"].clone(), a.out["rev"].clone()),
                (json!(true), json!({ "pane": "p2" }), json!(1))
            );
            assert_eq!(ui.win.ran, std::slice::from_ref(&x), "run once");
            ids.insert("lost", x);
        });

        run.case("conflict", |r| {
            let x = ids["lost"].clone();
            let other_op: [&str; 6] = ["--request-id", &x, "pane", "split", "--side", "left"];
            r.cli.attempt(&mut ui, &other_op).is("conflict", "another op (the desk's table)");
            r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--window", "w2"])).is("conflict", "another window (the relay's log)");
            r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--pane", "p1"])).is("conflict", "a target given (the desk's op)");
            assert_eq!(ui.win.ran.len(), 1, "nothing more ran");
        });

        run.case("cancelled_deadline_then_once", |r| {
            let x = r.cli.mint();
            let c = r.cli.spawn(&split(&["--request-id", &x, "--timeout", "300ms"]));
            let held = ui.next_call(Duration::from_secs(10));
            let ToDesk::Call { at, call, .. } = &held else { unreachable!() };
            assert_eq!(call.deadline_ms, 300);
            // The UI reaches it past its deadline, within the CLI's 2 s grace.
            ui.busy_until(*at + Duration::from_millis(400));
            ui.turn(held);
            ended(&mut ui, c).is("cancelled: deadline", "reached late");
            assert!(!ui.win.ran.contains(&x), "it never ran");
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent");
            assert_eq!(a.out.get("replayed"), None, "run now, not replayed");
            r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is("ok", "again: replayed");
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 1, "run once");
            ids.insert("deadline", x);
        });

        run.case("timeout_then_once", |r| {
            let x = r.cli.mint();
            let c = r.cli.spawn(&split(&["--request-id", &x, "--timeout", "300ms"]));
            let held = ui.next_call(Duration::from_secs(10));
            // The UI stays away past the CLI's grace: it answers `timeout`,
            // and the relay withdraws the waiter.
            ended(&mut ui, c).is("timeout", "no reply by the deadline and its grace");
            ui.turn(held);
            assert!(!ui.win.ran.contains(&x), "reached after its deadline: never run");
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent");
            assert_eq!(a.out.get("replayed"), None);
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 1, "run once");
        });

        run.case("r3_1_refused_stop_new_grant", |r| {
            let refused = [
                (Fault::with(Code::Busy, Why::NeedsYou), "busy: needs_you"),
                (Fault::plain(Code::Stale), "stale"),
                (Fault::plain(Code::NotFound), "not_found"),
            ];
            let mut xs = Vec::new();
            for (f, said) in refused {
                let x = r.cli.mint();
                ui.win.refuse.insert(x.clone(), Failure::new(f, "refused, as the case says"));
                r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is(said, "reserved, then refused");
                xs.push((x, said));
            }
            ui.stop();
            // §3.6's birth rule: an id minted while the window is Off.
            let born_off = r.cli.mint();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            let ran = ui.win.ran.len();
            for (x, said) in &xs {
                let a = r.cli.attempt(&mut ui, &split(&["--request-id", x]));
                a.is("cancelled: stopped", "the same id under the new grant");
                assert_eq!(a.out["error"]["detail"]["outcome"], json!(said), "{}", a.out);
            }
            r.cli.attempt(&mut ui, &split(&["--request-id", &born_off])).is("not_allowed: id_predates_grant", "minted while Off");
            assert_eq!(ui.win.ran.len(), ran, "none ran again");
            for (x, _) in &xs {
                assert!(!ui.win.committed.contains(x), "never committed");
            }
            assert!(!ui.win.ran.contains(&born_off));
        });

        run.case("ids", |r| {
            let x = r.cli.mint();
            let parts: Vec<&str> = x.splitn(4, '-').collect();
            let (boot_tag, ms, rand) = (parts[1], parts[2].parse::<u64>().unwrap(), parts[3]);
            let other: String = boot_tag.chars().map(|c| if c == '0' { '1' } else { '0' }).collect();
            let table = ui.desk.table().len();
            let cases = [
                (format!("r1-{other}-{ms}-{rand}"), "unknown_outcome: expired", "another boot"),
                (format!("r1-{boot_tag}-{}-{rand}", ms + 3_600_000), "bad_request", "from the future"),
                (format!("r1-{boot_tag}-{ms}-{}", &rand[..15]), "bad_request", "a random part under 64 bits"),
            ];
            for (id, said, what) in &cases {
                r.cli.attempt(&mut ui, &split(&["--request-id", id])).is(said, what);
            }
            // Older than H, on this boot: only once this host has been up
            // that long (CI's runner is fresh).
            match ms.checked_sub(HORIZON_MS + 60_000) {
                Some(old) => {
                    r.cli
                        .attempt(&mut ui, &split(&["--request-id", &format!("r1-{boot_tag}-{old}-{rand}")]))
                        .is("unknown_outcome: expired", "older than H");
                    println!("    older than H: checked");
                }
                None => println!("    older than H: not checked (this host booted {} s ago, under H + 1 min)", ms / 1_000),
            }
            assert_eq!(ui.desk.table().len(), table, "none reached the desk's table");
        });

        let unsent = run.cli.mint();
        run.case("reload_one_desk_holds_it", |r| {
            // One more, sent with `--desk` before the reload: its resend
            // names the same desk (the same op), and only that desk is asked.
            let mine = short(ui.me);
            let xd = r.cli.mint();
            r.cli.attempt(&mut ui, &split(&["--request-id", &xd, "--desk", &mine])).is("ok", "with --desk");
            ext.stop(&r.home);
            ext = Ext::start(&r.home, &r.bins.0);
            ui.ready();
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &ids["lost"]]));
            a.is("ok", "asked of the desk (desk.seen), routed there again");
            assert_eq!(a.out["replayed"], json!(true));
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &xd, "--desk", &mine]));
            a.is("ok", "with --desk: asked of that desk alone, routed there again");
            assert_eq!(a.out["replayed"], json!(true));
            for x in [&ids["lost"], &xd] {
                assert_eq!(ui.win.ran.iter().filter(|i| *i == x).count(), 1, "{x} run once");
            }
        });

        run.case("reload_no_desk_holds_it", |r| {
            r.cli
                .attempt(&mut ui, &split(&["--request-id", &unsent]))
                .is("unknown_outcome: relay_restarted", "minted before the reload, never sent");
            assert!(!ui.win.ran.contains(&unsent));
        });

        run.case("reload_several_desks", |r| {
            let p = Played::dial(&r.home.sock(), 0xab);
            let x = ids["deadline"].clone();
            let (mine, theirs) = (short(ui.me), short(p.id));
            r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is("unknown_outcome: several_desks", "two desks say they hold it");
            // The relay's advice, `--desk`: the relay asks that desk alone
            // and routes there, but `--desk` is part of the target as given,
            // so of the op, and this id went first without one: the desk
            // answers `conflict` (an open question on the PR).
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--desk", &mine]));
            a.is("conflict", "--desk, where the first attempt named none");
            assert!(a.desk_named(), "the desk's answer: {}", a.out);
            // Routed there, it is pinned there: resent as first sent, it is
            // the desk's receipt; naming the other desk is the relay's
            // `conflict`.
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x]));
            a.is("ok", "resent as first sent: the pinned desk's receipt");
            assert_eq!(a.out["replayed"], json!(true));
            let a = r.cli.attempt(&mut ui, &split(&["--request-id", &x, "--desk", &theirs]));
            a.is("conflict", "pinned: another desk named");
            assert_eq!(ui.win.ran.iter().filter(|i| **i == x).count(), 1);
            drop(p);
        });

        let mut first = Some(ui);
        let mut committed: Vec<String> = Vec::new();
        let mut ui = Ui::start(&run.home.sock(), 2);
        run.case("desk_gone_then_restarted", |r| {
            let gone = first.take().unwrap();
            let gone_me = gone.me;
            let ran = gone.win.ran.clone();
            committed.extend(gone.win.committed.iter().cloned());
            gone.close();
            let by = Instant::now() + Duration::from_secs(10);
            loop {
                let a = r.cli.attempt(&mut ui, &split(&["--request-id", &ids["lost"]]));
                if a.said() == "unknown_outcome: desk_gone" {
                    a.is("unknown_outcome: desk_gone", "its desk left");
                    break;
                }
                assert!(Instant::now() < by, "the relay never saw {gone_me} leave: {}", a.out);
            }
            // Another desk process (a restart is a new desk), Any on.
            let before = r.cli.mint();
            ui.ready();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            r.cli.attempt(&mut ui, &split(&["--request-id", &ids["lost"]])).is("unknown_outcome: desk_gone", "pinned to the old one");
            r.cli.attempt(&mut ui, &split(&["--request-id", &before])).is("not_allowed: id_predates_grant", "minted before the new grant");
            assert!(ui.win.ran.is_empty(), "nothing ran on the new desk");
            assert!(!ran.contains(&before));
        });

        run.case("rate_limited_before_reservation", |r| {
            ext.stop(&r.home);
            ext = Ext::start(&r.home, &r.bins.0);
            ui.ready();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            ui.win.busy = true;
            // Faster than the relay's 20, then 4 a second.
            let burst: Vec<Child> = (0..40).map(|_| r.cli.spawn(&split(&[]))).collect();
            let attempts: Vec<Attempt> = burst.into_iter().map(|c| ended(&mut ui, c)).collect();
            let relay = attempts.iter().find(|a| a.said() == "rate_limited" && !a.desk_named()).expect("the relay's rate refused one");
            relay.is("rate_limited", "the relay's rate");
            let at_relay = relay.rid();
            // Then one at a time: the relay refills at 4 a second, the
            // desk's bucket at 2, so the desk refuses one.
            let by = Instant::now() + Duration::from_secs(20);
            let at_desk = loop {
                let a = r.cli.attempt(&mut ui, &split(&[]));
                if a.said() == "rate_limited" && a.desk_named() {
                    break a.rid();
                }
                assert!(Instant::now() < by, "the desk's bucket never refused one");
            };
            ui.stop();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            r.cli
                .attempt(&mut ui, &split(&["--request-id", &at_relay]))
                .is("not_allowed: id_predates_grant", "never logged: born before the new grant");
            // Logged under the old grant: the desk makes it Dead, once its
            // bucket lets a new id in.
            let by = Instant::now() + Duration::from_secs(10);
            loop {
                let a = r.cli.attempt(&mut ui, &split(&["--request-id", &at_desk]));
                if a.said() != "rate_limited" {
                    a.is("cancelled: grant_ended", "pinned to the grant STOP ended");
                    break;
                }
                assert!(Instant::now() < by, "the desk's bucket never refilled");
            }
            assert!(!ui.win.ran.contains(&at_relay) && !ui.win.ran.contains(&at_desk), "neither ever ran");
            ui.win.busy = false;
        });

        run.case("overloaded_before_reservation", |r| {
            let held: Vec<UnixStream> = (0..cards_spec::control::CLI_CONNS_MAX).map(|_| idle(&r.home.sock())).collect();
            let x = r.cli.mint();
            r.cli.attempt(&mut ui, &split(&["--request-id", &x])).is("overloaded", "a CLI connection past the relay's 64");
            drop(held);
            ui.stop();
            let g = ui.any();
            r.cli.routed(&mut ui, g);
            r.cli
                .attempt(&mut ui, &split(&["--request-id", &x]))
                .is("not_allowed: id_predates_grant", "never routed: born before the new grant");
            assert!(!ui.win.ran.contains(&x));
        });

        run.case("at_most_one_commit_per_id", |_| {
            let mut seen = std::collections::BTreeSet::new();
            for id in committed.iter().chain(&ui.win.committed) {
                assert!(seen.insert(id.clone()), "{id} committed twice");
            }
        });
        ext.stop(&run.home);
        ui.close();
        run.lines
    }

    /// `asked`: run by its name (nextest's `--exact family1`), where a
    /// skip would read as a pass: without its binaries, that fails.
    pub fn main(asked: bool) {
        let Some(dir) = std::env::var_os("DESK_PINNED_CARDS_BIN").filter(|v| !v.is_empty()).map(PathBuf::from) else {
            if asked {
                println!("case family1 ... FAILED (run by name, and DESK_PINNED_CARDS_BIN names no folder)");
                println!("control_family1: 0 passed, 0 skipped, 1 failed");
                std::process::exit(1);
            }
            println!("case family1 ... skipped (DESK_PINNED_CARDS_BIN names no folder with cards-ext and synaps-desk)");
            println!("control_family1: 0 passed, 1 skipped, 0 failed");
            return;
        };
        let (ext, cli) = (dir.join("cards-ext"), dir.join("synaps-desk"));
        assert!(ext.is_file() && cli.is_file(), "DESK_PINNED_CARDS_BIN: {} lacks cards-ext or synaps-desk", dir.display());
        // cards-ext's parent must be a daemon by its argv (as for E1): the
        // family runs in this binary again, as `control_family1 daemon`.
        if std::env::args().nth(1).as_deref() != Some("daemon") {
            let me = std::env::current_exe().unwrap();
            let status = Command::new(me).arg("daemon").status().unwrap();
            std::process::exit(status.code().unwrap_or(1));
        }
        match std::panic::catch_unwind(|| family1(&ext, &cli)) {
            Ok(_) => {
                println!("case family1 ... ok");
                println!("control_family1: 1 passed, 0 skipped, 0 failed");
            }
            Err(_) => {
                println!("case family1 ... FAILED");
                println!("control_family1: 0 passed, 0 skipped, 1 failed");
                std::process::exit(1);
            }
        }
    }
}

/// libtest's arguments as nextest and `cargo test` give them (as E1 reads
/// them): the filters, `--list`, `--ignored` and `--exact`.
struct Args {
    filters: Vec<String>,
    list: bool,
    ignored: bool,
    exact: bool,
}

fn args() -> Args {
    let mut a = Args { filters: Vec::new(), list: false, ignored: false, exact: false };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--list" => a.list = true,
            "--ignored" => a.ignored = true,
            "--exact" => a.exact = true,
            "--format" | "--test-threads" | "--skip" | "--color" | "--logfile" | "--shuffle-seed" | "-Z" => {
                it.next();
            }
            o if o.starts_with('-') => {}
            f => a.filters.push(f.to_string()),
        }
    }
    a
}

/// One test, `family1`: listed as a test when `DESK_PINNED_CARDS_BIN`
/// names a folder, and `#[ignore]`d when it doesn't, so CI reports it
/// skipped and never counts it passed. Run by its name without the
/// binaries, it fails.
fn main() {
    if std::env::args().nth(1).as_deref() == Some("daemon") {
        // The family's own parent (see `unix::main`).
        #[cfg(unix)]
        unix::main(true);
        return;
    }
    let a = args();
    let pinned = cfg!(unix) && std::env::var_os("DESK_PINNED_CARDS_BIN").is_some_and(|v| !v.is_empty());
    let named = |f: &String| if a.exact { f == "family1" } else { "family1".contains(f.as_str()) };
    let selected = a.filters.is_empty() || a.filters.iter().any(named);
    if a.list {
        if selected && a.ignored != pinned {
            println!("family1: test");
        }
        return;
    }
    if !selected {
        println!("control_family1: 0 passed, 0 skipped, 0 failed (family1 filtered out)");
        return;
    }
    let asked = !a.filters.is_empty();
    #[cfg(unix)]
    unix::main(asked);
    #[cfg(not(unix))]
    not_unix(asked);
}

/// The lane needs a Unix before D6: run by name, that fails.
#[cfg(not(unix))]
fn not_unix(asked: bool) {
    if asked {
        println!("case family1 ... FAILED (run by name, and the lane needs a Unix)");
        std::process::exit(1);
    }
    println!("control_family1: the lane needs a Unix; nothing to run");
}
