//! App control in the window (D2a-2, app-control DESIGN v4.1 §1.7, §2.2,
//! §3.4, §4.2, §4.5, §4.6): a window never switched on holds nothing; the
//! row is the palette's, tells the whole truth and is the only way on;
//! Any shows the chip, and STOP (its key, at the root) ends the grant in
//! one turn, after which a sealed read can't be written; the lane is
//! dialed only while Any is on; `state` is an export (no draft or secret
//! goes); `rev` moves with the layout only; a verb lights the chip, run or
//! refused (D2a-3's `control_route_ui_tests` run them).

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

/// The demo's window, Motion off, its verbs live (D2a-3's routing, off as
/// the app builds a window: `control_route_ui_tests`' production test).
pub(super) fn window(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view, _events) = open_at(cx, (1440., 900.), crate::theme::Panels::default().text_size);
    view.update(cx, |v, _| v.verbs_live = true);
    motion_level(cx, &view, Level::Off);
    settle(cx, w, 8);
    (w, view)
}

/// This window's Any, switched on, and the user's pointer seen once
/// (`split_motion_tests::pointer_seen`): the watch Any starts holds every
/// verb until it has seen the pointer (Shady #253 B1).
pub(super) fn any(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> GrantId {
    let g = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_any(window, cx))).unwrap().expect("Any");
    settle(cx, w, 8);
    crate::split_motion_tests::pointer_seen(cx, w, view);
    g
}

/// A `desk.call` the relay routed under `grant`.
pub(super) fn call(cmd: &str, args: Value, grant: GrantId, n: u8) -> ToDesk {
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
    // Queued now: `turn` stamps it with the test's clock.
    ToDesk::Call { conn: 1, id: u64::from(n), call: Box::new(call), relay_boot: RelayBoot::mint([2; 16]), at: std::time::Instant::now() }
}

/// A verb the desk refuses whatever the window and its settings
/// (`not_found`: no pane is ever named `p99` here): a refused entry.
pub(super) fn refused_verb(grant: GrantId, n: u8) -> ToDesk {
    call("pane.close", json!({ "_": ["p99"] }), grant, n)
}

/// `msg` through the window's turn, as the lane's thread hands it over:
/// the reply.
pub(super) fn turn(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, mut msg: ToDesk) -> Option<Reply> {
    // Queued as it is taken, on the clock the turn reads.
    if let ToDesk::Call { at, .. } = &mut msg {
        *at = cx.executor().now();
    }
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

pub(super) fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle, sel: &'static str) -> bool {
    VisualTestContext::from_window(w, cx).debug_bounds(sel).is_some()
}

pub(super) fn stop_key(cx: &mut TestAppContext, w: AnyWindowHandle) {
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::control_ui::stop_key(cfg!(target_os = "macos")));
    settle(cx, w, 8);
}

/// §1.7: never switched on, nothing exists: no control state, no chip,
/// no watch and none of G1's owners, whatever the window does (the
/// palette's rows built, a minute gone, STOP's key pressed, the rail's
/// find given the keys, a split).
#[gpui_kit::test]
fn a_window_never_switched_on_holds_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    // The user's click on the rail's find: the keys in a side.
    let at = VisualTestContext::from_window(w, cx).debug_bounds("rail-find").expect("the rail's find, drawn").center();
    VisualTestContext::from_window(w, cx).simulate_click(at, gpui_kit::Modifiers::none());
    settle(cx, w, 8);
    let find = view.read_with(cx, |v, cx| v.find_input.read(cx).focus_handle(cx));
    assert_eq!(cx.update_window(w, |_, window, cx| window.focused(cx)).unwrap(), Some(find), "the find has the keys");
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
    // The user's tabs and panes changing (what the summary follows).
    view.update(cx, |v, cx| {
        v.model.tabs.open("20261101-000000-ab12", "two", crate::tabs::Place::New);
        v.model.tabs.open_view(crate::tabs::Kind::Settings);
        v.app_settings.split = true;
        cx.notify();
    });
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(None, window, cx))).unwrap();
    wait(cx, w, &view, 1_000);
    view.read_with(cx, |v, _| {
        assert!(v.ctl.is_none(), "no control state");
        assert!(!v.control_on());
        assert_eq!(v.ctl_names.named(), (0, 0), "nothing named");
        assert!(!v.lane.watching && v.lane.owners.is_none(), "no watch, no owner made (G1's: made with the watch)");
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
    // A verb, refused: its entry outlives the grant, to answer a retry.
    turn(cx, w, &view, refused_verb(g, 2)).expect("answered");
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
/// `bad_params`. What goes is each string's own source (Shady #238 B2):
/// the tab's label, the daemon's list, the theme in force.
#[gpui_kit::test]
fn state_is_an_export_and_drafts_and_secrets_never_go(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    // Two more chats in the daemon's list: one with every string, one bare.
    let more: Vec<synaps_client::protocol::SessionMeta> = serde_json::from_value(json!([
        {"id": "20261121-020000-aaaa", "lifecycle": "live", "name": "ay", "title": "A title", "cwd": "/w/a", "busy": true},
        {"id": "20261121-020000-bbbb", "lifecycle": "live"}
    ]))
    .expect("a list");
    view.update(cx, |v, cx| {
        let mut list = v.model.sessions.clone();
        list.extend(more);
        v.apply_batch(vec![synaps_client::Event::Sessions(list)], cx);
    });
    settle(cx, w, 8);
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
    let label = view.read_with(cx, |v, _| v.model.tabs.current().map(|t| t.label.clone())).expect("a tab");
    assert_eq!(current[0]["label"], label.as_str(), "its own label");
    let theme = view.read_with(cx, |_, cx| cx.global::<crate::theme::Scheme>().choice.theme.clone());
    assert_eq!(st["window"]["theme"], theme.as_str(), "the theme in force");
    let chats = st["sessions"]["chats"].as_array().expect("the list");
    assert_eq!(chats.len(), view.read_with(cx, |v, _| v.model.sessions.len()), "every chat the window lists");
    let of = |id: &str| chats.iter().find(|c| c["chat"] == id).cloned();
    let a = json!({"chat": "20261121-020000-aaaa", "name": "ay", "title": "A title", "cwd": "/w/a", "busy": true});
    assert_eq!(of("20261121-020000-aaaa"), Some(a), "a chat as the daemon's list said it");
    assert_eq!(of("20261121-020000-bbbb"), Some(json!({"chat": "20261121-020000-bbbb", "busy": false})), "a bare one");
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

/// A known verb refused is reserved, changes nothing, is audited, and
/// lights the chip for 20 s.
#[gpui_kit::test]
fn a_refused_verb_changes_nothing_and_lights_the_chip(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let panes = view.read_with(cx, |v, _| v.panes.iter().count());
    let r = turn(cx, w, &view, refused_verb(g, 1)).unwrap();
    assert_eq!(r.outcome.unwrap_err().fault, Fault::plain(Code::NotFound));
    assert!(drawn(cx, w, "control-lit"), "the diamond, filled");
    view.read_with(cx, |v, cx| {
        let c = v.ctl.as_ref().unwrap();
        assert!(c.lit_at(cx.background_executor().now()), "lit");
        assert_eq!(c.desk.audit().len(), 1, "audited");
        assert_eq!(v.panes.iter().count(), panes, "nothing closed");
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
        turn(cx, w, &view, refused_verb(g, 1));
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
    // Split panes off, in every lane: the splits below are refused.
    view.update(cx, |v, _| v.app_settings.split = false);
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
    assert_eq!(bare(&listing), agents(), "the registry's listing");
    // Off for this window (§3.1): split panes off in its settings, one pane.
    assert_eq!(offs(&listing), want(&[("pane.split", "split panes are off"), ("pane.close", "one pane")]));
    turn(cx, w, &view, call("state", json!({ "nope": "abc" }), g, 4));
    let log = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.audit().log(crate::control_lane::w1(), 10, None));
    let args: Vec<Value> = log["entries"].as_array().unwrap().iter().map(|l| l["args"].clone()).collect();
    assert_eq!(args[0], json!({ "side": "right" }), "an enum word, verbatim");
    assert_eq!(args[3], json!({ "nope": { "len": 3 } }), "anything else, its length");
}

/// A `commands` answer's Specs without their `off`.
fn bare(listing: &Value) -> Vec<Value> {
    let specs = listing["result"].as_array().expect("the Specs");
    let bare = |mut s: Value| {
        s.as_object_mut().expect("a Spec").remove("off");
        s
    };
    specs.iter().cloned().map(bare).collect()
}

/// The registry's listing (`fixtures/commands.json`): the Specs an agent
/// may run.
fn agents() -> Vec<Value> {
    crate::commands::listing().as_array().expect("the Specs").iter().filter(|s| !s["agent"].is_null()).cloned().collect()
}

/// Each Spec's `off` in a `commands` answer, by id (None: it gives none).
fn offs(listing: &Value) -> Vec<(String, Option<Value>)> {
    let specs = listing["result"].as_array().expect("the Specs");
    specs.iter().map(|s| (s["id"].as_str().expect("its id").to_string(), s.get("off").cloned())).collect()
}

/// [`offs`] with every Spec an agent may run available (`off` null), but
/// `unavailable`'s, each with its reason.
fn want(unavailable: &[(&str, &str)]) -> Vec<(String, Option<Value>)> {
    let why = |id: &str| unavailable.iter().find(|(u, _)| *u == id).map_or(Value::Null, |(_, why)| json!(why));
    crate::commands::SPECS.iter().filter(|s| s.agent.is_some()).map(|s| (s.id.to_string(), Some(why(s.id)))).collect()
}

/// `commands` is the registry with `off` evaluated for the target window
/// (§3.1), as it is when read: what can't run there now, for the user and
/// an agent alike, and why; null for the rest. One pane can't close; nine
/// can't split; with two or eight, everything is on. What an agent's call is
/// refused for (a gate, the focused pane) or a call's args are never
/// `off`.
#[gpui_kit::test]
fn commands_say_what_is_off_in_the_window_now(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    view.update(cx, |v, _| v.app_settings.split = true);
    let g = any(cx, w, &view);
    let read = |cx: &mut TestAppContext, n: u8| turn(cx, w, &view, call("commands", json!({}), g, n)).unwrap().outcome.expect("commands");
    let one = read(cx, 1);
    assert_eq!(offs(&one), want(&[("pane.close", "one pane")]), "one pane");
    assert_eq!(bare(&one), agents());
    let close_focused = |cx: &mut TestAppContext| {
        let last = view.read_with(cx, |v, _| v.panes.focused);
        view.update(cx, |v, _| {
            v.in_pane(last, |v| v.close_pane());
        });
        wait(cx, w, &view, 1000);
    };
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(Some(crate::split::Side::Right), window, cx))).unwrap();
    wait(cx, w, &view, 1000);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 2);
    assert_eq!(offs(&read(cx, 2)), want(&[]), "two panes: everything on");
    close_focused(cx);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 1);
    super::find_ui_tests::nine(cx, w, &view);
    assert_eq!(offs(&read(cx, 3)), want(&[("pane.split", "9 panes is the most")]), "nine panes");
    close_focused(cx);
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 8);
    assert_eq!(offs(&read(cx, 4)), want(&[]), "eight panes: everything on");
    // `--all`: the same Specs (each has an agent version), off the same.
    let all = turn(cx, w, &view, call("commands", json!({ "all": true }), g, 5)).unwrap().outcome.expect("commands");
    assert_eq!(offs(&all), want(&[]));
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
    turn(cx, w, &view, refused_verb(g, 1));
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
    // The window's root has the keys (nothing focused is `none`:
    // `state_says_which_kind_of_element_has_the_keys`).
    let blur = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).unwrap();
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
    let named = view.read_with(cx, |v, _| v.ctl_names.named());
    let _ = state(cx, json!({}));
    assert_eq!(view.read_with(cx, |v, _| v.ctl_names.named()), named);
}

