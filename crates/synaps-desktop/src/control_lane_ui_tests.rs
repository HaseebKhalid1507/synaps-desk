//! App control in the window (D2a-2, app-control DESIGN v4.1 §1.7, §2.2,
//! §3.4, §4.2, §4.5, §4.6): a window never switched on holds nothing; the
//! row is the palette's, tells the whole truth and is the only way on;
//! Any shows the chip, and STOP (its key, at the root) ends the grant in
//! one turn, after which a sealed read can't be written; the lane is
//! dialed only while Any is on; `state` is an export (no draft or secret
//! goes); `rev` moves with the layout only; verbs are refused until D2b's
//! land, and light the chip.

use cards_spec::control::frame::{Cmd, DeskCall};
use cards_spec::control::{BootTag, Clock, Code, ENTRY_MS, Fault, GrantId, RelayBoot, RequestId, Why};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, Focusable as _, TestAppContext, VisualTestContext};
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

/// The palette's row for Agent control…, opened as the user does.
fn door(cx: &mut TestAppContext, w: AnyWindowHandle) {
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::app::palette_keys(cfg!(target_os = "macos")).1);
    VisualTestContext::from_window(w, cx).simulate_input("agent control");
    VisualTestContext::from_window(w, cx).simulate_keystrokes("enter");
    settle(cx, w, 8);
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
        assert!(!c.lit_at(cx.background_executor().now()), "a read doesn't light it");
        assert_eq!(c.desk.fences().check(&seal), Ok(()));
    });
    assert!(drawn(cx, w, "control-dot") && !drawn(cx, w, "control-lit"));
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
    assert_eq!(st["window"]["split"], json!({ "pane": "p1" }), "one pane, named");
    assert!(st["window"]["rev"].is_u64());
    assert!(st["window"]["focus"].is_string());
    let pane = &st["panes"][0];
    assert_eq!(pane["id"], "p1", "{st}");
    let current: Vec<&Value> = pane["tabs"].as_array().unwrap().iter().filter(|t| t["current"] == true).collect();
    assert_eq!(current.len(), 1, "{st}");
    assert!(current[0]["id"].as_str().unwrap().starts_with('t'));
    assert_eq!(current[0]["kind"], "chat");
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
    assert!(drawn(cx, w, "control-lit"), "the diamond, filled");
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
    assert!(!drawn(cx, w, "control-lit"), "drawn out, on the light's own timer");
}

/// The chip's light keeps to the motion setting. Full: the label at its
/// lit peak for 20 s, then eased back over the glow. Reduced: the peak,
/// then at rest at once. Off: never brightened. In each, the diamond is
/// filled for the 20 s. (The light is timed on the executor's clock; the
/// motion clock is set to it before each look.)
#[gpui_kit::test]
fn the_chips_light_keeps_to_the_motion_setting(cx: &mut TestAppContext) {
    use crate::motion::GLOW;
    for level in [Level::Full, Level::Reduced, Level::Off] {
        let (w, view) = window(cx);
        motion_level(cx, &view, level);
        let g = any(cx, w, &view);
        let look = |cx: &mut TestAppContext| {
            view.read_with(cx, |v, cx| {
                v.fx.set_clock(cx.background_executor().now());
                let p = crate::theme::palette(cx);
                (v.chip_ink(&p), crate::control_ui::lit_ink(&p, 1.), p.warn_ch)
            })
        };
        let (ink, peak, rest) = look(cx);
        assert_eq!(ink, rest, "{level:?}: at rest before a call");
        turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1));
        assert!(drawn(cx, w, "control-lit"), "{level:?}: the diamond, filled");
        let lit = if level == Level::Off { rest } else { peak };
        assert_eq!(look(cx).0, lit, "{level:?}: just lit");
        wait(cx, w, &view, LIT.as_millis() as u64 - 1);
        assert_eq!(look(cx).0, lit, "{level:?}: still lit at 20 s less 1 ms");
        assert!(drawn(cx, w, "control-lit"), "{level:?}: the diamond, still filled");
        wait(cx, w, &view, 1 + GLOW.as_millis() as u64 / 2);
        let (mid, _, _) = look(cx);
        if level == Level::Full {
            assert!(mid != peak && mid != rest, "Full: half-way through the glow, between");
        } else {
            assert_eq!(mid, rest, "{level:?}: at rest at once");
        }
        wait(cx, w, &view, GLOW.as_millis() as u64);
        assert_eq!(look(cx).0, rest, "{level:?}: at rest after the glow");
        assert!(!drawn(cx, w, "control-lit"), "{level:?}: the diamond, out");
        view.update(cx, |v, cx| v.control_off(cx));
        settle(cx, w, 8);
    }
}

