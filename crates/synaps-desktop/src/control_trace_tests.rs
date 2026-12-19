//! app-control family 2: the differential's trace (DESIGN v4.1 §6,
//! "Effects and input, segmented differential"): user events interleaved
//! with random D2 verbs, seeded. User events: pointer moves anywhere in
//! the window, text typed where the keys are, clicks, drags and the wheel anywhere
//! (each a selection of the user's: the trace's segments). Verbs: each of the
//! eight, at random panes, tabs, sides and destinations; an attach the
//! daemon answers before the next event.
//!
//! After every agent step and every agent-origin landing, as the oracle
//! (`oracle_tests`) checks them: the user's `D` (focused pane, its tab,
//! what has the keys, its scroll anchor), the read book and the fold are
//! unchanged, the composer keeps what the user typed, and nothing moved
//! that the plan didn't list. A refused step changes nothing (`rev`).

use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::{
    AppContext as _, Focusable as _, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
};

use super::nav_tests::{C, a_and_b_and_more};
use super::ui_tests::agent;
use super::*;
use crate::split_motion_tests::{Conn, attached, frame};
use crate::test_waits;

const P2: PaneId = PaneId::nth(2);
const D_: &str = "20261121-020000-dddd";

/// xorshift64*: the trace's own dice, the same for a seed everywhere.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A verb at random, of the window as it is now.
fn verb(d: &mut Dice, v: &AppView) -> Verb {
    let panes: Vec<PaneId> = v.panes.iter().map(|p| p.id).collect();
    let pane = panes[d.below(panes.len() as u64) as usize];
    let tabs: Vec<u64> = v.panes.get(pane).map(|p| v.tabs_of(p).iter().map(|t| t.id).collect()).unwrap_or_default();
    let tab = tabs.get(d.below(tabs.len().max(1) as u64) as usize).copied().unwrap_or(0);
    match d.below(8) {
        0 => Verb::PaneSplit { pane, side: [None, Some(crate::split::Side::Right), Some(crate::split::Side::Down)][d.below(3) as usize] },
        1 => Verb::PaneClose { pane: if panes.contains(&P2) { P2 } else { pane } },
        2 => Verb::PanelSet {
            rail: [None, Some(true), Some(false)][d.below(3) as usize],
            right: [None, Some(true), Some(false)][d.below(3) as usize],
        },
        3 => Verb::ScrollTo { pane, to: if d.below(2) == 0 { To::Top } else { To::Bottom } },
        4 => Verb::SessionOpen { session: [C, D_][d.below(2) as usize].into(), pane },
        5 => Verb::TabShow { pane, tab },
        6 => Verb::TabClose { pane, tab },
        _ => Verb::ViewOpen { kind: [crate::tabs::Kind::Settings, crate::tabs::Kind::Usage][d.below(2) as usize], pane },
    }
}

/// The user's turn as it stands: D, the read book and the fold (the
/// oracle's), and the draft.
fn users(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, view: &gpui_kit::Entity<AppView>) -> (super::oracle_tests::D, String) {
    let draft = view.read_with(cx, |v, cx| v.panes.cur.composer.read(cx).value().to_string());
    (super::oracle_tests::d(cx, w, view), draft)
}

/// Every attach at the daemon now, answered as the store that asked
/// wants, and landed; the daemon's ends kept.
fn land_all(
    cx: &mut TestAppContext,
    w: gpui_kit::AnyWindowHandle,
    view: &gpui_kit::Entity<AppView>,
    attaches: &mpsc::Receiver<Conn>,
    events: &async_channel::Receiver<synaps_client::Event>,
    kept: &mut Vec<Conn>,
) -> usize {
    let mut n = 0;
    while let Ok(mut c) = attaches.recv_timeout(Duration::from_millis(150)) {
        let want = view.read_with(cx, |v, _| v.model.lives.ids().iter().find_map(|&l| v.model.lives[l].wanted_session.clone()));
        if let Some(chat) = want {
            c.send(attached(&chat, None));
            test_waits::feed(cx, w, view, events, "an agent's landing", move |v| {
                v.model.lives.ids().iter().any(|&l| v.model.lives[l].is_active(&chat))
            });
        }
        kept.push(c);
        n += 1;
    }
    n
}