/// The demo's prompts, answered: no card up (its keys would be the
/// root's: `card`).
fn no_prompts(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let ids: Vec<u64> = v.model.transcript.pending_prompts().iter().map(|p| p.id).collect();
        for prompt_id in ids {
            v.model.transcript.apply(&synaps_client::protocol::SessionEvent::PromptResolved { prompt_id });
        }
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(!view.read_with(cx, |v, _| v.card_up()), "no card up");
}

/// The focus kind `state` says (§3.4), as the lane reads it in a turn.
fn kind_read(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, g: GrantId, n: u8) -> String {
    let st = turn(cx, w, view, call("state", json!({}), g, n)).unwrap().outcome.expect("state");
    st["result"]["window"]["focus"].as_str().map(str::to_string).expect("a kind")
}

/// `of`'s handle has the keys, and still has them after the frame that
/// follows: an element draws it (one no element draws loses them to the
/// window's root: [`kind_held`]).
fn keys_to(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    what: &str,
    of: &dyn Fn(&AppView, &gpui_kit::App) -> gpui_kit::FocusHandle,
) {
    let f = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                let f = of(v, cx);
                window.focus(&f, cx);
                f
            })
        })
        .unwrap();
    let now = cx.update_window(w, |_, window, cx| window.focused(cx)).unwrap();
    assert!(now.as_ref() == Some(&f), "{what}: the keys stay where they were put");
}

/// The focus kind `state` says while `of`'s handle has the keys (`None`:
/// nothing has them), read in the same update: for a holder no frame
/// keeps (the window's root takes the keys back when a frame has drawn
/// without them: `AppView`'s focus-lost fallback).
fn kind_held(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, of: Option<&gpui_kit::FocusHandle>) -> String {
    cx.update_window(w, |_, window, cx| {
        match of {
            Some(f) => window.focus(f, cx),
            None => window.blur(cx),
        }
        view.update(cx, |v, cx| {
            let mut names = crate::control_state::Names::default();
            names.settle(v);
            let st = v.control_state(&names, None, &serde_json::Map::new(), window, cx).expect("state");
            st["window"]["focus"].as_str().map(str::to_string).expect("a kind")
        })
    })
    .unwrap()
}

