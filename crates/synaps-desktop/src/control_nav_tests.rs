//! app-control D2b-2's verbs through the view (`AppView::agent`, no lane):
//! the navigation path's `tab.show`, `session.open`, `tab.close` and
//! `view.open` (DESIGN v4.1 §3.3, §4.4 R3-2), against a client on a real
//! socket (`split_motion_tests`' harness, as `control_ui_tests`). Each
//! verb shows into a pane that isn't focused, never the focused one; its
//! attach goes in its own turn, with no gate; a chat that isn't live is
//! never shown (G6); what was open already is answered, not opened again.

use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use serde_json::json;
use synaps_client::Event;
use synaps_client::protocol::SessionMeta;

use super::ui_tests::{Harness, P0, P1, a_and_b_with, agent, poll, user};
use super::*;
use crate::split_motion_tests::{A, B, Conn, attached, frame};
use crate::tabs::{Kind, Place};
use crate::test_waits;

pub(super) const C: &str = "20261121-020000-cccc";
pub(super) const D: &str = "20261121-020000-dddd";

/// [`super::ui_tests::a_and_b`] (A in the focused P0, B in P1), with C and
/// D live in the list too, and the daemon's later attaches.
pub(super) fn a_and_b_and_more(cx: &mut TestAppContext, name: &str) -> (Harness, mpsc::Receiver<Conn>) {
    let (h, attaches) = a_and_b_with(cx, name, attached(B, None), (1600., 900.));
    poll(cx, &h.1, &[(A, 4, 0), (B, 1, 0), (C, 2, 0), (D, 3, 0)]);
    (h, attaches)
}

/// The daemon's list: `(id, lifecycle)` each.
pub(super) fn listed(cx: &mut TestAppContext, view: &Entity<AppView>, sessions: &[(&str, &str)]) {
    let list: Vec<SessionMeta> = sessions
        .iter()
        .map(|(id, life)| serde_json::from_value(json!({"id": id, "lifecycle": life, "messages": 1})).expect("a session"))
        .collect();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::Sessions(list)], cx));
}

/// A pane's tabs, `(id, session, kind)` each, and its current tab.
pub(super) type Strip = (Vec<(u64, Option<String>, Kind)>, Option<u64>);

/// Pane `pane`'s [`Strip`].
pub(super) fn tabs(cx: &mut TestAppContext, view: &Entity<AppView>, pane: PaneId) -> Strip {
    view.read_with(cx, |v, _| {
        let p = v.panes.get(pane).expect("the pane");
        let t = v.tabs_of(p);
        (t.iter().map(|t| (t.id, t.session.clone(), t.kind)).collect(), t.current().map(|t| t.id))
    })
}

/// Pane `pane`'s tab of `session`.
pub(super) fn tab_of(cx: &mut TestAppContext, view: &Entity<AppView>, pane: PaneId, session: &str) -> u64 {
    tabs(cx, view, pane).0.into_iter().find(|t| t.1.as_deref() == Some(session)).map(|t| t.0).expect("its tab")
}

/// Pane `pane`'s current tab's session.
fn showing(cx: &mut TestAppContext, view: &Entity<AppView>, pane: PaneId) -> Option<String> {
    let (all, cur) = tabs(cx, view, pane);
    all.into_iter().find(|t| Some(t.0) == cur).and_then(|t| t.1)
}

/// The user opens C in P1 as a new tab, as a rail click there would: C
/// attached in P1, B's store gone to the cache.
fn user_opens_c_in_p1(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    attaches: &mpsc::Receiver<Conn>,
    events: &async_channel::Receiver<Event>,
) -> Conn {
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            v.model.tabs.open(C, "c", Place::New);
            v.model.rail_gen += 1;
            v.reconcile(None);
        });
        cx.notify();
    });
    let mut c = test_waits::next_attach(cx, w, attaches, "C's attach at the daemon");
    c.send(attached(C, None));
    test_waits::feed(cx, w, view, events, "C attached in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    frame(cx, w);
    c
}

/// The focused pane, its tab and its session: the user's, never moved.
fn the_users(cx: &mut TestAppContext, view: &Entity<AppView>) -> (PaneId, PaneId, Option<String>) {
    view.read_with(cx, |v, _| (v.panes.focused, v.panes.cur.id, v.model.tabs.current_session().map(String::from)))
}

