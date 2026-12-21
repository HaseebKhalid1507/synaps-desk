//! D2's trace family 3, 4a (app-control DESIGN §6 item 3, §4.5, §5.5;
//! Shady's design review R3-2): the navigation and landing lifecycle,
//! across the relay. A relay played on a real socket at the window's
//! `--control-socket`, through the real lane thread (`lane_up`), and the
//! daemon played on another (`split_motion_tests`' harness, every attach
//! frame handed to the test: a create, which is a new chat or a resume,
//! is one too). A in the focused P0, B in P1; C and D live in the list.
//!
//! **The matrix.** STOP, a grant ending (Off), a desk disconnect and a
//! relay reload, each injected at the three points navigation has after
//! its commit:
//!
//! - **waiting:** a call held on the user's attach (G4 `attaching`).
//!   STOP and Off there are `route_nav_tests`' `attaching_then_cut`; a
//!   disconnect and a reload are here.
//! - **the landing,** success and failure: an agent's `session.open`
//!   committed, its attach sent in the turn and its `--wait` reply held,
//!   then the injection, then the daemon's answer.
//! - **the first frame:** a `tab.show` committed, and the injection in
//!   the same update of the window, before anything is drawn.
//!
//! Asserted, against §4.5's lifetimes table and §5.5: STOP and Off answer
//! what they cut in their turn, as its entry stands, and a disconnect or
//! a reload takes it with the connection (`cancelled: disconnected`,
//! retryable) and ends no grant. Committed stays committed: the resend is
//! its receipt, replayed, and its attach as it is now, on whichever relay
//! it came through. A landing is content only, in its own tab
//! incarnation; a failure keeps the tab and resumes nothing. Nothing
//! commits twice, nothing is created or resumed at the daemon, no input
//! is sent, and the user's pane and tab stay.
//!
//! **R3-2's traces** (an agent's tab change must never walk the ordinary
//! attach machinery into a resume, a deferred send or read marking):
//! show an ended tab; close the shown tab whose neighbour ended; rapid
//! background switches; landings after the user picks another tab,
//! closes or moves the tab, or focuses the pane (after STOP: the matrix);
//! unread through every path. The agent's path never makes an
//! `attach_wait`: each trace asserts it after every agent commit.
//!
//! A landing after STOP is audited `landed_after_stop` (§4.5): the
//! request whose attach it was, and its rev. The audit is the ring and its
//! file, and STOP closes the lane, so the line is asserted where the file
//! takes it: at its queue (`control_audit_tap`), and in the file itself.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use cards_spec::control::frame::DeskCall;
use cards_spec::control::{GrantId, RelayBoot};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use serde_json::{Value, json};

use super::nav_tests::{cmds_on, no_attach_follows};
use super::route_nav_tests::{
    C, D, ask, held, later, of, pane_name, rev, said, show_b, showing, tab_name, tabs_of_b, the_users, turns, unanswered, up,
    users_attach_of_c, users_switch_to_b, waiting, wanted,
};
use super::ui_tests::{P0, P1, poll, user};
use super::*;
use crate::control_lane::w1;
use crate::mark::{MARK_FOR, Region};
use crate::split_motion_tests::{A, B, Conn, attached, frame};
use crate::test_kit::control_route_ui_tests::{Relay, desk_call, lane_up};
use crate::test_waits;

/// A chat that ended: in no list the daemon gives, its journal on its
/// tab (the user's path would attach it, find it gone, and resume that).
const E: &str = "20261121-020000-eeee";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Inject {
    Stop,
    Off,
    Disconnect,
    Reload,
}

use Inject::{Disconnect, Off, Reload, Stop};

impl Inject {
    /// STOP or Off: the grant ends.
    fn ends_grant(self) -> bool {
        matches!(self, Stop | Off)
    }

    /// The relay the lane talks to after `self`: `lane_up`'s, or a
    /// reloaded relay's.
    fn boot(self) -> RelayBoot {
        RelayBoot::mint(if self == Reload { [6; 16] } else { [5; 16] })
    }

    fn name(self) -> &'static str {
        match self {
            Stop => "stop",
            Off => "off",
            Disconnect => "disconnect",
            Reload => "reload",
        }
    }
}

/// `i`, now, outside any turn. STOP and Off answer what they cut on the
/// lane before it goes (the caller reads it); a disconnect or a reload
/// ends the connection and serves the lane's redial as `i.boot()`'s relay.
fn inject(relay: &mut Relay, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, i: Inject) {
    match i {
        Stop => view.update(cx, |v, cx| v.control_stop(cx)),
        Off => view.update(cx, |v, cx| v.control_off(cx)),
        Disconnect | Reload => relay.redial(cx, w, view, i.boot()),
    }
}

/// Frame `n`'s answer as the desk wrote it, no turn taken (STOP and Off
/// answer in their own): summaries passed over.
fn answer_of(relay: &mut Relay, n: u64) -> Value {
    loop {
        match relay.next(5_000) {
            Ok(v) if v["id"] == json!(n) => return v,
            Ok(v) => assert_eq!(v["method"], "desk.summary", "{v}"),
            Err(closed) => panic!("no answer to {n} before the lane went (closed: {closed})"),
        }
    }
}

