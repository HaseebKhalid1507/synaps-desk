//! app-control D2a-4: the navigation path's verbs from the lane, end to
//! end, one case each: a relay on a real socket (`lane_up`) and the daemon
//! on another (`split_motion_tests`' harness, as `control_nav_tests`). A in
//! the focused P0, B in P1; C and D live in the list. Each verb's call
//! commits once, answers its receipt with the view's `rev` and the ids it
//! used, and its replay answers the same receipt (`session.open`'s attach
//! as it is now) and runs nothing. Then Shady #237's receipt lifecycle: a
//! command that releases an earlier attach tells that receipt in its own
//! turn (B1); a receipt on a store's own seq says `landed` only when the
//! store takes the chat asked for, and a failure stays (B2). And §3.5's
//! wait: `session.open --wait` holds its reply until the attach lands, or
//! until the wait runs out (`pending`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use cards_spec::control::GrantId;
use cards_spec::control::frame::DeskCall;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use serde_json::{Value, json};
use synaps_client::Event;
use synaps_client::protocol::SessionMeta;

use super::ui_tests::{Harness, P0, P1, a_and_b_with, agent, poll, user};
use super::*;
use crate::split_motion_tests::{A, B, Conn, attached, frame};
use crate::test_kit::control_route_ui_tests::{Relay, desk_call, lane_up};
use crate::test_waits;

pub(super) const C: &str = "20261121-020000-cccc";
pub(super) const D: &str = "20261121-020000-dddd";

/// [`a_and_b_with`], C and D live too, verbs live, and the lane up: the
/// harness, the daemon's later attaches, the relay and Any's grant.
pub(super) fn up(cx: &mut TestAppContext, name: &str) -> (Harness, mpsc::Receiver<Conn>, Relay, GrantId) {
    let (h, attaches) = a_and_b_with(cx, name, attached(B, None), (1600., 900.));
    poll(cx, &h.1, &[(A, 4, 0), (B, 1, 0), (C, 2, 0), (D, 3, 0)]);
    h.1.update(cx, |v, _| v.verbs_live = true);
    let (relay, g) = lane_up(cx, h.0, &h.1, name);
    (h, attaches, relay, g)
}

/// Frame `n`, `call`: its answer, or the error the desk gave (`Err`).
pub(super) fn ask(
    relay: &mut Relay,
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    n: u64,
    call: &DeskCall,
) -> Result<Value, Value> {
    relay.send(json!({ "id": n, "method": "desk.call", "params": call }));
    let r = relay.reply(cx, w, view, n);
    match r.get("result") {
        Some(v) => Ok(v.clone()),
        None => Err(r["error"].clone()),
    }
}

/// An error's code and reason, as the wire says them.
pub(super) fn said(e: &Value) -> (&str, Option<&str>) {
    (e["code"].as_str().expect("a code"), e["why"].as_str())
}

/// The window's names settled now, as a turn settles them: pane `p`'s.
pub(super) fn pane_name(cx: &mut TestAppContext, view: &Entity<AppView>, p: PaneId) -> String {
    view.update(cx, |v, _| {
        v.control_names();
        v.panes.get(p).and_then(|p| v.ctl_names.pane(p)).expect("named").to_string()
    })
}

/// The wire's name of pane `p`'s tab `which` finds.
pub(super) fn tab_name(cx: &mut TestAppContext, view: &Entity<AppView>, p: PaneId, which: impl Fn(&crate::tabs::Tab) -> bool) -> String {
    view.update(cx, |v, _| {
        v.control_names();
        let pane = v.panes.get(p).expect("the pane");
        let n = v.ctl_names.pane(pane).expect("named");
        let t = v.tabs_of(pane).iter().find(|t| which(t)).expect("its tab").id;
        v.ctl_names.tab(n, t).expect("named").to_string()
    })
}

pub(super) fn of(session: &'static str) -> impl Fn(&crate::tabs::Tab) -> bool {
    move |t| t.session.as_deref() == Some(session)
}

/// Pane `p`'s visible tab: its session and kind.
pub(super) fn showing(cx: &mut TestAppContext, view: &Entity<AppView>, p: PaneId) -> (Option<String>, crate::tabs::Kind) {
    view.read_with(cx, |v, _| {
        let t = v.tabs_of(v.panes.get(p).expect("the pane")).visible().expect("a tab");
        (t.session.clone(), t.kind)
    })
}

pub(super) fn rev(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.rev())
}

/// The user's pane and tab: never moved.
pub(super) fn the_users(cx: &mut TestAppContext, view: &Entity<AppView>) -> (PaneId, Option<String>) {
    view.read_with(cx, |v, _| (v.panes.focused, v.model.tabs.current_session().map(String::from)))
}

/// `session.open C --pane P1`: a new tab, its attach sent in the turn and
/// `pending`; the same id again, pending still, then `landed` once it has,
/// and no second run. Another id for C: open already, its tab, nothing
/// changed. `--split down`: P1 split, D a new tab in the new pane.
#[gpui_kit::test]
fn session_open_over_the_lane_answers_its_attach_as_it_is_now(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "d2a4-session-open");
    let p = pane_name(cx, &view, P1);
    let open_c = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &open_c).expect("committed");
    let t = tab_name(cx, &view, P1, of(C));
    assert_eq!(
        (&first["result"], &first["target"]["pane"], first.get("replayed")),
        (&json!({ "pane": p, "tab": t, "attach": "pending" }), &json!(p), None),
        "{first}"
    );
    assert_eq!(first["rev"], json!(rev(cx, &view)), "with the view's rev");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach at the daemon, in the turn");
    let mut want = first.clone();
    want["replayed"] = json!(true);
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &open_c), Ok(want.clone()), "not landed yet: pending");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    want["result"]["attach"] = json!("landed");
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(want), "the receipt as it is now");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no second attach");
    let tabs_of_c = view.read_with(cx, |v, _| v.panes.iter().map(|p| v.tabs_of(p).iter().filter(|t| of(C)(t)).count()).sum::<usize>());
    assert_eq!(tabs_of_c, 1, "one tab of C: no second run");
    // Another id: open already, its tab; nothing changes.
    let r0 = rev(cx, &view);
    let again =
        ask(&mut relay, cx, w, &view, 4, &desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 4)).expect("answered");
    assert_eq!((&again["result"], &again["rev"]), (&json!({ "pane": p, "tab": t, "already_open": true }), &json!(r0)), "{again}");
    // `--split down`: P1 split, D a new tab in the new pane.
    let split = desk_call("session.open", json!({ "_": [D], "split": "down" }), json!({ "pane": p }), g, 5);
    let s = ask(&mut relay, cx, w, &view, 5, &split).expect("committed");
    let new = view.read_with(cx, |v, _| v.panes.iter().map(|p| p.id).find(|id| ![P0, P1].contains(id)).expect("the new pane"));
    let (q, d) = (pane_name(cx, &view, new), tab_name(cx, &view, new, of(D)));
    assert_eq!((&s["result"], &s["target"]["pane"]), (&json!({ "pane": q, "tab": d, "attach": "pending" }), &json!(p)), "{s}");
    assert_eq!((showing(cx, &view, new).0.as_deref(), view.read_with(cx, |v, _| v.panes.iter().count())), (Some(D), 3));
    let _d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach at the daemon, in the turn");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())), "the focus and P0's tab stay");
}