/// `tab.show` in a pane that isn't focused: its tab comes up there, by the
/// navigation path. Its attach goes in this turn, with no gate (the test's
/// clock never moves, so a gated attach would never go), and the chat it
/// leaves in no pane is released. The focus, the focused pane's tab and
/// B's read state stay as they were, its landing included (R4-1).
#[gpui_kit::test]
fn the_agents_tab_show_shows_an_unfocused_panes_tab_by_the_navigation_path(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-tab-show");
    let _c = user_opens_c_in_p1(cx, w, &view, &attaches, &events);
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(C), "the user's C in P1");
    let seen = view.read_with(cx, |v, _| v.model.read.seen_of(B));
    let b_tab = tab_of(cx, &view, P1, B);
    let r = agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: b_tab }).expect("admitted");
    assert_eq!(r.cmd, "tab.show");
    assert_eq!(r.effects, Effects::SHOW.and(Effects::ATTACH).and(Effects::DETACH).and(Effects::PERSIST), "C is left in no pane");
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(B), "B is up in P1");
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())), "the focus and P0's tab stay");
    let mut b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach at the daemon, in the turn: no gate");
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        assert!(v.model.lives[p.live].is_wanted(B), "P1's store asked for B");
        assert!(!v.model.lives.ids().iter().any(|&l| v.model.lives[l].is_active(C)), "C released");
    });
    b.send(attached(B, None));
    test_waits::feed(cx, w, &view, &events, "B landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    frame(cx, w);
    assert_eq!(view.read_with(cx, |v, _| v.model.read.seen_of(B)), seen, "B's read state: as the poll left it");
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())));
}

/// `tab.show`'s refusals, each changing nothing: the focused pane (G1), a
/// tab the pane hasn't, a chat that isn't live nor attached elsewhere (G6).
#[gpui_kit::test]
fn tab_show_is_refused_on_the_focused_pane_a_missing_tab_and_a_chat_not_live(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-tab-show-refused");
    let _c = user_opens_c_in_p1(cx, w, &view, &attaches, &events);
    let a_tab = tab_of(cx, &view, P0, A);
    assert_eq!(agent(cx, w, &view, &Verb::TabShow { pane: P0, tab: a_tab }), Err(policy::FOCUSED_PANE));
    assert_eq!(agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: a_tab }), Err(NO_TAB), "A's tab is P0's");
    listed(cx, &view, &[(A, "live"), (B, "parked"), (C, "live")]);
    let b_tab = tab_of(cx, &view, P1, B);
    assert_eq!(agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: b_tab }), Err(NOT_LIVE), "B is parked, and on no store");
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(C), "P1 still shows C");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach");
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())));
}

/// `session.open --pane P1`: a new tab of C in P1, attached in this turn;
/// B, left in no pane, released. A chat open already answers with its
/// tab and changes nothing, even named for the focused pane; one not live
/// is refused (G6); a new one for the focused pane is G1's.
#[gpui_kit::test]
fn the_agents_session_open_is_a_new_tab_or_the_one_open_already(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches) = a_and_b_and_more(cx, "d2b2-session-open");
    // C named in the list: its tab takes that label.
    let list: Vec<SessionMeta> = [(A, None, 4), (B, None, 1), (C, Some("cee"), 2), (D, None, 3)]
        .into_iter()
        .map(|(id, name, messages)| {
            serde_json::from_value(json!({"id": id, "name": name, "lifecycle": "live", "messages": messages})).expect("a session")
        })
        .collect();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::Sessions(list)], cx));
    let r = agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    assert_eq!((r.cmd, r.already_open), ("session.open", false));
    assert_eq!(r.effects, Effects::SHOW.and(Effects::ATTACH).and(Effects::DETACH).and(Effects::PERSIST), "B is left in no pane");
    let c_tab = tab_of(cx, &view, P1, C);
    assert_eq!(r.tab, Some(c_tab), "the tab it opened");
    let label = view.read_with(cx, |v, _| v.tabs_of(v.panes.get(P1).expect("P1")).iter().find(|t| t.id == c_tab).map(|t| t.label.clone()));
    assert_eq!(label.as_deref(), Some("cee"), "C's listed label");
    let (all, cur) = tabs(cx, &view, P1);
    assert_eq!((all.iter().map(|t| t.1.clone()).collect::<Vec<_>>(), cur), (vec![Some(B.into()), Some(C.into())], Some(c_tab)));
    // Kept: a daemon end dropped closes its connection, and the client
    // attaches again (a reconnect, not this call's).
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach at the daemon, in the turn");
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())), "the focus and P0's tab stay");
    // Open already: its tab, nothing changes.
    let a_tab = tab_of(cx, &view, P0, A);
    for pane in [P1, P0] {
        let r = agent(cx, w, &view, &Verb::SessionOpen { session: A.into(), pane }).expect("answered");
        assert_eq!((r.already_open, r.tab, r.effects), (true, Some(a_tab), Effects::NONE), "A, named for {pane:?}");
    }
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(C), "P1 still shows C");
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach for one open already");
    assert_eq!(agent(cx, w, &view, &Verb::SessionOpen { session: "20261121-020000-eeee".into(), pane: P1 }), Err(NOT_LIVE), "not listed");
    assert_eq!(agent(cx, w, &view, &Verb::SessionOpen { session: D.into(), pane: P0 }), Err(policy::FOCUSED_PANE));
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())));
}