/// §3.4's focus kind is what has the keys, never inferred from what the
/// pane shows (D2 checklist 12, Shady #245 B3.4): nothing focused is
/// `none`, whatever is on screen; the window's root is the focused pane's
/// `list`, its card's (`card`) or its view's (`view`: Settings, an image);
/// each input is its own kind (the rail's find and the pane's Find field
/// are `find`; a card's secret field and Allow all box, an entered card's
/// keys and a draft's are its `card`; a pane's walk is its `list`; the op
/// log is a `view`); the root while a menu has the keys there (each of
/// the five, alone) is `other`
/// (the naming row's field: `the_naming_rows_field_is_other_as_f2_opens_it`;
/// a holder of no kind: `a_holder_of_no_kind_is_other_whatever_is_shown`).
#[gpui_kit::test]
fn state_says_which_kind_of_element_has_the_keys(cx: &mut TestAppContext) {
    use synaps_client::protocol::SessionEvent;
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let n = std::cell::Cell::new(0u8);
    let kind = |cx: &mut TestAppContext| {
        n.set(n.get() + 1);
        kind_read(cx, w, &view, g, n.get())
    };
    let to = |cx: &mut TestAppContext, what: &str, of: &dyn Fn(&AppView, &gpui_kit::App) -> gpui_kit::FocusHandle| {
        keys_to(cx, w, &view, what, of)
    };
    no_prompts(cx, w, &view);
    assert_eq!(kind_held(cx, w, &view, None), "none", "nothing has the keys: a chat on screen");
    to(cx, "the root, a chat on screen", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "list", "the root, a chat on screen");
    to(cx, "composer", &|v, cx| v.panes.cur.composer.read(cx).focus_handle(cx));
    assert_eq!(kind(cx), "composer");
    // The walk's keys, and a draft's: each pane's frame hands them back
    // to the composer when no walk or no draft is under way (`sync_walk`,
    // `sync_edit`), so they are read in the same update.
    let walk = view.read_with(cx, |v, _| v.panes.cur.walk.focus.clone().expect("the walk's focus, made"));
    assert_eq!(kind_held(cx, w, &view, Some(&walk)), "list", "the pane's walk");
    to(cx, "the rail's find", &|v, cx| v.find_input.read(cx).focus_handle(cx));
    assert_eq!(kind(cx), "find", "the rail's find");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.find_open(window, cx))).unwrap();
    assert_eq!(kind(cx), "find", "the pane's Find field");
    let edit = view.read_with(cx, |v, _| v.panes.cur.edit.focus.clone().expect("the draft keys' focus, made"));
    assert_eq!(kind_held(cx, w, &view, Some(&edit)), "card", "a draft's keys");
    // The entered card's focus, as its first entry makes it (an entered
    // card's keys for real: keys_tests' `an_entered_cards_keys_and_its_note_are_its_card_in_state`).
    let entered = view.update(cx, |v, cx| v.panes.cur.ask.focus.insert(cx.focus_handle()).clone());
    assert_eq!(kind_held(cx, w, &view, Some(&entered)), "card", "an entered card's keys");
    // The op log, over the pane: its keys are a view's.
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.oplog_toggle(window, cx))).unwrap();
    assert!(view.read_with(cx, |v, _| v.oplog.is_some()), "the op log is open");
    assert_eq!(kind(cx), "view", "the op log");
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.oplog_toggle(window, cx))).unwrap();
    view.update(cx, |v, _| v.gear_menu = true);
    to(cx, "the root while the gear's menu has its keys", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "other", "the root while the gear's menu has its keys");
    view.update(cx, |v, _| v.gear_menu = false);
    to(cx, "the menu closed", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "list", "the menu closed");
    // Each of the root's other menus, alone (#255's strict mutants: each
    // of the five the only one open, the gear's above), read where the
    // keys are, in the same update.
    {
        use crate::menu::{At, Item, Menu};
        type Set = Box<dyn Fn(&mut AppView, bool)>;
        fn set(f: impl Fn(&mut AppView, bool) + 'static) -> Set {
            Box::new(f)
        }
        let at = At::Point(gpui_kit::point(gpui_kit::px(200.), gpui_kit::px(200.)));
        let (root, pane) = view.read_with(cx, |v, _| (v.focus.clone(), v.panes.focused));
        let menus: Vec<(&str, Set)> = vec![
            (
                "a worker's menu",
                set(move |v, on| {
                    let target = crate::wtabs::Target { session: "s".into(), who: crate::wtabs::Who::new(2, "w", None), tab: None };
                    v.menu = on.then(|| (Menu::new(vec![Item::new(crate::wtabs::Act::Open, "Open")], at, false), target));
                }),
            ),
            (
                "a session's menu",
                set(move |v, on| {
                    let target = crate::app::SessionTarget { session: "s".into(), tab: None, row: None };
                    v.smenu = on.then(|| (Menu::new(vec![Item::new(crate::app::SessionAct::Rename, "Rename")], at, false), target));
                }),
            ),
            ("the workers menu", set(move |v, on| v.wmenu = on.then(|| Menu::new(vec![Item::new(1u64, "w")], at, false)))),
            (
                "a picker",
                set(move |v, on| {
                    let t = crate::choice::Target {
                        kind: crate::choice::Kind::Model,
                        pane,
                        attach_seq: 1,
                        values: Vec::new(),
                        current: "m".into(),
                        loading: false,
                        note: None,
                        notice: None,
                        pending: None,
                        refused: None,
                        off: None,
                        more: 0,
                        all: Vec::new(),
                        providers: Vec::new(),
                        names: Vec::new(),
                        shown: None,
                    };
                    v.choice.menu = on.then(|| (Menu::new(vec![Item::new(0usize, "m")], at, false), t));
                }),
            ),
        ];
        for (what, open) in &menus {
            view.update(cx, |v, _| open(v, true));
            assert_eq!(kind_held(cx, w, &view, Some(&root)), "other", "the root while {what} has its keys, alone");
            view.update(cx, |v, _| open(v, false));
            assert_eq!(kind_held(cx, w, &view, Some(&root)), "list", "{what} closed");
        }
    }
    // A secret prompt: the card is up.
    view.update(cx, |v, cx| {
        let request = synaps_client::protocol::PromptRequest {
            id: 41,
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
    assert!(view.read_with(cx, |v, _| v.card_up()), "the card is up");
    to(cx, "the root has the card's keys", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "card", "the root has the card's keys");
    to(cx, "its secret field", &|v, cx| v.panes.cur.secret_input.read(cx).focus_handle(cx));
    assert_eq!(kind(cx), "card", "its secret field");
    // Its Allow all box (a secret prompt offers none: nothing draws it).
    let all = view.read_with(cx, |v, _| v.panes.cur.allow_all_focus.clone());
    assert_eq!(kind_held(cx, w, &view, Some(&all)), "card", "its Allow all box");
    to(cx, "the composer, the card up", &|v, cx| v.panes.cur.composer.read(cx).focus_handle(cx));
    assert_eq!(kind(cx), "composer", "the composer, the card up");
    assert_eq!(kind_held(cx, w, &view, None), "none", "nothing has the keys: the card up");
    view.update(cx, |v, cx| {
        v.model.transcript.apply(&SessionEvent::PromptResolved { prompt_id: 41 });
        cx.notify();
    });
    settle(cx, w, 8);
    // Settings: the root is its surface, its find field its own.
    view.update(cx, |v, cx| {
        v.model.tabs.open_view(crate::tabs::Kind::Settings);
        cx.notify();
    });
    settle(cx, w, 8);
    to(cx, "the root, Settings on screen", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "view", "the root, Settings on screen");
    to(cx, "Settings' find field", &|v, cx| v.settings_find.read(cx).focus_handle(cx));
    assert_eq!(kind(cx), "view", "Settings' find field");
    assert_eq!(kind_held(cx, w, &view, None), "none", "nothing has the keys: Settings on screen");
    // An image: a view too.
    view.update(cx, |v, cx| {
        let image = crate::tabs::ImageTab {
            key: "img-1".into(),
            hash: 7,
            dims: Some((64, 48)),
            caption: "64×48".into(),
            own: true,
            view: Default::default(),
        };
        v.model.tabs.open_image(image, "a.png");
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.kind)), Some(crate::tabs::Kind::Image));
    to(cx, "the root, an image on screen", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "view", "the root, an image on screen");
    // The palette's field.
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::app::palette_keys(cfg!(target_os = "macos")).1);
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.palette.is_some()), "the palette is open");
    assert_eq!(kind(cx), "palette");
}

