//! App control's trace family 4, the desk's half (DESIGN v4.1 §6:
//! temporal and transport), each call through the lane's door as the
//! relay routes it (`Desk::turn`), every answer as the wire says it:
//! `--if-rev` against the user's changes, structural or not; R3-3's
//! traces; two mutations before a frame; a pane closed and another made;
//! STOP's one turn with every queue full; minimizing and covering, which
//! leave `rev` alone. The relay's half (a duplicate
//! hello, a peer that never reads, ids sharing a prefix) is
//! `synaps-client`'s `control_family1` binary, against the pinned relay;
//! the lane's own (another daemon's lifetime, a relay not reading) is
//! `control::lane::tests`.

use std::time::{Duration, Instant};

use cards_spec::control::frame::EntryState;
use cards_spec::control::{BootTag, Clock, Code, ENTRIES_MAX, Fault, GrantId, RequestId, Why};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, VisualTestContext, WindowVisibility};
use serde_json::json;
use synaps_client::control::ToDesk;
use synaps_client::control::audit::RING;
use synaps_client::control::lane::TO_DESK_MAX;
use synaps_client::control::table::Is;

use super::control_lane_ui_tests::{any, call, turn};
use super::control_route_ui_tests::{aimed, err, ok, panes, rev, split_on, window};
use super::settle;
use crate::app::AppView;
use crate::control::Verb;
use crate::control::policy::{self, RAIL, RIGHT};
use crate::pane::PaneId;
use crate::split::Side;

const P0: PaneId = PaneId::FIRST;

/// `state`'s `rev`, as an agent reads it.
fn read_rev(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, g: GrantId, n: u8) -> u64 {
    let r = ok(turn(cx, w, view, call("state", json!({}), g, n)));
    let at = r["result"]["window"]["rev"].as_u64().expect("state's rev");
    assert_eq!(at, rev(cx, view), "state's rev is the view's");
    at
}

/// The window resized to `width` × 900, as the platform resizes it; then
/// its frames. (The view's own width is the window's again at each frame.)
pub(super) fn resize(cx: &mut TestAppContext, w: AnyWindowHandle, width: f32) {
    gpui_kit::VisualTestContext::from_window(w, cx).simulate_resize(gpui_kit::size(gpui_kit::px(width), gpui_kit::px(900.)));
    settle(cx, w, 8);
}

/// The window resized to the first width in `xs` where `holds` of the
/// view, then: each tried for real, since a resize's frame changes more
/// than the width (the panels' widths, the layout's clamp). At most 400.
pub(super) fn resize_where(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    xs: impl IntoIterator<Item = f32>,
    holds: impl Fn(&mut AppView) -> bool,
) -> Option<f32> {
    for x in xs.into_iter().take(400) {
        resize(cx, w, x);
        if view.update(cx, |v, _| holds(v)) {
            return Some(x);
        }
    }
    None
}

/// `f`, the user's, in the window; then its frames.
fn user(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    f: impl FnOnce(&mut AppView, &mut gpui_kit::Context<AppView>),
) {
    view.update(cx, |v, cx| {
        f(v, cx);
        cx.notify();
    });
    settle(cx, w, 8);
}