/// `tab.show --prev --pane P1`: the tab before the visible one, named in
/// the receipt; the same id again answers that tab, though another is
/// visible now, and runs nothing. By name, alone or with its own pane, its
/// pane's tab shows; with another pane it is `not_found`; a relative tab
/// with no pane is the focused pane's, the user's.
#[gpui_kit::test]
fn tab_show_over_the_lane_names_the_tab_it_found(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-tab-show");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C));
    let (p, b) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    let prev = desk_call("tab.show", json!({ "prev": true }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &prev).expect("committed");
    assert_eq!(
        (&first["result"], &first["target"]["pane"], &first["target"]["tab"]),
        (&json!({ "pane": p, "tab": b }), &json!(p), &json!(b)),
        "{first}"
    );
    assert_eq!(first["rev"], json!(rev(cx, &view)));
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B));
    // C again, by the agent's own path; the same id answers B, and runs
    // nothing.
    let c_tab = view.read_with(cx, |v, _| v.tabs_of(v.panes.get(P1).unwrap()).iter().find(|t| of(C)(t)).unwrap().id);
    agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: c_tab }).expect("admitted");
    let mut want = first.clone();
    want["replayed"] = json!(true);
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &prev), Ok(want), "the first resolution");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "nothing ran again");
    let by_name = ask(&mut relay, cx, w, &view, 3, &desk_call("tab.show", json!({ "_": [b] }), Value::Null, g, 3)).expect("committed");
    assert_eq!(by_name["result"], json!({ "pane": p, "tab": b }));
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B));
    // By name with its own pane: that pane's tab.
    let c = tab_name(cx, &view, P1, of(C));
    let own = ask(&mut relay, cx, w, &view, 6, &desk_call("tab.show", json!({ "_": [c] }), json!({ "pane": p }), g, 6)).expect("committed");
    assert_eq!(own["result"], json!({ "pane": p, "tab": c }), "{own}");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C));
    let a = tab_name(cx, &view, P0, of(A));
    let e = ask(&mut relay, cx, w, &view, 4, &desk_call("tab.show", json!({ "_": [a] }), json!({ "pane": p }), g, 4)).expect_err("refused");
    assert_eq!(said(&e), ("not_found", None), "{e}");
    let e = ask(&mut relay, cx, w, &view, 5, &desk_call("tab.show", json!({ "next": true }), Value::Null, g, 5)).expect_err("refused");
    assert_eq!(said(&e), ("not_allowed", Some("focused_pane")), "{e}");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// `tab.close <tab>` of P1's tab not shown: it goes, its pane named in
/// the receipt; the same id again answers the same and closes nothing
/// more; another id for it is `not_found`; the focused pane's tab is the
/// user's.
#[gpui_kit::test]
fn tab_close_over_the_lane_closes_once(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-tab-close");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    let (p, b) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    let close = desk_call("tab.close", json!({ "_": [b] }), Value::Null, g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &close).expect("committed");
    assert_eq!((&first["result"], &first["target"]["pane"], &first["target"]["tab"]), (&json!({}), &json!(p), &json!(b)), "{first}");
    assert_eq!(first["rev"], json!(rev(cx, &view)));
    let left = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| v.tabs_of(v.panes.get(P1).expect("P1")).iter().map(|t| t.session.clone()).collect::<Vec<_>>())
    };
    assert_eq!(left(cx), [Some(C.to_string())]);
    let mut want = first.clone();
    want["replayed"] = json!(true);
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &close), Ok(want));
    assert_eq!(left(cx), [Some(C.to_string())], "nothing more closed");
    let e = ask(&mut relay, cx, w, &view, 3, &desk_call("tab.close", json!({ "_": [b] }), Value::Null, g, 3)).expect_err("refused");
    assert_eq!(said(&e), ("not_found", None), "gone: {e}");
    let a = tab_name(cx, &view, P0, of(A));
    let e = ask(&mut relay, cx, w, &view, 4, &desk_call("tab.close", json!({ "_": [a] }), Value::Null, g, 4)).expect_err("refused");
    assert_eq!(said(&e), ("not_allowed", Some("focused_pane")), "{e}");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// `view.open usage --pane P1`: Usage up in P1, its pane and tab in the
/// receipt; the same id again, the same, and no second tab; another id,
/// even for the focused pane, is open already: that pane and tab, nothing
/// changed. Settings for the focused pane is the user's.
#[gpui_kit::test]
fn view_open_over_the_lane_opens_once_then_answers_open_already(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches, mut relay, g) = up(cx, "d2a4-view-open");
    let p = pane_name(cx, &view, P1);
    let usage = desk_call("view.open", json!({ "_": ["usage"] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &usage).expect("committed");
    let u = tab_name(cx, &view, P1, |t| t.kind == crate::tabs::Kind::Usage);
    assert_eq!((&first["result"], &first["target"]["pane"]), (&json!({ "pane": p, "tab": u }), &json!(p)), "{first}");
    assert_eq!(first["rev"], json!(rev(cx, &view)));
    assert_eq!(showing(cx, &view, P1).1, crate::tabs::Kind::Usage);
    let mut want = first.clone();
    want["replayed"] = json!(true);
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &usage), Ok(want));
    let views = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            v.panes.iter().map(|p| v.tabs_of(p).iter().filter(|t| t.kind == crate::tabs::Kind::Usage).count()).sum::<usize>()
        })
    };
    assert_eq!(views(cx), 1, "no second run");
    let r0 = rev(cx, &view);
    let open = ask(&mut relay, cx, w, &view, 3, &desk_call("view.open", json!({ "_": ["usage"] }), Value::Null, g, 3)).expect("answered");
    assert_eq!((&open["result"], &open["rev"]), (&json!({ "pane": p, "tab": u, "already_open": true }), &json!(r0)), "{open}");
    assert_eq!(views(cx), 1);
    let e =
        ask(&mut relay, cx, w, &view, 4, &desk_call("view.open", json!({ "_": ["settings"] }), Value::Null, g, 4)).expect_err("refused");
    assert_eq!(said(&e), ("not_allowed", Some("focused_pane")), "{e}");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// Pane `pane`'s store's wanted seq: the attach it waits on.
pub(super) fn wanted(cx: &mut TestAppContext, view: &Entity<AppView>, pane: PaneId) -> Option<u64> {
    view.read_with(cx, |v, _| v.panes.get(pane).and_then(|p| v.model.lives[p.live].wanted))
}

/// The daemon's later word on attach `seq`, handled as the client hands
/// it over: `chat` attached, or (`None`) the attachment ended.
pub(super) fn later(cx: &mut TestAppContext, view: &Entity<AppView>, seq: u64, chat: Option<&str>) {
    use synaps_client::protocol::{DaemonFrame, decode_frame};
    let ev = match chat {
        Some(chat) => {
            let Ok(DaemonFrame::Attached(a)) = decode_frame(&attached(chat, None).to_string()) else { panic!("an Attached") };
            Event::Attached { attach_seq: seq, attached: a, mode: synaps_client::AttachMode::Mirror, reconnect: false }
        }
        None => Event::Detached { attach_seq: seq, session_id: None, reason: "the session ended".into() },
    };
    view.update(cx, |v, cx| v.apply_batch(vec![ev], cx));
}

/// Of C's tabs, in every pane: one, or something ran twice.
pub(super) fn tabs_of_c(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.panes.iter().map(|p| v.tabs_of(p).iter().filter(|t| of(C)(t)).count()).sum::<usize>())
}

/// Shady #237 B1: a command that releases an earlier receipt's pending
/// attach tells that receipt in its own turn, while the turn holds the
/// control state. C's `session.open`, pending; `tab.show --prev` brings B
/// back to P1 and supersedes it. C's replay says `failed: superseded` at
/// once, and still after C's answer and its end come: the same ids and
/// rev, nothing run again.
#[gpui_kit::test]
fn a_command_that_supersedes_an_attach_tells_its_receipt_in_its_turn(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-superseded");
    let p = pane_name(cx, &view, P1);
    let open_c = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &open_c).expect("committed");
    assert_eq!(first["result"]["attach"], json!("pending"), "{first}");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    ask(&mut relay, cx, w, &view, 2, &desk_call("tab.show", json!({ "prev": true }), json!({ "pane": p }), g, 2)).expect("committed");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B));
    let mut want = first.clone();
    want["replayed"] = json!(true);
    want["result"]["attach"] = json!("failed: superseded");
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(want.clone()), "told in tab.show's turn");
    later(cx, &view, c_seq, Some(C));
    later(cx, &view, c_seq, None);
    assert_eq!(ask(&mut relay, cx, w, &view, 4, &open_c), Ok(want), "C's answer and its end change nothing");
    let _b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach, tab.show's");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "nothing run again");
    assert_eq!(tabs_of_c(cx, &view), 1);
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// Shady #237 B2: a receipt waiting on a store's own seq, not the
/// agent's: C's `session.open` in P1 over the lane, then its seq taken as
/// one the user's path sent (the agent's record dropped). Its receipt,
/// its seq and the daemon's end of it.
fn on_the_stores_seq(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    relay: &mut Relay,
    attaches: &mpsc::Receiver<Conn>,
    g: GrantId,
) -> (DeskCall, Value, u64, Conn) {
    let p = pane_name(cx, view, P1);
    let open_c = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(relay, cx, w, view, 1, &open_c).expect("committed");
    assert_eq!(first["result"]["attach"], json!("pending"), "{first}");
    let seq = wanted(cx, view, P1).expect("P1 waits on C");
    let c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    view.update(cx, |v, _| v.lane.take_sent(seq)).expect("the agent's record");
    (open_c, first, seq, c)
}