/// The window's live grant.
fn grant(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<GrantId> {
    view.read_with(cx, |v, _| v.ctl.as_ref().and_then(|c| c.desk.grant(w1())))
}

/// `desk.seen` of `call`'s id over the relay, frame `n`, as a reloaded
/// relay asks: its entry's state.
fn seen(relay: &mut Relay, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, n: u64, call: &DeskCall) -> Value {
    relay.send(json!({ "id": n, "method": "desk.seen", "params": { "request_id": call.request_id } }));
    let r = relay.reply(cx, w, view, n);
    r["result"]["state"]["is"].clone()
}

/// `call` again under grant `g`: as the relay routes the same id when the
/// user's Any is on again.
fn under(call: &DeskCall, g: GrantId) -> DeskCall {
    let mut c = call.clone();
    c.grant = g;
    c
}

/// The next connection at the daemon: an attach of `session`'s own,
/// never a create (a new chat, or a resume of a journal).
fn attach_of(attaches: &mpsc::Receiver<Conn>, what: &str, session: &str) -> Conn {
    let c = attaches.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{what}: none at the daemon"));
    assert_eq!((c.asked["attach"].as_str(), c.asked["session_id"].as_str()), (Some("existing"), Some(session)), "{what}: {}", c.asked);
    c
}

/// Nothing at the daemon within 300 ms: no attach, and no create (a new
/// chat, or a resume).
fn none_at_daemon(attaches: &mpsc::Receiver<Conn>, what: &str) {
    if let Ok(c) = attaches.recv_timeout(Duration::from_millis(300)) {
        panic!("{what}: {} at the daemon", c.asked);
    }
}

/// No input on `c`: of a chat's commands only a query or the release of
/// the attachment (submit, steer, cancel, answer, set, model, ... none).
fn no_input(c: &mut Conn, what: &str) {
    let cmds = cmds_on(c, Duration::from_millis(300));
    assert!(cmds.iter().all(|n| n == "detach" || n == "query"), "{what}: {cmds:?}");
}

/// No pane waits on the user's attach gate: the agent's path never makes
/// an `attach_wait` (R3-2: an agent's attach is sent in its commit's turn
/// or not at all).
fn no_attach_wait(cx: &mut TestAppContext, view: &Entity<AppView>, what: &str) {
    let waits: Vec<PaneId> = view.read_with(cx, |v, _| v.panes.iter().filter(|p| p.attach_wait.is_some()).map(|p| p.id).collect());
    assert!(waits.is_empty(), "{what}: an attach_wait in {waits:?}");
}

/// Pane `p`'s current tab's id.
fn current_tab(cx: &mut TestAppContext, view: &Entity<AppView>, p: PaneId) -> Option<u64> {
    view.read_with(cx, |v, _| v.panes.get(p).and_then(|q| v.tabs_of(q).current()).map(|t| t.id))
}

/// Pane `p`'s strip: each tab's id and chat, in order.
fn strip(cx: &mut TestAppContext, view: &Entity<AppView>, p: PaneId) -> Vec<(u64, Option<String>)> {
    view.read_with(cx, |v, _| v.tabs_of(v.panes.get(p).expect("the pane")).iter().map(|t| (t.id, t.session.clone())).collect())
}

/// The change marks drawn now.
fn shown(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<Region> {
    view.read_with(cx, |v, _| v.marks.shown().collect())
}

/// Every change mark's second run out: nothing shown, no timer left.
fn marks_ended(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, what: &str) {
    cx.executor().advance_clock(MARK_FOR);
    frame(cx, w);
    assert!(view.read_with(cx, |v, _| v.marks.is_empty() && v.marks.due().is_none()), "{what}: marks ended, no timer left");
}

/// The chats held in a store, sorted: what is attached.
fn attached_chats(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<String> {
    let mut held: Vec<String> = view.read_with(cx, |v, _| {
        v.model.lives.ids().iter().filter_map(|&l| v.model.lives[l].active.as_ref().map(|a| a.session_id.clone())).collect()
    });
    held.sort();
    held
}

/// The read book's UNREAD set.
fn unread(cx: &mut TestAppContext, view: &Entity<AppView>) -> Vec<String> {
    view.read_with(cx, |v, _| v.model.read.snapshot().0)
}

/// The daemon's answer to C's attach on `c`: C attached, or (`lands`
/// false) the attachment refused (`unknown session`), as the client hands
/// either over.
fn answer_c(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    events: &async_channel::Receiver<synaps_client::Event>,
    c: &mut Conn,
    seq: u64,
    lands: bool,
) {
    if lands {
        c.send(attached(C, None));
    } else {
        c.send(json!({ "type": "error", "session_id": null, "message": "unknown session" }));
    }
    test_waits::feed(cx, w, view, events, "C's answer handled", |v| v.lane.landing_of(seq).is_some());
    frame(cx, w);
}

// ── The matrix: waiting ──────────────────────────────────────────────────

/// 4a at waiting, the lane's end (§4.5's lifetimes: a desk connection
/// ends at its close or a relay reload; every Waiting entry is
/// `cancelled: disconnected`, retryable; no grant ends). A call held on
/// the user's attach of C in P1 (G4) goes with its connection: never
/// answered, its entry cancelled, as `desk.seen` over the next connection
/// says. It never runs, not when C lands either. Its resend there is
/// judged afresh and runs once, its receipt the new connection's relay's.
fn waiting_then_the_lane_ends(cx: &mut TestAppContext, i: Inject) {
    let name = format!("4a-waiting-{}", i.name());
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, &name);
    let (_seq, mut c) = users_attach_of_c(cx, w, &view, &attaches);
    let call = waiting(show_b(cx, &view, g, 1), 5_000);
    held(&mut relay, cx, w, &view, 1, &call);
    inject(&mut relay, cx, w, &view, i);
    assert_eq!(grant(cx, &view), Some(g), "no grant ended");
    assert_eq!(seen(&mut relay, cx, w, &view, 2, &call), json!("cancelled"), "its entry: cancelled (disconnected), retryable");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    turns(cx, w, &view);
    unanswered(&mut relay, 1);
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "it never ran");
    none_at_daemon(&attaches, "it never ran: no attach of B");
    // The resend, on the next connection: judged afresh, run once.
    let r = ask(&mut relay, cx, w, &view, 3, &call).expect("committed");
    let (p, b) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    assert_eq!(
        (&r["result"], r.get("replayed"), &r["life"]["relay_boot"]),
        (&json!({ "pane": p, "tab": b }), None, &json!(i.boot())),
        "its first commit, through the relay it came by: {r}"
    );
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "B in P1");
    let mut b2 = attach_of(&attaches, "B's attach, the agent's, in the commit's turn", B);
    no_attach_wait(cx, &view, "the resend's commit");
    turns(cx, w, &view);
    none_at_daemon(&attaches, "it ran once");
    no_input(&mut b2, "B's attachment");
    assert_eq!(tabs_of_b(cx, &view), 1, "no tab opened");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())), "the user's pane and tab");
}

#[gpui_kit::test]
fn waiting_on_the_users_attach_then_a_disconnect_cancels_the_call_and_its_resend_runs_once(cx: &mut TestAppContext) {
    waiting_then_the_lane_ends(cx, Disconnect);
}

#[gpui_kit::test]
fn waiting_on_the_users_attach_then_a_reload_cancels_the_call_and_its_resend_runs_once(cx: &mut TestAppContext) {
    waiting_then_the_lane_ends(cx, Reload);
}

// ── The matrix: the landing ──────────────────────────────────────────────

