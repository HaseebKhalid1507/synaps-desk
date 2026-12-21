//! The gates (DESIGN v4.1 §4.4) over hand-built layouts: each refuses its
//! own case and nothing else, in order; LAYOUT(Δ) names each part.

use super::*;
use crate::layout::{Clamp, Placed};

const P0: PaneId = PaneId::FIRST;
const P1: PaneId = PaneId::nth(1);
const P2: PaneId = PaneId::nth(2);

/// A window 1600 × 900 under a 40 px bar: the rail open at 240 (from the
/// mark), the right panel at 300, three panes side by side between.
const WINDOW: (f32, f32, f32) = (1600., 900., 40.);

fn pane(id: PaneId, x: f32, w: f32) -> Placed {
    Placed { id, rect: Rect { x, y: 40., w, h: 860. }, drawn: true }
}

fn layout() -> Layout {
    let left = crate::chrome::MARK + 240.;
    Layout {
        rail: Side::Open(240.),
        right: Side::Open(300.),
        right_drawn: true,
        folded: false,
        yields: None,
        clamp: Clamp::Keep,
        panes: vec![pane(P0, left, 300.), pane(P1, left + 300., 300.), pane(P2, left + 600., 300.)],
    }
}

fn world() -> World {
    World {
        focused: P0,
        frozen: vec![],
        attention: [false; 2],
        keys: Holder::None,
        focus_in: [false; 2],
        in_rows: false,
        unsent: vec![],
        under_way: None,
        attaching: vec![],
        lease: None,
        lease_all: false,
        window: WINDOW,
    }
}

fn plan() -> Plan {
    Plan::over(Effects::LAYOUT, layout())
}

#[test]
fn the_codes_are_the_wires() {
    let all = [Code::NotAllowed, Code::Busy, Code::Full, Code::NotFound, Code::Unsupported, Code::BadParams, Code::Internal];
    let wire: Vec<&str> = all.iter().map(|c| c.wire()).collect();
    assert_eq!(wire, ["not_allowed", "busy", "full", "not_found", "unsupported", "bad_params", "internal"]);
    assert_eq!(Refusal::new(Code::Busy, Why::Gesture), Refusal { code: Code::Busy, why: Why::Gesture });
    let whys = [
        Why::FocusedPane,
        Why::NeedsYou,
        Why::UnsentText,
        Why::Gesture,
        Why::InputUnknown,
        Why::KeysUnknown,
        Why::Attaching,
        Why::Restoring,
        Why::Pointer,
        Why::Fold,
        Why::NoRoom,
        Why::Panes,
        Why::Attachments,
        Why::Pane,
        Why::Item,
        Why::Tab,
        Why::NotLive,
        Why::RevealsNotLive,
        Why::SplitOff,
        Why::RailOrRight,
        Why::Tripwire,
    ];
    let wire: Vec<&str> = whys.iter().map(|w| w.wire()).collect();
    let spelt = [
        "focused_pane",
        "needs_you",
        "unsent_text",
        "gesture",
        "gesture",
        "gesture",
        "attaching",
        "restoring",
        "pointer",
        "fold",
        "no_room",
        "panes",
        "attachments",
        "pane",
        "item",
        "tab",
        "not_live",
        "reveals_not_live",
        "split_off",
        "rail_or_right",
        "tripwire",
    ];
    assert_eq!(wire, spelt, "each detail as the wire spells it");
    // Split panes off is its own: `unsupported`, not a `busy` (Shady #217).
    let off = crate::control::SPLIT_OFF;
    assert_eq!((off.code.wire(), off.why), ("unsupported", Why::SplitOff));
    assert_eq!(LEASE.why, Why::Pointer, "G5 is the wire's `busy: pointer`");
    // 6b-3: the buttons not known are a press as far as the wire goes.
    assert_eq!((UNKNOWN_INPUT.code.wire(), UNKNOWN_INPUT.why.wire()), ("busy", "gesture"), "G4's buttons not known");
    assert_eq!(UNKNOWN_INPUT, Refusal::new(Code::Busy, UNKNOWN));
    assert_eq!((ATTACHING.code.wire(), ATTACHING.why.wire()), ("busy", "attaching"), "G4's attach on its way");
}