/// `first` as its replay answers it: replayed, its attach `attach`.
fn replayed(first: &Value, attach: &str) -> Value {
    let mut want = first.clone();
    want["replayed"] = json!(true);
    want["result"]["attach"] = json!(attach);
    want
}

/// The store's seq brings the chat asked for, and the store takes it: the
/// one case that is `landed`. Its end later changes nothing.
#[gpui_kit::test]
fn a_stores_seq_lands_only_with_the_chat_asked_for(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "d2a4-store-lands");
    let (open_c, first, seq, mut c) = on_the_stores_seq(cx, w, &view, &mut relay, &attaches, g);
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &open_c), Ok(replayed(&first, "pending")), "pending");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(replayed(&first, "landed")), "landed");
    later(cx, &view, seq, None);
    assert_eq!(ask(&mut relay, cx, w, &view, 4, &open_c), Ok(replayed(&first, "landed")), "landed");
}

/// The store's seq brings another chat: the store takes it, as the
/// user's attach always has, and the receipt says `failed: moved`, never
/// `landed`; C's own answer later changes nothing.
#[gpui_kit::test]
fn a_stores_seq_with_another_chat_is_moved(cx: &mut TestAppContext) {
    const X: &str = "20261121-020000-eeee";
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "d2a4-store-moved");
    let (open_c, first, seq, mut c) = on_the_stores_seq(cx, w, &view, &mut relay, &attaches, g);
    c.send(attached(X, None));
    test_waits::feed(cx, w, &view, &events, "X in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(X)));
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &open_c), Ok(replayed(&first, "failed: moved")), "failed: moved");
    later(cx, &view, seq, Some(C));
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(replayed(&first, "failed: moved")), "failed: moved");
}

/// The user brings B back to P1 before the store's seq is answered: the
/// store waits on it no more. Its answer, when it comes, is ignored, and
/// the receipt says `failed: superseded`, never `landed`; its end after
/// changes nothing.
#[gpui_kit::test]
fn a_stores_seq_replaced_before_its_answer_is_superseded(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-store-replaced");
    let (open_c, first, seq, _c) = on_the_stores_seq(cx, w, &view, &mut relay, &attaches, g);
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            let ix = v.model.tabs.find(B).expect("B's tab");
            v.model.tabs.focus(ix);
            v.reconcile(None);
        });
        cx.notify();
    });
    assert_ne!(wanted(cx, &view, P1), Some(seq), "the store waits on it no more");
    later(cx, &view, seq, Some(C));
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &open_c), Ok(replayed(&first, "failed: superseded")), "its answer came late");
    later(cx, &view, seq, None);
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(replayed(&first, "failed: superseded")), "its end changes nothing");
    view.read_with(cx, |v, _| assert!(!v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)), "C filled nothing"));
}

/// The store's seq ends before it is answered: `failed: detached`, and
/// C's answer after it changes nothing.
#[gpui_kit::test]
fn a_stores_seq_that_ends_first_is_detached(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-store-detached");
    let (open_c, first, seq, _c) = on_the_stores_seq(cx, w, &view, &mut relay, &attaches, g);
    later(cx, &view, seq, None);
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &open_c), Ok(replayed(&first, "failed: detached")), "failed: detached");
    later(cx, &view, seq, Some(C));
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(replayed(&first, "failed: detached")), "failed: detached");
}

/// Shady #237: `session.open --split` is planned whole (the split, the
/// show, the attach) and refused whole: split panes off, no room, a chat
/// that isn't live, the attachment cap. Each refusal leaves the panes,
/// their tabs, the rev and the daemon as they were. With no `--pane` the
/// focused pane is split, as the user's key would: D in the new pane, and
/// the focus, P0's tab and the chats' read state stay.
#[gpui_kit::test]
fn session_split_is_refused_whole_and_leaves_the_users_focus(cx: &mut TestAppContext) {
    use crate::split::{Refused, Side};
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-session-split");
    // A pane under P1, the agent's: then P1 has room on one side only.
    let under = agent(cx, w, &view, &Verb::PaneSplit { pane: P1, side: Some(Side::Down) }).expect("admitted").pane.expect("a pane");
    frame(cx, w);
    let refused = |cx: &mut TestAppContext, side| view.read_with(cx, |v, _| v.split_tree(P1, Some(side)).err());
    let (tight, roomy) = match (refused(cx, Side::Right), refused(cx, Side::Down)) {
        (Some(Refused::Room), None) => ("right", "down"),
        (None, Some(Refused::Room)) => ("down", "right"),
        other => panic!("P1 has room on one side only: {other:?}"),
    };
    let p = pane_name(cx, &view, P1);
    let laid = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let panes = v.panes.iter().map(|p| (p.id, v.tabs_of(p).iter().map(|t| t.session.clone()).collect::<Vec<_>>()));
            (panes.collect::<Vec<_>>(), v.rev())
        })
    };
    let before = laid(cx);
    let split = |chat: &str, side: &str, pane: Value, n: u8| desk_call("session.open", json!({ "_": [chat], "split": side }), pane, g, n);
    let at_p1 = || json!({ "pane": p });
    // Each refused whole: right after it, nothing has changed.
    let mut refused = |cx: &mut TestAppContext, n: u8, call: DeskCall, want: (&'static str, Option<&'static str>)| {
        let e = ask(&mut relay, cx, w, &view, u64::from(n), &call).expect_err("refused");
        assert_eq!(said(&e), want, "{e}");
        assert_eq!(laid(cx), before, "{want:?}: nothing changed");
    };
    view.update(cx, |v, _| v.app_settings.split = false);
    refused(cx, 1, split(D, roomy, at_p1(), 1), ("unsupported", Some("split_off")));
    view.update(cx, |v, _| v.app_settings.split = true);
    refused(cx, 2, split(D, tight, at_p1(), 2), ("busy", Some("no_room")));
    refused(cx, 3, split("20261121-020000-ffff", roomy, at_p1(), 3), ("unsupported", Some("not_live")));
    view.update(cx, |v, _| v.lane.seqs = (0..SEQS_MAX as u64).map(|s| s + 1000).collect());
    refused(cx, 4, split(D, roomy, at_p1(), 4), ("full", Some("attachments")));
    view.update(cx, |v, _| v.lane.seqs.clear());
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "nothing sent to the daemon");
    // The focused pane, split as the user's key would.
    let read = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let r = &v.model.read;
            [A, D].map(|s| (r.is_unread(s), r.seen_of(s), r.is_agent_shown(s)))
        })
    };
    let (read0, p0) = (read(cx), pane_name(cx, &view, P0));
    let s = ask(&mut relay, cx, w, &view, 5, &split(D, "down", Value::Null, 5)).expect("committed");
    let new = view.read_with(cx, |v, _| v.panes.iter().map(|p| p.id).find(|id| ![P0, P1, under].contains(id)).expect("the new pane"));
    let (q, d) = (pane_name(cx, &view, new), tab_name(cx, &view, new, of(D)));
    assert_eq!((&s["result"], &s["target"]["pane"]), (&json!({ "pane": q, "tab": d, "attach": "pending" }), &json!(p0)), "{s}");
    assert_eq!(showing(cx, &view, new).0.as_deref(), Some(D));
    let _d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())), "the focus and P0's tab stay");
    assert_eq!(read(cx), read0, "the read state stays");
}

