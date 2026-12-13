//! Stills of the top bar's clock, and its cost a tick: the test kit's
//! window drawn for real (GPUI's headless app with this platform's text
//! system and its headless GPU renderer, no display, no compositor), the
//! `--offline` demo's idle session, Motion off, at 1440 × 900. The clock
//! reads the tests' pinned wall time (17:43:07.250 UTC as the window
//! opens). Each still is a PNG in `SYNAPS_STILLS` (default: `clock-stills`
//! in the temp dir):
//!
//! - `clock-top-bar`: the top bar, HH:MM:SS at its right end;
//! - `clock-top-bar-hhmm`: the same bar, HH:MM;
//! - `clock-window`: the whole window, HH:MM:SS.
//!
//! The timing (`a_ticks_cost`, printed): a tick's draw against an app
//! frame's, each timed as GPUI builds it here (the tick's wake, the root's
//! render, the app's frame replayed or rendered, layout, prepaint, paint),
//! and the CPU the process and its UI thread spent on it. No GPU present:
//! there is no display.
//!
//! `cargo test -p synaps-desktop --features stills -- clock_stills:: --test-threads=1`
//! (a GPU, no display needed).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size};

use crate::app::AppView;
use crate::clock::Mode;
use crate::clock_view::{Clock, Setting};

fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer)
}

/// Frames until the window asks for none, the clocks on a little each.
fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        let d = Duration::from_millis(50);
        cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
        cx.advance_clock(d);
        cx.run_until_parked();
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

/// The demo's window on its idle session, Motion off, and its clock.
fn open(cx: &mut HeadlessAppContext) -> (AnyWindowHandle, Entity<AppView>, Entity<Clock>) {
    let (window, view) = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
        crate::motion::Level::apply(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(1440.), px(900.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a window")
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    view.update(cx, |v, cx| {
        let open = crate::app::Open::Attach { session_id: crate::demo::IDLE_CPU.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    let clock = cx
        .update_window(window, |root, _, cx| {
            let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
            let shell = root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the shell"));
            shell.read(cx).clock()
        })
        .expect("the window");
    (window, view, clock)
}

fn dir() -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("clock-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    dir
}

/// The still, whole or its top bar's rows alone.
fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, clock: &Entity<Clock>, name: &str, bar_only: bool) -> PathBuf {
    let path = dir().join(format!("{name}.png"));
    let img = cx.capture_screenshot(w).expect("a still");
    let scale = img.width() as f32 / 1440.;
    let img = if bar_only {
        let h = (crate::chrome::TOP * scale).round() as u32;
        image::imageops::crop_imm(&img, 0, 0, img.width(), h).to_image()
    } else {
        img
    };
    img.save(&path).expect("the still written");
    let text = cx.update(|cx| clock.read(cx).text());
    eprintln!("STILL {} {}x{} clock {text:?}", path.display(), img.width(), img.height());
    path
}

/// The clock's next tick, on its timer: the executor moved to it, what
/// that wakes run (its draw among it).
fn tick(cx: &mut HeadlessAppContext, clock: &Entity<Clock>) {
    let due = cx.update(|cx| clock.read(cx).due).expect("its timer");
    let now = cx.background_executor().now();
    cx.advance_clock(due.saturating_duration_since(now));
    cx.run_until_parked();
}

#[test]
fn clock_stills() {
    let mut cx = app();
    let (w, view, clock) = open(&mut cx);
    tick(&mut cx, &clock);
    shot(&mut cx, w, &clock, "clock-top-bar", true);
    shot(&mut cx, w, &clock, "clock-window", false);
    cx.update(|cx| cx.set_global(Setting(Mode::Minutes)));
    cx.run_until_parked();
    settle(&mut cx, w, &view);
    shot(&mut cx, w, &clock, "clock-top-bar-hhmm", true);
    // Tabular: every time the clock can read is as wide in its face.
    let widths: Vec<f32> = cx
        .update_window(w, |_, window, _| {
            ["00:00:00", "11:11:11", "23:59:59", "17:43:08", "09:41:07"]
                .iter()
                .map(|t| {
                    let run = gpui_kit::TextRun {
                        len: t.len(),
                        font: gpui_kit::font(crate::fonts::MONO),
                        color: gpui_kit::Hsla::default(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line =
                        window.text_system().shape_line(gpui_kit::SharedString::from(*t), px(crate::fonts::size::META), &[run], None);
                    f32::from(line.width)
                })
                .collect()
        })
        .expect("the window");
    eprintln!("WIDTHS {widths:?}");
    assert!(widths.iter().all(|x| (x - widths[0]).abs() < 0.01), "tabular digits: {widths:?}");
}

/// The process's and this thread's CPU time so far.
#[cfg(target_os = "linux")]
fn cpu() -> (Duration, Duration) {
    let get = |who| {
        // SAFETY: getrusage fills the struct it is given.
        let mut r: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(who, &mut r) };
        let tv = |t: libc::timeval| Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64);
        tv(r.ru_utime) + tv(r.ru_stime)
    };
    (get(libc::RUSAGE_SELF), get(libc::RUSAGE_THREAD))
}

#[cfg(target_os = "linux")]
fn stats(name: &str, mut v: Vec<Duration>, cpu: (Duration, Duration)) {
    v.sort();
    let n = v.len() as u32;
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    eprintln!(
        "TIMING {name}: n={n} wall median {:?} p95 {:?} max {:?} mean {:?}; cpu a draw: process {:?}, UI thread {:?}",
        at(0.5),
        at(0.95),
        v[v.len() - 1],
        v.iter().sum::<Duration>() / n,
        cpu.0 / n,
        cpu.1 / n
    );
}

/// What a tick costs against an app frame, in this window: 300 of each.
#[cfg(target_os = "linux")]
#[test]
fn a_ticks_cost() {
    let mut cx = app();
    let (_w, view, clock) = open(&mut cx);
    for _ in 0..20 {
        tick(&mut cx, &clock);
    }
    let measure = |cx: &mut HeadlessAppContext, f: &mut dyn FnMut(&mut HeadlessAppContext)| {
        let (mut v, c0) = (Vec::new(), cpu());
        for _ in 0..300 {
            let t = Instant::now();
            f(cx);
            v.push(t.elapsed());
        }
        let c1 = cpu();
        (v, (c1.0 - c0.0, c1.1 - c0.1))
    };
    let (r0, f0) = (cx.update(|cx| clock.read(cx).renders), cx.update(|cx| view.read(cx).fx.frames()));
    let (ticks, tc) = measure(&mut cx, &mut |cx| tick(cx, &clock));
    let (r1, f1) = (cx.update(|cx| clock.read(cx).renders), cx.update(|cx| view.read(cx).fx.frames()));
    assert_eq!((r1 - r0, f1 - f0), (300, 0), "each tick: the clock rendered, no app frame");
    let (frames, fc) = measure(&mut cx, &mut |cx| {
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    });
    stats("clock tick", ticks, tc);
    stats("app frame", frames, fc);
}
