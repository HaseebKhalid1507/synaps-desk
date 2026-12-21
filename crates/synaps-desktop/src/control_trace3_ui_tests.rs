//! App control's trace family 3, the window's half (DESIGN v4.1 §4.5,
//! §6): STOP, the grant's end (Off), a disconnect and a reload, each
//! injected after a commit, before its first frame and its save, and
//! again once its save has finished (Shady #236 R1's save-completion
//! matrix).
//!
//! - **Before the save:** the committed arrangement is saved `SAVE_DELAY`
//!   after the commit whatever came, and the first frame draws it. After
//!   STOP or Off it draws the cut whole (no geometry goes on).
//! - **After the save:** what was saved stays saved, and the layout stays
//!   as it was. Nothing saves another arrangement.
//! - **What the file keeps** is the committed layout, decoded whole (its
//!   tree, axis and shares, its focus, each pane's tabs) and compared with
//!   `layout_now` taken at the commit ([`saved_is`]): at the first save,
//!   through every later save's time, after a replay. Never a pane count
//!   (Shady #267 B1).
//! - **Either way, nothing else:** no answer, no audit line, no `rev`
//!   move, the layout as committed ([`Quiet`]), against a baseline taken
//!   *before* the injection, right after it and through the frame, the
//!   save and the landing (Shady #267 B2). STOP and Off end the grant and
//!   take the chip, checked apart.
//!   A disconnect or a reload ends no grant (§4.5): the chip stays, and
//!   the commit's id, sent again on the next connection, is its receipt
//!   again (after a reload, under the new relay's boot), never a second
//!   split.
//!
//! The lane's half (a call queued, a read built and not written, a commit
//! resent, a call held by G2, G4 or G5, across the same four) is
//! `synaps-client`'s `control_family3`, against the pinned relay.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cards_spec::control::{GrantId, RelayBoot};
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use serde_json::{Value, json};
use synaps_client::control::{Reply, ToDesk};

use super::control_lane_ui_tests::{any, call};
use super::control_route_ui_tests::{ok, panes, rev, split_on, window};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::motion::Level;

/// `m` in one turn, no frame after it; its answers left where they are
/// (`Ctl::kept`), for [`Quiet`] to see.
fn turn(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, m: ToDesk) {
    let tx = view.update(cx, |v, _| v.control_inject());
    tx.send(m).unwrap();
    assert!(cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap(), "one turn");
}

/// One call in one turn, no frame after it: its answer.
fn quick(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, mut m: ToDesk) -> Option<Reply> {
    if let ToDesk::Call { at, .. } = &mut m {
        *at = cx.executor().now();
    }
    turn(cx, w, view, m);
    view.update(cx, |v, _| v.ctl.as_mut().unwrap().kept.pop())
}

/// What must not move around an injection (Shady #267 B2): the answers
/// the window sent, the audit's lines, `rev`, and the user's layout as the
/// settings file keeps it. Taken before the injection. The grant is apart
/// (STOP and Off end it), and so is STOP's epoch.
#[derive(Clone, Debug, PartialEq)]
struct Quiet {
    answers: Option<usize>,
    audit: Option<u64>,
    rev: u64,
    layout: crate::theme::Layout,
}

impl Quiet {
    fn of(cx: &mut TestAppContext, view: &Entity<AppView>) -> Quiet {
        view.read_with(cx, |v, _| {
            let c = v.ctl.as_ref();
            Quiet { answers: c.map(|c| c.kept.len()), audit: c.map(|c| c.desk.audit().pushed()), rev: v.rev(), layout: v.layout_now() }
        })
    }

    /// What moved since `before`, by name.
    fn moved(&self, before: &Quiet) -> Vec<&'static str> {
        let mut m = Vec::new();
        if self.answers != before.answers {
            m.push("answers");
        }
        if self.audit != before.audit {
            m.push("audit");
        }
        if self.rev != before.rev {
            m.push("rev");
        }
        if self.layout != before.layout {
            m.push("layout");
        }
        m
    }
}

