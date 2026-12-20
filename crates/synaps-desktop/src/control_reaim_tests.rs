//! app-control D2b-3's re-aim through the window (DESIGN v4.1 §4.4
//! "Re-aim, by presented generation", I7): a region an agent changed
//! takes no press until a pointer move after a frame showed it still, and
//! `JUST_MOVED` after that frame; keys are never refused. Against a
//! client on a real socket (`control_ui_tests`' harness).
//!
//! The helpers are shaped for family 2's differential (§6): a press is
//! `press`, a move `hover`, and each says what it did.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};

use super::ui_tests::{P0, P1, a_and_b_with, agent, poll};
use super::*;
use crate::lease::JUST_MOVED;
use crate::split_motion_tests::{A, B, attached, frame, level};
use crate::test_waits;

const P2: PaneId = PaneId::nth(2);
const C: &str = "20261121-020000-cccc";

/// Region `r`'s rectangle as the window lays it out now.
pub(super) fn drawn_rect(cx: &mut TestAppContext, view: &Entity<AppView>, r: Region) -> crate::split::Rect {
    view.read_with(cx, |v, _| {
        let l = crate::layout::effective(&v.layout_in(v.fx.scale()));
        let window = (v.width, v.height, crate::chrome::top_h(v.top_short));
        crate::mark::region_at(&l, window, r).expect("drawn").0
    })
}

/// The centre of region `r` as the window lays it out now.
pub(super) fn drawn_at(cx: &mut TestAppContext, view: &Entity<AppView>, r: Region) -> Point<Pixels> {
    let rect = drawn_rect(cx, view, r);
    point(px(rect.x + rect.w / 2.), px(rect.y + rect.h / 2.))
}

/// The pointer moves to `at`.
pub(super) fn hover(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>) {
    VisualTestContext::from_window(w, cx).simulate_mouse_move(at, None, Modifiers::none());
}

/// A press and release at `at`, the pointer there already. Whether it
/// reached the window's targets (the note doesn't say it was refused),
/// and the aims as they were before it, for a failing assertion's message.
pub(super) fn press(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Point<Pixels>) -> (bool, String) {
    let now = cx.executor().now();
    let was = view.read_with(cx, |v, _| format!("pressed at {at:?}, now {now:?}, aims {:?}", v.aims));
    let mut vcx = VisualTestContext::from_window(w, cx);
    vcx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    (view.read_with(cx, |v, _| v.aims.note.is_none()), was)
}

/// The press acted.
pub(super) fn acts(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Point<Pixels>, what: &str) {
    let (acted, was) = press(cx, w, view, at);
    assert!(acted, "{what}: refused, {was}");
}

/// The press was refused.
pub(super) fn refused(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, at: Point<Pixels>, what: &str) {
    let (acted, was) = press(cx, w, view, at);
    assert!(!acted, "{what}: acted, {was}");
}

/// A key down and up, then a frame (`split_tests`' `key`).
pub(super) fn key(cx: &mut TestAppContext, w: AnyWindowHandle, k: &str) {
    let keystroke = gpui_kit::Keystroke::parse_with_os(k, cx.update(|cx| cx.platform_info().os)).expect("a keystroke");
    let down = gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.update_window(w, |_, window, cx| window.dispatch_event(down, cx)).expect("the window");
    cx.run_until_parked();
    cx.update_window(w, |_, window, cx| window.dispatch_event(gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }), cx))
        .expect("the window");
    frame(cx, w);
}

/// Whether the note is drawn.
fn noted(cx: &mut TestAppContext, w: AnyWindowHandle) -> bool {
    frame(cx, w);
    VisualTestContext::from_window(w, cx).debug_bounds("reaim-note").is_some()
}

/// The agent splits P1 down: P1 moves, P2 is new; the frame drawn.
fn agent_splits_p1(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    agent(cx, w, view, &Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) }).expect("admitted");
    frame(cx, w);
    let (regions, unplanned) = view.read_with(cx, |v, _| (v.aims.regions(), v.aims.unplanned.clone()));
    assert!(regions.contains(&Region::Pane(P1)) && regions.contains(&Region::Pane(P2)), "both unpointed: {regions:?}");
    assert_eq!(unplanned, vec![], "the oracle (§4.4): nothing moved that the plan didn't list");
}

