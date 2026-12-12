//! The image viewer's zoom, in the window ([`crate::zoom`], the viewer in
//! [`crate::images`]): it opens at Fit with its readout, which flips Fit ↔
//! 100%; Ctrl/Cmd+wheel and a pinch zoom about the pointer; a plain wheel,
//! Shift+wheel and a left drag pan an image bigger than its pane (nothing
//! at Fit); a double-click flips Fit ↔ 100% about itself; bare keys zoom
//! and pan, and leave Ctrl/Cmd's text size and tab keys theirs. Each image
//! tab keeps its own zoom across tab switches and pane moves; a step eases
//! at Full and jumps at Reduced; a new scale is decoded once it settles,
//! never past the image's own size, [`images::FULL_EDGE`] or its share of
//! the viewers' bytes; and at rest nothing runs.
//!
//! The demo's [`IMAGES`] session: its read's image (`toolu_i1#0`, 1280×720)
//! opened in the image tab. Most run at Motion Off (a step lands at once);
//! the motion tests pin the clock. Shady's #174 review: a pinch goes by its
//! gesture however its events come, a step while one eases keeps the point
//! under the pointer (an ease from Fit, the point drawn over its margin
//! too), a thin image's Fit is its true scale, a viewer coming on screen
//! takes its share from a held box, and an arrow where the image fits keeps
//! its pan.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PinchEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext, point,
    px, size,
};
use serde_json::json;

use super::answer_tests::land;
use super::images_ui_tests::{bounds, decoded, later, open, slot_of, split};
use super::settings_continuity_tests::input;
use super::{motion_level, settle};
use crate::app::AppView;
use crate::demo::{IMAGES, picture, read_image};
use crate::images;
use crate::motion::Level;
use crate::tabs::Kind;
use crate::zoom::{self, View};

const KEY: &str = "toolu_i1#0";
const NATIVE: (f32, f32) = (1280., 720.);

type Window = (AnyWindowHandle, Entity<AppView>);

/// The demo, its read's image open in the image tab (a left click's), at
/// motion `level`, decoded and settled; the keys on the window's surface
/// (the composer gone with its tab: [`AppView::viewer_key`]).
fn viewer(cx: &mut TestAppContext, level: Level) -> Window {
    viewer_at(cx, level, 1200.)
}

/// [`viewer`], the window `h` tall.
fn viewer_at(cx: &mut TestAppContext, level: Level, h: f32) -> Window {
    let (w, view, _e) = open(cx, IMAGES, h);
    motion_level(cx, &view, level);
    view.update(cx, |v, cx| {
        let s = slot_of(v, KEY);
        v.open_image(&s, false, cx);
    });
    cx.run_until_parked();
    settle(cx, w, 8);
    decoded(cx, w, &view);
    surface(cx, (w, view.clone()));
    (w, view)
}

/// The window's surface has the keys (as the focus comes back to it once
/// the composer has left the tree: `on_focus_lost`).
fn surface(cx: &mut TestAppContext, (w, view): Window) {
    cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    cx.run_until_parked();
}

/// The visible image tab's zoom.
fn zoom_of(cx: &mut TestAppContext, view: &Entity<AppView>) -> View {
    view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.image.as_ref()).expect("an image tab on screen").view)
}

/// The image as drawn (window px).
fn drawn(cx: &mut TestAppContext, w: AnyWindowHandle) -> Bounds<Pixels> {
    drawn_of(cx, w, KEY)
}

/// Image `key` as its viewer draws it.
fn drawn_of(cx: &mut TestAppContext, w: AnyWindowHandle, key: &str) -> Bounds<Pixels> {
    bounds(cx, w, format!("viewer {key}")).unwrap_or_else(|| panic!("the viewer draws {key}"))
}

fn port(cx: &mut TestAppContext, w: AnyWindowHandle) -> Bounds<Pixels> {
    bounds(cx, w, "viewer-port".into()).expect("its viewport")
}

/// The image's pixel under window point `q`, as `b` draws it.
fn under(b: Bounds<Pixels>, q: Point<Pixels>) -> (f32, f32) {
    let (x, y, bw, bh) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
    ((f32::from(q.x) - x) * NATIVE.0 / bw, (f32::from(q.y) - y) * NATIVE.1 / bh)
}

fn close(a: (f32, f32), b: (f32, f32), by: f32) -> bool {
    (a.0 - b.0).abs() <= by && (a.1 - b.1).abs() <= by
}

fn scale_of(b: Bounds<Pixels>) -> f32 {
    f32::from(b.size.width) / NATIVE.0
}

/// A frame (or eight) drawn.
fn frames(cx: &mut TestAppContext, w: AnyWindowHandle) {
    settle(cx, w, 8);
}

/// The next frame, drawn.
fn next_frame(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// The window made `ww` × `wh`, drawn.
fn resize(cx: &mut TestAppContext, w: AnyWindowHandle, (ww, wh): (f32, f32)) {
    VisualTestContext::from_window(w, cx).simulate_resize(size(px(ww), px(wh)));
    cx.run_until_parked();
    frames(cx, w);
}

fn wheel(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>, delta: ScrollDelta, modifiers: Modifiers) {
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }));
    let ev = ScrollEvent { position: at, delta, modifiers, touch_phase: TouchPhase::Moved, source: ScrollSource::Pointer };
    input(cx, w, PlatformInput::Scroll(ev));
}

fn lines(x: f32, y: f32) -> ScrollDelta {
    ScrollDelta::Lines(point(x, y))
}

fn pixels(x: f32, y: f32) -> ScrollDelta {
    ScrollDelta::Pixels(point(px(x), px(y)))
}

fn ctrl() -> Modifiers {
    Modifiers::control()
}

/// A bare key (or with `modifiers`), as the platform sends it.
fn key(cx: &mut TestAppContext, w: AnyWindowHandle, k: &str, modifiers: Modifiers) {
    let typed = !(modifiers.control || modifiers.platform || modifiers.alt);
    let ks = Keystroke { modifiers, key: k.into(), key_char: typed.then(|| k.to_string()) };
    cx.update_window(w, |_, window, cx| {
        window.dispatch_keystroke(ks, cx);
    })
    .expect("the window");
    cx.run_until_parked();
    frames(cx, w);
}

fn press_at(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>, clicks: usize) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }));
    input(cx, w, PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers, click_count: clicks, first_mouse: false }));
    input(cx, w, PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers, click_count: clicks }));
    frames(cx, w);
}

fn click(cx: &mut TestAppContext, w: AnyWindowHandle, sel: String) {
    let at = bounds(cx, w, sel.clone()).unwrap_or_else(|| panic!("{sel} drawn")).center();
    press_at(cx, w, at, 1);
}

/// A point of the image at Fit right of its middle, on its middle line
/// (the demo's pane is taller than the image up to about 1.3×: centred
/// down there, it keeps the line; zooms about it need no clamping across
/// up to 100%).
fn off_middle(b: Bounds<Pixels>) -> Point<Pixels> {
    let c = b.center();
    point(c.x + b.size.width * 0.15, c.y)
}

/// The scale the readout says, and its words.
fn readout(cx: &mut TestAppContext, view: &Entity<AppView>) -> (f32, String) {
    let v = zoom_of(cx, view);
    let r = v.room.expect("its size known");
    (r.scale(v.zoom), r.words(v.zoom))
}

