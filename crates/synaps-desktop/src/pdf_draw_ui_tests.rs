//! A PDF tab's pages in the window (P3b-1c-2, [`crate::pdf_draw`]): its
//! pages where its place puts them, each its raster, the caption's page N
//! of M and zoom; a wheel scrolls it, Ctrl/Cmd with a wheel or a pad's
//! scroll and a pinch zoom about the pointer, a double-click and the
//! readout flip Fit ↔ 100%; its bare keys zoom, pan and turn pages, and
//! modified ones stay the app's. A frame draws at most
//! [`pdf_view::DRAWN_MAX`] pages one by one; viewers on screen share the
//! viewers' bytes; a tab switched away lets its rasters go, out of the
//! atlas. Against fake helpers (`pdf_test_roles`).

use std::time::{Duration, Instant};

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PinchEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, point, px,
};
use serde_json::{Value, json};

use super::answer_tests::attachment;
use super::images_ui_tests::{bounds, later, open, split};
use super::settings_continuity_tests::input;
use super::settle;
use crate::app::AppView;
use crate::demo::IMAGES;
use crate::pdf_draw::{PAGE_FAILED, PAUSED, card_words, note_words, page_line};
use crate::pdf_host::{Budget, Config, PdfError, Reaper, Service};
use crate::pdf_proto::Code;
use crate::pdf_test_roles::Mark;
use crate::pdf_view::{self, Spot};
use crate::pdf_window::{Broke, Card, Pdfs, Place};
use crate::zoom;

struct Tab {
    w: AnyWindowHandle,
    view: Entity<AppView>,
    tab: u64,
    _e: async_channel::Receiver<synaps_client::Event>,
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A user message with a PDF (its pages the fake helper's).
fn history() -> Vec<Value> {
    let pdf = b64(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<< >>\nendobj\n");
    vec![json!({"role": "user", "content": [
        {"type": "text", "text": "read this"},
        {"type": "document", "title": "spec.pdf", "source": {"type": "base64", "media_type": "application/pdf", "data": pdf}},
    ]})]
}

/// Until `done`, the window's own wakes drawing it (a frame each look).
fn until(cx: &mut TestAppContext, w: AnyWindowHandle, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !done(cx) {
        assert!(Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
        settle(cx, w, 1);
    }
}

/// The demo `h` tall, its history a PDF whose window's service is a fake
/// helper (`role`'s pages), the PDF opened in the file tab (`own`: a tab
/// of its own) and its frame's rasters landed and drawn; the keys on the
/// window's surface.
fn pdf_tab(cx: &mut TestAppContext, role: &'static str, h: f32) -> Tab {
    pdf_tab_cfg(cx, crate::pdf_test_roles::config(role), h)
}

/// As [`pdf_tab`], its service's settings `cfg`.
fn pdf_tab_cfg(cx: &mut TestAppContext, cfg: Config, h: f32) -> Tab {
    let t = pdf_opened_cfg(cx, cfg, h);
    landed(cx, &t);
    surface(cx, &t);
    t
}

/// As [`pdf_tab`], its PDF opened in the file tab and drawn, nothing
/// waited for.
fn pdf_opened(cx: &mut TestAppContext, role: &'static str, h: f32) -> Tab {
    pdf_opened_cfg(cx, crate::pdf_test_roles::config(role), h)
}

/// As [`pdf_opened`], its service's settings `cfg`.
fn pdf_opened_cfg(cx: &mut TestAppContext, cfg: Config, h: f32) -> Tab {
    let (w, view, e) = open(cx, IMAGES, h);
    cx.executor().allow_parking();
    view.update(cx, |v, _| {
        // As the app's: its rasters paid from the window's viewers' budget,
        // the service's own none.
        v.file_views.pdfs = Pdfs::with_start(move |work| {
            Service::start_with(
                cfg.clone(),
                Duration::from_secs(60),
                Reaper::new(Duration::from_secs(2)),
                Budget::new(1 << 40),
                Budget::new(0),
                work,
            )
        });
    });
    let (seq, sid) = attachment(cx, &view);
    view.update(cx, |v, cx| {
        let update = synaps_client::HistoryUpdate::Replace { messages: history() };
        v.apply_batch(vec![synaps_client::Event::History { attach_seq: seq, session_id: sid, seq: 0, update, hashed: None }], cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    let tab = opened(cx, w, &view, false);
    Tab { w, view, tab, _e: e }
}

/// The PDF opened in the current pane (`own`: a tab of its own): its tab.
fn opened(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, own: bool) -> u64 {
    let chip = synaps_client::transcript::docs::chips(history()[0]["content"].as_array().unwrap(), 0).remove(0);
    view.update(cx, |v, cx| {
        assert!(v.open_doc(IMAGES, &chip, own, cx), "opened");
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    view.read_with(cx, |v, _| v.model.tabs.visible().map(|t| t.id).unwrap())
}

/// Until its frame's plan is held and nothing is outstanding.
fn landed(cx: &mut TestAppContext, t: &Tab) {
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its rasters landed", |cx| {
        view.read_with(cx, |v, _| {
            let p = &v.file_views.pdfs;
            p.outstanding() == 0 && p.landing(tab) == 0 && !p.held(tab).is_empty()
        })
    });
    settle(cx, t.w, 8);
}

fn surface(cx: &mut TestAppContext, t: &Tab) {
    let view = t.view.clone();
    cx.update_window(t.w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
}

fn place(cx: &mut TestAppContext, t: &Tab) -> Place {
    t.view.update(cx, |v, _| v.file_views.pdfs.place_mut(t.tab).cloned()).expect("its place")
}

fn port(cx: &mut TestAppContext, t: &Tab) -> Bounds<Pixels> {
    bounds(cx, t.w, "pdf-port".into()).expect("its viewport")
}

/// Window point `at` in the viewport (logical px).
fn local(b: Bounds<Pixels>, at: Point<Pixels>) -> (f32, f32) {
    (f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y))
}

/// The column point (points) under viewport point `q` as `pl` draws it.
fn under(pl: &Place, q: (f32, f32)) -> (f64, f64) {
    let f = pl.column.frame(pl.port, pl.spot);
    (f.corner.0 + f64::from(q.0) / f.per_pt, f.corner.1 + f64::from(q.1) / f.per_pt)
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

fn wheel(cx: &mut TestAppContext, t: &Tab, at: Point<Pixels>, delta: ScrollDelta, modifiers: Modifiers) {
    input(cx, t.w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }));
    let ev = ScrollEvent { position: at, delta, modifiers, touch_phase: TouchPhase::Moved, source: ScrollSource::Pointer };
    input(cx, t.w, PlatformInput::Scroll(ev));
    settle(cx, t.w, 8);
}

fn key(cx: &mut TestAppContext, t: &Tab, k: &str, modifiers: Modifiers) {
    let typed = !(modifiers.control || modifiers.platform || modifiers.alt);
    let ks = Keystroke { modifiers, key: k.into(), key_char: typed.then(|| k.to_string()) };
    cx.update_window(t.w, |_, window, cx| {
        window.dispatch_keystroke(ks, cx);
    })
    .expect("the window");
    cx.run_until_parked();
    settle(cx, t.w, 8);
}

fn press_at(cx: &mut TestAppContext, t: &Tab, at: Point<Pixels>, clicks: usize) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    input(cx, t.w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }));
    input(cx, t.w, PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers, click_count: clicks, first_mouse: false }));
    input(cx, t.w, PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers, click_count: clicks }));
    settle(cx, t.w, 8);
}

