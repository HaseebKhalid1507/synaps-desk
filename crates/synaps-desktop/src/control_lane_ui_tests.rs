//! App control in the window (D2a-2, app-control DESIGN v4.1 §1.7, §2.2,
//! §3.4, §4.2, §4.5, §4.6): a window never switched on holds nothing; the
//! row is the palette's, tells the whole truth and is the only way on;
//! Any shows the chip, and STOP (its key, at the root) ends the grant in
//! one turn, after which a sealed read can't be written; the lane is
//! dialed only while Any is on; `state` is an export (no draft or secret
//! goes); `rev` moves with the layout only; verbs are refused until D2b's
//! land, and light the chip.

use std::io::Read as _;
use std::time::Duration;

use cards_spec::control::frame::{Cmd, DeskCall};
use cards_spec::control::{BootTag, Clock, Code, ENTRY_MS, Fault, GrantId, RelayBoot, RequestId, Why};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext};
use serde_json::{Value, json};
use synaps_client::control::{Reply, ToDesk};

use super::{motion_level, open_at, settle, wait};
use crate::app::AppView;
use crate::control_lane::{Found, LIT, READ_DOT, w1};
use crate::motion::Level;
use crate::palette::{Act, AppAct, Mode};

const SECRET: &str = "sentinel-7f3a91";

/// The demo's window, Motion off.
fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    motion_level(cx, &view, Level::Off);
    settle(cx, w, 8);
    (w, view)
}

/// This window's Any, switched on.
fn any(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> GrantId {
    let g = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).unwrap().expect("Any");
    settle(cx, w, 8);
    g
}

/// A `desk.call` the relay routed under `grant`.
fn call(cmd: &str, args: Value, grant: GrantId, n: u8) -> ToDesk {
    let call = DeskCall {
        request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 5 + u64::from(n) }, [n; 16]),
        target: None,
        cmd: Cmd::parse(cmd).unwrap(),
        args: args.as_object().unwrap().clone(),
        if_rev: None,
        wait_ms: 0,
        deadline_ms: 1_000,
        window: w1(),
        grant,
        peer_pid: Some(4242),
    };
    ToDesk::Call { conn: 1, id: u64::from(n), call: Box::new(call), relay_boot: RelayBoot::mint([2; 16]) }
}

/// `msg` through the window's turn, as the lane's thread hands it over:
/// the reply.
fn turn(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, msg: ToDesk) -> Option<Reply> {
    let tx = view.update(cx, |v, _| v.control_inject());
    tx.send(msg).unwrap();
    let took = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
    assert!(took, "one message, one turn");
    settle(cx, w, 8);
    view.update(cx, |v, _| v.ctl.as_mut().expect("Any's state").kept.pop())
}

fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &'static str) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds(sel).is_some()
}

fn stop_key(cx: &mut TestAppContext, w: AnyWindowHandle) {
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::control_ui::stop_key(cfg!(target_os = "macos")));
    settle(cx, w, 8);
}

/// §1.7: never switched on, nothing exists: no control state, no chip,
/// whatever the window does (the palette's rows built, a minute gone,
/// STOP's key pressed).
#[gpui_kit::test]
fn a_window_never_switched_on_holds_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(Mode::Commands, window, cx))).unwrap();
    settle(cx, w, 8);
    let rows: Vec<(String, Option<String>)> = view.read_with(cx, |v, _| {
        v.palette
            .as_ref()
            .unwrap()
            .commands
            .iter()
            .filter(|e| matches!(e.act, Act::App(AppAct::AgentControl | AppAct::AgentStop)))
            .map(|e| (e.title.to_string(), e.off.as_ref().map(|s| s.to_string())))
            .collect()
    });
    assert_eq!(
        rows,
        [("Agent control…".to_string(), None), ("STOP agent control".to_string(), Some("agent control is off".to_string()))],
        "the row, and STOP with nothing to stop"
    );
    wait(cx, w, &view, 60_000);
    stop_key(cx, w);
    view.read_with(cx, |v, _| {
        assert!(v.ctl.is_none(), "no control state");
        assert!(!v.control_on());
    });
    assert!(!drawn(cx, w, "control-chip"), "no chip");
}

