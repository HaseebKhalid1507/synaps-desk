//! app-control family 2: R4-1's trace (DESIGN v4.1 §6, "Effects and
//! input, segmented differential"). B, shown by the user in P1, which
//! isn't focused, is ahead of its baseline. From that state, separately,
//! the agent shows another tab in P1, or closes B's tab:
//! shown beside another and as P1's last (closing P1 is
//! `control_ui_tests`'). B's `seen` and `unread` are unchanged after the
//! step, after B's `Detached` and after any landing; the next poll marks
//! B unread. Again with B's store shared by two panes. Then a human
//! selects B, and ordinary tracking is back: the user's leaving takes
//! B's baseline.

use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use synaps_client::Event;

use super::nav_tests::{C, tab_of};
use super::ui_tests::{P0, P1, a_and_b_with, agent, poll};
use super::*;
use crate::split_motion_tests::{A, B, Conn, attached, frame};
use crate::test_waits;

/// The harness, C listed too; B's transcript length (ahead of its
/// baseline, which the poll left at 1).
fn b_ahead(cx: &mut TestAppContext, name: &str) -> (super::ui_tests::Harness, mpsc::Receiver<Conn>, usize) {
    let (h, attaches) = a_and_b_with(cx, name, attached(B, None), (1600., 900.));
    poll(cx, &h.1, &[(A, 4, 0), (B, 1, 0), (C, 2, 0)]);
    let n = h.1.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).expect("P1").live].transcript.history_len());
    assert!(n > 1, "B is ahead of its baseline: {n}");
    h.1.read_with(cx, |v, _| assert_eq!((v.model.read.seen_of(B), v.panes.focused), (Some((1, false)), P0)));
    (h, attaches, n)
}

/// B's read state is as the poll left it, and not unread.
fn untouched(cx: &mut TestAppContext, view: &Entity<AppView>, when: &str) {
    view.read_with(cx, |v, _| {
        assert_eq!(v.model.read.seen_of(B), Some((1, false)), "{when}: B's baseline");
        assert!(!v.model.read.is_unread(B), "{when}: B not unread yet");
    });
}

/// B's attachment, released: its `Detached`, as the daemon answers one.
fn b_detached(cx: &mut TestAppContext, view: &Entity<AppView>, seq: u64) {
    view.update(cx, |v, cx| {
        v.apply_batch(vec![Event::Detached { attach_seq: seq, session_id: Some(B.into()), reason: "detached".into() }], cx)
    });
}

/// B's attachment in P1 before the step.
fn b_seq(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.model.lives[v.panes.get(P1).expect("P1").live].held).expect("B's attachment")
}

#[gpui_kit::test]
fn the_agent_shows_another_tab_where_b_was_and_bs_read_state_waits_for_the_poll(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, n) = b_ahead(cx, "f2-r41-show");
    let seq = b_seq(cx, &view);
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    untouched(cx, &view, "after the step");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach");
    b_detached(cx, &view, seq);
    untouched(cx, &view, "after B's Detached");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    untouched(cx, &view, "after C's landing");
    poll(cx, &view, &[(A, 4, 0), (B, n, 0), (C, 2, 0)]);
    view.read_with(cx, |v, _| assert!(v.model.read.is_unread(B), "the next poll marks B unread"));
    human_selects_b_then_leaves(cx, w, &view, &attaches, &events, n);
}

#[gpui_kit::test]
fn the_agent_closes_bs_tab_as_the_last_and_bs_read_state_waits_for_the_poll(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches, n) = b_ahead(cx, "f2-r41-last");
    let seq = b_seq(cx, &view);
    let b_tab = tab_of(cx, &view, P1, B);
    agent(cx, w, &view, &Verb::TabClose { pane: P1, tab: b_tab }).expect("admitted");
    frame(cx, w);
    view.read_with(cx, |v, _| assert!(v.panes.get(P1).is_none(), "its last tab: P1 closed"));
    untouched(cx, &view, "after the step");
    b_detached(cx, &view, seq);
    untouched(cx, &view, "after B's Detached");
    poll(cx, &view, &[(A, 4, 0), (B, n, 0), (C, 2, 0)]);
    view.read_with(cx, |v, _| assert!(v.model.read.is_unread(B), "the next poll marks B unread"));
}

