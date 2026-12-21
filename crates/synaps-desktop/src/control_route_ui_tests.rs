//! App control's verbs from the lane (D2a-3, D2a-4, DESIGN v4.1 §2.2,
//! §2.3, §3.3, §3.5, §3.6): each verb runs in the window's turn and
//! answers its receipt, with the view's `rev`; `--if-rev` is a
//! compare-and-set; a refusal says what the wire says; a replay answers
//! the first receipt and runs nothing; and, over a relay on a real
//! socket, Any, a verb, its replay and STOP. The waits (§3.5, §4.4 G4 and
//! G5): a call waits out a gesture or the pointer's lease, held and not
//! run, then runs once; a wait that runs out is `busy`; STOP cuts one.

use cards_spec::control::frame::{Cmd, DeskCall, EntryState, Failure};
use cards_spec::control::target::Target;
use cards_spec::control::{BootTag, Clock, Code, Fault, GrantId, PaneId as Pid, RelayBoot, RequestId, Why};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, px, size};
use serde_json::{Value, json};
use synaps_client::control::{Reply, ToDesk};

use super::control_lane_ui_tests::{any, call, stop_key, turn};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::control_lane::w1;
use crate::motion::Level;
use crate::palette::AppAct;

/// [`built`], its verbs live, as these tests turn them on.
pub(super) fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view) = built(cx);
    view.update(cx, |v, _| v.verbs_live = true);
    (w, view)
}

/// A window as the app builds one (`AppView::new`; verbs not live), as
/// the kit opens it, 1440 × 900 and Motion off, with nothing in it: no
/// demo, so nothing needs the user and no pane is frozen (the demo's chats
/// ask, which freezes their pane and holds the rail).
pub(super) fn built(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(900.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(Vec::new()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a test window")
    });
    cx.run_until_parked();
    motion_level(cx, &view, Level::Off);
    settle(cx, w, 8);
    (w, view)
}

/// `call`, aimed at `pane` (`--pane`) and at `rev` (`--if-rev`).
pub(super) fn aimed(cmd: &str, args: Value, pane: Option<&str>, if_rev: Option<u64>, grant: GrantId, n: u8) -> ToDesk {
    let mut m = call(cmd, args, grant, n);
    let ToDesk::Call { call: c, .. } = &mut m else { unreachable!("a call") };
    c.target = pane.map(|p| Target { pane: Some(Pid::parse(p).expect("a pane")), ..Target::default() });
    c.if_rev = if_rev;
    m
}

pub(super) fn ok(r: Option<Reply>) -> Value {
    r.expect("answered").outcome.unwrap_or_else(|f| panic!("refused: {f:?}"))
}

pub(super) fn err(r: Option<Reply>) -> Failure {
    r.expect("answered").outcome.expect_err("refused")
}

/// Split panes on in this window's settings (the split-on lane's default).
pub(super) fn split_on(cx: &mut TestAppContext, view: &Entity<AppView>, on: bool) {
    view.update(cx, |v, cx| {
        v.app_settings.split = on;
        cx.notify();
    });
}

pub(super) fn panes(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.panes.iter().count())
}

pub(super) fn rev(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.rev())
}

fn toggle_rail(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.app_act(AppAct::ToggleRail, window, cx))).unwrap();
    settle(cx, w, 8);
}

/// Shady #229 B1: verbs stay off in production until D2b-3's re-aim and
/// change marks land. A window as the app builds it, Any on and split
/// panes on, refuses every verb `unsupported: phase`, as before D2a-3,
/// args good or bad, and nothing changes. Each refusal is a refused entry.
#[gpui_kit::test]
fn a_built_window_refuses_every_verb_until_verbs_are_live(cx: &mut TestAppContext) {
    let (w, view) = built(cx);
    assert!(!view.read_with(cx, |v, _| v.verbs_live), "off as the app builds a window");
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let (r0, rail) = (rev(cx, &view), view.read_with(cx, |v, _| v.panels.rail_collapsed));
    let verbs = [
        ("pane.split", json!({ "side": "right" })),
        ("pane.close", json!({ "_": ["p1"] })),
        ("panel.set", json!({ "rail": if rail { "open" } else { "closed" } })),
        ("scroll.to", json!({ "_": ["top"] })),
        ("session.open", json!({ "_": ["20261101-000000-ab12"] })),
        ("tab.show", json!({ "next": true })),
        ("tab.close", json!({ "_": ["t1"] })),
        ("view.open", json!({ "_": ["usage"] })),
        ("pane.split", json!({ "side": "left", "nope": 1 })),
    ];
    for (n, (cmd, args)) in verbs.into_iter().enumerate() {
        let f = err(turn(cx, w, &view, call(cmd, args.clone(), g, n as u8 + 1)));
        assert_eq!(
            (f.fault, f.message),
            (Fault::with(Code::Unsupported, Why::Phase), format!("{cmd} comes in a later phase of the desk")),
            "{cmd} {args}"
        );
    }
    assert_eq!((panes(cx, &view), rev(cx, &view)), (1, r0), "nothing changed");
    assert_eq!(view.read_with(cx, |v, _| v.panels.rail_collapsed), rail);
    view.read_with(cx, |v, _| {
        let c = v.ctl.as_ref().unwrap();
        assert!(v.control_on(), "Any stayed on");
        assert_eq!(c.desk.table().len(), 9, "each a refused entry");
    });
}

