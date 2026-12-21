//! app-control family 2: the differential's trace (DESIGN v4.1 §6,
//! "Effects and input, segmented differential"): user events interleaved
//! with random D2 verbs, seeded. User events: pointer moves anywhere in
//! the window, text typed where the keys are, clicks, drags and the wheel anywhere
//! (each a selection of the user's: the trace's segments). Verbs: each of the
//! nine forms (the eight verbs, `session.open` both with `--pane` and with
//! `--split`: Shady #238 R1, d2-remaining 3e), at random panes, tabs,
//! sides and destinations; each attach the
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
use super::oracle_tests::Coverage;
use super::ui_tests::agent;
use super::*;
use crate::split_motion_tests::{Conn, attached, frame};
use crate::test_waits;

const P2: PaneId = PaneId::nth(2);
const D_: &str = "20261121-020000-dddd";

/// xorshift64*: the trace's own dice, the same for a seed everywhere.
pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The forms a trace draws its verbs from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Forms {
    /// The eight verbs as #238's seeds drew them, `session.open --pane`
    /// alone: those seeds' traces step for step, and what each found
    /// (seed 1's anchor at step 62) found again.
    Eight,
    /// All nine ([`super::oracle_tests::forms`]): the eight and
    /// `session.open --split` (d2-remaining 3e).
    Nine,
}

/// What a trace must have shown by its end, besides every step's own
/// checks and both ways (an agent's step admitted, one refused): each
/// apart from the forms it draws ([`Forms`]), so a kept finding runs on
/// to its own failure (Shady #258 R1).
#[derive(Clone, Copy, Debug)]
struct Must {
    /// An agent's attach landed (Shady #238 B1: counted, never taken on
    /// trust).
    land: bool,
    /// `session.open --split` admitted and refused, each at least once
    /// (3e): a trace of [`Forms::Nine`] that stands for its coverage.
    split: bool,
}

/// #238's: a landing, the split not drawn.
const LANDS: Must = Must { land: true, split: false };
/// 3e's coverage: a landing, and the split both ways.
const COVERS: Must = Must { land: true, split: true };
/// A kept finding's, or the trace of refusals': both ways alone.
const STEPS: Must = Must { land: false, split: false };