/// The naming row's field is `other` (§3.4; Shady #244 R3 part B), as the
/// user opens it: F2 on the chat on screen opens the row and puts the keys
/// in its field; F2 again closes it, and the root has the keys: `list`.
#[gpui_kit::test]
fn the_naming_rows_field_is_other_as_f2_opens_it(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    no_prompts(cx, w, &view);
    keys_to(cx, w, &view, "the root, a chat on screen", &|v, _| v.focus.clone());
    assert_eq!(kind_read(cx, w, &view, g, 1), "list", "the root, a chat on screen");
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::app::RENAME_KEY);
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.model.named.naming), "F2 opens the naming row");
    let at =
        cx.update_window(w, |_, window, cx| view.read_with(cx, |v, cx| v.name_input.read(cx).focus_handle(cx).is_focused(window))).unwrap();
    assert!(at, "its field has the keys");
    assert_eq!(kind_read(cx, w, &view, g, 2), "other", "the naming row's field");
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::app::RENAME_KEY);
    settle(cx, w, 8);
    assert!(!view.read_with(cx, |v, _| v.model.named.naming), "F2 again closes it");
    keys_to(cx, w, &view, "the root again", &|v, _| v.focus.clone());
    assert_eq!(kind_read(cx, w, &view, g, 3), "list", "the root again");
}

/// A focus holder of no kind §3.4 names is `other`, whatever the pane
/// shows (Shady #244 R3 part B): a view on screen makes the root its
/// surface and its own keys `view`, never a holder it doesn't own; a card
/// up, the root's keys are its, never a holder's it doesn't own. Each
/// screen: a chat (its card up, then not), Settings, Usage (its stops are
/// its own), an image.
#[gpui_kit::test]
fn a_holder_of_no_kind_is_other_whatever_is_shown(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    let n = std::cell::Cell::new(0u8);
    let kind = |cx: &mut TestAppContext| {
        n.set(n.get() + 1);
        kind_read(cx, w, &view, g, n.get())
    };
    let stray = view.update(cx, |_, cx| cx.focus_handle());
    assert!(view.read_with(cx, |v, _| v.card_up()), "the demo's prompt: its card up");
    assert_eq!(kind_held(cx, w, &view, Some(&stray)), "other", "a chat on screen, its card up");
    no_prompts(cx, w, &view);
    assert_eq!(kind_held(cx, w, &view, Some(&stray)), "other", "a chat on screen");
    let shown = |cx: &mut TestAppContext, k: crate::tabs::Kind| {
        view.update(cx, |v, cx| {
            v.model.tabs.open_view(k);
            cx.notify();
        });
        settle(cx, w, 8);
        assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), Some(k));
    };
    shown(cx, crate::tabs::Kind::Settings);
    keys_to(cx, w, &view, "the root, Settings on screen", &|v, _| v.focus.clone());
    assert_eq!(kind(cx), "view", "the root, Settings on screen");
    assert_eq!(kind_held(cx, w, &view, Some(&stray)), "other", "Settings on screen");
    shown(cx, crate::tabs::Kind::Usage);
    let (limit, chip) = view.read_with(cx, |v, _| {
        let s = &v.usage_stops;
        (s.stop(crate::usage_view::Stop::Limit).clone(), s.range_chip(crate::usage::Range::ALL[0]).clone())
    });
    assert_eq!(kind_held(cx, w, &view, Some(&limit)), "view", "Usage's limit button, its own stop");
    assert_eq!(kind_held(cx, w, &view, Some(&chip)), "view", "a range chip of Usage's");
    assert_eq!(kind_held(cx, w, &view, Some(&stray)), "other", "Usage on screen");
    view.update(cx, |v, cx| {
        let image = crate::tabs::ImageTab {
            key: "img-1".into(),
            hash: 7,
            dims: Some((64, 48)),
            caption: "64×48".into(),
            own: true,
            view: Default::default(),
        };
        v.model.tabs.open_image(image, "a.png");
        cx.notify();
    });
    settle(cx, w, 8);
    assert_eq!(kind_held(cx, w, &view, Some(&stray)), "other", "an image on screen");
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

/// D2's 8a: a settle that finds the window's tabs as the last one left
/// them changes nothing and rebuilds nothing. One tab closed and another
/// opened, the count the same, is a change: the new tab gets the next
/// name, the closed one's name goes, and nothing else's moves.
#[gpui_kit::test]
fn the_names_rebuild_only_when_the_tabs_change(cx: &mut TestAppContext) {
    use crate::tabs::Place;
    let (_w, view) = window(cx);
    view.update(cx, |v, _| {
        let count = |v: &AppView| v.panes.iter().map(|p| v.tabs_of(p).iter().count()).sum::<usize>();
        v.model.tabs.open("20261220-000001-8a8b", "a", Place::New);
        v.model.tabs.open("20261220-000002-8a8b", "b", Place::New);
        v.control_names();
        let n = v.ctl_names.pane(&v.panes.cur).expect("the pane's name");
        let names = |v: &AppView| v.model.tabs.iter().map(|t| (t.id, v.ctl_names.tab(n, t.id))).collect::<Vec<_>>();
        let (built, before) = (v.ctl_names.rebuilds(), names(v));
        assert!(before.iter().all(|(_, name)| name.is_some()), "every tab named: {before:?}");
        assert_eq!(v.ctl_names.named().1, count(v));
        v.control_names();
        assert_eq!((v.ctl_names.rebuilds(), names(v)), (built, before.clone()), "nothing changed: nothing rebuilt");
        let ix = v.model.tabs.iter().position(|t| t.session.as_deref() == Some("20261220-000001-8a8b")).expect("a's tab");
        let a = v.model.tabs.iter().nth(ix).expect("a's tab").id;
        let total = count(v);
        assert!(v.model.tabs.close(ix), "a closed");
        v.model.tabs.open("20261220-000003-8a8b", "c", Place::New);
        assert_eq!(count(v), total, "one closed, one opened");
        v.control_names();
        assert_eq!(v.ctl_names.rebuilds(), built + 1, "a change: rebuilt once");
        let c = v.model.tabs.iter().find(|t| t.session.as_deref() == Some("20261220-000003-8a8b")).expect("c's tab").id;
        let newest = before.iter().filter_map(|(_, name)| name.map(|x| x.get())).max().expect("names");
        assert_eq!(v.ctl_names.tab(n, c).map(|x| x.get()), Some(newest + 1), "c: the next name");
        assert_eq!(v.ctl_names.tab(n, a), None, "a's name gone with it");
        for (id, name) in before.iter().filter(|(id, _)| *id != a) {
            assert_eq!(v.ctl_names.tab(n, *id), *name, "the others' names as they were");
        }
        assert_eq!(v.ctl_names.named().1, count(v), "only the window's tabs named");
    });
}