/// §4.2: the row is the palette's (Ctrl+K, Agent control…): Off and Any in
/// place, Off selected, under Shady's words with the daemon's host; only
/// picking Any switches it on; the row switches it off again.
#[gpui_kit::test]
fn the_row_tells_the_whole_truth_and_is_the_only_way_on(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let door = |cx: &mut TestAppContext| {
        VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::app::palette_keys(cfg!(target_os = "macos")).1);
        VisualTestContext::from_window(w, cx).simulate_input("agent control");
        VisualTestContext::from_window(w, cx).simulate_keystrokes("enter");
        settle(cx, w, 8);
    };
    door(cx);
    let host = view.read_with(cx, |v, _| {
        let pal = v.palette.as_ref().expect("the palette, open");
        let rows: Vec<Act> = pal.sub.as_ref().expect("the row, in place").iter().map(|e| e.act.clone()).collect();
        assert_eq!(rows, [Act::Control(false), Act::Control(true)]);
        assert_eq!(pal.selected().map(|e| e.act.clone()), Some(Act::Control(false)), "Off until the user picks Any");
        assert!(v.ctl.is_none(), "the row alone switches nothing on");
        v.control_host()
    });
    assert!(drawn(cx, w, "control-disclosure"), "the whole truth, above the choice");
    let (head, body) = crate::control_ui::disclosure(&host);
    assert_eq!(head, format!("Allow any caller on {host} to control this window."));
    for words in [
        "Any agent, worker or program using your",
        "including other chats and callers through its forwards",
        "This is not limited to this chat.",
        "Drafts and secret inputs are never exposed.",
        "Callers can't type, send, answer prompts, halt chats or move your focus.",
        "This lasts until you press STOP, switch it off, or close this window. It is not remembered.",
    ] {
        assert!(body.contains(words), "{words}");
    }
    assert!(crate::control_ui::stop_scope().contains("stops this window"), "STOP stops this window");
    VisualTestContext::from_window(w, cx).simulate_keystrokes("down enter");
    settle(cx, w, 8);
    view.read_with(cx, |v, _| {
        assert!(v.control_on(), "Any, picked");
        assert!(v.palette.is_none());
    });
    assert!(drawn(cx, w, "control-chip"));
    // Off, from the row: Any is the current one, Off above it.
    door(cx);
    view.read_with(cx, |v, _| {
        assert_eq!(v.palette.as_ref().unwrap().selected().map(|e| e.act.clone()), Some(Act::Control(true)), "Any, current");
    });
    VisualTestContext::from_window(w, cx).simulate_keystrokes("up enter");
    settle(cx, w, 8);
    view.read_with(cx, |v, _| assert!(!v.control_on(), "Off"));
    assert!(!drawn(cx, w, "control-chip"));
}

/// §4.5: Any shows the chip in the top bar; a read is answered sealed;
/// STOP's key, at the root, ends the grant and moves the epoch in that
/// turn, so the sealed read can't be written; the chip goes; what
/// lingers is freed once it expires.
#[gpui_kit::test]
fn any_shows_the_chip_and_stop_ends_it_in_one_turn(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    for sel in ["control-chip", "control-any", "control-stop"] {
        assert!(drawn(cx, w, sel), "{sel}");
    }
    let (chip, bar) = {
        let mut vt = VisualTestContext::from_window(w, cx);
        (vt.debug_bounds("control-chip").unwrap(), vt.debug_bounds("top-bar").unwrap())
    };
    assert!(chip.top() >= bar.top() && chip.bottom() <= bar.bottom(), "in the top bar: {chip:?} {bar:?}");
    let r = turn(cx, w, &view, call("state", json!({}), g, 1)).expect("answered");
    let seal = r.seal.expect("a read is sealed");
    assert_eq!(r.outcome.expect("state")["result"]["window"]["grant"], json!(g.to_string()));
    view.read_with(cx, |v, cx| {
        let c = v.ctl.as_ref().unwrap();
        assert!(c.dot_at(cx.background_executor().now()), "a read's dot");
        assert_eq!(c.desk.fences().check(&seal), Ok(()));
    });
    // A verb, refused for now: its entry outlives the grant, to answer a
    // retry.
    turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 2)).expect("answered");
    stop_key(cx, w);
    view.read_with(cx, |v, _| {
        assert!(!v.control_on(), "STOP ended the grant");
        let c = v.ctl.as_ref().expect("lingers until it expires");
        assert_eq!(c.desk.epoch(), 1, "the epoch moved");
        assert_eq!(c.desk.fences().check(&seal), Err(Why::Stopped), "the sealed read is never written");
        assert_eq!(c.found, Found::Idle, "the lane told to close");
    });
    assert!(!drawn(cx, w, "control-chip"), "the chip goes with the grant");
    wait(cx, w, &view, READ_DOT.as_millis() as u64 + 1_000);
    view.read_with(cx, |v, _| assert!(v.ctl.is_some(), "the entry, not the chip's dot, keeps it"));
    wait(cx, w, &view, ENTRY_MS);
    view.read_with(cx, |v, _| assert!(v.ctl.is_none(), "nothing lingers once it expired"));
}