#[gpui_kit::test]
fn it_opens_at_fit_and_its_readout_flips_fit_and_100(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    let v = zoom_of(cx, &view);
    assert!(v.zoom.is_fit(), "it opens at Fit");
    let b = drawn(cx, w);
    let pane = port(cx, w);
    assert_eq!(
        (f32::from(b.size.width), f32::from(b.size.height)),
        images::fit((1280, 720), f32::from(pane.size.width) - 32., f32::from(pane.size.height) - 32.),
        "a pixel a pixel, scaled down to fit"
    );
    let (fit, words) = readout(cx, &view);
    assert_eq!(words, format!("Fit · {}%", (fit * 100.).round()));
    assert!(fit < 1., "the demo's pane is narrower than the image: {fit}");
    // The readout: at the caption's right end, on its line.
    let (r, cap) = (bounds(cx, w, format!("viewer-zoom {KEY}")).expect("the readout"), bounds(cx, w, "viewer-caption".into()).unwrap());
    assert!(r.right() <= cap.right() && cap.right() - r.right() <= px(17.), "at the right end: {r:?} in {cap:?}");
    assert!(r.top() >= cap.top() && r.bottom() <= cap.bottom() + px(1.));
    // A click: 100%, about the middle.
    let mid = under(b, pane.center());
    click(cx, w, format!("viewer-zoom {KEY}"));
    let b = drawn(cx, w);
    assert_eq!((f32::from(b.size.width), f32::from(b.size.height)), NATIVE, "100%: a pixel a pixel");
    assert!(close(under(b, pane.center()), mid, 1.), "about the middle: {:?} for {mid:?}", under(b, pane.center()));
    assert_eq!(readout(cx, &view).1, "100%");
    assert!(b.left() < pane.left() && b.right() > pane.right(), "wider than its pane: clipped to it");
    // Again: Fit.
    click(cx, w, format!("viewer-zoom {KEY}"));
    assert!(zoom_of(cx, &view).zoom.is_fit());
    assert_eq!(scale_of(drawn(cx, w)), fit);
}

#[gpui_kit::test]
fn ctrl_wheel_zooms_about_the_pointer(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    let (fit, _) = readout(cx, &view);
    let b = drawn(cx, w);
    assert!(fit * zoom::STEP > 1., "a step from Fit passes 100%: {fit}");
    let q = off_middle(b);
    let p = under(b, q);
    let notch = |cx: &mut TestAppContext, q, n: f32| {
        wheel(cx, w, q, lines(0., n * zoom::NOTCH_LINES), ctrl());
        frames(cx, w);
    };
    // A wheel's notch up: a step in, stopping at 100% on the way; the
    // pixel under the pointer stays.
    notch(cx, q, 1.);
    let b = drawn(cx, w);
    assert_eq!(readout(cx, &view).0, 1., "100% on the way: from {fit}");
    assert!(close(under(b, q), p, 1.), "the pixel under the pointer: {:?} for {p:?}", under(b, q));
    notch(cx, q, 1.);
    assert!((readout(cx, &view).0 - zoom::STEP).abs() < 1e-4, "a step: {}", readout(cx, &view).0);
    assert!(close(under(drawn(cx, w), q), p, 1.), "{:?} for {p:?}", under(drawn(cx, w), q));
    // Down: 100%, then Fit (a step from 100% would pass it), about it too.
    notch(cx, q, -1.);
    assert_eq!(readout(cx, &view).0, 1.);
    assert!(close(under(drawn(cx, w), q), p, 1.));
    notch(cx, q, -1.);
    assert!(zoom_of(cx, &view).zoom.is_fit(), "Fit on the way");
    assert!(close(under(drawn(cx, w), q), p, 1.));
    // A pad's Ctrl+scroll (pixels): a notch's worth is a step, at once, no stop.
    wheel(cx, w, q, pixels(0., zoom::NOTCH_PX), ctrl());
    frames(cx, w);
    assert!((readout(cx, &view).0 - fit * zoom::STEP).abs() < 1e-3, "{} from {fit}", readout(cx, &view).0);
    assert!(close(under(drawn(cx, w), q), p, 1.));
    // Deeper, where it pans down too: about a point off the middle line.
    for _ in 0..5 {
        notch(cx, q, 1.);
    }
    assert!(close(under(drawn(cx, w), q), p, 1.));
    let (b, pane) = (drawn(cx, w), port(cx, w));
    assert!(b.size.height > pane.size.height * 2., "it pans down: {b:?} in {pane:?}");
    let q2 = point(q.x, pane.center().y + pane.size.height * 0.2);
    let p2 = under(b, q2);
    notch(cx, q2, 1.);
    assert!(close(under(drawn(cx, w), q2), p2, 1.), "both ways: {:?} for {p2:?}", under(drawn(cx, w), q2));
    notch(cx, q2, -2.);
    assert!(close(under(drawn(cx, w), q2), p2, 1.), "out, both ways: {:?} for {p2:?}", under(drawn(cx, w), q2));
    // Cmd (the platform key) zooms too.
    let s = readout(cx, &view).0;
    wheel(cx, w, q, lines(0., zoom::NOTCH_LINES), Modifiers { platform: true, ..Default::default() });
    frames(cx, w);
    assert!(readout(cx, &view).0 > s);
}

#[gpui_kit::test]
fn a_pinch_zooms_about_its_centre_with_the_hand(cx: &mut TestAppContext) {
    // At Full: a pinch follows the hand, no ease.
    let (w, view) = viewer(cx, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    let (fit, _) = readout(cx, &view);
    let b = drawn(cx, w);
    let q = off_middle(b);
    let p = under(b, q);
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: q, pressed_button: None, modifiers: Modifiers::default() }));
    let ev = PinchEvent { position: q, delta: 0.5, modifiers: Modifiers::default(), phase: TouchPhase::Moved };
    input(cx, w, PlatformInput::Pinch(ev));
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
    let v = zoom_of(cx, &view);
    assert!(v.from.is_none(), "no ease");
    let b = drawn(cx, w);
    assert!((scale_of(b) - fit * 1.5).abs() < 1e-3, "drawn there in its first frame: {} for {}", scale_of(b), fit * 1.5);
    assert!(close(under(b, q), p, 1.), "about the pinch: {:?} for {p:?}", under(b, q));
}

#[gpui_kit::test]
fn the_wheel_pans_an_image_bigger_than_its_pane_and_nothing_at_fit(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    let at = port(cx, w).center();
    let fit = drawn(cx, w);
    wheel(cx, w, at, pixels(-40., -40.), Modifiers::default());
    wheel(cx, w, at, lines(0., -zoom::NOTCH_LINES), Modifiers::shift());
    frames(cx, w);
    assert_eq!(drawn(cx, w), fit, "at Fit a wheel does nothing");
    assert!(zoom_of(cx, &view).zoom.is_fit());
    // 100%: 1280×720 in a narrower, taller pane: it pans across only,
    // half its overhang each way from the middle.
    key(cx, w, "1", Modifiers::default());
    let b = drawn(cx, w);
    let pane = port(cx, w);
    let half = (f32::from(b.size.width) - f32::from(pane.size.width)) / 2.;
    assert!(half > 60., "room to pan: {half}");
    wheel(cx, w, at, pixels(-30., -40.), Modifiers::default());
    frames(cx, w);
    let c = drawn(cx, w);
    assert_eq!(c.left(), b.left() - px(30.), "a pad's scroll: across, 1:1");
    assert_eq!(c.top(), b.top(), "not down: it fits down, centred");
    // Shift+wheel: across.
    wheel(cx, w, at, pixels(0., -20.), Modifiers::shift());
    frames(cx, w);
    assert_eq!(drawn(cx, w).left(), c.left() - px(20.));
    // A wheel's notch (its lines of 20 px), Shift: across.
    let c = drawn(cx, w);
    wheel(cx, w, at, lines(0., zoom::NOTCH_LINES), Modifiers::shift());
    frames(cx, w);
    assert_eq!(drawn(cx, w).left(), c.left() + px(zoom::NOTCH_LINES * crate::scroll::LINE_PX));
    // As far as it goes: its edge at the pane's, never past.
    for _ in 0..40 {
        wheel(cx, w, at, pixels(400., 0.), Modifiers::default());
    }
    frames(cx, w);
    assert!((drawn(cx, w).left() - pane.left()).abs() <= px(0.5), "its left edge at the pane's");
    for _ in 0..40 {
        wheel(cx, w, at, pixels(-400., 0.), Modifiers::default());
    }
    frames(cx, w);
    assert!((drawn(cx, w).right() - pane.right()).abs() <= px(0.5), "its right edge at the pane's");
}