/// §3.3: the four verbs from the lane. A split answers its new pane and
/// the pane it split, focus kept; a scroll of a named pane runs, of the
/// default (focused) one is refused; a side closes; a named pane closes,
/// then is `not_found`; the last, focused pane never closes. Each commit
/// answers the view's `rev` right after it.
#[gpui_kit::test]
fn each_verb_runs_from_the_lane(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let focus = view.read_with(cx, |v, _| v.panes.focused);
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!((&r["result"], &r["target"]["pane"], r.get("replayed")), (&json!({ "pane": "p2" }), &json!("p1"), None), "{r}");
    assert_eq!(r["rev"], json!(rev(cx, &view)), "the view's rev, right after the commit");
    assert_eq!(panes(cx, &view), 2);
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), focus, "the focus stays");
    let r = ok(turn(cx, w, &view, aimed("scroll.to", json!({ "_": ["bottom"] }), Some("p2"), None, g, 2)));
    assert_eq!((&r["result"], &r["target"]["pane"]), (&json!({}), &json!("p2")), "{r}");
    let f = err(turn(cx, w, &view, call("scroll.to", json!({ "_": ["bottom"] }), g, 3)));
    assert_eq!(f.fault, Fault::with(Code::NotAllowed, Why::FocusedPane), "no --pane: the focused pane, the user's");
    assert!(f.message.starts_with("p1 is the focused pane"), "{}", f.message);
    assert!(!view.read_with(cx, |v, _| v.panels.rail_collapsed), "the rail open");
    let r = ok(turn(cx, w, &view, call("panel.set", json!({ "rail": "closed" }), g, 4)));
    assert_eq!((&r["result"], r["target"].get("pane")), (&json!({}), None), "the window's: {r}");
    assert!(view.read_with(cx, |v, _| v.panels.rail_collapsed), "closed");
    assert_eq!(r["rev"], json!(rev(cx, &view)));
    let r = ok(turn(cx, w, &view, call("pane.close", json!({ "_": ["p2"] }), g, 5)));
    assert_eq!((&r["result"], &r["target"]["pane"]), (&json!({}), &json!("p2")), "named as it was: {r}");
    assert_eq!(panes(cx, &view), 1);
    assert_eq!(r["rev"], json!(rev(cx, &view)));
    let f = err(turn(cx, w, &view, call("pane.close", json!({ "_": ["p2"] }), g, 6)));
    assert_eq!((f.fault, f.message.as_str()), (Fault::plain(Code::NotFound), "p2 isn't open in this window: read state"));
    let f = err(turn(cx, w, &view, call("pane.close", json!({ "pane": "p1" }), g, 7)));
    assert_eq!(f.fault, Fault::with(Code::NotAllowed, Why::FocusedPane));
    assert_eq!(panes(cx, &view), 1);
}

/// §2.2: `--if-rev` is a compare-and-set on the window's `rev`, computed
/// in the turn: another rev is `stale`, with the one it's at, and nothing
/// runs; the same one runs.
#[gpui_kit::test]
fn if_rev_is_a_compare_and_set(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let r0 = rev(cx, &view);
    let f = err(turn(cx, w, &view, aimed("pane.split", json!({}), None, Some(r0 + 1), g, 1)));
    assert_eq!(f.fault, Fault::plain(Code::Stale));
    assert_eq!(f.to_json()["rev"], json!(r0), "on the wire");
    assert_eq!((f.message, f.extra.get("rev")), (format!("w1 is at rev {r0}"), Some(&json!(r0))));
    assert_eq!(panes(cx, &view), 1, "nothing ran");
    // The user moves the layout: the rev the agent read is stale too.
    toggle_rail(cx, w, &view);
    let f = err(turn(cx, w, &view, aimed("pane.split", json!({}), None, Some(r0), g, 2)));
    assert_eq!((f.fault, f.extra.get("rev")), (Fault::plain(Code::Stale), Some(&json!(r0 + 1))));
    let r = ok(turn(cx, w, &view, aimed("pane.split", json!({}), None, Some(r0 + 1), g, 3)));
    assert_eq!((&r["result"], &r["rev"]), (&json!({ "pane": "p2" }), &json!(r0 + 2)));
    assert_eq!(panes(cx, &view), 2);
}