/// App control D2's 8a (§5.3's budget, on 9 panes × 500 tabs): what the
/// names cost a turn grows with the window's tabs, not with their square.
/// A turn that takes a call settles them, a verb's turn twice, and
/// `state` names each tab. With 8 times the tabs, a settle and every
/// tab's name take under 24 times as long (linear: about 8). Each tab
/// looked for in a list of them, they took about 64 times as long, and
/// 9 × 500 tabs cost each turn about 6 ms in the release build (#251's
/// harness, run 50611177047). The fastest of 7 runs each, in this build.
#[gpui_kit::test]
fn the_names_cost_a_turn_grows_with_the_tabs_not_with_their_square(cx: &mut TestAppContext) {
    use std::time::Instant;
    let (_w, view) = window(cx);
    let tabs = |v: &AppView| v.panes.iter().map(|p| v.tabs_of(p).iter().count()).sum::<usize>();
    let grow = |cx: &mut TestAppContext, to: usize| {
        view.update(cx, |v, _| {
            let mut i = 0;
            while tabs(v) < to {
                v.model.tabs.open(&format!("20261220-{i:06}-8a8a"), "t", crate::tabs::Place::New);
                i += 1;
            }
            v.control_names();
        });
    };
    let cost = |cx: &mut TestAppContext| {
        view.update(cx, |v, _| {
            (0..7)
                .map(|_| {
                    let at = Instant::now();
                    v.control_names();
                    let mut named = 0;
                    for p in v.panes.iter() {
                        let n = v.ctl_names.pane(p).expect("a pane's name");
                        named += v.tabs_of(p).iter().filter(|t| v.ctl_names.tab(n, t.id).is_some()).count();
                    }
                    let took = at.elapsed();
                    assert_eq!(named, tabs(v), "every tab named");
                    took
                })
                .min()
                .expect("runs")
        })
    };
    grow(cx, 560);
    let small = cost(cx);
    grow(cx, 8 * 560);
    let big = cost(cx);
    let times = big.as_secs_f64() / small.as_secs_f64().max(1e-9);
    assert!(times < 24., "8 times the tabs: {small:?}, then {big:?}, {times:.1} times as long");
}

/// D2's 8a (§5.3's budget; #251's harness: `state` on 9 panes × 500 tabs
/// about 12 ms a turn, of which `fit` about 4 ms and its tabs built
/// 0.5 ms): `state` builds and sizes only what its room could hold, not
/// the window's every tab. Its room (`ROOM`, 60 KiB) holds about 700 tabs
/// at the fewest bytes one takes, so no state needs more than a thousand
/// built; and this window's tabs are small (about 115 bytes each), so its
/// room's checks need a few times the room of JSON, not the 500 KiB its
/// every tab makes, sized again at each halving.
#[gpui_kit::test]
fn state_builds_and_sizes_only_what_its_room_could_hold(cx: &mut TestAppContext) {
    use crate::control_state::{BUILT, SIZED};
    let (w, view) = window(cx);
    let all = view.update(cx, |v, _| {
        let mut i = 0;
        while v.model.tabs.iter().count() < 8 * 560 {
            v.model.tabs.open(&format!("20261220-{i:06}-8a8c"), "t", crate::tabs::Place::New);
            i += 1;
        }
        v.control_names();
        v.model.tabs.iter().count()
    });
    let (st, built, sized) = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                BUILT.with(|b| b.set(0));
                SIZED.with(|b| b.set(0));
                let st = v.control_state(&v.ctl_names, None, &serde_json::Map::new(), window, cx).expect("state");
                (st, BUILT.with(std::cell::Cell::get), SIZED.with(std::cell::Cell::get))
            })
        })
        .unwrap();
    let per = st["truncated"]["tabs_per_pane"].as_u64().expect("its tabs cut");
    let tabs = st["panes"][0]["tabs"].as_array().expect("the pane's tabs");
    assert!(tabs.len() as u64 <= per + 1 && tabs.iter().any(|t| t["current"] == json!(true)), "{per} a pane, the current kept");
    assert!(serde_json::to_vec(&st).unwrap().len() <= crate::control_state::ROOM, "within its room");
    assert!(built <= 1_000, "{built} of the window's {all} tabs built, for {} sent", tabs.len());
    assert!(sized <= 4 * cards_spec::control::STATE_MAX, "{sized} bytes of JSON sized to fit {} tabs", tabs.len());
}

/// D2's 8a, round 3 (#251's harness on round 2: `state` on 9 panes × 500
/// tabs 1029 µs a turn, of which reading every strip's tabs and naming
/// each about a quarter): `state` reads of the window's strips only the
/// tabs it builds, each pane's first ones to its cap and its current one,
/// not every tab to find which those are. Names still settle over every
/// tab (§2.1); `state` reads them.
#[gpui_kit::test]
fn state_reads_only_the_tabs_it_builds(cx: &mut TestAppContext) {
    use crate::control_state::{BUILT, WALKED};
    let (w, view) = window(cx);
    let all = view.update(cx, |v, _| {
        let mut i = 0;
        while v.model.tabs.iter().count() < 8 * 560 {
            v.model.tabs.open(&format!("20261220-{i:06}-8a8d"), "t", crate::tabs::Place::New);
            i += 1;
        }
        v.control_names();
        v.model.tabs.iter().count()
    });
    let (st, walked, built) = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                WALKED.with(|b| b.set(0));
                BUILT.with(|b| b.set(0));
                let st = v.control_state(&v.ctl_names, None, &serde_json::Map::new(), window, cx).expect("state");
                (st, WALKED.with(std::cell::Cell::get), BUILT.with(std::cell::Cell::get))
            })
        })
        .unwrap();
    let sent = st["panes"][0]["tabs"].as_array().expect("the pane's tabs").len();
    assert!(st["truncated"]["tabs_per_pane"].is_u64(), "its tabs cut");
    assert!(built < all, "{built} of {all} built");
    assert_eq!(walked, built, "{walked} of the window's {all} tabs read, {built} built, {sent} sent");
}

