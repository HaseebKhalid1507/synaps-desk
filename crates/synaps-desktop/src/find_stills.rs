//! Stills of find's bar: the test kit's window drawn for real. GPUI's
//! headless app with this platform's text system and its headless GPU
//! renderer (no display, no compositor), the `--offline`
//! demo's idle session, Motion off, at 1440 × 900. Each still is a PNG in
//! `SYNAPS_STILLS` (default: `find-stills` in the temp dir):
//!
//! - `find-matches`: `frame`, its matches lit, the current one in the accent;
//! - `find-no-results`: `zebrafish`;
//! - `find-regex-error`: regex on, `frames/(`;
//! - `find-in-collapsed-card`: `cpu_ticks=46`, in a call's output, its run
//!   folded and the call closed: both opened for it.
//!
//! `cargo test -p synaps-desktop --features stills -- find_stills::` (a GPU,
//! no display needed; the feature links the real platform, which default
//! test builds leave out).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size};

use crate::app::AppView;
use crate::find::Toggle;

/// The app with real glyphs and a real renderer.
fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer)
}

/// Frames until the window asks for none, the clock on a little each.
fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        let d = std::time::Duration::from_millis(50);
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

/// The demo's window on its idle session, Motion off.
fn open(cx: &mut HeadlessAppContext) -> (AnyWindowHandle, Entity<AppView>) {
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
    (window, view)
}

/// Find open on `query` (`regex`: as a regular expression).
fn find(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, query: &str, regex: bool) {
    cx.update_window(w, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.find_open(window, cx);
            if v.panes.cur.search.opts.regex != regex {
                v.find_flip(Toggle::Regex, cx);
            }
            let input = v.panes.cur.search.input.clone().expect("the bar's field");
            input.update(cx, |i, cx| i.set_value(query.to_string(), window, cx));
            v.find_requery(cx);
            cx.notify();
        })
    })
    .expect("the window");
    cx.run_until_parked();
    settle(cx, w, view);
}

fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, name: &str) -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("find-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    cx.capture_screenshot(w).expect("a still").save(&path).expect("the still written");
    eprintln!("STILL {}", path.display());
    path
}

/// The bar's status as drawn, said with each still (checked by eye: the
/// stills are evidence, the behaviour is `find_ui_tests`').
fn status(cx: &mut HeadlessAppContext, view: &Entity<AppView>, name: &str) {
    let n = cx.update(|cx| view.read(cx).panes.cur.search.status().to_string());
    eprintln!("STATUS {name}: {n}");
}

#[test]
fn find_stills() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    for (name, query, regex) in [
        ("find-matches", "frame", false),
        ("find-no-results", "zebrafish", false),
        ("find-regex-error", "frames/(", true),
        ("find-in-collapsed-card", "cpu_ticks=46", false),
    ] {
        find(&mut cx, w, &view, query, regex);
        status(&mut cx, &view, name);
        shot(&mut cx, w, name);
    }
}