fn trace(cx: &mut TestAppContext, seed: u64, steps: usize) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, &format!("f2-trace-{seed}"));
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let h = v.panes.cur.composer.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        })
    })
    .expect("the window");
    frame(cx, w);
    let mut d = Dice(seed);
    let (mut kept, mut admitted, mut refused) = (Vec::new(), 0, 0);
    for step in 0..steps {
        let roll = d.below(7);
        let mut anywhere = || point(px(d.below(1600) as f32), px(d.below(900) as f32));
        match roll {
            // The pointer moves somewhere in the window.
            0 => VisualTestContext::from_window(w, cx).simulate_mouse_move(anywhere(), None, Modifiers::none()),
            // The user types where the keys are.
            1 => VisualTestContext::from_window(w, cx).simulate_input("x"),
            // A click anywhere: a selection of the user's, a button, a row.
            2 => VisualTestContext::from_window(w, cx).simulate_click(anywhere(), Modifiers::none()),
            // A drag: down, a move held, up somewhere else.
            3 => {
                let (from, to) = (anywhere(), anywhere());
                let mut vcx = VisualTestContext::from_window(w, cx);
                vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
                vcx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
                vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            }
            // The wheel, three lines up or down, wherever the pointer is.
            4 => {
                let (at, by) = (anywhere(), if d.below(2) == 0 { 3. } else { -3. });
                let ev = ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., by)), ..Default::default() };
                VisualTestContext::from_window(w, cx).simulate_event(ev);
            }
            _ => {
                let verb = view.read_with(cx, |v, _| verb(&mut d, v));
                let (before, rev) = (users(cx, w, &view), view.read_with(cx, |v, _| v.rev()));
                match agent(cx, w, &view, &verb) {
                    Ok(_) => {
                        admitted += 1;
                        assert_eq!(users(cx, w, &view), before, "seed {seed} step {step}: {verb:?}, after the step");
                        land_all(cx, w, &view, &attaches, &events, &mut kept);
                        frame(cx, w);
                        assert_eq!(users(cx, w, &view), before, "seed {seed} step {step}: {verb:?}, after its landing and frame");
                        let unplanned = view.read_with(cx, |v, _| v.aims.unplanned.clone());
                        assert_eq!(unplanned, vec![], "seed {seed} step {step}: {verb:?} moved what its plan didn't list");
                    }
                    Err(e) => {
                        refused += 1;
                        assert_eq!(
                            view.read_with(cx, |v, _| v.rev()),
                            rev,
                            "seed {seed} step {step}: {verb:?} refused ({e:?}), and changed"
                        );
                        assert_eq!(users(cx, w, &view), before, "seed {seed} step {step}: {verb:?} refused, and the user's turn changed");
                    }
                }
            }
        }
        cx.executor().advance_clock(Duration::from_millis(d.below(1200)));
        frame(cx, w);
    }
    assert!(admitted > 0 && refused > 0, "seed {seed}: both ways, {admitted} admitted, {refused} refused");
}

#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_1(cx: &mut TestAppContext) {
    trace(cx, 0x9e37_79b9_7f4a_7c15, 40);
}

#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_2(cx: &mut TestAppContext) {
    trace(cx, 0xd1b5_4a32_d192_ed03, 40);
}

#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_3(cx: &mut TestAppContext) {
    trace(cx, 0x2545_f491_4f6c_dd1d, 40);
}