/// §3.5: what the desk refuses, the wire says: split panes off is
/// `unsupported: split_off`; args the Spec doesn't take are
/// `bad_params`; a chat that isn't live is D2b-2's `unsupported: not_live`
/// (D2a-4). Each is a refused entry: its retry is judged afresh.
#[gpui_kit::test]
fn a_refusal_says_what_the_wire_says(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, false);
    let g = any(cx, w, &view);
    let f = err(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!(f.fault, Fault::with(Code::Unsupported, Why::SplitOff));
    assert_eq!(f.to_json()["why"], "split_off");
    let f = err(turn(cx, w, &view, call("pane.split", json!({ "side": "left" }), g, 2)));
    assert_eq!((f.fault, f.message.as_str()), (Fault::plain(Code::BadParams), "side: right or down"));
    let f = err(turn(cx, w, &view, call("session.open", json!({ "_": ["20261101-000000-ab12"] }), g, 3)));
    assert_eq!(f.fault, Fault::with(Code::Unsupported, Why::NotLive));
    assert_eq!(f.to_json()["why"], "not_live");
    let held = |cx: &mut TestAppContext, n: u8| {
        let ToDesk::Call { call: c, .. } = call("pane.split", json!({}), g, n) else { unreachable!() };
        view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.table().held(&c.request_id).map(|h| h.is))
    };
    assert_eq!((held(cx, 1), held(cx, 2), held(cx, 3)), (Some(EntryState::Refused), Some(EntryState::Refused), Some(EntryState::Refused)));
    // Split panes switched on, the same id is judged afresh, and runs.
    split_on(cx, &view, true);
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!((&r["result"], r.get("replayed")), (&json!({ "pane": "p2" }), None), "run, not replayed: {r}");
    assert_eq!(held(cx, 1), Some(EntryState::Committed));
    assert_eq!(panes(cx, &view), 2);
}

/// §3.6: the same id again answers the first receipt whole, `replayed`,
/// and runs nothing, even after the user has moved the layout on.
#[gpui_kit::test]
fn a_replay_answers_the_first_receipt_and_runs_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let strip = |mut v: Value| {
        assert_eq!(v.as_object_mut().unwrap().remove("replayed"), Some(json!(true)), "replayed");
        v
    };
    let first = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!(first.get("replayed"), None, "the first answer: run, not replayed");
    let again = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    let want = first.clone();
    assert_eq!(strip(again), want, "the first receipt, whole");
    assert_eq!(panes(cx, &view), 2, "nothing ran again");
    toggle_rail(cx, w, &view);
    assert!(rev(cx, &view) > first["rev"].as_u64().unwrap(), "the user moved the layout");
    let third = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!(strip(third), want, "the receipt as it was kept");
    assert_eq!(panes(cx, &view), 2);
    let log = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.audit().log(w1(), 10, None));
    let replayed: Vec<bool> = log["entries"].as_array().unwrap().iter().map(|l| l["replayed"].as_bool().unwrap_or(false)).collect();
    assert_eq!(replayed, [false, true, true], "{log}");
}

/// A relay on a real socket (the desk dials it): frames written, and the
/// desk's lines read, each whole.
pub(crate) struct Relay {
    r: std::io::BufReader<std::os::unix::net::UnixStream>,
    w: std::os::unix::net::UnixStream,
    line: String,
    /// The last whole line read, as it came.
    last: String,
    /// The socket's folder, gone with the relay.
    dir: std::path::PathBuf,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A relay on a real socket at the window's `--control-socket`, the
/// window's Any switched on (its grant) and the lane dialed, its hello
/// answered; the window's turns taken by hand ([`Relay::reply`]): the test
/// scheduler takes no wake from the lane's thread.
pub(crate) fn lane_up(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, name: &str) -> (Relay, GrantId) {
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("synaps-control-{name}-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.sock");
    let l = UnixListener::bind(&path).unwrap();
    l.set_nonblocking(true).unwrap();
    view.update(cx, |v, _| v.dash.launch.control_flag = Some(path.display().to_string()));
    let g = any(cx, w, view);
    cx.run_until_parked();
    let by = Instant::now() + Duration::from_secs(5);
    let s = loop {
        match l.accept() {
            Ok((s, _)) => break s,
            Err(_) if Instant::now() < by => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("never dialed: {e}"),
        }
    };
    s.set_nonblocking(false).unwrap();
    view.update(cx, |v, _| v.control_by_hand());
    let mut relay = Relay { r: std::io::BufReader::new(s.try_clone().unwrap()), w: s, line: String::new(), last: String::new(), dir };
    assert_eq!(relay.next(5_000).unwrap()["method"], "hello");
    // The desk's own daemon: the relay serves it.
    let daemon = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any's state").daemon.clone());
    relay.send(json!({ "id": 0, "result": {
        "relay_boot": RelayBoot::mint([5; 16]), "features": [],
        "daemon": { "pid": daemon.pid, "generation": daemon.generation, "boot_id": daemon.boot_id, "profile": null },
    } }));
    assert_eq!(relay.next(5_000).unwrap()["method"], "desk.hello");
    relay.send(json!({ "id": 1, "result": {} }));
    (relay, g)
}

/// A `desk.call` of `cmd` with `args`, aimed at `target`, routed under
/// `grant`: its id the `n`th.
pub(crate) fn desk_call(cmd: &str, args: Value, target: Value, grant: GrantId, n: u8) -> DeskCall {
    DeskCall {
        request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 40 + u64::from(n) }, [n; 16]),
        target: (!target.is_null()).then(|| serde_json::from_value::<Target>(target).expect("a target")),
        cmd: Cmd::parse(cmd).unwrap(),
        args: args.as_object().unwrap().clone(),
        if_rev: None,
        wait_ms: 0,
        deadline_ms: 10_000,
        window: w1(),
        grant,
        peer_pid: None,
    }
}