/// Nothing [`Quiet`] keeps moved since `before`.
fn quiet(cx: &mut TestAppContext, view: &Entity<AppView>, before: &Quiet, what: &str, when: &str) {
    let now = Quiet::of(cx, view);
    let moved = now.moved(before);
    assert!(moved.is_empty(), "{what}, {when}: {moved:?} moved, {before:?} → {now:?}");
}

/// The layout saved under `key`, decoded whole, is `want` (Shady #267 B1):
/// its tree (axis, shares), its focus and every pane's tabs, never only
/// its pane count.
fn saved_is(path: &Path, key: &str, want: &crate::theme::Layout) -> Result<(), String> {
    match crate::theme::load_layout(path, key) {
        Some(l) if l == *want => Ok(()),
        Some(l) => Err(format!("saved {l:?}, not {want:?}")),
        None => Err(format!("nothing saved, not {want:?}")),
    }
}

/// The save's time: `SAVE_DELAY` (and a little) on, its write off the UI
/// thread done.
fn save_time(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.executor().advance_clock(crate::app::SAVE_DELAY + Duration::from_millis(50));
    settle(cx, w, 8);
    cx.run_until_parked();
}

/// A window with split panes, Motion on and Any on, and an agent's split
/// committed (`pane.split` right: `p2`), before its first frame and its
/// save.
struct Split {
    w: AnyWindowHandle,
    view: Entity<AppView>,
    g: GrantId,
    /// The commit's answer, and its outcome.
    reply: Reply,
    first: Value,
    /// The tree it committed, and the layout the file should keep, both
    /// taken at the commit.
    tree: crate::split::Node,
    committed: crate::theme::Layout,
    path: PathBuf,
    key: String,
}

fn split(cx: &mut TestAppContext, label: &str) -> Split {
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    // Motion on: what the first frame draws is the cut, not a flight.
    motion_level(cx, &view, Level::Full);
    let key = format!("test:trace3-{}-{label}", std::process::id());
    let path = crate::theme::settings_path().expect("the tests' settings file");
    view.update(cx, |v, _| v.tabs_key = Some(key.clone()));
    super::control_trace4_ui_tests::resize(cx, w, 2600.);
    let g = any(cx, w, &view);
    let reply = quick(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)).expect("answered");
    let first = ok(Some(reply.clone()));
    assert_eq!(first["result"]["pane"], "p2", "{label}");
    let (tree, committed) = view.read_with(cx, |v, _| (v.panes.tree.clone(), v.layout_now()));
    assert_eq!(committed.panes.len(), 2, "{label}: the split's two panes");
    Split { w, view, g, reply, first, tree, committed, path, key }
}

/// What reaches the window around a commit's save.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Inject {
    Stop,
    Off,
    /// The lane's connection to the relay ends (`ToDesk::Closed`); the
    /// next call comes on another.
    Disconnect,
    /// The relay's process ends and starts again: the connection ends,
    /// and the next call comes on another from a relay of a new boot.
    Reload,
}

impl Inject {
    /// It ends the grant: STOP or Off.
    fn ends_grant(self) -> bool {
        matches!(self, Inject::Stop | Inject::Off)
    }
}

#[gpui_kit::test]
fn after_stop_only_the_cut_and_the_save(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Stop, false);
}

#[gpui_kit::test]
fn after_off_only_the_cut_and_the_save(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Off, false);
}

#[gpui_kit::test]
fn after_a_disconnect_before_the_save_the_commit_saved_and_its_receipt_again(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Disconnect, false);
}

#[gpui_kit::test]
fn after_a_reload_before_the_save_the_commit_saved_and_its_receipt_again(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Reload, false);
}

#[gpui_kit::test]
fn stop_after_the_save_leaves_it_saved(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Stop, true);
}

#[gpui_kit::test]
fn off_after_the_save_leaves_it_saved(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Off, true);
}

#[gpui_kit::test]
fn a_disconnect_after_the_save_leaves_it_saved_and_its_receipt_again(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Disconnect, true);
}

