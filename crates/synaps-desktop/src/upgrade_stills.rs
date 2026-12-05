//! Stills of the main screens, to diff a GPUI upgrade against main pixel by
//! pixel: the test kit's window drawn for real, as `find_stills` draws
//! find's bar (GPUI's headless app with this platform's text system and its
//! headless GPU renderer; no display). The `--offline` demo, Motion off,
//! split panes on (as a launch with no settings file), 1440 × 900, each
//! screen in a window of its own, at each scale in
//! `SYNAPS_STILLS_SCALES` (default `1,1.25`):
//!
//! - `transcript`: the demo's session (tool calls, the subagents' cards, a
//!   confirmation waiting), the right rail beside it;
//! - `rail`: the idle session, its rail's GT dial and Grid context meter;
//! - `find`: the idle session, find open on `frame`;
//! - `images`: the images session (a user's screenshot, a read's, a strip);
//! - `usage`: Usage on the design fixtures;
//! - `settings`: Settings;
//! - `split`: two panes, the demo's session left and the idle one right.
//!
//! Each still is `<screen>@<scale>.png` in `SYNAPS_STILLS` (default:
//! `upgrade-stills` in the temp dir).
//!
//! `cargo test -p synaps-desktop --features stills -- upgrade_stills::`

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, TestAppContext, WindowBounds, WindowOptions, px, size,
};

use crate::app::{AppView, Open};
use crate::tabs::{Kind, Place};

/// The app with real glyphs and a real renderer.
fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer);
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        let text = crate::theme::Panels::default().text_size;
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text }, cx);
        crate::app::bind_keys(cx);
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Off), lock: None });
        crate::motion::Level::apply(cx);
    });
    cx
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

/// The window's display scale. The headless context has no setter on
/// every GPUI this has to run on, so a test context is pointed at its app
/// (its test window's is the one used).
fn scale_to(cx: &mut HeadlessAppContext, w: AnyWindowHandle, scale: f32) {
    let mut t = TestAppContext::single();
    t.app = cx.app.clone();
    t.simulate_window_scale_factor_change(w, scale);
    cx.run_until_parked();
}

/// The demo's window at `scale`, on session `sid`.
fn open(cx: &mut HeadlessAppContext, scale: f32, sid: &str) -> (AnyWindowHandle, Entity<AppView>) {
    let (window, view) = cx.update(|cx| {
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
        .expect("a window")
    });
    cx.run_until_parked();
    scale_to(cx, window, scale);
    settle(cx, window, &view);
    attach(cx, window, &view, sid);
    (window, view)
}

fn attach(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, sid: &str) {
    view.update(cx, |v, cx| {
        v.open_tab(Open::Attach { session_id: sid.into(), fallback: None, open: false }, Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, view);
}

fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, name: &str, scale: f32) {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("upgrade-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}@{scale}.png"));
    let img = cx.capture_screenshot(w).expect("a still");
    eprintln!("STILL {} {}x{}", path.display(), img.width(), img.height());
    img.save(&path).expect("the still written");
    cx.update_window(w, |_, window, _| window.remove_window()).expect("the window");
    cx.run_until_parked();
}

#[test]
fn upgrade_stills() {
    let scales: Vec<f32> = std::env::var("SYNAPS_STILLS_SCALES")
        .unwrap_or_else(|_| "1,1.25".into())
        .split(',')
        .map(|s| s.trim().parse().expect("a scale"))
        .collect();
    let mut cx = app();
    for scale in scales {
        let (w, _) = open(&mut cx, scale, crate::demo::SID);
        shot(&mut cx, w, "transcript", scale);

        let (w, _) = open(&mut cx, scale, crate::demo::IDLE_CPU);
        shot(&mut cx, w, "rail", scale);

        let (w, view) = open(&mut cx, scale, crate::demo::IDLE_CPU);
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.find_open(window, cx);
                let input = v.panes.cur.search.input.clone().expect("the bar's field");
                input.update(cx, |i, cx| i.set_value("frame".to_string(), window, cx));
                v.find_requery(cx);
                cx.notify();
            })
        })
        .expect("the window");
        cx.run_until_parked();
        settle(&mut cx, w, &view);
        shot(&mut cx, w, "find", scale);

        let (w, _) = open(&mut cx, scale, crate::demo::IMAGES);
        shot(&mut cx, w, "images", scale);

        let (w, view) = open(&mut cx, scale, crate::demo::IDLE_CPU);
        view.update(&mut cx, |v, _| v.client = None);
        view.update(&mut cx, |v, cx| v.open_view(Kind::Usage, cx));
        cx.run_until_parked();
        settle(&mut cx, w, &view);
        assert!(cx.update(|cx| view.read(cx).usage.board.is_some()), "the fixtures' board");
        shot(&mut cx, w, "usage", scale);

        let (w, view) = open(&mut cx, scale, crate::demo::IDLE_CPU);
        view.update(&mut cx, |v, cx| v.open_view(Kind::Settings, cx));
        cx.run_until_parked();
        settle(&mut cx, w, &view);
        shot(&mut cx, w, "settings", scale);

        let (w, view) = open(&mut cx, scale, crate::demo::SID);
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.split_pane(None, window, cx);
                cx.notify();
            })
        })
        .expect("the window");
        cx.run_until_parked();
        settle(&mut cx, w, &view);
        assert_eq!(cx.update(|cx| view.read(cx).panes.len()), 2, "two panes");
        attach(&mut cx, w, &view, crate::demo::IDLE_CPU);
        shot(&mut cx, w, "split", scale);
    }
}