fn pinch(cx: &mut TestAppContext, t: &Tab, at: Point<Pixels>, delta: f32, phase: TouchPhase) {
    input(cx, t.w, PlatformInput::Pinch(PinchEvent { position: at, delta, modifiers: Modifiers::default(), phase }));
    settle(cx, t.w, 8);
}

fn spot(cx: &mut TestAppContext, t: &Tab) -> Spot {
    place(cx, t).spot
}

/// Its pages drawn where its place puts them, each its raster as the
/// frame's plan asked for it within its share (the viewers' bytes, alone
/// on screen), its viewport its place's; the caption's page N of M and
/// zoom.
#[gpui_kit::test]
fn a_pdf_tab_draws_its_pages_rasters_and_page_n_of_m(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:pages_3", 1200.);
    let (pl, b) = (place(cx, &t), port(cx, &t));
    assert_eq!(pl.port, (f32::from(b.size.width), f32::from(b.size.height)), "its viewport's size");
    let c = pl.column.clone();
    assert_eq!((c.pages(), pl.spot), (3, c.opened(pl.port)), "opened at Fit, its top at the top");
    let fr = c.frame(pl.port, pl.spot);
    let (one, rest) = c.drawn(fr, pl.port);
    assert!(rest.is_none() && one.start == 0 && !one.is_empty());
    for i in one.clone() {
        let (l, top, pw, ph) = c.page(i);
        let ((x, y), (x2, y2)) = (fr.port((l, top)), fr.port((l + pw, top + ph)));
        let r = bounds(cx, t.w, format!("pdf-raster {i}")).unwrap_or_else(|| panic!("page {i}'s raster drawn"));
        let want = (f32::from(b.origin.x) + x, f32::from(b.origin.y) + y, x2 - x, y2 - y);
        let got = (f32::from(r.origin.x), f32::from(r.origin.y), f32::from(r.size.width), f32::from(r.size.height));
        assert!(
            (want.0 - got.0).abs() < 0.5 && (want.1 - got.1).abs() < 0.5 && (want.2 - got.2).abs() < 0.5 && (want.3 - got.3).abs() < 0.5,
            "page {i}: {got:?}, want {want:?}"
        );
    }
    assert!(bounds(cx, t.w, format!("pdf-raster {}", one.end)).is_none() && bounds(cx, t.w, "pdf-strip".into()).is_none());
    let (cap, dpr) = (
        t.view.read_with(cx, |v, _| v.images.borrow().viewer_cap()) as u64,
        cx.update_window(t.w, |_, window, _| window.scale_factor()).unwrap(),
    );
    let plan = c.rasters(c.visible(fr, pl.port), c.scale(pl.port, pl.spot), dpr, cap);
    t.view.read_with(cx, |v, _| {
        let p = &v.file_views.pdfs;
        assert_eq!((p.held(t.tab), p.share(t.tab), p.gone_len()), (plan, cap, 0));
    });
    let words = pdf_view::zoom_words(&c.room(pl.port), pl.spot);
    assert!(words.starts_with("Fit · "));
    assert!(bounds(cx, t.w, format!("pdf-zoom {words}")).is_some());
    assert!(bounds(cx, t.w, "pdf-page-of Page 1 / 3".into()).is_some());
    // Its caption is its card's: its name.
    assert!(bounds(cx, t.w, "file-name".into()).is_some() && bounds(cx, t.w, "doc-card".into()).is_none());
}

/// A wheel scrolls it (Fit too), Shift across; Ctrl or Super with a
/// wheel's notch steps about the pointer, a pad's scroll by its length;
/// page N follows.
#[gpui_kit::test]
fn the_wheel_scrolls_and_ctrl_wheel_zooms_about_the_pointer(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:pages_40", 1200.);
    let b = port(cx, &t);
    let at = point(b.origin.x + b.size.width * 0.3, b.origin.y + b.size.height * 0.4);
    let q = local(b, at);
    let pl = place(cx, &t);
    let lines = |y: f32| ScrollDelta::Lines(point(0., y));
    wheel(cx, &t, at, lines(-3.), Modifiers::default());
    let d = -3. * crate::scroll::LINE_PX;
    assert_eq!(spot(cx, &t), pl.column.pan(pl.port, pl.spot, (0., d)), "scrolled down, at Fit");
    // Ctrl and a notch: a step in, about the pointer.
    let pl = place(cx, &t);
    wheel(cx, &t, at, lines(zoom::NOTCH_LINES), Modifiers::control());
    let now = place(cx, &t);
    assert_eq!(now.spot, pl.column.step(pl.port, pl.spot, 1., q));
    assert!(now.spot.scale.is_some() && near(under(&now, q), under(&pl, q)), "the point under the pointer kept");
    // Super and a pad's 60 px: a step's scale, at once.
    let pl = now;
    wheel(cx, &t, at, ScrollDelta::Pixels(point(px(0.), px(zoom::NOTCH_PX))), Modifiers { platform: true, ..Default::default() });
    let now = place(cx, &t);
    assert_eq!(now.spot, pl.column.scaled(pl.port, pl.spot, zoom::STEP, q));
    assert!(near(under(&now, q), under(&pl, q)));
    // Zoomed past its width: Shift scrolls across.
    let pl = now;
    wheel(cx, &t, at, lines(-2.), Modifiers::shift());
    assert_eq!(spot(cx, &t), pl.column.pan(pl.port, pl.spot, (-2. * crate::scroll::LINE_PX, 0.)));
    assert_ne!(spot(cx, &t).centre.0, pl.spot.centre.0, "it moved across");
    // Far down: page N.
    for _ in 0..40 {
        wheel(cx, &t, at, lines(-30.), Modifiers::default());
    }
    let pl = place(cx, &t);
    let n = pl.column.current(pl.column.frame(pl.port, pl.spot), pl.port);
    assert!(n > 0);
    assert!(bounds(cx, t.w, format!("pdf-page-of Page {} / 40", n + 1)).is_some());
}

