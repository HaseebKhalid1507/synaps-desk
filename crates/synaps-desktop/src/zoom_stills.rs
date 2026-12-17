//! Stills of the image viewer's zoom ([`crate::zoom`]): the test kit's
//! window drawn for real, as `find_stills` draws its own (GPUI's headless
//! app with this platform's text system and its headless GPU renderer).
//! The `--offline` demo's idle session, Motion off, at 1440 × 900; a read
//! of a real image landed in it (a screenshot of this app,
//! `docs/img/dropout/before-frames-40-41.png`, 1992 × 700) and opened in
//! the image tab. Each still is a PNG in `SYNAPS_STILLS` (default:
//! `zoom-stills` in the temp dir):
//!
//! - `zoom-fit`: as it opens, the whole image in its pane, the readout
//!   `Fit · 55%`;
//! - `zoom-100`: 100% (the readout's flip), about the pane's middle;
//! - `zoom-400`: 400% about a point of its code, its decode settled at
//!   the image's own size and the GPU scaling it up.
//!
//! `cargo test -p synaps-desktop --features stills -- zoom_stills::` (a GPU,
//! no display needed).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, HeadlessAppContext, WindowBounds, WindowOptions, px, size};

use crate::app::AppView;

/// The real image: a screenshot of this app (its code, its cards).
const SHOT: &[u8] = include_bytes!("../../../docs/img/dropout/before-frames-40-41.png");
const SHOT_PX: (u32, u32) = (1992, 700);

fn app() -> HeadlessAppContext {
    let text = gpui_kit::platform::current_platform(true).text_system();
    HeadlessAppContext::with_platform(text, Arc::new(crate::glyph::Sprites), gpui_kit::platform::current_headless_renderer)
}

/// Frames until the window asks for none, the clock on a little each
/// (the zoom's settle and its decode land on the way).
fn settle(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>) {
    for _ in 0..40 {
        let d = std::time::Duration::from_millis(50);
        cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
        cx.advance_clock(d);
        cx.run_until_parked();
        let ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        let busy = cx.update(|cx| view.read(cx).images.borrow().sizes().3) > 0;
        if ran == 0 && !busy {
            break;
        }
    }
}

/// The demo's window on its idle session, Motion off, the screenshot read
/// into it and opened in the image tab.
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
    let path = "/home/you/work/synaps-desk/docs/img/dropout/before-frames-40-41.png";
    let (call, result) = crate::demo::read_image("toolu_shot", path, SHOT_PX.0, SHOT_PX.1, SHOT);
    view.update(cx, |v, cx| {
        let l = &v.model.lives[v.panes.cur.live];
        let (seq, sid) = (l.attachment().expect("attached"), l.active.as_ref().expect("a session").session_id.clone());
        let base_len = l.transcript.history_len();
        let messages = vec![
            serde_json::json!({"role": "user", "content": "what's in this one?"}),
            serde_json::json!({"role": "assistant", "content": [call]}),
            serde_json::json!({"role": "user", "content": [result]}),
        ];
        let update = synaps_client::HistoryUpdate::Append { base_len, messages };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    view.update(cx, |v, cx| {
        let s = v.panes.cur.rows.iter().flat_map(|r| r.images.as_deref().unwrap_or_default()).find(|s| &*s.key == "toolu_shot#0").cloned();
        v.open_image(&s.expect("the read's image"), false, cx);
    });
    cx.run_until_parked();
    settle(cx, window, &view);
    (window, view)
}

/// The visible image tab's zoom moved by `to` (its room, its view), as an
/// input would, and settled (its decode landed).
fn zoom(
    cx: &mut HeadlessAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    to: impl FnOnce(&crate::zoom::Room, &crate::zoom::View) -> Option<crate::zoom::Zoom>,
) {
    view.update(cx, |v, cx| {
        let tab = v.model.tabs.visible().map(|t| t.id).expect("the image tab");
        v.zoom_by(tab, true, to, cx);
    });
    cx.run_until_parked();
    settle(cx, w, view);
    let d = crate::zoom::SETTLE + std::time::Duration::from_millis(10);
    cx.update(|cx| view.read(cx).fx.set_clock(view.read(cx).fx.tick() + d));
    cx.advance_clock(d);
    cx.run_until_parked();
    settle(cx, w, view);
}

/// The still, said with its readout and what the viewer holds decoded.
fn shot(cx: &mut HeadlessAppContext, w: AnyWindowHandle, view: &Entity<AppView>, name: &str) -> PathBuf {
    let dir = std::env::var_os("SYNAPS_STILLS").map_or_else(|| std::env::temp_dir().join("zoom-stills"), PathBuf::from);
    std::fs::create_dir_all(&dir).expect("the stills' directory");
    let path = dir.join(format!("{name}.png"));
    let (words, fulls) = cx.update(|cx| {
        let v = view.read(cx);
        let z = v.model.tabs.visible().and_then(|t| t.image.as_ref()).map(|i| i.view).expect("the image tab");
        (z.room.map(|r| r.words(z.zoom)).unwrap_or_default(), v.images.borrow().fulls())
    });
    cx.capture_screenshot(w).expect("a still").save(&path).expect("the still written");
    eprintln!("STILL {} readout {words:?} decoded {fulls:?}", path.display());
    path
}

#[test]
fn zoom_stills() {
    let mut cx = app();
    let (w, view) = open(&mut cx);
    shot(&mut cx, w, &view, "zoom-fit");
    zoom(&mut cx, w, &view, |r, v| Some(v.toggle(r, r.middle())));
    shot(&mut cx, w, &view, "zoom-100");
    // About a point of its code: the `let upstream` line's start (image px
    // 400, 100), where it is drawn at 100%.
    zoom(&mut cx, w, &view, |r, v| {
        let p = r.place(v.zoom);
        let q = (p.origin.0 + 400. * p.scale, p.origin.1 + 100. * p.scale);
        Some(r.zoom_to(v.zoom, Some(4.), q))
    });
    shot(&mut cx, w, &view, "zoom-400");
    let fulls = cx.update(|cx| view.read(cx).images.borrow().fulls());
    assert!(fulls.iter().all(|f| f.2.0 <= SHOT_PX.0 && f.2.1 <= SHOT_PX.1), "never decoded past its own size: {fulls:?}");
}