/// D2's 8a, round 3: `state`, reading each strip's tabs by place (its
/// first ones to its cap, and its current one), says what it said
/// reading, naming and building every tab, byte for byte
/// (`control_state_as_was`, the oracle). One pane's current tab first,
/// the last before the cap, at it, just past it, around the cut `fit`
/// makes, farther, last; a view on screen (the current tab is the chat
/// shown last, found by its id); a strip that fits whole; two panes.
#[gpui_kit::test]
fn state_read_by_place_says_what_every_tab_read_said(cx: &mut TestAppContext) {
    use crate::control_state::BUILT;
    let (w, view) = window(cx);
    let tag = std::cell::Cell::new(0usize);
    // `state` both ways, the window as it is; the tabs it built.
    let both = |cx: &mut TestAppContext, what: &str| -> (Value, usize) {
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.control_names();
                BUILT.with(|b| b.set(0));
                let now = v.control_state(&v.ctl_names, None, &serde_json::Map::new(), window, cx).expect("state");
                let built = BUILT.with(std::cell::Cell::get);
                let was = v.control_state_as_was(&v.ctl_names, None, window, cx);
                let (a, b) = (serde_json::to_vec(&was).unwrap(), serde_json::to_vec(&now).unwrap());
                assert!(
                    a == b,
                    "{what}: {} bytes as it was, {} as it is: {} against {}",
                    a.len(),
                    b.len(),
                    was["truncated"],
                    now["truncated"]
                );
                (now, built)
            })
        })
        .unwrap()
    };
    let grow = |cx: &mut TestAppContext, to: usize| {
        view.update(cx, |v, _| {
            while v.model.tabs.len() < to {
                tag.set(tag.get() + 1);
                v.model.tabs.open(&format!("20261220-{:06}-8a8e", tag.get()), "t", crate::tabs::Place::New);
            }
        });
    };
    // The chat tab at `ix` or the nearest after it (before, at the end)
    // made current: where it is.
    let focus = |cx: &mut TestAppContext, ix: usize| -> usize {
        view.update(cx, |v, _| {
            let t = &v.model.tabs;
            let ix = (ix..t.len()).chain((0..ix).rev()).find(|&i| t.get(i).is_some_and(|t| t.kind.attaches())).expect("a chat tab");
            v.model.tabs.focus(ix);
            assert_eq!(v.model.tabs.current_index(), Some(ix), "tab {ix} current");
            ix
        })
    };
    // A strip that fits whole: nothing cut, every tab built.
    grow(cx, 30);
    let len = view.read_with(cx, |v, _| v.model.tabs.len());
    for ix in [0, len / 2, len - 1] {
        let ix = focus(cx, ix);
        let (st, built) = both(cx, &format!("{len} tabs, {ix} current"));
        assert_eq!((st["truncated"].clone(), built), (Value::Null, len), "fits whole");
    }
    // One pane past its room: the cap from the first tab current (none
    // past it), and the cut `fit` makes below it.
    grow(cx, 8 * 560);
    let len = view.read_with(cx, |v, _| v.model.tabs.len());
    let first = focus(cx, 0);
    let (st, cap) = both(cx, "the first current");
    let per = st["truncated"]["tabs_per_pane"].as_u64().expect("cut") as usize;
    assert!(first < per && per <= cap && cap < len, "{first} current, cut to {per}, built to {cap}, of {len}");
    for ix in [per - 1, per, per + 1, cap - 1, cap, cap + 1, len / 2, len - 1] {
        let ix = focus(cx, ix);
        let (_, built) = both(cx, &format!("{ix} current, the cap {cap}, the cut {per}"));
        assert_eq!(built, cap + usize::from(ix >= cap), "{ix} current: built to the cap, and it past");
    }
    // A view on screen: the current tab is the chat shown last, past the cap.
    let ix = focus(cx, cap + 7);
    view.update(cx, |v, _| v.model.tabs.open_view(crate::tabs::Kind::Settings));
    let shown = view.read_with(cx, |v, _| v.model.tabs.current_index());
    assert_eq!(shown, Some(ix), "the chat shown last");
    let (_, built) = both(cx, "a view on screen");
    assert_eq!(built, cap + 1);
    // Two panes: the first as it was, the second of its own tabs.
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        cx.notify();
    });
    settle(cx, w, 8);
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(Some(crate::split::Side::Right), window, cx))).unwrap();
    wait(cx, w, &view, 1_000);
    assert_eq!(view.read_with(cx, |v, _| v.panes.iter().count()), 2, "split");
    grow(cx, 1500);
    let len = view.read_with(cx, |v, _| v.model.tabs.len());
    for ix in [0, len / 3, len - 1] {
        let ix = focus(cx, ix);
        both(cx, &format!("two panes, the second's {ix} current"));
    }
}

/// D2's 8a, round 4 (#251's harness on round 3b: tabs `state` 1015 µs on
/// a slow runner; its spans, run 50624277737: the export fitted to its
/// room, made a JSON value and dropped, 567 µs of 1235, the value alone
/// 463): a `state` call's turn reads the
/// window, builds its export to the cap and sizes it bare, and nothing
/// more on the window's thread. The export is fitted and made JSON off it,
/// as the lane's thread takes its reply (§5.3; with no lane, in tests, on
/// a thread of the test's own). The answer is what `state` read directly
/// says, byte for byte.
#[gpui_kit::test]
fn a_state_turn_fits_and_makes_its_json_off_the_windows_thread(cx: &mut TestAppContext) {
    use crate::control_state::{MADE, SIZED};
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    view.update(cx, |v, _| {
        let mut i = 0;
        while v.model.tabs.len() < 8 * 560 {
            v.model.tabs.open(&format!("20261220-{i:06}-8a8f"), "t", crate::tabs::Place::New);
            i += 1;
        }
    });
    settle(cx, w, 8);
    MADE.with(|m| m.set(0));
    SIZED.with(|m| m.set(0));
    let r = turn(cx, w, &view, call("state", json!({}), g, 1)).expect("an answer");
    let (made, sized) = (MADE.with(std::cell::Cell::get), SIZED.with(std::cell::Cell::get));
    let st = r.outcome.expect("state")["result"].clone();
    assert!(st["truncated"]["tabs_per_pane"].is_u64(), "fitted: {}", st["truncated"]);
    let direct = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| v.control_state(&v.ctl_names, Some(g), &serde_json::Map::new(), window, cx).expect("state"))
        })
        .unwrap();
    assert!(serde_json::to_vec(&st).unwrap() == serde_json::to_vec(&direct).unwrap(), "the answer is state's, byte for byte");
    assert_eq!(made, 0, "made JSON on the window's thread");
    assert!(sized < 8 * 1024, "{sized} bytes sized on the window's thread: more than the export bare");
}

/// D2's 8a, round 5 (Shady #254 R3-2): however the window's control goes,
/// its grant ends in the fences first, where the lane's thread checks every
/// read before writing it: at the app's quit (`control_teardown`, the
/// window's close too), and when the control state is dropped as it is.
#[gpui_kit::test]
fn the_windows_control_going_ends_its_grant_first(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    any(cx, w, &view);
    let fences = view.read_with(cx, |v, _| v.ctl.as_ref().expect("Any's state").desk.fences().clone());
    assert!(fences.grant(w1()).is_some(), "Any on");
    view.update(cx, |v, _| v.control_teardown());
    assert_eq!(fences.grant(w1()), None, "the app quits: its grant ended");
    assert!(view.read_with(cx, |v, _| v.ctl.as_ref().is_some_and(|c| !c.desk.any())), "the state left to the window's own end");
    any(cx, w, &view);
    assert!(fences.grant(w1()).is_some(), "Any on again");
    view.update(cx, |v, _| v.ctl = None);
    assert_eq!(fences.grant(w1()), None, "dropped as it is: its grant ended");
}

/// D2's 8a, round 4: `state` read in its turn, and fitted and made JSON
/// off the window's thread, fails as it did: in its turn, with the
/// failure `state` read directly gives. It is never replayed (§3.6: a
/// read is never reserved): the same id again is read afresh, the window
/// as it is then, whole. A verb's receipt beside it is kept and replayed
/// at once, as it was. And past its room, its answer is state's, within
/// the room.
#[gpui_kit::test]
fn state_off_the_windows_thread_fails_as_it_did_and_is_never_replayed(cx: &mut TestAppContext) {
    // A window with nothing in it, as the route tests' (no demo): the
    // demo's chats ask, which raises the window's attention and freezes
    // their pane, so G2 holds every verb there (`busy: needs_you`; CI
    // 50633634522: `attention: [true, true]`, the pane frozen).
    let (w, view) = super::control_route_ui_tests::window(cx);
    // Split panes on, and Any: the verb first, as Any's first call
    // (`a_replay_answers_the_first_receipt_and_runs_nothing`'s order).
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        cx.notify();
    });
    let g = any(cx, w, &view);
    // A verb, committed: its receipt kept.
    let split = turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 10)).expect("an answer").outcome.unwrap_or_else(|f| {
        let world = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| format!("{:?}", v.world(window, cx)))).unwrap();
        panic!("split: {f:?}; the gates' inputs: {world}")
    });
    wait(cx, w, &view, 1_000);
    let direct = |cx: &mut TestAppContext, args: &Value| {
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| v.control_state(&v.ctl_names, Some(g), args.as_object().unwrap(), window, cx))
        })
        .unwrap()
    };
    // The same failures, each in its turn.
    let bad = [json!({ "nope": 1 }), json!({ "cursor": "c0" }), json!({ "sessions": 3 }), json!({ "sessions": true, "cursor": 7 })];
    for (n, args) in (1..).zip(&bad) {
        let got = turn(cx, w, &view, call("state", args.clone(), g, n)).expect("an answer").outcome.expect_err("refused");
        assert_eq!(got, direct(cx, args).expect_err("refused"), "{args}");
        assert_eq!(got.fault, Fault::plain(Code::BadParams), "{args}");
    }
    // The same state id twice: each read afresh, whole, never replayed.
    let a = turn(cx, w, &view, call("state", json!({}), g, 11)).expect("an answer").outcome.expect("state");
    assert_eq!((a.get("replayed"), a["result"]["panes"].as_array().map(Vec::len)), (None, Some(2)), "{a}");
    assert_eq!(a["result"], direct(cx, &json!({})).expect("state"));
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.app_act(AppAct::ToggleRail, window, cx))).unwrap();
    settle(cx, w, 8);
    let b = turn(cx, w, &view, call("state", json!({}), g, 11)).expect("an answer").outcome.expect("state");
    assert_eq!(b.get("replayed"), None, "{b}");
    assert_ne!(b["result"]["window"]["rail"], a["result"]["window"]["rail"], "read afresh: the rail as it is now");
    assert_eq!(b["result"], direct(cx, &json!({})).expect("state"));
    // The verb's id again: its receipt, at once, as it was.
    let mut want = split.clone();
    want["replayed"] = json!(true);
    let again = turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 10)).expect("an answer").outcome.expect("replayed");
    assert_eq!(again, want);
    // Past its room: state's answer, within it.
    view.update(cx, |v, _| {
        let mut i = 0;
        while v.model.tabs.len() < 8 * 560 {
            v.model.tabs.open(&format!("20261220-{i:06}-8a90"), "t", crate::tabs::Place::New);
            i += 1;
        }
    });
    settle(cx, w, 8);
    let big = turn(cx, w, &view, call("state", json!({}), g, 12)).expect("an answer").outcome.expect("state");
    let bytes = serde_json::to_vec(&big["result"]).unwrap();
    assert!(bytes.len() <= crate::control_state::ROOM, "{} bytes, past the room", bytes.len());
    assert!(bytes == serde_json::to_vec(&direct(cx, &json!({})).expect("state")).unwrap(), "state's, byte for byte");
}