/// §1.3, §1.7: the lane is dialed only while Any is on, at
/// `--control-socket`'s path, with `hello` first; Off closes it and
/// nothing dials again.
#[gpui_kit::test]
fn the_lane_is_dialed_while_any_and_closed_at_off(cx: &mut TestAppContext) {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixListener;
    use std::time::Duration;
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
    let s = accept(&l, Duration::from_secs(5)).expect("dialed");
    s.set_nonblocking(false).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
    let mut wr = s;
    let mut read = || {
        let mut line = String::new();
        assert!(r.read_line(&mut line).unwrap() > 0, "closed");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let mut write = |v: Value| wr.write_all(format!("{v}\n").as_bytes()).unwrap();
    let host = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().host.clone());
    let words = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().words());
    assert_eq!(words(cx), format!("connecting to the control lane on {host}"), "dialed, not yet through");
    // The relay's side of the handshake.
    assert_eq!(read(), json!({ "id": 0, "method": "hello", "params": { "role": "desk", "protocol": 1 } }));
    let daemon = crate::control_lane::test_daemon::life("b-test");
    write(json!({ "id": 0, "result": {
        "relay_boot": RelayBoot::mint([5; 16]), "features": [],
        "daemon": { "pid": daemon.pid, "generation": daemon.generation, "boot_id": daemon.boot_id, "profile": null },
    } }));
    let hello = read();
    assert_eq!(
        (hello["method"].as_str(), hello["params"]["instance"].as_str()),
        (Some("desk.hello"), Some(cards_spec::control::DeskId::mint([7; 16]).to_string().as_str()))
    );
    write(json!({ "id": 1, "result": {} }));
    let summary = read();
    assert_eq!(summary["method"], "desk.summary");
    assert_eq!(summary["params"]["windows"][0]["any"], true, "{summary}");
    let by = std::time::Instant::now() + Duration::from_secs(5);
    while words(cx) != format!("connected to the control lane on {host}") && std::time::Instant::now() < by {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(words(cx), format!("connected to the control lane on {host}"));
    view.read_with(cx, |v, _| {
        let c = v.ctl.as_ref().unwrap();
        assert_eq!(c.found, Found::Up);
        assert!(c.summary.as_ref().is_some_and(|s| s.windows.len() == 1), "the lane has the window's summary: {:?}", c.summary);
    });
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

/// Clicking ANY CALLER opens the row, Any the current one; the row names
/// the daemon's host.
#[gpui_kit::test]
fn the_chip_opens_the_row(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    any(cx, w, &view);
    let at = VisualTestContext::from_window(w, cx).debug_bounds("control-any").unwrap().center();
    VisualTestContext::from_window(w, cx).simulate_click(at, gpui_kit::Modifiers::none());
    settle(cx, w, 8);
    view.read_with(cx, |v, _| {
        let pal = v.palette.as_ref().expect("the palette, open");
        let rows = pal.sub.as_ref().expect("the row, in place");
        assert_eq!(pal.selected().map(|e| e.act.clone()), Some(Act::Control(true)));
        assert_eq!(rows[1].title.to_string(), format!("Any caller on {}", crate::control_lane::daemon_host()));
        assert!(!crate::control_lane::daemon_host().is_empty());
    });
    assert!(drawn(cx, w, "control-disclosure"));
}

/// The row says where the lane is once Any is on (here: nowhere, in the
/// warning's words), and the last calls once there are some.
#[gpui_kit::test]
fn the_row_says_where_the_lane_is_and_the_last_calls(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    door(cx, w);
    assert!(drawn(cx, w, "control-disclosure"));
    assert!(!drawn(cx, w, "control-lane-words") && !drawn(cx, w, "control-recent"), "off: no lane, no calls");
    VisualTestContext::from_window(w, cx).simulate_keystrokes("escape");
    settle(cx, w, 8);
    let g = any(cx, w, &view);
    let words = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().words());
    assert!(words.starts_with("no control lane on "), "{words}");
    door(cx, w);
    assert!(drawn(cx, w, "control-lane-words") && !drawn(cx, w, "control-recent"));
    VisualTestContext::from_window(w, cx).simulate_keystrokes("escape");
    settle(cx, w, 8);
    turn(cx, w, &view, call("state", json!({}), g, 1));
    door(cx, w);
    assert!(drawn(cx, w, "control-recent"), "a call: the last calls");
}