#[gpui_kit::test]
fn a_left_drag_pans_with_the_hand(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    let pane = port(cx, w);
    // At Fit a drag grabs nothing.
    let at = pane.center();
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }));
    let down =
        MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1, first_mouse: false };
    input(cx, w, PlatformInput::MouseDown(down.clone()));
    assert!(zoom_of(cx, &view).grab.is_none(), "nothing to pan at Fit");
    input(
        cx,
        w,
        PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1 }),
    );
    // 100%, at rest.
    motion_level(cx, &view, Level::Off);
    key(cx, w, "1", Modifiers::default());
    motion_level(cx, &view, Level::Full);
    let b = drawn(cx, w);
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }));
    input(cx, w, PlatformInput::MouseDown(down));
    frames(cx, w);
    assert!(zoom_of(cx, &view).grab.is_some(), "grabbed");
    // The hand moves (each move in its frame, no ease), then past the
    // pane's edge (the viewport holds the pointer): the image's edge stops
    // at the pane's.
    let half = (f32::from(b.size.width) - f32::from(pane.size.width)) / 2.;
    assert!(half > 60., "room to pan: {half}");
    let mv = |cx: &mut TestAppContext, dx: f32| {
        let to = point(at.x + px(dx), at.y + px(20.));
        input(
            cx,
            w,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: to,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }),
        );
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
    };
    for dx in [-20., -40., -60.] {
        mv(cx, dx);
        let c = drawn(cx, w);
        assert_eq!(c.left(), b.left() + px(dx), "with the hand, in its frame: {dx}");
        assert_eq!(c.top(), b.top(), "it fits down: centred");
        assert!(zoom_of(cx, &view).from.is_none(), "no ease");
    }
    // Another button let go mid-drag: the grab holds.
    let up = |cx: &mut TestAppContext, button, position| {
        input(cx, w, PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers: Modifiers::default(), click_count: 1 }));
        frames(cx, w);
    };
    up(cx, MouseButton::Right, point(at.x - px(60.), at.y + px(20.)));
    assert!(zoom_of(cx, &view).grab.is_some(), "a right button's release: still held");
    mv(cx, -(f32::from(pane.size.width) / 2. + 40.));
    assert!((drawn(cx, w).right() - pane.right()).abs() <= px(0.5), "its right edge at the pane's: {:?}", drawn(cx, w));
    let off = point(pane.left() - px(40.), at.y);
    input(
        cx,
        w,
        PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: off, modifiers: Modifiers::default(), click_count: 1 }),
    );
    frames(cx, w);
    assert!(zoom_of(cx, &view).grab.is_none(), "let go outside the pane: the grab ends");
    let c = drawn(cx, w);
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }));
    frames(cx, w);
    assert_eq!(drawn(cx, w), c, "the pointer alone moves nothing");
    // The right and middle buttons grab nothing, and a double-click of
    // theirs flips nothing.
    for button in [MouseButton::Right, MouseButton::Middle] {
        for clicks in [1, 2] {
            let down = MouseDownEvent { button, position: at, modifiers: Modifiers::default(), click_count: clicks, first_mouse: false };
            input(cx, w, PlatformInput::MouseDown(down));
            let to = point(at.x - px(30.), at.y);
            input(
                cx,
                w,
                PlatformInput::MouseMove(MouseMoveEvent { position: to, pressed_button: Some(button), modifiers: Modifiers::default() }),
            );
            frames(cx, w);
            assert!(zoom_of(cx, &view).grab.is_none(), "{button:?} ×{clicks}: no grab");
            up(cx, button, to);
            assert_eq!(drawn(cx, w), c, "{button:?} ×{clicks}: as it was");
        }
    }
}

#[gpui_kit::test]
fn a_double_click_flips_fit_and_100_about_itself(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    let b = drawn(cx, w);
    let q = off_middle(b);
    let p = under(b, q);
    press_at(cx, w, q, 1);
    press_at(cx, w, q, 2);
    let b = drawn(cx, w);
    assert_eq!(scale_of(b), 1., "100%");
    assert!(close(under(b, q), p, 1.), "about the click: {:?} for {p:?}", under(b, q));
    press_at(cx, w, q, 1);
    press_at(cx, w, q, 2);
    assert!(zoom_of(cx, &view).zoom.is_fit(), "Fit again");
}

#[gpui_kit::test]
fn bare_keys_zoom_and_pan_and_ctrl_keys_stay_the_apps(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    let (fit, _) = readout(cx, &view);
    let none = Modifiers::default();
    assert!(fit * zoom::STEP > 1., "a step from Fit passes 100%: {fit}");
    key(cx, w, "+", Modifiers::shift());
    assert_eq!(readout(cx, &view).0, 1., "+: in, to 100% on the way");
    key(cx, w, "=", none);
    assert!((readout(cx, &view).0 - zoom::STEP).abs() < 1e-4, "=: in: {}", readout(cx, &view).0);
    // The arrows pan it (it is wider than its pane by more than a key's
    // step each way): the image goes the other way.
    let (b, pane) = (drawn(cx, w), port(cx, w));
    let step = (f32::from(pane.size.width) * zoom::KEY_PAN).round();
    key(cx, w, "right", none);
    assert!((f32::from(drawn(cx, w).left() - b.left()) + step).abs() <= 1., "right: it moves left by {step}");
    key(cx, w, "left", none);
    assert!((drawn(cx, w).left() - b.left()).abs() <= px(1.), "left: back");
    key(cx, w, "up", none);
    assert_eq!(drawn(cx, w).top(), b.top(), "it fits down: up moves nothing");
    key(cx, w, "-", none);
    assert_eq!(readout(cx, &view).0, 1., "-: out");
    key(cx, w, "=", none);
    key(cx, w, "1", none);
    assert_eq!(readout(cx, &view).0, 1., "1: 100%");
    key(cx, w, "0", none);
    assert!(zoom_of(cx, &view).zoom.is_fit(), "0: Fit");
    // Ctrl/Cmd+= is the app's text size, never the image's.
    let (text, z) = (view.read_with(cx, |v, _| v.panels.text_size), zoom_of(cx, &view).zoom);
    let secondary = cx.update(|cx| Modifiers::secondary_key(cx));
    key(cx, w, "=", secondary);
    assert!(view.read_with(cx, |v, _| v.panels.text_size) > text, "Ctrl+=: the text bigger");
    assert_eq!(zoom_of(cx, &view).zoom, z, "and the image as it was");
    key(cx, w, "-", secondary);
    key(cx, w, "0", secondary);
    assert_eq!(view.read_with(cx, |v, _| v.panels.text_size), crate::theme::DEFAULT_TEXT, "Ctrl+0: the text's own size");
    assert_eq!(zoom_of(cx, &view).zoom, z);
    // Ctrl/Cmd+1 is the first tab.
    key(cx, w, "1", none);
    let z = zoom_of(cx, &view).zoom;
    key(cx, w, "1", secondary);
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), None, "Ctrl+1: the first tab, the session");
    let img = view.read_with(cx, |v, _| v.model.tabs.iter().find_map(|t| t.image.as_ref().map(|i| i.view.zoom)));
    assert_eq!(img, Some(z), "the image tab's zoom as it was");
    // Alt, Super (Cmd on macOS) or Fn with them: not the viewer's either.
    let ix = view.read_with(cx, |v, _| v.model.tabs.iter().position(|t| t.image.is_some()).unwrap());
    view.update(cx, |v, cx| {
        v.focus_tab(ix);
        cx.notify();
    });
    frames(cx, w);
    surface(cx, (w, view.clone()));
    let z = zoom_of(cx, &view).zoom;
    assert_eq!(readout(cx, &view).0, 1.);
    let alt = Modifiers { alt: true, ..Default::default() };
    let sup = Modifiers { platform: true, ..Default::default() };
    let fun = Modifiers { function: true, ..Default::default() };
    for m in [alt, sup, fun] {
        for k in ["=", "-", "0", "right", "left"] {
            key(cx, w, k, m);
            let img = view.read_with(cx, |v, _| v.model.tabs.iter().find_map(|t| t.image.as_ref().map(|i| i.view.zoom)));
            assert_eq!(img, Some(z), "{m:?}+{k}: the image as it was");
        }
    }
    view.update(cx, |v, cx| {
        v.focus_tab(0);
        cx.notify();
    });
    frames(cx, w);
    // Off the image tab, its keys type nothing into its zoom.
    key(cx, w, "+", Modifiers::shift());
    let img = view.read_with(cx, |v, _| v.model.tabs.iter().find_map(|t| t.image.as_ref().map(|i| i.view.zoom)));
    assert_eq!(img, Some(z));
}