/// §2.2, §6 family 4: `rev` against the user's changes, as an agent meets
/// it. An agent reads `state`, the user changes something, and the agent
/// calls `--if-rev` with what it read: a change that isn't structure (a
/// divider under 1 %, a resize with the same yields, a prompt arriving) is
/// admitted, since equal layouts pass, and `state` still shows it; a
/// structural one (a divider by 1 %, a tab shown, a panel toggled, the
/// focus moved, a resize that changes a yield) is `stale` with the `rev`
/// it is at, and nothing runs.
#[gpui_kit::test]
fn if_rev_meets_the_users_changes_as_rev_says(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    resize(cx, w, 2600.);
    let g = any(cx, w, &view);
    // Two panes, the user's P0 focused: P1 is the agent's to close.
    ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    settle(cx, w, 8);
    let share = |v: &mut AppView, s: f32| {
        if let crate::split::Node::Split { ratios, .. } = &mut v.panes.tree {
            *ratios = vec![s, 1. - s];
        }
    };
    fn yields(v: &AppView) -> (bool, bool, bool) {
        let l = crate::layout::effective(&v.layout_in(1.));
        (matches!(l.rail, crate::app::Side::Open(_)), matches!(l.right, crate::app::Side::Open(_)), l.folded)
    }
    type Change = Box<dyn Fn(&mut AppView, &mut gpui_kit::Context<AppView>)>;
    /// A step: the user's change to the view, or the window resized, its
    /// yields the same or not (found as the window is then).
    enum Step {
        View(Change),
        Resize { same: bool },
    }
    fn change(f: impl Fn(&mut AppView, &mut gpui_kit::Context<AppView>) + 'static) -> Step {
        Step::View(Box::new(f))
    }
    let steps: Vec<(&str, bool, Step)> = vec![
        ("a divider under 1 %", false, change(move |v, _| share(v, 0.504))),
        ("a resize, the same yields", false, Step::Resize { same: true }),
        (
            "a prompt arriving",
            false,
            change(|v, _| {
                v.model.sessions.push(synaps_client::SessionMeta {
                    id: "20261121-030000-dddd".into(),
                    awaiting_input: 1,
                    ..Default::default()
                });
            }),
        ),
        ("a divider by 1 %", true, change(move |v, _| share(v, 0.52))),
        (
            "a tab shown",
            true,
            change(|v, _| {
                v.model.tabs.open("20261121-030000-eeee", "e", crate::tabs::Place::New);
            }),
        ),
        ("a panel toggled", true, change(|v, _| v.panels.rail_collapsed = !v.panels.rail_collapsed)),
        ("the focus moved", true, change(|v, cx| v.focus_pane(PaneId::nth(1), crate::pane::KeysTo::Pane, cx))),
        ("and back", true, change(|v, cx| v.focus_pane(P0, crate::pane::KeysTo::Pane, cx))),
        ("a resize that changes a yield", true, Step::Resize { same: false }),
    ];
    let mut n = 10;
    let mut last = 0.;
    for (what, structural, change) in &steps {
        let read = read_rev(cx, w, &view, g, n);
        match change {
            Step::View(f) => user(cx, w, &view, |v, cx| f(v, cx)),
            Step::Resize { same } => {
                let (x0, was) = view.read_with(cx, |v, _| (v.width, yields(v)));
                let xs = (1..300).map(|d| x0 - (d * 8) as f32);
                let x = resize_where(cx, w, &view, xs, |v| (yields(v) == was) == *same).unwrap_or_else(|| panic!("{what}: a width"));
                last = x;
            }
        }
        let now = rev(cx, &view);
        assert_eq!(now, read + u64::from(*structural), "{what}: rev");
        let before = panes(cx, &view);
        // `--if-rev` with what the agent read, on a verb that changes the
        // layout: P1 split down.
        let got = turn(cx, w, &view, aimed("pane.split", json!({ "side": "down" }), Some("p2"), Some(read), g, n + 1)).expect("answered");
        match got.outcome {
            Ok(r) => {
                assert!(!structural, "{what}: admitted at a stale rev: {r}");
                assert_eq!(r["rev"], json!(now + 1), "{what}: the commit, one more");
                // The pane it made closed again, for the next step.
                let made = r["result"]["pane"].as_str().expect("the new pane").to_string();
                ok(turn(cx, w, &view, call("pane.close", json!({ "_": [made] }), g, n + 2)));
            }
            Err(f) => {
                assert!(structural, "{what}: refused though equal: {f:?}");
                assert_eq!((f.fault, f.extra.get("rev")), (Fault::plain(Code::Stale), Some(&json!(now))), "{what}");
                assert_eq!(panes(cx, &view), before, "{what}: nothing ran");
            }
        }
        settle(cx, w, 8);
        n += 3;
    }
    // What isn't structure, `state` still shows: the size, and the rail's
    // attention (the prompt's chat is in no pane).
    let st = ok(turn(cx, w, &view, call("state", json!({}), g, n)));
    let win = &st["result"]["window"];
    assert_eq!((&win["size"][0], &win["attention"]["rail"]), (&json!(last.round() as u32), &json!(true)), "{win}");
}