impl Relay {
    pub(crate) fn send(&mut self, v: Value) {
        use std::io::Write as _;
        self.w.write_all(format!("{v}\n").as_bytes()).unwrap();
    }

    /// The desk's next line within `ms`: `Err(true)` if the desk closed
    /// the lane, `Err(false)` if nothing came.
    pub(crate) fn next(&mut self, ms: u64) -> Result<Value, bool> {
        use std::io::BufRead as _;
        self.r.get_ref().set_read_timeout(Some(std::time::Duration::from_millis(ms))).unwrap();
        match self.r.read_line(&mut self.line) {
            Ok(0) => Err(true),
            Ok(_) if self.line.ends_with('\n') => {
                let v = serde_json::from_str(&self.line).unwrap();
                self.last = std::mem::take(&mut self.line);
                Ok(v)
            }
            Ok(_) | Err(_) => Err(false),
        }
    }

    /// The relay's connection ends, as a desk disconnect does or a relay
    /// reload does: a listener at the same path for the lane's redial
    /// first, then the connection shut. The lane sees its end at once
    /// (`ToDesk::Closed`, queued behind anything it read before it) and
    /// dials again on its own backoff (`REDIAL_MS`, 1 s first).
    pub(crate) fn cut(&mut self) -> std::os::unix::net::UnixListener {
        let path = self.dir.join("c.sock");
        let _ = std::fs::remove_file(&path);
        let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
        l.set_nonblocking(true).unwrap();
        let _ = self.w.shutdown(std::net::Shutdown::Both);
        l
    }

    /// The lane's redial taken at `l` ([`Relay::cut`]'s), the window
    /// taking its turns meanwhile (the lane's end among them), its hello
    /// answered as the relay booted `boot` says (the same boot: the same
    /// relay; another: a reload) and its `desk.hello`. 10 s at most.
    pub(crate) fn accept(
        &mut self,
        cx: &mut TestAppContext,
        w: AnyWindowHandle,
        view: &Entity<AppView>,
        l: std::os::unix::net::UnixListener,
        boot: RelayBoot,
    ) {
        use std::time::{Duration, Instant};
        let by = Instant::now() + Duration::from_secs(10);
        let s = loop {
            cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
            match l.accept() {
                Ok((s, _)) => break s,
                Err(_) if Instant::now() < by => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => panic!("never dialed again: {e}"),
            }
        };
        s.set_nonblocking(false).unwrap();
        (self.r, self.w, self.line, self.last) = (std::io::BufReader::new(s.try_clone().unwrap()), s, String::new(), String::new());
        assert_eq!(self.next(5_000).unwrap()["method"], "hello");
        let daemon = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any's state").daemon.clone());
        self.send(json!({ "id": 0, "result": {
            "relay_boot": boot, "features": [],
            "daemon": { "pid": daemon.pid, "generation": daemon.generation, "boot_id": daemon.boot_id, "profile": null },
        } }));
        assert_eq!(self.next(5_000).unwrap()["method"], "desk.hello");
        self.send(json!({ "id": 1, "result": {} }));
    }

    /// [`Relay::cut`], then [`Relay::accept`]: the connection ends and the
    /// lane's redial is answered as `boot`'s relay.
    pub(crate) fn redial(&mut self, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, boot: RelayBoot) {
        let l = self.cut();
        self.accept(cx, w, view, l, boot);
    }

    /// The reply to frame `id`, the window taking its turns meanwhile
    /// (summaries passed over); 5 s at most.
    pub(crate) fn reply(&mut self, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, id: u64) -> Value {
        let by = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
            settle(cx, w, 8);
            match self.next(50) {
                Ok(v) if v["id"] == json!(id) => return v,
                Ok(v) => assert_eq!(v["method"], "desk.summary", "{v}"),
                Err(closed) => assert!(!closed && std::time::Instant::now() < by, "no reply to {id} (closed: {closed})"),
            }
        }
    }
}