#[gpui_kit::test]
fn each_image_tab_keeps_its_zoom_and_each_pane_its_own(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    key(cx, w, "1", Modifiers::default());
    key(cx, w, "right", Modifiers::default());
    let z = zoom_of(cx, &view).zoom;
    assert_eq!(z.scale, Some(1.));
    // Away and back: as it was.
    view.update(cx, |v, cx| {
        v.focus_tab(0);
        cx.notify();
    });
    frames(cx, w);
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.kind == Kind::Image).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    frames(cx, w);
    assert_eq!(zoom_of(cx, &view).zoom, z, "kept across a tab switch");
    let (b, b_port) = (drawn(cx, w), port(cx, w));
    // Split: the new pane shows the session; the user's screenshot in its own image tab there.
    view.update(cx, |v, cx| {
        v.focus_tab(0);
        cx.notify();
    });
    split(cx, w, &view, 0.5);
    view.update(cx, |v, cx| {
        let s = slot_of(v, &super::images_ui_tests::user_key());
        v.open_image(&s, true, cx);
    });
    frames(cx, w);
    decoded(cx, w, &view);
    surface(cx, (w, view.clone()));
    assert!(zoom_of(cx, &view).zoom.is_fit(), "its own, at Fit");
    key(cx, w, "+", Modifiers::shift());
    let mine = zoom_of(cx, &view).zoom;
    assert!(mine.scale.is_some());
    let theirs = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            v.panes
                .rest
                .iter()
                .flat_map(|p| p.parked.tabs.iter())
                .find_map(|t| t.image.as_ref().filter(|i| &*i.key == KEY).map(|i| i.view.zoom))
        })
    };
    // The first pane's image tab (not on screen there: its session is) kept its own.
    assert_eq!(theirs(cx), Some(z), "the other pane's image tab: its own zoom");
    // Moved into this pane: its zoom goes with it.
    let (from, to, tab) = view.read_with(cx, |v, _| {
        let p = v.panes.rest.iter().find(|p| p.parked.tabs.iter().any(|t| t.image.as_ref().is_some_and(|i| &*i.key == KEY))).unwrap();
        let t = p.parked.tabs.iter().find(|t| t.image.as_ref().is_some_and(|i| &*i.key == KEY)).unwrap();
        (p.id, v.panes.cur.id, t.id)
    });
    view.update(cx, |v, cx| v.move_tab_to(tab, from, to, None, false, cx));
    frames(cx, w);
    let moved =
        view.read_with(cx, |v, _| v.model.tabs.iter().find_map(|t| t.image.as_ref().filter(|i| &*i.key == KEY).map(|i| i.view.zoom)));
    assert_eq!(moved, Some(z), "moved to another pane: its zoom with it");
    // Shown there, it draws where it was.
    view.update(cx, |v, cx| {
        let ix = v.model.tabs.iter().position(|t| t.image.as_ref().is_some_and(|i| &*i.key == KEY)).unwrap();
        v.focus_tab(ix);
        cx.notify();
    });
    frames(cx, w);
    decoded(cx, w, &view);
    assert_eq!(scale_of(drawn(cx, w)), 1.);
    let (now, was) = (under(drawn(cx, w), port(cx, w).center()), under(b, b_port.center()));
    assert!(close(now, was, 1.), "the same point at its pane's middle: {now:?} for {was:?}");
    // Closed and opened again from its row: Fit.
    view.update(cx, |v, cx| {
        loop {
            let Some(ix) = v.model.tabs.iter().position(|t| t.image.as_ref().is_some_and(|i| &*i.key == KEY)) else { break };
            v.close_tab(ix);
        }
        let s = slot_of(v, KEY);
        v.open_image(&s, true, cx);
    });
    frames(cx, w);
    assert!(zoom_of(cx, &view).zoom.is_fit(), "opened again: Fit");
}

#[gpui_kit::test]
fn a_step_eases_at_full_and_jumps_at_reduced(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    let (fit, _) = readout(cx, &view);
    key(cx, w, "1", Modifiers::default());
    assert!(view.read_with(cx, |v, _| v.fx.pending().0), "easing: it asks for its next frame");
    let mut seen = Vec::new();
    for _ in 0..12 {
        later(cx, &view, 16);
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
        seen.push(scale_of(drawn(cx, w)));
    }
    assert!(seen.iter().any(|s| *s > fit + 1e-3 && *s < 1. - 1e-3), "on the way: {seen:?}");
    assert!(seen.windows(2).all(|p| p[1] >= p[0] - 1e-4), "one way: {seen:?}");
    assert_eq!(*seen.last().unwrap(), 1., "there within {:?}: {seen:?}", zoom::EASE);
    assert!(zoom_of(cx, &view).from.is_none());
    later(cx, &view, 400);
    decoded(cx, w, &view);
    settle(cx, w, 8);
    assert_eq!(settle(cx, w, 8), 0, "at rest: no frame");
    // Reduced: a step lands in its first frame, and asks for none after.
    motion_level(cx, &view, Level::Reduced);
    frames(cx, w);
    key(cx, w, "0", Modifiers::default());
    assert_eq!(scale_of(drawn(cx, w)), fit, "at once");
    assert!(!view.read_with(cx, |v, _| v.fx.pending().0), "no frame asked");
}

/// `png` (`w`×`h`), read in the session as tool call `id`, opened in the
/// image tab, decoded, the surface having the keys.
fn read_and_open(cx: &mut TestAppContext, (w, view): Window, id: &str, (pw, ph): (u32, u32), png: &[u8]) {
    let (call, result) = read_image(id, &format!("/w/{id}.png"), pw, ph, png);
    view.update(cx, |v, cx| {
        v.focus_tab(0);
        cx.notify();
    });
    frames(cx, w);
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": id}),
            json!({"role": "assistant", "content": [call]}),
            json!({"role": "user", "content": [result]}),
        ],
    );
    decoded(cx, w, &view);
    view.update(cx, |v, cx| {
        let s = slot_of(v, &format!("{id}#0"));
        v.open_image(&s, false, cx);
    });
    frames(cx, w);
    decoded(cx, w, &view);
    surface(cx, (w, view.clone()));
}

