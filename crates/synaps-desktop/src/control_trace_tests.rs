//! app-control family 2: the differential's trace (DESIGN v4.1 §6,
//! "Effects and input, segmented differential"): user events interleaved
//! with random D2 verbs, seeded. User events: pointer moves anywhere in
//! the window, text typed where the keys are, clicks, drags and the wheel anywhere
//! (each a selection of the user's: the trace's segments). Verbs: each of the
//! eight, at random panes, tabs, sides and destinations; each attach the
//! daemon answers as the chat its frame asked for, before the next event,
//! and waited on to its own landing (Shady #238 B1: never an older store
//! on that chat).
//!
//! After every agent step and every agent-origin landing (each `Landed`,
//! its store holding its chat at its seq; a trace lands at least one), as
//! the oracle (`oracle_tests`) checks them: the user's `D` (focused pane, its tab,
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

/// An attach waiting at the daemon: the store whose last attach it is,
/// its seq, and the chat it asked for (none: a create's, the user's, whose
/// chat comes with its answer); an agent's (`Lane::sent`) its pane.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    store: crate::live::LiveId,
    seq: u64,
    chat: Option<String>,
    agent: Option<PaneId>,
}

/// Every attach that hasn't landed: each store whose last attach
/// (`wanted`) isn't the one it holds, oldest store first. Every agent
/// attach still at the daemon is one, for the chat its own tab is for:
/// its record holds.
fn asked(v: &AppView) -> Vec<Asked> {
    let all: Vec<Asked> = v
        .model
        .lives
        .ids()
        .into_iter()
        .filter_map(|store| {
            let l = &v.model.lives[store];
            let seq = l.wanted?;
            let landed = l.active.as_ref().is_some_and(|a| a.attach_seq == seq);
            let agent = v.lane.sent.iter().find(|r| r.0 == seq).map(|r| r.1);
            (!landed).then(|| Asked { store, seq, chat: l.wanted_session.clone(), agent })
        })
        .collect();
    for &(seq, ..) in &v.lane.sent {
        let a = all.iter().find(|a| a.seq == seq);
        let holds = a.is_some_and(|a| a.chat.is_some() && sent(v, seq) == Some((a.store, a.chat.clone().unwrap_or_default())));
        assert!(holds, "agent attach {seq}: its record holds ({all:?})");
    }
    all
}

/// Every attach at the daemon now, each answered with the chat its own
/// frame asked for (a create: a new chat, named by its seq) and waited on
/// to its own end: an agent's `Landed` for its seq (`Lane::landed`), and
/// its store holding that chat at that seq. Another store on the chat
/// never ends it. An attach no store waits on (superseded: none in these
/// traces) fails the run. The daemon's ends kept; the agent's landings,
/// in the order answered.
fn land_all(
    cx: &mut TestAppContext,
    w: gpui_kit::AnyWindowHandle,
    view: &gpui_kit::Entity<AppView>,
    attaches: &mpsc::Receiver<Conn>,
    events: &async_channel::Receiver<synaps_client::Event>,
    kept: &mut Vec<Conn>,
) -> Vec<Asked> {
    let mut landed = Vec::new();
    loop {
        let waiting = view.read_with(cx, |v, _| asked(v));
        // Each waits for its own; once none does, one more look for any.
        let within = if waiting.is_empty() { Duration::from_millis(150) } else { Duration::from_secs(5) };
        let Ok(mut c) = attaches.recv_timeout(within) else {
            assert_eq!(waiting, vec![], "attaches asked for that never reached the daemon");
            return landed;
        };
        let chat = c.asked["session_id"].as_str().map(str::to_string);
        let a = waiting.into_iter().find(|a| a.chat == chat).unwrap_or_else(|| panic!("an attach of {chat:?} that no store waits on"));
        let given = chat.unwrap_or_else(|| format!("20261121-030000-{:04x}", a.seq));
        c.send(attached(&given, None));
        kept.push(c);
        let end = a.clone();
        test_waits::feed(cx, w, view, events, "the attach's own landing", move |v| match end.agent {
            Some(_) => v.lane.landing_of(end.seq).is_some(),
            None => v
                .model
                .lives
                .get(end.store)
                .is_none_or(|l| l.wanted != Some(end.seq) || l.active.as_ref().is_some_and(|x| x.attach_seq == end.seq)),
        });
        if a.agent.is_some() {
            assert_eq!(view.read_with(cx, |v, _| v.lane.landing_of(a.seq)), Some(Landing::Landed), "{a:?}: the agent's attach landed");
            landed.push(a.clone());
        }
        assert_eq!(holds(cx, view, a.store), Some((given, a.seq)), "{a:?}: its store holds its chat, at its attach");
    }
}