/// The window resized to a width in `xs` where `ok` holds of the split
/// P0 → right's plan.
fn split_where(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    xs: std::ops::Range<u32>,
    ok: impl Fn(&policy::Delta) -> bool,
) -> Option<f32> {
    let split = Verb::PaneSplit { pane: P0, side: Some(Side::Right) };
    resize_where(cx, w, view, xs.step_by(10).map(|x| x as f32), |v| {
        v.plan(&split, 1.).is_ok_and(|p| ok(&policy::delta(&p.before, &p.after)))
    })
}

/// What the split P0 → right's plan does across the widths, for a failure:
/// each change of outcome, the window resized to each width in turn.
fn landscape(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) -> String {
    let split = Verb::PaneSplit { pane: P0, side: Some(Side::Right) };
    let mut out = Vec::new();
    let mut last = String::new();
    for x in (400..2600).step_by(10) {
        resize(cx, w, x as f32);
        let now = view.update(cx, |v, _| {
            let l = crate::layout::effective(&v.layout_in(1.));
            let open = |s: crate::app::Side| if matches!(s, crate::app::Side::Open(_)) { "open" } else { "strip" };
            let sides = format!("rail {} right {}", open(l.rail), open(l.right));
            match v.plan(&split, 1.) {
                Ok(p) => {
                    let d = policy::delta(&p.before, &p.after);
                    format!("closes {:?} fold {}; {sides}", d.closes, d.fold)
                }
                Err(r) => format!("{r:?}; {sides}"),
            }
        });
        if now != last {
            out.push(format!("{x}: {now}"));
            last = now;
        }
    }
    out.join(" | ")
}

/// What a refused call must leave as it was: the panes, `rev`, the
/// panels asked for, the sides as drawn (open or a strip) and the fold.
fn look(cx: &mut TestAppContext, view: &Entity<AppView>) -> (usize, u64, (bool, bool), (bool, bool), bool) {
    let n = panes(cx, view);
    view.update(cx, |v, _| {
        let l = crate::layout::effective(&v.layout_in(1.));
        let open = |s: crate::app::Side| matches!(s, crate::app::Side::Open(_));
        (n, v.rev(), (v.panels.rail_collapsed, v.panels.right_collapsed), (open(l.rail), open(l.right)), l.folded)
    })
}

/// Shady's split ruling (#236): where two panes don't fit, a split is
/// `busy: no_room`, exactly, and changes nothing (panes, `rev`, panels,
/// sides, fold): it never folds or yields a side to make room. Widened,
/// the same split is admitted. Split right (the wire's sides are right
/// and down; at this height only right runs out of width), beside both
/// panels shut and beside the rail open, at the narrowest width where its
/// plan says no room.
#[gpui_kit::test]
fn a_narrow_split_is_no_room_and_changes_nothing(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);
    let mut n = 0u8;
    for (rail, side, wire) in [(false, Side::Right, "right"), (true, Side::Right, "right")] {
        user(cx, w, &view, |v, _| (v.panels.rail_collapsed, v.panels.right_collapsed) = (!rail, true));
        let split = Verb::PaneSplit { pane: P0, side: Some(side) };
        let at = resize_where(cx, w, &view, (400..2600).step_by(10).map(|x| x as f32), |v| {
            v.plan(&split, 1.).err() == Some(crate::control::NO_ROOM)
        })
        .unwrap_or_else(|| panic!("rail open {rail}, {wire}: no width without room: {}", landscape(cx, w, &view)));
        let before = look(cx, &view);
        assert_eq!(before.0, 1, "one pane");
        n += 1;
        let f = err(turn(cx, w, &view, call("pane.split", json!({ "side": wire }), g, n)));
        assert_eq!(f.fault, Fault::with(Code::Busy, Why::NoRoom), "rail open {rail}, {wire} at {at}: {f:?}");
        assert_eq!(look(cx, &view), before, "rail open {rail}, {wire} at {at}: nothing changed");
        resize(cx, w, 2600.);
        n += 1;
        let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": wire }), g, n)));
        let made = r["result"]["pane"].as_str().expect("a pane").to_string();
        n += 1;
        ok(turn(cx, w, &view, call("pane.close", json!({ "_": [made] }), g, n)));
        assert_eq!(panes(cx, &view), 1);
    }
}

