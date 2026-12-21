//! App control never enabled costs no allocation (DESIGN v4.1 §1.7
//! "Never enabled this run: nothing"; §6 family 5; D2's 6b): the same
//! scripted run, on the UI thread, allocates exactly what it allocates in
//! the desk built with its lane compiled out (`--features lane-less`,
//! `crate::control`'s note on it). The allocator is the test binary's
//! counting one (`crate::heap`): every block this thread allocates while
//! it measures, and its bytes, whatever is freed after.
//!
//! **But gpui's draw durations** ([`frame_timings`]), set aside and
//! counted apart (`heap::set_aside`): gpui's profiler (on in every build)
//! records each draw's duration, in nanoseconds, twice (the window's
//! histogram and its refresh interval's: `gpui-pre` 0.3.15
//! `profiler.rs:1573–1587`), in hdrhistogram histograms that grow to cover
//! the slowest draw yet (`hdrhistogram` 7.6.0 `lib.rs:1750–1777`). How big
//! they grow, and in which frame, is the wall clock's: a run whose first
//! draw was slow (a cold page cache, a loaded machine) grows them once, in
//! startup; another grows them again in whichever later frame first
//! outlasts the rest (#255's CI 50629650260: startup −2 blocks, −458,752 B;
//! panes +2, +458,752 B). Each build reports them beside its numbers
//! (`frame_timings`, per phase); neither the comparison nor the check
//! counts them. So what the comparison shows is no allocation but those
//! growths, not equal raw totals (`blocks` + `frame_timings` is the raw).
//!
//! Only those two growths: [`frame_timings`] names their frames, from the
//! histogram's growth up to `WindowProfiler::record_draw_timing`, as a
//! Linux debug test build's `std::backtrace` writes them, pinned to those
//! two versions: a measurement for this test, not a stack format anyone
//! promises. Any other allocation is counted, the profiler's other
//! histograms' too. Frames missing or renamed (a new version) name
//! nothing: the growths are counted again, and the startup check (two set
//! aside at least) fails. A build that says nowhere where its frames are
//! (no debug info, as cargo-mutants' strict runs build it:
//! `CARGO_PROFILE_DEV_DEBUG=0`) writes them from its symbols, inlined ones
//! not at all, so nothing is set aside there either: the check is waived,
//! and says so, unless the run's numbers are for comparing, which then
//! fails ([`canary`], [`stacks_located`]). Off Linux nothing is
//! set aside: the frames are written otherwise there, and no job compares
//! the numbers.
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
//! CI's `never-enabled` job runs the default build 24 times and the
//! lane-less build twice, ordinary runs, and requires them all equal,
//! phase by phase (each build writes its numbers before its own checks).
//! Equal is what's expected of ordinary runs, the growths above set
//! aside: everything else the run does is on this thread, from the demo's
//! fixed events, the motion clock pinned, the test's home claimed before
//! it measures, and the rail's minute held.
//! - **The home:** claiming it (`theme::test_home`) reads every entry of
//!   the temp folder, two blocks each, and what's there is the machine's
//!   (#260's CI 50704917287: +2 blocks, +163 B in its first two default
//!   runs, one entry of 81 characters by its bytes; diagnostic
//!   50717932054: +2 blocks for each entry made between runs). The job
//!   makes one more there before each run.
//! - **The rail's minute:** its ages are written by the wall-clock minute,
//!   and a minute turning in the run would build it again in whichever
//!   phase it turned (+308 blocks, +67,494 B: diagnostic 50687388736;
//!   #257's CI 50689654721, an ordinary run's idle). So the run never
//!   starts in a minute's last 10 s (it waits for the next): about 10 s of
//!   runway at least, an ordinary run's 2.1 to 2.2 s; and it fails if one
//!   turned in it, never retried.
//!
//! Under stress (a loaded machine, a cold page cache) equal is not shown
//! yet: CI's `never-enabled-stress` job, a diagnostic and not required,
//! runs both builds so and reports how they differ.
//!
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

/// gpui's two draw-duration growths, as their frames are written from
/// the histogram's growth (`hdrhistogram` 7.6.0 `lib.rs:1777`) up to its
/// caller, `WindowProfiler::record_draw_timing` (`gpui-pre` 0.3.15
/// `profiler.rs:1573–1587`): the window's histogram, and its refresh
/// interval's.
const DRAW_DURATIONS: [[&str; 6]; 2] = [
    [
        "<hdrhistogram::Histogram<u64>>::resize",
        "<hdrhistogram::Histogram<u64>>::record_n_inner",
        "<hdrhistogram::Histogram<u64>>::record_n",
        "<hdrhistogram::Histogram<u64>>::record",
        "<gpui::profiler::WindowProfiler>::record_draw_duration",
        "<gpui::profiler::WindowProfiler>::record_draw_timing",
    ],
    [
        "<hdrhistogram::Histogram<u64>>::resize",
        "<hdrhistogram::Histogram<u64>>::record_n_inner",
        "<hdrhistogram::Histogram<u64>>::record_n",
        "<hdrhistogram::Histogram<u64>>::record",
        "gpui::profiler::record_duration",
        "<gpui::profiler::WindowProfiler>::record_draw_timing",
    ],
];