#[gpui_kit::test]
fn a_press_where_an_agent_moved_things_waits_for_a_move_after_its_frame_and_600_ms(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-press", attached(B, None), (1600., 900.));
    agent_splits_p1(cx, w, &view);
    let at = drawn_at(cx, &view, Region::Pane(P1));
    // Parked: the pointer never moved since the change.
    refused(cx, w, &view, at, "a parked pointer's press");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P0, "it reached no target: the focus stays");
    assert!(noted(cx, w), "and says so where it was pressed");
    let note = VisualTestContext::from_window(w, cx).debug_bounds("reaim-note").expect("the note");
    assert_eq!((note.origin.x, note.origin.y), (at.x + px(10.), at.y + px(12.)), "just below and right of the press");
    // A move after its frame re-aims it, at that frame.
    hover(cx, w, at);
    assert!(!noted(cx, w), "a move is input: the note goes");
    let aimed = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).and_then(|a| a.aimed)).expect("re-aimed");
    let now = cx.executor().now();
    assert!(now < aimed + JUST_MOVED, "the test's clock stood still since the frame");
    refused(cx, w, &view, at, "under 600 ms after its frame");
    cx.executor().advance_clock(aimed + JUST_MOVED - now);
    acts(cx, w, &view, at, "600 ms after its frame: it acts");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "the press reached P1");
    assert!(view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).is_none()), "pointed again");
    // P2, never moved over: refused at any delay.
    cx.executor().advance_clock(JUST_MOVED * 5);
    let p2 = drawn_at(cx, &view, Region::Pane(P2));
    refused(cx, w, &view, p2, "parked over P2");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "P1 keeps the focus");
}

/// A refused press reaches no target, nor does its release (§4.4), and
/// only its own release is refused: the next reaches its target. A press
/// that acts reaches its target, its release too. Watched by a target
/// over the whole window (`AppView::targets_seen`), with the listeners any
/// element has.
#[gpui_kit::test]
fn a_refused_press_and_its_release_reach_no_target(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-release", attached(B, None), (1600., 900.));
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    view.update(cx, |v, cx| {
        v.targets_seen = Some(seen.clone());
        cx.notify();
    });
    frame(cx, w);
    agent_splits_p1(cx, w, &view);
    let at = drawn_at(cx, &view, Region::Pane(P1));
    refused(cx, w, &view, at, "a parked pointer's press");
    assert_eq!(*seen.borrow(), [""; 0], "neither the refused press nor its release reached the target");
    VisualTestContext::from_window(w, cx).simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(*seen.borrow(), ["up"], "the next release isn't the refused press's: it reaches the target");
    seen.borrow_mut().clear();
    // Re-aimed, 600 ms after its frame: the press and its release reach it.
    hover(cx, w, at);
    let aimed = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).and_then(|a| a.aimed)).expect("re-aimed");
    let now = cx.executor().now();
    cx.executor().advance_clock(aimed + JUST_MOVED - now);
    acts(cx, w, &view, at, "600 ms after its frame");
    assert_eq!(*seen.borrow(), ["down", "up"], "the press and its release reached the target");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "and P1 under it: the target stops nothing");
}

#[gpui_kit::test]
fn a_move_before_the_changes_frame_re_aims_nothing_and_keys_are_never_refused(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-early", attached(B, None), (1600., 900.));
    // Where P1 will be once split down: the top quarter of where it is.
    let r = drawn_rect(cx, &view, Region::Pane(P1));
    let at = point(px(r.x + r.w / 2.), px(r.y + r.h / 4.));
    // The change, and a move handled before any frame shows it: in the
    // agent's own turn (the test's flush draws the window that turn
    // dirtied as it ends, gpui-pre 0.3.15 `App::flush_effects`).
    let verb = Verb::PaneSplit { pane: P1, side: Some(crate::split::Side::Down) };
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.agent(verb, window, cx).expect("admitted");
            v.aim_moved(at, cx);
        })
    })
    .expect("the window");
    let before = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).map(|a| a.aimed));
    assert_eq!(before, Some(None), "unpointed, not re-aimed by a move before its frame");
    frame(cx, w);
    cx.executor().advance_clock(JUST_MOVED * 2);
    refused(cx, w, &view, at, "still not re-aimed");
    assert!(noted(cx, w));
    // A key acts (F6: the next pane, the user's selection) and clears the
    // note.
    key(cx, w, "f6");
    assert!(!noted(cx, w), "a key is input: the note goes");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "and the key acted");
}