#[gpui_kit::test]
fn a_tall_image_fits_by_its_height_and_pans_down(cx: &mut TestAppContext) {
    const TALL: &str = "toolu_tall#0";
    let (w, view) = viewer(cx, Level::Off);
    read_and_open(cx, (w, view.clone()), "toolu_tall", (400, 3000), &picture(400, 3000, 5));
    let (b, pane) = (drawn_of(cx, w, TALL), port(cx, w));
    let (pw, ph) = (f32::from(pane.size.width), f32::from(pane.size.height));
    assert_eq!((f32::from(b.size.width), f32::from(b.size.height)), images::fit((400, 3000), pw - 32., ph - 32.));
    assert!((f32::from(b.size.height) - (ph - 32.)).abs() < 0.5, "Fit: by its height, its padding kept: {b:?} in {pane:?}");
    assert!((b.center().x - pane.center().x).abs() <= px(0.5) && (b.center().y - pane.center().y).abs() <= px(0.5), "centred");
    // 100%: narrower than its pane, taller.
    key(cx, w, "1", Modifiers::default());
    let b = drawn_of(cx, w, TALL);
    assert_eq!((f32::from(b.size.width), f32::from(b.size.height)), (400., 3000.));
    assert!((b.center().x - pane.center().x).abs() <= px(0.5), "centred across");
    let none = Modifiers::default();
    let at = pane.center();
    // A plain wheel, a pad's and a notch: down, never across.
    wheel(cx, w, at, pixels(0., -40.), none);
    frames(cx, w);
    let c = drawn_of(cx, w, TALL);
    assert_eq!((c.left(), c.top()), (b.left(), b.top() - px(40.)), "a pad's scroll: down, 1:1");
    wheel(cx, w, at, lines(0., -zoom::NOTCH_LINES), none);
    frames(cx, w);
    assert_eq!(drawn_of(cx, w, TALL).top(), c.top() - px(zoom::NOTCH_LINES * crate::scroll::LINE_PX), "a notch");
    // Shift+wheel: across, and it fits across: nothing.
    let c = drawn_of(cx, w, TALL);
    wheel(cx, w, at, pixels(0., -40.), Modifiers::shift());
    frames(cx, w);
    assert_eq!(drawn_of(cx, w, TALL), c, "Shift: across, where it fits");
    // The keys: down and up by an eighth of the pane.
    let step = (ph * zoom::KEY_PAN).round();
    key(cx, w, "down", none);
    assert!(
        (f32::from(drawn_of(cx, w, TALL).top() - c.top()) + step).abs() <= 1.,
        "down: it moves up by {step}: {:?}",
        drawn_of(cx, w, TALL)
    );
    key(cx, w, "up", none);
    assert!((drawn_of(cx, w, TALL).top() - c.top()).abs() <= px(1.), "up: back");
    key(cx, w, "right", none);
    assert_eq!(drawn_of(cx, w, TALL), c, "it fits across: right moves nothing");
    // A drag: down with the hand.
    let down = MouseDownEvent { button: MouseButton::Left, position: at, modifiers: none, click_count: 1, first_mouse: false };
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: none }));
    input(cx, w, PlatformInput::MouseDown(down));
    let to = point(at.x + px(25.), at.y - px(50.));
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: none }));
    frames(cx, w);
    let d = drawn_of(cx, w, TALL);
    assert_eq!((d.left(), d.top()), (c.left(), c.top() - px(50.)), "with the hand, down only");
    input(cx, w, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: none, click_count: 1 }));
    // As far as it goes: its bottom edge at the pane's.
    for _ in 0..40 {
        wheel(cx, w, at, pixels(0., -400.), none);
    }
    frames(cx, w);
    assert!(
        (drawn_of(cx, w, TALL).bottom() - pane.bottom()).abs() <= px(0.5),
        "its bottom edge at the pane's: {:?}",
        drawn_of(cx, w, TALL)
    );
}

#[gpui_kit::test]
fn input_outside_the_viewer_is_never_its(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    // The session, a long answer in it (its list scrolls), in the left
    // pane; the image at 100% (it pans) in the right.
    view.update(cx, |v, cx| {
        v.focus_tab(0);
        cx.notify();
    });
    frames(cx, w);
    let text = (0..80).map(|k| format!("paragraph {k} of a long answer")).collect::<Vec<_>>().join("\n\n");
    land(cx, w, &view, vec![json!({"role": "assistant", "content": [{"type": "text", "text": text}]})]);
    split(cx, w, &view, 0.5);
    view.update(cx, |v, cx| {
        let s = slot_of(v, KEY);
        v.open_image(&s, true, cx);
    });
    frames(cx, w);
    decoded(cx, w, &view);
    surface(cx, (w, view.clone()));
    key(cx, w, "1", Modifiers::default());
    let (z, b, vp) = (zoom_of(cx, &view).zoom, drawn(cx, w), port(cx, w));
    assert!(b.size.width > vp.size.width, "it pans");
    let (tab, left) = view.read_with(cx, |v, _| (v.model.tabs.visible().unwrap().id, v.panes.rest[0].id));
    let at = bounds(cx, w, format!("pane {}", left.index())).expect("the session's pane").center();
    assert!(!vp.contains(&at));
    // (A press there focuses that pane: each looked up where it is.)
    let top = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let p = if v.panes.cur.id == left { &v.panes.cur } else { v.panes.rest.iter().find(|p| p.id == left).expect("the left pane") };
            f32::from(p.list.scroll_px_offset_for_scrollbar().y)
        })
    };
    let image = |cx: &mut TestAppContext| {
        view.read_with(cx, |v, _| {
            let parked = v.panes.rest.iter().map(|p| &p.parked.tabs);
            std::iter::once(&v.model.tabs)
                .chain(parked)
                .find_map(|ts| ts.iter().find(|t| t.id == tab))
                .and_then(|t| t.image.as_ref())
                .expect("the image tab")
                .view
        })
    };
    let unmoved = |cx: &mut TestAppContext, what: &str| {
        assert_eq!(image(cx).zoom, z, "{what}: the image's zoom as it was");
        assert!(image(cx).grab.is_none(), "{what}: no grab");
        assert_eq!(drawn(cx, w), b, "{what}: drawn as it was");
    };
    let none = Modifiers::default();
    // Its wheel: the session's list scrolls, the image stays.
    let t = top(cx);
    wheel(cx, w, at, pixels(0., 200.), none);
    frames(cx, w);
    unmoved(cx, "a wheel over the session");
    assert_ne!(top(cx), t, "the session's list scrolled");
    wheel(cx, w, at, lines(0., zoom::NOTCH_LINES), ctrl());
    frames(cx, w);
    unmoved(cx, "Ctrl+wheel over the session");
    let ev = PinchEvent { position: at, delta: 0.5, modifiers: none, phase: TouchPhase::Moved };
    input(cx, w, PlatformInput::Pinch(ev));
    frames(cx, w);
    unmoved(cx, "a pinch over the session");
    // A press there captures nothing for the viewer, a drag there pans
    // nothing, a double-click there flips nothing.
    let down = MouseDownEvent { button: MouseButton::Left, position: at, modifiers: none, click_count: 1, first_mouse: false };
    input(cx, w, PlatformInput::MouseDown(down));
    let held = cx.update_window(w, |_, window, _| window.captured_hitbox()).expect("the window");
    assert!(held.is_none(), "a press over the session: the pointer not held");
    let to = point(at.x - px(40.), at.y);
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: none }));
    input(cx, w, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: none, click_count: 1 }));
    frames(cx, w);
    unmoved(cx, "a drag over the session");
    press_at(cx, w, at, 1);
    press_at(cx, w, at, 2);
    unmoved(cx, "a double-click over the session");
}

/// The decode's count and the visible viewer's box.
fn asked(cx: &mut TestAppContext, view: &Entity<AppView>) -> (u64, (u32, u32)) {
    (view.read_with(cx, |v, _| v.images.borrow().asked), zoom_of(cx, view).held.expect("a box asked"))
}