/// The allocator's frames, and the standard library's, between a
/// reallocation and its caller.
const ALLOCATOR: [&str; 7] = ["synaps_desktop::heap::", "<synaps_desktop::heap::", "__rustc::", "alloc::", "<alloc::", "std::", "<std::"];

/// gpui's draw durations: a reallocation whose caller, the first frame
/// past the allocator's, is one of [`DRAW_DURATIONS`]' growths, frame by
/// frame.
fn frame_timings(frames: &[&str]) -> bool {
    let Some(at) = frames.iter().position(|f| !ALLOCATOR.iter().any(|p| f.starts_with(p))) else {
        return false;
    };
    DRAW_DURATIONS.iter().any(|path| frames[at..].starts_with(path))
}

#[gpui_kit::test]
fn never_enabled_allocates_what_the_laneless_build_does(cx: &mut TestAppContext) {
    heap::mine();
    #[cfg(target_os = "linux")]
    heap::set_aside(frame_timings);
    // The test's home (`theme::test_home`), claimed before measuring.
    // Claiming it sweeps the temp folder of the homes other test processes
    // left, reading every entry there (two blocks each, a name's length
    // twice and one byte), and what's there is the machine's.
    crate::theme::test_home::root();
    // The rail's clock: the minute its ages are written in. A run that
    // would start in a minute's last 10 s waits for the next, so it starts
    // 10 to 60 s before the next turns: about 10 s at least (the seconds
    // truncated; a stalled runner or a stepped clock gets less). An
    // ordinary run takes 2.1 to 2.2 s (#257's round 1: 2.06–2.20 s); a
    // loaded one under the diagnostics' tracing took up to 8.83 s, no
    // comfortable margin under stress. A minute that does turn fails the
    // run (below), never retried. The clock itself isn't moved: the demo's
    // times are the real one's.
    let left = 60 - crate::chrome::now_secs().rem_euclid(60);
    if left <= 10 {
        std::thread::sleep(std::time::Duration::from_secs(left as u64));
    }
    let minute = crate::chrome::now_secs() / 60;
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

    // gpui's draw durations, found where they must grow: the window's first
    // draw (its duration, kept twice). Named nowhere (frames missing or
    // renamed), they would be counted again, and drift with the wall clock.
    // And few: each set aside grew one of the two histograms at least
    // twofold.
    if cfg!(target_os = "linux") {
        let found = (aside[1].0 - aside[0].0, aside[1].1 - aside[0].1);
        match canary(stacks_located(), std::env::var_os("SYNAPS_NEVER_ENABLED_OUT").is_some()) {
            Canary::Required => assert!(found.0 >= 2, "gpui's draw durations, set aside in startup: {found:?}"),
            Canary::Refused => panic!(
                "this build says nowhere where its frames are (no debug info): gpui's draw durations can't be named, and are counted in \
                 the numbers it was asked to write for comparing (startup: {found:?} set aside)"
            ),
            Canary::Waived => eprintln!(
                "never enabled: gpui's draw durations not looked for (startup: {found:?} set aside). This build says nowhere where its \
                 frames are (no debug info: cargo-mutants' strict runs), and nothing compares its numbers"
            ),
        }
        assert!(aside[PHASES.len()].0 <= 16, "gpui's draw durations, set aside: {:?}", aside[PHASES.len()]);
    }

    // No wall-clock minute turned in the run: the rail's ages are written
    // by the minute, and built again when one turns (`RailCache::refresh`:
    // +308 blocks, +67,494 B, in whichever phase it turned).
    view.read_with(cx, |v, _| assert_eq!(v.rail.minute(), minute, "the rail's minute: a minute turned in the run"));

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
        assert!(l.owners.is_none(), "none of G1's owners made (made with the watch)");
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

/// What the startup check (gpui's draw durations found, at least two set
/// aside: [`frame_timings`]) is in a run.
#[derive(Debug, PartialEq, Eq)]
enum Canary {
    /// Checked: the build names its frames as the gate's does.
    Required,
    /// The run fails: its numbers are written for comparing
    /// (`$SYNAPS_NEVER_ENABLED_OUT`: CI's `never-enabled` gate and its stress
    /// job), and its build can't name gpui's growths, so they're counted in
    /// them.
    Refused,
    /// Not looked for, and said so: the build can't name gpui's growths, and
    /// nothing compares its numbers.
    Waived,
}

/// The startup check, by whether the build says where its frames are
/// ([`stacks_located`]) and whether its numbers are compared.
fn canary(located: bool, compared: bool) -> Canary {
    match (located, compared) {
        (true, _) => Canary::Required,
        (false, true) => Canary::Refused,
        (false, false) => Canary::Waived,
    }
}

/// Whether this build says where its frames are: its own frame here, as
/// `std::backtrace` writes it, followed by its file and line.
#[inline(never)]
fn stacks_located() -> bool {
    located(&std::backtrace::Backtrace::force_capture().to_string(), concat!(module_path!(), "::stacks_located"), "control_alloc_tests.rs:")
}

/// Whether `trace` (`std::backtrace`'s) says where its frame `name` is: the
/// frame's numbered line, then `at` a path holding `file`.
fn located(trace: &str, name: &str, file: &str) -> bool {
    let mut lines = trace.lines().map(str::trim_start);
    while let Some(l) = lines.next() {
        if l.split_once(": ").is_some_and(|(n, f)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && f == name) {
            return lines.next().and_then(|at| at.strip_prefix("at ")).is_some_and(|at| at.contains(file));
        }
    }
    false
}

/// A frame of this test's as `std::backtrace` writes it, in the form of
/// the frames captured in `fixtures/frame_timings/` (a debug test build
/// run from the package: `at` its file and line, `./src/…`), and without
/// debug info (cargo-mutants' strict runs, `CARGO_PROFILE_DEV_DEBUG=0`:
/// no `at`).
const LOCATED: &str = "   0: std::backtrace::Backtrace::create
             at /rustc/e8c9e1f2a/library/std/src/backtrace.rs:331:13
   1: synaps_desktop::control_alloc_tests::stacks_located
             at ./src/control_alloc_tests.rs:361:15
   2: synaps_desktop::control_alloc_tests::never_enabled_allocates_what_the_laneless_build_does::{closure#0}
             at ./src/control_alloc_tests.rs:282:22
";
const UNLOCATED: &str = "   0: std::backtrace::Backtrace::create
   1: synaps_desktop::control_alloc_tests::stacks_located
   2: synaps_desktop::control_alloc_tests::never_enabled_allocates_what_the_laneless_build_does::{closure#0}
";

/// The startup check is required wherever the build says where its frames
/// are, and in any run whose numbers are compared: one there whose build
/// can't name gpui's growths fails. It is waived, and says so, only in a
/// build that can't and a run nothing compares.
#[test]
fn the_draw_duration_check_is_waived_only_where_nothing_compares() {
    assert_eq!(canary(true, true), Canary::Required, "located, compared");
    assert_eq!(canary(true, false), Canary::Required, "located, not compared");
    assert_eq!(canary(false, true), Canary::Refused, "unlocated, compared");
    assert_eq!(canary(false, false), Canary::Waived, "unlocated, not compared");
}

/// [`located`]: the frame's own numbered line, then `at` its file; not a
/// frame without one, nor another frame's, nor another file.
#[test]
fn a_frame_is_located_only_where_its_build_says_where() {
    const ME: &str = "synaps_desktop::control_alloc_tests::stacks_located";
    const FILE: &str = "control_alloc_tests.rs:";
    assert!(located(LOCATED, ME, FILE), "the debug build's");
    assert!(!located(UNLOCATED, ME, FILE), "no debug info");
    assert!(!located("", ME, FILE), "no stack");
    assert!(!located(LOCATED, "synaps_desktop::control_alloc_tests::elsewhere", FILE), "not this frame");
    assert!(!located(LOCATED, "synaps_desktop::control_alloc_tests::stacks", FILE), "a name it begins with");
    assert!(!located(LOCATED, ME, "settings_editor_tests.rs:"), "at another file");
    // Its line, then the next frame's: the next frame's place isn't its.
    let next_only = LOCATED.replace("             at ./src/control_alloc_tests.rs:361:15\n", "");
    assert!(!located(&next_only, ME, FILE), "the next frame's place");
    // A frame's name in a place's line isn't a frame.
    let in_place =
        format!("   0: std::backtrace::Backtrace::create\n             at {ME}\n             at ./x/control_alloc_tests.rs:1:1\n");
    assert!(!located(&in_place, ME, FILE), "a name where a place is");
}

/// `heap::set_aside` takes a reallocation its predicate names, from
/// [`heap::ASIDE_FROM`] up, and only that: any other, or a smaller one
/// named, is `made`'s. Its own reading of the stack is no one's. On Linux,
/// where it is used: CI's Windows runner's stacks don't name this test's
/// own frame (#257's CI 50689654721, its Windows slices: nothing set
/// aside).
#[cfg(target_os = "linux")]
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
    heap::set_aside(|frames| frames.iter().any(|f| f.contains("::named_grow")));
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

/// The stacks of gpui's two draw-duration growths, as diagnostic
/// 50684316233 captured them on CI's Linux runner (`trace-load-6.log`,
/// the debug test build; frame 0 is that diagnostic's hook in the counting
/// allocator, where [`heap::set_aside`]'s own frames are now): the
/// window's histogram, and its refresh interval's.
const WINDOW_DRAW: &str = include_str!("../fixtures/frame_timings/draw_duration.txt");
const INTERVAL_DRAW: &str = include_str!("../fixtures/frame_timings/refresh_interval.txt");

/// [`frame_timings`] names gpui's two draw-duration growths, by their
/// frames as captured, and nothing else: not a histogram's growth outside
/// the profiler, nor the profiler's allocating without one, nor its other
/// histograms' growth, nor a stack whose frames are missing, unknown or
/// renamed, nor one with a frame between the allocation and the growth.
#[test]
fn frame_timings_names_the_two_draw_duration_growths_only() {
    let window = heap::frames(WINDOW_DRAW);
    let interval = heap::frames(INTERVAL_DRAW);
    assert_eq!((window.len(), interval.len()), (23, 23), "each frame's name, not where it is");
    assert_eq!(window[15], "<hdrhistogram::Histogram<u64>>::resize");
    assert_eq!((window[19], interval[19]), ("<gpui::profiler::WindowProfiler>::record_draw_duration", "gpui::profiler::record_duration"));
    assert!(frame_timings(&window), "the window's draw duration");
    assert!(frame_timings(&interval), "its refresh interval's");

    // The stack with frames `at` (a range) in place of `with`.
    let edit =
        |stack: &[&'static str], at: std::ops::Range<usize>, with: &[&'static str]| [&stack[..at.start], with, &stack[at.end..]].concat();
    let not = |what: &str, stack: Vec<&str>| assert!(!frame_timings(&stack), "{what}: named, {stack:#?}");

    // A histogram's growth, not the profiler's.
    not(
        "a histogram outside the profiler",
        edit(&window, 19..23, &["synaps_desktop::metrics::Latency::record", "<synaps_desktop::app::AppView>::render"]),
    );
    // The profiler allocating, no histogram's growth.
    not(
        "the profiler, no histogram",
        edit(&window, 14..20, &["<alloc::vec::Vec<gpui::profiler::FrameEvent>>::push", "gpui::profiler::journal::record_draw"]),
    );
    // The profiler's other histograms: its refresh intervals' work, and
    // what it records as a frame is presented (input latency, events per
    // frame, present intervals, dirty to present).
    not(
        "the work histogram",
        edit(
            &interval,
            20..23,
            &["<gpui::profiler::RefreshIntervalFrames>::record_presented_frame", "<gpui::profiler::WindowProfiler>::record_present_at"],
        ),
    );
    not(
        "a present's histograms",
        edit(&window, 19..23, &["<gpui::profiler::WindowProfiler>::record_present_at", "<gpui::profiler::WindowProfiler>::record_present"]),
    );
    // Frames missing, unknown or renamed: nothing named.
    not("no frames", Vec::new());
    not("unknown frames", vec!["<unknown>"; window.len()]);
    not("the recording's frame missing", edit(&window, 19..20, &[]));
    not("the histogram's own frames missing", edit(&window, 16..18, &[]));
    not("the recording renamed", edit(&window, 20..21, &["<gpui::profiler::WindowProfiler>::record_frame_timing"]));
    not("another histogram type", edit(&window, 15..16, &["<hdrhistogram::Histogram<u32>>::resize"]));
    // A frame between the allocation and the growth.
    not("a frame between", edit(&window, 15..15, &["synaps_desktop::metrics::grow"]));
}

/// With [`frame_timings`] set, every other block is `made`'s: an ordinary
/// large allocation, and a large reallocation by the very growth the
/// histogram's is (`Vec<u64>::resize`) from another caller.
#[test]
fn frame_timings_leaves_every_other_block_made() {
    heap::mine();
    heap::set_aside(frame_timings);
    let (made, aside) = (heap::made(), heap::aside());
    let big = black_box(Vec::<u8>::with_capacity(256 << 10));
    let mut grown = black_box(Vec::<u64>::with_capacity(16));
    grown.resize(64 << 10, 0);
    let mut raw = black_box(Vec::<u8>::with_capacity(16));
    raw.reserve_exact(4 * heap::ASIDE_FROM);
    let now = (heap::made(), heap::aside());
    drop(black_box((big, grown, raw)));
    assert_eq!(now.1, aside, "nothing set aside");
    assert_eq!(
        now.0,
        (made.0 + 5, made.1 + (256 << 10) + 128 + (512 << 10) + 16 + 4 * heap::ASIDE_FROM as u64),
        "each made's: the allocations and both reallocations"
    );
}