/// §2.1: `state`'s split tree, as it said it when it was a JSON value
/// (#238 made it `SplitOut`, the same JSON): a pane is its name; a split,
/// its way (`row`, `column`), each kid's share in whole percent, and its
/// kids, in order (a right or down split's new pane after the one split).
/// Names are given at a turn, in `Panes::iter`'s order (the focused pane
/// first), so the one pane is named `p1` before the first split: named
/// only after it, the new pane, focused, would be `p1` and the first
/// `p2` (§2.1 names each pane once; it says no order).
#[gpui_kit::test]
fn the_split_tree_says_each_splits_way_shares_and_kids(cx: &mut TestAppContext) {
    use crate::split::Side;
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        cx.notify();
    });
    settle(cx, w, 8);
    // Each split splits the focused pane; the new one is focused.
    let split = |cx: &mut TestAppContext, side: Side| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(Some(side), window, cx))).unwrap();
        wait(cx, w, &view, 1_000);
    };
    let n = std::cell::Cell::new(0u8);
    let tree = |cx: &mut TestAppContext| {
        n.set(n.get() + 1);
        turn(cx, w, &view, call("state", json!({}), g, n.get())).unwrap().outcome.expect("state")["result"]["window"]["split"].clone()
    };
    assert_eq!(tree(cx), json!({ "pane": "p1" }), "the one pane, named before any split");
    split(cx, Side::Right);
    let two = tree(cx);
    assert_eq!(two, json!({ "split": "row", "shares": [50, 50], "kids": [{ "pane": "p1" }, { "pane": "p2" }] }), "{two}");
    split(cx, Side::Down);
    let three = tree(cx);
    let column = json!({ "split": "column", "shares": [50, 50], "kids": [{ "pane": "p2" }, { "pane": "p3" }] });
    assert_eq!(three, json!({ "split": "row", "shares": [50, 50], "kids": [{ "pane": "p1" }, column] }), "{three}");
}

/// §2.1, Shady #221 B1: the names are the process's, not one Any's. The
/// control state freed at Off (nothing reserved) or once its last entry
/// expired, the next Any names on from where it was: a pane or tab that
/// stayed keeps its name, and a new pane, a new tab or one reopened never
/// gets a name used before.
#[gpui_kit::test]
fn the_names_outlive_the_control_state(cx: &mut TestAppContext) {
    use crate::tabs::Kind;
    use std::collections::BTreeSet;
    let (w, view) = window(cx);
    // The chat, Settings and Usage in the first pane; splits on.
    view.update(cx, |v, cx| {
        v.model.tabs.open_view(Kind::Settings);
        v.model.tabs.open_view(Kind::Usage);
        v.app_settings.split = true;
        cx.notify();
    });
    settle(cx, w, 8);
    let n = std::cell::Cell::new(0u8);
    // Each pane's name, sorted, with its tabs' kinds and names.
    let names = |cx: &mut TestAppContext, g: GrantId| {
        n.set(n.get() + 1);
        let st = turn(cx, w, &view, call("state", json!({}), g, n.get())).unwrap().outcome.expect("state")["result"].clone();
        let mut panes: Vec<(String, Vec<(String, String)>)> = st["panes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let tabs =
                    p["tabs"].as_array().unwrap().iter().map(|t| (t["kind"].as_str().unwrap().into(), t["id"].as_str().unwrap().into()));
                (p["id"].as_str().unwrap().to_string(), tabs.collect())
            })
            .collect();
        panes.sort();
        panes
    };
    let tab = |panes: &[(String, Vec<(String, String)>)], pane: &str, kind: &str| {
        panes.iter().find(|p| p.0 == pane).and_then(|p| p.1.iter().find(|t| t.0 == kind)).map(|t| t.1.clone())
    };
    let every = |panes: &[(String, Vec<(String, String)>)]| -> BTreeSet<String> {
        panes.iter().flat_map(|p| std::iter::once(p.0.clone()).chain(p.1.iter().map(|t| t.1.clone()))).collect()
    };
    let split = |cx: &mut TestAppContext| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.split_pane(None, window, cx))).unwrap();
        wait(cx, w, &view, 1_000);
    };
    let off = |cx: &mut TestAppContext| view.update(cx, |v, cx| v.control_off(cx));
    let g = any(cx, w, &view);
    let one = names(cx, g);
    let (chat, settings, usage) =
        (tab(&one, "p1", "chat").unwrap(), tab(&one, "p1", "settings").unwrap(), tab(&one, "p1", "usage").unwrap());
    // Off, nothing reserved (reads never are): the control state freed.
    off(cx);
    assert!(view.read_with(cx, |v, _| v.ctl.is_none()), "freed at Off");
    // Meanwhile Settings closed and reopened, and a pane split off.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Settings).unwrap();
        v.close_tab(ix);
        v.model.tabs.open_view(Kind::Settings);
        cx.notify();
    });
    split(cx);
    let g = any(cx, w, &view);
    let two = names(cx, g);
    assert_eq!(two.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["p1", "p2"], "{two:?}");
    assert_eq!(
        (tab(&two, "p1", "chat"), tab(&two, "p1", "usage")),
        (Some(chat.clone()), Some(usage.clone())),
        "the tabs that stayed keep theirs"
    );
    let reopened = tab(&two, "p1", "settings").unwrap();
    assert!(!every(&one).contains(&reopened), "reopened: a new name, not {settings}: {two:?}");
    let new2: BTreeSet<String> = every(&two).difference(&every(&one)).cloned().collect();
    assert!(new2.contains("p2") && new2.contains(&reopened), "{two:?}");
    // A verb's refused entry keeps the control state past Off, until it
    // expires; meanwhile p2 closes and another pane splits off.
    turn(cx, w, &view, refused_verb(g, 99)).expect("answered");
    off(cx);
    assert!(view.read_with(cx, |v, _| v.ctl.is_some()), "the entry keeps it");
    view.update(cx, |v, cx| {
        v.close_pane();
        cx.notify();
    });
    wait(cx, w, &view, 1_000);
    view.read_with(cx, |v, _| {
        let c = v.ctl.as_ref().unwrap();
        assert!(c.found == Found::Idle && c.summary.is_none(), "Off: the window's changes start nothing");
    });
    wait(cx, w, &view, ENTRY_MS);
    assert!(view.read_with(cx, |v, _| v.ctl.is_none()), "freed once it expired");
    split(cx);
    let g = any(cx, w, &view);
    let three = names(cx, g);
    assert_eq!(three.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["p1", "p3"], "p2's name gone for good: {three:?}");
    assert_eq!(tab(&three, "p1", "chat"), Some(chat), "{three:?}");
    let before: BTreeSet<String> = every(&one).union(&every(&two)).cloned().collect();
    let new3: BTreeSet<String> = every(&three).difference(&every(&two)).cloned().collect();
    assert!(new3.contains("p3") && new3.is_disjoint(&before), "never a name used before: {three:?}");
}

