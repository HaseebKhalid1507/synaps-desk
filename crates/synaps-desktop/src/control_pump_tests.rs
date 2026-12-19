//! App control on the real platform (Linux), with the window's own pump:
//! the platform smoke D2b-3's activation keeps on its checklist (Shady on
//! #229). gpui's test scheduler refuses a wake from another thread, so no
//! UI test can leave the pump to a live lane; here a child process runs the
//! desk on gpui's real headless platform (its dispatcher, its main-thread
//! queue, a window that lays out and never draws), and this test plays the
//! relay on a real socket. No turn is taken by hand: every answer below is
//! the lane's wake reaching the window's pump.
//!
//! The headless platform drives no frames, so a layout's flight never
//! lands by itself and a gated verb after a split is `busy: gesture` for
//! ever. The child pins the motion level Off (the static app: a flight
//! lands in its first frame) and draws the frames the platform would when
//! the parent asks (`frame`), until nothing is under way (G4), and says
//! so. Motion isn't what this test is about.
//!
//! Then STOP with work queued (§4.5: at most 16 ms on the UI thread;
//! family 4). A call of the flood's own kind commits first, through the
//! pump: `scroll.to` of a real pane (p2, open and not focused). Then the
//! child holds its UI thread (`hold`), so the pump can't turn, and the
//! relay floods the lane with the same, each one admissible: the lane's
//! thread queues them for the UI, and a malformed frame after them, which
//! that thread answers itself, says it has. STOP is pressed in that held
//! turn, timed, with the window's rev, its panes and the flood's commits
//! read in the same turn: the linearization point. After it, read again
//! by the child as the authority (not inferred from the closed lane):
//! nothing of the flood committed, the rev and the panes are where STOP
//! left them; and a call of the flood handed to the window afterwards is
//! refused, `cancelled: grant_ended`, never run.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cards_spec::control::frame::{Cmd, DeskCall, EntryState};
use cards_spec::control::target::Target;
use cards_spec::control::{BootTag, Clock, DeskId, GrantId, PaneId, RelayBoot, RequestId};
use serde_json::{Value, json};

use synaps_client::control::ToDesk;

use crate::control_lane::{test_daemon, w1};

/// The child's socket: set only for the child.
const SOCK: &str = "SYNAPS_PUMP_SMOKE_SOCK";
/// The most frames the child draws for a flight to land (`frame`).
const FRAMES: usize = 8;
/// STOP's budget on the UI thread (§4.5).
const STOP_MS: u128 = 16;
/// The flood: under the lane's arrival bucket (40 at once, less what came
/// before) and its queue to the UI (64), so the lane's thread queues every
/// one; none is refused there.
const FLOOD: u8 = 32;
/// The flood's first call's `n` ([`call`]): its ids are the child's to
/// look up too.
const FLOOD_N: u8 = 20;
/// The frame after the flood that the lane's thread answers itself
/// (`bad_params`): its answer says every frame before it was handled.
const SENTINEL: u64 = 999;

/// The child, killed and reaped however the test leaves it.
struct Kid(Child);

impl Kid {
    /// Its end within `within`: its stdout closed ([`lines`]' channel
    /// gone), then its exit, both by the one deadline (a closed stdout, or
    /// its reader's error, isn't an exit: Shady #236 r3), then reaped;
    /// else a named failure, it killed and reaped first.
    fn end_within(&mut self, out: &mpsc::Receiver<String>, within: Duration) -> std::process::ExitStatus {
        let by = Instant::now() + within;
        loop {
            match out.recv_timeout(by.saturating_duration_since(Instant::now())) {
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => self.fail(&format!("no end within {within:?}")),
            }
        }
        if !exits_by(&self.0, by) {
            self.fail(&format!("its stdout closed, no exit within {within:?}"));
        }
        self.0.wait().expect("the child, exited, reaped")
    }

    /// A named failure, the child killed and reaped first.
    fn fail(&mut self, why: &str) -> ! {
        self.kill();
        panic!("the child: {why} (killed and reaped)");
    }

    fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Kid {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Whether `child` has exited by `by`, left unreaped: its pidfd turns
/// readable, `poll`ed for the time left (no sleep-poll).
fn exits_by(child: &Child, by: Instant) -> bool {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    let pid = libc::pid_t::try_from(child.id()).expect("a pid");
    // SAFETY: pidfd_open takes a pid and no flags; the fd it returns is ours.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    assert!(fd >= 0, "pidfd_open: {}", std::io::Error::last_os_error());
    // SAFETY: a fresh fd, owned by nothing else.
    let fd = unsafe { OwnedFd::from_raw_fd(libc::c_int::try_from(fd).expect("an fd")) };
    loop {
        let ms = by.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000);
        let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: one pollfd, ours for the call.
        match unsafe { libc::poll(&mut p, 1, libc::c_int::try_from(ms).unwrap_or(libc::c_int::MAX)) } {
            0 => return false,
            n if n > 0 => return true,
            _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => continue,
            _ => panic!("poll: {}", std::io::Error::last_os_error()),
        }
    }
}

/// The relay's end of the lane.
struct Relay {
    r: BufReader<UnixStream>,
    w: UnixStream,
}

impl Relay {
    fn send(&mut self, v: &Value) {
        self.w.write_all(format!("{v}\n").as_bytes()).unwrap();
    }

    /// The desk's next line within `ms`; `None` once it closed the lane
    /// (a reset too: a lane closed with the flood unread in it resets).
    fn next(&mut self, ms: u64) -> Option<Value> {
        self.r.get_ref().set_read_timeout(Some(Duration::from_millis(ms))).unwrap();
        let mut line = String::new();
        match self.r.read_line(&mut line) {
            Ok(0) => None,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => None,
            Ok(_) => Some(serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))),
            Err(e) => panic!("nothing from the desk in {ms} ms: {e}"),
        }
    }

    /// The reply to frame `id`, summaries passed over. Nobody takes a turn
    /// for the window here: its pump does, woken by the lane.
    fn reply(&mut self, id: u64) -> Value {
        loop {
            let v = self.next(30_000).expect("the lane closed");
            if v["id"] == json!(id) {
                return v;
            }
            assert_eq!(v["method"], "desk.summary", "{v}");
        }
    }
}

/// Call `n`'s id: the same in the parent and the child.
fn rid(n: u8) -> RequestId {
    RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 100 + u64::from(n) }, [n; 16])
}

/// `scroll.to bottom` of `pane`, as call `n`.
fn scroll(n: u8, pane: &str, grant: GrantId) -> DeskCall {
    let mut c = call(n, "scroll.to", json!({ "_": ["bottom"] }), grant);
    c.target = Some(Target { pane: Some(PaneId::parse(pane).expect("a pane")), ..Target::default() });
    c
}

/// The flood's call `i`: `scroll.to` of p2.
fn flood(i: u8, grant: GrantId) -> DeskCall {
    scroll(FLOOD_N + i, "p2", grant)
}

fn call(n: u8, cmd: &str, args: Value, grant: GrantId) -> DeskCall {
    DeskCall {
        request_id: rid(n),
        target: None,
        cmd: Cmd::parse(cmd).unwrap(),
        args: args.as_object().unwrap().clone(),
        if_rev: None,
        wait_ms: 0,
        deadline_ms: 30_000,
        window: w1(),
        grant,
        peer_pid: None,
    }
}

/// The child's lines, as they come.
fn lines(c: &mut Kid) -> mpsc::Receiver<String> {
    let c = &mut c.0;
    let (tx, rx) = mpsc::channel();
    let out = BufReader::new(c.stdout.take().unwrap());
    std::thread::spawn(move || {
        for l in out.lines() {
            let Ok(l) = l else { return };
            println!("child: {l}");
            if tx.send(l).is_err() {
                return;
            }
        }
    });
    rx
}

/// The child's line starting `pump: <what>`, within 60 s.
fn said(rx: &mpsc::Receiver<String>, what: &str) -> String {
    let by = Instant::now() + Duration::from_secs(60);
    loop {
        let left = by.checked_duration_since(Instant::now()).unwrap_or_else(|| panic!("the child never said {what}"));
        let l = rx.recv_timeout(left).unwrap_or_else(|e| panic!("the child never said {what}: {e}"));
        if let Some((_, rest)) = l.split_once(&format!("pump: {what}")) {
            return rest.trim().to_string();
        }
    }
}