/// `tab.close`: the shown tab closes and what it reveals comes up by the
/// navigation path (B attached in this turn, C released). A reveal that
/// isn't live refuses the whole call. A pane's last tab closes the pane.
#[gpui_kit::test]
fn the_agents_tab_close_reveals_by_the_navigation_path_and_a_last_tab_closes_its_pane(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-tab-close");
    let _c = user_opens_c_in_p1(cx, w, &view, &attaches, &events);
    let c_tab = tab_of(cx, &view, P1, C);
    // A reveal that isn't live: refused whole.
    listed(cx, &view, &[(A, "live"), (B, "parked"), (C, "live")]);
    assert_eq!(agent(cx, w, &view, &Verb::TabClose { pane: P1, tab: c_tab }), Err(REVEALS_NOT_LIVE));
    assert_eq!(tabs(cx, &view, P1).0.len(), 2, "both tabs stay");
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(C));
    listed(cx, &view, &[(A, "live"), (B, "live"), (C, "live")]);
    let r = agent(cx, w, &view, &Verb::TabClose { pane: P1, tab: c_tab }).expect("admitted");
    assert_eq!(r.cmd, "tab.close");
    assert_eq!(r.effects, Effects::REMOVE.and(Effects::SHOW).and(Effects::ATTACH).and(Effects::DETACH).and(Effects::PERSIST));
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(B), "B revealed");
    assert_eq!(tabs(cx, &view, P1).0.len(), 1);
    let mut b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach at the daemon, in the turn");
    b.send(attached(B, None));
    test_waits::feed(cx, w, &view, &events, "B landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    frame(cx, w);
    // The last tab: the pane closes, and B's attachment with it.
    let b_tab = tab_of(cx, &view, P1, B);
    let r = agent(cx, w, &view, &Verb::TabClose { pane: P1, tab: b_tab }).expect("admitted");
    assert_eq!(r.effects, Effects::REMOVE.and(Effects::LAYOUT).and(Effects::DETACH).and(Effects::PERSIST), "pane.close's");
    view.read_with(cx, |v, _| {
        assert_eq!(v.panes.len(), 1, "P1 closed");
        assert!(!v.model.lives.ids().iter().any(|&l| v.model.lives[l].is_active(B)), "B released");
    });
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())));
}

/// `view.open settings --pane P1`: Settings covers P1, the session tab
/// behind it current still; the focus stays. Open already: that pane,
/// nothing changes. The focused pane: G1's.
#[gpui_kit::test]
fn the_agents_view_open_covers_an_unfocused_pane_once(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches) = a_and_b_and_more(cx, "d2b2-view-open");
    let r = agent(cx, w, &view, &Verb::ViewOpen { kind: Kind::Settings, pane: P1 }).expect("admitted");
    assert_eq!((r.cmd, r.effects, r.already_open), ("view.open", Effects::SHOW, false));
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        assert_eq!(v.tabs_of(p).view(), Some(Kind::Settings), "Settings over P1");
        assert_eq!(v.tabs_of(p).current_session(), Some(B), "B's tab behind it");
        assert!(v.model.lives[p.live].is_active(B), "B stays attached");
    });
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())), "the focus stays");
    let r = agent(cx, w, &view, &Verb::ViewOpen { kind: Kind::Settings, pane: P1 }).expect("answered");
    assert_eq!((r.already_open, r.pane, r.effects), (true, Some(P1), Effects::NONE), "open already: that pane");
    assert_eq!(agent(cx, w, &view, &Verb::ViewOpen { kind: Kind::Usage, pane: P0 }), Err(policy::FOCUSED_PANE));
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach");
}

/// `tab.close` of the shown tab reveals its right neighbour, else its
/// left (`Tabs::close`), and its plan judges that one: C between B and D,
/// D not live, is refused though B is.
#[gpui_kit::test]
fn the_agents_tab_close_judges_the_right_neighbour_it_reveals(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-reveal-right");
    let _c = user_opens_c_in_p1(cx, w, &view, &attaches, &events);
    // D's tab after C's, C still shown: the strip alone, nothing attaches.
    view.update(cx, |v, _| {
        v.in_pane(P1, |v| {
            v.model.tabs.open(D, "d", Place::New);
            let ix = v.model.tabs.find(C).expect("C's tab");
            v.model.tabs.focus(ix);
        });
    });
    let order: Vec<Option<String>> = tabs(cx, &view, P1).0.into_iter().map(|t| t.1).collect();
    assert_eq!(order, vec![Some(B.into()), Some(C.into()), Some(D.into())]);
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(C));
    listed(cx, &view, &[(A, "live"), (B, "live"), (C, "live"), (D, "parked")]);
    let c_tab = tab_of(cx, &view, P1, C);
    assert_eq!(agent(cx, w, &view, &Verb::TabClose { pane: P1, tab: c_tab }), Err(REVEALS_NOT_LIVE), "D is the reveal, not B");
    assert_eq!(showing(cx, &view, P1).as_deref(), Some(C), "nothing closed");
}