/// LAYOUT(Δ): a side closing (asked or yielding) and changing width, a
/// right panel no longer drawn, panes moved or not, resized or not (a
/// pane resized is moved too), the fold and a pane's drawn flag; a pane
/// only in one layout is neither moved nor a fold.
#[test]
fn the_delta_names_each_part() {
    let before = layout();
    assert_eq!(delta(&before, &before), Delta::default(), "no change");
    let mut after = before.clone();
    after.rail = Side::Strip;
    after.panes[0].rect.x -= 200.;
    after.panes[0].rect.w += 200.;
    let d = delta(&before, &after);
    assert_eq!(d, Delta { closes: [true, false], changes: [true, false], moved: vec![P0], resized: vec![P0], fold: false });
    // Moved, its size kept; resized each way, in place.
    let mut after = before.clone();
    (after.panes[1].rect.x, after.panes[1].rect.y) = (after.panes[1].rect.x + 10., 60.);
    assert_eq!(delta(&before, &after), Delta { moved: vec![P1], ..Delta::default() }, "moved only");
    for (axis, f) in [("width", (|r: &mut Rect| r.w -= 1.) as fn(&mut Rect)), ("height", |r: &mut Rect| r.h += 1.)] {
        let mut after = before.clone();
        f(&mut after.panes[2].rect);
        assert_eq!(delta(&before, &after), Delta { moved: vec![P2], resized: vec![P2], ..Delta::default() }, "its {axis}");
        assert_eq!(delta(&before, &after).resized, [P2], "its {axis}: resized");
    }
    // Wider, not closed.
    let mut after = before.clone();
    after.right = Side::Open(400.);
    assert_eq!(delta(&before, &after), Delta { closes: [false, false], changes: [false, true], ..Delta::default() });
    // Opened: changed, not closed.
    assert_eq!(delta(&after_strip(), &before).closes, [false, false]);
    assert_eq!(delta(&after_strip(), &before).changes, [true, false]);
    // The right panel no longer drawn (a view alone): it closes.
    let mut after = before.clone();
    after.right_drawn = false;
    assert_eq!(delta(&before, &after), Delta { closes: [false, true], changes: [false, true], ..Delta::default() });
    // A strip not drawn and not drawn after: no change.
    let mut a = before.clone();
    (a.right, a.right_drawn) = (Side::Strip, false);
    let mut b = a.clone();
    b.right = Side::Open(300.);
    assert_eq!(delta(&a, &b), Delta::default(), "undrawn either way");
    // The fold; a pane's drawn flag alone.
    let mut after = before.clone();
    after.folded = true;
    assert!(delta(&before, &after).fold);
    let mut after = before.clone();
    after.panes[2].drawn = false;
    assert_eq!(delta(&before, &after), Delta { fold: true, ..Delta::default() });
    // A pane only before (closed) or only after (split): neither.
    let mut after = before.clone();
    after.panes.remove(1);
    assert_eq!(delta(&before, &after), Delta::default());
    assert_eq!(delta(&after, &before), Delta::default());
}

fn after_strip() -> Layout {
    let mut l = layout();
    l.rail = Side::Strip;
    l
}