/// R3-3's traces (§4.4, §6 family 4), through the lane: the right panel
/// opened where only one side fits is `busy: no_room`; a split that would
/// close a side whose NOW names a prompt is `busy: needs_you`; at the
/// fold's edge, `busy: fold`. Each changes nothing, and each is admitted
/// once its reason is gone. Found here: a split never folds and never
/// closes the rail (it measures the centre as drawn), so the fold's trace
/// is a close that would unfold the split, and needs-you's is the right
/// panel's.
#[gpui_kit::test]
fn r3_3_over_the_lane(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    let g = any(cx, w, &view);

    // No room: the rail open, the right panel shut, a width where opening
    // the right panel would yield the rail.
    user(cx, w, &view, |v, _| (v.panels.rail_collapsed, v.panels.right_collapsed) = (false, true));
    let right = Verb::PanelSet { rail: None, right: Some(true) };
    resize_where(cx, w, &view, (600..2600).step_by(5).map(|x| x as f32), |v| v.plan(&right, 1.).err() == Some(crate::control::NO_ROOM))
        .expect("a width where only one side fits");
    let r0 = rev(cx, &view);
    let f = err(turn(cx, w, &view, call("panel.set", json!({ "right": "open" }), g, 1)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::NoRoom), "{f:?}");
    view.read_with(cx, |v, _| assert!(v.panels.right_collapsed && !v.panels.rail_collapsed, "nothing changed"));
    assert_eq!(rev(cx, &view), r0);
    resize(cx, w, 2600.);
    ok(turn(cx, w, &view, call("panel.set", json!({ "right": "open" }), g, 2)));

    // Needs you: the rail shut, the right panel open, its NOW naming the
    // focused pane's prompt; a width where the split yields the right
    // panel. (The rail never yields to a split: a split measures the
    // centre as drawn, so beside an open rail it is `no_room` instead.)
    user(cx, w, &view, |v, _| (v.panels.rail_collapsed, v.panels.right_collapsed) = (true, false));
    if split_where(cx, w, &view, 400..2600, |d| d.closes[RIGHT] && !d.closes[RAIL] && !d.fold).is_none() {
        panic!("no split that yields the right panel: {}", landscape(cx, w, &view));
    }
    let prompt = |v: &mut AppView, on: bool| {
        use synaps_client::protocol::{PromptRequest, SessionEvent};
        let ev = if on {
            let request = PromptRequest {
                id: 41,
                kind: json!("confirm"),
                title: "Allow?".into(),
                prompt: "Run the tests".into(),
                raised_at: None,
                confirm_scope: None,
            };
            SessionEvent::Prompt { request }
        } else {
            SessionEvent::PromptResolved { prompt_id: 41 }
        };
        v.model.transcript.apply(&ev);
    };
    user(cx, w, &view, |v, _| prompt(v, true));
    view.read_with(cx, |v, _| assert!(matches!(v.rail_now(), crate::agent_rail::Now::Prompt(_)), "NOW names it"));
    let r0 = rev(cx, &view);
    let f = err(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 3)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::NeedsYou), "{f:?}");
    assert_eq!((panes(cx, &view), rev(cx, &view)), (1, r0), "nothing ran");
    view.read_with(cx, |v, _| assert!(!v.panels.right_collapsed, "the right panel stays"));
    user(cx, w, &view, |v, _| prompt(v, false));
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 4)));
    let made = r["result"]["pane"].as_str().unwrap().to_string();
    ok(turn(cx, w, &view, call("pane.close", json!({ "_": [made] }), g, 5)));

    // The fold, both sides shut. A split never folds: it measures the
    // centre as drawn, so where two panes don't fit it is `no_room`, at
    // every width. A close in a folded split would unfold it: `busy: fold`.
    user(cx, w, &view, |v, _| (v.panels.rail_collapsed, v.panels.right_collapsed) = (true, true));
    if split_where(cx, w, &view, 400..2600, |d| d.fold).is_some() {
        panic!("a split folded: {}", landscape(cx, w, &view));
    }
    resize(cx, w, 2600.);
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 6)));
    let made = r["result"]["pane"].as_str().unwrap().to_string();
    resize_where(cx, w, &view, (400..2600).rev().step_by(10).map(|x| x as f32), |v| crate::layout::effective(&v.layout_in(1.)).folded)
        .expect("a width where the split folds");
    let r0 = rev(cx, &view);
    let f = err(turn(cx, w, &view, call("pane.close", json!({ "_": [made] }), g, 7)));
    assert_eq!(f.fault, Fault::with(Code::Busy, Why::Fold), "{f:?}");
    assert_eq!((panes(cx, &view), rev(cx, &view)), (2, r0), "nothing ran");
    resize(cx, w, 2600.);
    ok(turn(cx, w, &view, call("pane.close", json!({ "_": [made] }), g, 8)));
    assert_eq!(panes(cx, &view), 1);
}

