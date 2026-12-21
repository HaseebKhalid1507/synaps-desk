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
//! - **Either way, nothing else:** no answer, no audit line, no `rev`
//!   move, no other change. STOP and Off end the grant and take the chip.
//!   A disconnect or a reload ends no grant (§4.5): the chip stays, and
//!   the commit's id, sent again on the next connection, is its receipt
//!   again (after a reload, under the new relay's boot), never a second
//!   split.
//!
//! The lane's half (a call queued, a read built and not written, a commit
//! resent, a call held by G2, G4 or G5, across the same four) is
//! `synaps-client`'s `control_family3`, against the pinned relay.

use std::time::Duration;

use cards_spec::control::RelayBoot;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use serde_json::json;
use synaps_client::control::ToDesk;

use super::control_lane_ui_tests::{any, call};
use super::control_route_ui_tests::{ok, panes, rev, split_on, window};
use super::{motion_level, settle};
use crate::app::AppView;
use crate::motion::Level;

/// One call in one turn, no frame after it: its answer.
fn quick(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, mut m: ToDesk) -> Option<synaps_client::control::Reply> {
    if let ToDesk::Call { at, .. } = &mut m {
        *at = cx.executor().now();
    }
    let tx = view.update(cx, |v, _| v.control_inject());
    tx.send(m).unwrap();
    assert!(cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.control_turn(window, cx))).unwrap(), "one turn");
    view.update(cx, |v, _| v.ctl.as_mut().unwrap().kept.pop())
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
    let (w, view) = window(cx);
    split_on(cx, &view, true);
    // Motion on: what the first frame draws is the cut, not a flight.
    motion_level(cx, &view, Level::Full);
    let key = format!("test:trace3-{}-{i:?}-{saved_first}", std::process::id());
    let path = crate::theme::settings_path().expect("the tests' settings file");
    view.update(cx, |v, _| v.tabs_key = Some(key.clone()));
    super::control_trace4_ui_tests::resize(cx, w, 2600.);
    let g = any(cx, w, &view);
    let first = ok(quick(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
    assert_eq!(first["result"]["pane"], "p2", "{what}");
    let tree = view.read_with(cx, |v, _| v.panes.tree.clone());
    let frame = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.frame());
    let saved = |_: &mut TestAppContext| crate::theme::load_layout(&path, &key).map(|l| l.panes.len());
    // The save, `SAVE_DELAY` after the commit, off the UI thread.
    let save = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(crate::app::SAVE_DELAY + Duration::from_millis(50));
        settle(cx, w, 8);
        cx.run_until_parked();
    };
    if saved_first {
        save(cx);
        land(cx, w, &view, &what);
        assert_eq!(saved(cx), Some(2), "{what}: saved as committed, before it");
    }
    let f0 = frame(cx);
    // The injection.
    match i {
        Inject::Stop => view.update(cx, |v, cx| v.control_stop(cx)),
        Inject::Off => view.update(cx, |v, cx| v.control_off(cx)),
        Inject::Disconnect | Inject::Reload => {
            assert_eq!(quick(cx, w, &view, ToDesk::Closed { conn: 1 }), None, "{what}: the connection's end answers nothing");
        }
    }
    let after = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let c = v.ctl.as_ref();
            (c.map(|c| c.desk.audit().pushed()), c.map(|c| c.kept.len()), v.rev(), v.panes.iter().count(), v.control_on())
        })
    };
    let at = after(cx);
    assert_eq!(at.4, !i.ends_grant(), "{what}: the grant ended by STOP or Off alone");
    if saved_first {
        // Its time again: nothing saves another arrangement.
        save(cx);
        assert_eq!(saved(cx), Some(2), "{what}: the saved arrangement kept");
    } else {
        // The first frame: the cut, whole, after STOP or Off.
        let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
        assert!(frame(cx) > f0, "{what}: its first frame");
        if i.ends_grant() {
            view.read_with(cx, |v, _| {
                assert_eq!(v.panes.drawn, tree, "{what}: the first frame drew the committed layout");
                assert!(v.panes.flight.is_none(), "{what}: no geometry goes on");
            });
        }
        assert!(saved(cx).is_none_or(|n| n == 1), "{what}: not saved yet");
        save(cx);
        assert_eq!(saved(cx), Some(2), "{what}: saved as committed");
    }
    land(cx, w, &view, &what);
    view.read_with(cx, |v, _| {
        assert_eq!((&v.panes.tree, &v.panes.drawn), (&tree, &tree), "{what}: the committed layout, drawn");
    });
    // Nothing else happened.
    assert_eq!(after(cx), at, "{what}: no answer, no audit line, no rev move, no other change");
    assert_eq!((panes(cx, &view), rev(cx, &view)), (2, at.2), "{what}");
    assert_eq!(super::control_lane_ui_tests::drawn(cx, w, "control-chip"), !i.ends_grant(), "{what}: the chip while the grant lives");
    if i.ends_grant() {
        return;
    }
    // The same id on the next connection: its receipt again, never a
    // second split. After a reload its answer names the new relay's boot.
    let boot = RelayBoot::mint([3; 16]);
    let mut m = call("pane.split", json!({ "side": "right" }), g, 1);
    if let ToDesk::Call { conn, relay_boot, .. } = &mut m {
        *conn = 2;
        if i == Inject::Reload {
            *relay_boot = boot;
        }
    }
    let again = ok(quick(cx, w, &view, m));
    let mut want = first.clone();
    want["replayed"] = json!(true);
    if i == Inject::Reload {
        want["life"]["relay_boot"] = json!(boot);
    }
    assert_eq!(again, want, "{what}: resent, its receipt");
    assert_eq!((panes(cx, &view), rev(cx, &view)), (2, at.2), "{what}: run once");
    assert_eq!(saved(cx), Some(2), "{what}: saved as committed");
}