/// What a turn reads is the window's: `rev` (a read's answer carries the
/// view's), `commands` (the registry's listing), and the registry's enum
/// words (only those go verbatim into the audit).
#[gpui_kit::test]
fn a_turn_reads_the_window(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let r0 = view.read_with(cx, |v, _| v.rev());
    let toggle = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.app_act(AppAct::ToggleRail, window, cx))).unwrap();
        settle(cx, w, 8);
    };
    // Changed, computed, changed back: two on.
    toggle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.rev()), r0 + 1);
    toggle(cx);
    let now = r0 + 2;
    turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1));
    turn(cx, w, &view, call("pane.split", json!({ "side": "down" }), g, 2));
    let listing = turn(cx, w, &view, call("commands", json!({}), g, 3)).unwrap().outcome.expect("commands");
    assert_eq!(listing["rev"], json!(now), "a read's answer: the view's rev");
    assert_eq!(listing["result"], crate::control_lane::commands(false));
    assert!(!listing["result"].is_null(), "the registry's listing");
    turn(cx, w, &view, call("state", json!({ "nope": "abc" }), g, 4));
    let log = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.audit().log(crate::control_lane::w1(), 10, None));
    let args: Vec<Value> = log["entries"].as_array().unwrap().iter().map(|l| l["args"].clone()).collect();
    assert_eq!(args[0], json!({ "side": "right" }), "an enum word, verbatim");
    assert_eq!(args[3], json!({ "nope": { "len": 3 } }), "anything else, its length");
}

/// The audit file gets each call's line, with the desk and the time.
#[gpui_kit::test]
fn each_call_goes_to_the_audit_file(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let msg = call("state", json!({}), g, 0xa7);
    let ToDesk::Call { call: c, .. } = &msg else { unreachable!() };
    let rid = c.request_id.as_str().to_string();
    turn(cx, w, &view, msg);
    let path = crate::theme::settings_path().unwrap().with_file_name(crate::control_lane::AUDIT_FILE);
    let by = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let line = loop {
        let found = std::fs::read_to_string(&path).ok().and_then(|t| t.lines().find(|l| l.contains(&rid)).map(str::to_string));
        match found {
            Some(l) => break l,
            None if std::time::Instant::now() < by => std::thread::sleep(std::time::Duration::from_millis(20)),
            None => panic!("{rid} never reached {}", path.display()),
        }
    };
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["cmd"], "state");
    assert_eq!(v["desk"], json!(cards_spec::control::DeskId::mint([7; 16]).to_string()));
    assert!(v["at"].as_u64().is_some_and(|at| at > 1_700_000_000_000), "{line}");
}

/// No daemon (the client never welcomed): Any can't be switched on, and
/// the palette says why.
#[gpui_kit::test]
fn no_daemon_no_any(cx: &mut TestAppContext) {
    crate::control_lane::test_daemon::set(None);
    let (w, view) = window(cx);
    let refused = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).unwrap();
    assert_eq!(refused, Err(crate::control_lane::NO_DAEMON));
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(Mode::Commands, window, cx))).unwrap();
    settle(cx, w, 8);
    let why = view.read_with(cx, |v, _| {
        v.palette.as_ref().unwrap().commands.iter().find(|e| matches!(e.act, Act::App(AppAct::AgentControl))).and_then(|e| e.off.clone())
    });
    assert_eq!(why.as_deref(), Some(crate::control_lane::NO_DAEMON));
    view.read_with(cx, |v, _| assert!(v.ctl.is_none()));
    crate::control_lane::test_daemon::set(Some((
        cards_spec::control::DeskId::mint([7; 16]),
        crate::control_lane::test_daemon::life("b-test"),
    )));
}

