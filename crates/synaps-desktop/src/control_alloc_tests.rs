//! App control never enabled costs no allocation (DESIGN v4.1 §1.7
//! "Never enabled this run: nothing"; §6 family 5; D2's 6b): the same
//! scripted run, on the UI thread, allocates exactly what it allocates in
//! the desk built with its lane compiled out (`--features lane-less`,
//! `crate::control`'s note on it). The allocator is the test binary's
//! counting one (`crate::heap`): every block this thread allocates while
//! it measures, and its bytes, whatever is freed after.
//!
//! **Never enabled** is a window whose Any was never switched on and that
//! never ran an agent turn: no daemon client, the synthetic transport's
//! demo session (deterministic: every event on this thread, the motion
//! clock pinned). The run, in phases, each ending on a frame drawn:
//! - **startup:** the app's init, the window and its view made, the demo's
//!   events applied, the first frames;
//! - **idle:** 30 frames with nothing new;
//! - **events:** another session opened in a new tab (its attach, its
//!   history), a detach the desk never asked for, and the first tab again;
//! - **keys:** typing in the composer; the palette opened, typed in and
//!   closed; text bigger and back; the rail and the right panel toggled
//!   twice;
//! - **panes:** a split, the focus to the next pane and back;
//! - **pointer:** moves over the panes, a wheel scroll, a press and its
//!   release.
//!
//! The door the user sees with the lane Off (the palette's Agent control
//! and STOP rows, STOP's key) is in both builds: the palette's static data
//! (§1.7). Each build writes its numbers to `$SYNAPS_NEVER_ENABLED_OUT`;
//! CI's `never-enabled` job runs the default build twice (the run is
//! deterministic) and the lane-less build, and requires all three equal,
//! phase by phase (each build writes its numbers before its own checks).
//! In either build, the test itself requires the lane's state as a desk
//! starts with it to allocate nothing, nothing of the lane's to exist
//! after the run, and the run's events applied (the demo's list).

use std::hint::black_box;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    WindowBounds, WindowOptions, point, px, size,
};

use crate::app::AppView;
use crate::heap;

/// A frame drawn, whatever is dirty: refreshed, settled, its next-frame
/// callbacks run.
fn frame(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.update_window(w, |_, window, _| window.refresh()).expect("the window");
    cx.run_until_parked();
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

fn act(cx: &mut TestAppContext, w: AnyWindowHandle, a: impl gpui_kit::Action) {
    cx.update_window(w, |_, window, cx| window.dispatch_action(Box::new(a), cx)).expect("the window");
    frame(cx, w);
}

/// The desk as the app opens it with the synthetic transport: no daemon
/// client, the demo session attached, split panes on, the motion clock
/// the test's.
fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<AppView>) {
    let (w, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text: 0 }, cx);
        crate::app::bind_keys(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(900.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let mut v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v.app_settings.split = true;
                v
            })
        })
        .expect("a test window")
    });
    cx.run_until_parked();
    (w, view)
}

/// The phases' names, in order.
const PHASES: [&str; 6] = ["startup", "idle", "events", "keys", "panes", "pointer"];