/// D2's 8a, round 5 (Shady #254 R3-2): `state` over the real lane, its
/// answer made on the lane's thread, is what `state` read directly says,
/// byte for byte. And the window's close ends its grant in the fences
/// before its lane goes: a read made under it and not yet written is
/// refused at its write, never written (the client's
/// `the_desks_teardown_refuses_a_read_being_made_and_the_lane_ends`), and
/// the relay sees the lane end.
#[gpui_kit::test]
fn state_over_the_lane_is_states_and_closing_the_window_ends_its_grant(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let (mut relay, g) = lane_up(cx, w, &view, "state-close");
    relay.send(json!({ "id": 5, "method": "desk.call", "params": desk_call("state", json!({}), Value::Null, g, 3) }));
    let got = relay.reply(cx, w, &view, 5);
    let direct = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| v.control_state(&v.ctl_names, Some(g), &serde_json::Map::new(), window, cx).expect("state"))
        })
        .unwrap();
    assert!(direct["panes"].is_array(), "{direct}");
    assert_eq!(got["result"]["result"], direct, "state's");
    // Byte for byte, as the relay read it: the line the frame writes for
    // this answer with `state` read directly as its result. The frame sorts
    // every object's keys (`frame::reply`); `direct` has the export's own
    // order (serde_json's `preserve_order`, which gpui turns on).
    let mut want = got["result"].clone();
    want["result"] = direct;
    assert_eq!(relay.last, cards_spec::control::frame::reply(5, Ok(&want)), "state's, byte for byte");
    let fences = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any's state").desk.fences().clone());
    assert!(fences.grant(w1()).is_some(), "Any on");
    let gone = view.downgrade();
    cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
    drop(view);
    // Its release runs as the app's effects are flushed.
    cx.update(|_| {});
    cx.run_until_parked();
    assert!(gone.upgrade().is_none(), "the window's view is gone");
    assert_eq!(fences.grant(w1()), None, "the window closed: its grant ended in the fences");
    let by = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match relay.next(200) {
            Ok(v) => assert_eq!(v["method"], "desk.summary", "{v}"),
            Err(true) => break,
            Err(false) => assert!(std::time::Instant::now() < by, "the lane never ended"),
        }
    }
}

/// End to end, over a relay on a real socket: Any; a verb call; its
/// committed receipt with the view's `rev`; the same id again, the
/// identical receipt and no second run; STOP, which closes the lane and
/// keeps what committed.
#[gpui_kit::test]
fn a_verb_over_the_lane_commits_once_and_stop_ends_it(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let (mut relay, g) = lane_up(cx, w, &view, "route");
    let split = desk_call("pane.split", json!({ "side": "right" }), Value::Null, g, 9);
    relay.send(json!({ "id": 7, "method": "desk.call", "params": split }));
    let first = relay.reply(cx, w, &view, 7);
    let got = &first["result"];
    assert_eq!((&got["result"], &got["target"]["pane"], got.get("replayed")), (&json!({ "pane": "p2" }), &json!("p1"), None), "{first}");
    assert_eq!(got["rev"], json!(rev(cx, &view)), "committed, with the view's rev");
    assert_eq!(got["request_id"], json!(split.request_id), "{first}");
    assert_eq!(panes(cx, &view), 2);
    relay.send(json!({ "id": 8, "method": "desk.call", "params": split }));
    let again = relay.reply(cx, w, &view, 8);
    let mut want = got.clone();
    want["replayed"] = json!(true);
    assert_eq!(again["result"], want, "the identical receipt, replayed");
    assert_eq!(panes(cx, &view), 2, "no second run");
    stop_key(cx, w);
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        match relay.next(100) {
            Err(true) => break,
            Ok(v) => assert_eq!(v["method"], "desk.summary", "after STOP, only summaries: {v}"),
            Err(false) => assert!(Instant::now() < by, "STOP never closed the lane"),
        }
    }
    view.read_with(cx, |v, _| {
        assert!(!v.control_on(), "STOP ended the grant");
        let c = v.ctl.as_ref().expect("the committed entry keeps it until it expires");
        assert_eq!(c.desk.table().held(&split.request_id).map(|h| h.is), Some(EntryState::Committed), "committed stays committed");
        assert_eq!(v.panes.iter().count(), 2, "what committed is the user's layout");
    });
}

/// `call`, with `--wait` `wait_ms` and its deadline 10 s past it, as the
/// CLI sends them.
fn waiting(cmd: &str, args: Value, grant: GrantId, n: u8, wait_ms: u64) -> ToDesk {
    let mut m = call(cmd, args, grant, n);
    let ToDesk::Call { call: c, .. } = &mut m else { unreachable!("a call") };
    c.wait_ms = wait_ms;
    c.deadline_ms = wait_ms + 10_000;
    m
}

