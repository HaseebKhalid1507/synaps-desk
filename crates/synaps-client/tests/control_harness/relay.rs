//! The relay, the daemon, the desk and the CLI, as the families play them.

#![allow(dead_code, unused_imports, reason = "each family's binary uses its own share of the harness")]

pub(crate) use std::collections::{BTreeMap, HashMap};
pub(crate) use std::fs;
pub(crate) use std::io::{BufRead as _, BufReader, Read as _, Write as _};
pub(crate) use std::os::unix::fs::PermissionsExt as _;
pub(crate) use std::os::unix::net::{UnixListener, UnixStream};
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
pub(crate) use std::sync::Arc;
pub(crate) use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
pub(crate) use std::time::{Duration, Instant};

pub(crate) use super::tree::{Proc, gone, panics};

pub(crate) use cards_spec::control::frame::{self, DaemonLife, DeskHello, EntryState, Failure, Held, Method, Seen, Summary};
pub(crate) use cards_spec::control::{Code, DeskId, Fault, GrantId, HORIZON_MS, PaneId, RelayBoot, Why, WindowId};
pub(crate) use serde_json::{Value, json};
pub(crate) use synaps_client::control::lane::{Config, Lane, Status};
pub(crate) use synaps_client::control::queue::{self, Rx};
pub(crate) use synaps_client::control::table::{Ids, Receipt};
pub(crate) use synaps_client::control::{Desk, Fences, Known, Ran, Reads, Reply, ToDesk};

/// The pinned daemon's `boot_id` (`tests/fixtures/pages/welcome.json`).
pub(crate) const BOOT_ID: &str = "63abd944d0dc4b25";

/// One `synaps-desk` attempt, at most.
pub(crate) const ATTEMPT: Duration = Duration::from_secs(20);
/// `synaps-desk request-id`, at most.
pub(crate) const MINT: Duration = Duration::from_secs(10);
/// cards-ext's `initialize` answer, at most.
pub(crate) const INIT: Duration = Duration::from_secs(15);

pub(crate) fn life() -> DaemonLife {
    DaemonLife { boot_id: BOOT_ID.into(), generation: 1, pid: std::process::id() }
}

pub(crate) fn w1() -> WindowId {
    WindowId::new(1).unwrap()
}