/// Its bare keys: `=`/`+` and `-` a step, `0` Fit, `1` 100% (about the
/// middle), the arrows pan, Page Up/Down a page, Home and End. With Ctrl,
/// Alt, Super or Fn they're not its.
#[gpui_kit::test]
fn its_keys_zoom_pan_and_turn_pages_and_modified_ones_arent_its(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:pages_40", 1200.);
    let none = Modifiers::default();
    let mid = |pl: &Place| (pl.port.0 / 2., pl.port.1 / 2.);
    let now = |pl: &Place| pl.column.current(pl.column.frame(pl.port, pl.spot), pl.port);
    type To = fn(&Place, (f32, f32), usize) -> Spot;
    let zooms: [(&str, To); 5] = [
        ("=", |pl, m, _| pl.column.step(pl.port, pl.spot, 1., m)),
        ("+", |pl, m, _| pl.column.step(pl.port, pl.spot, 1., m)),
        ("-", |pl, m, _| pl.column.step(pl.port, pl.spot, -1., m)),
        ("1", |pl, m, _| pl.column.zoom_to(pl.port, pl.spot, Some(1.), m)),
        ("0", |pl, m, _| pl.column.zoom_to(pl.port, pl.spot, None, m)),
    ];
    let moves: [(&str, To); 8] = [
        ("right", |pl, _, _| pl.column.pan(pl.port, pl.spot, (-pl.port.0 * zoom::KEY_PAN, 0.))),
        ("left", |pl, _, _| pl.column.pan(pl.port, pl.spot, (pl.port.0 * zoom::KEY_PAN, 0.))),
        ("down", |pl, _, _| pl.column.pan(pl.port, pl.spot, (0., -pl.port.1 * zoom::KEY_PAN))),
        ("up", |pl, _, _| pl.column.pan(pl.port, pl.spot, (0., pl.port.1 * zoom::KEY_PAN))),
        ("pagedown", |pl, _, n| pl.column.to_page(pl.port, pl.spot, n + 1)),
        ("pagedown", |pl, _, n| pl.column.to_page(pl.port, pl.spot, n + 1)),
        ("pageup", |pl, _, n| pl.column.to_page(pl.port, pl.spot, n - 1)),
        ("end", |pl, _, _| pl.column.to_page(pl.port, pl.spot, 39)),
    ];
    let press = |cx: &mut TestAppContext, k: &str, to: To| {
        let pl = place(cx, &t);
        let want = to(&pl, mid(&pl), now(&pl));
        assert_ne!(want, pl.spot, "{k} moves it");
        key(cx, &t, k, none);
        assert_eq!(spot(cx, &t), want, "{k}");
    };
    for (k, to) in zooms {
        press(cx, k, to);
    }
    // Wider than its pane, so it pans across too.
    loop {
        let pl = place(cx, &t);
        if pl.column.size().0 * pl.column.frame(pl.port, pl.spot).per_pt > f64::from(pl.port.0) * 1.5 {
            break;
        }
        key(cx, &t, "=", none);
    }
    for (k, to) in moves {
        press(cx, k, to);
    }
    press(cx, "home", |pl, _, _| pl.column.to_page(pl.port, pl.spot, 0));
    // The last page, Page Down: no further.
    key(cx, &t, "end", none);
    let was = spot(cx, &t);
    key(cx, &t, "pagedown", none);
    assert_eq!(spot(cx, &t), was, "at the end");
    key(cx, &t, "home", none);
    let was = spot(cx, &t);
    key(cx, &t, "pageup", none);
    assert_eq!(spot(cx, &t), was, "at the top");
    key(cx, &t, "down", none);
    let was = spot(cx, &t);
    assert!(was.scale.is_some());
    for m in
        [Modifiers::control(), Modifiers { alt: true, ..none }, Modifiers { platform: true, ..none }, Modifiers { function: true, ..none }]
    {
        key(cx, &t, "0", m);
        key(cx, &t, "home", m);
        assert_eq!(spot(cx, &t), was, "{m:?}: not its");
    }
}

/// A pinch zooms about its point by the gesture's own scale since it
/// began, whatever its events; a double-click flips Fit ↔ 100% about
/// itself (a single one, or one on the caption, doesn't); the readout
/// flips it about the middle.
#[gpui_kit::test]
fn a_pinch_a_double_click_and_the_readout_zoom_about_their_point(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:pages_3", 1200.);
    let b = port(cx, &t);
    let at = point(b.origin.x + b.size.width * 0.4, b.origin.y + b.size.height * 0.3);
    let q = local(b, at);
    let pl = place(cx, &t);
    let from = pl.column.scale(pl.port, pl.spot);
    let hand = |was: f32, d: f32| zoom::Pinch::NATIVE.next(was, d);
    pinch(cx, &t, at, 0., TouchPhase::Started);
    assert_eq!(spot(cx, &t), pl.spot, "begun: nothing yet");
    pinch(cx, &t, at, 0.5, TouchPhase::Moved);
    let h1 = hand(1., 0.5);
    assert_eq!(spot(cx, &t), pl.column.zoom_to(pl.port, pl.spot, Some(from * h1), q));
    let mid = place(cx, &t);
    pinch(cx, &t, at, 0.25, TouchPhase::Moved);
    let now = place(cx, &t);
    assert_eq!(now.spot, mid.column.zoom_to(mid.port, mid.spot, Some(from * hand(h1, 0.25)), q), "by the gesture since it began");
    assert!(near(under(&now, q), under(&pl, q)), "the point under it kept");
    pinch(cx, &t, at, 0., TouchPhase::Ended);
    // A new gesture's event with no Started: from where it is now.
    let pl = place(cx, &t);
    pinch(cx, &t, at, 0.5, TouchPhase::Moved);
    assert_eq!(spot(cx, &t), pl.column.zoom_to(pl.port, pl.spot, Some(pl.column.scale(pl.port, pl.spot) * hand(1., 0.5)), q));
    pinch(cx, &t, at, 0., TouchPhase::Ended);
    // A double-click: Fit, about itself; again: 100%.
    let pl = place(cx, &t);
    press_at(cx, &t, at, 1);
    assert_eq!(spot(cx, &t), pl.spot, "one click: nothing");
    press_at(cx, &t, at, 2);
    assert_eq!(spot(cx, &t), pl.column.toggle(pl.port, pl.spot, q));
    let pl = place(cx, &t);
    assert_eq!(pl.spot.scale, None);
    press_at(cx, &t, at, 2);
    assert_eq!(spot(cx, &t), pl.column.toggle(pl.port, pl.spot, q));
    assert_eq!(spot(cx, &t).scale, Some(1.));
    // On the caption: not its.
    let pl = place(cx, &t);
    let name = bounds(cx, t.w, "file-name".into()).expect("its name").center();
    press_at(cx, &t, name, 2);
    assert_eq!(spot(cx, &t), pl.spot);
    // The readout: about the middle.
    let words = pdf_view::zoom_words(&pl.column.room(pl.port), pl.spot);
    let r = bounds(cx, t.w, format!("pdf-zoom {words}")).expect("its readout").center();
    press_at(cx, &t, r, 1);
    assert_eq!(spot(cx, &t), pl.column.toggle(pl.port, pl.spot, (pl.port.0 / 2., pl.port.1 / 2.)));
}

/// Hundreds of pages in view: at most [`pdf_view::DRAWN_MAX`] drawn one
/// by one, the rest one strip where they are, and at most
/// [`pdf_view::RASTERS_MAX`] asked for.
#[gpui_kit::test]
fn a_frame_draws_at_most_drawn_max_pages_and_the_rest_one_strip(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:slivers_400", 2400.);
    let pl = place(cx, &t);
    let c = pl.column.clone();
    let fr = c.frame(pl.port, pl.spot);
    assert!(c.visible(fr, pl.port).len() > pdf_view::DRAWN_MAX + 8, "more in view than it draws one by one");
    let drawn = (0..400)
        .filter(|i| bounds(cx, t.w, format!("pdf-raster {i}")).or_else(|| bounds(cx, t.w, format!("pdf-page {i}"))).is_some())
        .count();
    assert_eq!(drawn, pdf_view::DRAWN_MAX);
    let (_, rest) = c.drawn(fr, pl.port);
    let rest = rest.expect("a strip");
    let b = port(cx, &t);
    let (top, (_, last, _, lh)) = (c.page(rest.start).1, c.page(rest.end - 1));
    let ((x, y), (x2, y2)) = (fr.port((0., top)), fr.port((c.size().0, last + lh)));
    let s = bounds(cx, t.w, "pdf-strip".into()).expect("the strip");
    let got = (f32::from(s.origin.x - b.origin.x), f32::from(s.origin.y - b.origin.y), f32::from(s.size.width), f32::from(s.size.height));
    let want = (x, y, x2 - x, y2 - y);
    assert!(
        (got.0 - want.0).abs() < 0.5 && (got.1 - want.1).abs() < 0.5 && (got.2 - want.2).abs() < 0.5 && (got.3 - want.3).abs() < 0.5,
        "{got:?}, want {want:?}"
    );
    let held = t.view.read_with(cx, |v, _| v.file_views.pdfs.held(t.tab).len());
    assert_eq!(held, pdf_view::RASTERS_MAX);
}