/// §6 family 4: two mutations before a frame with `--if-rev`. Two verbs in
/// one frame's time (the rail shut, then a split), the second at the
/// first's receipt: both commit, `rev` one more each, though nothing was
/// drawn between them; a third at the first's receipt is `stale` at the
/// second's, before any gate. The next frame draws both.
#[gpui_kit::test]
fn two_mutations_before_a_frame(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    resize(cx, w, 2600.);
    user(cx, w, &view, |v, _| v.panels.rail_collapsed = false);
    let g = any(cx, w, &view);
    let r0 = read_rev(cx, w, &view, g, 1);
    let frame = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.frame());
    let before = frame(cx);
    // Three calls queued, taken in three turns of one update: no frame
    // can come between them.
    let tx = view.update(cx, |v, _| v.control_inject());
    for mut m in [
        aimed("panel.set", json!({ "rail": "closed" }), None, Some(r0), g, 2),
        aimed("pane.split", json!({ "side": "right" }), None, Some(r0 + 1), g, 3),
        aimed("pane.split", json!({ "side": "down" }), Some("p2"), Some(r0 + 1), g, 4),
    ] {
        if let ToDesk::Call { at, .. } = &mut m {
            *at = cx.executor().now();
        }
        tx.send(m).unwrap();
    }
    let (turned, drawn) = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                let turned = (0..3).map(|_| v.control_turn(window, cx)).collect::<Vec<_>>();
                (turned, v.fx.frame())
            })
        })
        .unwrap();
    assert_eq!((turned, drawn), (vec![true; 3], before), "three turns, no frame between them");
    let mut got = view.update(cx, |v, _| std::mem::take(&mut v.ctl.as_mut().unwrap().kept));
    let f = got.pop().unwrap().outcome.expect_err("refused");
    let b = got.pop().unwrap().outcome.expect("committed");
    let a = got.pop().unwrap().outcome.expect("committed");
    assert_eq!(a["rev"], json!(r0 + 1));
    assert_eq!(b["rev"], json!(r0 + 2), "at the first's receipt, before any frame: admitted");
    assert_eq!((f.fault, f.extra.get("rev")), (Fault::plain(Code::Stale), Some(&json!(r0 + 2))));
    // The next frame draws both, whole.
    assert!(frame(cx) <= before + 1, "at most one frame since");
    let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
    view.read_with(cx, |v, _| {
        assert_eq!(v.panes.drawn, v.panes.tree, "the next frame drew both, whole");
        assert!(v.panes.flight.is_none(), "no geometry goes on");
    });
    settle(cx, w, 8);
    assert_eq!(panes(cx, &view), 2);
    view.read_with(cx, |v, _| assert!(v.panels.rail_collapsed, "the rail shut"));
    assert_eq!(read_rev(cx, w, &view, g, 5), r0 + 2, "drawing moved nothing");
}