/// What the viewers hold decoded for image `hash`: (box, pixels).
fn held_for(cx: &mut TestAppContext, view: &Entity<AppView>, hash: u64) -> Vec<((u32, u32), (u32, u32))> {
    view.read_with(cx, |v, _| v.images.borrow().fulls()).into_iter().filter(|f| f.0 == hash).map(|f| (f.1, f.2)).collect()
}

fn hash_of(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.model.tabs.visible().and_then(|t| t.image.as_ref()).expect("an image tab").hash)
}

#[gpui_kit::test]
fn the_decode_box_holds_its_caps_at_the_most_zoom(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Off);
    let (n0, box0) = asked(cx, &view);
    // To 16×, a notch at a time: nothing decodes while it moves.
    let at = port(cx, w).center();
    for _ in 0..30 {
        wheel(cx, w, at, lines(0., zoom::NOTCH_LINES), ctrl());
        frames(cx, w);
    }
    assert_eq!(readout(cx, &view).0, zoom::MAX, "at most 16×");
    assert_eq!(asked(cx, &view), (n0, box0), "no decode while the zoom moves: its box held");
    assert!(zoom_of(cx, &view).settling);
    // Settled: its box at most its own size (1280×720), one decode for
    // the run at most (none if Fit's box was its own size already, as on
    // a 2× screen).
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    decoded(cx, w, &view);
    let (n, bx) = asked(cx, &view);
    assert!(bx.0 <= 1280 && bx.1 <= 720, "the box: its own size at most: {bx:?}");
    assert_eq!(n, n0 + u64::from(bx != box0), "one decode for a new box, none for the same: {box0:?} → {bx:?}");
    let hash = hash_of(cx, &view);
    assert_eq!(held_for(cx, &view, hash), vec![(bx, (1280, 720))], "decoded whole, the GPU scales it up");
    // Out a step, still past its own size: the same box, no decode.
    key(cx, w, "-", Modifiers::default());
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    assert_eq!(asked(cx, &view), (n, bx), "still past its own size: no decode");

    // 5000×400 (past FULL_EDGE across) under a small viewers' cap: Fit's
    // box is well under its size; at 16× the box is at most an edge, at
    // most its own height, and at most the share, after one decode.
    let png = picture(5000, 400, 3);
    let (call, result) = read_image("toolu_wide", "/w/wide.png", 5000, 400, &png);
    view.update(cx, |v, cx| {
        v.focus_tab(0);
        cx.notify();
    });
    frames(cx, w);
    land(
        cx,
        w,
        &view,
        vec![
            json!({"role": "user", "content": "wide"}),
            json!({"role": "assistant", "content": [call]}),
            json!({"role": "user", "content": [result]}),
        ],
    );
    decoded(cx, w, &view);
    let cap = 6 << 20;
    view.update(cx, |v, cx| {
        v.images.borrow_mut().cap_viewers(cap);
        let s = slot_of(v, "toolu_wide#0");
        v.open_image(&s, true, cx);
    });
    frames(cx, w);
    decoded(cx, w, &view);
    surface(cx, (w, view.clone()));
    let (n0, box0) = asked(cx, &view);
    assert!(box0.0 < images::FULL_EDGE && box0.1 < 400, "Fit's box: {box0:?}");
    // A step in, and another: each box asked once its scale settles,
    // never before, and it is what is drawn (device px), a step up.
    let sf = cx.update_window(w, |_, window, _| window.scale_factor()).expect("the window");
    let mut n = n0;
    for _ in 0..2 {
        key(cx, w, "=", Modifiers::default());
        assert_eq!(asked(cx, &view).0, n, "not before it settles");
        later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
        frames(cx, w);
        decoded(cx, w, &view);
        let (m, bx) = asked(cx, &view);
        assert_eq!(m, n + 1, "one decode for the step");
        n = m;
        let b = drawn_of(cx, w, "toolu_wide#0");
        let up = |v: f32| (v.ceil() as u32).div_ceil(images::VIEW_STEP) * images::VIEW_STEP;
        let (dw, dh) = (f32::from(b.size.width) * sf, f32::from(b.size.height) * sf);
        assert_eq!(bx, (up(dw), up(dh).min(400)), "what is drawn ({dw}×{dh} device px), a step up, at most its own size");
    }
    // A pan: no timer, no box asked.
    let held = asked(cx, &view);
    key(cx, w, "right", Modifiers::default());
    assert!(view.read_with(cx, |v, _| v.zoom_settle.is_none()) && !zoom_of(cx, &view).settling, "a pan settles nothing");
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    assert_eq!(asked(cx, &view), held);
    let (n0, box0) = held;
    for _ in 0..30 {
        key(cx, w, "=", Modifiers::default());
    }
    assert_eq!(readout(cx, &view).0, zoom::MAX);
    assert_eq!(asked(cx, &view), (n0, box0), "no decode while the zoom moves");
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    decoded(cx, w, &view);
    let (n, bx) = asked(cx, &view);
    assert_eq!(n, n0 + 1, "one decode for the run");
    eprintln!("BOX 5000x400 at 16x, cap {cap}: {bx:?} ({} bytes)", u64::from(bx.0) * u64::from(bx.1) * 4);
    assert!(bx.0 <= images::FULL_EDGE && bx.1 <= 400, "at most an edge, at most its own: {bx:?}");
    assert!(bx.0 as usize * bx.1 as usize * 4 <= cap, "at most its share: {bx:?}");
    assert!(bx.0 > images::FULL_EDGE * 9 / 10, "and no smaller than the share makes it: {bx:?}");
    let hash = hash_of(cx, &view);
    let held = held_for(cx, &view, hash);
    assert_eq!(held.len(), 1, "{held:?}");
    let d = held[0].1;
    assert!(held[0].0 == bx && d.0 <= bx.0 && d.1 <= bx.1, "decoded inside it: {held:?}");
    view.read_with(cx, |v, _| {
        let s = v.images.borrow();
        assert_eq!(s.held().1, s.sizes().1, "its count is what it holds");
        assert!(s.sizes().1 <= cap);
    });
    // Out a step: the same box (an edge's still), no decode.
    key(cx, w, "-", Modifiers::default());
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    assert_eq!(asked(cx, &view), (n, bx), "the same box: no decode");
}