/// Each gate refuses its own case, and the same case without its
/// trigger is admitted.
#[test]
fn each_gate_refuses_its_own_case_and_only_it() {
    assert_eq!(admit(&world(), &plan()), Ok(()), "the base case");
    // G1: each effect on the focused pane; the other panes' are fine.
    for (name, f) in [
        ("show", (|p: &mut Plan, id| p.show.push(id)) as fn(&mut Plan, PaneId)),
        ("add", |p: &mut Plan, id| p.add.push(id)),
        ("remove", |p: &mut Plan, id| p.remove.push(id)),
        ("scroll", |p: &mut Plan, id| p.scroll.push(id)),
    ] {
        let mut p = plan();
        f(&mut p, P0);
        assert_eq!(admit(&world(), &p), Err(FOCUSED_PANE), "G1: {name} of the focused pane");
        let mut p = plan();
        f(&mut p, P1);
        assert_eq!(admit(&world(), &p), Ok(()), "{name} of another pane");
        // G2: of a frozen pane.
        let w = World { frozen: vec![P1], ..world() };
        assert_eq!(admit(&w, &p), Err(NEEDS_YOU), "G2: {name} of a frozen pane");
        let w = World { frozen: vec![P2], ..world() };
        assert_eq!(admit(&w, &p), Ok(()), "{name}: another pane is frozen");
    }
    // G1: a layout change that moves and resizes the focused pane is fine,
    // its rows not holding the keys (`g1_refuses_resizing_the_focused_pane_while_its_rows_have_the_keys`).
    let mut p = plan();
    p.after.panes[0].rect.w += 50.;
    assert_eq!(admit(&world(), &p), Ok(()), "the focused pane resized");
    // G2: unless it's frozen; any pane moved that's frozen.
    for id in [P0, P1] {
        let mut p = plan();
        p.after.panes[id_ix(id)].rect.x += 1.;
        assert_eq!(admit(&World { frozen: vec![id], ..world() }, &p), Err(NEEDS_YOU), "G2: {id:?} moved");
    }
    // Sides: closing with the focus holder (G1), or attention (G2); a
    // side that changes width, or opens, holding either: fine.
    let mut closes = plan();
    closes.after.rail = Side::Strip;
    let mut wider = plan();
    wider.after.rail = Side::Open(300.);
    let mut opens = plan();
    opens.before.rail = Side::Strip;
    for s in [RAIL, RIGHT] {
        let mut focus_in = [false; 2];
        focus_in[s] = true;
        let mut attention = [false; 2];
        attention[s] = true;
        let mut closes = closes.clone();
        let mut wider = wider.clone();
        let mut opens = opens.clone();
        if s == RIGHT {
            (closes.after.rail, closes.after.right) = (Side::Open(240.), Side::Strip);
            (wider.after.rail, wider.after.right) = (Side::Open(240.), Side::Open(400.));
            (opens.before.rail, opens.before.right) = (Side::Open(240.), Side::Strip);
        }
        assert_eq!(admit(&World { focus_in, ..world() }, &closes), Err(FOCUSED_PANE), "G1: side {s} closes");
        assert_eq!(admit(&World { attention, ..world() }, &closes), Err(NEEDS_YOU), "G2: side {s} closes");
        assert_eq!(admit(&world(), &closes), Ok(()), "side {s} closes, holding neither");
        for p in [&wider, &opens] {
            assert_eq!(admit(&World { focus_in, attention, ..world() }, p), Ok(()), "side {s} doesn't close");
        }
    }
    // G3: a removed pane holding unsent text; one not removed may hold it.
    let mut p = plan();
    p.remove.push(P1);
    assert_eq!(admit(&World { unsent: vec![P1], ..world() }, &p), Err(UNSENT_TEXT), "G3");
    assert_eq!(admit(&World { unsent: vec![P2], ..world() }, &p), Ok(()));
    // G4.
    assert_eq!(admit(&World { under_way: Some(GESTURE), ..world() }, &plan()), Err(Refusal::new(Code::Busy, GESTURE)), "G4");
    // G4's attaching: a SHOW into a pane with the user's attach on its
    // way; a SHOW elsewhere, or anything but a SHOW there, is fine.
    let attaching = World { attaching: vec![P1], ..world() };
    let mut shows = plan();
    shows.show.push(P1);
    assert_eq!(admit(&attaching, &shows), Err(ATTACHING), "G4: shows into P1, attaching");
    assert_eq!(admit(&World { attaching: vec![P2], ..world() }, &shows), Ok(()), "G4: another pane attaching");
    assert_eq!(admit(&world(), &shows), Ok(()), "G4: nothing attaching");
    // A show that keeps P1's attach (its store has the chat) joins it;
    // keeping another pane's doesn't.
    assert_eq!(admit(&attaching, &Plan { keeps: vec![P1], ..shows.clone() }), Ok(()), "G4: the show keeps P1's attach");
    assert_eq!(admit(&attaching, &Plan { keeps: vec![P2], ..shows.clone() }), Err(ATTACHING), "G4: it keeps P2's, not P1's");
    for (name, f) in [
        ("add", (|p: &mut Plan| p.add.push(P1)) as fn(&mut Plan)),
        ("remove", |p: &mut Plan| p.remove.push(P1)),
        ("scroll", |p: &mut Plan| p.scroll.push(P1)),
        ("move", |p: &mut Plan| p.after.panes[1].rect.x += 1.),
    ] {
        let mut p = plan();
        f(&mut p);
        assert_eq!(admit(&attaching, &p), Ok(()), "G4: a {name} of P1 doesn't show into it");
    }
    // G7: the fold, a pane's drawn flag.
    let mut p = plan();
    p.after.folded = true;
    assert_eq!(admit(&world(), &p), Err(FOLD), "G7: folds");
    let mut p = plan();
    p.before.panes[2].drawn = false;
    assert_eq!(admit(&world(), &p), Err(FOLD), "G7: a pane drawn again");
}