/// §2.1, §6 family 4: a pane closed and another made. The new one has a
/// new name, never the closed one's; a call naming the closed one is
/// `not_found`, whatever is open now.
#[gpui_kit::test]
fn a_pane_closed_and_another_made_has_a_new_name(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    resize(cx, w, 2600.);
    let g = any(cx, w, &view);
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!(r["result"]["pane"], "p2");
    ok(turn(cx, w, &view, call("pane.close", json!({ "_": ["p2"] }), g, 2)));
    let r = ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 3)));
    assert_eq!(r["result"]["pane"], "p3", "a new name: {r}");
    let held = view.read_with(cx, |v, _| v.panes.rest.iter().map(|p| p.id).collect::<Vec<_>>());
    assert_eq!(held.len(), 1, "one more pane");
    let f = err(turn(cx, w, &view, aimed("scroll.to", json!({ "_": ["top"] }), Some("p2"), None, g, 4)));
    assert_eq!(f.fault, Fault::plain(Code::NotFound), "the closed one's name: {f:?}");
    ok(turn(cx, w, &view, aimed("scroll.to", json!({ "_": ["top"] }), Some("p3"), None, g, 5)));
}

/// One call taken in one turn, no frame after it: its answer.
fn quick(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, mut m: ToDesk) -> Option<synaps_client::control::Reply> {
    if let ToDesk::Call { at, .. } = &mut m {
        *at = cx.executor().now();
    }
    let tx = view.update(cx, |v, _| v.control_inject());
    tx.send(m).unwrap();
    assert!(cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap(), "one turn");
    view.update(cx, |v, _| v.ctl.as_mut().unwrap().kept.pop())
}

/// §4.5, §6 family 4: STOP runs in one UI turn, at most 16 ms, with every
/// queue full: the lane's queue to the UI at its 64, the replay table at
/// its cap (Refused entries, and one committed), the audit's ring at its
/// 512 lines. Each STOP is timed on the real clock, in the unoptimised
/// test build. After it the queue is gone with the lane, none of it run,
/// and the committed entry stays committed.
#[gpui_kit::test]
fn stop_is_one_short_turn_with_every_queue_full(cx: &mut TestAppContext) {
    const STOP: Duration = Duration::from_millis(16);
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    resize(cx, w, 2600.);
    let mut worst = Duration::ZERO;
    for round in 0..3u8 {
        view.update(cx, |v, cx| {
            v.ctl = None;
            cx.notify();
        });
        let g = any(cx, w, &view);
        let split = call("pane.split", json!({ "side": "right" }), g, 200);
        let ToDesk::Call { call: c, .. } = &split else { unreachable!("a call") };
        let id = c.request_id.clone();
        let made = ok(quick(cx, w, &view, split))["result"]["pane"].as_str().unwrap().to_string();
        // The ring: refusals, a line each, from 18 ids (the reservation
        // bucket's burst is 20), each retried afresh.
        let mut n = 0u8;
        while view.read_with(cx, |v, _| v.ctl.as_ref().unwrap().desk.audit().len()) < RING {
            let f = err(quick(cx, w, &view, call("pane.close", json!({ "_": ["p99"] }), g, n % 18)));
            assert_eq!(f.fault, Fault::plain(Code::NotFound));
            n = n.wrapping_add(1);
        }
        // The table: Refused entries to its cap.
        view.update(cx, |v, _| {
            let d = &mut v.ctl.as_mut().unwrap().desk;
            let mut refused = *d.table().get(&id).expect("the committed entry");
            refused.is = Is::Refused(Fault::plain(Code::NotFound));
            let room = ENTRIES_MAX - d.table().len();
            d.table_mut().fill(room, refused);
            assert_eq!(d.table().len(), ENTRIES_MAX, "at its cap");
        });
        // The queue to the UI: full.
        let tx = view.update(cx, |v, _| v.control_inject());
        for i in 0..TO_DESK_MAX {
            let mut m = aimed("pane.split", json!({ "side": "down" }), Some(&made), None, g, 0);
            if let ToDesk::Call { call: c, at, .. } = &mut m {
                c.request_id = RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 90_000 + i as u64 }, [round; 16]);
                *at = cx.executor().now();
            }
            tx.try_send(m).expect("room in the queue");
        }
        assert!(tx.try_send(call("pane.split", json!({}), g, 0)).is_err(), "the queue is full");
        let before = panes(cx, &view);
        let took = view.update(cx, |v, cx| {
            let t = Instant::now();
            v.control_stop(cx);
            t.elapsed()
        });
        worst = worst.max(took);
        assert!(took <= STOP, "round {round}: STOP took {took:?}");
        let turned = cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap();
        assert!(!turned, "the queue went with the lane");
        settle(cx, w, 8);
        assert_eq!(panes(cx, &view), before, "none of it ran");
        view.read_with(cx, |v, _| {
            let c = v.ctl.as_ref().expect("the table lingers to expiry");
            assert!(!v.control_on());
            assert_eq!(c.desk.table().held(&id).map(|h| h.is), Some(EntryState::Committed), "committed stays committed");
        });
        // The pane it made closed under a new grant, for the next round.
        view.update(cx, |v, cx| {
            v.ctl = None;
            cx.notify();
        });
        let g = any(cx, w, &view);
        ok(quick(cx, w, &view, call("pane.close", json!({ "_": [made] }), g, 201)));
        settle(cx, w, 8);
    }
    println!("STOP with every queue full: {worst:?} at worst of 3");
}