/// 4a at the landing (§5.5; §4.5's four things after STOP): the agent's
/// `session.open C --pane P1 --wait 5s` commits, C's attach sent in that
/// turn and its reply held for the landing. Then `i`, then the daemon's
/// answer: C attached (`lands`), or refused.
///
/// - STOP and Off answer the held reply in their turn as its receipt
///   stands: committed, `attach: pending`. A disconnect or a reload takes
///   it with the connection: never answered.
/// - The landing is content only, in its own tab: it fills C's tab in P1
///   and marks P1 and the rail, from their first frame for their second.
///   A failure keeps the tab, fills nothing and resumes nothing.
/// - Nothing more at the daemon (no create, no resume, no attach after
///   it, with the clock well past every gate), no input, and the user's
///   pane and tab stay.
/// - The resend on the next connection (after STOP or Off, the user's Any
///   on again: a new grant) is the commit's receipt, replayed, its rev,
///   and its attach as it is now: `landed`, or `failed: detached`.
/// - The audit file's queue takes a `landed_after_stop` line as the
///   landing comes, for STOP's landing alone (§4.5): none for Off's, a
///   disconnect's or a reload's (the grant live), or for a failure.
fn the_landing_after(cx: &mut TestAppContext, i: Inject, lands: bool) {
    let name = format!("4a-landing-{}-{}", i.name(), if lands { "lands" } else { "fails" });
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, &name);
    let tap = view.update(cx, |v, _| v.control_audit_tap());
    let p = pane_name(cx, &view, P1);
    let open = waiting(desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1), 5_000);
    held(&mut relay, cx, w, &view, 1, &open);
    let mut c = attach_of(&attaches, "C's attach, in the commit's turn", C);
    let seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let (c_tab, r1) = (current_tab(cx, &view, P1), rev(cx, &view));
    let t = tab_name(cx, &view, P1, of(C));
    no_attach_wait(cx, &view, "the agent's open");
    marks_ended(cx, w, &view, "the commit's");
    inject(&mut relay, cx, w, &view, i);
    let pending = json!({ "pane": p, "tab": t, "attach": "pending" });
    if i.ends_grant() {
        let a = answer_of(&mut relay, 1);
        assert_eq!((&a["result"]["result"], a["result"].get("replayed")), (&pending, None), "committed stays committed: {a}");
        assert_eq!(grant(cx, &view), None, "the grant ended");
    } else {
        unanswered(&mut relay, 1);
        assert_eq!(grant(cx, &view), Some(g), "no grant ended");
    }
    answer_c(cx, w, &view, &events, &mut c, seq, lands);
    let landed = landings(&tap);
    assert_eq!(landed.len(), usize::from(i == Stop && lands), "landed_after_stop at the audit file's queue: {landed:?}");
    view.read_with(cx, |v, _| {
        let pane = v.panes.get(P1).expect("P1");
        assert_eq!(v.tabs_of(pane).current().map(|t| t.id), c_tab, "its own tab, current");
        let l = &v.model.lives[pane.live];
        if lands {
            assert_eq!(v.lane.landing_of(seq), Some(Landing::Landed));
            assert!(l.is_active(C), "C fills its tab");
        } else {
            assert_eq!(v.lane.landing_of(seq), Some(Landing::Failed("unknown session".into())));
            assert!(l.active.is_none(), "nothing fills the tab");
            assert!(v.model.named.resuming.is_none(), "nothing resumes");
        }
        assert!(v.lane.sent.is_empty(), "no record left");
    });
    if lands {
        let mut m = shown(cx, &view);
        m.sort_by_key(|r| format!("{r:?}"));
        assert_eq!(m, vec![Region::Pane(P1), Region::Rail], "the landing's marks, from its first frame");
        marks_ended(cx, w, &view, "the landing's");
    }
    assert_eq!(strip(cx, &view, P1).len(), 2, "B's tab and C's: the tab stays");
    no_input(&mut c, "C's attachment");
    no_attach_follows(cx, w, &view, &attaches);
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())), "the user's pane and tab");
    // Its receipt again, on the next connection.
    let (mut relay, g) = if i.ends_grant() { lane_up(cx, w, &view, &format!("{name}-again")) } else { (relay, g) };
    let r = ask(&mut relay, cx, w, &view, 5, &under(&open, g)).expect("its receipt");
    let mut want = pending;
    want["attach"] = json!(if lands { "landed" } else { "failed: detached" });
    assert_eq!(
        (&r["result"], &r["rev"], &r["replayed"], &r["life"]["relay_boot"]),
        (&want, &json!(r1), &json!(true), &json!(i.boot())),
        "the commit's receipt, its attach as it is now: {r}"
    );
    none_at_daemon(&attaches, "nothing ran again");
}

#[gpui_kit::test]
fn the_landing_after_stop_lands(cx: &mut TestAppContext) {
    the_landing_after(cx, Stop, true);
}

#[gpui_kit::test]
fn the_landing_after_stop_fails(cx: &mut TestAppContext) {
    the_landing_after(cx, Stop, false);
}

#[gpui_kit::test]
fn the_landing_after_off_lands(cx: &mut TestAppContext) {
    the_landing_after(cx, Off, true);
}

#[gpui_kit::test]
fn the_landing_after_off_fails(cx: &mut TestAppContext) {
    the_landing_after(cx, Off, false);
}

#[gpui_kit::test]
fn the_landing_after_a_disconnect_lands(cx: &mut TestAppContext) {
    the_landing_after(cx, Disconnect, true);
}

#[gpui_kit::test]
fn the_landing_after_a_disconnect_fails(cx: &mut TestAppContext) {
    the_landing_after(cx, Disconnect, false);
}

#[gpui_kit::test]
fn the_landing_after_a_reload_lands(cx: &mut TestAppContext) {
    the_landing_after(cx, Reload, true);
}

#[gpui_kit::test]
fn the_landing_after_a_reload_fails(cx: &mut TestAppContext) {
    the_landing_after(cx, Reload, false);
}

/// The audit lines handed to the file's queue since last asked, each as
/// the file takes it.
fn drain(tap: &mpsc::Receiver<String>) -> Vec<Value> {
    tap.try_iter().map(|l| serde_json::from_str(&l).expect("a line of JSON")).collect()
}

/// Of those, the `landed_after_stop` lines.
fn landings(tap: &mpsc::Receiver<String>) -> Vec<Value> {
    drain(tap).into_iter().filter(|l| l["outcome"] == "landed_after_stop").collect()
}