/// G1's rows rule (I4): with the keys in the focused pane's rows, any
/// plan that changes that pane's width or height is refused, grown or
/// shrunk, on either axis, whatever the plan names (a side closing or
/// opening, another pane's removal); one that moves it with its size
/// kept, leaves it be, or resizes another pane is not. The keys anywhere
/// else, none is. Only the rows of the pane with the keys count, and G2
/// still reads every pane moved, resized or not.
#[test]
fn g1_refuses_resizing_the_focused_pane_while_its_rows_have_the_keys() {
    let rows = World { keys: Holder::Pane(P0), in_rows: true, ..world() };
    let of_p0 = |f: fn(&mut Rect)| {
        let mut p = plan();
        f(&mut p.after.panes[0].rect);
        p
    };
    for (name, p, refused) in [
        ("wider", of_p0(|r| r.w += 50.), true),
        ("narrower", of_p0(|r| r.w -= 50.), true),
        ("taller", of_p0(|r| r.h += 50.), true),
        ("shorter", of_p0(|r| r.h -= 50.), true),
        ("moved and narrower", of_p0(|r| (r.x, r.w) = (r.x + 50., r.w - 50.)), true),
        ("a hair wider", of_p0(|r| r.w += 0.25), true),
        ("moved, its size kept", of_p0(|r| (r.x, r.y) = (r.x + 50., r.y + 20.)), false),
        ("untouched", plan(), false),
    ] {
        let want = if refused { Err(FOCUSED_PANE) } else { Ok(()) };
        assert_eq!(admit(&rows, &p), want, "{name}, its rows holding the keys");
        assert_eq!(admit(&world(), &p), Ok(()), "{name}, the keys elsewhere");
    }
    // Another pane resized, the focused pane's size kept.
    let mut p = plan();
    p.after.panes[1].rect.w += 50.;
    assert_eq!(admit(&rows, &p), Ok(()), "another pane resized");
    // Indirect: a side closing or opening that resizes the focused pane,
    // and another pane's removal that grows it.
    let mut closes = plan();
    closes.after.rail = Side::Strip;
    (closes.after.panes[0].rect.x, closes.after.panes[0].rect.w) = (closes.after.panes[0].rect.x - 200., 500.);
    let mut opens = plan();
    opens.before.rail = Side::Strip;
    (opens.before.panes[0].rect.x, opens.before.panes[0].rect.w) = (opens.before.panes[0].rect.x - 200., 500.);
    let mut removes = plan();
    removes.remove.push(P1);
    removes.after.panes.remove(1);
    removes.after.panes[0].rect.w = 600.;
    for (name, p) in [("the rail closing", &closes), ("the rail opening", &opens), ("P1's removal", &removes)] {
        assert_eq!(admit(&rows, p), Err(FOCUSED_PANE), "{name} resizes the focused pane, its rows holding the keys");
        assert_eq!(admit(&world(), p), Ok(()), "{name}, the keys elsewhere");
    }
    // The pane with the keys is the one read: P1's rows holding them, P0
    // resized is fine, P1 resized is not.
    let p1 = World { focused: P1, keys: Holder::Pane(P1), ..rows.clone() };
    assert_eq!(admit(&p1, &of_p0(|r| r.w += 50.)), Ok(()), "P0 resized, P1's rows holding the keys");
    let mut p = plan();
    p.after.panes[1].rect.h -= 50.;
    assert_eq!(admit(&p1, &p), Err(FOCUSED_PANE), "P1 resized, its rows holding the keys");
    // G2 still reads every pane moved, resized or only moved.
    for (name, p) in [("resized", of_p0(|r| r.w += 50.)), ("moved only", of_p0(|r| r.x += 50.))] {
        assert_eq!(admit(&World { focused: P1, frozen: vec![P0], ..world() }, &p), Err(NEEDS_YOU), "G2: P0 frozen, {name}");
    }
}