#[gpui_kit::test]
fn never_enabled_allocates_what_the_laneless_build_does(cx: &mut TestAppContext) {
    heap::mine();
    let mut at = [(0u64, 0u64); PHASES.len() + 1];
    at[0] = heap::made();
    // Startup.
    let (w, view) = open(cx);
    for _ in 0..3 {
        frame(cx, w);
    }
    at[1] = heap::made();
    // Idle.
    for _ in 0..30 {
        frame(cx, w);
    }
    at[2] = heap::made();
    // Events: another session's attach and history, a detach nobody asked
    // for, and the first tab again.
    view.update(cx, |v, cx| {
        let other = crate::app::Open::Attach { session_id: crate::demo::IDLE_CPU.into(), fallback: None, open: false };
        v.open_tab(other, crate::tabs::Place::New);
        cx.notify();
    });
    frame(cx, w);
    let tx = view.read_with(cx, |v, _| v.synthetic_tx.clone()).expect("the synthetic transport");
    let _ = tx.try_send(synaps_client::Event::Detached {
        attach_seq: 9_999,
        session_id: Some("20261113-000000-dead".into()),
        reason: "gone".into(),
    });
    frame(cx, w);
    act(cx, w, crate::app::PrevTab);
    at[3] = heap::made();
    // Keys.
    VisualTestContext::from_window(w, cx).simulate_input("a draft, typed");
    frame(cx, w);
    VisualTestContext::from_window(w, cx).simulate_keystrokes(crate::app::palette_keys(cfg!(target_os = "macos")).1);
    frame(cx, w);
    VisualTestContext::from_window(w, cx).simulate_input("split");
    frame(cx, w);
    VisualTestContext::from_window(w, cx).simulate_keystrokes("escape");
    frame(cx, w);
    act(cx, w, crate::app::TextBigger);
    act(cx, w, crate::app::TextReset);
    for _ in 0..2 {
        act(cx, w, crate::app::ToggleRail);
        act(cx, w, crate::app::ToggleRight);
    }
    at[4] = heap::made();
    // Panes.
    act(cx, w, crate::app::SplitRight);
    act(cx, w, crate::app::FocusNextPane);
    act(cx, w, crate::app::FocusPrevPane);
    at[5] = heap::made();
    // Pointer.
    {
        let mut vcx = VisualTestContext::from_window(w, cx);
        for (x, y) in [(400., 300.), (420., 320.), (1100., 400.), (700., 450.)] {
            vcx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::none());
        }
        let on = point(px(400.), px(400.));
        vcx.simulate_event(ScrollEvent { position: on, delta: ScrollDelta::Lines(point(0., 3.)), ..Default::default() });
        vcx.simulate_mouse_down(on, MouseButton::Left, Modifiers::none());
        vcx.simulate_mouse_up(on, MouseButton::Left, Modifiers::none());
        vcx.simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::none());
    }
    frame(cx, w);
    at[6] = heap::made();

    let build = if cfg!(feature = "lane-less") { "lane-less" } else { "default" };
    let phases: Vec<_> = PHASES
        .iter()
        .enumerate()
        .map(|(i, p)| serde_json::json!({ "phase": p, "blocks": at[i + 1].0 - at[i].0, "bytes": at[i + 1].1 - at[i].1 }))
        .collect();
    let out = serde_json::json!({ "build": build, "phases": phases });
    eprintln!("never-enabled {out}");
    if let Some(p) = std::env::var_os("SYNAPS_NEVER_ENABLED_OUT") {
        std::fs::write(&p, format!("{out:#}\n")).expect("the numbers written");
    }

    // The lane's state as a desk starts with it (`AppView::new`'s fields)
    // allocates nothing: both builds make it, so the comparison can't.
    let before = heap::made();
    let parts = black_box((
        crate::control::Lane::default(),
        crate::cut::Cuts::default(),
        crate::mark::Marks::default(),
        crate::reaim::Aims::default(),
        crate::control_state::Names::default(),
    ));
    let made = heap::made();
    drop(parts);
    assert_eq!(made, before, "the lane's state, as a desk starts with it, allocates nothing");

    // Nothing of the lane's exists, or was tracked, after the run.
    view.read_with(cx, |v, _| {
        assert!(v.ctl.is_none() && v.ctl_landed.is_none(), "no lane, no table, no landing held");
        assert!(!v.control_on(), "no grant");
        let l = &v.lane;
        assert!(!l.agent() && l.seqs.is_empty() && l.sent.is_empty() && l.landed.is_empty() && l.recover.is_empty(), "no agent seq: {l:?}");
        assert_eq!(l.pointer, None, "the pointer, untracked (§1.7: nothing tracked on user actions)");
        assert!(!l.watching && !l.blind(), "no watch started");
        assert!(v.aims.is_empty() && v.marks.is_empty(), "no region unpointed or marked");
    });

    // The run did what it says, in either build: the demo's events were
    // applied, by `AppView::apply_event` as every event is (the lane-less
    // build's own, there). A build that dropped them would allocate less
    // and say nothing.
    view.read_with(cx, |v, _| {
        let listed = |id: &str| v.model.sessions.iter().any(|s| s.id == id);
        assert!(v.model.sessions_listed, "the demo's list applied");
        assert!(listed(crate::demo::SID) && listed(crate::demo::IDLE_CPU), "both sessions of the run listed");
    });
}
