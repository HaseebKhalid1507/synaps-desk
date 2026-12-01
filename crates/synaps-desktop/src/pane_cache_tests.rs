//! A view pane's cache and the frames that replay it (bella, `6b5c34c`,
//! 2026-12-01: Settings open, the rail's sessions running, the pointer on
//! Settings' tab; the app aborted in GPUI's `reuse_layouts`, "range start
//! index 6 out of range for slice of length 5").
//!
//! A view's pane is a cached view drawn apart ([`crate::views::apart`]),
//! inside the app's cached view. GPUI replays a cached view by the ranges
//! it recorded where it last drew (gpui-pre 0.3.12 `view.rs:556–561`,
//! `:640–647`), read against the window's last frame (`window.rs:4244`,
//! `:4310`). A frame that replays the app's view (a beat's) replays the
//! pane with it and leaves the pane's record as it was. What isn't in the
//! app's cache can change between the two frames: a tooltip shapes its text
//! in the frame it first draws and not after (its layout is kept), so the
//! frame the pane recorded in had one more line than the beat's. The app's
//! next frame then replayed the pane's paint from line 6 of a frame of 5.

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::settings_continuity_tests::{NARROW, mouse, page, painted};
use super::settle;
use crate::app::AppView;

/// The window's root view: the app's, cached, and the beat layer.
fn shell(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<crate::beat::Shell> {
    cx.update_window(w, |root, _, cx| {
        let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
        root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the app's shell"))
    })
    .expect("the window")
}

/// A beat's frame: the layer told to draw, the app's view replayed.
fn beat_only(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let beat = shell(cx, w).read_with(cx, |s, _| s.beat());
    beat.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A frame of the app's own (something else changed in it).
fn app_frame(cx: &mut TestAppContext, view: &Entity<AppView>) {
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// Window draws, the app's frames, Settings pane renders.
fn meters(cx: &mut TestAppContext, view: &Entity<AppView>) -> [u64; 3] {
    view.read_with(cx, |v, _| [v.fx.window_paints.get(), v.fx.frames(), v.fx.pane_renders.get()])
}

/// The pane's cache holds from one app frame to the next; a frame that
/// replayed the app's view (a beat's) breaks it, and the app's next frame
/// draws the pane afresh, once its own record is gone. Red: the app's frame
/// after a beat replays the pane by its record from before the beat.
#[gpui_kit::test]
fn a_view_pane_is_drawn_afresh_after_a_beat_only_frame(cx: &mut TestAppContext) {
    let pg = page(cx, "pane-after-beat", NARROW);
    settle(cx, pg.w, 8);
    app_frame(cx, &pg.view);
    let m0 = meters(cx, &pg.view);
    app_frame(cx, &pg.view);
    let m1 = meters(cx, &pg.view);
    assert_eq!((m1[0] - m0[0], m1[1] - m0[1], m1[2] - m0[2]), (1, 1, 0), "an app frame after an app frame: the pane replayed");
    beat_only(cx, pg.w);
    let m2 = meters(cx, &pg.view);
    assert_eq!((m2[0] - m1[0], m2[1] - m1[1], m2[2] - m1[2]), (1, 0, 0), "a beat: the window drew, not the app, not the pane");
    app_frame(cx, &pg.view);
    let m3 = meters(cx, &pg.view);
    assert_eq!((m3[1] - m2[1], m3[2] - m2[2]), (1, 1), "the app's frame after a beat: the pane drawn afresh, not replayed");
    // Its cache again from there: one frame records it, the next replays it.
    app_frame(cx, &pg.view);
    app_frame(cx, &pg.view);
    let m4 = meters(cx, &pg.view);
    app_frame(cx, &pg.view);
    let m5 = meters(cx, &pg.view);
    assert_eq!((m5[1] - m4[1], m5[2] - m4[2]), (1, 0), "app frame after app frame again: the pane replayed");
    assert!(m4[2] - m3[2] <= 1, "the cache back after at most one more draw ({})", m4[2] - m3[2]);
}

/// The crash, as it came: Settings' tab under the pointer until its tooltip
/// draws (GPUI refreshes the window: the app and the pane draw, the tooltip
/// shapes its text this frame only), a beat (the app's view replayed), and
/// the app's next frame (a press on the tab's x, a clock's second). Red:
/// GPUI aborts in `reuse_layouts`, the pane's paint replayed from the
/// tooltip's frame's line count, one past the beat's.
/// The crash, as it came: Settings' tab under the pointer until its tooltip
/// draws (GPUI refreshes the window: the app and the pane draw, and the
/// tooltip shapes its text in its first frame only), a beat (the app's view
/// replayed), then the app's next frame (a press on the tab's x, a clock's
/// second). Off: the frames come in that order on the test's executor (at
/// Full the app happens to draw once more before the beat; in real time a
/// beat can come first, as on bella). Red: GPUI aborts in `reuse_layouts`
/// ("range start index 4 out of range for slice of length 3"), the pane's
/// paint replayed from the tooltip's frame's line count.
#[gpui_kit::test]
fn a_tooltips_first_frame_a_beat_then_the_apps_frame(cx: &mut TestAppContext) {
    let pg = page(cx, "pane-tooltip", NARROW);
    super::motion_level(cx, &pg.view, crate::motion::Level::Off);
    settle(cx, pg.w, 8);
    let id = pg
        .view
        .read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.kind == crate::tabs::Kind::Settings).map(|t| t.id))
        .expect("the Settings tab");
    let tab = painted(cx, pg.w, &format!("tab {id}")).expect("its tab");
    mouse(cx, pg.w, tab.center(), false);
    settle(cx, pg.w, 8);
    // On to the tooltip's delay, a beat after each step: the tooltip draws
    // in a refresh (the pane drawn), and a beat's frame follows.
    let step = std::time::Duration::from_millis(50);
    let mut tip = false;
    for _ in 0..30 {
        let m0 = meters(cx, &pg.view);
        cx.executor().advance_clock(step);
        cx.run_until_parked();
        if meters(cx, &pg.view)[2] > m0[2] {
            tip = true;
            break;
        }
        beat_only(cx, pg.w);
    }
    assert!(tip, "the tooltip drew: the window refreshed, the pane with it");
    beat_only(cx, pg.w);
    let m = meters(cx, &pg.view);
    app_frame(cx, &pg.view);
    let m2 = meters(cx, &pg.view);
    assert_eq!((m2[1] - m[1], m2[2] - m[2]), (1, 1), "the app's frame after the beat: drawn, the pane afresh");
    assert!(painted(cx, pg.w, "settings-find").is_some(), "Settings drawn");
}
