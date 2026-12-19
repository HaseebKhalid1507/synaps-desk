//! App control's trace family 3, the window's half (DESIGN v4.1 §4.5,
//! §6): STOP, or the grant's end, injected after a commit and before its
//! first frame, and before its save. After it only §4.5's things happen:
//! the first frame draws the committed cut (no geometry goes on), and the
//! committed arrangement is saved `SAVE_DELAY` later. Nothing else: no
//! answer, no audit line, no `rev` move, no chip, no other change. The
//! lane's half (a call queued, a read built and not written, a commit
//! resent, across STOP, Off, a disconnect and a reload) is
//! `synaps-client`'s `control_family3`, against the pinned relay.

use std::time::Duration;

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

#[gpui_kit::test]
fn after_stop_only_the_cut_and_the_save(cx: &mut TestAppContext) {
    only_the_cut_and_the_save(cx, true);
}

#[gpui_kit::test]
fn after_off_only_the_cut_and_the_save(cx: &mut TestAppContext) {
    only_the_cut_and_the_save(cx, false);
}

/// A split committed; STOP (or Off) before its first frame and its save.
fn only_the_cut_and_the_save(cx: &mut TestAppContext, stop: bool) {
    {
        let what = if stop { "STOP" } else { "Off" };
        let (w, view) = window(cx);
        split_on(cx, &view, true);
        // Motion on: what the first frame draws is the cut, not a flight.
        motion_level(cx, &view, Level::Full);
        let key = format!("test:trace3-{}-{what}", std::process::id());
        let path = crate::theme::settings_path().expect("the tests' settings file");
        view.update(cx, |v, _| v.tabs_key = Some(key.clone()));
        super::control_trace4_ui_tests::resize(cx, w, 2600.);
        let g = any(cx, w, &view);
        let r = ok(quick(cx, w, &view, call("pane.split", json!({ "side": "right" }), g, 1)));
        assert_eq!(r["result"]["pane"], "p2", "{what}");
        let tree = view.read_with(cx, |v, _| v.panes.tree.clone());
        let frame = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.fx.frame());
        let f0 = frame(cx);
        // The injection, before the first frame and before the save.
        view.update(cx, |v, cx| if stop { v.control_stop(cx) } else { v.control_off(cx) });
        let after = |cx: &mut TestAppContext| {
            view.read_with(cx, |v, _| {
                let c = v.ctl.as_ref();
                (c.map(|c| c.desk.audit().pushed()), c.map(|c| c.kept.len()), v.rev(), v.panes.iter().count(), v.control_on())
            })
        };
        let at_stop = after(cx);
        assert!(!at_stop.4, "{what}: the grant ended");
        // The first frame: the cut, whole.
        let _ = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx));
        assert!(frame(cx) > f0, "{what}: its first frame");
        view.read_with(cx, |v, _| {
            assert_eq!(v.panes.drawn, tree, "{what}: the first frame drew the committed layout");
            assert!(v.panes.flight.is_none(), "{what}: no geometry goes on");
        });
        assert!(crate::theme::load_layout(&path, &key).is_none_or(|l| l.panes.len() == 1), "{what}: not saved yet");
        // The save, `SAVE_DELAY` later, off the UI thread.
        cx.executor().advance_clock(crate::app::SAVE_DELAY + Duration::from_millis(50));
        settle(cx, w, 8);
        cx.run_until_parked();
        let saved = crate::theme::load_layout(&path, &key).expect("the committed arrangement saved");
        assert_eq!(saved.panes.len(), 2, "{what}: saved as committed");
        // Nothing else happened.
        assert_eq!(after(cx), at_stop, "{what}: no answer, no audit line, no rev move, no other change");
        assert_eq!((panes(cx, &view), rev(cx, &view)), (2, at_stop.2));
        assert!(!super::control_lane_ui_tests::drawn(cx, w, "control-chip"), "{what}: no chip");
    }
}