#[gpui_kit::test]
fn a_reload_after_the_save_leaves_it_saved_and_its_receipt_again(cx: &mut TestAppContext) {
    around_the_save(cx, Inject::Reload, true);
}

/// Frames until the layout's change in flight has landed (Motion on, a
/// spring with no fixed length), within 3 s of the test's clock.
fn land(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, what: &str) {
    for _ in 0..180 {
        if view.read_with(cx, |v, _| v.panes.flight.is_none()) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(16));
        settle(cx, w, 2);
    }
    panic!("{what}: the split never landed");
}

/// A split committed; `i` before its first frame and its save, or once
/// it has been saved (`saved_first`).
fn around_the_save(cx: &mut TestAppContext, i: Inject, saved_first: bool) {
    let what = format!("{i:?}, {}", if saved_first { "after the save" } else { "before the first frame and the save" });
    let s = split(cx, &format!("{i:?}-{saved_first}"));
    let (w, view) = (s.w, &s.view);
    let saved = |when: &str| saved_is(&s.path, &s.key, &s.committed).unwrap_or_else(|e| panic!("{what}, {when}: {e}"));
    let frame = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.frame());
    if saved_first {
        save_time(cx, w);
        land(cx, w, view, &what);
        saved("its save, before the injection");
    }
    // Before the injection: what must not move, and the grant.
    let before = Quiet::of(cx, view);
    assert_eq!(before.layout, s.committed, "{what}: the committed layout, before it");
    assert!(view.read_with(cx, |v, _| v.control_on()), "{what}: the grant, before it");
    let f0 = frame(cx);
    match i {
        Inject::Stop => view.update(cx, |v, cx| v.control_stop(cx)),
        Inject::Off => view.update(cx, |v, cx| v.control_off(cx)),
        Inject::Disconnect | Inject::Reload => turn(cx, w, view, ToDesk::Closed { conn: 1 }),
    }
    // Right after it, in its own turn: nothing moved. The grant apart.
    quiet(cx, view, &before, &what, "right after it");
    assert_eq!(view.read_with(cx, |v, _| v.control_on()), !i.ends_grant(), "{what}: the grant ended by STOP or Off alone");
    if saved_first {
        // Its time again: nothing saves another arrangement.
        save_time(cx, w);
        saved("its save's time again");
        quiet(cx, view, &before, &what, "through its save's time again");
    } else {
        // The first frame: the cut, whole, after STOP or Off.
        let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
        assert!(frame(cx) > f0, "{what}: its first frame");
        if i.ends_grant() {
            view.read_with(cx, |v, _| {
                assert_eq!(v.panes.drawn, s.tree, "{what}: the first frame drew the committed layout");
                assert!(v.panes.flight.is_none(), "{what}: no geometry goes on");
            });
        }
        quiet(cx, view, &before, &what, "after its first frame");
        assert_ne!(crate::theme::load_layout(&s.path, &s.key).as_ref(), Some(&s.committed), "{what}: not saved yet");
        save_time(cx, w);
        saved("its first save");
        quiet(cx, view, &before, &what, "through its save");
    }
    land(cx, w, view, &what);
    view.read_with(cx, |v, _| {
        assert_eq!((&v.panes.tree, &v.panes.drawn), (&s.tree, &s.tree), "{what}: the committed layout, drawn");
    });
    quiet(cx, view, &before, &what, "landed");
    assert_eq!(panes(cx, view), 2, "{what}");
    assert_eq!(super::control_lane_ui_tests::drawn(cx, w, "control-chip"), !i.ends_grant(), "{what}: the chip while the grant lives");
    if i.ends_grant() {
        return;
    }
    // The same id on the next connection: its receipt again, never a
    // second split. After a reload its answer names the new relay's boot.
    let boot = RelayBoot::mint([3; 16]);
    let mut m = call("pane.split", json!({ "side": "right" }), s.g, 1);
    if let ToDesk::Call { conn, relay_boot, .. } = &mut m {
        *conn = 2;
        if i == Inject::Reload {
            *relay_boot = boot;
        }
    }
    let again = ok(quick(cx, w, view, m));
    let mut want = s.first.clone();
    want["replayed"] = json!(true);
    if i == Inject::Reload {
        want["life"]["relay_boot"] = json!(boot);
    }
    assert_eq!(again, want, "{what}: resent, its receipt");
    assert_eq!((panes(cx, view), rev(cx, view)), (2, before.rev), "{what}: run once");
    assert_eq!(view.read_with(cx, |v, _| v.layout_now()), s.committed, "{what}: the layout as committed, after the replay");
    saved("after the replay");
}