/// Any again after Off keeps what's left of the same daemon's lifetime;
/// another daemon's starts afresh.
#[gpui_kit::test]
fn another_daemon_starts_afresh(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1));
    let off = |cx: &mut TestAppContext| view.update(cx, |v, cx| v.control_off(cx));
    let pushed = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.ctl.as_ref().map(|c| c.desk.audit().pushed()));
    off(cx);
    assert_eq!(pushed(cx), Some(1), "the refused entry lingers");
    any(cx, w, &view);
    assert_eq!(pushed(cx), Some(1), "the same daemon: kept");
    off(cx);
    let me = cards_spec::control::DeskId::mint([7; 16]);
    crate::control_lane::test_daemon::set(Some((me, crate::control_lane::test_daemon::life("b-other"))));
    any(cx, w, &view);
    assert_eq!(pushed(cx), Some(0), "another daemon: afresh");
    crate::control_lane::test_daemon::set(Some((me, crate::control_lane::test_daemon::life("b-test"))));
}

/// A narrow window: the chip is `■ STOP`, and STOP still works.
#[gpui_kit::test]
fn a_narrow_window_keeps_stop(cx: &mut TestAppContext) {
    let (w, view, _events) = open_at(cx, (480., 700.), crate::theme::Panels::default().text_size);
    motion_level(cx, &view, Level::Off);
    settle(cx, w, 8);
    any(cx, w, &view);
    assert!(drawn(cx, w, "control-stop") && !drawn(cx, w, "control-any"), "short: STOP only");
    stop_key(cx, w);
    assert!(!drawn(cx, w, "control-stop"));
}