/// §4.5: a landing after STOP is "audited `landed_after_stop`", and the
/// audit is the ring and its file (Stopped keeps the file). STOP closed
/// the lane: no pump, no wake, nothing waiting, so no turn follows the
/// landing to settle it, and no other call, Any again, settle or expiry
/// comes here. The landing hands its line to the file's queue itself
/// (Shady #273 B1): one line, the request whose attach it was
/// (`session.open`), its receipt's rev, the window, the epoch STOP moved
/// to and no grant, the desk's; the call's own line as it was. The same
/// landing told again adds nothing, and the line is queued before the
/// window's control state goes.
#[gpui_kit::test]
fn a_landing_after_stop_is_audited_landed_after_stop(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "4a-landed-after-stop");
    let tap = view.update(cx, |v, _| v.control_audit_tap());
    let p = pane_name(cx, &view, P1);
    let open = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &open).expect("committed");
    let mut c = attach_of(&attaches, "C's attach", C);
    let seq = wanted(cx, &view, P1).expect("P1 waits on C");
    view.update(cx, |v, cx| v.control_stop(cx));
    let queued = drain(&tap);
    let call: Vec<&Value> = queued.iter().filter(|l| l["request_id"] == json!(open.request_id)).collect();
    assert_eq!(call.len(), 1, "the call's own line, queued in its turn: {queued:?}");
    let call = call[0].clone();
    assert_eq!(call["outcome"], "ok", "{call}");
    assert!(view.read_with(cx, |v, _| v.control_lane_gone()), "STOP closed the lane: no pump, no wake, nothing waiting");
    let ring_call = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let log = v.ctl.as_ref().expect("the desk's state").desk.audit().log(w1(), 50, None);
            let entries = log["entries"].as_array().expect("entries").clone();
            entries.into_iter().filter(|l| l["request_id"] == json!(open.request_id) && l["outcome"] == "ok").collect::<Vec<Value>>()
        })
    };
    let before = ring_call(cx);
    answer_c(cx, w, &view, &events, &mut c, seq, true);
    let landed = drain(&tap);
    assert_eq!(landed.len(), 1, "the landing's line, at the file's queue as it lands, no turn after it: {landed:?}");
    let l = &landed[0];
    let epoch = view.read_with(cx, |v, _| v.ctl.as_ref().expect("the desk's state").desk.epoch());
    assert_eq!(
        (&l["outcome"], &l["request_id"], &l["cmd"], &l["rev"], &l["window"], &l["epoch"], &l["grant"], &l["desk"]),
        (
            &json!("landed_after_stop"),
            &json!(open.request_id),
            &json!("session.open"),
            &first["rev"],
            &json!(w1()),
            &json!(epoch),
            &Value::Null,
            &call["desk"]
        ),
        "the request whose attach landed, its receipt's rev, the window, STOP's epoch, no grant: {l}"
    );
    assert!(epoch > call["epoch"].as_u64().expect("the call's epoch"), "the epoch STOP moved to, not the call's: {l}");
    assert!(l["desk"].is_string() && l["at"].is_u64(), "as the file takes it: {l}");
    assert_eq!(ring_call(cx), before, "the call's own line, as it was");
    // The same landing told again, late: nothing more.
    view.update(cx, |v, _| v.control_landed(seq, |_| Landing::Landed));
    assert_eq!(drain(&tap), Vec::<Value>::new(), "a duplicate landing adds no line");
    let ring = view.read_with(cx, |v, _| v.ctl.as_ref().expect("the desk's state").desk.audit().log(w1(), 50, None));
    let once = ring["entries"].as_array().expect("entries").iter().filter(|l| l["outcome"] == "landed_after_stop").count();
    assert_eq!(once, 1, "one landing line in the ring: {ring}");
    // The window's control state goes (`Ctl`'s drop: its teardown). The
    // line was queued before it; nothing comes after.
    view.update(cx, |v, _| drop(v.ctl.take()));
    assert_eq!(tap.try_recv(), Err(mpsc::TryRecvError::Disconnected), "the queue's sender gone, nothing left behind");
}

/// The same landing at the audit file itself (the real queue and its
/// thread, off the window's): the line STOP's landing handed on is
/// appended, with nothing else asked of the desk and no clock moved.
#[gpui_kit::test]
fn a_landing_after_stop_reaches_the_audit_file(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "4a-landed-after-stop-file");
    let p = pane_name(cx, &view, P1);
    let open = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &open).expect("committed");
    let mut c = attach_of(&attaches, "C's attach", C);
    let seq = wanted(cx, &view, P1).expect("P1 waits on C");
    view.update(cx, |v, cx| v.control_stop(cx));
    answer_c(cx, w, &view, &events, &mut c, seq, true);
    let path = crate::theme::settings_path().expect("the tests' settings").with_file_name(crate::control_lane::AUDIT_FILE);
    let by = Instant::now() + Duration::from_secs(10);
    let line = loop {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let found = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|l| l["outcome"] == "landed_after_stop");
        match found {
            Some(l) => break l,
            None if Instant::now() < by => std::thread::sleep(Duration::from_millis(20)),
            None => panic!("no landed_after_stop line reached {}", path.display()),
        }
    };
    assert_eq!(
        (&line["request_id"], &line["cmd"], &line["rev"]),
        (&json!(open.request_id), &json!("session.open"), &first["rev"]),
        "the request whose attach landed, and its receipt's rev: {line}"
    );
}

/// A landing superseded after STOP lands nothing, and nothing is audited
/// (§5.5): the user picks B in P1 before C's answer, and the late answer
/// fills nothing of the agent's.
#[gpui_kit::test]
fn a_landing_superseded_after_stop_is_not_audited(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "4a-superseded-after-stop");
    let tap = view.update(cx, |v, _| v.control_audit_tap());
    cx.executor().advance_clock(crate::tabs::AttachGate::GAP);
    let p = pane_name(cx, &view, P1);
    let open = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    ask(&mut relay, cx, w, &view, 1, &open).expect("committed");
    let _c = attach_of(&attaches, "C's attach", C);
    let seq = wanted(cx, &view, P1).expect("P1 waits on C");
    view.update(cx, |v, cx| v.control_stop(cx));
    users_switch_to_b(cx, &view, false);
    cx.run_until_parked();
    frame(cx, w);
    later(cx, &view, seq, Some(C));
    frame(cx, w);
    assert_eq!(view.read_with(cx, |v, _| v.lane.landing_of(seq)), Some(Landing::Superseded));
    assert_eq!(landings(&tap), Vec::<Value>::new(), "superseded: nothing landed, nothing audited");
}

