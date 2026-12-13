//! Stills of a file tab ([`crate::fileview`]): the test kit's window drawn
//! for real, as `zoom_stills` draws its own (GPUI's headless app with this
//! platform's text system and its headless GPU renderer). The `--offline`
//! demo's main session, Motion off, at 1440 × 900; each still is a PNG in
//! `SYNAPS_STILLS` (default: `file-stills` in the temp dir):
//!
//! - `file-write`: the write of `tests/refresh_race.rs`, its caption
//!   (`write payload · reported successful`), its 14 lines highlighted;
//! - `file-read`: the range read of `token_store.rs`: the lines it read
//!   (41–50, their numbers the file's), the gap rows around them, and its
//!   honest lines (an older snapshot: edited after it; what it didn't read;
//!   what a read can't show);
//! - `file-raw`: the read in Raw, the result as the wire carried it.
//!
//! `cargo test -p synaps-desktop --features stills -- file_stills::` (a GPU,
//! no display needed).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size};

use crate::app::AppView;
use crate::demo::{CWD, SID};

fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer)
}

/// Frames until the window asks for none and no highlighting job is
/// queued or running, the clock on a little each.
fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..60 {
        let d = std::time::Duration::from_millis(50);
        cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
        cx.advance_clock(d);
        cx.run_until_parked();
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        let busy = cx.update(|cx| {
            let work = &view.read(cx).model.open_files.wire.work;
            work.queued() + usize::from(work.running().is_some())
        });
        if ran == 0 && busy == 0 {
            break;
        }
    }
}

/// The demo's window on its main session, Motion off.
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
        let open = crate::app::Open::Attach { session_id: SID.into(), fallback: None, open: false };
        v.open_tab(open, crate::tabs::Place::Current);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    (window, view)
}

/// `path` (under the demo's folder) opened in the file tab, in `mode`.
fn show(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, path: &str, mode: crate::tabs::FileMode) {
    view.update(cx, |v, cx| {
        assert!(v.open_file(SID, &format!("{CWD}/{path}"), false, None, cx), "the session's files are here");
        let tab = v.model.tabs.visible().map(|t| t.id).expect("the file tab");
        v.file_mode(tab, mode);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, view);
}

/// The still, said with what the tab's view holds.
fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, name: &str) -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("file-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    let (views, held, work) = cx.update(|cx| {
        let of = &view.read(cx).model.open_files;
        (of.views.len(), of.views.held(), of.wire.work.held())
    });
    let img = cx.capture_screenshot(w).expect("a still");
    img.save(&path).expect("the still written");
    eprintln!("STILL {} {}x{} views {views} view state {held} B work held {work} B", path.display(), img.width(), img.height());
    path
}

#[test]
fn file_stills() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    show(&mut cx, w, &view, "crates/relay/tests/refresh_race.rs", crate::tabs::FileMode::Source);
    shot(&mut cx, w, &view, "file-write");
    show(&mut cx, w, &view, "crates/relay/src/token_store.rs", crate::tabs::FileMode::Source);
    shot(&mut cx, w, &view, "file-read");
    show(&mut cx, w, &view, "crates/relay/src/token_store.rs", crate::tabs::FileMode::Raw);
    shot(&mut cx, w, &view, "file-raw");
    let work = cx.update(|cx| view.read(cx).model.open_files.wire.work.held());
    assert_eq!(work, 0, "nothing held at rest");
}