/// `state` says the window's facts as they are now: who has the keys (its
/// kind only), a waiting prompt freezes its pane and needs you, either
/// input typed into and a draft kept in another tab leave `has_unsent`,
/// a cursor only with `--sessions`; the names stay put across turns.
#[gpui_kit::test]
fn state_says_the_windows_facts(cx: &mut TestAppContext) {
    use synaps_client::protocol::SessionEvent;
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let n = std::cell::Cell::new(0u8);
    let state = |cx: &mut TestAppContext, args: Value| {
        n.set(n.get() + 1);
        turn(cx, w, &view, call("state", args, g, n.get())).unwrap().outcome
    };
    let blur = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| window.blur(cx)).unwrap();
        settle(cx, w, 8);
    };
    let resolve = |cx: &mut TestAppContext| {
        view.update(cx, |v, cx| {
            let ids: Vec<u64> = v.model.transcript.pending_prompts().iter().map(|p| p.id).collect();
            for prompt_id in ids {
                v.model.transcript.apply(&SessionEvent::PromptResolved { prompt_id });
            }
            cx.notify();
        });
        settle(cx, w, 8);
    };
    let current = |st: &Value| st["panes"][0]["tabs"].as_array().unwrap().iter().find(|t| t["current"] == true).unwrap().clone();
    resolve(cx);
    blur(cx);
    let st = state(cx, json!({})).unwrap()["result"].clone();
    assert_eq!((st["window"]["focus"].as_str(), st["panes"][0]["frozen"].as_bool()), (Some("list"), Some(false)), "{st}");
    assert_eq!(st["panes"][0]["focused"], true, "the one pane has the focus");
    assert_eq!((current(&st)["needs_you"].as_bool(), current(&st)["has_unsent"].as_bool()), (Some(false), Some(false)));
    view.update(cx, |v, cx| {
        let request = synaps_client::protocol::PromptRequest {
            id: 31,
            kind: json!("secret"),
            title: "Secret requested".into(),
            prompt: "Password for sudo".into(),
            raised_at: None,
            confirm_scope: None,
        };
        v.model.transcript.apply(&SessionEvent::Prompt { request });
        cx.notify();
    });
    settle(cx, w, 8);
    blur(cx);
    let st = state(cx, json!({})).unwrap()["result"].clone();
    assert_eq!((st["window"]["focus"].as_str(), st["panes"][0]["frozen"].as_bool()), (Some("card"), Some(true)), "{st}");
    assert_eq!((current(&st)["needs_you"].as_bool(), st["window"]["attention"]["rail"].as_bool()), (Some(true), Some(true)));
    resolve(cx);
    // Either input typed into, alone: unsent.
    for (composer, secret, unsent) in [("draft", "", true), ("", "pw", true), ("", "", false)] {
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.panes.cur.composer.update(cx, |s, cx| s.set_value(composer, window, cx));
                v.panes.cur.secret_input.update(cx, |s, cx| s.set_value(secret, window, cx));
            })
        })
        .unwrap();
        let st = state(cx, json!({})).unwrap()["result"].clone();
        assert_eq!(current(&st)["has_unsent"].as_bool(), Some(unsent), "{composer:?} {secret:?}");
    }
    // The composer has the keys.
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.panes.cur.composer.read(cx).focus_handle(cx), cx)))
        .unwrap();
    settle(cx, w, 8);
    assert_eq!(state(cx, json!({})).unwrap()["result"]["window"]["focus"], "composer");
    // Another tab, the first's draft kept: the first says unsent.
    let first = view.update(cx, |v, cx| {
        let first = v.model.tabs.current().and_then(|t| t.session.clone()).expect("a chat tab");
        v.model.tabs.open("20261101-000000-ab12", "two", crate::tabs::Place::New);
        cx.notify();
        first
    });
    settle(cx, w, 8);
    view.update(cx, |v, _| v.drafts.put(&first, crate::tabs::Draft { text: "kept".into(), cursor: 4, note: None }));
    let st = state(cx, json!({})).unwrap()["result"].clone();
    let tab_of =
        |st: &Value, chat: &str| st["panes"][0]["tabs"].as_array().unwrap().iter().find(|t| t["chat"] == json!(chat)).unwrap().clone();
    let tab = tab_of(&st, &first);
    assert_eq!((tab["current"].as_bool(), tab["has_unsent"].as_bool()), (Some(false), Some(true)), "{st}");
    // A tab whose chat asks, with no prompt in the pane's store: frozen,
    // and it needs you.
    assert_eq!(st["panes"][0]["frozen"], false);
    view.update(cx, |v, cx| {
        v.model.sessions.push(synaps_client::SessionMeta { id: "20261101-000000-ab12".into(), awaiting_input: 1, ..Default::default() });
        cx.notify();
    });
    settle(cx, w, 8);
    let st = state(cx, json!({})).unwrap()["result"].clone();
    assert_eq!(
        (st["panes"][0]["frozen"].as_bool(), tab_of(&st, "20261101-000000-ab12")["needs_you"].as_bool()),
        (Some(true), Some(true)),
        "{st}"
    );
    assert_eq!(tab_of(&st, &first)["needs_you"], false, "{st}");
    // Text in the composer is the current tab's, not another's.
    view.update(cx, |v, cx| {
        v.model.tabs.open("20261101-000000-ab13", "three", crate::tabs::Place::New);
        v.model.tabs.open("20261101-000000-ab12", "two", crate::tabs::Place::New);
        cx.notify();
    });
    settle(cx, w, 8);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.panes.cur.composer.update(cx, |s, cx| s.set_value("typed", window, cx))))
        .unwrap();
    let st = state(cx, json!({})).unwrap()["result"].clone();
    let (two, three) = (tab_of(&st, "20261101-000000-ab12"), tab_of(&st, "20261101-000000-ab13"));
    assert_eq!((two["current"].as_bool(), two["has_unsent"].as_bool()), (Some(true), Some(true)), "{st}");
    assert_eq!((three["current"].as_bool(), three["has_unsent"].as_bool()), (Some(false), Some(false)), "{st}");
    // A view has the keys.
    view.update(cx, |v, cx| {
        v.model.tabs.open_view(crate::tabs::Kind::Settings);
        cx.notify();
    });
    settle(cx, w, 8);
    blur(cx);
    assert_eq!(state(cx, json!({})).unwrap()["result"]["window"]["focus"], "view");
    // A cursor goes only with --sessions.
    assert_eq!(state(cx, json!({ "cursor": "c0" })).unwrap_err().fault, Fault::plain(Code::BadParams));
    assert!(state(cx, json!({ "sessions": true, "cursor": "c0" })).unwrap()["result"]["sessions"]["chats"].is_array());
    // Turn after turn, nothing new to name: the names stay as they were.
    let named = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().names.named());
    let _ = state(cx, json!({}));
    assert_eq!(view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().names.named()), named);
}