/// What a show brings with it (§3.2), each part on its own: a tab whose
/// chat is on its way to the pane's store brings nothing more; a pane
/// holding nothing releases nothing; and a plan that only attaches is
/// refused `full: attachments` while the seqs held are full.
#[gpui_kit::test]
fn each_part_of_a_shows_effects_is_its_own(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), attaches) = a_and_b_and_more(cx, "d2b2-show-effects");
    let c_tab = agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted").tab.expect("C's tab");
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    assert!(view.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).expect("P1").live].is_wanted(C)), "C on its way to P1's store");
    let r = agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: c_tab }).map(|r| r.effects);
    assert_eq!(r, Ok(Effects::SHOW.and(Effects::PERSIST)), "its store waits on it: nothing more");
    // An empty pane holds nothing.
    let split = Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) };
    let n = agent(cx, w, &view, &split).expect("admitted").pane.expect("the new pane");
    frame(cx, w);
    view.update(cx, |v, _| {
        let mut s = 1 << 40;
        while v.lane.seqs.len() < SEQS_MAX {
            v.lane.seqs.push(s);
            s += 1;
        }
    });
    let open_d = Verb::SessionOpen { session: D.into(), pane: n };
    assert_eq!(agent(cx, w, &view, &open_d).map(|r| r.effects), Err(FULL_ATTACHMENTS), "an attach alone, the seqs full");
    view.update(cx, |v, _| v.lane.seqs.retain(|s| *s < 1 << 40));
    let r = agent(cx, w, &view, &open_d).map(|r| r.effects);
    assert_eq!(r, Ok(Effects::SHOW.and(Effects::ATTACH).and(Effects::PERSIST)), "nothing held there: nothing released");
    let _d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
}

/// Each navigation verb arms the cut of what it changes (§4.4): the
/// pane's tab strip and column. Each also builds the rail again (its rows
/// mark the chats in a tab), a tab closed behind the shown one too.
#[gpui_kit::test]
fn each_navigation_verb_arms_its_regions_and_builds_the_rail(cx: &mut TestAppContext) {
    use crate::cut::Cut;
    let ((w, view, _client, _a, _b, _events), attaches) = a_and_b_and_more(cx, "d2b2-cuts");
    let armed = |cx: &mut TestAppContext, verb: Verb| {
        let got =
            user(cx, w, &view, |v, window, cx| (v.agent(verb, window, cx).map(|r| r.effects), v.cuts.armed().clone(), v.model.rail_gen));
        frame(cx, w);
        got
    };
    let strip = Cut { tabs: vec![P1], ..Cut::default() };
    let (r, cut, _) = armed(cx, Verb::SessionOpen { session: C.into(), pane: P1 });
    assert_eq!((r.is_ok(), &cut), (true, &strip), "session.open");
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    let b_tab = tab_of(cx, &view, P1, B);
    let (r, cut, _) = armed(cx, Verb::TabShow { pane: P1, tab: b_tab });
    assert_eq!((r.is_ok(), &cut), (true, &strip), "tab.show");
    let _b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach");
    let (r, cut, _) = armed(cx, Verb::ViewOpen { kind: Kind::Settings, pane: P1 });
    assert_eq!((r.is_ok(), &cut), (true, &strip), "view.open");
    // C's tab, behind the view and B's: closed unseen.
    let c_tab = tab_of(cx, &view, P1, C);
    let rail = view.read_with(cx, |v, _| v.model.rail_gen);
    let (r, cut, after) = armed(cx, Verb::TabClose { pane: P1, tab: c_tab });
    assert_eq!((r, &cut), (Ok(Effects::REMOVE.and(Effects::PERSIST)), &strip), "tab.close of a tab not shown");
    assert!(after > rail, "the rail built again: C is in no tab now ({rail} -> {after})");
}

/// A pane's last tab closed by the agent closes the pane as `pane.close`
/// does, and cuts the same: the layout, and the side that comes back (the
/// split had made it yield); no strip of a pane gone.
#[gpui_kit::test]
fn the_agents_last_tab_close_cuts_as_pane_close(cx: &mut TestAppContext) {
    use crate::cut::Cut;
    let (w, view, _client, _a, _attaches, _events) = crate::split_motion_tests::on_a_listing(cx, "d2b2-last-cut", (1400., 900.), false);
    view.update(cx, |v, cx| {
        (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, false);
        cx.notify();
    });
    frame(cx, w);
    let split = Verb::PaneSplit { pane: P0, side: Some(crate::split::Side::Right) };
    let new = agent(cx, w, &view, &split).expect("admitted").pane.expect("the new pane");
    frame(cx, w);
    agent(cx, w, &view, &Verb::ViewOpen { kind: Kind::Settings, pane: new }).expect("admitted");
    frame(cx, w);
    let strip = tabs(cx, &view, new).0;
    assert_eq!(strip.len(), 1, "its one tab: {strip:?}");
    let close = Verb::TabClose { pane: new, tab: strip[0].0 };
    let (r, cut) = user(cx, w, &view, |v, window, cx| (v.agent(close, window, cx).map(|r| r.effects), v.cuts.armed().clone()));
    assert_eq!(r, Ok(Effects::REMOVE.and(Effects::LAYOUT).and(Effects::PERSIST)), "pane.close's: it held nothing");
    assert_eq!(cut, Cut { layout: true, panels: [false, true], ..Cut::default() }, "the layout and the right panel back");
}

/// Pane `pane`'s store's wanted seq: the attach it waits on.
fn wanted(cx: &mut TestAppContext, view: &Entity<AppView>, pane: PaneId) -> Option<u64> {
    view.read_with(cx, |v, _| v.panes.get(pane).and_then(|p| v.model.lives[p.live].wanted))
}