#[gpui_kit::test]
fn an_agents_landing_unpoints_its_pane_and_the_rail_again(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, events), attaches) = a_and_b_with(cx, "d2b3-reaim-landing", attached(B, None), (1600., 900.));
    poll(cx, &view, &[(A, 4, 0), (B, 1, 0), (C, 2, 0)]);
    // P1 re-aimed and pressed: pointed again.
    let at = drawn_at(cx, &view, Region::Pane(P1));
    hover(cx, w, at);
    cx.executor().advance_clock(JUST_MOVED);
    acts(cx, w, &view, at, "re-aimed: acts");
    key(cx, w, "f6");
    assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P0, "the user back in P0");
    // The pointer leaves (G5's lease would refuse the agent's turn).
    view.update(cx, |v, _| v.lane.pointer = None);
    agent(cx, w, &view, &Verb::SessionOpen { session: C.into(), pane: P1 }).expect("admitted");
    let opened = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).map(|a| a.generation)).expect("unpointed by the open");
    let mut c = test_waits::recv(&attaches).expect("C's attach");
    c.send(attached(C, None));
    test_waits::feed(cx, w, &view, &events, "C landed in P1", |v| v.panes.get(P1).is_some_and(|p| v.model.lives[p.live].is_active(C)));
    view.read_with(cx, |v, _| {
        let landed = v.aims.aim(Region::Pane(P1)).map(|a| a.generation).expect("unpointed by the landing");
        assert!(landed > opened, "the landing is a change of its own: {opened} then {landed}");
        assert!(v.aims.aim(Region::Rail).is_some(), "the rail too");
    });
    frame(cx, w);
    let at = drawn_at(cx, &view, Region::Pane(P1));
    refused(cx, w, &view, at, "a press there waits for a re-aim");
}

/// A region re-aimed and pressed as it should be, at the window's motion
/// level `lvl`: the press fence holds at Full, Reduced and Off alike.
#[gpui_kit::test]
fn the_press_fence_holds_at_every_motion_level(cx: &mut TestAppContext) {
    for (n, lvl) in [crate::motion::Level::Full, crate::motion::Level::Reduced, crate::motion::Level::Off].into_iter().enumerate() {
        let ((w, view, _client, _a, _b, _events), _attaches) =
            a_and_b_with(cx, &format!("d2b3-reaim-level-{n}"), attached(B, None), (1600., 900.));
        level(cx, lvl);
        agent_splits_p1(cx, w, &view);
        let at = drawn_at(cx, &view, Region::Pane(P1));
        refused(cx, w, &view, at, "{lvl:?}: parked");
        hover(cx, w, at);
        let aimed = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).and_then(|a| a.aimed)).expect("re-aimed");
        refused(cx, w, &view, at, "{lvl:?}: under 600 ms");
        cx.executor().advance_clock((aimed + JUST_MOVED).saturating_duration_since(cx.executor().now()));
        acts(cx, w, &view, at, "{lvl:?}: re-aimed, 600 ms on");
        assert_eq!(view.read_with(cx, |v, _| v.panes.focused), P1, "{lvl:?}");
    }
}