/// The chip's STOP, clicked, is STOP; with nothing left to expire, the
/// control state is freed at once.
#[gpui_kit::test]
fn the_chips_stop_is_stop(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    any(cx, w, &view);
    let fences = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.fences().clone());
    let at = VisualTestContext::from_window(w, cx).debug_bounds("control-stop").unwrap().center();
    VisualTestContext::from_window(w, cx).simulate_click(at, gpui_kit::Modifiers::none());
    settle(cx, w, 8);
    assert_eq!(fences.epoch(), 1, "STOP, not Off: the epoch moved");
    view.read_with(cx, |v, _| {
        assert!(!v.control_on());
        assert!(v.ctl.is_none(), "nothing to expire: nothing lingers");
    });
}

/// §4.6: `state` is an export. A draft and a secret typed into the
/// window never go, in any form; what they leave is `has_unsent`. Panes
/// and tabs are the wire's names; the chat list pages. Unknown args are
/// `bad_params`.
#[gpui_kit::test]
fn state_is_an_export_and_drafts_and_secrets_never_go(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.panes.cur.composer.update(cx, |s, cx| s.set_value(SECRET, window, cx));
            v.panes.cur.secret_input.update(cx, |s, cx| s.set_value(SECRET, window, cx));
        })
    })
    .unwrap();
    let g = any(cx, w, &view);
    let out = turn(cx, w, &view, call("state", json!({ "sessions": true }), g, 1)).unwrap().outcome.expect("state");
    let text = out.to_string();
    assert!(!text.contains(SECRET) && !text.contains("7f3a91"), "{text}");
    let st = &out["result"];
    assert_eq!(st["window"]["id"], "w1");
    assert!(st["window"]["rev"].is_u64());
    assert!(st["window"]["focus"].is_string());
    let pane = &st["panes"][0];
    assert_eq!(pane["id"], "p1", "{st}");
    let current: Vec<&Value> = pane["tabs"].as_array().unwrap().iter().filter(|t| t["current"] == true).collect();
    assert_eq!(current.len(), 1, "{st}");
    assert!(current[0]["id"].as_str().unwrap().starts_with('t'));
    assert_eq!(current[0]["has_unsent"], true, "what a draft leaves: that it's there");
    assert!(st["sessions"]["chats"].is_array(), "{st}");
    assert!(text.len() <= cards_spec::control::STATE_MAX);
    let bad = turn(cx, w, &view, call("state", json!({ "nope": 1 }), g, 2)).unwrap().outcome.unwrap_err();
    assert_eq!(bad.fault, Fault::plain(Code::BadParams));
}

/// §2.2: `rev` is computed on demand: the same layout, the same `rev`; a
/// change of the effective sides bumps it, and changing back bumps it
/// again (it differs from the last one computed).
#[gpui_kit::test]
fn rev_moves_with_the_layout_only(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let rev = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.rev());
    let r0 = rev(cx);
    wait(cx, w, &view, 1_000);
    assert_eq!(rev(cx), r0, "nothing moved");
    let toggle = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.app_act(AppAct::ToggleRail, window, cx))).unwrap();
        settle(cx, w, 8);
    };
    toggle(cx);
    assert_eq!(rev(cx), r0 + 1, "the rail's side changed");
    assert_eq!(rev(cx), r0 + 1, "computed again: the same");
    toggle(cx);
    assert_eq!(rev(cx), r0 + 2, "back as it was: another change");
}