// ── The matrix: the first frame ──────────────────────────────────────────

/// 4a at the first frame (§4.4, §4.5): P1 shows the user's C; the agent's
/// `tab.show B --pane P1` commits, and `i` comes in the same update of
/// the window, so nothing is drawn between them. For a disconnect or a
/// reload, the relay's connection ends with the call on its way: the lane
/// queues the call, then its end, and the window takes both in that
/// update (the commit's reply goes with the connection).
///
/// The first frame draws the commit: B's tab in P1, no geometry going on,
/// its marks from that frame for their second, then gone. B's attach was
/// sent in the commit's turn, before `i` (R3-2: no attach is deferred, so
/// none sends after STOP), and none follows. STOP and Off answer the
/// commit's receipt before the lane goes. The resend on the next
/// connection is that receipt, replayed, its rev and ids: nothing runs
/// again.
fn the_first_frame_after(cx: &mut TestAppContext, i: Inject) {
    let name = format!("4a-first-frame-{}", i.name());
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, &name);
    let (_seq, mut c) = users_attach_of_c(cx, w, &view, &attaches);
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    marks_ended(cx, w, &view, "the harness's");
    let call = show_b(cx, &view, g, 1);
    let r0 = rev(cx, &view);
    relay.send(json!({ "id": 1, "method": "desk.call", "params": call }));
    let cut = (!i.ends_grant()).then(|| {
        let l = relay.cut();
        // The lane reads the call, then the connection's end.
        std::thread::sleep(Duration::from_millis(300));
        l
    });
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        let took = cx
            .update_window(w, |_, window, cx| {
                view.update(cx, |v, cx| {
                    if !v.control_turn(window, cx) {
                        return false;
                    }
                    match i {
                        Stop => v.control_stop(cx),
                        Off => v.control_off(cx),
                        Disconnect | Reload => assert!(v.control_turn(window, cx), "the connection's end, queued behind the call"),
                    }
                    true
                })
            })
            .unwrap();
        if took {
            break;
        }
        assert!(Instant::now() < by, "the call never reached the window");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The update's own frame, the first: the commit drawn.
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "B's tab in P1");
    assert!(view.read_with(cx, |v, _| v.panes.flight.is_none()), "no geometry goes on");
    assert!(shown(cx, &view).contains(&Region::Pane(P1)), "P1 marked from the first frame: {:?}", shown(cx, &view));
    let r1 = rev(cx, &view);
    assert!(r1 > r0, "committed");
    let mut b = attach_of(&attaches, "B's attach, sent in the commit's turn", B);
    no_attach_wait(cx, &view, "the agent's show");
    let (p, t) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    let receipt = json!({ "pane": p, "tab": t });
    if i.ends_grant() {
        let a = answer_of(&mut relay, 1);
        assert_eq!((&a["result"]["result"], a["result"].get("replayed")), (&receipt, None), "its receipt before the lane went: {a}");
        assert_eq!(grant(cx, &view), None, "the grant ended");
    } else {
        relay.accept(cx, w, &view, cut.expect("cut"), i.boot());
        unanswered(&mut relay, 1);
        assert!(grant(cx, &view).is_some(), "no grant ended");
    }
    marks_ended(cx, w, &view, "the commit's");
    no_attach_follows(cx, w, &view, &attaches);
    no_input(&mut b, "B's attachment");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())), "the user's pane and tab");
    let (mut relay, g) = if i.ends_grant() { lane_up(cx, w, &view, &format!("{name}-again")) } else { (relay, g) };
    let r = ask(&mut relay, cx, w, &view, 3, &under(&call, g)).expect("its receipt");
    assert_eq!(
        (&r["result"], &r["rev"], &r["replayed"], &r["life"]["relay_boot"]),
        (&receipt, &json!(r1), &json!(true), &json!(i.boot())),
        "the commit's receipt, replayed: {r}"
    );
    assert_eq!((rev(cx, &view), tabs_of_b(cx, &view)), (r1, 1), "nothing ran again");
    none_at_daemon(&attaches, "nothing ran again");
}

#[gpui_kit::test]
fn the_first_frame_after_stop_draws_the_commit_once(cx: &mut TestAppContext) {
    the_first_frame_after(cx, Stop);
}

#[gpui_kit::test]
fn the_first_frame_after_off_draws_the_commit_once(cx: &mut TestAppContext) {
    the_first_frame_after(cx, Off);
}

#[gpui_kit::test]
fn the_first_frame_after_a_disconnect_draws_the_commit_once(cx: &mut TestAppContext) {
    the_first_frame_after(cx, Disconnect);
}

#[gpui_kit::test]
fn the_first_frame_after_a_reload_draws_the_commit_once(cx: &mut TestAppContext) {
    the_first_frame_after(cx, Reload);
}

// ── R3-2's traces ────────────────────────────────────────────────────────

/// E's tab in P1, behind B's (`right`: after it, else before it), its
/// journal on it; B still shown, nothing attached for it.
fn an_ended_tab_in_p1(cx: &mut TestAppContext, view: &Entity<AppView>, right: bool) {
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            v.model.tabs.open(E, "e", crate::tabs::Place::New);
            let ix = v.model.tabs.find(E).expect("E's tab");
            let mut t = v.model.tabs.take(ix).expect("E's tab");
            t.journal = Some(E.into());
            v.model.tabs.adopt(t);
            if !right {
                let ix = v.model.tabs.find(E).expect("E's tab");
                assert!(v.model.tabs.move_tab(ix, 0));
            }
            let b = v.model.tabs.find(B).expect("B's tab");
            v.model.tabs.focus(b);
        });
        cx.notify();
    });
    cx.run_until_parked();
    let fallback = view.update(cx, |v, _| v.in_pane(P1, |v| v.model.tab_fallback(E)));
    assert!(fallback.flatten().is_some(), "the user's path would resume E's journal");
    assert_eq!(showing(cx, view, P1).0.as_deref(), Some(B));
}