#[gpui_kit::test]
fn nothing_runs_at_rest(cx: &mut TestAppContext) {
    let (w, view) = viewer(cx, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    let at = port(cx, w).center();
    wheel(cx, w, at, lines(0., zoom::NOTCH_LINES), ctrl());
    key(cx, w, "1", Modifiers::default());
    key(cx, w, "right", Modifiers::default());
    for _ in 0..30 {
        later(cx, &view, 16);
        cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
        cx.run_until_parked();
    }
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    decoded(cx, w, &view);
    later(cx, &view, 2000);
    settle(cx, w, 8);
    let asked = view.read_with(cx, |v, _| v.images.borrow().asked);
    let v = zoom_of(cx, &view);
    assert!(v.from.is_none() && !v.settling && v.grab.is_none(), "{v:?}");
    assert!(view.read_with(cx, |v, _| v.zoom_settle.is_none()), "no settle timer");
    assert_eq!(settle(cx, w, 8), 0, "no frame asks for another");
    assert!(!view.read_with(cx, |v, _| v.fx.pending().0), "no frame asked");
    for _ in 0..3 {
        view.update(cx, |_, cx| cx.notify());
        settle(cx, w, 8);
    }
    assert_eq!(view.read_with(cx, |v, _| v.images.borrow().asked), asked, "nothing decodes");
    assert_eq!(zoom_of(cx, &view).zoom, v.zoom, "and nothing moves");
}

/// A pinch at `at`, as this platform's backend sends one for the gesture's
/// own scales `hand` (from 1): X11's and Wayland's events each the change in
/// it; AppKit's and Windows' its ratio to the last, less 1 (Shady #174
/// R2-P2-02: [`zoom::Pinch`]).
fn pinch(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>, hand: &[f32]) {
    let ev = |delta: f32, phase| PlatformInput::Pinch(PinchEvent { position: at, delta, modifiers: Modifiers::default(), phase });
    input(cx, w, ev(0., TouchPhase::Started));
    let mut last = 1.;
    for &h in hand {
        let d = if cfg!(any(target_os = "windows", target_os = "macos")) { h / last - 1. } else { h - last };
        last = h;
        input(cx, w, ev(d, TouchPhase::Moved));
    }
    input(cx, w, ev(0., TouchPhase::Ended));
    frames(cx, w);
}

#[gpui_kit::test]
fn a_pinch_goes_by_its_gesture_however_its_events_come(cx: &mut TestAppContext) {
    // Shady #174 P2-01: on Wayland an out-and-back pinch left it at 87.89%.
    let (w, view) = viewer(cx, Level::Off);
    key(cx, w, "1", Modifiers::default());
    let at = port(cx, w).center();
    input(cx, w, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers: Modifiers::default() }));
    let p = under(drawn(cx, w), at);
    let scale = |cx: &mut TestAppContext| readout(cx, &view).0;
    pinch(cx, w, at, &[1.25, 1.5, 1.25, 1.]);
    assert!((scale(cx) - 1.).abs() < 1e-4, "out and back: 100% again, not {}", scale(cx));
    assert!(close(under(drawn(cx, w), at), p, 1.), "the point under the hand: {:?} for {p:?}", under(drawn(cx, w), at));
    assert!(zoom_of(cx, &view).pinch.is_none(), "ended");
    pinch(cx, w, at, &[1.5]);
    assert!((scale(cx) - 1.5).abs() < 1e-4, "in one event: {}", scale(cx));
    key(cx, w, "1", Modifiers::default());
    pinch(cx, w, at, &[1.2, 1.25, 1.4, 1.5]);
    assert!((scale(cx) - 1.5).abs() < 1e-4, "in four: the same, {}", scale(cx));
    // The next gesture: its own 1 at the scale it begins at.
    pinch(cx, w, at, &[1.25, 1.5]);
    assert!((scale(cx) - 2.25).abs() < 1e-3, "1.5 again from 150%: {}", scale(cx));
}