/// Two PDF viewers on screen share the viewers' bytes; switched away, a
/// tab's rasters go, out of the atlas.
#[gpui_kit::test]
fn viewers_on_screen_share_the_viewers_bytes_and_one_switched_away_lets_go(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:pages_3", 1200.);
    let cap = t.view.read_with(cx, |v, _| v.images.borrow().viewer_cap()) as u64;
    split(cx, t.w, &t.view, 0.5);
    let other = opened(cx, t.w, &t.view, true);
    // The first pane shows its PDF tab too.
    let (first, ix) = t.view.read_with(cx, |v, _| {
        let p = &v.panes.rest[0];
        (p.id, p.parked.tabs.iter().position(|x| x.id == t.tab).expect("its tab"))
    });
    t.view.update(cx, |v, cx| {
        v.focus_pane(first, crate::pane::KeysTo::Pane, cx);
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, t.w, 8);
    let both = Tab { w: t.w, view: t.view.clone(), tab: other, _e: t._e.clone() };
    landed(cx, &both);
    t.view.read_with(cx, |v, _| {
        assert_eq!(v.viewers_on_screen(), 2);
        let p = &v.file_views.pdfs;
        assert_eq!((p.share(t.tab), p.share(other)), (cap / 2, cap / 2));
        assert!(!p.held(t.tab).is_empty() && !p.held(other).is_empty());
    });
    // The first pane back to its session: its tab's rasters let go of, and
    // out of the atlas by the frame.
    t.view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|x| x.kind == crate::tabs::Kind::Session).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, t.w, 8);
    t.view.read_with(cx, |v, _| {
        let p = &v.file_views.pdfs;
        assert_eq!((p.held(t.tab).len(), p.gone_len()), (0, 0));
        assert_eq!(v.viewers_on_screen(), 1);
    });
}

/// Tab `t`'s plan as its drawing makes it now: its rasters in view at its
/// scale within its share.
fn plan(cx: &mut TestAppContext, t: &Tab) -> Vec<pdf_view::Ask> {
    let pl = place(cx, t);
    let dpr = cx.update_window(t.w, |_, window, _| window.scale_factor()).expect("the window");
    let share = t.view.read_with(cx, |v, _| v.pdf_share());
    let c = &pl.column;
    c.rasters(c.visible(c.frame(pl.port, pl.spot), pl.port), c.scale(pl.port, pl.spot), dpr, share)
}

/// Until tab `t` holds its plan now, nothing outstanding or landing.
fn holds_its_plan(cx: &mut TestAppContext, t: &Tab) {
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its plan held", |cx| {
        let want = plan(cx, t);
        view.read_with(cx, |v, _| {
            let p = &v.file_views.pdfs;
            p.outstanding() == 0 && p.landing(tab) == 0 && p.held(tab) == want
        })
    });
}

/// R228-03: a burst of zoom steps (Ctrl and a wheel's notches, a pad's
/// scroll, a pinch; across raster boxes) asks for no raster while it
/// moves: its frames draw the rasters it holds, stretched. Once it has
/// settled ([`zoom::SETTLE`] after its last step, the window's one timer),
/// one plan is sent, the settled scale's, and lands; no timer is left.
#[gpui_kit::test]
fn a_zoom_burst_asks_for_rasters_once_it_has_settled(cx: &mut TestAppContext) {
    let t = pdf_tab(cx, "fake:pages_3", 1200.);
    let b = port(cx, &t);
    let at = point(b.origin.x + b.size.width * 0.5, b.origin.y + b.size.height * 0.3);
    let tab = t.tab;
    let seen = |cx: &mut TestAppContext| t.view.read_with(cx, |v, _| (v.file_views.pdfs.held(tab), v.file_views.pdfs.asked()));
    let fit = place(cx, &t);
    let before = seen(cx);
    let lines = |y: f32| ScrollDelta::Lines(point(0., y));
    for _ in 0..3 {
        wheel(cx, &t, at, lines(zoom::NOTCH_LINES), Modifiers::control());
        assert_eq!(seen(cx), before, "nothing asked while it moves");
    }
    wheel(cx, &t, at, ScrollDelta::Pixels(point(px(0.), px(2. * zoom::NOTCH_PX))), Modifiers::control());
    pinch(cx, &t, at, 0.3, TouchPhase::Started);
    pinch(cx, &t, at, 0.4, TouchPhase::Moved);
    pinch(cx, &t, at, 0., TouchPhase::Ended);
    let pl = place(cx, &t);
    let scale = |pl: &Place| pl.column.scale(pl.port, pl.spot);
    assert!(pl.settling && scale(&pl) > 2. * scale(&fit), "far in: {} from {}", scale(&pl), scale(&fit));
    assert_eq!(seen(cx), before, "nothing asked while it moves: its old rasters drawn, stretched");
    assert!(bounds(cx, t.w, "pdf-raster 0".into()).is_some());
    later(cx, &t.view, zoom::SETTLE.as_millis() as u64 + 10);
    holds_its_plan(cx, &t);
    let want = plan(cx, &t);
    let (held, asked) = seen(cx);
    assert_eq!(held, want);
    assert!(want.iter().all(|a| !before.0.contains(a)), "the settled scale's");
    assert_eq!(asked - before.1, want.len() as u64, "one plan, once it settled");
    assert!(!place(cx, &t).settling && t.view.read_with(cx, |v, _| v.zoom_settle.is_none()), "no timer at rest");
}