/// A verb at random, of the window as it is now: each of `forms` alike.
/// [`Forms::Eight`] rolls the dice as #238 did, roll for roll.
pub(super) fn verb(d: &mut Dice, v: &AppView, forms: Forms) -> Verb {
    let panes: Vec<PaneId> = v.panes.iter().map(|p| p.id).collect();
    let pane = panes[d.below(panes.len() as u64) as usize];
    let tabs: Vec<u64> = v.panes.get(pane).map(|p| v.tabs_of(p).iter().map(|t| t.id).collect()).unwrap_or_default();
    let tab = tabs.get(d.below(tabs.len().max(1) as u64) as usize).copied().unwrap_or(0);
    let sides = [None, Some(crate::split::Side::Right), Some(crate::split::Side::Down)];
    match d.below(if forms == Forms::Nine { 9 } else { 8 }) {
        0 => Verb::PaneSplit { pane, side: sides[d.below(3) as usize] },
        1 => Verb::PaneClose { pane: if panes.contains(&P2) { P2 } else { pane } },
        2 => Verb::PanelSet {
            rail: [None, Some(true), Some(false)][d.below(3) as usize],
            right: [None, Some(true), Some(false)][d.below(3) as usize],
        },
        3 => Verb::ScrollTo { pane, to: if d.below(2) == 0 { To::Top } else { To::Bottom } },
        4 => Verb::SessionOpen { session: [C, D_][d.below(2) as usize].into(), pane },
        5 => Verb::TabShow { pane, tab },
        6 => Verb::TabClose { pane, tab },
        7 => Verb::ViewOpen { kind: [crate::tabs::Kind::Settings, crate::tabs::Kind::Usage][d.below(2) as usize], pane },
        _ => Verb::SessionSplit { session: [C, D_][d.below(2) as usize].into(), pane, side: sides[d.below(3) as usize] },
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
pub(super) struct Asked {
    pub(super) store: crate::live::LiveId,
    pub(super) seq: u64,
    pub(super) chat: Option<String>,
    pub(super) agent: Option<PaneId>,
}

/// Every attach that hasn't landed: each store whose last attach
/// (`wanted`) isn't the one it holds, oldest store first. Every agent
/// attach still at the daemon is one, for the chat its own tab is for:
/// its record holds.
pub(super) fn asked(v: &AppView) -> Vec<Asked> {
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

/// `steps` of seed `seed`'s trace, its verbs of `forms`, ending with what
/// it `must` have shown. What each form came to is said.
fn trace(cx: &mut TestAppContext, seed: u64, steps: usize, must: Must, forms: Forms) -> Vec<usize> {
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
    let mut seen = Coverage::default();
    // The steps G1's rows rule alone refused (`Lane::rows_turned`).
    let mut turned = Vec::new();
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
                let verb = view.read_with(cx, |v, _| verb(&mut d, v, forms));
                let (before, rev) = (users(cx, w, &view), view.read_with(cx, |v, _| v.rev()));
                let refills = crate::app::KEPT_REFILLED.with(std::cell::Cell::get);
                let rows_turned = view.read_with(cx, |v, _| v.lane.rows_turned);
                let got = agent(cx, w, &view, &verb);
                if view.read_with(cx, |v, _| v.lane.rows_turned) > rows_turned {
                    turned.push(step);
                }
                seen.saw(&verb, got.is_ok());
                match got {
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
        admitted > 0 && refused > 0 && (landed > 0 || !must.land),
        "seed {seed}: both ways{}, {admitted} admitted, {refused} refused, {landed} landed",
        if must.land { " and a landing" } else { "" }
    );
    let said: Vec<String> = super::oracle_tests::forms()
        .into_iter()
        .map(|f| format!("{}{} {}/{}", f.0, if f.1 { " --split" } else { "" }, seen.count(f, true), seen.count(f, false)))
        .collect();
    eprintln!(
        "seed {seed:#x}, {steps} steps: {admitted} admitted, {refused} refused, {landed} landed; each form admitted/refused: {}; \
         G1's rows rule turned {} (steps {turned:?})",
        said.join(", "),
        turned.len()
    );
    let split = ("session.open", true);
    if must.split {
        assert!(
            seen.count(split, true) > 0 && seen.count(split, false) > 0,
            "seed {seed:#x}: session.open --split both ways: {} admitted, {} refused",
            seen.count(split, true),
            seen.count(split, false)
        );
    }
    rows_then_the_wheel(cx, w, &view, seed);
    turned
}

/// The user's pane after the trace (Shady #238 r2, I4): rows that arrive
/// in its chat leave its anchor as it was (following: they're followed;
/// at a top row: it holds, not following), and the user's own wheel to
/// the end follows the tail. A pane showing no chat has neither.
fn rows_then_the_wheel(cx: &mut TestAppContext, w: gpui_kit::AnyWindowHandle, view: &gpui_kit::Entity<AppView>, seed: u64) {
    let at = view.read_with(cx, |v, _| {
        let chat = v.model.tabs.visible().is_some_and(|t| t.kind == crate::tabs::Kind::Session);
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
    trace(cx, SEED_1, 60, LANDS, Forms::Eight);
}

/// The trace of refusals: its user's click focuses P1 early and its dice
/// aim each attach there (refused: the focused pane), so it lands none in
/// 40, 60 or 100 steps (measured, #238). Its landings are the other
/// seeds' and the two deterministic cases' to show.
#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_2(cx: &mut TestAppContext) {
    trace(cx, 0xd1b5_4a32_d192_ed03, 60, STEPS, Forms::Eight);
}

#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_turn_through_every_agent_step_3(cx: &mut TestAppContext) {
    trace(cx, 0x2545_f491_4f6c_dd1d, 60, LANDS, Forms::Eight);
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
///
/// Under G1's rows rule (I4, option B) step 62's close is refused
/// `not_allowed: focused_pane`, its only step the rule turns (checked):
/// the user's keys are in P1's list there (a focused element in a row, the
/// one the close's first frame once left unpainted: `control_anchor_tests`'
/// `close_keeps_the_anchor`), and the close would grow P1. From step 62 on
/// the trace runs another way, every step's checks and the wheel after as
/// before, but no close grows P1. #238's case is pinned directly instead,
/// both ways (`control_anchor_tests`): with the composer's keys the close
/// is admitted and the anchor kept; with a row's, it's refused and nothing
/// moves.
#[gpui_kit::test]
fn a_seeded_trace_keeps_the_users_anchor_when_an_agents_close_brings_its_end_into_view(cx: &mut TestAppContext) {
    let turned = trace(cx, SEED_1, 100, LANDS, Forms::Eight);
    assert_eq!(turned, [62], "the steps G1's rows rule turned: step 62's close of P0, P1's row holding the keys");
}

/// d2-remaining 3e: traces of all nine forms ([`Forms::Nine`]), each
/// admitting and refusing `session.open --split` and landing an agent's
/// attach ([`COVERS`]): curated regression examples, not a statistical
/// claim (Shady #258). Their seeds come from an exploratory search,
/// `SEED_1 × k` for k in 1..=32, 60 steps each, run as [`STEPS`] (every
/// step's checks, both ways, and the wheel after; no landing or split
/// required). Author-reported, one local run: 28 passed; k = 1 never ran
/// (it is seed 1's own 60 steps, whose socket name the old test holds);
/// k = 22, 17 and 28 failed, kept below, each with what it found (k = 17
/// and 28 ignored; k = 22 closed by G1's rows rule). Of the 28, these
/// three are k = 25, 29 and 9, chosen as landing and admitting and
/// refusing the split (admitted/refused: `--split` 3/1 with 2 landed, 2/1
/// with 2 landed, 2/2 with 1 landed). Under G1's rows rule (I4, option
/// B), k = 29 is `--split` 1/2 with 1 landed, still both ways and a
/// landing: the rule refuses two of its steps, plans that would resize the
/// focused pane while the user's keys are in its rows, and the trace runs
/// another way from the first (CI, spike run 50726960045). k = 25 and 9
/// are as they were.
#[gpui_kit::test]
fn a_seeded_trace_of_all_nine_forms_keeps_the_users_turn_1(cx: &mut TestAppContext) {
    trace(cx, 0x736a_e31d_6e46_1e0d, 60, COVERS, Forms::Nine);
}

/// k = 29: under G1's rows rule, `--split` 1/2 with 1 landed (above).
#[gpui_kit::test]
fn a_seeded_trace_of_all_nine_forms_keeps_the_users_turn_2(cx: &mut TestAppContext) {
    trace(cx, 0xec48_ca03_6b70_0e61, 60, COVERS, Forms::Nine);
}

#[gpui_kit::test]
fn a_seeded_trace_of_all_nine_forms_keeps_the_users_turn_3(cx: &mut TestAppContext) {
    trace(cx, 0x8ff3_4785_799e_5cbd, 60, COVERS, Forms::Nine);
}

/// Found by 3e's search (k = 22), closed by G1's rows rule (I4): at step
/// 17 the user's drag, from P0's list out to the right panel, gives the
/// keys to the text view of P0's transcript row 2. At step 21 the agent's
/// `session.open --split` of P0 (down) would halve P0's height (675 to
/// 265 px); its list follows its tail (top item 1 to item 3), so row 2
/// would no longer be drawn, and the window's focus lost (`AppView`'s
/// `on_focus_lost`) would hand the keys to the root. No side holds them
/// (`focus_in` read from the drawn tree says `[false, false]`), so G1's
/// side rule doesn't apply; the rows rule does: the keys are in P0's
/// list, and the plan resizes P0, so it is refused `not_allowed:
/// focused_pane`, D as it was. Main's own plain `pane.split` did the
/// same ([`an_agents_plain_split_that_shrinks_the_focused_pane_keeps_the_keys_in_its_transcript`]).
#[gpui_kit::test]
fn an_agents_split_that_shrinks_the_focused_pane_keeps_the_keys_in_its_transcript(cx: &mut TestAppContext) {
    trace(cx, 0x98c4_75f0_f066_a9ce, 60, STEPS, Forms::Nine);
}

/// The same finding by main's own dice, before `session.open --split`
/// (the eight forms; #258's red): at step 15 a drag from P0's list gives
/// the keys to P0's transcript row 3; at step 17 the agent's plain
/// `pane.split` of P0 (down) would shrink P0 and leave the row undrawn;
/// G1's rows rule refuses it.
#[gpui_kit::test]
fn an_agents_plain_split_that_shrinks_the_focused_pane_keeps_the_keys_in_its_transcript(cx: &mut TestAppContext) {
    trace(cx, 0xec48_ca03_6b70_0e61, 60, STEPS, Forms::Eight);
}

/// Found by 3e's search (k = 17), the harness's own limit: two of the
/// user's clicks on a saved chat's row resume it twice (attaches 3 and
/// 4, each a create with `continue_session`, no chat named); the client
/// supersedes 3 by 4. [`land_all`] matches an attach by the chat it
/// asked for, so it answers 3's connection as 4, the client detaches 3
/// ("detached while the session was being created"), and the wait for
/// 4's landing never ends. A superseded attach is outside the harness
/// (its doc says so); the desk did as it should.
#[gpui_kit::test]
#[ignore = "harness limit (3e): a user's resume superseded by the next is answered as the next; land_all never lands it"]
fn a_users_resume_superseded_by_the_next_lands_the_next(cx: &mut TestAppContext) {
    trace(cx, 0x81af_1551_73f2_3d65, 60, STEPS, Forms::Nine);
}

/// Found by 3e's search (k = 28): every step holds, and after the trace
/// the harness's wheel over P0's list never moved it. A harness bug, not
/// the desk's (diagnosed on CI, `spike/diag-k28`): at step 45 the agent's
/// `view.open Settings` in P0 is admitted (the user's P3 focused), step
/// 53's `tab.show` of P0 names the tab already shown, and at step 59 the
/// user's drag focuses P0, still showing Settings. [`rows_then_the_wheel`]
/// asked whether the pane shows a chat by `Tabs::current`, which is the
/// session tab shown last even while a view is on screen, so it wheeled
/// over the Settings view where the list's last viewport had been: no
/// list was drawn there to move. It asks by the visible tab now, and P0
/// shows no chat at the end (no rows, no wheel).
#[gpui_kit::test]
fn after_a_seeded_trace_of_all_nine_forms_the_users_wheel_reaches_the_tail(cx: &mut TestAppContext) {
    trace(cx, 0x4e11_5049_ec25_924c, 60, STEPS, Forms::Nine);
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