/// `session.open <name>`: a chat's name, as `state --sessions` lists it,
/// opens that chat, and the receipt names its tab.
#[gpui_kit::test]
fn session_open_finds_a_chat_by_its_name(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "d2a4-open-by-name");
    let list: Vec<SessionMeta> = [(A, None), (B, None), (C, None), (D, Some("deploy-notes"))]
        .into_iter()
        .map(|(id, name)| serde_json::from_value(json!({ "id": id, "lifecycle": "live", "messages": 1, "name": name })).expect("a session"))
        .collect();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::Sessions(list)], cx));
    let p = pane_name(cx, &view, P1);
    let by_name = desk_call("session.open", json!({ "_": ["deploy-notes"] }), json!({ "pane": p }), g, 1);
    let r = ask(&mut relay, cx, w, &view, 1, &by_name).expect("committed");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(D), "D, by its name");
    let d = tab_name(cx, &view, P1, of(D));
    assert_eq!(r["result"], json!({ "pane": p, "tab": d, "attach": "pending" }), "{r}");
    let _d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
}

/// Chat `session`'s session tab (not a worker's).
fn session_tab(session: &'static str) -> impl Fn(&crate::tabs::Tab) -> bool {
    move |t| t.kind == crate::tabs::Kind::Session && t.session.as_deref() == Some(session)
}

/// The user's worker tab of C in P1, as opening a worker from the
/// transcript would: P1's store asks for C by the user's path, and no tab
/// of C is a session tab. C's attach at the daemon, and its seq.
fn workers_tab_of_c(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, attaches: &mpsc::Receiver<Conn>) -> (u64, Conn) {
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            assert!(v.model.tabs.open_worker(C, "sa_1", "scout", "c"), "a new tab");
            v.model.rail_gen += 1;
            v.reconcile(None);
        });
        cx.notify();
    });
    let c = test_waits::next_attach(cx, w, attaches, "C's attach, the user's");
    let seq = wanted(cx, view, P1).expect("P1 waits on C");
    view.read_with(cx, |v, _| assert!(v.lane.sent.is_empty(), "not the agent's"));
    (seq, c)
}

/// A chat P1's store asked for by the user's path, in a worker tab only:
/// `session.open C --pane P1` opens C's session tab there and sends no
/// attach. Its receipt waits on the store's: `pending` while C is on its
/// way, `landed` once the store takes it.
#[gpui_kit::test]
fn session_open_of_a_chat_on_its_way_to_the_store_waits_on_the_stores_attach(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "d2a4-store-wants-it");
    let (_seq, mut c) = workers_tab_of_c(cx, w, &view, &attaches);
    let p = pane_name(cx, &view, P1);
    let open_c = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let first = ask(&mut relay, cx, w, &view, 1, &open_c).expect("committed");
    let t = tab_name(cx, &view, P1, session_tab(C));
    assert_eq!(first["result"], json!({ "pane": p, "tab": t, "attach": "pending" }), "{first}");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach of the agent's");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    assert_eq!(ask(&mut relay, cx, w, &view, 2, &open_c), Ok(replayed(&first, "landed")), "the store took it");
}

/// The same, C landed in P1's store first: the receipt is `landed` at once.
#[gpui_kit::test]
fn session_open_of_a_chat_the_store_holds_is_landed_at_once(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "d2a4-store-holds-it");
    let (_seq, mut c) = workers_tab_of_c(cx, w, &view, &attaches);
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    let p = pane_name(cx, &view, P1);
    let first =
        ask(&mut relay, cx, w, &view, 1, &desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1)).expect("committed");
    let t = tab_name(cx, &view, P1, session_tab(C));
    assert_eq!(first["result"], json!({ "pane": p, "tab": t, "attach": "landed" }), "{first}");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "nothing sent");
}

/// `session.open --split` of a chat P1's store has (the user's worker tab
/// of C, its attach on its way): the new pane is on that store and
/// attaches nothing, so it is admitted with the seqs full, and plans the
/// split and the show alone.
#[gpui_kit::test]
fn session_split_of_a_chat_on_the_panes_store_attaches_nothing(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches) = a_and_b_with(cx, "d2a4-split-on-store", attached(B, None), (1600., 900.));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 2, 0), (D, 3, 0)]);
    let (_seq, _c) = workers_tab_of_c(cx, w, &view, &attaches);
    view.update(cx, |v, _| v.lane.seqs = (0..SEQS_MAX as u64).map(|s| s + 1000).collect());
    let verb = Verb::SessionSplit { session: C.into(), pane: P1, side: Some(crate::split::Side::Down) };
    let r = agent(cx, w, &view, &verb).expect("admitted: it attaches nothing");
    assert_eq!(r.effects, Effects::LAYOUT.and(Effects::ADD).and(Effects::PERSIST).and(Effects::SHOW), "{:?}", r.effects.names());
    let new = r.pane.expect("the new pane");
    view.read_with(cx, |v, _| {
        assert_eq!(v.panes.get(new).map(|p| p.live), v.panes.get(P1).map(|p| p.live), "on P1's store");
        assert_eq!(v.tabs_of(v.panes.get(new).expect("the new pane")).visible().and_then(|t| t.session.as_deref()), Some(C));
    });
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "nothing sent");
}

/// `session.open --split`'s plan and cut (§4.4) are `pane.split`'s and
/// the new pane's show. A window where the right panel yields to the
/// split: the plan adds the new pane and shows D in it, with D's attach;
/// the commit cuts the layout, the right panel and the new pane's strip.
#[gpui_kit::test]
fn session_split_plans_and_cuts_the_split_and_the_new_panes_show(cx: &mut TestAppContext) {
    use crate::cut::Cut;
    use crate::split::Side;
    let (w, view, _client, _a, attaches, _events) = crate::split_motion_tests::on_a_listing(cx, "d2a4-split-cut", (1400., 900.), false);
    poll(cx, &view, &[(A, 4, 0), (D, 3, 0)]);
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    crate::split_motion_tests::pointer_seen(cx, w, &view);
    let verb = Verb::SessionSplit { session: D.into(), pane: P0, side: Some(Side::Right) };
    let split = Verb::PaneSplit { pane: P0, side: Some(Side::Right) };
    let (plan, as_split) = user(cx, w, &view, |v, window, _| (v.plan(&verb, window.scale_factor()), v.plan(&split, window.scale_factor())));
    let (plan, as_split) = (plan.expect("planned"), as_split.expect("planned"));
    let new = *as_split.add.first().expect("the new pane");
    let effects = as_split.effects.and(Effects::SHOW).and(Effects::ATTACH);
    assert_eq!(plan, crate::control::policy::Plan { show: vec![new], effects, ..as_split }, "the split's, D shown in it, and D's attach");
    let (r, cut) = user(cx, w, &view, |v, window, cx| (v.agent(verb, window, cx), v.cuts.armed().clone()));
    let r = r.expect("admitted");
    assert_eq!((r.pane, r.effects), (Some(new), effects));
    assert_eq!(cut, Cut { layout: true, panels: [false, true], tabs: vec![new], ..Cut::default() }, "the split's cut, and the new strip");
    let _d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
}

/// Two of the agent's attaches on their way, each its own receipt's: C's
/// `session.open` in P1, then D's `--split` from P1. C's landing lands
/// C's receipt alone; D's stays `pending` until D's lands.
#[gpui_kit::test]
fn each_receipt_waits_on_its_own_attach(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "d2a4-own-attach");
    let p = pane_name(cx, &view, P1);
    let open_c = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 1);
    let c_first = ask(&mut relay, cx, w, &view, 1, &open_c).expect("committed");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    let split_d = desk_call("session.open", json!({ "_": [D], "split": "down" }), json!({ "pane": p }), g, 2);
    let d_first = ask(&mut relay, cx, w, &view, 2, &split_d).expect("committed");
    let mut d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
    assert_eq!((&c_first["result"]["attach"], &d_first["result"]["attach"]), (&json!("pending"), &json!("pending")));
    let new = view.read_with(cx, |v, _| v.panes.iter().map(|p| p.id).find(|id| ![P0, P1].contains(id)).expect("the new pane"));
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    assert_eq!(ask(&mut relay, cx, w, &view, 3, &open_c), Ok(replayed(&c_first, "landed")), "C's");
    assert_eq!(ask(&mut relay, cx, w, &view, 4, &split_d), Ok(replayed(&d_first, "pending")), "not D's");
    d.send(attached(D, None));
    test_waits::feed(cx, w, &view, &events, "D landed", |v| v.panes.get(new).is_some_and(|p| v.model.lives[p.live].is_active(D)));
    assert_eq!(ask(&mut relay, cx, w, &view, 5, &split_d), Ok(replayed(&d_first, "landed")), "D's own");
}