/// A later agent change unpoints a re-aimed region again, and two
/// commits before one frame are re-aimed at that frame, at the latest
/// generation.
#[gpui_kit::test]
fn a_later_change_takes_the_aim_back_and_two_commits_before_a_frame_are_one(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-later", attached(B, None), (1600., 900.));
    agent_splits_p1(cx, w, &view);
    let at = drawn_at(cx, &view, Region::Pane(P1));
    hover(cx, w, at);
    let first = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).cloned()).expect("unpointed");
    assert!(first.aimed.is_some(), "re-aimed");
    // The pointer leaves (G5's lease would refuse the agent's turn); the
    // agent closes P2: P1 changes again.
    view.update(cx, |v, _| v.lane.pointer = None);
    agent(cx, w, &view, &Verb::PaneClose { pane: P2 }).expect("admitted");
    let again = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).cloned()).expect("unpointed again");
    assert!(again.generation > first.generation && again.aimed.is_none(), "{first:?} then {again:?}");
    cx.executor().advance_clock(JUST_MOVED * 2);
    let at = drawn_at(cx, &view, Region::Pane(P1));
    refused(cx, w, &view, at, "its old aim counts for nothing");
    // Two commits in one turn, one frame after both.
    hover(cx, w, point(px(1.), px(1.)));
    view.update(cx, |v, _| v.lane.pointer = None);
    // Two scrolls: a layout verb's flight is under way until a frame
    // lands it, so a second layout verb before it is busy (G4).
    let gens = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.agent(Verb::ScrollTo { pane: P1, to: To::Top }, window, cx).expect("the first");
                let g1 = v.aims.aim(Region::Pane(P1)).map(|a| a.generation);
                v.agent(Verb::ScrollTo { pane: P1, to: To::Bottom }, window, cx).expect("the second");
                (g1, v.aims.aim(Region::Pane(P1)).map(|a| a.generation))
            })
        })
        .expect("the window");
    assert!(gens.1 > gens.0, "the second is the later generation: {gens:?}");
    frame(cx, w);
    let drawn = view.read_with(cx, |v, _| v.aims.recorder().borrow().iter().find(|d| d.region == Region::Pane(P1)).map(|d| d.generation));
    assert_eq!(drawn, gens.1, "the frame after both drew the latest");
    let at = drawn_at(cx, &view, Region::Pane(P1));
    hover(cx, w, at);
    let aimed = view.read_with(cx, |v, _| v.aims.aim(Region::Pane(P1)).and_then(|a| a.aimed)).expect("re-aimed at that frame");
    cx.executor().advance_clock((aimed + JUST_MOVED).saturating_duration_since(cx.executor().now()));
    acts(cx, w, &view, at, "and pressed");
}

/// A divider an agent moved is fenced as the panes beside it are: its 1 px
/// line belongs to no pane, so each pane's region reaches over it
/// (`reaim::fence`). Down on it does nothing until a move after the frame
/// and `JUST_MOVED`; then it grabs. Its handle blocks the mouse to what is
/// under it, the root included, so the window sees each press, move and
/// release by itself (re-aim's, and G5's: the button held, there too).
#[gpui_kit::test]
fn a_press_on_a_divider_an_agent_moved_waits_for_the_re_aim_too(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-divider", attached(B, None), (1600., 900.));
    agent_splits_p1(cx, w, &view);
    let r1 = drawn_rect(cx, &view, Region::Pane(P1));
    let line = point(px(r1.x + r1.w / 2.), px(r1.y + r1.h + crate::split::DIVIDER / 2.));
    let down = |cx: &mut TestAppContext| {
        let mut vcx = VisualTestContext::from_window(w, cx);
        vcx.simulate_mouse_down(line, MouseButton::Left, Modifiers::none());
        let held = view.read_with(&vcx, |v, _| v.lane.pointer.as_ref().map(|p| (p.at, v.lane.buttons.held.any())));
        assert_eq!(held, Some(((f32::from(line.x), f32::from(line.y)), true)), "G5: a button held on the divider");
        let got = view.read_with(&vcx, |v, _| (v.panes.grab.is_some(), v.aims.note.is_some(), format!("{:?}", v.aims)));
        vcx.simulate_mouse_up(line, MouseButton::Left, Modifiers::none());
        got
    };
    let (grabbed, said, aims) = down(cx);
    assert!(!grabbed && said, "parked on the divider: nothing grabbed, and said: {aims}");
    hover(cx, w, line);
    cx.executor().advance_clock(JUST_MOVED);
    let (grabbed, said, aims) = down(cx);
    assert!(grabbed && !said, "re-aimed and 600 ms on: it grabs: {aims}");
}