/// §5.5: an agent's landing is bound to its record (pane, tab, seq). C's
/// attach, superseded by the agent's own tab.show of B before it lands,
/// is ignored when it does; B's, bound, lands. A record whose tab is no
/// longer current (P1's tab of C closed and opened again, on the store
/// that still waits on it) is superseded too: its answer never fills the
/// tab that took its place, and nothing waits on it after.
#[gpui_kit::test]
fn an_agents_landing_fills_only_the_tab_it_was_for(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-landing");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    let b_tab = tab_of(cx, &view, P1, B);
    agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: b_tab }).expect("admitted");
    let b_seq = wanted(cx, &view, P1).expect("P1 waits on B");
    assert_ne!(b_seq, c_seq);
    let mut b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach");
    c.send(attached(C, None));
    b.send(attached(B, None));
    test_waits::feed(cx, w, &view, &events, "B landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(c_seq), Some(Landing::Superseded), "C's: P1 had moved on");
        assert_eq!(v.lane.landing_of(b_seq), Some(Landing::Landed), "B's: its record held");
        assert!(!v.model.lives.ids().iter().any(|&l| v.model.lives[l].is_active(C)), "C filled nothing");
    });
    // The tab it was for gone, another in its place on the same store.
    agent(cx, w, &view, &Verb::SessionOpen { session: D.into(), pane: P1 }).expect("admitted");
    let d_seq = wanted(cx, &view, P1).expect("P1 waits on D");
    let mut d = attaches.recv_timeout(Duration::from_secs(5)).expect("D's attach");
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            let ix = v.model.tabs.find(D).expect("D's tab");
            v.model.tabs.close(ix);
            v.model.tabs.open(D, "d", Place::New);
            v.reconcile(None);
        });
        cx.notify();
    });
    assert_eq!(wanted(cx, &view, P1), Some(d_seq), "the store still waits on the agent's seq");
    d.send(attached(D, None));
    test_waits::feed(cx, w, &view, &events, "D's answer handled", |v| v.lane.landing_of(d_seq).is_some());
    let d_tab = tab_of(cx, &view, P1, D);
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(d_seq), Some(Landing::Superseded), "another tab of D is current now");
        let p = v.panes.get(P1).expect("P1");
        assert!(!v.model.lives[p.live].is_active(D), "its answer filled nothing");
        assert_ne!(v.model.lives[p.live].wanted, Some(d_seq), "and nothing waits on it");
        // Shady #225 B1: the new tab isn't stranded. Its own attach is on
        // its way, by the user's path, after the batch.
        assert!(p.attach_wait.is_some() || v.model.lives[p.live].wanted.is_some(), "the new tab's own attach on its way");
    });
    // Its gate, on the test's clock; a fresh seq, the user's; it lands.
    let mut d2 = test_waits::next_attach(cx, w, &attaches, "the new tab's own attach of D");
    let d2_seq = wanted(cx, &view, P1).expect("P1 waits on its own attach");
    assert_ne!(d2_seq, d_seq, "a fresh seq");
    let agents = view.read_with(cx, |v, _| v.lane.seqs.contains(&d2_seq) || v.lane.sent.iter().any(|r| r.0 == d2_seq));
    assert!(!agents, "the user's: no agent record or provenance");
    d2.send(attached(D, None));
    test_waits::feed(cx, w, &view, &events, "D landed in its new tab", |v| {
        v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(D))
    });
    view.read_with(cx, |v, _| {
        let p = v.panes.get(P1).expect("P1");
        assert_eq!(v.model.lives[p.live].active.as_ref().map(|a| a.attach_seq), Some(d2_seq), "the fresh attach filled it");
        assert_eq!(v.tabs_of(p).current().map(|t| t.id), Some(d_tab), "the new tab");
        assert_eq!(v.lane.landing_of(d_seq), Some(Landing::Superseded), "the old one stays superseded");
        assert_eq!(v.lane.landing_of(d2_seq), None, "no agent receipt for the user's attach");
    });
}

/// No attach the user or the agent didn't ask for: none waits on the
/// gate, and with the test's clock well past it, none reaches the daemon.
pub(super) fn no_attach_follows(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, attaches: &mpsc::Receiver<Conn>) {
    assert!(view.read_with(cx, |v, _| v.panes.iter().all(|p| p.attach_wait.is_none())), "no attach waits on a gate");
    cx.executor().advance_clock(Duration::from_secs(10));
    frame(cx, w);
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "no attach after it");
}

/// The session commands `c`'s connection got, by name, until EOF or
/// `wait` of silence (`split_tests`' `names`).
pub(super) fn cmds_on(c: &mut Conn, wait: Duration) -> Vec<String> {
    use std::io::BufRead;
    let _ = c.r.get_ref().set_read_timeout(Some(wait));
    let (mut out, mut line) = (Vec::new(), String::new());
    while c.r.read_line(&mut line).is_ok_and(|n| n > 0) {
        let f: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
        line.clear();
        if f["type"] == "cmd"
            && let Some(name) = f["cmd"]["cmd"].as_str()
        {
            out.push(name.to_string());
        }
    }
    out
}