/// The oracles' own controls (Shady #267 B1, B2).
///
/// - A saved layout of the same two panes arranged otherwise (the split's
///   axis turned, or the other pane focused) fails [`saved_is`], where a
///   pane count passes it.
/// - A side effect made at STOP, after the baseline was taken (an answer
///   sent, an audit line, a `rev` move), is what [`Quiet`] reports, by
///   name, never taken in as the baseline.
#[gpui_kit::test]
fn the_oracles_catch_another_arrangement_and_a_side_effect_at_stop(cx: &mut TestAppContext) {
    let s = split(cx, "controls");
    let (w, view) = (s.w, &s.view);
    save_time(cx, w);
    land(cx, w, view, "controls");
    saved_is(&s.path, &s.key, &s.committed).expect("saved as committed");
    // B1: the same two panes, arranged otherwise.
    let mut turned = s.committed.clone();
    let crate::theme::LayoutNode::Split { axis, .. } = &mut turned.tree else { panic!("a split: {:?}", s.committed.tree) };
    *axis = if *axis == crate::split::Axis::Row { crate::split::Axis::Column } else { crate::split::Axis::Row };
    let mut refocused = s.committed.clone();
    refocused.focused = 1 - refocused.focused;
    for (name, other) in [("the split's axis turned", &turned), ("the other pane focused", &refocused)] {
        assert_ne!(other, &s.committed, "{name}");
        crate::theme::save_layout(&s.path, &s.key, other).expect("written");
        assert_eq!(crate::theme::load_layout(&s.path, &s.key).map(|l| l.panes.len()), Some(2), "{name}: a pane count passes it");
        let e = saved_is(&s.path, &s.key, &s.committed).expect_err(name);
        assert!(e.starts_with("saved "), "{name}: {e}");
    }
    crate::theme::save_layout(&s.path, &s.key, &s.committed).expect("written");
    saved_is(&s.path, &s.key, &s.committed).expect("as committed again");
    // B2: the baseline before STOP; STOP alone moves none of it.
    let before = Quiet::of(cx, view);
    view.update(cx, |v, cx| v.control_stop(cx));
    assert_eq!(Quiet::of(cx, view).moved(&before), Vec::<&str>::new(), "STOP alone");
    // An answer sent at it.
    view.update(cx, |v, _| v.ctl.as_mut().expect("its control").kept.push(s.reply.clone()));
    assert_eq!(Quiet::of(cx, view).moved(&before), ["answers"], "an answer at STOP");
    view.update(cx, |v, _| v.ctl.as_mut().expect("its control").kept.pop());
    // An audit line: a call's turn at it (STOP closed the queue; a new
    // one), its answer taken, so the line alone.
    view.update(cx, |v, _| v.ctl.as_mut().expect("its control").inject = None);
    assert!(quick(cx, w, view, call("state", json!({}), s.g, 2)).is_some(), "answered");
    assert_eq!(Quiet::of(cx, view).moved(&before), ["audit"], "an audit line at STOP");
    // A `rev` move: the rail, which the saved layout doesn't keep.
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.app_act(crate::palette::AppAct::ToggleRail, window, cx))).unwrap();
    settle(cx, w, 8);
    assert_eq!(Quiet::of(cx, view).moved(&before), ["audit", "rev"], "a rev move at STOP");
}