/// §1.6, Shady #221 B2: the summary follows the user's changes, with no
/// control traffic: a chat opened, another tab selected, a tab closed, a
/// pane split off and closed. A burst of changes is coalesced, at most 4
/// summaries a second, the last one the window as it ended. Off, the
/// window's changes dial nothing.
#[gpui_kit::test]
fn the_summary_follows_the_users_changes(cx: &mut TestAppContext) {
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    use gpui_kit::{Context, Window};
    let (w, view) = window(cx);
    let dir = std::env::temp_dir().join(format!("synaps-control-sum-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.sock");
    let l = UnixListener::bind(&path).unwrap();
    l.set_nonblocking(true).unwrap();
    view.update(cx, |v, cx| {
        v.dash.launch.control_flag = Some(path.display().to_string());
        v.app_settings.split = true;
        cx.notify();
    });
    let accept = |l: &UnixListener, within: Duration| {
        let by = Instant::now() + within;
        loop {
            match l.accept() {
                Ok((s, _)) => return Some(s),
                Err(_) if Instant::now() < by => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return None,
            }
        }
    };
    any(cx, w, &view);
    cx.run_until_parked();
    let s = accept(&l, Duration::from_secs(5)).expect("dialed");
    s.set_nonblocking(false).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut r = std::io::BufReader::new(s.try_clone().unwrap());
    let mut wr = s.try_clone().unwrap();
    let read = |r: &mut std::io::BufReader<std::os::unix::net::UnixStream>| {
        let mut line = String::new();
        match r.read_line(&mut line) {
            Ok(n) if n > 0 => Some(serde_json::from_str::<Value>(&line).unwrap()),
            _ => None,
        }
    };
    let mut write = |v: Value| wr.write_all(format!("{v}\n").as_bytes()).unwrap();
    assert_eq!(read(&mut r).unwrap()["method"], "hello");
    let daemon = crate::control_lane::test_daemon::life("b-test");
    write(json!({ "id": 0, "result": {
        "relay_boot": RelayBoot::mint([5; 16]), "features": [],
        "daemon": { "pid": daemon.pid, "generation": daemon.generation, "boot_id": daemon.boot_id, "profile": null },
    } }));
    assert_eq!(read(&mut r).unwrap()["method"], "desk.hello");
    write(json!({ "id": 1, "result": {} }));
    let showing = |v: &Value| -> Vec<String> {
        assert_eq!(v["method"], "desk.summary", "{v}");
        v["params"]["windows"][0]["showing"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect()
    };
    // A change, then summaries read until one shows `want` (5 s at most;
    // the first, the lane's own, among them).
    let mut until =
        |cx: &mut TestAppContext, what: &str, want: Vec<String>, change: &dyn Fn(&mut AppView, &mut Window, &mut Context<AppView>)| {
            cx.update_window(w, |_, window, cx| {
                view.update(cx, |v, cx| {
                    change(v, window, cx);
                    cx.notify();
                })
            })
            .unwrap();
            settle(cx, w, 8);
            let by = Instant::now() + Duration::from_secs(5);
            loop {
                let got = read(&mut r).map(|v| showing(&v));
                if got.as_ref() == Some(&want) {
                    return;
                }
                assert!(Instant::now() < by && got.is_some(), "{what}: never {want:?} (last {got:?})");
            }
        };
    let (ab12, ab13) = ("20261101-000000-ab12".to_string(), "20261101-000000-ab13".to_string());
    until(cx, "a chat opened", vec![ab12.clone()], &|v, _, _| {
        v.model.tabs.open("20261101-000000-ab12", "two", crate::tabs::Place::New);
    });
    until(cx, "another opened", vec![ab13.clone()], &|v, _, _| {
        v.model.tabs.open("20261101-000000-ab13", "three", crate::tabs::Place::New);
    });
    until(cx, "a tab selected", vec![ab12.clone()], &|v, _, _| {
        v.model.tabs.open("20261101-000000-ab12", "two", crate::tabs::Place::New);
    });
    until(cx, "a tab closed", vec![ab13.clone()], &|v, _, _| {
        let ix = v.model.tabs.iter().position(|t| t.session.as_deref() == Some("20261101-000000-ab12")).unwrap();
        v.close_tab(ix);
        v.model.tabs.open("20261101-000000-ab13", "three", crate::tabs::Place::New);
    });
    until(cx, "a pane split off", vec![ab13.clone(), ab13.clone()], &|v, window, cx| v.split_pane(None, window, cx));
    until(cx, "a pane closed", vec![ab13.clone()], &|v, _, _| v.close_pane());
    // A burst: twenty changes at once, then quiet.
    let t0 = Instant::now();
    for k in 0..20 {
        let chat = if k % 2 == 0 { "20261101-000000-ab12" } else { "20261101-000000-ab13" };
        view.update(cx, |v, cx| {
            v.model.tabs.open(chat, "x", crate::tabs::Place::New);
            cx.notify();
        });
    }
    settle(cx, w, 8);
    r.get_ref().set_read_timeout(Some(Duration::from_millis(800))).unwrap();
    let mut seen = Vec::new();
    while let Some(v) = read(&mut r) {
        seen.push(showing(&v));
    }
    let took = t0.elapsed().as_secs_f64();
    assert_eq!(seen.last(), Some(&vec![ab13.clone()]), "the last, the window as it ended: {seen:?}");
    assert!(seen.len() as f64 <= 1. + 4. * took, "at most 4 a second: {} in {took:.2} s", seen.len());
    // Off: the window's changes dial nothing.
    view.update(cx, |v, cx| v.control_off(cx));
    view.update(cx, |v, cx| {
        v.model.tabs.open("20261101-000000-ab12", "two", crate::tabs::Place::New);
        cx.notify();
    });
    settle(cx, w, 8);
    assert!(view.read_with(cx, |v, _| v.ctl.is_none()), "freed, and not made again");
    assert!(accept(&l, Duration::from_millis(500)).is_none(), "nothing dials after Off");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The timer fires once for each deadline: the dot's going out, then the
/// light's, never again for one that's due now.
#[gpui_kit::test]
fn the_timer_fires_once_a_deadline(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    let g = any(cx, w, &view);
    turn(cx, w, &view, call("state", json!({}), g, 1));
    turn(cx, w, &view, refused_verb(g, 2));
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