/// `steps` of seed `seed`'s trace; `lands`: it must land an agent's
/// attach (Shady #238 B1: counted, never taken on trust).
fn trace(cx: &mut TestAppContext, seed: u64, steps: usize, lands: bool) {
    // The socket's name: each trace its own (seed 1 runs at 60 and 100).
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_and_more(cx, &format!("f2-trace-{seed}-{steps}"));
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            let h = v.panes.cur.composer.read(cx).focus_handle(cx);
            window.focus(&h, cx);
        })
    })
    .expect("the window");
    frame(cx, w);
    let mut d = Dice(seed);
    let (mut kept, mut admitted, mut refused, mut landed) = (Vec::new(), 0, 0, 0);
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
                let refills = crate::app::KEPT_REFILLED.with(std::cell::Cell::get);
                match agent(cx, w, &view, &verb) {
                    Ok(_) => {
                        admitted += 1;
                        assert_eq!(users(cx, w, &view), before, "seed {seed} step {step}: {verb:?}, after the step");
                        landed += land_all(cx, w, &view, &attaches, &events, &mut kept).len();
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
                // No frame of the agent's step (its commit, its landing and
                // their frames) drew a kept view filled from above: none
                // needed `keep_anchor` to undo it (Shady #242).
                assert_eq!(
                    crate::app::KEPT_REFILLED.with(std::cell::Cell::get),
                    refills,
                    "seed {seed} step {step}: {verb:?}: a frame drew a kept view filled from above"
                );
            }
        }
        cx.executor().advance_clock(Duration::from_millis(d.below(1200)));
        frame(cx, w);
    }
    assert!(
        admitted > 0 && refused > 0 && (landed > 0 || !lands),
        "seed {seed}: both ways{}, {admitted} admitted, {refused} refused, {landed} landed",
        if lands { " and a landing" } else { "" }
    );
    rows_then_the_wheel(cx, w, &view, seed);
}

/// The user's pane after the trace (Shady #238 r2, I4): rows that arrive
/// in its chat leave its anchor as it was (following: they're followed;
/// at a top row: it holds, not following), and the user's own wheel to
/// the end follows the tail. A pane showing no chat has neither.
fn rows_then_the_wheel(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, view: &gpui_kit::Entity<AppView>, seed: u64) {
    let at = view.read_with(cx, |v, _| {
        let chat = v.model.tabs.current().is_some_and(|t| t.kind == crate::tabs::Kind::Session);
        v.model.lives[v.panes.cur.live].active.as_ref().filter(|_| chat).map(|a| (a.attach_seq, a.session_id.clone()))
    });
    let Some((seq, chat)) = at else {
        eprintln!("seed {seed}: the user's pane shows no chat at the end: no rows, no wheel");
        return;
    };
    let rest = |cx: &mut TestAppContext| {
        for _ in 0..30 {
            view.update(cx, |v, cx| {
                v.fx.set_clock(v.fx.clock() + Duration::from_millis(16));
                cx.notify();
            });
            frame(cx, w);
        }
    };
    let anchor = |cx: &mut TestAppContext| super::oracle_tests::d(cx, w, view).anchor;
    rest(cx);
    let before = anchor(cx);
    let n0 = view.read_with(cx, |v, _| v.panes.cur.list.item_count());
    view.update(cx, |v, cx| {
        let batch = (0..3)
            .map(|k| {
                let e = serde_json::json!({"ev": "system_notice", "text": format!("seed {seed}: a row after the trace, {k}")});
                let ev = synaps_client::protocol::decode_event(&e).expect("a notice");
                synaps_client::Event::session(seq, chat.clone(), 0, ev, std::sync::Arc::new(e))
            })
            .collect();
        v.apply_batch(batch, cx);
    });
    rest(cx);
    assert!(view.read_with(cx, |v, _| v.panes.cur.list.item_count()) > n0, "seed {seed}: the rows arrived");
    assert_eq!(anchor(cx), before, "seed {seed}: the rows that came after the trace left the user's anchor");
    for _ in 0..200 {
        if view.read_with(cx, |v, _| v.panes.cur.list.is_following_tail()) {
            return;
        }
        let at = view.read_with(cx, |v, _| v.panes.cur.list.viewport_bounds().center());
        let mut vcx = VisualTestContext::from_window(w, cx);
        vcx.simulate_mouse_move(at, None, Modifiers::none());
        vcx.simulate_event(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., -3.)), ..Default::default() });
        rest(cx);
    }
    panic!("seed {seed}: the user's wheel to the end never followed the tail: {:?}", anchor(cx));
}