/// R228-02, through the window's own wakes: its supervisor held, each
/// viewport scrolled supersedes the renders it sent for pages its new
/// plan doesn't ask for, each alone, their slots held till they're
/// answered; the table full of them, a jump to its last pages waits. Let
/// go, every superseded render is answered unrun and its slot comes back,
/// and the last pages' are the only ones rendered, sent by a frame its
/// wakes drew: no input and no frame of the test's.
#[gpui_kit::test]
fn a_jump_off_its_queued_pages_supersedes_them_and_its_own_go_first(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::mpsc;

    use crate::pdf_host::Job;
    use crate::pdf_jobs::PDF_JOBS_MAX;
    let t = pdf_tab(cx, "fake:pages_200", 1200.);
    let tab = t.tab;
    // Small pages, many in view: a viewport's turn asks for many.
    t.view.update(cx, |v, cx| v.pdf_moved(tab, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(zoom::FLOOR), (0., 0.)), cx));
    later(cx, &t.view, zoom::SETTLE.as_millis() as u64 + 10);
    holds_its_plan(cx, &t);
    let send = |cx: &mut TestAppContext, job: Job| t.view.read_with(cx, |v, _| v.file_views.pdfs.service().expect("started").send(job));
    let rendered = |cx: &mut TestAppContext| {
        let (tx, rx) = mpsc::channel();
        send(cx, Job::Status(tx));
        rx.recv_timeout(Duration::from_secs(30)).expect("its status").rendered
    };
    let before = rendered(cx);
    let (go, wait) = mpsc::channel();
    let (held, there) = mpsc::channel();
    send(cx, Job::Hold { held, go: wait });
    there.recv_timeout(Duration::from_secs(10)).expect("held");
    let pdfs = |cx: &mut TestAppContext| t.view.read_with(cx, |v, _| (v.file_views.pdfs.outstanding(), v.file_views.pdfs.sent(tab)));
    let mut turns = 0;
    while pdfs(cx).0 < PDF_JOBS_MAX {
        let port = place(cx, &t).port;
        t.view.update(cx, |v, cx| v.pdf_moved(tab, |pl| pl.column.pan(pl.port, pl.spot, (0., -port.1)), cx));
        settle(cx, t.w, 8);
        turns += 1;
        assert!(turns <= 12, "a viewport a turn fills the table: {:?}", pdfs(cx));
    }
    key(cx, &t, "end", Modifiers::default());
    let last = plan(cx, &t);
    assert!(last.iter().any(|a| a.page == 199));
    assert_eq!(pdfs(cx), (PDF_JOBS_MAX, 0), "the table full of superseded renders: its own wait");
    let told = Rc::new(Cell::new(0));
    let t2 = told.clone();
    cx.update(|cx| cx.observe(&t.view, move |_, _| t2.set(t2.get() + 1)).detach());
    go.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
        let (out, held) = t.view.read_with(cx, |v, _| (v.file_views.pdfs.outstanding(), v.file_views.pdfs.held(tab)));
        if out == 0 && held == last {
            break;
        }
        assert!(Instant::now() < until, "never: {out} outstanding, {} of {} held", held.len(), last.len());
    }
    assert!(told.get() > 0, "drawn again by its wakes");
    assert_eq!(rendered(cx) - before, last.len() as u64, "only its last pages' ran: every superseded one answered unrun");
}

/// R228-01, through the window's own wakes: its rasters are paid from the
/// window's viewers' budget, shared with its image viewers. With the
/// budget all but taken (another viewer's decode), a settled zoom's plan
/// is refused and waits, its old rasters drawn; that decode let go of,
/// the budget's wake draws the window again and the plan is sent and
/// lands: no input, no frame of the test's.
#[gpui_kit::test]
fn a_plan_the_budget_refused_is_sent_when_its_bytes_come_back(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;
    let t = pdf_tab(cx, "fake:pages_3", 1200.);
    let tab = t.tab;
    let budget = t.view.update(cx, |v, cx| v.viewers_budget(cx));
    let cap = t.view.read_with(cx, |v, _| v.images.borrow().viewer_cap()) as u64;
    let other = budget.take(cap - budget.used() - 1).expect("the rest of it");
    let before = t.view.read_with(cx, |v, _| v.file_views.pdfs.held(tab));
    key(cx, &t, "+", Modifiers::default());
    later(cx, &t.view, zoom::SETTLE.as_millis() as u64 + 10);
    settle(cx, t.w, 8);
    let want = plan(cx, &t);
    t.view.read_with(cx, |v, _| {
        let p = &v.file_views.pdfs;
        assert_eq!((p.held(tab), p.sent(tab), p.outstanding()), (before.clone(), 0, 0), "refused: it waits, its old rasters drawn");
        assert!(p.waiting());
    });
    let told = Rc::new(Cell::new(0));
    let t2 = told.clone();
    cx.update(|cx| cx.observe(&t.view, move |_, _| t2.set(t2.get() + 1)).detach());
    drop(other);
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
        let (out, held) = t.view.read_with(cx, |v, _| (v.file_views.pdfs.outstanding(), v.file_views.pdfs.held(tab)));
        if out == 0 && held == want {
            break;
        }
        assert!(Instant::now() < until, "never: {out} outstanding, {held:?} held, want {want:?}");
    }
    assert!(told.get() > 0, "drawn again by the budget's wake");
}