/// A bounded wait: `done` checked until it holds or `within` is spent,
/// for what has no event to wait on (a file appearing).
pub(crate) fn within<T>(within: Duration, what: &str, mut done: impl FnMut() -> Option<T>) -> T {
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

pub(crate) struct Home {
    pub(crate) dir: PathBuf,
}

impl Home {
    pub(crate) fn new() -> Home {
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

    pub(crate) fn run(&self) -> PathBuf {
        self.dir.join(".synaps-cli/run")
    }

    pub(crate) fn sock(&self) -> PathBuf {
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
pub(crate) fn daemon(home: &Home) {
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
/// The last cards-ext started (`harness_bounds` checks it was reaped).
pub(crate) static LAST_EXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) struct Ext {
    pub(crate) child: Child,
    pub(crate) stdin: Option<ChildStdin>,
    /// Its messages, read on a thread of their own as they come.
    msgs: Receiver<Result<Value, String>>,
}

impl Ext {
    /// In a cleared environment with the host's variables, `initialize`d
    /// with `control` on (its answer within [`INIT`]); its control
    /// socket bound. Held from its start: a failed `initialize` still
    /// ends it ([`Drop`]).
    pub(crate) fn start(home: &Home, exe: &Path) -> Ext {
        Ext::start_within(home, exe, INIT)
    }

    pub(crate) fn start_within(home: &Home, exe: &Path, init: Duration) -> Ext {
        let _ = fs::remove_file(home.sock());
        let mut cmd = Command::new(exe);
        cmd.env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("LANG", "C.UTF-8").env("TERM", "dumb");
        cmd.env("XDG_RUNTIME_DIR", home.dir.join("xdg")).env("HOME", &home.dir);
        let mut child = cmd.current_dir(&home.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
        LAST_EXT.store(child.id(), std::sync::atomic::Ordering::SeqCst);
        let stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, msgs) = channel();
        std::thread::spawn(move || {
            loop {
                let m = Ext::read(&mut stdout);
                let end = m.is_err();
                if tx.send(m).is_err() || end {
                    return;
                }
            }
        });
        let mut e = Ext { child, stdin, msgs };
        let plugin = home.dir.join(".synaps-cli/plugins/cards");
        let r = e.request(
            "initialize",
            json!({
                "synaps_version": "0.13.0", "extension_protocol_version": 1, "plugin_id": "cards", "plugin_root": plugin,
                "config": { "control": true }, "features": [],
            }),
            init,
        );
        assert!(r.get("result").is_some(), "initialize: {r}");
        within(Duration::from_secs(15), "the control socket bound", || home.sock().exists().then_some(()));
        e
    }

    /// One message off its output: `Err` once that ends or breaks.
    fn read(r: &mut BufReader<std::process::ChildStdout>) -> Result<Value, String> {
        let mut len = None;
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                return Err("cards-ext closed its output".into());
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length: ") {
                len = Some(n.parse::<usize>().map_err(|e| format!("Content-Length: {e}"))?);
            }
        }
        let mut body = vec![0; len.ok_or("a message with no Content-Length")?];
        r.read_exact(&mut body).map_err(|e| format!("cards-ext's message cut short: {e}"))?;
        serde_json::from_slice(&body).map_err(|e| format!("cards-ext's message isn't JSON: {e}"))
    }

    /// `method`'s answer, within `within`, or a named failure.
    pub(crate) fn request(&mut self, method: &str, params: Value, within: Duration) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
        let stdin = self.stdin.as_mut().unwrap();
        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        stdin.flush().unwrap();
        let by = Instant::now() + within;
        loop {
            let left = by.saturating_duration_since(Instant::now());
            match self.msgs.recv_timeout(left) {
                Ok(Ok(m)) if m["id"] == json!(1) => return m,
                Ok(Ok(_)) => {}
                Ok(Err(e)) => panic!("cards-ext {method}: {e}"),
                Err(_) => panic!("cards-ext {method}: no answer within {within:?}"),
            }
        }
    }

    /// The end of its input, as a reload ends it: it exits, and its
    /// socket goes.
    pub(crate) fn stop(&mut self, home: &Home) {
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
pub(crate) struct Win {
    pub(crate) rev: u64,
    pub(crate) ran: Vec<String>,
    pub(crate) committed: Vec<String>,
    pub(crate) refuse: HashMap<String, Failure>,
    /// Refuse every verb not named in `refuse` `busy: gesture`.
    pub(crate) busy: bool,
    /// Refuse every verb not named in `refuse` for now (`busy: gesture`,
    /// G4): the desk holds it to wait ([`Ran::Wait`]).
    pub(crate) wait: bool,
    /// What `wait` refuses with, if not `busy: gesture`: the gate's
    /// reason (G2 `needs_you`, G4 `attaching`, G5 `pointer`), and when it
    /// clears at the latest if the app knows (G5: the lease's end).
    pub(crate) wait_on: Option<(Why, Option<Duration>)>,
}

impl Reads for Win {
    fn known(&self, cmd: &str) -> Known {
        match cmd {
            "pane.split" | "pane.close" | "panel.set" | "scroll.to" | "session.open" | "tab.show" | "tab.close" | "view.open" => {
                Known::Agent
            }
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
        if self.wait {
            let (why, again) = self.wait_on.unwrap_or((Why::Gesture, None));
            return Ran::Wait { failure: Failure::new(Fault::with(Code::Busy, why), "held, as the case says"), again };
        }
        self.rev += 1;
        self.committed.push(id);
        Ran::Committed(Receipt {
            rev: self.rev,
            target: Ids::new(PaneId::new(1), None),
            ids: Ids::new(PaneId::new(self.rev + 1), None),
            ..Receipt::default()
        })
    }
}

/// One desk process: its instance, its control state and its lane.
pub(crate) struct Ui {
    pub(crate) me: DeskId,
    pub(crate) desk: Desk,
    pub(crate) lane: Option<Lane>,
    pub(crate) rx: Rx,
    pub(crate) win: Win,
    pub(crate) grants: u8,
    /// The relay it last reached.
    pub(crate) boot: Option<RelayBoot>,
}

impl Ui {
    pub(crate) fn start(sock: &Path, seed: u8) -> Ui {
        let me = DeskId::mint([seed; 16]);
        let desk = Desk::new(me, life(), Arc::new(Fences::new()), Instant::now());
        let (_, rx) = queue::with(0, 0);
        let mut ui = Ui { me, desk, lane: None, rx, win: Win::default(), grants: seed.wrapping_mul(16), boot: None };
        ui.dial(sock);
        ui
    }

    /// A lane again, dialing `sock`, with a queue of its own (as the app
    /// starts one at Any).
    pub(crate) fn dial(&mut self, sock: &Path) {
        let (tx, rx) = queue::to_desk();
        let hello = DeskHello { instance: self.me, host: "desk".into(), version: "family-1".into(), daemon: life() };
        let mut cfg = Config::new(sock.into(), synaps_client::peer::uid(), hello, Arc::new(|| {}));
        cfg.redial = (Duration::from_millis(50), Duration::from_millis(200));
        let summary = self.desk.summary(&[(w1(), Vec::new())]);
        self.lane = Some(Lane::start(cfg, self.desk.fences().clone(), summary, tx).unwrap());
        self.rx = rx;
    }

    /// The lane closed and its queue dropped, as the app does once no
    /// window has Any (`control_settle`): what was queued is never turned.
    pub(crate) fn hang_up(&mut self) {
        if let Some(l) = self.lane.take() {
            l.close();
        }
        let (_, rx) = queue::with(0, 0);
        self.rx = rx;
    }

    pub(crate) fn lane(&self) -> &Lane {
        self.lane.as_ref().expect("the lane")
    }

    pub(crate) fn publish(&self) {
        if let Some(l) = &self.lane {
            l.summary(self.desk.summary(&[(w1(), Vec::new())]));
        }
    }

    /// The user switches Any on: a new grant.
    pub(crate) fn any(&mut self) -> GrantId {
        self.grants = self.grants.wrapping_add(1);
        let g = self.desk.enable(w1(), [self.grants; 8]).unwrap();
        self.publish();
        g
    }

    /// STOP: its waiting calls answered in the same turn (the app's
    /// `control_stop`).
    pub(crate) fn stop(&mut self) {
        self.desk.stop();
        for r in self.desk.cut_now(Instant::now()) {
            self.reply(r);
        }
        self.publish();
    }

    /// The user switches Any off: the grant ends, and its waiting calls
    /// are answered in the same turn, never run, before the lane goes (the
    /// app's `control_off`).
    pub(crate) fn off(&mut self) {
        self.desk.disable(w1());
        for r in self.desk.cut_now(Instant::now()) {
            self.reply(r);
        }
        self.publish();
    }

    fn reply(&self, r: Reply) {
        if let Some(l) = &self.lane {
            l.reply(r);
        }
    }

    /// One message, in one UI turn; then the waits that are due.
    pub(crate) fn turn(&mut self, msg: ToDesk) {
        if let Some(r) = self.desk.turn(Instant::now(), msg, &mut self.win) {
            self.lane().reply(r);
        }
        self.waits();
    }

    /// The desk's waits that are due, one run a turn, as the app's timer
    /// and pump take them.
    pub(crate) fn waits(&mut self) {
        while self.desk.due(Instant::now()) {
            for r in self.desk.wake(Instant::now(), &mut self.win) {
                self.reply(r);
            }
        }
    }

    /// What the held calls waited on cleared (G4's drag ended): an event,
    /// and the pump runs them.
    pub(crate) fn clear(&mut self) {
        self.win.wait = false;
        self.desk.poke();
        self.waits();
    }

    /// Until the desk's next wake, at most `wait`.
    fn until_wake(&self, wait: Duration) -> Duration {
        self.desk.next_wake().map_or(wait, |t| wait.min(t.saturating_duration_since(Instant::now())))
    }

    /// A turn for the next message, if one comes within `wait`; the waits
    /// at their time.
    pub(crate) fn pump(&mut self, wait: Duration) {
        match self.rx.recv_timeout(self.until_wake(wait)) {
            Ok(m) => self.turn(m),
            Err(RecvTimeoutError::Timeout) => self.waits(),
            Err(RecvTimeoutError::Disconnected) => panic!("the lane's thread is gone"),
        }
    }

    /// Turns for whatever comes until `t`: a UI busy until then.
    pub(crate) fn busy_until(&mut self, t: Instant) {
        while let Some(left) = t.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
            self.pump(left);
        }
    }

    /// The next `desk.call`, not yet taken: the UI hasn't reached it.
    /// Other messages are turned meanwhile.
    pub(crate) fn next_call(&mut self, within: Duration) -> ToDesk {
        let by = Instant::now() + within;
        loop {
            let left = by.checked_duration_since(Instant::now()).expect("no desk.call came");
            match self.rx.recv_timeout(self.until_wake(left)) {
                Ok(m @ ToDesk::Call { .. }) => return m,
                Ok(m) => self.turn(m),
                Err(RecvTimeoutError::Timeout) => self.waits(),
                Err(e) => panic!("no desk.call came: {e:?}"),
            }
        }
    }

    /// Through the handshake with a relay other than the last one it
    /// reached: the first, or the one a reload started.
    pub(crate) fn ready(&mut self) {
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
    pub(crate) fn close(mut self) {
        if let Some(l) = self.lane.take() {
            l.close();
        }
    }
}

// ── the CLI ─────────────────────────────────────────────────────────

/// One `synaps-desk` process's answer.
pub(crate) struct Attempt {
    pub(crate) exit: i32,
    pub(crate) out: Value,
}

impl Attempt {
    /// `ok`, or the error's code with its reason (`why`, or `detail` for
    /// `unknown_outcome`).
    pub(crate) fn said(&self) -> String {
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
    pub(crate) fn is(&self, want: &str, what: &str) -> &Self {
        assert_eq!(self.said(), want, "{what}: {}", self.out);
        let exit = match want {
            "ok" => 0,
            w => i32::from(Code::parse(w.split(':').next().unwrap()).expect("a code").exit()),
        };
        assert_eq!(self.exit, exit, "{what}: {want}'s exit, {}", self.out);
        self
    }

    /// The relay refused it before any desk saw it: no desk named.
    pub(crate) fn desk_named(&self) -> bool {
        self.out["target"]["desk"].is_string()
    }

    pub(crate) fn rid(&self) -> String {
        self.out["request_id"].as_str().expect("an id").to_string()
    }
}

pub(crate) struct Cli {
    pub(crate) bin: PathBuf,
    pub(crate) sock: PathBuf,
    pub(crate) home: PathBuf,
}

impl Cli {
    pub(crate) fn spawn(&self, args: &[&str]) -> Proc {
        let mut c = Command::new(&self.bin);
        c.env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("HOME", &self.home);
        c.env("SYNAPS_DESK_CONTROL_SOCKET", &self.sock);
        c.args(args).stdin(Stdio::null()).stderr(Stdio::inherit());
        Proc::spawn(format!("synaps-desk {}", args.join(" ")), &mut c)
    }

    /// `synaps-desk request-id`: one id, for resending across processes;
    /// within [`MINT`].
    pub(crate) fn mint(&self) -> String {
        let mut c = Command::new(&self.bin);
        c.arg("request-id").env_clear().env("HOME", &self.home).stdin(Stdio::null()).stderr(Stdio::inherit());
        let mut p = Proc::spawn("synaps-desk request-id", &mut c);
        let (status, out) = p.end_within(MINT, || std::thread::sleep(Duration::from_millis(5)));
        assert!(status.success(), "synaps-desk request-id: {status}");
        String::from_utf8(out).unwrap().trim().to_string()
    }

    /// A process run to its end, the desk taking its turns meanwhile.
    pub(crate) fn attempt(&self, ui: &mut Ui, args: &[&str]) -> Attempt {
        let c = self.spawn(args);
        ended(ui, c)
    }

    /// `state` until the relay routes it under `g`: the summary with
    /// `g` has landed, so `g` is stamped (§3.6's birth rule) and an id
    /// minted from now is born under it.
    pub(crate) fn routed(&self, ui: &mut Ui, g: GrantId) {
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

/// `c` run to its end (at most [`ATTEMPT`]), the desk taking its turns;
/// past it, killed, reaped and named.
pub(crate) fn ended(ui: &mut Ui, c: Proc) -> Attempt {
    ended_within(c, ATTEMPT, || ui.pump(Duration::from_millis(5)))
}

pub(crate) fn ended_within(mut c: Proc, within: Duration, meanwhile: impl FnMut()) -> Attempt {
    let (status, out) = c.end_within(within, meanwhile);
    let s = String::from_utf8_lossy(&out);
    let out = serde_json::from_str(s.trim()).unwrap_or_else(|e| panic!("{}: not JSON ({e}): {s:?}", c.name));
    Attempt { exit: status.code().unwrap_or_else(|| panic!("{}: no exit code ({status})", c.name)), out }
}

/// `c`'s answer once it ends (at most [`ATTEMPT`]), the desk taking no
/// turns: the UI is in the middle of a case.
pub(crate) fn answered(c: Proc) -> Attempt {
    ended_within(c, ATTEMPT, || std::thread::sleep(Duration::from_millis(5)))
}

// ── a desk played by hand ───────────────────────────────────────────

/// A second desk that says it holds every id it is asked of: two real
/// desks can't both hold one (§3.6's claim), so only a played one shows
/// the relay's `several_desks`.
pub(crate) struct Played {
    pub(crate) s: UnixStream,
    pub(crate) id: DeskId,
}

impl Played {
    pub(crate) fn dial(sock: &Path, seed: u8) -> Played {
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
pub(crate) fn lf(frame: &str) -> String {
    format!("{}\n", frame.trim_end())
}

/// A CLI connection through its `hello`, held open.
pub(crate) fn idle(sock: &Path) -> UnixStream {
    let mut s = UnixStream::connect(sock).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(lf(&frame::request(0, Method::Hello, &json!({ "role": "cli", "protocol": 1 }))).as_bytes()).unwrap();
    let mut got = String::new();
    BufReader::new(s.try_clone().unwrap()).read_line(&mut got).unwrap();
    assert!(got.contains("relay_boot"), "{got}");
    s
}

/// `--desk`'s selector for `d`: its first 8 hex.
pub(crate) fn short(d: DeskId) -> String {
    d.hex()[..8].to_string()
}

// ── the run ─────────────────────────────────────────────────────────

pub(crate) struct Run {
    pub(crate) home: Home,
    pub(crate) bins: (PathBuf, PathBuf),
    pub(crate) cli: Cli,
    pub(crate) lines: Vec<String>,
}

impl Run {
    pub(crate) fn case(&mut self, name: &str, f: impl FnOnce(&mut Run)) {
        f(self);
        self.lines.push(format!("case {name} ... ok"));
        println!("case {name} ... ok");
    }
}

/// The harness's own bounds (Shady #233 B2): a hung `synaps-desk`, a
/// truncated answer and a relay that never answers `initialize` each
/// fail at their deadline, by name, and leave no process behind.
pub(crate) fn harness_bounds(home: &Home) {
    let quick = Duration::from_millis(300);
    let nap = || std::thread::sleep(Duration::from_millis(5));
    // Hung.
    let p = Proc::spawn("a hung synaps-desk", Command::new("sleep").arg("30").stdin(Stdio::null()));
    let pid = p.id();
    let t = Instant::now();
    let said = panics(|| {
        ended_within(p, quick, nap);
    });
    assert_eq!(said.as_deref(), Some("a hung synaps-desk: no end within 300ms (killed and reaped)"));
    assert!(t.elapsed() < Duration::from_secs(2), "at its deadline: {:?}", t.elapsed());
    assert!(gone(pid), "reaped");
    // Truncated.
    let p = Proc::spawn("a cut synaps-desk", Command::new("sh").args(["-c", r#"printf '{"ok":tr'"#]).stdin(Stdio::null()));
    let pid = p.id();
    let said = panics(|| {
        ended_within(p, Duration::from_secs(10), nap);
    })
    .expect("refused");
    assert!(said.starts_with("a cut synaps-desk: not JSON"), "{said}");
    assert!(gone(pid), "reaped");
    // A relay that never answers.
    let hung = home.dir.join("hung-relay");
    fs::write(&hung, "#!/bin/sh\nexec sleep 30\n").unwrap();
    fs::set_permissions(&hung, fs::Permissions::from_mode(0o755)).unwrap();
    let t = Instant::now();
    let said = panics(|| {
        Ext::start_within(home, &hung, quick);
    });
    assert_eq!(said.as_deref(), Some("cards-ext initialize: no answer within 300ms"));
    assert!(t.elapsed() < Duration::from_secs(2), "at its deadline: {:?}", t.elapsed());
    assert!(gone(LAST_EXT.load(std::sync::atomic::Ordering::SeqCst)), "the relay killed and reaped");
    let _ = fs::remove_file(&hung);
}

/// The split every case runs, `args` before it.
pub(crate) fn split<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut v = args.to_vec();
    v.extend(["pane", "split", "--side", "right"]);
    v
}