/// R3-2: an unfocused, unfrozen pane's background tab whose chat ended.
/// `tab.show` of it over the lane is `unsupported: not_live` (G6), at
/// once and with `--wait`: nothing changes, nothing attaches, nothing is
/// resumed or created at the daemon, no input, no `attach_wait`.
#[gpui_kit::test]
fn r3_2_the_agents_show_of_an_ended_tab_starts_nothing(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, mut b, _events), attaches, mut relay, g) = up(cx, "4a-show-ended");
    an_ended_tab_in_p1(cx, &view, true);
    let (r0, before) = (rev(cx, &view), strip(cx, &view, P1));
    let (p, e) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(E)));
    for (n, wait) in [(1, 0), (2, 5_000)] {
        let call = waiting(desk_call("tab.show", json!({ "_": [e] }), json!({ "pane": p }), g, n), wait);
        let err = ask(&mut relay, cx, w, &view, u64::from(n), &call).expect_err("refused");
        assert_eq!(said(&err), ("unsupported", Some("not_live")), "--wait {wait}: {err}");
        frame(cx, w);
        no_attach_wait(cx, &view, "the refused show");
    }
    assert_eq!((rev(cx, &view), strip(cx, &view, P1)), (r0, before), "nothing changed");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "B still shown");
    none_at_daemon(&attaches, "no attach of E, no resume of its journal");
    no_input(&mut b, "B's attachment");
    no_attach_follows(cx, w, &view, &attaches);
    assert_eq!(attached_chats(cx, &view), vec![A.to_string(), B.to_string()], "A and B held, as they were");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// R3-2: closing the shown tab reveals its right neighbour, else its left
/// (`Tabs::close`). B shown in P1, E's ended tab beside it, on either
/// side: the agent's `tab.close` of B's tab is `unsupported:
/// reveals_not_live`. Nothing closes, B stays attached (no detach),
/// nothing attaches or resumes, no input, no `attach_wait`.
fn closing_the_shown_tab_whose_neighbour_ended(cx: &mut TestAppContext, right: bool) {
    let name = if right { "4a-close-reveals-ended-right" } else { "4a-close-reveals-ended-left" };
    let ((w, view, _client, _a, mut b, _events), attaches, mut relay, g) = up(cx, name);
    an_ended_tab_in_p1(cx, &view, right);
    let (r0, before) = (rev(cx, &view), strip(cx, &view, P1));
    // A tab's name is its pane's too: `tab.close` takes no `--pane`.
    let t = tab_name(cx, &view, P1, of(B));
    let call = desk_call("tab.close", json!({ "_": [t] }), Value::Null, g, 1);
    let err = ask(&mut relay, cx, w, &view, 1, &call).expect_err("refused");
    assert_eq!(said(&err), ("unsupported", Some("reveals_not_live")), "E {}: {err}", if right { "right" } else { "left" });
    frame(cx, w);
    no_attach_wait(cx, &view, "the refused close");
    assert_eq!((rev(cx, &view), strip(cx, &view, P1)), (r0, before), "nothing closed");
    none_at_daemon(&attaches, "no attach of E, no resume of its journal");
    no_input(&mut b, "B's attachment: not released");
    no_attach_follows(cx, w, &view, &attaches);
    assert_eq!(attached_chats(cx, &view), vec![A.to_string(), B.to_string()]);
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

#[gpui_kit::test]
fn r3_2_closing_the_shown_tab_whose_right_neighbour_ended_starts_nothing(cx: &mut TestAppContext) {
    closing_the_shown_tab_whose_neighbour_ended(cx, true);
}

#[gpui_kit::test]
fn r3_2_closing_the_shown_tab_whose_left_neighbour_ended_starts_nothing(cx: &mut TestAppContext) {
    closing_the_shown_tab_whose_neighbour_ended(cx, false);
}

/// R3-2's rapid background switches: P1 (unfocused) has B shown, C and D
/// behind it; the agent shows C, D, B, then C, back to back, the test's
/// clock held (the user's gate would hold such a burst back). Each
/// commits with its own attach at the daemon in its turn, never an
/// `attach_wait`; each releases the one before. The four answers come in
/// order: only the last lands; the others are superseded and fill
/// nothing. A and C held, nothing more; one record of the agent's, the
/// last; no create, no input; no attach after.
#[gpui_kit::test]
fn r3_2_rapid_background_switches_send_each_attach_in_its_turn_and_land_the_last(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "4a-rapid");
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            for (s, label) in [(C, "c"), (D, "d")] {
                v.model.tabs.open(s, label, crate::tabs::Place::New);
            }
            let b = v.model.tabs.find(B).expect("B's tab");
            v.model.tabs.focus(b);
        });
        cx.notify();
    });
    cx.run_until_parked();
    none_at_daemon(&attaches, "the strip alone");
    let p = pane_name(cx, &view, P1);
    let mut sent = Vec::new();
    for (n, s) in [(1u8, C), (2, D), (3, B), (4, C)] {
        let t = tab_name(cx, &view, P1, of(s));
        let r = ask(&mut relay, cx, w, &view, u64::from(n), &desk_call("tab.show", json!({ "_": [t] }), json!({ "pane": p }), g, n))
            .expect("committed");
        assert_eq!(r["result"], json!({ "pane": p, "tab": t }), "{r}");
        let conn = attach_of(&attaches, &format!("show {n}'s attach of {s}, in its turn"), s);
        let seq = wanted(cx, &view, P1).expect("P1 waits on it");
        no_attach_wait(cx, &view, &format!("show {n}"));
        sent.push((s, seq, conn));
    }
    let seqs: Vec<u64> = sent.iter().map(|x| x.1).collect();
    let mut distinct = seqs.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 4, "a seq each: {seqs:?}");
    for (s, _, conn) in &mut sent {
        conn.send(attached(s, None));
    }
    let last = seqs[3];
    test_waits::feed(cx, w, &view, &events, "the last show's C landed", |v| {
        v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].active.as_ref().is_some_and(|a| a.attach_seq == last && a.session_id == C))
    });
    frame(cx, w);
    view.read_with(cx, |v, _| {
        for &s in &seqs[..3] {
            assert_eq!(v.lane.landing_of(s), Some(Landing::Superseded), "{s}: released before it landed");
        }
        assert_eq!(v.lane.landing_of(last), Some(Landing::Landed));
        assert!(v.lane.sent.is_empty(), "no record left");
        assert!(v.lane.seqs.contains(&last), "the last: the agent's, held");
    });
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C));
    assert_eq!(attached_chats(cx, &view), vec![A.to_string(), C.to_string()], "A and C held: the others released");
    for (s, _, conn) in &mut sent {
        no_input(conn, &format!("{s}'s attachment"));
    }
    no_attach_follows(cx, w, &view, &attaches);
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

#[derive(Clone, Copy, Debug)]
enum Act {
    /// The user's P1 shows B's tab (a click on it, P0 kept focused).
    Picks,
    /// The user closes C's tab.
    Closes,
    /// The user moves C's tab within P1's strip, first.
    Moves,
    /// The user moves C's tab into P0 (a drop on it).
    MovesOut,
    /// The user selects P1.
    Focuses,
}