/// A side an agent changed that the window stops drawing before any frame
/// draws it (the user's P0 shows a view alone in the same frame's time:
/// no right panel) is gone, its aim with it: where it was and would have
/// been is a pane's now, and that pane's re-aim is all a press there
/// waits for. Kept, it would refuse every press there for as long as it
/// stays undrawn: nothing can re-aim what no frame draws.
#[gpui_kit::test]
fn a_side_left_undrawn_takes_its_aim_with_it(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-side-gone", attached(B, None), (1600., 900.));
    view.update(cx, |v, _| v.lane.pointer = None);
    agent(cx, w, &view, &Verb::PaneClose { pane: P1 }).expect("admitted");
    frame(cx, w);
    // The user's right panel closed.
    view.update(cx, |v, cx| {
        v.panels.right_collapsed = true;
        cx.notify();
    });
    frame(cx, w);
    // The agent opens it, and before a frame the user's P0 shows
    // Settings: a view alone, so no right panel.
    let right = cx
        .update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                let r = v.agent(Verb::PanelSet { rail: None, right: Some(true) }, window, cx).expect("admitted");
                assert!(r.effects.has(Effects::LAYOUT), "it opens: {:?}", r.effects.names());
                assert!(v.aims.aim(Region::Right).is_some(), "the agent's open: the right panel unpointed");
                let l = crate::layout::effective(&v.layout_in(v.fx.scale()));
                let window = (v.width, v.height, crate::chrome::top_h(v.top_short));
                let right = crate::mark::region_at(&l, window, Region::Right).expect("the panel open").0;
                v.in_pane(P0, |v| {
                    let _ = v.model.tabs.open_view(crate::tabs::Kind::Settings);
                    v.reconcile(None);
                });
                cx.notify();
                right
            })
        })
        .expect("the window");
    frame(cx, w);
    let undrawn = view.read_with(cx, |v, _| {
        let l = crate::layout::effective(&v.layout_in(v.fx.scale()));
        crate::mark::region_at(&l, (v.width, v.height, crate::chrome::top_h(v.top_short)), Region::Right).is_none()
    });
    assert!(undrawn, "no right panel beside a view alone");
    // P0 as the frames draw it, still: a move there re-aims it.
    view.update(cx, |_, cx| cx.notify());
    frame(cx, w);
    let at = point(px(right.x + right.w / 2.), px(right.y + right.h / 2.));
    hover(cx, w, at);
    cx.executor().advance_clock(JUST_MOVED);
    frame(cx, w);
    acts(cx, w, &view, at, "where the right panel would have been, P0's, re-aimed");
    assert!(view.read_with(cx, |v, _| v.aims.aim(Region::Right).is_none()), "its aim went with it");
}

/// What the first frame after a commit compares (`Aims::observe`): every
/// region the window draws, each where re-aim fences it.
#[gpui_kit::test]
fn the_fences_are_every_region_the_window_draws(cx: &mut TestAppContext) {
    let ((w, view, _client, _a, _b, _events), _attaches) = a_and_b_with(cx, "d2b3-reaim-fences", attached(B, None), (1600., 900.));
    agent_splits_p1(cx, w, &view);
    view.read_with(cx, |v, _| {
        let l = crate::layout::effective(&v.layout_in(v.fx.scale()));
        let window = (v.width, v.height, crate::chrome::top_h(v.top_short));
        let got: Vec<(Region, crate::split::Rect)> = v.fences(&l).iter().flatten().copied().collect();
        let regions: Vec<Region> = got.iter().map(|g| g.0).collect();
        assert_eq!(&regions[..4], &[Region::Pane(P0), Region::Pane(P1), Region::Pane(P2), Region::Rail], "{regions:?}");
        for (r, rect) in &got {
            assert_eq!(crate::reaim::fence(&l, window, *r), Some((*rect, true)), "{r:?}");
        }
    });
}