/// §3.5: `session.open --wait 5s` commits in its turn and sends the attach
/// there, but its reply waits for the attach: none before it lands, then
/// `landed`. With `--wait 1s` and no landing, the wait runs out on the
/// window's timer and the reply says `pending`; a retry then says what
/// the receipt says now.
#[gpui_kit::test]
fn session_open_waits_for_its_attach_within_its_wait(cx: &mut TestAppContext) {
    use std::time::Instant;

    use gpui_kit::AppContext as _;
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "waits-session-open");
    let p = pane_name(cx, &view, P1);
    let waiting = |chat: &str, n: u8, wait_ms: u64| {
        let mut c = desk_call("session.open", json!({ "_": [chat] }), json!({ "pane": p }), g, n);
        (c.wait_ms, c.deadline_ms) = (wait_ms, wait_ms + 10_000);
        c
    };
    let turn = |cx: &mut TestAppContext| cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
    relay.send(json!({ "id": 1, "method": "desk.call", "params": waiting(C, 1, 5_000) }));
    let by = Instant::now() + Duration::from_secs(5);
    while !turn(cx) {
        assert!(Instant::now() < by, "the call never reached the window");
        std::thread::sleep(Duration::from_millis(10));
    }
    frame(cx, w);
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach, sent in the commit's turn");
    while turn(cx) {}
    match relay.next(300) {
        Ok(v) => assert_eq!(v["method"], "desk.summary", "no reply before the attach lands: {v}"),
        Err(closed) => assert!(!closed),
    }
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "committed: C shown in P1");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    let r = relay.reply(cx, w, &view, 1);
    let t = tab_name(cx, &view, P1, of(C));
    assert_eq!((&r["result"]["result"], r["result"].get("replayed")), (&json!({ "pane": p, "tab": t, "attach": "landed" }), None), "{r}");
    // No landing within its wait: `pending` at its end, on the timer.
    relay.send(json!({ "id": 2, "method": "desk.call", "params": waiting(D, 2, 1_000) }));
    while !turn(cx) {
        assert!(Instant::now() < by + Duration::from_secs(5), "the call never reached the window");
        std::thread::sleep(Duration::from_millis(10));
    }
    let _d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
    while turn(cx) {}
    match relay.next(300) {
        Ok(v) => assert_eq!(v["method"], "desk.summary", "held: {v}"),
        Err(closed) => assert!(!closed),
    }
    // Its wait's end, on the desk's clock (the lane's thread stamps a call
    // with the real one; the test's runs behind it).
    let wake = view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.next_wake()).expect("the held reply's end");
    cx.executor().advance_clock(wake.saturating_duration_since(cx.executor().now()));
    cx.run_until_parked();
    let r = relay.reply(cx, w, &view, 2);
    assert_eq!(r["result"]["result"]["attach"], json!("pending"), "its wait ran out: {r}");
    let again = ask(&mut relay, cx, w, &view, 3, &waiting(D, 2, 1_000)).expect("its receipt");
    assert_eq!((&again["result"]["attach"], &again["replayed"]), (&json!("pending"), &json!(true)), "as it stands now");
}

/// G4's `attaching` (§4.4, §3.5): the user opens C in P1 as a new tab,
/// as a rail row's Ctrl-click would: P1's store asks for C by the user's
/// path. C's attach at the daemon, and its seq.
pub(super) fn users_attach_of_c(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    attaches: &mpsc::Receiver<Conn>,
) -> (u64, Conn) {
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            v.model.tabs.open(C, "c", crate::tabs::Place::New);
            v.model.rail_gen += 1;
            v.reconcile(None);
        });
        cx.notify();
    });
    let c = test_waits::next_attach(cx, w, attaches, "C's attach, the user's");
    let seq = wanted(cx, view, P1).expect("P1 waits on C");
    view.read_with(cx, |v, _| assert!(v.lane.sent.is_empty(), "not the agent's"));
    assert_eq!(showing(cx, view, P1).0.as_deref(), Some(C), "the user's C, on its way");
    (seq, c)
}

/// `call` with `--wait` `wait_ms` and its deadline 10 s past it, as the
/// CLI sends them.
pub(super) fn waiting(mut call: DeskCall, wait_ms: u64) -> DeskCall {
    (call.wait_ms, call.deadline_ms) = (wait_ms, wait_ms + 10_000);
    call
}

/// The window's turns, by hand, until it has nothing to do.
pub(super) fn turns(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    let mut n = 0;
    while cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap() {
        n += 1;
        assert!(n < 64, "the pump never ran dry");
        frame(cx, w);
    }
}

/// Frame `n`, `call`, sent: it reaches the window and is held there, not
/// answered (only summaries come), not run.
pub(super) fn held(relay: &mut Relay, cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, n: u64, call: &DeskCall) {
    use std::time::Instant;
    relay.send(json!({ "id": n, "method": "desk.call", "params": call }));
    let by = Instant::now() + Duration::from_secs(5);
    while !cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap() {
        assert!(Instant::now() < by, "the call never reached the window");
        std::thread::sleep(Duration::from_millis(10));
    }
    frame(cx, w);
    turns(cx, w, view);
    unanswered(relay, n);
}

/// Nothing for frame `n` within 300 ms: summaries only, the lane open.
pub(super) fn unanswered(relay: &mut Relay, n: u64) {
    loop {
        match relay.next(300) {
            Ok(v) => assert_eq!(v["method"], "desk.summary", "frame {n} held: {v}"),
            Err(closed) => {
                assert!(!closed, "the lane closed");
                return;
            }
        }
    }
}

/// Of B's tabs, in every pane.
pub(super) fn tabs_of_b(cx: &mut TestAppContext, view: &Entity<AppView>) -> usize {
    view.read_with(cx, |v, _| v.panes.iter().map(|p| v.tabs_of(p).iter().filter(|t| of(B)(t)).count()).sum::<usize>())
}

/// `tab.show B --pane P1`, the `n`th call: P1's store has C on its way,
/// not B, so the show would release the user's attach of C.
pub(super) fn show_b(cx: &mut TestAppContext, view: &Entity<AppView>, g: GrantId, n: u8) -> DeskCall {
    let (p, b) = (pane_name(cx, view, P1), tab_name(cx, view, P1, of(B)));
    desk_call("tab.show", json!({ "_": [b] }), json!({ "pane": p }), g, n)
}

/// §4.4 G4: the user's own attach of C on its way in P1, the agent's
/// `tab.show B --pane P1` (a SHOW there that would release it) is
/// `busy: attaching`: with `--wait 0` at once, nothing changed; with
/// `--wait 5s` held, not run, while nothing changes. C landing is the
/// event: the call runs once, within its wait, and answers its receipt.
#[gpui_kit::test]
fn a_show_into_the_users_attach_on_its_way_waits_for_it_to_land_then_runs_once(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "g4-attaching-lands");
    let (seq, mut c) = users_attach_of_c(cx, w, &view, &attaches);
    let r0 = rev(cx, &view);
    let call = show_b(cx, &view, g, 1);
    let e = ask(&mut relay, cx, w, &view, 1, &call).expect_err("refused");
    assert_eq!(said(&e), ("busy", Some("attaching")), "--wait 0: at once: {e}");
    let unchanged = |cx: &mut TestAppContext| (rev(cx, &view), wanted(cx, &view, P1), showing(cx, &view, P1).0);
    assert_eq!(unchanged(cx), (r0, Some(seq), Some(C.into())), "nothing changed");
    let call = waiting(show_b(cx, &view, g, 2), 5_000);
    held(&mut relay, cx, w, &view, 2, &call);
    frame(cx, w);
    turns(cx, w, &view);
    unanswered(&mut relay, 2);
    assert_eq!(unchanged(cx), (r0, Some(seq), Some(C.into())), "held: nothing ran");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach of B");
    // The pump (dropped here, its turns by hand) is woken by C's landing:
    // the attachment's event is an update of the window.
    let nudged = nudges(cx, &view);
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    cx.run_until_parked();
    assert!(nudged.load(Ordering::SeqCst) > 0, "C's landing nudged the pump");
    let r = relay.reply(cx, w, &view, 2);
    let (p, b) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    assert_eq!((&r["result"]["result"], r["result"].get("replayed")), (&json!({ "pane": p, "tab": b }), None), "{r}");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "committed: B in P1");
    let _b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach, the agent's");
    turns(cx, w, &view);
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "it ran once");
    assert_eq!((tabs_of_b(cx, &view), tabs_of_c(cx, &view)), (1, 1), "no tab opened or closed");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// §4.4 G4, §5.5: the user's attach of C fails (its attachment ends