#[test]
fn the_real_pump_answers_the_lane_and_stop_is_one_short_turn() {
    let dir = std::env::temp_dir().join(format!("synaps-pump-smoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.sock");
    let l = UnixListener::bind(&path).unwrap();
    let mut child = Kid(Command::new(crate::test_exe::this_binary())
        .args(["--exact", "control_pump_tests::pump_child", "--ignored", "--nocapture", "--test-threads=1"])
        .env(SOCK, &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("the child"));
    let out = lines(&mut child);
    let mut cmd = child.0.stdin.take().unwrap();
    said(&out, "any");
    let (dialed, dial) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = dialed.send(l.accept());
    });
    let (s, _) = dial.recv_timeout(Duration::from_secs(30)).expect("the child's lane never dialed").expect("accept");
    // A desk that stops reading fails the write, not the test's wait.
    s.set_write_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut relay = Relay { r: BufReader::new(s.try_clone().unwrap()), w: s };
    assert_eq!(relay.next(10_000).unwrap()["method"], "hello");
    let d = test_daemon::life("b-pump");
    let daemon = json!({ "pid": d.pid, "generation": d.generation, "boot_id": d.boot_id, "profile": null });
    relay.send(&json!({ "id": 0, "result": { "relay_boot": RelayBoot::mint([5; 16]), "features": [], "daemon": daemon } }));
    assert_eq!(relay.next(10_000).unwrap()["method"], "desk.hello");
    relay.send(&json!({ "id": 1, "result": {} }));
    let first = relay.next(10_000).unwrap();
    assert_eq!(first["method"], "desk.summary", "{first}");
    let g: GrantId = serde_json::from_value(first["params"]["windows"][0]["grant"].clone()).expect("w1's grant");

    // A read, then a verb and its replay: each answered by the pump.
    relay.send(&json!({ "id": 10, "method": "desk.call", "params": call(1, "state", json!({}), g) }));
    let state = relay.reply(10);
    assert!(state["result"]["result"]["panes"].is_array(), "{state}");
    let split = call(2, "pane.split", json!({ "side": "right" }), g);
    relay.send(&json!({ "id": 11, "method": "desk.call", "params": split }));
    let done = relay.reply(11);
    assert_eq!(done["result"]["result"], json!({ "pane": "p2" }), "{done}");
    relay.send(&json!({ "id": 12, "method": "desk.call", "params": split }));
    let again = relay.reply(12);
    assert_eq!(again["result"]["replayed"], json!(true), "{again}");

    // The split's flight lands in the child's drawn frame: nothing under
    // way, so the next verb is admissible.
    writeln!(cmd, "frame").unwrap();
    let drawn = said(&out, "drawn");
    assert!(drawn.ends_with("under way None"), "the split's flight landed, nothing under way: {drawn}");

    // The flood's kind, `scroll.to` of p2, commits through the pump before
    // STOP.
    relay.send(&json!({ "id": 13, "method": "desk.call", "params": scroll(3, "p2", g) }));
    let scrolled = relay.reply(13);
    assert_eq!((&scrolled["result"]["target"]["pane"], &scrolled["result"]["result"]), (&json!("p2"), &json!({})), "{scrolled}");

    // The UI thread held: the flood, each call admissible, all queued by
    // the lane's thread for the UI; the sentinel's answer says it has
    // handled them all.
    writeln!(cmd, "hold").unwrap();
    said(&out, "held");
    let mut sent = String::new();
    for i in 0..FLOOD {
        let frame = json!({ "id": 100 + u64::from(i), "method": "desk.call", "params": flood(i, g) });
        sent.push_str(&format!("{frame}\n"));
    }
    sent.push_str(&format!("{}\n", json!({ "id": SENTINEL, "method": "desk.call", "params": {} })));
    relay.w.write_all(sent.as_bytes()).unwrap();
    let mut refused_at_the_lane = 0;
    loop {
        let v = relay.next(30_000).expect("the lane closed");
        if v["id"] == json!(SENTINEL) {
            assert_eq!(v["error"]["code"], "bad_params", "{v}");
            break;
        }
        if v["method"] == "desk.summary" {
            continue;
        }
        // The UI is held: only the lane's thread answers.
        assert!(v["error"].is_object(), "nothing ran while the UI was held: {v}");
        refused_at_the_lane += 1;
    }
    assert_eq!(refused_at_the_lane, 0, "the lane's thread queued the whole flood for the UI");

    // STOP, in the held turn, with the flood queued.
    writeln!(cmd, "stop").unwrap();
    let took: u128 = said(&out, "stopped in").trim_end_matches(" us").parse().expect("microseconds");
    assert!(took <= STOP_MS * 1_000, "STOP took {took} µs on the UI thread, over {STOP_MS} ms");
    let at_stop = said(&out, "at stop");
    let held = at_stop.strip_suffix(" reserved 0").unwrap_or_else(|| panic!("STOP's turn: none of the flood turned yet: {at_stop}"));
    let rev = held.strip_prefix("rev ").and_then(|r| r.strip_suffix(" panes 2 committed 0"));
    assert!(rev.is_some_and(|r| r.parse::<u64>().is_ok()), "STOP's turn: two panes, nothing of the flood committed: {held}");
    let held = held.to_string();
    // The child's account, the pump free again: the same rev and panes,
    // nothing of the flood committed; a flood call handed to the window
    // now is refused and never runs.
    writeln!(cmd, "report").unwrap();
    assert_eq!(said(&out, "after"), held, "nothing admitted after STOP");
    let refused: Value = serde_json::from_str(&said(&out, "refused")).expect("the refusal");
    assert_eq!((&refused["code"], &refused["why"]), (&json!("cancelled"), &json!("grant_ended")), "{refused}");
    assert_eq!(said(&out, "then"), held, "the refused call ran nothing");
    // Then the lane's end: no flood call answered. (Not the evidence: that
    // is the child's account, above.)
    while let Some(v) = relay.next(30_000) {
        assert_eq!(v["method"], "desk.summary", "nothing more from the desk: {v}");
    }
    writeln!(cmd, "quit").unwrap();
    let status = child.end_within(&out, Duration::from_secs(30));
    assert!(status.success(), "the child: {status}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A child whose stdout closed and that lives on: the closed stdout (or
/// its reader's error) isn't its end, so [`Kid::end_within`] still holds
/// it to the deadline, then kills and reaps it, a named failure (Shady
/// #236 r3).
#[test]
fn a_child_that_closes_its_stdout_and_lives_on_is_killed_and_reaped_by_the_deadline() {
    let mut kid =
        Kid(Command::new("sh").args(["-c", "exec >&-; exec sleep 10"]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn().expect("sh"));
    let pid = libc::pid_t::try_from(kid.0.id()).expect("a pid");
    let out = lines(&mut kid);
    let within = Duration::from_millis(500);
    let t = Instant::now();
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || kid.end_within(&out, within)));
    let took = t.elapsed();
    let why = ended.expect_err("a closed stdout isn't an end");
    let why = why.downcast_ref::<String>().map_or("", String::as_str);
    assert!(why.contains("its stdout closed, no exit within 500ms"), "{why}");
    assert!(took < within + Duration::from_secs(3), "killed in {took:?}");
    // Reaped too: no zombie of that pid is left to signal.
    // SAFETY: signal 0 sends nothing; it only checks the pid.
    let left = unsafe { libc::kill(pid, 0) };
    assert_eq!((left, std::io::Error::last_os_error().raw_os_error()), (-1, Some(libc::ESRCH)), "the child {pid} reaped");
}

/// The window's rev, its panes, and how many of the flood's ids it
/// committed: the child's own account.
fn account(v: &crate::app::AppView) -> (String, usize) {
    let table = v.ctl.as_ref().map(|c| c.desk.table());
    let held = |i: u8| table.and_then(|t| t.held(&rid(FLOOD_N + i))).map(|h| h.is);
    let committed = (0..FLOOD).filter(|&i| held(i) == Some(EntryState::Committed)).count();
    let reserved = (0..FLOOD).filter(|&i| held(i).is_some()).count();
    (format!("rev {} panes {} committed {committed}", v.rev(), v.panes.iter().count()), reserved)
}

/// The desk, on gpui's real headless platform: a window as the app builds
/// it, motion Off, verbs live, Any on, dialing the parent's socket. Its
/// stdin's lines:
/// - `frame`: frames drawn, as the platform would, until nothing is under
///   way (G4), at most [`FRAMES`]; how many, and what's left, said;
/// - `hold`: its UI thread held in one turn until the next line, `stop`,
///   then STOP pressed in that turn (timed) and the window's account read
///   in it;
/// - `report`: the account again; one of the flood's calls handed to the
///   window and turned, its refusal said; the account again;
/// - anything else quits.
///
/// Run without [`SOCK`], it does nothing.
#[test]
#[ignore = "a child of the_real_pump_answers_the_lane_and_stop_is_one_short_turn"]
fn pump_child() {
    use gpui_kit::component::{Theme, ThemeMode};
    use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

    use crate::app::AppView;

    let Some(sock) = std::env::var_os(SOCK).map(PathBuf::from) else { return };
    test_daemon::set(Some((DeskId::mint([9; 16]), test_daemon::life("b-pump"))));
    let (tx, rx) = async_channel::unbounded::<String>();
    // The line after `hold` goes to the held turn, not the loop.
    let (to_held, held) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let mut holding = false;
        for l in std::io::stdin().lines() {
            let Ok(l) = l else { break };
            if holding {
                holding = false;
                let _ = to_held.send(l);
                continue;
            }
            holding = l == "hold";
            if tx.send_blocking(l).is_err() {
                return;
            }
        }
        let _ = tx.send_blocking(String::new());
    });
    gpui_kit::platform::headless().with_assets(crate::glyph::Sprites).run(move |cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
        crate::motion::Level::apply(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(900.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let (w, view) =
            crate::beat::open_window(options, cx, true, |window, cx| cx.new(|cx| AppView::new(None, Some(Vec::new()), window, cx)))
                .expect("a window");
        view.update(cx, |v, _| {
            v.dash.launch.control_flag = Some(sock.display().to_string());
            v.app_settings.split = true;
            v.verbs_live = true;
        });
        let any = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).expect("the window");
        assert!(any.is_ok(), "Any: {any:?}");
        println!("pump: any");
        cx.spawn(async move |cx| {
            let mut grant = None;
            while let Ok(l) = rx.recv().await {
                match l.as_str() {
                    "frame" => {
                        let _ = cx.update_window(w, |_, window, cx| {
                            let mut n = 0;
                            let left = loop {
                                let left = view.update(cx, |v, cx| v.world(window, cx).under_way);
                                if left.is_none() || n == FRAMES {
                                    break left;
                                }
                                window.draw(cx).clear(cx);
                                n += 1;
                            };
                            println!("pump: drawn {n} under way {left:?}");
                        });
                    }
                    "hold" => {
                        let _ = cx.update_window(w, |_, _, cx| {
                            view.update(cx, |v, cx| {
                                // The pump can't turn while this turn lasts.
                                println!("pump: held");
                                let next = held.recv_timeout(Duration::from_secs(60));
                                assert_eq!(next.as_deref(), Ok("stop"), "the held turn's next line");
                                grant = v.ctl.as_ref().and_then(|c| c.desk.grant(w1()));
                                let t = Instant::now();
                                v.control_stop(cx);
                                let took = t.elapsed().as_micros();
                                let (now, reserved) = account(v);
                                println!("pump: stopped in {took} us");
                                println!("pump: at stop {now} reserved {reserved}");
                            })
                        });
                    }
                    "report" => {
                        let _ = cx.update_window(w, |_, window, cx| {
                            view.update(cx, |v, cx| {
                                println!("pump: after {}", account(v).0);
                                let g = grant.expect("the grant STOP ended");
                                let late = flood(0, g);
                                let tx = v.control_inject();
                                let relay_boot = RelayBoot::mint([5; 16]);
                                let msg = ToDesk::Call { conn: 1, id: 7, call: Box::new(late), relay_boot, at: Instant::now() };
                                tx.send(msg).unwrap();
                                assert!(v.control_turn(window, cx), "one turn");
                                let r = v.ctl.as_mut().and_then(|c| c.kept.pop()).expect("its answer");
                                let f = r.outcome.expect_err("refused after STOP");
                                println!("pump: refused {}", f.to_json());
                                println!("pump: then {}", account(v).0);
                            })
                        });
                    }
                    _ => {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                }
            }
        })
        .detach();
    });
}