impl Act {
    fn name(self) -> &'static str {
        match self {
            Act::Picks => "picks",
            Act::Closes => "closes",
            Act::Moves => "moves",
            Act::MovesOut => "moves-out",
            Act::Focuses => "focuses",
        }
    }

    /// The landing's record still holds after it: P1, C's tab current in
    /// it, P1's store wanting the seq.
    fn holds(self) -> bool {
        matches!(self, Act::Moves | Act::Focuses)
    }
}

/// R3-2's landings after the user acts (§5.5: a landing is bound to its
/// pane, its tab's incarnation and its seq; obsolete, it is ignored and
/// its receipt says `superseded`, whatever the answer). The agent's
/// `session.open C --pane P1` commits (`pending`); the user acts before
/// the daemon answers; then the answer, success or failure.
///
/// - The record holds (C's tab moved within P1; P1 selected): C fills its
///   own tab, or the failure keeps it and resumes nothing. Selected, the
///   seq is the user's: C is not agent-shown.
/// - It doesn't (another tab picked, C's tab closed or moved to P0): the
///   answer fills nothing of the agent's, and the receipt is `failed:
///   superseded`. A late answer comes as the client hands it over.
/// - Every attach at the daemon is an attach of a chat's own: no create
///   or resume; no input on C's attachment; no record left.
fn the_landing_after_the_user(cx: &mut TestAppContext, act: Act, lands: bool) {
    let name = format!("4a-user-{}-{}", act.name(), if lands { "lands" } else { "fails" });
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, &name);
    cx.executor().advance_clock(crate::tabs::AttachGate::GAP);
    let p = pane_name(cx, &view, P1);
    let open = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &open).expect("committed");
    let t = tab_name(cx, &view, P1, of(C));
    assert_eq!(first["result"], json!({ "pane": p, "tab": t, "attach": "pending" }), "{first}");
    let mut c = attach_of(&attaches, "C's attach, in the commit's turn", C);
    let seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let c_tab = current_tab(cx, &view, P1);
    no_attach_wait(cx, &view, "the agent's open");
    match act {
        Act::Picks => users_switch_to_b(cx, &view, false),
        Act::Closes => view.update(cx, |v, cx| {
            v.in_pane(P1, |v| {
                let ix = v.model.tabs.find(C).expect("C's tab");
                v.model.tabs.close(ix);
                v.reconcile(None);
            });
            cx.notify();
        }),
        Act::Moves => view.update(cx, |v, cx| {
            v.in_pane(P1, |v| {
                let ix = v.model.tabs.find(C).expect("C's tab");
                assert!(v.model.tabs.move_tab(ix, 0), "moved");
            });
            cx.notify();
        }),
        Act::MovesOut => view.update(cx, |v, cx| {
            let t = v.tabs_of(v.panes.get(P1).expect("P1")).current().cloned().expect("C's tab");
            v.in_pane(P0, |v| v.bring_tab(P1, &t, None, false, &*cx));
            cx.notify();
        }),
        Act::Focuses => user(cx, w, &view, |v, _, cx| v.focus_pane(P1, crate::pane::KeysTo::Follow, cx)),
    }
    cx.run_until_parked();
    frame(cx, w);
    if act.holds() {
        assert_eq!(current_tab(cx, &view, P1), c_tab, "C's tab, still P1's current");
        answer_c(cx, w, &view, &events, &mut c, seq, lands);
    } else {
        assert_ne!(current_tab(cx, &view, P1), c_tab, "C's tab no longer P1's current");
        later(cx, &view, seq, lands.then_some(C));
        frame(cx, w);
    }
    let want = match (act.holds(), lands) {
        (true, true) => Landing::Landed,
        (true, false) => Landing::Failed("unknown session".into()),
        (false, _) => Landing::Superseded,
    };
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(seq), Some(want.clone()), "{act:?}");
        assert!(v.lane.sent.is_empty(), "no record left");
        assert!(v.model.named.resuming.is_none(), "nothing resumes");
        let l = &v.model.lives[v.panes.get(P1).expect("P1").live];
        match (act.holds(), lands) {
            (true, true) => assert!(l.is_active(C), "C fills its own tab"),
            (true, false) => assert!(l.active.is_none(), "nothing fills the tab"),
            (false, _) => assert!(!l.is_active(C), "P1 holds no C of the agent's"),
        }
        if matches!(act, Act::Focuses) {
            assert!(!v.model.read.is_agent_shown(C), "selected: the user's, not agent-shown");
            assert!(!v.lane.seqs.contains(&seq), "selected: no longer agent-origin");
        }
        if !act.holds() {
            assert!(!v.model.read.is_agent_shown(C), "superseded: not agent-shown");
        }
    });
    if matches!(act, Act::Moves) && lands {
        assert_eq!(strip(cx, &view, P1)[0].1.as_deref(), Some(C), "C's tab first, where the user put it");
    }
    if matches!(act, Act::MovesOut) {
        assert_eq!(the_users(cx, &view), (P0, Some(C.into())), "C's tab in P0, the user's");
    }
    // The user's own attaches, if their act made any (each gate's gap
    // let pass): a chat's own each, never the agent's.
    let mut users = Vec::new();
    let by = Instant::now() + Duration::from_secs(2);
    while Instant::now() < by {
        cx.executor().advance_clock(crate::tabs::AttachGate::GAP);
        frame(cx, w);
        if let Ok(x) = attaches.recv_timeout(Duration::from_millis(200)) {
            assert_eq!(x.asked["attach"].as_str(), Some("existing"), "the user's path: an attach, never a create: {}", x.asked);
            view.read_with(cx, |v, _| assert!(v.lane.sent.is_empty(), "the user's, not the agent's"));
            users.push(x.asked["session_id"].as_str().unwrap_or_default().to_string());
        }
    }
    if matches!(act, Act::MovesOut) {
        // C's tab is the user's now, in their pane: no dead tab there, and
        // the pane brings C in itself.
        assert!(users.iter().any(|s| s == C), "P0 brings C in by the user's path: {users:?}");
        let error = view.read_with(cx, |v, _| v.model.lives[v.panes.get(P0).expect("P0").live].last_error.clone());
        assert_eq!(error, None, "no dead tab in the user's pane");
    }
    no_input(&mut c, "C's attachment");
    let r = ask(&mut relay, cx, w, &view, 2, &open).expect("its receipt");
    let attach = match want {
        Landing::Landed => "landed",
        Landing::Failed(_) => "failed: detached",
        Landing::Superseded => "failed: superseded",
    };
    assert_eq!((&r["result"]["attach"], &r["replayed"]), (&json!(attach), &json!(true)), "{r}");
}