/// before it lands): nothing is on its way, and the held call runs once.
/// C's tab stays, as a failed attach's always has.
#[gpui_kit::test]
fn a_show_held_on_the_users_attach_runs_once_when_it_fails(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "g4-attaching-fails");
    let (seq, _c) = users_attach_of_c(cx, w, &view, &attaches);
    let call = waiting(show_b(cx, &view, g, 1), 5_000);
    held(&mut relay, cx, w, &view, 1, &call);
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "held: not run");
    let nudged = nudges(cx, &view);
    later(cx, &view, seq, None);
    cx.run_until_parked();
    assert!(nudged.load(Ordering::SeqCst) > 0, "the failure nudged the pump");
    view.read_with(cx, |v, _| assert!(v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].active.is_none()), "C never landed"));
    let r = relay.reply(cx, w, &view, 1);
    assert!(r.get("result").is_some(), "committed: {r}");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "B in P1");
    let _b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach, the agent's");
    turns(cx, w, &view);
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "it ran once");
    assert_eq!((tabs_of_b(cx, &view), tabs_of_c(cx, &view)), (1, 1), "C's tab stays");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// STOP or Off cuts a call held on the user's attach (§4.5): answered
/// `cancelled: stopped` or `grant_ended` in that turn, and it never runs
/// once C lands.
fn attaching_then_cut(cx: &mut TestAppContext, stop: bool) {
    let name = if stop { "g4-attaching-stop" } else { "g4-attaching-off" };
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, name);
    let (_seq, mut c) = users_attach_of_c(cx, w, &view, &attaches);
    let call = waiting(show_b(cx, &view, g, 1), 5_000);
    held(&mut relay, cx, w, &view, 1, &call);
    view.update(cx, |v, cx| if stop { v.control_stop(cx) } else { v.control_off(cx) });
    let cut = loop {
        match relay.next(5_000) {
            Ok(v) if v["id"] == json!(1) => break v,
            Ok(v) => assert_eq!(v["method"], "desk.summary", "{v}"),
            Err(closed) => panic!("no answer before the lane went (closed: {closed})"),
        }
    };
    let why = if stop { "stopped" } else { "grant_ended" };
    assert_eq!(said(&cut["error"]), ("cancelled", Some(why)), "{cut}");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    turns(cx, w, &view);
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach of B");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "it never ran");
}

#[gpui_kit::test]
fn stop_cuts_a_call_held_on_the_users_attach(cx: &mut TestAppContext) {
    attaching_then_cut(cx, true);
}

#[gpui_kit::test]
fn off_cuts_a_call_held_on_the_users_attach(cx: &mut TestAppContext) {
    attaching_then_cut(cx, false);
}

/// G4's `attaching` from the user's first click: a burst of switches
/// holds the last one's attach back (its gate, shown OPENING), and that is
/// the user's attach on its way too. `--wait 0` is `busy: attaching`
/// while the gate holds it, again once it's sent, and runs once it lands.
#[gpui_kit::test]
fn the_gates_held_attach_is_the_users_on_its_way(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "g4-attaching-gate");
    cx.executor().advance_clock(crate::tabs::AttachGate::GAP);
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            for (s, label) in [(C, "c"), (D, "d")] {
                v.model.tabs.open(s, label, crate::tabs::Place::New);
                v.reconcile(None);
            }
        });
        cx.notify();
    });
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach: the burst's first goes at once");
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        assert!(p.attach_wait.is_some(), "D's, the burst's last, held back");
        assert_eq!(v.model.lives[p.live].wanted, None, "nothing of D's sent");
    });
    let p = pane_name(cx, &view, P1);
    let b = tab_name(cx, &view, P1, of(B));
    let show_b = |n: u8| desk_call("tab.show", json!({ "_": [b] }), json!({ "pane": p }), g, n);
    let e = ask(&mut relay, cx, w, &view, 1, &show_b(1)).expect_err("refused");
    assert_eq!(said(&e), ("busy", Some("attaching")), "held back by its gate: {e}");
    let mut d = test_waits::next_attach(cx, w, &attaches, "D's attach, the gate's");
    let seq = wanted(cx, &view, P1).expect("P1 waits on D");
    view.read_with(cx, |v, _| assert!(v.panes.get(P1).is_some_and(|p| p.attach_wait.is_none()), "sent"));
    let e = ask(&mut relay, cx, w, &view, 2, &show_b(2)).expect_err("refused");
    assert_eq!(said(&e), ("busy", Some("attaching")), "sent, not landed: {e}");
    d.send(attached(D, None));
    test_waits::feed(cx, w, &view, &events, "D landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(D)));
    assert_eq!(wanted(cx, &view, P1), Some(seq));
    let r = ask(&mut relay, cx, w, &view, 3, &show_b(3)).expect("committed once D landed");
    assert_eq!(r["result"]["tab"], json!(b), "{r}");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(B), "B in P1");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// The pump's nudges from here on (`Ctl::nudge`, while a call waits):
/// this counts them where the pump would wake, which these tests drop
/// and stand in for, by hand (`control_by_hand`).
fn nudges(cx: &mut TestAppContext, view: &Entity<AppView>) -> Arc<AtomicUsize> {
    let n = Arc::new(AtomicUsize::new(0));
    let k = n.clone();
    view.update(cx, |v, _| v.ctl.as_mut().expect("the lane").wake = Some(Arc::new(move || _ = k.fetch_add(1, Ordering::SeqCst))));
    n
}

/// One turn of the window, as the pump takes it when woken: whether it
/// had anything to do.
fn turn(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> bool {
    let did = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
    frame(cx, w);
    did
}

/// Frame `n`'s answer, already sent: no turn taken for it.
fn answered(relay: &mut Relay, n: u64) -> Value {
    loop {
        match relay.next(5_000) {
            Ok(v) if v["id"] == json!(n) => return v,
            Ok(v) => assert_eq!(v["method"], "desk.summary", "{v}"),
            Err(closed) => panic!("no answer to {n} (closed: {closed})"),
        }
    }
}

/// What the pump's last look held before Shady #244 B1: G2's, G4's and
/// G5's inputs, with the attaching panes only (not the chats their stores
/// have). A change that leaves this as it was woke no held call then.
type Coarse = (Vec<PaneId>, [bool; 2], Option<crate::control::policy::Why>, Vec<PaneId>, Option<(f32, f32)>);
fn coarse(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Coarse {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let world = v.world(window, cx);
            (world.frozen, world.attention, world.under_way, world.attaching, world.lease)
        })
    })
    .unwrap()
}

/// The user goes back to B's tab in P1, as a click on it would, or
/// (`key`) a tab key held down, which its gate holds B's attach back for.
pub(super) fn users_switch_to_b(cx: &mut TestAppContext, view: &Entity<AppView>, key: bool) {
    let now = cx.executor().now();
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            if key {
                v.panes.cur.gate.key_down(now);
            }
            let ix = v.model.tabs.find(B).expect("B's tab");
            let _ = v.model.tabs.focus(ix);
            v.reconcile(None);
        });
        cx.notify();
    });
    cx.run_until_parked();
}