/// §2.1: each pane and each tab has a name of its own, and a name gone is
/// gone for good. A pane split off is `p2`, and any tab in it is named
/// anew; closed and split again (its `PaneId` reused), the new pane is
/// `p3`.
#[gpui_kit::test]
fn every_pane_and_tab_has_its_own_name_and_none_comes_back(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    // Two tabs in the first pane, and splits on.
    view.update(cx, |v, cx| {
        v.model.tabs.open_view(crate::tabs::Kind::Settings);
        v.app_settings.split = true;
        cx.notify();
    });
    settle(cx, w, 8);
    let split = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(None, window, cx))).unwrap();
        wait(cx, w, &view, 1_000);
    };
    let n = std::cell::Cell::new(0u8);
    // The panes' names, sorted, and every tab's, in order.
    let names = |cx: &mut TestAppContext| {
        n.set(n.get() + 1);
        let st = turn(cx, w, &view, call("state", json!({}), g, n.get())).unwrap().outcome.expect("state")["result"].clone();
        let panes = st["panes"].as_array().unwrap().clone();
        let mut ids: Vec<String> = panes.iter().map(|p| p["id"].as_str().unwrap().to_string()).collect();
        ids.sort();
        let tabs: Vec<String> = panes
            .iter()
            .flat_map(|p| p["tabs"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect::<Vec<_>>())
            .collect();
        (ids, tabs)
    };
    let distinct = |t: &[String]| t.iter().collect::<std::collections::HashSet<_>>().len() == t.len();
    let (panes, one) = names(cx);
    assert_eq!(panes, ["p1"]);
    assert!(one.len() > 1 && distinct(&one), "{one:?}");
    split(cx);
    let (panes, two) = names(cx);
    assert_eq!(panes, ["p1", "p2"]);
    assert!(two.len() >= one.len() && distinct(&two), "{two:?}");
    view.update(cx, |v, cx| {
        v.close_pane();
        cx.notify();
    });
    wait(cx, w, &view, 1_000);
    assert_eq!(names(cx), (vec!["p1".to_string()], one.clone()), "p1's names kept");
    split(cx);
    let (panes, three) = names(cx);
    assert_eq!(panes, ["p1", "p3"], "p2's name gone with it");
    let new: Vec<&String> = three.iter().filter(|t| !one.contains(t)).collect();
    assert!(new.iter().all(|t| !two.contains(t)), "{three:?}");
}

/// The timer fires once for each deadline: the dot's going out, then the
/// light's, never again for one that's due now.
#[gpui_kit::test]
fn the_timer_fires_once_a_deadline(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    turn(cx, w, &view, call("state", json!({}), g, 1));
    turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 2));
    let woke = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().woke);
    let at = woke(cx);
    wait(cx, w, &view, READ_DOT.as_millis() as u64 + 5);
    assert_eq!(woke(cx) - at, 1, "the dot's");
    wait(cx, w, &view, (LIT - READ_DOT).as_millis() as u64);
    assert_eq!(woke(cx) - at, 2, "then the light's");
}

/// A read's dot goes out on its own timer, 10 s on.
#[gpui_kit::test]
fn a_reads_dot_goes_out_on_time(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    turn(cx, w, &view, call("state", json!({}), g, 1));
    assert!(drawn(cx, w, "control-dot"));
    wait(cx, w, &view, READ_DOT.as_millis() as u64 + 500);
    assert!(!drawn(cx, w, "control-dot"), "drawn out, on the dot's own timer");
}