const SEED_1: u64 = 0x9e37_79b9_7f4a_7c15;

#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_1(cx: &mut TestAppContext) {
    trace(cx, SEED_1, 60, true);
}

/// The trace of refusals: its user's click focuses P1 early and its dice
/// aim each attach there (refused: the focused pane), so it lands none in
/// 40, 60 or 100 steps (measured, #238). Its landings are the other
/// seeds' and the two deterministic cases' to show.
#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_2(cx: &mut TestAppContext) {
    trace(cx, 0xd1b5_4a32_d192_ed03, 60, false);
}

#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_3(cx: &mut TestAppContext) {
    trace(cx, 0x2545_f491_4f6c_dd1d, 60, true);
}

/// Found by seed 1 run longer (#238): at step 62 the agent's `pane.close`
/// of P0 grows the user's P1 until its list's end is in view, and GPUI's
/// list, finding its end in view after a layout, follows its tail again
/// (`ListState`'s layout: "check whether the current scroll position has
/// returned to the bottom"). P1's anchor went from `Top(1)` to `Tail`
/// though the user never scrolled, and its next rows would have scrolled
/// it. I4 has no allowance for it (Shady #238 r2): the desk keeps the
/// anchor through an agent's layout change (`crate::app::keep_anchor`),
/// and after the trace, rows that arrive leave it and the user's own
/// wheel to the end follows ([`rows_then_the_wheel`]).
#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_anchor_when_an_agents_close_brings_its_end_into_view(cx: &mut TestAppContext) {
    trace(cx, SEED_1, 100, true);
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
    let landed = land_all(cx, w, &view, &attaches, &events, &mut kept);
    assert_eq!(landed, [Asked { store, seq, chat: Some(C.into()), agent: Some(super::ui_tests::P1) }], "one landing, C's in P1");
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
        asked.push((store, seq, chat, pane));
    }
    assert_ne!(asked[0].0, asked[1].0, "two stores");
    let mut kept = Vec::new();
    let mut landed = land_all(cx, w, &view, &attaches, &events, &mut kept);
    landed.sort_by_key(|a| a.seq);
    let want: Vec<Asked> =
        asked.iter().map(|&(store, seq, chat, pane)| Asked { store, seq, chat: Some(chat.into()), agent: Some(pane) }).collect();
    assert_eq!(landed, want, "two landings, each its own");
    for (store, seq, chat, _) in asked {
        assert_eq!(view.read_with(cx, |v, _| v.lane.landing_of(seq)), Some(Landing::Landed), "{chat}'s attach landed as the agent's");
        assert_eq!(holds(cx, &view, store), Some((chat.to_string(), seq)), "its store holds {chat}, at its attach");
    }
}