#[gpui_kit::test]
fn r3_2_a_landing_after_the_user_picks_another_tab_is_superseded(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Picks, true);
}

#[gpui_kit::test]
fn r3_2_a_failure_after_the_user_picks_another_tab_is_superseded(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Picks, false);
}

#[gpui_kit::test]
fn r3_2_a_landing_after_the_user_closes_the_tab_is_superseded(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Closes, true);
}

#[gpui_kit::test]
fn r3_2_a_failure_after_the_user_closes_the_tab_is_superseded(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Closes, false);
}

#[gpui_kit::test]
fn r3_2_a_landing_after_the_user_moves_the_tab_lands_in_it(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Moves, true);
}

#[gpui_kit::test]
fn r3_2_a_failure_after_the_user_moves_the_tab_keeps_it(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Moves, false);
}

#[gpui_kit::test]
fn r3_2_a_landing_after_the_user_moves_the_tab_to_another_pane_is_superseded(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::MovesOut, true);
}

#[gpui_kit::test]
fn r3_2_a_failure_after_the_user_moves_the_tab_to_another_pane_is_superseded(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::MovesOut, false);
}

#[gpui_kit::test]
fn r3_2_a_landing_after_the_user_focuses_the_pane_is_theirs(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Focuses, true);
}

#[gpui_kit::test]
fn r3_2_a_failure_after_the_user_focuses_the_pane_keeps_the_tab(cx: &mut TestAppContext) {
    the_landing_after_the_user(cx, Act::Focuses, false);
}

/// R3-2's unread through every path (§4.4 step 3; the read book: an agent
/// can make a chat look unread, never read). C and D get news off screen:
/// UNREAD. Then, over the lane, each agent path that brings a chat on
/// screen or takes one off, each with its landing and frame: `session.open
/// C` into P1 (B off screen), `session.open D` (C off), `tab.show` of B's
/// tab (D off), and `tab.close` of B's tab, which reveals D's. After each,
/// UNREAD is as it was: nothing read. News of the chat the agent took off
/// screen, and of the one it brought on, is UNREAD (an agent-shown chat
/// is judged as off screen). No `attach_wait` on any path.
#[gpui_kit::test]
fn r3_2_unread_holds_through_every_agent_path(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "4a-unread");
    // `up`'s poll: A 4, B 1, C 2, D 3 (the harness's own chats as they
    // were: `base`). C and D get news off screen.
    let base = unread(cx, &view);
    let with = |more: &[&str]| {
        let mut u = base.clone();
        u.extend(more.iter().map(|s| s.to_string()));
        u.sort();
        u.dedup();
        u
    };
    let mut counts = [(A, 4usize), (B, 1), (C, 5), (D, 6)];
    let polled = |cx: &mut TestAppContext, counts: &[(&str, usize); 4]| {
        let list: Vec<(&str, usize, u32)> = counts.iter().map(|&(s, m)| (s, m, 0)).collect();
        poll(cx, &view, &list);
    };
    polled(cx, &counts);
    assert_eq!(unread(cx, &view), with(&[C, D]), "C and D: news off screen");
    let p = pane_name(cx, &view, P1);
    let mut n = 0u8;
    let mut step = |cx: &mut TestAppContext, relay: &mut Relay, what: &str, cmd: &str, arg: String, lands: &str| {
        n += 1;
        let before = unread(cx, &view);
        let target = if cmd == "tab.close" { Value::Null } else { json!({ "pane": p }) };
        let r = ask(relay, cx, w, &view, u64::from(n), &desk_call(cmd, json!({ "_": [arg] }), target, g, n));
        r.unwrap_or_else(|e| panic!("{what}: refused {e}"));
        assert_eq!(unread(cx, &view), before, "{what}: its commit read nothing");
        no_attach_wait(cx, &view, what);
        let mut conn = attach_of(&attaches, &format!("{what}: its attach"), lands);
        let seq = wanted(cx, &view, P1).expect("P1 waits on it");
        conn.send(attached(lands, None));
        test_waits::feed(cx, w, &view, &events, what, |v| v.lane.landing_of(seq).is_some());
        frame(cx, w);
        assert_eq!(view.read_with(cx, |v, _| v.lane.landing_of(seq)), Some(Landing::Landed), "{what}");
        assert_eq!(unread(cx, &view), before, "{what}: its landing read nothing");
        assert!(view.read_with(cx, |v, _| v.model.read.is_agent_shown(lands)), "{what}: agent-shown");
        conn
    };
    let _c = step(cx, &mut relay, "session.open C", "session.open", C.into(), C);
    // B, taken off screen by the agent, gets news: UNREAD.
    counts[1].1 = 2;
    polled(cx, &counts);
    assert_eq!(unread(cx, &view), with(&[B, C, D]), "B's news off screen");
    let _d = step(cx, &mut relay, "session.open D", "session.open", D.into(), D);
    // D, on screen by the agent's account only, gets news: UNREAD still.
    counts[3].1 = 7;
    polled(cx, &counts);
    assert!(unread(cx, &view).contains(&D.to_string()), "an agent-shown chat's news is judged off screen");
    let b_tab = tab_name(cx, &view, P1, of(B));
    let _b = step(cx, &mut relay, "tab.show B", "tab.show", b_tab.clone(), B);
    view.update(cx, |v, cx| {
        // D's tab right of B's (the user's drag), so closing B reveals it.
        v.in_pane(P1, |v| {
            let (bi, di) = (v.model.tabs.find(B).expect("B's tab"), v.model.tabs.find(D).expect("D's tab"));
            if di != bi + 1 {
                assert!(v.model.tabs.move_tab(di, if di < bi { bi } else { bi + 1 }));
            }
        });
        cx.notify();
    });
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "B still shown");
    let _d2 = step(cx, &mut relay, "tab.close B, D revealed", "tab.close", b_tab, D);
    counts[2].1 = 6;
    polled(cx, &counts);
    assert_eq!(unread(cx, &view), with(&[B, C, D]), "every chat's news unread, none read by the agent");
    no_attach_follows(cx, w, &view, &attaches);
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}