/// §5.5 `failed: moved`: the daemon hands back another chat (a new id)
/// for the agent's attach. The tab it was for stays as it was: never
/// renamed, merged or removed (the user's path would: `Tabs::attached`).
/// Nothing fills it; the store says why and waits on nothing; the
/// attachment is detached at the daemon; the receipt says `failed: moved`.
#[gpui_kit::test]
fn an_agents_attach_answered_with_another_chat_failed_moved(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-moved");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let strip = tabs(cx, &view, P1);
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    c.send(attached(D, None));
    test_waits::feed(cx, w, &view, &events, "C's answer handled", |v| v.lane.landing_of(c_seq).is_some());
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(c_seq), Some(Landing::Failed(MOVED.into())), "failed: moved");
        let l = &v.model.lives[v.panes.get(P1).expect("P1").live];
        assert!(l.active.is_none(), "nothing fills the tab");
        assert_eq!((l.wanted, l.held), (None, None), "nothing waits on it or holds it");
        assert!(l.last_error.as_deref().is_some_and(|e| e.contains(MOVED)), "the store says why: {:?}", l.last_error);
        assert!(!v.model.lives.ids().iter().any(|&l| v.model.lives[l].is_active(D)), "D is in no store");
        assert!(!v.model.read.is_agent_shown(D), "nothing agent-shown");
        assert!(v.lane.sent.is_empty(), "no record left");
    });
    assert_eq!(tabs(cx, &view, P1), strip, "the tab stays as it was");
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())), "the focus and P0's tab stay");
    assert!(cmds_on(&mut c, Duration::from_secs(1)).iter().any(|n| n == "detach"), "detached at the daemon");
    no_attach_follows(cx, w, &view, &attaches);
}

/// §5.5, 4a's finding: the agent's attach of C on its way in P1, and the
/// user moves C's tab into P0 (a drop on it: P0 takes the store waiting on
/// it, `bring_tab`); then the attach fails. Its record no longer holds (C's
/// tab is no longer P1's): it is superseded, as an answer would be, and
/// nothing is left dead in the user's pane. No store waits on the seq or
/// says it failed, it is no longer the agent's, and P0 brings C in itself
/// by the user's path: an attach of its own, no agent record.
#[gpui_kit::test]
fn an_agents_attach_that_fails_after_its_tab_moved_into_another_pane_is_superseded(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "4a-moved-out-fails");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    view.update(cx, |v, cx| {
        let t = v.tabs_of(v.panes.get(P1).expect("P1")).current().cloned().expect("C's tab");
        v.in_pane(P0, |v| v.bring_tab(P1, &t, None, false, &*cx));
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(the_users(cx, &view).2.as_deref(), Some(C), "C's tab in the user's P0");
    c.send(json!({"type": "error", "session_id": null, "message": "unknown session"}));
    test_waits::feed(cx, w, &view, &events, "C's failure handled", |v| v.lane.landing_of(c_seq).is_some());
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(c_seq), Some(Landing::Superseded), "its record no longer held");
        assert!(v.lane.sent.is_empty(), "no record left");
        let waits = v.model.lives.ids().iter().any(|&l| v.model.lives[l].wanted == Some(c_seq) || v.model.lives[l].held == Some(c_seq));
        assert!(!waits, "no store waits on it");
        assert_eq!(v.model.lives[v.panes.get(P0).expect("P0").live].last_error, None, "no dead tab in the user's pane");
        assert!(!v.lane.seqs.contains(&c_seq), "no longer the agent's");
        assert!(v.model.named.resuming.is_none(), "nothing resumes");
    });
    let mut theirs = Vec::new();
    for _ in 0..10 {
        cx.executor().advance_clock(crate::tabs::AttachGate::GAP);
        frame(cx, w);
        if let Ok(x) = attaches.recv_timeout(Duration::from_millis(200)) {
            assert_eq!(x.asked["attach"].as_str(), Some("existing"), "an attach, never a create: {}", x.asked);
            theirs.push(x.asked["session_id"].as_str().unwrap_or_default().to_string());
        }
    }
    assert!(theirs.iter().any(|s| s == C), "P0 brings C in by the user's path: {theirs:?}");
    view.read_with(cx, |v, _| assert!(v.lane.sent.is_empty(), "the user's attaches: no agent record"));
}

/// §5.5 "A failure keeps the tab": the agent's attach fails (the daemon
/// has no such session). The tab stays and the store says why. With no
/// fallback in the slot nothing resumes, where the user's path would
/// resume that journal: no attach, no resume, no trip. The receipt says
/// `failed: <why>`, the daemon's reason.
#[gpui_kit::test]
fn an_agents_attach_that_fails_keeps_its_tab_and_nothing_resumes(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-failed");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let strip = tabs(cx, &view, P1);
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    c.send(json!({"type": "error", "session_id": null, "message": "unknown session"}));
    let said = |v: &AppView| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].last_error.is_some());
    test_waits::feed(cx, w, &view, &events, "C's failure handled", said);
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(c_seq), Some(Landing::Failed("unknown session".into())), "failed: <the daemon's why>");
        let l = &v.model.lives[v.panes.get(P1).expect("P1").live];
        assert!(l.active.is_none(), "nothing fills the tab");
        assert_eq!(l.last_error.as_deref(), Some("detached: unknown session"), "the store says why");
        assert!(v.model.named.resuming.is_none(), "no resume");
        assert!(v.lane.sent.is_empty(), "no record left");
    });
    assert_eq!(tabs(cx, &view, P1), strip, "the tab stays");
    assert_eq!(the_users(cx, &view), (P0, P0, Some(A.into())), "the focus and P0's tab stay");
    no_attach_follows(cx, w, &view, &attaches);
}