/// Shady #244 B1: a call held on the user's C in P1 (`tab.show B`), and
/// the user's P1 asks for B instead, its attach sent at once (past the
/// gate's gap). Nothing the pump looked at before changes (P1 attaching,
/// nothing frozen or under way, no lease), yet the call can run now: the
/// show keeps the user's B on its way. The update nudges the pump; its
/// next look runs the call once, before either attach lands and long
/// before its wait is up, sends no attach of its own and leaves the
/// user's B on its way. An update that changes nothing it waits on runs
/// nothing (no spin), and the call's id again is its receipt.
#[gpui_kit::test]
fn a_held_show_runs_when_the_users_pane_asks_for_its_chat_instead(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "g4-attaching-instead");
    let (c_seq, _c) = users_attach_of_c(cx, w, &view, &attaches);
    let call = waiting(show_b(cx, &view, g, 1), 5_000);
    held(&mut relay, cx, w, &view, 1, &call);
    let nudged = nudges(cx, &view);
    // Unrelated updates: a nudge each, and the look finds nothing changed.
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 2, 0), (D, 3, 0)]);
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(nudged.load(Ordering::SeqCst) > 0, "an update nudges the pump");
    assert!(!turn(cx, w, &view), "nothing it waits on changed: no run");
    unanswered(&mut relay, 1);
    let before = coarse(cx, w, &view);
    assert_eq!(before.3, vec![P1], "P1 attaching: C");
    cx.executor().advance_clock(crate::tabs::AttachGate::GAP);
    let was = nudged.load(Ordering::SeqCst);
    users_switch_to_b(cx, &view, false);
    assert!(nudged.load(Ordering::SeqCst) > was, "the user's switch nudged the pump");
    let _b = test_waits::next_attach(cx, w, &attaches, "B's attach, the user's");
    let b_seq = wanted(cx, &view, P1).expect("P1 waits on B");
    assert_ne!(b_seq, c_seq);
    assert_eq!(coarse(cx, w, &view), before, "the coarse look: as it was");
    assert!(turn(cx, w, &view), "the next look runs it");
    let r = answered(&mut relay, 1);
    let (p, b) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    assert_eq!((&r["result"]["result"], r["result"].get("replayed")), (&json!({ "pane": p, "tab": b }), None), "{r}");
    assert!(!turn(cx, w, &view), "drained: once");
    view.read_with(cx, |v, _| {
        let l = &v.model.lives[v.panes.get(P1).expect("P1").live];
        assert_eq!((l.landing(), l.active.as_ref().map(|a| a.session_id.clone())), (Some(b_seq), None), "the user's B on its way");
        assert!(v.lane.sent.is_empty(), "no attach of the agent's");
    });
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no second attach of B");
    // The same id again: its receipt, nothing run.
    let r0 = rev(cx, &view);
    let again = ask(&mut relay, cx, w, &view, 2, &call).expect("its receipt");
    assert_eq!((&again["result"], &again["replayed"]), (&json!({ "pane": p, "tab": b }), &json!(true)), "{again}");
    assert_eq!(rev(cx, &view), r0, "nothing ran again");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach");
    assert_eq!((tabs_of_b(cx, &view), tabs_of_c(cx, &view)), (1, 1), "no tab opened or closed");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// Shady #244 B1, the gate's: the user's P1 goes back to B with a tab key
/// held, so B's attach is held back (shown OPENING, no seq sent: the
/// store asked for B by name only). The call held on C can run now and
/// does, at the next look, before anything of B's is sent; the gate's
/// attach goes once the key is up, once, the user's.
#[gpui_kit::test]
fn a_held_show_runs_when_the_users_pane_asks_for_its_chat_held_back_by_its_gate(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, mut relay, g) = up(cx, "g4-attaching-instead-gated");
    let (_c_seq, _c) = users_attach_of_c(cx, w, &view, &attaches);
    let call = waiting(show_b(cx, &view, g, 1), 5_000);
    held(&mut relay, cx, w, &view, 1, &call);
    let before = coarse(cx, w, &view);
    assert_eq!(before.3, vec![P1], "P1 attaching: C");
    let nudged = nudges(cx, &view);
    users_switch_to_b(cx, &view, true);
    assert!(nudged.load(Ordering::SeqCst) > 0, "the user's switch nudged the pump");
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        assert_eq!(p.attach_wait.as_ref().map(|w| w.0.as_str()), Some(B), "B's attach held back by the gate");
        assert_eq!(v.model.lives[p.live].wanted, None, "nothing of B's sent");
    });
    assert_eq!(coarse(cx, w, &view), before, "the coarse look: as it was");
    assert!(turn(cx, w, &view), "the next look runs it");
    let r = answered(&mut relay, 1);
    let (p, b) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, of(B)));
    assert_eq!(r["result"]["result"], json!({ "pane": p, "tab": b }), "{r}");
    assert!(!turn(cx, w, &view), "drained: once");
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        assert!(p.attach_wait.is_some(), "the gate still holds the user's B");
        assert!(v.lane.sent.is_empty(), "no attach of the agent's");
    });
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "nothing sent of B's yet");
    let now = cx.executor().now();
    view.update(cx, |v, _| v.in_pane(P1, |v| v.panes.cur.gate.key_up(now)));
    let mut b_conn = test_waits::next_attach(cx, w, &attaches, "B's attach, the gate's");
    view.read_with(cx, |v, _| assert!(v.lane.sent.is_empty(), "the user's, not the agent's"));
    b_conn.send(attached(B, None));
    test_waits::feed(cx, w, &view, &events, "B landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "B's attach once");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}

/// §4.4 G4 through a fallback (Shady #244 lifecycle): the user's attach
/// of a named chat finds it gone (`unknown session`), and the desk resumes
/// its journal in its place in the same update: the resume is the user's
/// next attach on its way, so a SHOW there is still `busy: attaching`;
/// there is no moment between the two a call could slip into.
#[gpui_kit::test]
fn a_fallback_resume_keeps_the_users_attach_on_its_way(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "g4-attaching-fallback");
    // C named, so its tab's attach carries its journal as a fallback.
    let list: Vec<SessionMeta> = [(A, None), (B, None), (C, Some("cee")), (D, None)]
        .iter()
        .map(|&(id, name)| {
            serde_json::from_value(json!({"id": id, "lifecycle": "live", "busy": false, "messages": 2, "awaiting_input": 0, "name": name}))
                .expect("a session")
        })
        .collect();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::Sessions(list)], cx));
    let (c_seq, _c) = users_attach_of_c(cx, w, &view, &attaches);
    let ev = Event::Detached { attach_seq: c_seq, session_id: None, reason: "unknown session".into() };
    view.update(cx, |v, cx| v.apply_batch(vec![ev], cx));
    let resume = view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        let l = &v.model.lives[p.live];
        assert!(v.attaching(p), "the resume: the user's, on its way");
        l.landing()
    });
    assert!(resume.is_some_and(|s| s != c_seq), "a new seq: the resume's ({resume:?})");
    let call = show_b(cx, &view, g, 1);
    let e = ask(&mut relay, cx, w, &view, 1, &call).expect_err("refused");
    assert_eq!(said(&e), ("busy", Some("attaching")), "{e}");
}