/// A SHOW, an ADD, a REMOVE and a SCROLL of pane `id`, the layout kept.
fn touching(id: PaneId) -> [(&'static str, Plan); 4] {
    let (mut show, mut add, mut remove, mut scroll) = (plan(), plan(), plan(), plan());
    show.show.push(id);
    add.add.push(id);
    remove.remove.push(id);
    scroll.scroll.push(id);
    [("show", show), ("add", add), ("remove", remove), ("scroll", scroll)]
}

/// G1 at admission (Shady's ruling on #268, "G1 ruling" (b)): the pane
/// with the keys is protected as well as the selected one, while the
/// model hasn't followed them. A SHOW, ADD, REMOVE or SCROLL of either is
/// refused, a third pane's admitted. The keys in no pane: the selected
/// pane alone.
#[test]
fn g1_protects_the_pane_with_the_keys_and_the_selected_one() {
    let mismatch = World { focused: P0, keys: Holder::Pane(P1), ..world() };
    for (name, p) in touching(P1) {
        assert_eq!(admit(&mismatch, &p), Err(FOCUSED_PANE), "{name} P1, the keys in it");
        assert_eq!(admit(&world(), &p), Ok(()), "{name} P1, the keys in no pane");
    }
    for (name, p) in touching(P0) {
        assert_eq!(admit(&mismatch, &p), Err(FOCUSED_PANE), "{name} P0, still selected");
        assert_eq!(admit(&world(), &p), Err(FOCUSED_PANE), "{name} P0, selected, the keys in no pane");
    }
    for (name, p) in touching(P2) {
        assert_eq!(admit(&mismatch, &p), Ok(()), "{name} P2, no one's");
    }
}

/// G1's rows rule reads the rows of the pane with the keys, selected or
/// not (Shady's ruling on #268: the pane and its rows read together).
/// P1's rows holding them while P0 is selected: P1 resized on one axis
/// alone is refused; P1 moved with its size kept, or P0 resized, is not.
/// The keys in P1 but not its rows (its composer): every one admitted.
#[test]
fn g1s_rows_rule_reads_the_pane_with_the_keys() {
    let rows = World { focused: P0, keys: Holder::Pane(P1), in_rows: true, ..world() };
    let of = |i: usize, f: fn(&mut Rect)| {
        let mut p = plan();
        f(&mut p.after.panes[i].rect);
        p
    };
    for (name, p, refused) in [
        ("P1 wider", of(1, |r| r.w += 50.), true),
        ("P1 shorter", of(1, |r| r.h -= 50.), true),
        ("P1 moved, its size kept", of(1, |r| r.x += 50.), false),
        ("P0 wider", of(0, |r| r.w += 50.), false),
    ] {
        let want = if refused { Err(FOCUSED_PANE) } else { Ok(()) };
        assert_eq!(admit(&rows, &p), want, "{name}, P1's rows holding the keys");
        assert_eq!(admit(&World { in_rows: false, ..rows.clone() }, &p), Ok(()), "{name}, P1's composer holding them");
    }
}

/// Where the keys are not known (no owner made, or a holder the frame
/// last drawn didn't draw): a plan that names or resizes any pane is held,
/// `busy: gesture`, after G1's refusal of the selected pane; one that
/// names none and resizes none (a pane only moved, or nothing) is not.
#[test]
fn a_holder_not_known_holds_a_plan_on_any_pane() {
    let unknown = World { keys: Holder::Unknown, ..world() };
    assert_eq!((KEYS_UNKNOWN.code.wire(), KEYS_UNKNOWN.why.wire()), ("busy", "gesture"));
    for (name, p) in touching(P2) {
        assert_eq!(admit(&unknown, &p), Err(KEYS_UNKNOWN), "{name} P2");
    }
    for (name, p) in touching(P0) {
        assert_eq!(admit(&unknown, &p), Err(FOCUSED_PANE), "{name} P0: G1's, the selected pane");
    }
    let mut wider = plan();
    wider.after.panes[2].rect.w += 50.;
    assert_eq!(admit(&unknown, &wider), Err(KEYS_UNKNOWN), "P2 wider");
    let mut taller = plan();
    taller.after.panes[2].rect.h += 50.;
    assert_eq!(admit(&unknown, &taller), Err(KEYS_UNKNOWN), "P2 taller");
    let mut moved = plan();
    moved.after.panes[2].rect.x += 50.;
    assert_eq!(admit(&unknown, &moved), Ok(()), "P2 moved only");
    assert_eq!(admit(&unknown, &plan()), Ok(()), "nothing named or resized");
}

fn id_ix(id: PaneId) -> usize {
    [P0, P1, P2].iter().position(|p| *p == id).unwrap()
}

/// G5: the lease over a region the plan changes, before or after, to the
/// pixel at its edges; over one it doesn't change: fine.
#[test]
fn the_lease_holds_the_regions_a_plan_changes() {
    let lease = |at: (f32, f32), p: &Plan| admit(&World { lease: Some(at), ..world() }, p);
    // A scroll of P1 (x from mark + 540, 300 wide; y from 40).
    let x1 = crate::chrome::MARK + 540.;
    let mut p = plan();
    p.scroll.push(P1);
    assert_eq!(lease((x1, 40.), &p), Err(LEASE), "its top left corner");
    assert_eq!(lease((x1 + 299.9, 899.9), &p), Err(LEASE), "just inside its far corner");
    assert_eq!(lease((x1 - 0.1, 100.), &p), Ok(()), "just left of it");
    assert_eq!(lease((x1 + 300., 100.), &p), Ok(()), "its right edge is the next pane's");
    assert_eq!(lease((x1 + 10., 39.9), &p), Ok(()), "above it");
    assert_eq!(lease((x1 + 10., 900.), &p), Ok(()), "below it");
    assert_eq!(admit(&world(), &p), Ok(()), "no lease");
    // A pane moved: where it was and where it goes.
    let mut p = plan();
    p.after.panes[2].rect.x += 100.;
    let x2 = crate::chrome::MARK + 840.;
    assert_eq!(lease((x2 + 50., 100.), &p), Err(LEASE), "where it was");
    assert_eq!(lease((x2 + 350., 100.), &p), Err(LEASE), "where it goes");
    assert_eq!(lease((x1 + 50., 100.), &p), Ok(()), "a pane that stays");
    // The sides: the rail from the mark, the right panel at the window's
    // right edge; each only when it changes.
    let rail = (crate::chrome::MARK + 10., 100.);
    let right = (1600. - 10., 100.);
    let mut p = plan();
    p.after.rail = Side::Open(300.);
    assert_eq!(lease(rail, &p), Err(LEASE), "the rail changes");
    assert_eq!(lease(right, &p), Ok(()), "the right panel doesn't");
    assert_eq!(lease((crate::chrome::MARK - 0.1, 100.), &p), Ok(()), "the mark isn't the rail");
    let mut p = plan();
    p.after.right = Side::Open(250.);
    assert_eq!(lease(right, &p), Err(LEASE), "the right panel changes");
    assert_eq!(lease((1600. - 299.9, 100.), &p), Err(LEASE), "its left edge, before");
    assert_eq!(lease((1600. - 300.1, 100.), &p), Ok(()), "left of it");
    assert_eq!(lease(rail, &p), Ok(()), "the rail doesn't");
    // The regions themselves: each side from under the bar to the
    // window's bottom edge, before and after.
    let m = crate::chrome::MARK;
    let mut p = plan();
    p.after.rail = Side::Open(300.);
    let d = delta(&p.before, &p.after);
    let rail_at = |w: f32| Rect { x: m, y: 40., w, h: 860. };
    assert_eq!(regions(&world(), &p, &d), [rail_at(240.), rail_at(300.)], "the rail, before and after");
    let mut p = plan();
    p.after.right = Side::Open(250.);
    let d = delta(&p.before, &p.after);
    let right_at = |w: f32| Rect { x: 1600. - w, y: 40., w, h: 860. };
    assert_eq!(regions(&world(), &p, &d), [right_at(300.), right_at(250.)], "the right panel, before and after");
    // A detach or an attach changes the rail's rows.
    for e in [Effects::DETACH, Effects::ATTACH] {
        let p = Plan::over(e, layout());
        assert_eq!(lease(rail, &p), Err(LEASE), "the rail's rows: {:?}", e.names());
        assert_eq!(lease(right, &p), Ok(()), "not the right panel's");
    }
}

/// The order: a refusal no retry changes (G1) before what may clear, and
/// those as §4.4 lists them (G7, G2, G3, G4, G5); in G4, what's under way
/// in the window before an attach on its way in a pane.
#[test]
fn the_gates_are_judged_in_order() {
    let mut p = plan();
    p.remove.push(P0);
    p.show.push(P1);
    p.after.folded = true;
    let all = World {
        frozen: vec![P0],
        unsent: vec![P0],
        under_way: Some(GESTURE),
        attaching: vec![P1],
        lease: Some((crate::chrome::MARK + 250., 100.)),
        ..world()
    };
    assert_eq!(admit(&all, &p), Err(FOCUSED_PANE));
    let all = World { focused: P2, ..all };
    assert_eq!(admit(&all, &p), Err(FOLD));
    p.after.folded = false;
    assert_eq!(admit(&all, &p), Err(NEEDS_YOU));
    let all = World { frozen: vec![], ..all };
    assert_eq!(admit(&all, &p), Err(UNSENT_TEXT));
    let all = World { unsent: vec![], ..all };
    assert_eq!(admit(&all, &p), Err(Refusal::new(Code::Busy, GESTURE)));
    assert_eq!(admit(&World { under_way: Some(UNKNOWN), ..all.clone() }, &p), Err(UNKNOWN_INPUT), "the buttons not known: G4");
    let all = World { under_way: None, ..all };
    assert_eq!(admit(&all, &p), Err(ATTACHING));
    let all = World { attaching: vec![], ..all };
    assert_eq!(admit(&all, &p), Err(LEASE));
    assert_eq!(admit(&World { lease: None, ..all }, &p), Ok(()));
}

/// G5 with the pointer's place not known (6b-3: X11's answer said the
/// buttons, not where the pointer was): a plan that changes any region,
/// wherever, is held; one that changes none isn't. The lease at a point
/// still holds as it does beside it.
#[test]
fn the_lease_everywhere_holds_every_region_a_plan_changes() {
    let all = World { lease_all: true, ..world() };
    let mut scroll = plan();
    scroll.scroll.push(P1);
    assert_eq!(admit(&all, &scroll), Err(LEASE), "a scroll of P1");
    let mut moved = plan();
    moved.after.panes[2].rect.x += 100.;
    assert_eq!(admit(&all, &moved), Err(LEASE), "a pane moved");
    assert_eq!(admit(&all, &plan()), Ok(()), "a plan that changes no region");
    assert_eq!(admit(&world(), &scroll), Ok(()), "neither lease");
    let x1 = crate::chrome::MARK + 540.;
    let point = World { lease: Some((x1 + 10., 100.)), ..world() };
    assert_eq!(admit(&point, &scroll), Err(LEASE), "the point's, over P1");
    assert_eq!(admit(&World { lease: Some((x1 - 10., 100.)), ..world() }, &scroll), Ok(()), "the point's, beside it");
    assert_eq!(admit(&World { lease: Some((x1 - 10., 100.)), ..all }, &scroll), Err(LEASE), "both: everywhere");
}