/// The store waiting on attach `seq` and the chat its own tab is for, if
/// that attach is an agent's still at the daemon (`Lane::sent`).
fn sent(v: &AppView, seq: u64) -> Option<(crate::live::LiveId, String)> {
    let &(_, pane, tab) = v.lane.sent.iter().find(|r| r.0 == seq)?;
    let p = v.panes.get(pane)?;
    let chat = v.tabs_of(p).iter().find(|t| Some(t.id) == tab)?.session.clone()?;
    Some((p.live, chat))
}

/// What store `store` holds now: its chat and the attach it came by.
fn holds(cx: &mut TestAppContext, view: &gpui_kit::Entity<AppView>, store: crate::live::LiveId) -> Option<(String, u64)> {
    view.read_with(cx, |v, _| v.model.lives[store].active.as_ref().map(|a| (a.session_id.clone(), a.attach_seq)))
}

/// Shady #238 B1: A is active in P0 already (its store keeps wanting A
/// after it landed) when the agent opens C in P1. The harness answers C's
/// attach as C, and it lands as the agent's own: `Landed` for its seq,
/// P1's store holding C at that seq. An answer of A, or a wait that any
/// store on A ends, is done before anything lands.
#[gpui_kit::test]
fn the_harness_lands_the_chat_an_attach_asked_for_never_one_active_already(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "f2-lands-c");
    let store = view.read_with(cx, |v, _| v.panes.get(super::ui_tests::P1).expect("P1").live);
    assert!(view.read_with(cx, |v, _| v.model.lives.on(crate::split_motion_tests::A).is_some()), "A is active already");
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: super::ui_tests::P1 }).expect("admitted");
    let seq = view.read_with(cx, |v, _| v.model.lives[store].wanted).expect("P1's store waits on an attach");
    assert_eq!(view.read_with(cx, |v, _| sent(v, seq)), Some((store, C.to_string())), "the agent's, for C in P1");
    let mut kept = Vec::new();
    land_all(cx, w, &view, &attaches, &events, &mut kept);
    assert_eq!(view.read_with(cx, |v, _| v.lane.landing_of(seq)), Some(Landing::Landed), "C's attach landed as the agent's");
    assert_eq!(holds(cx, &view, store), Some((C.to_string(), seq)), "P1's store holds C, at C's attach");
}

/// Shady #238 B1: two agent attaches at the daemon at once (C in P1, D in
/// the agent's new P2), both while A is active: each is answered as the
/// chat it asked for, and each lands in its own store at its own seq.
#[gpui_kit::test]
fn the_harness_lands_each_of_two_pending_attaches_as_its_own(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, "f2-lands-two");
    let split = Verb::PaneSplit { pane: super::ui_tests::P1, side: Some(crate::split::Side::Right) };
    let p2 = agent(cx, w, &view, &split).expect("admitted").pane.expect("its new pane");
    frame(cx, w);
    let mut asked = Vec::new();
    for (pane, chat) in [(super::ui_tests::P1, C), (p2, D_)] {
        agent(cx, w, &view, &Verb::SessionOpen { session: chat.into(), pane }).expect("admitted");
        let store = view.read_with(cx, |v, _| v.panes.get(pane).expect("its pane").live);
        let seq = view.read_with(cx, |v, _| v.model.lives[store].wanted).expect("its store waits on an attach");
        assert_eq!(view.read_with(cx, |v, _| sent(v, seq)), Some((store, chat.to_string())), "the agent's, for {chat}");
        asked.push((store, seq, chat));
    }
    assert_ne!(asked[0].0, asked[1].0, "two stores");
    let mut kept = Vec::new();
    land_all(cx, w, &view, &attaches, &events, &mut kept);
    for (store, seq, chat) in asked {
        assert_eq!(view.read_with(cx, |v, _| v.lane.landing_of(seq)), Some(Landing::Landed), "{chat}'s attach landed as the agent's");
        assert_eq!(holds(cx, &view, store), Some((chat.to_string(), seq)), "its store holds {chat}, at its attach");
    }
}