/// An answer whose record no longer holds releases what waited on it
/// (§5.5), and the rail is built again: its rows show what each store
/// waits on. The client's `Attached`, handled alone (no batch's other
/// work after it).
#[gpui_kit::test]
fn a_superseded_answer_builds_the_rail_again(cx: &mut TestAppContext) {
    use synaps_client::protocol::{DaemonFrame, decode_frame};
    let ((w, view, _client, _a, _b, _events), attaches) = a_and_b_and_more(cx, "d2b2-superseded-rail");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let _c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    // B's tab current again, by hand: the store still waits on C.
    view.update(cx, |v, _| {
        v.in_pane(P1, |v| {
            let ix = v.model.tabs.find(B).expect("B's tab");
            v.model.tabs.focus(ix);
        });
    });
    assert_eq!(wanted(cx, &view, P1), Some(c_seq));
    let Ok(DaemonFrame::Attached(c)) = decode_frame(&attached(C, None).to_string()) else { panic!("C's Attached") };
    let ev = Event::Attached { attach_seq: c_seq, attached: c, mode: synaps_client::AttachMode::Mirror, reconnect: false };
    let (handled, before, after) = view.update(cx, |v, _| {
        let before = v.model.rail_gen;
        let handled = v.in_pane(P1, |v| v.agent_landing(&ev));
        (handled, before, v.model.rail_gen)
    });
    assert_eq!(handled, Some(false), "ignored");
    assert!(after > before, "the rail built again ({before} -> {after})");
    view.read_with(cx, |v, _| assert_eq!(v.lane.landing_of(c_seq), Some(Landing::Superseded)));
    assert_eq!(wanted(cx, &view, P1), None, "nothing waits on it");
}

/// `agent_shown` (§4.4 step 3): a chat the agent brings on screen is
/// judged as if off screen (its new messages are UNREAD at the next poll)
/// until a human selects its pane. Then it is the user's again: its seq
/// is no longer agent-origin, and its record goes.
#[gpui_kit::test]
fn an_agent_shown_chat_is_off_screen_to_the_read_book_until_its_pane_is_selected(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "d2b2-agent-shown");
    let _c = user_opens_c_in_p1(cx, w, &view, &attaches, &events);
    let b_tab = tab_of(cx, &view, P1, B);
    agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: b_tab }).expect("admitted");
    let b_seq = wanted(cx, &view, P1).expect("P1 waits on B");
    let mut b = attaches.recv_timeout(Duration::from_secs(5)).expect("B's attach");
    b.send(attached(B, None));
    test_waits::feed(cx, w, &view, &events, "B landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    frame(cx, w);
    view.read_with(cx, |v, _| {
        assert!(v.model.read.is_agent_shown(B), "brought in by the agent");
        assert!(v.lane.seqs.contains(&b_seq), "its seq is agent-origin");
    });
    // B on screen in P1, by the agent's account: its news is UNREAD.
    poll(cx, &view, &[(A, 4, 0), (B, 5, 0), (C, 2, 0), (D, 3, 0)]);
    assert!(view.read_with(cx, |v, _| v.model.read.is_unread(B)), "judged as off screen");
    // The user selects P1: B is theirs.
    user(cx, w, &view, |v, _, cx| v.focus_pane(P1, crate::pane::KeysTo::Follow, cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.panes.focused, P1);
        assert!(!v.model.read.is_agent_shown(B), "a human selected its pane");
        assert!(!v.lane.seqs.contains(&b_seq), "no longer agent-origin");
        assert!(!v.lane.sent.iter().any(|r| r.1 == P1), "its record went");
    });
    // A human before the landing: the user back in P0, the agent shows C
    // in P1, the user selects P1 before C lands. Its record holds, so it
    // lands; but its seq is the user's now, and C is not agent-shown.
    user(cx, w, &view, |v, _, cx| v.focus_pane(P0, crate::pane::KeysTo::Follow, cx));
    let c_tab = tab_of(cx, &view, P1, C);
    agent(cx, w, &view, &Verb::TabShow { pane: P1, tab: c_tab }).expect("admitted");
    let c_seq = wanted(cx, &view, P1).expect("P1 waits on C");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    user(cx, w, &view, |v, _, cx| v.focus_pane(P1, crate::pane::KeysTo::Follow, cx));
    assert!(view.read_with(cx, |v, _| !v.lane.seqs.contains(&c_seq)), "selected: no longer agent-origin");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    view.read_with(cx, |v, _| {
        assert_eq!(v.lane.landing_of(c_seq), Some(Landing::Landed), "its record held");
        assert!(!v.model.read.is_agent_shown(C), "the user's: not agent-shown");
    });
}

