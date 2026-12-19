//! App control on the real platform (Linux), with the window's own pump:
//! the platform smoke D2b-3's activation keeps on its checklist (Shady on
//! #229). gpui's test scheduler refuses a wake from another thread, so no
//! UI test can leave the pump to a live lane; here a child process runs the
//! desk on gpui's real headless platform (its dispatcher, its main-thread
//! queue, a window that lays out and never draws), and this test plays the
//! relay on a real socket. No turn is taken by hand: every answer below is
//! the lane's wake reaching the window's pump.
//!
//! Then STOP under a flood (§4.5: at most 16 ms on the UI thread; family
//! 4): the relay floods the lane with calls, the child presses STOP among
//! the pump's turns and says how long its turn took; nothing commits, and
//! the lane closes.

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cards_spec::control::frame::{Cmd, DeskCall};
use cards_spec::control::{BootTag, Clock, DeskId, GrantId, RelayBoot, RequestId};
use serde_json::{Value, json};

use crate::control_lane::{test_daemon, w1};

/// The child's socket: set only for the child.
const SOCK: &str = "SYNAPS_PUMP_SMOKE_SOCK";
/// STOP's budget on the UI thread (§4.5).
const STOP_MS: u128 = 16;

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

fn call(n: u8, cmd: &str, args: Value, grant: GrantId) -> DeskCall {
    DeskCall {
        request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 100 + u64::from(n) }, [n; 16]),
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
fn lines(c: &mut Child) -> mpsc::Receiver<String> {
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
    let mut child = Command::new(crate::test_exe::this_binary())
        .args(["--exact", "control_pump_tests::pump_child", "--ignored", "--nocapture", "--test-threads=1"])
        .env(SOCK, &path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("the child");
    let out = lines(&mut child);
    let mut cmd = child.stdin.take().unwrap();
    said(&out, "any");
    l.set_nonblocking(true).unwrap();
    let by = Instant::now() + Duration::from_secs(30);
    let s = loop {
        match l.accept() {
            Ok((s, _)) => break s,
            Err(_) if Instant::now() < by => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("the child's lane never dialed: {e}"),
        }
    };
    s.set_nonblocking(false).unwrap();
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

    // A flood: more calls than the lane holds for the UI, sent at once
    // (past its arrival bucket, the lane's thread refuses them itself);
    // then STOP, among the pump's turns. Each names a pane that isn't open:
    // none can commit. (`control_lane_ui_tests`' STOP with every queue
    // full times the same turn with the queue, table and ring at their
    // caps.)
    let calls = synaps_client::control::lane::TO_DESK_MAX as u8 + 16;
    let mut sent = String::new();
    for n in 0..calls {
        let c = call(20 + n, "pane.close", json!({ "_": ["p99"] }), g);
        sent.push_str(&format!("{}\n", json!({ "id": 100 + u64::from(n), "method": "desk.call", "params": c })));
    }
    relay.w.write_all(sent.as_bytes()).unwrap();
    writeln!(cmd, "stop").unwrap();
    let took: u128 = said(&out, "stopped in").trim_end_matches(" us").parse().expect("microseconds");
    assert!(took <= STOP_MS * 1_000, "STOP took {took} µs on the UI thread, over {STOP_MS} ms");
    // What the relay reads now: answers to calls turned before STOP or
    // refused at the lane's thread (its arrival bucket), none committed,
    // and summaries; then the lane's end.
    while let Some(v) = relay.next(30_000) {
        if v["method"] != "desk.summary" {
            assert!(v["error"].is_object(), "nothing commits: {v}");
        }
    }
    writeln!(cmd, "quit").unwrap();
    let by = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < by, "the child never quit");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "the child: {status}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The desk, on gpui's real headless platform: a window as the app builds
/// it, verbs live, Any on, dialing the parent's socket. Its stdin's lines:
/// `stop` presses STOP (its turn timed); anything else quits. Run without
/// [`SOCK`], it does nothing.
#[test]
#[ignore = "a child of the_real_pump_answers_the_lane_and_stop_is_one_short_turn"]
fn pump_child() {
    use gpui_kit::component::{Theme, ThemeMode};
    use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

    use crate::app::AppView;

    let Some(sock) = std::env::var_os(SOCK).map(PathBuf::from) else { return };
    test_daemon::set(Some((DeskId::mint([9; 16]), test_daemon::life("b-pump"))));
    let (tx, rx) = async_channel::unbounded::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lines() {
            let Ok(l) = l else { break };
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
            while let Ok(l) = rx.recv().await {
                if l == "stop" {
                    let _ = cx.update_window(w, |_, _, cx| {
                        view.update(cx, |v, cx| {
                            let t = Instant::now();
                            v.control_stop(cx);
                            println!("pump: stopped in {} us", t.elapsed().as_micros());
                        })
                    });
                    continue;
                }
                cx.update(|cx| cx.quit());
                return;
            }
        })
        .detach();
    });
}