/// The pump, by hand: the window's turns until it has nothing to do; what
/// the desk answered meanwhile.
fn pumped(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Vec<Reply> {
    let mut turns = 0;
    while cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap() {
        turns += 1;
        assert!(turns < 64, "the pump never ran dry");
        settle(cx, w, 2);
    }
    view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("Any's state").kept))
}

/// The palette, opened or closed as the user does: open, it's G4's
/// gesture.
fn palette(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, open: bool) {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| match open {
            true => v.open_palette(crate::palette::Mode::Commands, window, cx),
            false => v.close_palette(window, cx),
        })
    })
    .unwrap();
    settle(cx, w, 8);
}

/// Call `n`'s entry at the desk, as `desk.seen` says it.
fn entry(cx: &mut TestAppContext, view: &Entity<AppView>, g: GrantId, n: u8) -> Option<EntryState> {
    let ToDesk::Call { call: c, .. } = call("pane.split", json!({}), g, n) else { unreachable!() };
    view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.table().held(&c.request_id).map(|h| h.is))
}

/// G4 (§4.4, §3.5): with the palette open, `pane.split --wait 5s` is held,
/// not answered and not run: its entry Waiting. Nothing changing, the pump
/// runs nothing; the palette closing is the event, and the call runs once,
/// within its wait, answering its receipt.
#[gpui_kit::test]
fn a_call_waits_out_a_gesture_then_runs_once(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let lit = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().lit);
    palette(cx, w, &view, true);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 5_000)), None, "held");
    assert_eq!((entry(cx, &view, g, 1), panes(cx, &view)), (Some(EntryState::Waiting), 1), "reserved, not run");
    let t0 = lit(cx);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert!(pumped(cx, w, &view).is_empty(), "the palette still open: nothing runs");
    assert_eq!((entry(cx, &view, g, 1), lit(cx)), (Some(EntryState::Waiting), t0), "nothing answered: the chip as it was");
    palette(cx, w, &view, false);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let rs = pumped(cx, w, &view);
    assert_eq!(lit(cx), Some(cx.executor().now()), "its answer lights the chip");
    assert_eq!(rs.len(), 1, "{rs:?}");
    let r = rs[0].outcome.as_ref().expect("committed");
    assert_eq!((&r["result"], r.get("replayed"), rs[0].id), (&json!({ "pane": "p2" }), None, 1), "{r}");
    assert_eq!((entry(cx, &view, g, 1), panes(cx, &view)), (Some(EntryState::Committed), 2));
    assert!(pumped(cx, w, &view).is_empty(), "nothing left");
}

/// §3.5: the wait runs out on the window's one timer, armed for its end:
/// one last run there, then `busy: gesture`, nothing changed, the entry
/// Refused. `--wait 0` is answered at once, as before.
#[gpui_kit::test]
fn a_wait_that_runs_out_is_busy_on_the_windows_timer(cx: &mut TestAppContext) {
    use std::time::Duration;
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    palette(cx, w, &view, true);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 2_000)), None);
    assert!(pumped(cx, w, &view).is_empty());
    let woke = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().woke);
    cx.executor().advance_clock(Duration::from_millis(1_999));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().woke), woke, "not yet");
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().woke), woke + 1, "the timer, at the wait's end");
    let rs = pumped(cx, w, &view);
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0].outcome.as_ref().expect_err("busy").fault, Fault::with(Code::Busy, Why::Gesture));
    assert_eq!((entry(cx, &view, g, 1), panes(cx, &view)), (Some(EntryState::Refused), 1));
    let f = err(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 2, 0)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Gesture), "no wait: at once");
    // A refusal that doesn't clear by itself never waits, whatever --wait.
    let f = err(turn(cx, w, &view, waiting("pane.close", json!({ "_": ["p99"] }), g, 3, 5_000)));
    assert_eq!(f.fault.code(), Code::NotFound, "at once: {f:?}");
}

/// G5 (§4.4): the pointer parked over what the split changes holds the
/// call; the desk's next wake is the lease's end, and there, the lease
/// gone, the call runs.
#[gpui_kit::test]
fn a_call_waits_out_the_pointers_lease(cx: &mut TestAppContext) {
    use std::time::{Duration, Instant};
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    view.update(cx, |v, _| v.lane.pointer = Some(crate::control::Pointer { at: (720., 450.), moved: Instant::now() }));
    let at = cx.executor().now();
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 5_000)), None, "held: busy: pointer");
    let wake = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.next_wake()).expect("a wake");
    let lease = crate::lease::LEASE;
    assert!(wake > at + lease - Duration::from_millis(500) && wake <= at + lease, "the lease's end: {:?}", wake - at);
    assert_eq!(panes(cx, &view), 1);
    // The lease ends: no move since.
    view.update(cx, |v, _| v.lane.pointer.as_mut().unwrap().moved = Instant::now() - lease - Duration::from_millis(1));
    cx.executor().advance_clock(wake - cx.executor().now());
    cx.run_until_parked();
    let rs = pumped(cx, w, &view);
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert!(rs[0].outcome.is_ok(), "{:?}", rs[0].outcome);
    assert_eq!(panes(cx, &view), 2);
}