/// A raster kept as it lands draws the window again by the window's own
/// wake (its listener's notify), with no input and no frame of the test's:
/// after a step in by its key, the rasters' last landing is seen by a
/// notify, all of them held, none still landing.
#[gpui_kit::test]
fn a_landing_draws_the_window_again_by_its_own_wake(cx: &mut TestAppContext) {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::pdf_view::Ask;
    let t = pdf_tab(cx, "fake:pages_3", 1200.);
    let tab = t.tab;
    let held = |cx: &mut TestAppContext| t.view.read_with(cx, |v, _| v.file_views.pdfs.held(tab));
    let before = held(cx);
    // What each notify saw: its rasters held, and those still landing.
    type Seen = Rc<RefCell<Vec<(Vec<Ask>, usize)>>>;
    let seen: Seen = Rc::default();
    let s = seen.clone();
    cx.update(|cx| {
        cx.observe(&t.view, move |v, cx| {
            let p = &v.read(cx).file_views.pdfs;
            s.borrow_mut().push((p.held(tab), p.landing(tab)));
        })
        .detach();
    });
    let ks = Keystroke { modifiers: Modifiers::default(), key: "+".into(), key_char: Some("+".into()) };
    cx.update_window(t.w, |_, window, cx| window.dispatch_keystroke(ks, cx)).expect("the window");
    // Its rasters asked for once its zoom settles (R228-03): the window's
    // own timer.
    later(cx, &t.view, zoom::SETTLE.as_millis() as u64 + 10);
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let (out, landing, now) = t.view.read_with(cx, |v, _| {
            let p = &v.file_views.pdfs;
            (p.outstanding(), p.landing(tab), p.held(tab))
        });
        if out == 0 && landing == 0 && !now.is_empty() && now.iter().all(|a| !before.contains(a)) {
            break;
        }
        assert!(Instant::now() < until, "never landed: {out} outstanding, {landing} landing, {now:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    let last = held(cx);
    assert!(
        seen.borrow().iter().any(|(h, n)| *h == last && *n == 0),
        "its last landing drew nothing: no notify saw {last:?} (saw {:?})",
        seen.borrow()
    );
}

/// Presses `sel`'s element (its middle), as the pointer does.
fn press(cx: &mut TestAppContext, t: &Tab, sel: String) {
    let at = bounds(cx, t.w, sel.clone()).unwrap_or_else(|| panic!("{sel}: not drawn")).center();
    press_at(cx, t, at, 1);
}

/// P3b-1c-3: a PDF whose Open failed is its info card, its line saying
/// why, with Retry; pressed, it's asked again (the helper's second Open
/// answers) and its pages are drawn.
#[gpui_kit::test]
fn a_failed_pdf_is_its_card_with_retry_and_retry_opens_it(cx: &mut TestAppContext) {
    let t = pdf_opened(cx, "fake:invalid_once", 1200.);
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its Open failed", |cx| view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).is_some()));
    assert!(bounds(cx, t.w, "doc-card".into()).is_some(), "its card");
    let why = card_words(&Card::Failed(PdfError::Doc(Code::Invalid))).0;
    assert_eq!(why, "This PDF couldn't be opened: it isn't a PDF the viewer can read");
    assert!(bounds(cx, t.w, "pdf-retry 0".into()).is_some(), "with Retry");
    assert!(bounds(cx, t.w, "pdf-tab".into()).is_none());
    press(cx, &t, "pdf-retry 0".into());
    landed(cx, &t);
    assert!(bounds(cx, t.w, "pdf-tab".into()).is_some(), "its pages");
    assert!(bounds(cx, t.w, "pdf-raster 0".into()).is_some());
}

/// P3b-1c-3: a password-protected PDF's card has no Retry: none can
/// change it (no password entry in P3).
#[gpui_kit::test]
fn a_password_protected_pdfs_card_has_no_retry(cx: &mut TestAppContext) {
    let t = pdf_opened(cx, "fake:password", 1200.);
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its Open refused", |cx| view.read_with(cx, |v, _| v.file_views.pdfs.doc(tab).is_some()));
    assert_eq!(view.read_with(cx, |v, _| v.file_views.pdfs.card(tab)), Some(Card::Failed(PdfError::Doc(Code::Password))));
    assert!(bounds(cx, t.w, "doc-card".into()).is_some());
    assert!(bounds(cx, t.w, "pdf-retry 0".into()).is_none(), "no Retry");
}

/// P3b-1c-3: a page whose render failed says so on its blank page, with
/// Retry; pressed, it's asked again and drawn.
#[gpui_kit::test]
fn a_broken_page_says_so_with_retry_and_retry_renders_it(cx: &mut TestAppContext) {
    let t = pdf_opened(cx, "fake:render_fails_once", 1200.);
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its page broken", |cx| view.read_with(cx, |v, _| v.file_views.pdfs.broke(tab, 0).is_some()));
    assert!(bounds(cx, t.w, format!("pdf-broken 0 {PAGE_FAILED}")).is_some(), "it says so");
    assert!(bounds(cx, t.w, "pdf-raster 0".into()).is_none());
    press(cx, &t, "pdf-retry 1".into());
    landed(cx, &t);
    assert!(bounds(cx, t.w, "pdf-raster 0".into()).is_some(), "rendered");
    assert!(bounds(cx, t.w, "pdf-retry 1".into()).is_none());
}

/// P3b-1c-3, R230-02 (§4.4): its document's own notes are a banner each
/// under its caption, its viewport under them. A page's are one line at
/// its foot as drawn (where the viewport cuts it, if it does): its
/// raster's own, with the document's fonts', never in the caption.
#[gpui_kit::test]
fn a_pdfs_own_notes_are_under_its_caption_and_a_pages_at_its_foot(cx: &mut TestAppContext) {
    use crate::pdf_proto::P_CJK_JAPAN1;
    use crate::pdf_test_roles::NOTES_DOC;
    let t = pdf_tab(cx, "fake:notes", 1200.);
    // Its frame's rasters held: their flags are its pages' notes.
    holds_its_plan(cx, &t);
    let words = note_words(NOTES_DOC, 0);
    assert_eq!(words.len(), 1);
    let note = bounds(cx, t.w, format!("pdf-note 0 {}", words[0])).expect("its document's note");
    let caption = bounds(cx, t.w, "file-caption".into()).expect("its caption");
    assert_eq!(note.top(), caption.bottom(), "under its caption");
    let (pl, b) = (place(cx, &t), port(cx, &t));
    assert_eq!(b.top(), note.bottom(), "its viewport under it: no page's note there");
    assert_eq!(pl.port, (f32::from(b.size.width), f32::from(b.size.height)), "its viewport's size");
    let (view, tab) = (t.view.clone(), t.tab);
    let mut drawn = Vec::new();
    for i in 0..3usize {
        let Some(page) = bounds(cx, t.w, format!("pdf-raster {i}")) else { continue };
        let flags = view.read_with(cx, |v, _| v.file_views.pdfs.page_notes(tab, i));
        assert_ne!(flags & P_CJK_JAPAN1, 0, "page {i}: the document's font");
        let line = page_line(flags).expect("a line");
        let at = bounds(cx, t.w, format!("pdf-page-note {i} {line}")).unwrap_or_else(|| panic!("page {i}'s line: not drawn"));
        assert!(at_foot(at, page, b), "page {i}: at its foot as drawn ({at:?}, {page:?}, {b:?})");
        drawn.push(i);
    }
    assert_eq!(drawn.first(), Some(&0), "its first page drawn");
    assert_eq!(page_line(P_CJK_JAPAN1), Some(note_words(0, P_CJK_JAPAN1)[0].to_string()), "page 0's: its font alone");
}

/// Whether `at` is on `page`'s part in viewport `port`, at its foot: its
/// bottom the page's, or the viewport's where it cuts the page; its sides
/// within the page's and the viewport's.
fn at_foot(at: Bounds<Pixels>, page: Bounds<Pixels>, port: Bounds<Pixels>) -> bool {
    let f = |p: Pixels| f32::from(p);
    let foot = f(page.bottom()).min(f(port.bottom()));
    let (left, right) = (f(page.left()).max(f(port.left())), f(page.right()).min(f(port.right())));
    (f(at.bottom()) - foot).abs() < 1. && f(at.top()) >= f(page.top()) - 1. && f(at.left()) >= left - 1. && f(at.right()) <= right + 1.
}

/// Tab `t` zoomed by `k` about its viewport's middle, at once (no settle:
/// its next frame asks for its rasters).
fn zoom_by(cx: &mut TestAppContext, t: &Tab, k: f32) {
    t.view.update(cx, |v, cx| {
        let pl = v.file_views.pdfs.place_mut(t.tab).expect("its place");
        pl.spot = pl.column.scaled(pl.port, pl.spot, k, (pl.port.0 / 2., pl.port.1 / 2.));
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, t.w, 8);
}

/// Until page 0 of tab `t` is broken so.
fn broken(cx: &mut TestAppContext, t: &Tab, b: Broke) {
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its page broken", |cx| view.read_with(cx, |v, _| v.file_views.pdfs.broke(tab, 0) == Some(b)));
    settle(cx, t.w, 8);
}

/// Tab `t`'s rasters held.
fn held(cx: &mut TestAppContext, t: &Tab) -> Vec<pdf_view::Ask> {
    t.view.read_with(cx, |v, _| v.file_views.pdfs.held(t.tab))
}

/// Whether all of `r` is within `o`.
fn within(r: Bounds<Pixels>, o: Bounds<Pixels>) -> bool {
    let f = |p: Pixels| f32::from(p);
    f(r.left()) >= f(o.left()) - 0.5
        && f(r.right()) <= f(o.right()) + 0.5
        && f(r.top()) >= f(o.top()) - 0.5
        && f(r.bottom()) <= f(o.bottom()) + 0.5
}

/// R230-01: page 0, with the raster it had kept and drawn, says its
/// replacement failed so (`words`) at the foot of its part in view, with
/// Retry: all of it on the page and in view, pressable where it is.
fn says_so_over_its_raster(cx: &mut TestAppContext, t: &Tab, words: &str) {
    let page = bounds(cx, t.w, "pdf-raster 0".into()).expect("the raster it had, drawn");
    let foot = bounds(cx, t.w, format!("pdf-broken 0 {words}")).expect("it says so");
    let b = port(cx, t);
    assert!(at_foot(foot, page, b), "at its foot as drawn ({foot:?}, {page:?}, {b:?})");
    let retry = bounds(cx, t.w, "pdf-retry 1".into()).expect("with Retry");
    assert!(within(retry, foot) && within(retry, page) && within(retry, b), "all of its Retry on it, in view ({retry:?}, {foot:?}, {b:?})");
}

/// Page 0 of tab `t` zoomed in past both its sides: neither is in view.
fn past_its_sides(cx: &mut TestAppContext, t: &Tab) {
    let (page, b) = (bounds(cx, t.w, "pdf-raster 0".into()).expect("its raster"), port(cx, t));
    assert!(page.left() < b.left() && page.right() > b.right(), "past its sides ({page:?}, {b:?})");
}

/// R230-01: a page whose replacement failed keeps the raster it had and
/// says so at its foot, with Retry; pressed, its replacement is asked
/// again and drawn.
#[gpui_kit::test]
fn a_failed_replacement_keeps_its_raster_and_says_so_with_retry(cx: &mut TestAppContext) {
    let mark = Mark::new("ui-fail");
    let t = pdf_tab(cx, mark.role("marked_fail"), 1200.);
    let had = held(cx, &t);
    assert_eq!(had.len(), 1);
    mark.set();
    zoom_by(cx, &t, 0.5);
    broken(cx, &t, Broke::Failed);
    assert_eq!(held(cx, &t), had, "the raster it had, kept");
    says_so_over_its_raster(cx, &t, PAGE_FAILED);
    mark.clear();
    press(cx, &t, "pdf-retry 1".into());
    holds_its_plan(cx, &t);
    assert_ne!(held(cx, &t), had, "its replacement");
    assert!(bounds(cx, t.w, format!("pdf-broken 0 {PAGE_FAILED}")).is_none());
    assert!(bounds(cx, t.w, "pdf-retry 1".into()).is_none());
    assert!(bounds(cx, t.w, "pdf-raster 0".into()).is_some());
}

/// Page `i` of tab `t` as its frame draws it now (window px), drawn or not.
fn page_at(cx: &mut TestAppContext, t: &Tab, i: usize) -> Bounds<Pixels> {
    let (pl, b) = (place(cx, t), port(cx, t));
    let f = pl.column.frame(pl.port, pl.spot);
    let (l, top, w, h) = pl.column.page(i);
    let ((x, y), (x2, y2)) = (f.port((l, top)), f.port((l + w, top + h)));
    Bounds::from_corners(point(b.origin.x + px(x), b.origin.y + px(y)), point(b.origin.x + px(x2), b.origin.y + px(y2)))
}

/// Tab `t` panned so that only the top `shown` logical px of its page `i`
/// are in view, at the viewport's bottom: its centre is below it.
fn top_of_page_in_view(cx: &mut TestAppContext, t: &Tab, i: usize, shown: f32) {
    let (page, b) = (page_at(cx, t, i), port(cx, t));
    let d = f32::from(b.bottom()) - shown - f32::from(page.top());
    t.view.update(cx, |v, cx| {
        let pl = v.file_views.pdfs.place_mut(t.tab).expect("its place");
        pl.spot = pl.column.pan(pl.port, pl.spot, (0., d));
        cx.notify();
    });
    cx.run_until_parked();
    settle(cx, t.w, 8);
    let (page, b) = (page_at(cx, t, i), port(cx, t));
    assert!((f32::from(b.bottom() - page.top()) - shown).abs() < 1., "its top {shown} px in view ({page:?}, {b:?})");
    assert!(!b.contains(&page.center()), "its centre out of view ({page:?}, {b:?})");
}

/// Until page `i` of tab `t` is broken so, and nothing is outstanding.
fn broken_now(cx: &mut TestAppContext, t: &Tab, i: usize, b: Broke) {
    let (view, tab) = (t.view.clone(), t.tab);
    until(cx, t.w, "its page broken", |cx| {
        view.read_with(cx, |v, _| {
            let p = &v.file_views.pdfs;
            p.broke(tab, i) == Some(b) && p.outstanding() == 0 && p.landing(tab) == 0
        })
    });
    settle(cx, t.w, 8);
}

/// R230-04: blank page `i`, holding no raster, says it's broken so
/// (`words`) in its part in view, with Retry: all of it on the page and in
/// view, pressable where it is.
fn says_so_on_its_blank_page(cx: &mut TestAppContext, t: &Tab, i: usize, words: &str) {
    assert!(bounds(cx, t.w, format!("pdf-raster {i}")).is_none(), "no raster");
    let (page, b) = (page_at(cx, t, i), port(cx, t));
    let said = bounds(cx, t.w, format!("pdf-broken {i} {words}")).expect("it says so");
    assert!(within(said, page) && within(said, b), "in its part in view ({said:?}, {page:?}, {b:?})");
    let retry = bounds(cx, t.w, format!("pdf-retry {}", i + 1)).expect("with Retry");
    assert!(within(retry, said) && within(retry, b), "all of its Retry in view ({retry:?}, {b:?})");
}

/// R230-04 (Shady round 3): a page whose render failed, holding no
/// raster, panned so its centre is out of view (its top in view), says so
/// with Retry in its part in view, all of Retry in view; pressed where it
/// is, it's asked again and drawn.
#[gpui_kit::test]
fn a_failed_page_without_a_raster_panned_off_its_centre_has_all_its_retry_in_view(cx: &mut TestAppContext) {
    let mark = Mark::new("ui-blank-fail");
    mark.set();
    let t = pdf_opened(cx, mark.role("marked_tall_fail"), 1200.);
    broken_now(cx, &t, 0, Broke::Failed);
    top_of_page_in_view(cx, &t, 1, 300.);
    broken_now(cx, &t, 1, Broke::Failed);
    says_so_on_its_blank_page(cx, &t, 1, PAGE_FAILED);
    mark.clear();
    press(cx, &t, "pdf-retry 2".into());
    holds_its_plan(cx, &t);
    assert!(bounds(cx, t.w, "pdf-raster 1".into()).is_some(), "drawn");
    assert!(bounds(cx, t.w, format!("pdf-broken 1 {PAGE_FAILED}")).is_none());
    assert!(bounds(cx, t.w, "pdf-retry 2".into()).is_none());
}

/// R230-04 (Shady round 3): past the window's respawns, a page holding no
/// raster, panned so its centre is out of view, says rendering is paused
/// in its part in view, all of Retry in view; pressed where it is, it's
/// asked again and drawn. (Its first page's render, at Fit, is the
/// failure that pauses it.)
#[gpui_kit::test]
fn a_paused_page_without_a_raster_panned_off_its_centre_has_all_its_retry_in_view(cx: &mut TestAppContext) {
    let mark = Mark::new("ui-blank-pause");
    mark.set();
    let mut cfg = crate::pdf_test_roles::config(mark.role("marked_tall_abort"));
    cfg.respawns = 1;
    let t = pdf_opened_cfg(cx, cfg, 1200.);
    broken_now(cx, &t, 0, Broke::Failed);
    top_of_page_in_view(cx, &t, 1, 300.);
    broken_now(cx, &t, 1, Broke::Paused);
    says_so_on_its_blank_page(cx, &t, 1, PAUSED);
    mark.clear();
    press(cx, &t, "pdf-retry 2".into());
    holds_its_plan(cx, &t);
    assert!(bounds(cx, t.w, "pdf-raster 1".into()).is_some(), "drawn");
    assert!(bounds(cx, t.w, format!("pdf-broken 1 {PAUSED}")).is_none());
    assert!(bounds(cx, t.w, "pdf-retry 2".into()).is_none());
}

/// R230-01 (Shady round 2): zoomed in past its page's sides, no pan, a
/// page whose replacement failed keeps the raster it had and says so at
/// the foot of its part in view, all of its Retry in view; pressed where
/// it is, its replacement is asked again and drawn.
#[gpui_kit::test]
fn a_failed_replacement_zoomed_past_its_sides_has_all_its_retry_in_view(cx: &mut TestAppContext) {
    let mark = Mark::new("ui-fail-in");
    let t = pdf_tab(cx, mark.role("marked_fail"), 1200.);
    let had = held(cx, &t);
    assert_eq!(had.len(), 1);
    mark.set();
    zoom_by(cx, &t, 3.);
    broken(cx, &t, Broke::Failed);
    assert_eq!(held(cx, &t), had, "the raster it had, kept");
    past_its_sides(cx, &t);
    says_so_over_its_raster(cx, &t, PAGE_FAILED);
    mark.clear();
    press(cx, &t, "pdf-retry 1".into());
    holds_its_plan(cx, &t);
    assert_ne!(held(cx, &t), had, "its replacement");
    past_its_sides(cx, &t);
    assert!(bounds(cx, t.w, format!("pdf-broken 0 {PAGE_FAILED}")).is_none());
    assert!(bounds(cx, t.w, "pdf-retry 1".into()).is_none());
}

/// R230-01 (Shady round 2): past the window's respawns, zoomed in past its
/// page's sides, no pan: rendering paused, said at the foot of its part in
/// view over the raster it had, all of its Retry in view; pressed where it
/// is, its replacement is asked again and drawn. (Its first failure is
/// zoomed out: a box of another size than the paused one's, which the
/// service would answer from that failure's record.)
#[gpui_kit::test]
fn a_paused_replacement_zoomed_past_its_sides_has_all_its_retry_in_view(cx: &mut TestAppContext) {
    let mark = Mark::new("ui-pause-in");
    let mut cfg = crate::pdf_test_roles::config(mark.role("marked_abort"));
    cfg.respawns = 1;
    let t = pdf_tab_cfg(cx, cfg, 1200.);
    let had = held(cx, &t);
    assert_eq!(had.len(), 1);
    mark.set();
    zoom_by(cx, &t, 0.5);
    broken(cx, &t, Broke::Failed);
    zoom_by(cx, &t, 6.);
    broken(cx, &t, Broke::Paused);
    assert_eq!(held(cx, &t), had, "the raster it had, kept");
    past_its_sides(cx, &t);
    says_so_over_its_raster(cx, &t, PAUSED);
    mark.clear();
    press(cx, &t, "pdf-retry 1".into());
    holds_its_plan(cx, &t);
    assert_ne!(held(cx, &t), had, "its replacement");
    past_its_sides(cx, &t);
    assert!(bounds(cx, t.w, format!("pdf-broken 0 {PAUSED}")).is_none());
    assert!(bounds(cx, t.w, "pdf-retry 1".into()).is_none());
}

/// R230-01: past the window's respawns, a page whose replacement failed
/// says rendering is paused at its foot, over the raster it had, with
/// Retry; pressed, its replacement is asked again and drawn.
#[gpui_kit::test]
fn a_paused_replacement_keeps_its_raster_and_says_so_with_retry(cx: &mut TestAppContext) {
    let mark = Mark::new("ui-pause");
    let mut cfg = crate::pdf_test_roles::config(mark.role("marked_abort"));
    cfg.respawns = 1;
    let t = pdf_tab_cfg(cx, cfg, 1200.);
    let had = held(cx, &t);
    assert_eq!(had.len(), 1);
    mark.set();
    zoom_by(cx, &t, 0.5);
    broken(cx, &t, Broke::Failed);
    says_so_over_its_raster(cx, &t, PAGE_FAILED);
    zoom_by(cx, &t, 0.5);
    broken(cx, &t, Broke::Paused);
    assert_eq!(held(cx, &t), had, "the raster it had, kept");
    says_so_over_its_raster(cx, &t, PAUSED);
    mark.clear();
    press(cx, &t, "pdf-retry 1".into());
    holds_its_plan(cx, &t);
    assert_ne!(held(cx, &t), had, "its replacement");
    assert!(bounds(cx, t.w, format!("pdf-broken 0 {PAUSED}")).is_none());
    assert!(bounds(cx, t.w, "pdf-retry 1".into()).is_none());
}

/// P3b-1c-3: each state's words, and whether a Retry can change it; the
/// notes' lines, the document's first, in their bits' order.
#[test]
fn a_pdfs_states_words() {
    use crate::pdf_host::Failure;
    use crate::pdf_host::Phase;
    let w = |c: Card| card_words(&c);
    let failed = |e: PdfError| card_words(&Card::Failed(e));
    let open = |why: &str| (format!("This PDF couldn't be opened: {why}"), true);
    assert_eq!(w(Card::Opening), ("opening".into(), false));
    assert_eq!(w(Card::NoStart), ("The PDF renderer couldn't start".into(), true));
    assert_eq!(w(Card::Refused), ("This PDF couldn't be shown: its page sizes aren't ones the viewer takes".into(), false));
    assert_eq!(failed(PdfError::Doc(Code::Password)), ("This PDF is password-protected".into(), false));
    assert_eq!(failed(PdfError::Paused), (PAUSED.into(), true));
    let cases = [
        (PdfError::Doc(Code::Invalid), "it isn't a PDF the viewer can read"),
        (PdfError::Doc(Code::Encryption), "its encryption couldn't be read"),
        (PdfError::Doc(Code::EncryptionUnsupported), "its encryption isn't supported"),
        (PdfError::Doc(Code::NoPages), "it has no pages"),
        (PdfError::Doc(Code::TooManyPages), "it has more pages than the viewer opens"),
        (PdfError::Doc(Code::NotOpen), "the renderer refused it"),
        (PdfError::PageSize(3), "a page's size isn't one the viewer takes"),
        (PdfError::TooLarge, "it's larger than the viewer opens"),
        (PdfError::Helper { failure: Failure::Gone(Phase::Read), allocator: true }, "the renderer ran out of memory"),
        (PdfError::Helper { failure: Failure::Deadline(Phase::Read), allocator: false }, "the renderer took too long"),
        (PdfError::Helper { failure: Failure::Gone(Phase::Read), allocator: false }, "the renderer failed"),
        (PdfError::Disabled("x".into()), "the renderer couldn't be started safely"),
        (PdfError::Stranded, "the last renderer hasn't stopped yet"),
        (PdfError::NoBudget, "the renderers have no memory left for it now"),
        (PdfError::NoWork, "too many documents are being read at once"),
        (PdfError::Closed, "it was closed"),
    ];
    for (e, why) in cases {
        assert_eq!(failed(e.clone()), open(why), "{e:?}");
    }
    use crate::pdf_proto as proto;
    assert_eq!(note_words(0, 0), Vec::<&str>::new());
    let all = note_words(proto::D_KNOWN, proto::P_KNOWN);
    assert_eq!(all.len(), 12, "the XFA line once (dynamic or not), then each page bit");
    assert_eq!(note_words(proto::D_XFA_DYNAMIC, 0), Vec::<&str>::new(), "dynamic XFA is XFA's bit too");
    assert_eq!(note_words(proto::D_XFA, 0), [all[0]]);
    assert_eq!(note_words(proto::D_NEED_APPEARANCES, 0), [all[1]]);
    assert_eq!(all[2], "Some Japanese text can't be shown: no Japanese font found");
    assert_eq!(all[11], "Some text uses a substitute font: characters may be missing or look different");
    for (k, bit) in (0..10).map(|b| 1u32 << b).enumerate() {
        assert_eq!(note_words(0, bit), [all[k + 2]], "page bit {bit:#x}");
    }
    assert_eq!(note_words(proto::D_XFA, proto::P_CJK_KOREA1), [all[0], all[5]], "its document's first");
}