/// D2a's receipt keeps the latest [`LANDED_MAX`] landings, and a retry
/// sees the current one (§5.5).
#[test]
fn the_landings_kept_are_the_latest() {
    let mut lane = Lane::default();
    for seq in 0..LANDED_MAX as u64 + 3 {
        lane.land(seq, Landing::Landed);
    }
    assert_eq!(lane.landed.len(), LANDED_MAX, "at most LANDED_MAX");
    assert_eq!(lane.landing_of(2), None, "the oldest went");
    assert_eq!(lane.landing_of(3), Some(Landing::Landed), "the latest kept");
    lane.land(3, Landing::Superseded);
    assert_eq!(lane.landing_of(3), Some(Landing::Superseded), "a retry sees the current one");
}

/// The change mark (D-C): each region an agent change touches is marked
/// from the first frame that draws it, for a second of the window's
/// clock, the same at every motion level. Another change restarts it; it
/// ends as a cut; one timer, none once no mark is left; the rail's
/// generation never moves for it.
#[gpui_kit::test]
fn each_agent_change_marks_its_regions_for_a_second_from_their_first_frame(cx: &mut TestAppContext) {
    use crate::mark::{MARK_FOR, Region};
    let (w, view, _client, _a, _b, _events) = super::ui_tests::a_and_b(cx, "d2b2-mark", None);
    let shown = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.marks.shown().collect::<Vec<_>>());
    // The harness's own agent split marked its regions: their second runs
    // out first (its timer draws the frame that ends them).
    frame(cx, w);
    assert!(!shown(cx).is_empty(), "the harness's split, marked");
    cx.executor().advance_clock(MARK_FOR);
    frame(cx, w);
    assert!(view.read_with(cx, |v, _| v.marks.is_empty() && v.marks.due().is_none()), "ended, no timer left");
    for level in [crate::motion::Level::Off, crate::motion::Level::Reduced, crate::motion::Level::Full] {
        crate::split_motion_tests::level(cx, level);
        frame(cx, w);
        assert!(shown(cx).is_empty(), "{level:?}: no mark before any change");
        // The turn's own frame is the first (gpui's test flush draws a
        // window its update dirtied): the mark starts there. Armed and not
        // drawn yet, it doesn't count: `mark::tests`.
        agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Top }).expect("admitted");
        let t0 = cx.executor().now();
        assert_eq!(shown(cx), vec![Region::Pane(P1)], "{level:?}: P1 marked from its turn's frame, nothing else");
        view.read_with(cx, |v, _| {
            let l = crate::layout::effective(&v.layout_in(1.));
            let rect = |id| l.panes.iter().find(|q| q.id == id).map(|q| q.rect);
            let window = (v.width, v.height, crate::chrome::top_h(v.top_short));
            assert_eq!(crate::mark::region_at(&l, window, Region::Pane(P1)).map(|a| a.0), rect(P1), "{level:?}: drawn at P1's own");
            assert_ne!(rect(P1), rect(P0));
        });
        frame(cx, w);
        assert_eq!(shown(cx), vec![Region::Pane(P1)], "{level:?}: a later frame keeps it");
        assert_eq!(view.read_with(cx, |v, _| v.marks.due()), Some(t0 + MARK_FOR), "{level:?}: one timer, for its end");
        let rail = view.read_with(cx, |v, _| v.model.rail_gen);
        cx.executor().advance_clock(MARK_FOR / 2);
        agent(cx, w, &view, &Verb::ScrollTo { pane: P1, to: To::Bottom }).expect("admitted");
        frame(cx, w);
        let t1 = cx.executor().now();
        assert_eq!(view.read_with(cx, |v, _| v.marks.due()), Some(t1 + MARK_FOR), "{level:?}: restarted");
        cx.executor().advance_clock(MARK_FOR - std::time::Duration::from_millis(1));
        frame(cx, w);
        assert_eq!(shown(cx), vec![Region::Pane(P1)], "{level:?}: still drawn");
        cx.executor().advance_clock(std::time::Duration::from_millis(1));
        frame(cx, w);
        assert!(shown(cx).is_empty(), "{level:?}: ended as a cut, a second after its first frame");
        assert!(view.read_with(cx, |v, _| v.marks.due().is_none() && v.marks.is_empty()), "{level:?}: no timer left");
        assert_eq!(view.read_with(cx, |v, _| v.model.rail_gen), rail, "{level:?}: no generation moved for it");
    }
    // A side: the rail closed marks the rail and every pane it moves.
    crate::split_motion_tests::open_wide(cx, w, &view);
    agent(cx, w, &view, &Verb::PanelSet { rail: Some(false), right: None }).expect("admitted");
    frame(cx, w);
    let marked = shown(cx);
    assert!(marked.contains(&Region::Rail), "the rail: {marked:?}");
    assert!(marked.contains(&Region::Pane(P0)) && marked.contains(&Region::Pane(P1)), "the panes it moved: {marked:?}");
}
