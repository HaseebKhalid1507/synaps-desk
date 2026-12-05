//! E1 (agent pages, synaps-cards `docs/pages.md` §7.2, R2b's gate): the
//! desk's pages reader (`synaps_client::pages`) against the real
//! `cards-ext`, built from the commit the desk's `cards-spec` pin names.
//!
//! The binary is named by `DESK_PINNED_CARDS_EXT`. Without it E1 is
//! reported as skipped, by its name and the reason, and isn't counted as
//! passed (CI runs so, as cards' CI runs without `CARDS_PINNED_DAEMON`).
//! With it, the log names the binary's SHA-256 and `info`'s `version`.
//!
//! This test plays the daemon and the host, as cards' `pages_daemon` does
//! (`crates/cards-ext/tests/pages_daemon.rs`): a home of its own; the
//! registration record and the `welcome` on the default roots, the welcome
//! the pinned daemon's own bytes (`tests/fixtures/pages/welcome.json`, cards
//! `fixtures/pages/daemon/welcome.json` at afc97b5, sha256 `595f2b21…`) with
//! this process's pid; `cards-ext` as its child in the host's cleared
//! environment with `pages` on; and `initialize` and `tool.call` on its
//! stdio. The reader is driven one reply at a time ([`Drive::step`]), so
//! the test acts between two replies.
//!
//! The run is §7.2's: 63 page folders (61 pages made through the tool from
//! four chats in a folder as long as the system takes, of `\u0001`s, and
//! two unsupported folders put there by hand); the client walks, and after
//! its first reply a 64th page is made whose id sorts before the cursor and
//! a gathered page is trashed through a second connection. Then the
//! producer's side, once; then recovery by a mode, on the one connection
//! (skipped by name as root); then rule 5's measure, at 64 rows in a folder
//! of usual length and in that one.

#[cfg(unix)]
mod unix {
    /// The heap in use, as asked of the allocator: rule 5's measure of what
    /// the desk holds (bytes requested; not resident pages, and no
    /// allocator overhead).
    mod heap {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::sync::atomic::{AtomicUsize, Ordering};

        static LIVE: AtomicUsize = AtomicUsize::new(0);

        pub struct Counting;

        // SAFETY: each call is the system allocator's, as asked; the count
        // is a side note.
        unsafe impl GlobalAlloc for Counting {
            unsafe fn alloc(&self, l: Layout) -> *mut u8 {
                // SAFETY: as the caller of `alloc` promises.
                let p = unsafe { System.alloc(l) };
                if !p.is_null() {
                    LIVE.fetch_add(l.size(), Ordering::Relaxed);
                }
                p
            }

            unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
                // SAFETY: as the caller of `alloc_zeroed` promises.
                let p = unsafe { System.alloc_zeroed(l) };
                if !p.is_null() {
                    LIVE.fetch_add(l.size(), Ordering::Relaxed);
                }
                p
            }

            unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
                // SAFETY: as the caller of `dealloc` promises.
                unsafe { System.dealloc(p, l) };
                LIVE.fetch_sub(l.size(), Ordering::Relaxed);
            }

            unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
                // SAFETY: as the caller of `realloc` promises.
                let q = unsafe { System.realloc(p, l, n) };
                if !q.is_null() {
                    LIVE.fetch_add(n, Ordering::Relaxed);
                    LIVE.fetch_sub(l.size(), Ordering::Relaxed);
                }
                q
            }
        }

        #[global_allocator]
        static HEAP: Counting = Counting;

        pub fn live() -> usize {
            LIVE.load(Ordering::Relaxed)
        }
    }

    use std::fs;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixListener;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use synaps_client::pages::drive::{Drive, Stepped};
    use synaps_client::pages::link::{self, Link};
    use synaps_client::pages::{Daemon, Listing, Reader};

    /// Four chats, each under §5.5's 20 calls a minute.
    const CHATS: [&str; 4] = ["20261204-102700-a06f", "20261204-102701-b170", "20261204-102702-c271", "20261204-102703-d372"];

    fn fixture(rel: &str) -> String {
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(rel)).unwrap()
    }

    fn is_root() -> bool {
        link::uid() == 0
    }

    // ── a home, the daemon and the host ─────────────────────────────────

    struct Home {
        dir: PathBuf,
    }

    impl Home {
        /// Short, for the sockets' paths.
        fn new(name: &str) -> Home {
            let dir = PathBuf::from(format!("/tmp/sde1-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let h = Home { dir };
            for d in [h.run(), h.base().join("plugins/cards"), h.dir.join("Projects/x"), h.dir.join("xdg")] {
                fs::create_dir_all(&d).unwrap();
            }
            fs::set_permissions(h.run(), fs::Permissions::from_mode(0o700)).unwrap();
            h
        }

        fn base(&self) -> PathBuf {
            self.dir.join(".synaps-cli")
        }

        fn run(&self) -> PathBuf {
            self.base().join("run")
        }

        fn pages(&self) -> PathBuf {
            self.base().join("pages")
        }

        fn sock(&self) -> PathBuf {
            self.run().join("synaps-pages.sock")
        }

        fn usual(&self) -> String {
            self.dir.join("Projects/x").to_string_lossy().into_owned()
        }

        /// A real folder as long as the system takes: `\u0001`s to 4,095
        /// bytes (a path and its NUL in `PATH_MAX`).
        fn widest(&self) -> String {
            let mut p = self.dir.join("Projects").to_string_lossy().into_owned();
            loop {
                let room = 4095usize.saturating_sub(p.len() + 1).min(255);
                if room == 0 {
                    break;
                }
                p.push('/');
                p.push_str(&"\u{1}".repeat(room));
                fs::create_dir(&p).unwrap();
            }
            assert_eq!(p.len(), 4095);
            p
        }

        /// A record put there by hand, as `json`.
        fn put(&self, rel: &str, json: &Value) {
            let p = self.pages().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, json.to_string()).unwrap();
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            if !std::thread::panicking() {
                let _ = fs::remove_dir_all(&self.dir);
            }
        }
    }

    /// The registration record on the default roots, and `daemon.sock`
    /// answering each `hello` with the pinned daemon's `welcome`, as this
    /// process (cards-ext's parent).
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
        let raw = fixture("pages/welcome.json");
        let theirs = serde_json::from_str::<Value>(&raw).unwrap()["pid"].as_u64().unwrap();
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

    struct Ext {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
        next: u64,
    }

    impl Ext {
        /// In a cleared environment with the host's five variables (§1.3),
        /// `initialize`d with `pages` on; its lane bound.
        fn start(home: &Home, exe: &Path) -> Ext {
            let mut cmd = Command::new(exe);
            cmd.env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("LANG", "C.UTF-8").env("TERM", "dumb");
            cmd.env("XDG_RUNTIME_DIR", home.dir.join("xdg")).env("HOME", &home.dir);
            let mut child =
                cmd.current_dir(&home.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
            let stdin = child.stdin.take().unwrap();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            let mut e = Ext { child, stdin, stdout, next: 1 };
            let plugin = home.base().join("plugins/cards");
            let r = e.request(
                "initialize",
                json!({
                    "synaps_version": "0.13.0", "extension_protocol_version": 1, "plugin_id": "cards", "plugin_root": plugin,
                    "config": { "pages": true }, "features": [],
                }),
            );
            assert!(r.get("result").is_some(), "initialize: {r}");
            let start = Instant::now();
            while !home.sock().exists() {
                assert!(start.elapsed() < Duration::from_secs(15), "the pages lane never bound");
                std::thread::sleep(Duration::from_millis(20));
            }
            e
        }

        fn request(&mut self, method: &str, params: Value) -> Value {
            let id = self.next;
            self.next += 1;
            let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
            write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            self.stdin.flush().unwrap();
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

        /// The `page` tool, as chat `chat` in `cwd`.
        fn call(&mut self, input: Value, chat: &str, cwd: &str) -> String {
            let r = self.request("tool.call", json!({ "name": "page", "input": input, "session_id": chat, "cwd": cwd }));
            match r.get("result") {
                Some(v) => v["content"].as_str().unwrap_or_default().to_string(),
                None => panic!("the tool refused {}: {r}", input["page"]),
            }
        }

        fn make(&mut self, id: &str, chat: &str, cwd: &str) {
            let input =
                json!({ "page": id, "title": "Notes", "ops": [{ "op": "put", "id": "m", "kind": "markdown", "body": { "text": "hi" } }] });
            self.call(input, chat, cwd);
        }
    }

    impl Drop for Ext {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    // ── the client ──────────────────────────────────────────────────────

    fn the_daemon() -> Daemon {
        Daemon { pid: std::process::id(), profile: None }
    }

    /// Step until `done`, each step waiting at most 500 ms, by `secs`.
    fn until(d: &mut Drive, secs: u64, what: &str, done: impl Fn(&Drive, &Stepped) -> bool) -> Vec<Stepped> {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut log = Vec::new();
        while Instant::now() < end {
            let s = d.step(Duration::from_millis(500));
            let stop = done(d, &s);
            log.push(s);
            if stop {
                return log;
            }
        }
        panic!("{what}: not by {secs} s: {log:?} {:?}", d.reader.faults());
    }

    fn settled(d: &mut Drive, secs: u64, what: &str) -> Vec<Stepped> {
        until(d, secs, what, |d, s| d.reader.index_state() == Listing::Settled && *s == Stepped::Idle)
    }

    fn inc_of(d: &Drive, id: &str) -> String {
        d.reader.index().iter().find(|r| r.id == id).and_then(|r| r.inc.clone()).unwrap_or_else(|| panic!("no row {id}"))
    }

    fn text(d: &Drive, inc: &str) -> Option<String> {
        d.reader.published(inc).and_then(|p| p.reply["page"]["blocks"][0]["body"]["text"].as_str().map(str::to_string))
    }

    /// Rule 5's measure: one walk on a new connection to settled.
    fn measure(sock: &Path, what: &str) -> String {
        let mut d = Drive::new(sock.to_path_buf(), the_daemon(), Reader::new(30_000));
        let s = d.step(Duration::from_secs(3));
        assert!(matches!(s, Stepped::Opened(_)), "{what}: {s:?}");
        let start = Instant::now();
        let (mut replies, mut bytes, mut biggest) = (0, 0, 0);
        loop {
            match d.step(Duration::from_secs(10)) {
                Stepped::Reply { method, bytes: n, .. } if method == "pages.index" => {
                    replies += 1;
                    bytes += n;
                    biggest = biggest.max(n);
                }
                Stepped::Reply { .. } => {}
                other => panic!("{what}: {other:?} {:?}", d.reader.faults()),
            }
            if d.reader.index_state() == Listing::Settled {
                break;
            }
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let rows = d.reader.index().len();
        // The rows written as JSON again (not memory: a path's control
        // character is six bytes there, one held; Shady, round 2, P3-3).
        let serialized: usize = d.reader.index().iter().map(|r| r.raw.to_string().len()).sum();
        // The heap the rows take decoded: a copy's allocations.
        let before = heap::live();
        let copy = d.reader.index().to_vec();
        let decoded = heap::live().saturating_sub(before);
        drop(copy);
        // The heap the drive holds at settled: what dropping it frees (the
        // rows, the link's read buffer as grown, info, the feed's window).
        let before = heap::live();
        drop(d);
        let held = before.saturating_sub(heap::live());
        format!(
            "{what}: {rows} rows in {replies} replies, {bytes} bytes (the largest {biggest}), {ms:.1} ms from the first request to settled; the rows are {serialized} bytes as JSON written again, {decoded} bytes of heap decoded, and the drive holds {held} bytes of heap at settled (bytes asked of the allocator: not resident pages, its overhead not counted)",
        )
    }

    fn sha256(p: &Path) -> String {
        use sha2::Digest as _;
        let b = fs::read(p).unwrap();
        sha2::Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect()
    }

    // ── E1 ──────────────────────────────────────────────────────────────

    struct Run {
        lines: Vec<String>,
        recovery: Option<String>,
    }

    fn e1(exe: &Path) -> Run {
        let mut lines = Vec::new();
        let home = Home::new("long");
        daemon(&home);
        let mut ext = Ext::start(&home, exe);
        let wide = home.widest();
        for i in 1..=60 {
            ext.make(&format!("p{i:02}"), CHATS[(i - 1) % 4], &wide);
        }
        home.put("u1/page.json", &json!({ "format": 2, "id": "u1" }));
        home.put("u2/ident.json", &json!({ "format": 2, "id": "u2" }));
        ext.make("p61", CHATS[0], &wide);
        let sock = home.sock();

        // The run: the client walks; after its first reply, a 64th page
        // behind the cursor, and a gathered page trashed through a second
        // connection.
        let mut d = Drive::new(sock.clone(), the_daemon(), Reader::new(30_000));
        let first = until(&mut d, 10, "the first reply", |_, s| matches!(s, Stepped::Reply { method, .. } if method == "pages.index"));
        let version = d.reader.conn().map(|(_, i)| i.version.clone()).unwrap();
        lines.push(format!("cards-ext {} sha256 {}, info.version {version}", exe.display(), sha256(exe)));
        let n = first.iter().filter(|s| matches!(s, Stepped::Reply { .. })).count();
        assert_eq!(n, 1);
        ext.make("a64", CHATS[1], &wide);
        let mut other = Link::open(&sock, &the_daemon(), link::uid(), Instant::now() + Duration::from_secs(3)).unwrap();
        other.send(1, "pages.index", &json!({})).unwrap();
        let (_, _, ix) = other.recv(Instant::now() + Duration::from_secs(10)).unwrap().unwrap();
        let ix = ix.unwrap();
        let p05 = ix["pages"].as_array().unwrap().iter().find(|r| r["id"] == "p05").unwrap()["inc"].clone();
        other.send(2, "pages.trash", &json!({ "inc": p05 })).unwrap();
        let (_, _, t) = other.recv(Instant::now() + Duration::from_secs(10)).unwrap().unwrap();
        assert!(t.is_ok(), "the trash: {t:?}");
        drop(other);
        settled(&mut d, 30, "the run");
        let walk_replies = d.reader.counts().of("pages.index");
        lines.push(format!(
            "the run: {} index requests over {} walks, settled at seq {}",
            walk_replies,
            d.reader.counts().index_walks,
            d.reader.position().unwrap().1
        ));
        let mut fresh = Drive::new(sock.clone(), the_daemon(), Reader::new(30_000));
        settled(&mut fresh, 30, "a new connection's read");
        let rows = |d: &Drive| d.reader.index().iter().map(|r| r.raw.clone()).collect::<Vec<_>>();
        assert_eq!(rows(&d), rows(&fresh), "the client's index isn't, row for row, a new connection's read at rest");
        assert_eq!(d.reader.position().map(|p| p.1), fresh.reader.position().map(|p| p.1), "the position isn't that read's seq");
        let ids: Vec<String> = d.reader.index().iter().map(|r| r.id.clone()).collect();
        assert!(ids.contains(&"a64".to_string()) && !ids.contains(&"p05".to_string()), "{ids:?}");
        assert_eq!(ids.len(), 63);
        drop(fresh);
        let parked = d.step(Duration::from_secs(2));
        assert_eq!(parked, Stepped::Idle, "the next wait didn't park");
        lines.push(format!("e1_walk: settled index of {} rows equals a new connection's, row for row; the next wait parks", ids.len()));

        // The producer's side, once.
        let p02 = inc_of(&d, "p02");
        d.reader.want(&p02);
        until(&mut d, 10, "p02 read", |d, s| text(d, &p02).is_some() && *s == Stepped::Idle);
        let gets = d.reader.counts().of("pages.get");
        home.put("u0/page.json", &json!({ "format": 3, "id": "u0" }));
        let path = home.pages().join("p02/page.json");
        let mut rec: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        rec["blocks"][0]["body"]["text"] = json!("written again by hand");
        fs::write(&path, serde_json::to_vec(&rec).unwrap()).unwrap();
        let p10 = d.reader.index().iter().find(|r| r.id == "p10").unwrap().clone();
        let base = format!("{}.{}", p10.inc.as_deref().unwrap().trim_start_matches("pg-"), p10.rev.unwrap());
        ext.call(json!({ "page": "p10", "base": base, "title": "Changed" }), CHATS[2], &wide);
        until(&mut d, 30, "the producer's side", |d, s| {
            d.reader.index_state() == Listing::Settled && *s == Stepped::Idle && text(d, &p02).as_deref() == Some("written again by hand")
        });
        let nulls: Vec<&str> = d.reader.index().iter().filter(|r| r.inc.is_none()).map(|r| r.id.as_str()).collect();
        assert_eq!(nulls, ["u0", "u1", "u2"]);
        assert!(d.reader.heard().iter().any(|e| e["id"] == "p02"), "the wait didn't name p02: {:?}", d.reader.heard());
        assert_eq!(d.reader.counts().of("pages.get"), gets + 1, "p02 wasn't read once");
        assert_eq!(d.reader.published(&p02).map(|p| p.rev), Some(1));
        lines.push("e1_producer: three rows with inc null; p02 written by hand at its rev, named, read once with its new text".into());

        // Recovery by a mode, on the connection the run began on.
        let recovery = if is_root() {
            None
        } else {
            let p03 = inc_of(&d, "p03");
            let row = d.reader.row(&p03).unwrap().clone();
            let page = home.pages().join("p03/page.json");
            let bytes = fs::read(&page).unwrap();
            fs::set_permissions(&page, fs::Permissions::from_mode(0o000)).unwrap();
            d.reader.want(&p03);
            until(&mut d, 10, "the refused read", |d, _| d.reader.held(&p03));
            let before = d.reader.counts().clone();
            let end = Instant::now() + Duration::from_secs(12);
            while Instant::now() < end {
                let s = d.step(Duration::from_millis(500));
                assert!(matches!(s, Stepped::Idle), "something came while the mode was off: {s:?}");
            }
            assert_eq!(d.reader.counts(), &before, "the client sent something while the mode was off");
            fs::set_permissions(&page, fs::Permissions::from_mode(0o600)).unwrap();
            until(&mut d, 15, "the end of the refusal", |d, s| d.reader.published(&p03).is_some() && *s == Stepped::Idle);
            let after = d.reader.counts();
            assert!(d.reader.heard().iter().any(|e| e["id"] == "p03" && e["inc"] == json!(p03) && e["rev"] == json!(row.rev)));
            assert_eq!(d.reader.row(&p03), Some(&row), "the row isn't as it was");
            assert_eq!(after.of("pages.get"), before.of("pages.get") + 1, "not read once");
            assert_eq!(after.index_walks, before.index_walks + 1);
            assert_eq!(after.connects, 1, "another connection");
            assert_eq!(fs::read(&page).unwrap(), bytes);
            Some(format!(
                "e1_recovery_by_a_mode: 12 s refused, nothing sent; one entry at r{}, one walk, one read; {} requests on 1 connection",
                row.rev.unwrap(),
                after.requests()
            ))
        };

        // Rule 5's measure, here (the widest folders) and in a usual one.
        lines.push(measure(&sock, "the measure, folders of 4,095 bytes"));
        drop(d);
        drop(ext);
        let usual = Home::new("usual");
        daemon(&usual);
        let mut ext = Ext::start(&usual, exe);
        let cwd = usual.usual();
        for i in 0..64 {
            ext.make(&format!("p{i:02}"), CHATS[i % 4], &cwd);
        }
        lines.push(measure(&usual.sock(), &format!("the measure, a folder of {} bytes", cwd.len())));
        Run { lines, recovery }
    }

    /// `asked`: run by its name (nextest's `--exact e1`), where a skip
    /// would read as a pass: without its binary, that fails.
    pub fn main(asked: bool) {
        let Some(exe) = std::env::var_os("DESK_PINNED_CARDS_EXT").filter(|v| !v.is_empty()).map(PathBuf::from) else {
            if asked {
                println!("case e1 ... FAILED (run by name, and DESK_PINNED_CARDS_EXT names no cards-ext binary)");
                println!("pages_e1: 0 passed, 0 skipped, 1 failed");
                std::process::exit(1);
            }
            println!("case e1 ... skipped (DESK_PINNED_CARDS_EXT names no cards-ext binary)");
            println!("pages_e1: 0 passed, 1 skipped, 0 failed");
            return;
        };
        assert!(exe.is_file(), "DESK_PINNED_CARDS_EXT: {} is no file", exe.display());
        // cards-ext's parent must be a daemon by its argv (cards' §1.3
        // courtesy: a parent whose `/proc/<pid>/cmdline` has no `daemon`
        // is an in-process synaps, and pages close before discovery). So
        // the case runs in this binary again, as `pages_e1 daemon`, and
        // that process is the parent the proof holds to.
        if std::env::args().nth(1).as_deref() != Some("daemon") {
            let me = std::env::current_exe().unwrap();
            let status = Command::new(me).arg("daemon").status().unwrap();
            std::process::exit(status.code().unwrap_or(1));
        }
        match std::panic::catch_unwind(|| e1(&exe)) {
            Ok(run) => {
                for l in &run.lines {
                    println!("{l}");
                }
                println!("case e1 ... ok");
                match run.recovery {
                    Some(l) => {
                        println!("{l}");
                        println!("case e1_recovery_by_a_mode ... ok");
                        println!("pages_e1: 2 passed, 0 skipped, 0 failed");
                    }
                    None => {
                        println!("case e1_recovery_by_a_mode ... skipped (run as root: a mode stops nothing)");
                        println!("pages_e1: 1 passed, 1 skipped, 0 failed");
                    }
                }
            }
            Err(_) => {
                println!("case e1 ... FAILED");
                println!("pages_e1: 0 passed, 0 skipped, 1 failed");
                std::process::exit(1);
            }
        }
    }
}

/// libtest's arguments as nextest and `cargo test` give them: the test
/// filters (what isn't an option or an option's value), `--list`,
/// `--ignored` and `--exact`.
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

/// One test, `e1`. Listed as nextest reads a list (`e1: test`): a test when
/// `DESK_PINNED_CARDS_EXT` names a binary, and `#[ignore]`d when it doesn't,
/// so CI reports it skipped and never counts it passed. Run by its name
/// without the binary, it fails; plain `cargo test` reports the skip.
fn main() {
    if std::env::args().nth(1).as_deref() == Some("daemon") {
        // The case's own parent (see `unix::main`).
        #[cfg(unix)]
        unix::main(true);
        return;
    }
    let a = args();
    let pinned = cfg!(unix) && std::env::var_os("DESK_PINNED_CARDS_EXT").is_some_and(|v| !v.is_empty());
    let named = |f: &String| if a.exact { f == "e1" } else { "e1".contains(f.as_str()) };
    let selected = a.filters.is_empty() || a.filters.iter().any(named);
    if a.list {
        if selected && a.ignored != pinned {
            println!("e1: test");
        }
        return;
    }
    if !selected {
        println!("pages_e1: 0 passed, 0 skipped, 0 failed (e1 filtered out)");
        return;
    }
    let asked = !a.filters.is_empty();
    #[cfg(unix)]
    unix::main(asked);
    #[cfg(not(unix))]
    not_unix(asked);
}

/// Pages need a Unix: run by name, that fails; else nothing to run.
#[cfg(not(unix))]
fn not_unix(asked: bool) {
    if asked {
        println!("case e1 ... FAILED (run by name, and pages need a Unix)");
        std::process::exit(1);
    }
    println!("pages_e1: pages need a Unix; nothing to run");
}