/// A prompt on the window's one pane, raised (`on`) or answered, as the
/// daemon's events do it: while it waits the pane is frozen (G2).
fn prompt(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, on: bool) {
    use synaps_client::protocol::{PromptRequest, SessionEvent};
    let ev = match on {
        true => {
            let request = PromptRequest {
                id: 41,
                kind: json!("confirm"),
                title: "Allow?".into(),
                prompt: "Run the tests".into(),
                raised_at: None,
                confirm_scope: None,
            };
            SessionEvent::Prompt { request }
        }
        false => SessionEvent::PromptResolved { prompt_id: 41 },
    };
    view.update(cx, |v, cx| {
        v.model.transcript.apply(&ev);
        cx.notify();
    });
    settle(cx, w, 8);
}

/// Both sides shut, as the user shuts them: a split closes neither, so
/// only the pane's own freeze can hold it.
fn shut(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (true, true);
        cx.notify();
    });
    settle(cx, w, 8);
}

/// G2 waits too (§3.5 "a pane that needs you", §4.4; Shady #240 B1):
/// `pane.split --wait 5s` beside the pane with a prompt is held, and
/// nothing changes while it's frozen; the prompt answered is the event,
/// and the call runs once, a second into its five. `--wait 0` is
/// `busy: needs_you` at once.
#[gpui_kit::test]
fn a_call_waits_out_a_frozen_pane_then_runs_once(cx: &mut TestAppContext) {
    use std::time::Duration;
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    shut(cx, w, &view);
    prompt(cx, w, &view, true);
    let f = err(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 0)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::NeedsYou), "no wait: at once");
    let r0 = rev(cx, &view);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 2, 5_000)), None, "held");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(pumped(cx, w, &view).is_empty(), "still frozen: nothing runs");
    assert_eq!((entry(cx, &view, g, 2), panes(cx, &view), rev(cx, &view)), (Some(EntryState::Waiting), 1, r0), "nothing changed");
    view.read_with(cx, |v, _| assert_eq!(v.model.transcript.pending_prompts().len(), 1, "the prompt still the user's"));
    prompt(cx, w, &view, false);
    let rs = pumped(cx, w, &view);
    assert_eq!(rs.len(), 1, "answered, it runs at once, before its wait ends: {rs:?}");
    let r = rs[0].outcome.as_ref().expect("committed");
    assert_eq!((&r["result"], rs[0].id), (&json!({ "pane": "p2" }), 2), "{r}");
    assert_eq!((entry(cx, &view, g, 2), panes(cx, &view)), (Some(EntryState::Committed), 2));
    assert!(pumped(cx, w, &view).is_empty(), "once");
}

/// G2's other half (§4.4): a side that holds attention, the rail with a
/// chat that needs you, holds `panel.set --rail closed`, and the rail
/// stays. The chat answered (no longer NEEDS YOU) is the event: the call
/// runs once, before its wait ends.
#[gpui_kit::test]
fn a_call_waits_out_a_side_that_holds_attention(cx: &mut TestAppContext) {
    use std::time::Duration;
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let asks = |cx: &mut TestAppContext, n: usize| {
        view.update(cx, |v, cx| {
            v.panels.rail_collapsed = false;
            match v.model.sessions.iter_mut().find(|s| s.id == "20261101-000000-ab12") {
                Some(s) => s.awaiting_input = n,
                None => v.model.sessions.push(synaps_client::SessionMeta {
                    id: "20261101-000000-ab12".into(),
                    awaiting_input: n,
                    ..Default::default()
                }),
            }
            cx.notify();
        });
        settle(cx, w, 8);
    };
    let rail = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.panels.rail_collapsed);
    asks(cx, 1);
    assert_eq!(turn(cx, w, &view, waiting("panel.set", json!({ "rail": "closed" }), g, 1, 5_000)), None, "held");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(pumped(cx, w, &view).is_empty(), "the chat still asks: nothing runs");
    assert_eq!((entry(cx, &view, g, 1), rail(cx)), (Some(EntryState::Waiting), false), "the rail stays");
    asks(cx, 0);
    let rs = pumped(cx, w, &view);
    assert_eq!(rs.len(), 1, "answered, it runs at once: {rs:?}");
    assert!(rs[0].outcome.is_ok(), "{:?}", rs[0].outcome);
    assert_eq!((entry(cx, &view, g, 1), rail(cx)), (Some(EntryState::Committed), true));
}