#[gpui_kit::test]
fn the_agent_closes_bs_tab_shown_beside_another_and_bs_read_state_waits_for_the_poll(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches, n) = b_ahead(cx, "f2-r41-shown");
    let seq = b_seq(cx, &view);
    // C's tab in P1 too, not shown (the user's, opened behind B's).
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            v.model.tabs.open(C, "c", crate::tabs::Place::New);
            let ix = v.model.tabs.find(B).expect("B's tab");
            let _ = v.model.tabs.focus(ix);
            v.reconcile(None);
        });
        cx.notify();
    });
    frame(cx, w);
    view.read_with(cx, |v, _| assert!(v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)), "B still shown in P1"));
    untouched(cx, &view, "before the step");
    let b_tab = tab_of(cx, &view, P1, B);
    agent(cx, w, &view, &Verb::TabClose { pane: P1, tab: b_tab }).expect("admitted");
    untouched(cx, &view, "after the step");
    let mut c = attaches.recv_timeout(Duration::from_secs(5)).expect("C's attach: P1 shows it now");
    b_detached(cx, &view, seq);
    untouched(cx, &view, "after B's Detached");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    untouched(cx, &view, "after C's landing");
    poll(cx, &view, &[(A, 4, 0), (B, n, 0), (C, 2, 0)]);
    view.read_with(cx, |v, _| assert!(v.model.read.is_unread(B), "the next poll marks B unread"));
}

/// B's store shared by two panes (P1 and P2 both show B, on one store):
/// the agent closes P1. B is still on screen in P2, so nothing detaches,
/// and its read state is as the user's own screen keeps it: unchanged by
/// the step and its frame, and not unread at the next poll.
#[gpui_kit::test]
fn the_agent_closes_one_of_two_panes_sharing_bs_store_and_bs_read_state_stays(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, mut b, _events), attaches, n) = b_ahead(cx, "f2-r41-shared");
    let p2 = agent(cx, w, &view, &Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) }).expect("admitted").pane.expect("P2");
    frame(cx, w);
    view.update(cx, |v, cx| {
        v.in_pane(p2, |v| {
            v.model.tabs.open(B, "b", crate::tabs::Place::Current);
            v.reconcile(None);
        });
        cx.notify();
    });
    frame(cx, w);
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "P2 shows B from P1's store: no attach");
    view.read_with(cx, |v, _| {
        let (l1, l2) = (v.panes.get(P1).expect("P1").live, v.panes.get(p2).expect("P2").live);
        assert_eq!(l1, l2, "one store");
    });
    let book = view.read_with(cx, |v, _| v.model.read.snapshot());
    view.update(cx, |v, _| v.lane.pointer = None);
    agent(cx, w, &view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    frame(cx, w);
    assert_eq!(view.read_with(cx, |v, _| v.model.read.snapshot()), book, "the step and its frame left the read book");
    let _ = b.r.get_ref().set_read_timeout(Some(Duration::from_millis(300)));
    let mut line = String::new();
    let mut detached = false;
    while matches!(std::io::BufRead::read_line(&mut b.r, &mut line), Ok(k) if k > 0) {
        detached |= line.to_ascii_lowercase().contains("\"detach\"");
        line.clear();
    }
    assert!(!detached, "P2 still shows B: nothing detached");
    view.read_with(cx, |v, _| assert!(v.panes.get(p2).is_some_and(|p| v.model.lives[p.live].is_active(B)), "B on screen in P2"));
    poll(cx, &view, &[(A, 4, 0), (B, n, 0), (C, 2, 0)]);
    view.read_with(cx, |v, _| assert!(!v.model.read.is_unread(B), "on screen: not unread"));
}

/// A human selects B (the user's click on B's tab in P1, its gated
/// attach, its landing), then leaves it: the user's leaving takes B's
/// baseline, as ever, and the next poll finds nothing new.
fn human_selects_b_then_leaves(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    attaches: &mpsc::Receiver<Conn>,
    events: &async_channel::Receiver<Event>,
    n: usize,
) {
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            let ix = v.model.tabs.find(B).expect("B's tab");
            let _ = v.model.tabs.focus(ix);
            v.reconcile(None);
        });
        cx.notify();
    });
    let mut b = test_waits::next_attach(cx, w, attaches, "B's attach, the user's");
    b.send(attached(B, None));
    test_waits::feed(cx, w, view, events, "B landed again", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(B)));
    view.update(cx, |v, cx| {
        v.in_pane(P1, |v| {
            let ix = v.model.tabs.find(C).expect("C's tab");
            let _ = v.model.tabs.focus(ix);
            v.reconcile(None);
        });
        cx.notify();
    });
    frame(cx, w);
    let seen = view.read_with(cx, |v, _| v.model.read.seen_of(B)).expect("a baseline");
    assert!(seen.0 >= n, "the user's leaving took B's baseline: {seen:?}");
    poll(cx, view, &[(A, 4, 0), (B, seen.0, 0), (C, 2, 0)]);
    view.read_with(cx, |v, _| assert!(!v.model.read.is_unread(B), "ordinary tracking: nothing new"));
}