/// D2's 5a (§3.4 as amended: `minimized` is `true`, `false` or `null`,
/// never `!frames_visible`). The window shown and active; shown but
/// inactive; its frames hidden while active (a covered window's, where
/// the platform sees that); hidden and inactive (a minimized window's, and
/// a covered one's after a click elsewhere); then shown and active again.
/// `state` says each by `active` and `frames_visible`, as GPUI reports
/// them. `minimized` is `null` in every one: no platform the lane runs on
/// tells it here (`control_state`'s `minimized`), so a covered window is
/// never `minimized: true`, and this proves the unknown only. None of
/// them changes `rev`, and none is a gate: a split is admitted while the
/// window is hidden and inactive, and only it moves `rev`.
#[gpui_kit::test]
fn minimizing_and_covering_leave_rev_alone(cx: &mut TestAppContext) {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    resize(cx, w, 2600.);
    let g = any(cx, w, &view);
    let n = std::cell::Cell::new(0u8);
    // `state`'s window: active, frames_visible, minimized; and its rev.
    let look = |cx: &mut TestAppContext| {
        n.set(n.get() + 1);
        let st = ok(turn(cx, w, &view, call("state", json!({}), g, n.get())));
        let win = &st["result"]["window"];
        assert_eq!(win["rev"].as_u64(), Some(rev(cx, &view)), "state's rev is the view's: {win}");
        assert!(win.as_object().is_some_and(|o| o.contains_key("minimized")), "minimized is said, null or not: {win}");
        (win["active"].clone(), win["frames_visible"].clone(), win["minimized"].clone(), rev(cx, &view))
    };
    let active = |cx: &mut TestAppContext, on: bool| {
        if on {
            cx.update_window(w, |_, window, _| window.activate_window()).unwrap();
        } else {
            VisualTestContext::from_window(w, cx).deactivate_window();
        }
        settle(cx, w, 8);
    };
    let frames = |cx: &mut TestAppContext, shown: bool| {
        let v = if shown { WindowVisibility::Visible } else { WindowVisibility::Hidden };
        VisualTestContext::from_window(w, cx).simulate_visibility_change(v);
        settle(cx, w, 8);
    };
    active(cx, true);
    let (yes, no, null) = (json!(true), json!(false), serde_json::Value::Null);
    let (.., r0) = look(cx);
    assert_eq!(look(cx), (yes.clone(), yes.clone(), null.clone(), r0), "shown and active");
    active(cx, false);
    assert_eq!(look(cx), (no.clone(), yes.clone(), null.clone(), r0), "shown, inactive: frames still shown");
    active(cx, true);
    frames(cx, false);
    assert_eq!(look(cx), (yes.clone(), no.clone(), null.clone(), r0), "covered, still active: not said minimized");
    active(cx, false);
    assert_eq!(look(cx), (no.clone(), no.clone(), null.clone(), r0), "hidden and inactive, as minimized");
    // No gate on either: the agent's split runs, and moves rev.
    ok(turn(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 200)));
    settle(cx, w, 8);
    assert_eq!(panes(cx, &view), 2, "split while hidden and inactive");
    let (.., r1) = look(cx);
    assert_ne!(r1, r0, "the split is structure");
    frames(cx, true);
    active(cx, true);
    assert_eq!(look(cx), (yes.clone(), yes, null, r1), "restored: shown and active, rev as the split left it");
}