/// A wait on G2 that runs out answers the refusal as it stands then
/// (§3.5): the prompt answered while a gesture began, it's
/// `busy: gesture`, and nothing ran.
#[gpui_kit::test]
fn a_wait_on_a_frozen_pane_runs_out_on_the_busy_it_ends_on(cx: &mut TestAppContext) {
    use std::time::Duration;
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    shut(cx, w, &view);
    prompt(cx, w, &view, true);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 2_000)), None);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(pumped(cx, w, &view).is_empty());
    prompt(cx, w, &view, false);
    palette(cx, w, &view, true);
    assert!(pumped(cx, w, &view).is_empty(), "thawed, but a gesture: it waits on");
    assert_eq!(entry(cx, &view, g, 1), Some(EntryState::Waiting));
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let rs = pumped(cx, w, &view);
    assert_eq!(rs.len(), 1, "{rs:?}");
    assert_eq!(rs[0].outcome.as_ref().expect_err("busy").fault, Fault::with(Code::Busy, Why::Gesture));
    assert_eq!((entry(cx, &view, g, 1), panes(cx, &view)), (Some(EntryState::Refused), 1));
}

/// STOP or Off cuts a call waiting on G2 (§4.5): `cancelled: stopped` or
/// `grant_ended` in that turn, and it never runs once the pane thaws.
fn frozen_then_cut(cx: &mut TestAppContext, stop: bool) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    shut(cx, w, &view);
    prompt(cx, w, &view, true);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 5_000)), None);
    view.update(cx, |v, cx| if stop { v.control_stop(cx) } else { v.control_off(cx) });
    let kept = view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("its entry lingers").kept));
    let why = if stop { Why::Stopped } else { Why::GrantEnded };
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].outcome.as_ref().expect_err("cut").fault, Fault::with(Code::Cancelled, why));
    assert_eq!(entry(cx, &view, g, 1), Some(EntryState::Dead));
    prompt(cx, w, &view, false);
    assert!(pumped(cx, w, &view).is_empty());
    assert_eq!(panes(cx, &view), 1, "it never ran");
}

#[gpui_kit::test]
fn stop_cuts_a_call_waiting_on_a_frozen_pane(cx: &mut TestAppContext) {
    frozen_then_cut(cx, true);
}

#[gpui_kit::test]
fn off_cuts_a_call_waiting_on_a_frozen_pane(cx: &mut TestAppContext) {
    frozen_then_cut(cx, false);
}

/// STOP cuts a waiting call cleanly (§4.5): answered `cancelled: stopped`
/// in STOP's turn, before the lane goes; it never runs, however the
/// window changes after.
#[gpui_kit::test]
fn stop_cuts_a_waiting_call_and_it_never_runs(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    palette(cx, w, &view, true);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 5_000)), None);
    view.update(cx, |v, cx| v.control_stop(cx));
    let kept = view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().expect("its entry lingers").kept));
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].outcome.as_ref().expect_err("cut").fault, Fault::with(Code::Cancelled, Why::Stopped));
    assert_eq!(entry(cx, &view, g, 1), Some(EntryState::Dead));
    palette(cx, w, &view, false);
    assert!(pumped(cx, w, &view).is_empty());
    assert_eq!(panes(cx, &view), 1, "it never ran");
}

/// The pump's nudge (§5.3): nothing while no call waits; with one held,
/// any update of the window wakes the pump, and so do the pointer's moves
/// and release (the root's handlers, which notify nothing).
#[gpui_kit::test]
fn a_waiting_call_nudges_the_pump_and_nothing_else_does(cx: &mut TestAppContext) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui_kit::{Modifiers, MouseButton, VisualTestContext, point};
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let woke = Arc::new(AtomicUsize::new(0));
    let n = woke.clone();
    view.update(cx, |v, _| v.ctl.as_mut().unwrap().wake = Some(Arc::new(move || _ = n.fetch_add(1, Ordering::SeqCst))));
    view.update(cx, |v, cx| {
        v.control_nudge();
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(woke.load(Ordering::SeqCst), 0, "nothing waits: no nudge");
    palette(cx, w, &view, true);
    assert_eq!(turn(cx, w, &view, waiting("pane.split", json!({ "side": "right" }), g, 1, 5_000)), None);
    let mut was = woke.load(Ordering::SeqCst);
    let mut nudged = |what: &str| {
        let now = woke.load(Ordering::SeqCst);
        assert!(now > was, "{what}: no nudge");
        was = now;
    };
    view.update(cx, |v, _| v.control_nudge());
    nudged("by hand");
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    nudged("an update of the window");
    let at = point(px(700.), px(400.));
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
    nudged("a move");
    VisualTestContext::from_window(w, cx).simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    nudged("a release");
}