/// Verbs wait for D2b: a known one is reserved and refused `unsupported:
/// phase`, and changes nothing; it is audited, and it lights the chip for
/// 20 s.
#[gpui_kit::test]
fn a_verb_is_refused_for_now_and_lights_the_chip(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let panes = view.read_with(cx, |v, _| v.panes.iter().count());
    let r = turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)).unwrap();
    assert_eq!(r.outcome.unwrap_err().fault, Fault::with(Code::Unsupported, Why::Phase));
    view.read_with(cx, |v, cx| {
        let c = v.ctl.as_ref().unwrap();
        assert!(c.lit_at(cx.background_executor().now()), "lit");
        assert_eq!(c.desk.audit().len(), 1, "audited");
        assert_eq!(v.panes.iter().count(), panes, "nothing split");
    });
    // An unknown cmd is `bad_params`, before anything is reserved.
    let r = turn(cx, w, &view, call("chat.send", json!({}), g, 2)).unwrap();
    assert_eq!(r.outcome.unwrap_err().fault, Fault::plain(Code::BadParams));
    wait(cx, w, &view, LIT.as_millis() as u64 + 1_000);
    view.read_with(cx, |v, cx| assert!(!v.ctl.as_ref().unwrap().lit_at(cx.background_executor().now()), "out after 20 s"));
}

/// §1.3, §1.7: the lane is dialed only while Any is on, at
/// `--control-socket`'s path, with `hello` first; Off closes it and
/// nothing dials again.
#[cfg(unix)]
#[gpui_kit::test]
fn the_lane_is_dialed_while_any_and_closed_at_off(cx: &mut TestAppContext) {
    use std::os::unix::net::UnixListener;
    let (w, view) = window(cx);
    let dir = std::env::temp_dir().join(format!("synaps-control-ui-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.sock");
    let l = UnixListener::bind(&path).unwrap();
    l.set_nonblocking(true).unwrap();
    view.update(cx, |v, _| v.dash.launch.control_flag = Some(path.display().to_string()));
    let accept = |l: &UnixListener, within: Duration| {
        let by = std::time::Instant::now() + within;
        loop {
            match l.accept() {
                Ok((s, _)) => return Some(s),
                Err(_) if std::time::Instant::now() < by => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return None,
            }
        }
    };
    assert!(accept(&l, Duration::from_millis(300)).is_none(), "nothing dials before Any");
    any(cx, w, &view);
    cx.run_until_parked();
    let mut s = accept(&l, Duration::from_secs(5)).expect("dialed");
    s.set_nonblocking(false).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 512];
    while !got.contains(&b'\n') {
        let n = s.read(&mut buf).expect("hello");
        assert!(n > 0, "closed before hello");
        got.extend_from_slice(&buf[..n]);
    }
    let hello = String::from_utf8_lossy(&got);
    assert!(hello.contains("\"hello\"") && hello.contains("\"desk\""), "{hello}");
    view.read_with(cx, |v, _| assert_eq!(v.ctl.as_ref().unwrap().found, Found::Up));
    view.update(cx, |v, cx| v.control_off(cx));
    view.read_with(cx, |v, _| assert!(v.ctl.is_none(), "Off, nothing to expire: the lane and the rest freed"));
    assert!(accept(&l, Duration::from_millis(2_500)).is_none(), "nothing dials after Off");
    let _ = std::fs::remove_dir_all(&dir);
}

/// STOP's key (§4.5): Ctrl+Alt+Q, Cmd+Alt+Q; it parses, and no other app
/// key is it.
#[test]
fn stops_key_clashes_with_nothing() {
    let parse = |k: &'static str| gpui_kit::Keystroke::parse(k).unwrap_or_else(|e| panic!("{k}: {e:?}"));
    for mac in [false, true] {
        let stop = parse(crate::control_ui::stop_key(mac));
        assert!(stop.modifiers.alt && (if mac { stop.modifiers.platform } else { stop.modifiers.control }) && stop.key == "q");
        let (a, b) = crate::app::panel_keys(mac);
        let (s, u, alt) = crate::views::view_keys(mac, !mac);
        let (goto, commands) = crate::app::palette_keys(mac);
        let mut taken: Vec<&str> = vec![a, b, s, u, goto, commands, crate::app::fav_key(mac), crate::app::RENAME_KEY];
        taken.extend(alt);
        taken.extend(crate::app::tab_keys(mac).iter().map(|(k, _)| *k));
        taken.extend(crate::app::worker_keys(mac).iter().map(|(k, _)| *k));
        taken.extend(crate::app::pane_keys(mac).iter().map(|(k, _)| *k));
        taken.extend(crate::wtabs::tab_keys(mac).iter().copied());
        for k in taken {
            assert_ne!(parse(k), stop, "{k}");
        }
    }
}