/// The plans as the desk makes them (Shady #244: production planning, not
/// a fabricated plan): with the user's C on its way in P1, each SHOW there
/// shows P1, and keeps the user's attach only if its chat is C: a
/// `tab.show` of C's own tab, a `session.open C`, and a `tab.close` whose
/// reveal is C's tab keep it; a `tab.show` of B's tab, a `session.open D`
/// and a `tab.close` that reveals B replace it. Only P1 is attaching.
#[gpui_kit::test]
fn the_desks_plans_keep_the_users_attach_only_for_its_own_chat(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, _relay, _g) = up(cx, "g4-attaching-plans");
    let (_seq, _c) = users_attach_of_c(cx, w, &view, &attaches);
    let plans = |v: &AppView, verb: Verb| v.plan(&verb, 1.).map(|p| (p.show, p.keeps)).expect("planned");
    view.read_with(cx, |v, _| {
        let p1 = v.panes.get(P1).expect("P1");
        let tab = |s: &str| v.tabs_of(p1).iter().find(|t| t.session.as_deref() == Some(s)).map(|t| t.id).expect("a tab");
        let p0_tab = v.tabs_of(v.panes.get(P0).expect("P0")).current().map(|t| t.id).expect("P0's tab");
        let (kept, replaced) = ((vec![P1], vec![P1]), (vec![P1], Vec::<PaneId>::new()));
        assert_eq!(plans(v, Verb::TabShow { pane: P1, tab: tab(C) }), kept, "C's own tab: keeps it");
        assert_eq!(plans(v, Verb::SessionOpen { session: C.into(), pane: P1 }), kept, "C: keeps it");
        assert_eq!(plans(v, Verb::TabShow { pane: P1, tab: tab(B) }), replaced, "B's tab: replaces it");
        assert_eq!(plans(v, Verb::SessionOpen { session: D.into(), pane: P1 }), replaced, "D: replaces it");
        assert_eq!(plans(v, Verb::TabClose { pane: P1, tab: tab(C) }), replaced, "C's closed, B revealed: replaces it");
        assert_eq!(
            plans(v, Verb::TabShow { pane: P0, tab: p0_tab }),
            (vec![P0], vec![P0]),
            "P0's store has A: kept, nothing on its way there"
        );
        assert!(v.attaching(p1) && !v.attaching(v.panes.get(P0).expect("P0")), "P1 attaching, P0 not");
    });
    // C's worker tab too, the user's, shown: the same chat, nothing more
    // asked of the store. Its close reveals C's own tab, which keeps it.
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            assert!(v.model.tabs.open_worker(C, "sa_1", "scout", "c"), "a new tab");
            v.model.rail_gen += 1;
            v.reconcile(None);
        });
        cx.notify();
    });
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach: P1's store has C on its way");
    view.read_with(cx, |v, _| {
        let p1 = v.panes.get(P1).expect("P1");
        let worker = v.tabs_of(p1).current().filter(|t| t.kind == crate::tabs::Kind::Worker).map(|t| t.id).expect("C's worker tab, shown");
        assert!(v.attaching(p1), "C still on its way");
        assert_eq!(
            plans(v, Verb::TabClose { pane: P1, tab: worker }),
            (vec![P1], vec![P1]),
            "C's worker tab closed, C's revealed: keeps it"
        );
    });
}

/// What the pump looked at before Shady #244 R2: G2's, G4's and G5's
/// inputs, each pane with the user's attach on its way with the chats its
/// store has (`AppView::has`). A change that leaves this as it was woke
/// no held call then.
type Looked = (Vec<PaneId>, [bool; 2], Option<crate::control::policy::Why>, Vec<(PaneId, [Option<String>; 2])>, Option<(f32, f32)>);
fn looked(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> Looked {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let world = v.world(window, cx);
            let on = v.panes.iter().filter(|p| v.attaching(p)).map(|p| (p.id, v.has(p).map(|s| s.map(str::to_owned)))).collect();
            (world.frozen, world.attention, world.under_way, on, world.lease)
        })
    })
    .unwrap()
}

/// Shady #244 R2, B1's remainder: what wakes a held call is its verdict,
/// not the attachment alone. The user's worker tab of C shows in P1, C on
/// its way (the user's); the agent's `tab.close` of that tab would reveal
/// B there, a SHOW that releases the user's attach: `busy: attaching`, and
/// held. The agent's own `session.open C --pane P1` (the same chat: it
/// keeps the user's attach and sends none; `--wait 0`, answered at once,
/// `pending`) opens C's session tab and shows it. The worker tab is no
/// longer shown: closing it shows nothing, and the held close can run.
/// Nothing the pump looked at changed (frozen panes, attention, under
/// way, each attaching pane with its store's chats, the lease): the next
/// look runs it once all the same, C still on its way, before its wait is
/// up, no attach sent, the user's focus where it was; its id again is its
/// receipt.
#[gpui_kit::test]
fn a_held_close_runs_when_the_tab_it_closes_is_no_longer_shown(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches, mut relay, g) = up(cx, "g4-attaching-reveal");
    let (c_seq, _c) = workers_tab_of_c(cx, w, &view, &attaches);
    let worker = view.read_with(cx, |v, _| {
        let t = v.tabs_of(v.panes.get(P1).expect("P1")).current().expect("P1's tab");
        assert_eq!(t.kind, crate::tabs::Kind::Worker, "C's worker tab, shown");
        t.id
    });
    let (p, wt) = (pane_name(cx, &view, P1), tab_name(cx, &view, P1, move |t| t.id == worker));
    let close = |n: u8| desk_call("tab.close", json!({ "_": [wt] }), Value::Null, g, n);
    let e = ask(&mut relay, cx, w, &view, 1, &close(1)).expect_err("refused");
    assert_eq!(said(&e), ("busy", Some("attaching")), "--wait 0: it would reveal B: {e}");
    let call = waiting(close(2), 5_000);
    held(&mut relay, cx, w, &view, 2, &call);
    let nudged = nudges(cx, &view);
    assert!(!turn(cx, w, &view), "drained: nothing it waits on changed");
    let before = looked(cx, w, &view);
    let asks: Vec<(PaneId, Option<String>)> = before.3.iter().map(|(p, has)| (*p, has[1].clone())).collect();
    assert_eq!(asks, vec![(P1, Some(C.to_string()))], "P1 attaching, its store asking for C");
    // The agent's open of C in P1, answered at once.
    let open_c = desk_call("session.open", json!({ "_": [C] }), json!({ "pane": p }), g, 3);
    relay.send(json!({ "id": 3, "method": "desk.call", "params": open_c }));
    let by = std::time::Instant::now() + Duration::from_secs(5);
    let mut early = None;
    let opened = loop {
        assert!(std::time::Instant::now() < by, "no answer to the open");
        let _ = turn(cx, w, &view);
        match relay.next(50) {
            Ok(v) if v["id"] == json!(3) => break v,
            // A later turn ran the close before the open's answer came.
            Ok(v) if v["id"] == json!(2) => early = Some(v),
            Ok(v) => assert_eq!(v["method"], "desk.summary", "{v}"),
            Err(closed) => assert!(!closed, "the lane closed"),
        }
    };
    let c = tab_name(cx, &view, P1, session_tab(C));
    assert_eq!(opened["result"]["result"], json!({ "pane": p, "tab": c, "attach": "pending" }), "{opened}");
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "C's session tab, shown");
    assert!(nudged.load(Ordering::SeqCst) > 0, "the open nudged the pump");
    assert_eq!(looked(cx, w, &view), before, "what the pump looked at: as it was");
    let r = match early {
        Some(r) => r,
        None => {
            assert!(turn(cx, w, &view), "the next look runs it");
            answered(&mut relay, 2)
        }
    };
    assert_eq!((&r["result"]["result"], &r["result"]["target"]["tab"], r["result"].get("replayed")), (&json!({}), &json!(wt), None), "{r}");
    assert!(!turn(cx, w, &view), "drained: once");
    view.read_with(cx, |v, _| {
        let pane = v.panes.get(P1).expect("P1");
        assert!(v.tabs_of(pane).iter().all(|t| t.id != worker), "the worker tab closed");
        let l = &v.model.lives[pane.live];
        assert_eq!((l.landing(), l.active.as_ref().map(|a| a.session_id.clone())), (Some(c_seq), None), "the user's C on its way");
        assert!(v.lane.sent.is_empty(), "no attach of the agent's");
    });
    assert_eq!(showing(cx, &view, P1).0.as_deref(), Some(C), "C's session tab, still shown");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach sent");
    let r0 = rev(cx, &view);
    let again = ask(&mut relay, cx, w, &view, 4, &call).expect("its receipt");
    assert_eq!((&again["result"], &again["replayed"]), (&json!({}), &json!(true)), "{again}");
    assert_eq!(rev(cx, &view), r0, "nothing ran again");
    assert_eq!(the_users(cx, &view), (P0, Some(A.into())));
}
