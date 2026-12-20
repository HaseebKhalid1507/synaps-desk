//! App control never enabled costs no allocation (DESIGN v4.1 §1.7
//! "Never enabled this run: nothing"; §6 family 5; D2's 6b): the same
//! scripted run, on the UI thread, allocates exactly what it allocates in
//! the desk built with its lane compiled out (`--features lane-less`,
//! `crate::control`'s note on it). The allocator is the test binary's
//! counting one (`crate::heap`): every block this thread allocates while
//! it measures, and its bytes, whatever is freed after.
//!
//! **But gpui's frame timings** ([`frame_timings`]), set aside and counted
//! apart (`heap::set_aside`): gpui's profiler (on in every build) keeps
//! each window's draw durations, in nanoseconds, in histograms that grow
//! to cover the slowest draw yet. How big they grow, and in which frame,
//! is the wall clock's: a run whose first draw was slow (a cold page
//! cache, a loaded machine) grows them once, in startup; another grows
//! them again in whichever later frame first outlasts the rest
//! (#255's CI 50629650260: startup −2 blocks, −458,752 B; panes +2,
//! +458,752 B). Each build reports them beside its numbers; neither the
//! comparison nor the check counts them.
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
//! CI's `never-enabled` job runs the default build 24 times (the run is
//! deterministic; two of them with the page cache dropped first, a slow
//! first draw) and the lane-less build twice, and requires them all
//! equal, phase by phase (each build writes its numbers before its own
//! checks).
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

/// gpui's frame timings: an hdrhistogram of its profiler's growing (each
/// window's draw durations and the like, `gpui::profiler`), sized by the
/// largest duration it has held.
fn frame_timings(stack: &str) -> bool {
    stack.contains("<hdrhistogram::Histogram<u64>>::resize") && stack.contains("gpui::profiler::")
}

#[gpui_kit::test]
fn never_enabled_allocates_what_the_laneless_build_does(cx: &mut TestAppContext) {
    heap::mine();
    heap::set_aside(frame_timings);
    let mut at = [(0u64, 0u64); PHASES.len() + 1];
    let mut aside = [(0u64, 0u64); PHASES.len() + 1];
    let mut mark = |i: usize| {
        at[i] = heap::made();
        aside[i] = heap::aside();
    };
    mark(0);
    // Startup.
    let (w, view) = open(cx);
    for _ in 0..3 {
        frame(cx, w);
    }
    mark(1);
    // Idle.
    for _ in 0..30 {
        frame(cx, w);
    }
    mark(2);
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
    mark(3);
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
    mark(4);
    // Panes.
    act(cx, w, crate::app::SplitRight);
    act(cx, w, crate::app::FocusNextPane);
    act(cx, w, crate::app::FocusPrevPane);
    mark(5);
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
    mark(6);

    let build = if cfg!(feature = "lane-less") { "lane-less" } else { "default" };
    let phases: Vec<_> = PHASES
        .iter()
        .enumerate()
        .map(|(i, p)| {
            serde_json::json!({
                "phase": p,
                "blocks": at[i + 1].0 - at[i].0,
                "bytes": at[i + 1].1 - at[i].1,
                "frame_timings": [aside[i + 1].0 - aside[i].0, aside[i + 1].1 - aside[i].1],
            })
        })
        .collect();
    let out = serde_json::json!({ "build": build, "phases": phases });
    eprintln!("never-enabled {out}");
    if let Some(p) = std::env::var_os("SYNAPS_NEVER_ENABLED_OUT") {
        std::fs::write(&p, format!("{out:#}\n")).expect("the numbers written");
    }

    // gpui's frame timings, found where they must grow: the window's first
    // draw (its duration, kept twice). Named nowhere, they would be counted
    // again, and drift with the wall clock.
    let found = (aside[1].0 - aside[0].0, aside[1].1 - aside[0].1);
    assert!(found.0 >= 2, "gpui's frame timings, set aside in startup: {found:?}");
    // And few: each set aside grew one of a handful of histograms at least
    // twofold.
    assert!(aside[PHASES.len()].0 <= 16, "gpui's frame timings, set aside: {:?}", aside[PHASES.len()]);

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
        assert!(!l.watching && !l.blind, "no watch started");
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

/// `heap::set_aside` takes a reallocation its predicate names, from
/// [`heap::ASIDE_FROM`] up, and only that: any other, or a smaller one
/// named, is `made`'s. Its own reading of the stack is no one's.
#[test]
fn set_aside_takes_only_what_it_names() {
    #[inline(never)]
    fn named_grow(v: &mut Vec<u8>, to: usize) {
        v.reserve_exact(to);
    }
    #[inline(never)]
    fn other_grow(v: &mut Vec<u8>, to: usize) {
        v.reserve_exact(to);
    }
    heap::mine();
    heap::set_aside(|stack| stack.contains("::named_grow"));
    let mut v: Vec<Vec<u8>> = (0..3).map(|_| Vec::with_capacity(16)).collect();
    let (made, aside) = (heap::made(), heap::aside());
    named_grow(&mut v[0], heap::ASIDE_FROM);
    assert_eq!(heap::aside(), (aside.0 + 1, aside.1 + heap::ASIDE_FROM as u64), "named: set aside, at its new size");
    assert_eq!(heap::made(), made, "named: not made's, nor is reading the stack");
    other_grow(&mut v[1], 64 << 10);
    assert_eq!(heap::made(), (made.0 + 1, made.1 + (64 << 10)), "not named: made's");
    named_grow(&mut v[2], heap::ASIDE_FROM - 64);
    assert_eq!(heap::made(), (made.0 + 2, made.1 + (64 << 10) + (heap::ASIDE_FROM - 64) as u64), "named, but too small to look at: made's");
    assert_eq!(heap::aside().0, aside.0 + 1, "set aside once");
}