#[gpui_kit::test]
fn a_notch_or_a_double_click_while_it_eases_keeps_the_point_under_the_pointer(cx: &mut TestAppContext) {
    // Shady #174 P2-02: a notch on the way to the last one's scale, the
    // pointer moved, anchored the point the last one's end put under it.
    let (w, view) = viewer(cx, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    let ease = |cx: &mut TestAppContext, q: Point<Pixels>, p: Option<(f32, f32)>| {
        for _ in 0..12 {
            later(cx, &view, 16);
            next_frame(cx, w);
            if let Some(p) = p {
                let at = under(drawn(cx, w), q);
                assert!(close(at, p, 1.), "the point under the pointer stays: {at:?} for {p:?}");
            }
        }
        assert!(zoom_of(cx, &view).from.is_none(), "there");
    };
    let c = port(cx, w).center();
    key(cx, w, "1", Modifiers::default());
    ease(cx, c, None);
    let (q1, q2) = (point(c.x - px(120.), c.y), point(c.x + px(120.), c.y));
    wheel(cx, w, q1, lines(0., zoom::NOTCH_LINES), ctrl());
    next_frame(cx, w);
    later(cx, &view, zoom::EASE.as_millis() as u64 / 2);
    next_frame(cx, w);
    let p = under(drawn(cx, w), q2);
    wheel(cx, w, q2, lines(0., zoom::NOTCH_LINES), ctrl());
    ease(cx, q2, Some(p));
    assert!((readout(cx, &view).0 - zoom::STEP * zoom::STEP).abs() < 1e-4, "two notches: {}", readout(cx, &view).0);
    // On its way back to Fit, a double-click: 100% about the point under it.
    key(cx, w, "0", Modifiers::default());
    later(cx, &view, zoom::EASE.as_millis() as u64 / 2);
    next_frame(cx, w);
    let p = under(drawn(cx, w), c);
    press_at(cx, w, c, 2);
    ease(cx, c, Some(p));
    assert_eq!(readout(cx, &view).0, 1.);
}

#[gpui_kit::test]
fn a_notch_while_it_eases_from_fit_keeps_the_point_drawn_over_its_margin(cx: &mut TestAppContext) {
    // Shady #174 R2-P2-01: a 3:2 image in the demo's near-square pane, its
    // Fit by its width (a margin over and under it), a double-click near
    // its top to 100% (held at the edge); a quarter of its time in, a
    // margin still over it, a notch in about the same point. That place held in bounds
    // before the point under the pointer was read, the notch moved it.
    const WIDE: (u32, u32) = (3000, 2000);
    let (w, view) = viewer(cx, Level::Off);
    read_and_open(cx, (w, view.clone()), "toolu_wide", WIDE, &picture(WIDE.0, WIDE.1, 6));
    let key_ = "toolu_wide#0";
    let under = |b: Bounds<Pixels>, q: Point<Pixels>| {
        let (x, y, k) = (f32::from(b.origin.x), f32::from(b.origin.y), WIDE.0 as f32 / f32::from(b.size.width));
        ((f32::from(q.x) - x) * k, (f32::from(q.y) - y) * k)
    };
    motion_level(cx, &view, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    frames(cx, w);
    let (b, pane) = (drawn_of(cx, w, key_), port(cx, w));
    assert!(b.origin.y - pane.origin.y > px(100.), "Fit: a margin over it, {b:?} in {pane:?}");
    let q = point(b.origin.x + b.size.width * 0.05, b.origin.y + b.size.height * 0.05);
    press_at(cx, w, q, 2);
    later(cx, &view, zoom::EASE.as_millis() as u64 / 4);
    next_frame(cx, w);
    let early = drawn_of(cx, w, key_);
    assert!(
        early.origin.y - pane.origin.y > px(10.) && early.size.height > pane.size.height,
        "on its way: bigger than its pane, a margin still over it: {early:?} in {pane:?}"
    );
    let p = under(early, q);
    wheel(cx, w, q, lines(0., zoom::NOTCH_LINES), ctrl());
    for _ in 0..12 {
        later(cx, &view, 16);
        next_frame(cx, w);
        let at = under(drawn_of(cx, w, key_), q);
        assert!(close(at, p, 1.), "the point drawn under the pointer stays: {at:?} for {p:?}");
    }
    assert!(zoom_of(cx, &view).from.is_none(), "there");
    assert_eq!(readout(cx, &view).0, zoom::STEP, "a notch on from 100%");
}

#[gpui_kit::test]
fn a_thin_image_zooms_from_its_own_fit(cx: &mut TestAppContext) {
    // Shady #174 P2-03: 1 or 10 px across, 8192 down, in a pane whose Fit
    // for them is under 10%: Fit's scale is its height's, not the one a
    // rounded width of 1 px gives (100%, 10%).
    let (w, view) = viewer_at(cx, Level::Off, 700.);
    let mut k = 0.;
    for (id, pw) in [("toolu_thin", 1u32), ("toolu_slim", 10)] {
        let key_ = format!("{id}#0");
        read_and_open(cx, (w, view.clone()), id, (pw, 8192), &picture(pw, 8192, 4));
        let pane = port(cx, w);
        let (aw, ah) = (f32::from(pane.size.width) - 32., f32::from(pane.size.height) - 32.);
        k = images::fit_scale((pw, 8192), aw, ah);
        assert!(k < zoom::FLOOR && (k - ah.floor() / 8192.).abs() < 1e-6, "its height's: {k}");
        let b = drawn_of(cx, w, &key_);
        assert_eq!((f32::from(b.size.width), f32::from(b.size.height)), images::fit((pw, 8192), aw, ah), "Fit drawn as it was");
        let r = zoom_of(cx, &view).room.expect("its size known");
        assert!((r.fit - k).abs() < 1e-7, "{pw}×8192: Fit's scale {} for {k}", r.fit);
        assert_eq!(readout(cx, &view).1, format!("Fit · {}%", (k * 100.).round()));
        assert_eq!(r.floor(), r.fit, "the least: Fit's, under 10%");
        key(cx, w, "+", Modifiers::shift());
        assert!((readout(cx, &view).0 - k * zoom::STEP).abs() < 1e-6, "a step in from Fit: {:?}", readout(cx, &view));
        let h = f32::from(drawn_of(cx, w, &key_).size.height);
        assert!((h - 8192. * k * zoom::STEP).abs() <= 1., "drawn at it: {h}");
        key(cx, w, "0", Modifiers::default());
        assert!(zoom_of(cx, &view).zoom.is_fit());
    }
    // At Full: the step eases from Fit as it is drawn.
    motion_level(cx, &view, Level::Full);
    view.update(cx, |v, _| v.fx.pin_clock());
    frames(cx, w);
    let fit_h = f32::from(drawn_of(cx, w, "toolu_slim#0").size.height);
    key(cx, w, "+", Modifiers::shift());
    let to = 8192. * k * zoom::STEP;
    let mut seen = vec![f32::from(drawn_of(cx, w, "toolu_slim#0").size.height)];
    for _ in 0..12 {
        later(cx, &view, 16);
        next_frame(cx, w);
        seen.push(f32::from(drawn_of(cx, w, "toolu_slim#0").size.height));
    }
    assert!(seen.iter().all(|h| *h >= fit_h - 1. && *h <= to + 1.), "from {fit_h} to {to}: {seen:?}");
    assert!(seen.windows(2).all(|p| p[1] >= p[0] - 0.5), "one way: {seen:?}");
    assert!((seen[seen.len() - 1] - to).abs() <= 1., "there: {seen:?}");
}

/// Image `key`'s viewer, in whichever pane its tab is.
fn view_of(cx: &mut TestAppContext, view: &Entity<AppView>, key: &str) -> View {
    view.read_with(cx, |v, _| {
        let parked = v.panes.rest.iter().map(|p| &p.parked.tabs);
        std::iter::once(&v.model.tabs)
            .chain(parked)
            .find_map(|ts| ts.iter().find_map(|t| t.image.as_ref().filter(|i| &*i.key == key)))
            .expect("its tab")
            .view
    })
}

fn bytes(b: (u32, u32)) -> usize {
    b.0 as usize * b.1 as usize * 4
}

#[gpui_kit::test]
fn a_viewer_coming_on_screen_takes_its_share_from_a_held_box(cx: &mut TestAppContext) {
    // Shady #174 P2-04: a box held while a new scale settles kept its old
    // share after another viewer came on screen, past the viewers' cap.
    let (w, view) = viewer(cx, Level::Off);
    let cap = 2 << 20;
    view.update(cx, |v, cx| {
        v.images.borrow_mut().cap_viewers(cap);
        v.focus_tab(0);
        cx.notify();
    });
    frames(cx, w);
    // The session beside it; the user's screenshot (960×600) in its own
    // tab there, zoomed in, settled: its box the whole cap's.
    split(cx, w, &view, 0.5);
    let shot = super::images_ui_tests::user_key();
    view.update(cx, |v, cx| {
        let s = slot_of(v, &shot);
        v.open_image(&s, true, cx);
    });
    frames(cx, w);
    decoded(cx, w, &view);
    surface(cx, (w, view.clone()));
    for _ in 0..30 {
        key(cx, w, "=", Modifiers::default());
    }
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    decoded(cx, w, &view);
    let alone = view_of(cx, &view, &shot).held.expect("a box");
    assert!(bytes(alone) > cap / 2 && bytes(alone) <= cap, "alone on screen: the whole cap's {alone:?}");
    // A step out: its box held while it settles.
    key(cx, w, "-", Modifiers::default());
    assert!(view_of(cx, &view, &shot).settling);
    assert_eq!(view_of(cx, &view, &shot).held, Some(alone));
    // The first pane shows its image tab before it settles: two viewers.
    let (first, ix) = view.read_with(cx, |v, _| {
        let p = &v.panes.rest[0];
        (p.id, p.parked.tabs.iter().position(|t| t.image.as_ref().is_some_and(|i| &*i.key == KEY)).expect("its image tab"))
    });
    view.update(cx, |v, cx| {
        v.focus_pane(first, crate::pane::KeysTo::Pane, cx);
        v.focus_tab(ix);
        cx.notify();
    });
    frames(cx, w);
    assert!(view_of(cx, &view, &shot).settling, "not settled yet");
    let viewers = view.read_with(cx, |v, _| v.image_tabs_shown().len());
    assert_eq!(viewers, 2);
    for k in [KEY, shot.as_str()] {
        let b = view_of(cx, &view, k).held.expect("a box");
        assert!(bytes(b) <= cap / 2, "{k}: at most its share of two, {b:?} ({} bytes)", bytes(b));
    }
    decoded(cx, w, &view);
    let held = |cx: &mut TestAppContext| view.read_with(cx, |v, _| v.images.borrow().sizes().1);
    assert!(held(cx) <= cap, "the viewers hold {} bytes, past {cap}", held(cx));
    for (_, b, _) in view.read_with(cx, |v, _| v.images.borrow().fulls()) {
        assert!(bytes(b) <= cap / 2, "each decoded for its share: {b:?}");
    }
    later(cx, &view, zoom::SETTLE.as_millis() as u64 + 10);
    frames(cx, w);
    decoded(cx, w, &view);
    assert!(held(cx) <= cap, "settled: {} bytes", held(cx));
}

#[gpui_kit::test]
fn an_arrow_where_the_image_fits_keeps_its_pan(cx: &mut TestAppContext) {
    // Shady #174 P2-05: at 100%, panned to its right edge; the window made
    // wide enough for all of it, it is drawn centred and an arrow pans
    // nothing; narrow again, it is where it was panned.
    let (w, view) = viewer(cx, Level::Off);
    let none = Modifiers::default();
    key(cx, w, "1", none);
    for _ in 0..8 {
        key(cx, w, "right", none);
    }
    let (b, pane) = (drawn(cx, w), port(cx, w));
    assert!((b.right() - pane.right()).abs() <= px(0.5), "at its right edge: {b:?} in {pane:?}");
    let mid = under(b, pane.center());
    let z = zoom_of(cx, &view).zoom;
    resize(cx, w, (2800., 1200.));
    let (b, pane) = (drawn(cx, w), port(cx, w));
    assert!(pane.size.width > b.size.width && pane.size.height > b.size.height, "it fits: {b:?} in {pane:?}");
    assert!((b.center().x - pane.center().x).abs() <= px(0.5), "drawn centred");
    for k in ["left", "right", "up", "down"] {
        key(cx, w, k, none);
        assert_eq!(zoom_of(cx, &view).zoom, z, "{k}: it fits, it pans nothing (its pan kept)");
    }
    resize(cx, w, (1440., 1200.));
    let (b, pane) = (drawn(cx, w), port(cx, w));
    assert!(close(under(b, pane.center()), mid, 1.), "narrow again, where it was panned: {:?} for {mid:?}", under(b, pane.center()));
}
