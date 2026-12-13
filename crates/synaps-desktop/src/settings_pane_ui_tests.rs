//! Settings PR 6, round 3 (Shady #118, round 2): a view's pane drawn apart
//! from the AppView's frame (`views.rs`' `Apart`) still has what that frame
//! gave it. Its ancestors' clip holds for the pointer as for paint (R2-A1).
//! Its own timers draw it (R2-A2). It is laid out for its own pane's width
//! and reads its own pane's session, whichever pane has the focus (the
//! shared-width suspicion).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    AnyView, AnyWindowHandle, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement, Modifiers, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, PlatformInput, Point, Render, ScrollDelta, ScrollEvent, ScrollSource,
    StatefulInteractiveElement as _, StyleRefinement, Styled as _, TestAppContext, TouchPhase, VisualTestContext, Window, div, point, px,
};
use serde_json::json;

use super::answer_tests::heard;
use super::keys_tests::press;
use super::settings_continuity_tests::{Page, changed, daemon_page, drawn, find, input, mouse, painted};
use super::{motion_level, settle};
use crate::motion::Level;
use crate::pane::{KeysTo, PaneId};
use crate::settings_rows::Scope;
use crate::tabs::Kind;

// ── R2-A1: the clip holds for the pointer ─────────────────────────────

/// What a [`Wide`] took: its clicks, and whether the pointer is on it.
#[derive(Clone, Default)]
struct Took {
    clicks: Rc<Cell<u32>>,
    hovered: Rc<Cell<bool>>,
}

/// A view 200 × 100 px, one button its whole size.
struct Wide(Took);

impl Render for Wide {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (clicks, hovered) = (self.0.clicks.clone(), self.0.hovered.clone());
        div()
            .id("wide")
            .w(px(200.))
            .h(px(100.))
            .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
            .on_hover(move |on, _, _| hovered.set(*on))
    }
}

/// A [`Wide`], cached, drawn apart, laid out whole in a box that clips it
/// at `clip` px from its left (as a growing pane's share clips the view
/// laid out at its landed width).
struct Clipped {
    clip: Rc<Cell<f32>>,
    wide: Entity<Wide>,
}

impl Render for Clipped {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pane = AnyView::from(self.wide.clone()).cached(StyleRefinement::default().size_full());
        div().size_full().child(
            div()
                .w(px(self.clip.get()))
                .h(px(100.))
                .overflow_hidden()
                .child(div().flex_none().w(px(200.)).h(px(100.)).child(crate::views::apart(pane))),
        )
    }
}

/// Shady #118 R2-A1, the wrapper alone: a deferred child's hitbox past its
/// ancestor's clip takes no click and no hover, on a fresh frame and when
/// its cached frame is reused; moving the clip (the child's bounds as they
/// were) moves where it takes them.
#[gpui_kit::test]
fn a_pane_apart_takes_no_pointer_past_its_clip(cx: &mut TestAppContext) {
    let took = Took::default();
    let clip = Rc::new(Cell::new(100.));
    let window = cx.add_window(|_, cx| Clipped { clip: clip.clone(), wide: cx.new(|_| Wide(took.clone())) });
    let w: AnyWindowHandle = window.into();
    let draw = |cx: &mut TestAppContext| {
        window.update(cx, |_, _, cx| cx.notify()).expect("the window");
        cx.run_until_parked();
    };
    let at = |x: f32| point(px(x), px(50.));
    let hover = |cx: &mut TestAppContext, x: f32| {
        VisualTestContext::from_window(w, cx).simulate_mouse_move(at(x), None, Modifiers::none());
        took.hovered.get()
    };
    let click = |cx: &mut TestAppContext, x: f32| {
        let n = took.clicks.get();
        VisualTestContext::from_window(w, cx).simulate_click(at(x), Modifiers::none());
        took.clicks.get() > n
    };
    draw(cx);
    assert!(hover(cx, 50.) && click(cx, 50.), "in its clip: hovered and clicked");
    assert!(!hover(cx, 150.), "fresh frame: past its clip, not hovered");
    assert!(!click(cx, 150.), "fresh frame: past its clip, not clicked");
    // The root drawn again, the child's cached frame reused.
    draw(cx);
    assert!(hover(cx, 50.) && click(cx, 50.), "reused: in its clip");
    assert!(!hover(cx, 150.) && !click(cx, 150.), "reused: past its clip, nothing");
    // The clip moved, the child's bounds the same.
    clip.set(160.);
    draw(cx);
    assert!(hover(cx, 150.) && click(cx, 150.), "the clip at 160: 150 is in it");
    assert!(!hover(cx, 180.) && !click(cx, 180.), "the clip at 160: 180 is past it");
}

/// One frame drawn, the clocks still.
fn frame(cx: &mut TestAppContext, w: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// `ms` on the motion clock alone, one frame drawn there: a flight moves
/// that far and holds.
fn hold_at(cx: &mut TestAppContext, pg: &Page, ms: u64) {
    pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.clock() + Duration::from_millis(ms)));
    frame(cx, pg.w);
    settle(cx, pg.w, 4);
}

/// The layout's flight landed: 7 ms at a time on both clocks.
fn land(cx: &mut TestAppContext, pg: &Page) {
    for _ in 0..400 {
        super::wait(cx, pg.w, &pg.view, 7);
        if pg.view.read_with(cx, |v, _| v.panes.flight.is_none()) {
            return;
        }
    }
    panic!("the layout's flight never landed");
}

/// A 2400 × 900 demo window with split panes, at `level`: its pane split
/// by `Ctrl+\` and landed, then the left one split again. The new pane,
/// focused, grows between them; nothing more moves yet (the motion clock
/// is still). The panes left to right.
fn three(cx: &mut TestAppContext, name: &str, level: Level) -> (Page, [PaneId; 3]) {
    let pg = super::settings_continuity_tests::window(cx, name, (2400., 900.));
    changed(cx, &pg, |v| v.app_settings.split = true);
    motion_level(cx, &pg.view, level);
    press(cx, pg.w, "ctrl-\\");
    land(cx, &pg);
    let (a, b) = pg.view.read_with(cx, |v, _| (v.reading_order()[0], v.reading_order()[1]));
    pg.view.update(cx, |v, cx| v.focus_pane(a, KeysTo::Pane, cx));
    settle(cx, pg.w, 8);
    press(cx, pg.w, "ctrl-\\");
    let order = pg.view.read_with(cx, |v, _| v.reading_order());
    assert_eq!(order.len(), 3, "three panes");
    let n = pg.view.read_with(cx, |v, _| v.panes.focused);
    assert_eq!([order[0], order[2]], [a, b], "the new pane between them");
    assert_eq!(order[1], n, "and focused");
    (pg, [a, n, b])
}

/// The view `kind` opened by its key in the focused pane.
fn open_view(cx: &mut TestAppContext, pg: &Page, kind: Kind) {
    let (settings, usage, _) = crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux"));
    press(cx, pg.w, if kind == Kind::Settings { settings } else { usage });
    assert_eq!(pg.view.read_with(cx, |v, _| v.model.tabs.view()), Some(kind), "{kind:?} opened");
}

/// Pane `id` as drawn: its share of the window.
fn share(cx: &mut TestAppContext, pg: &Page, id: PaneId) -> Bounds<Pixels> {
    painted(cx, pg.w, &format!("pane {}", id.index())).unwrap_or_else(|| panic!("pane {}: drawn", id.index()))
}

fn wheel_at(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>, dy: f32) {
    mouse(cx, w, at, false);
    let ev = ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(0.), px(-dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    input(cx, w, PlatformInput::Scroll(ev));
    settle(cx, w, 4);
}

/// Input over Settings, a view pane drawn apart (its list scrolls in its
/// own view; the app's frame need not draw): a wheel, a drag and a key each
/// mark the window active as they are heard, before any frame (what the
/// image decodes' trim waits out: Shady #162 R2-P2-01's pane case). The
/// pointer only moving does not.
#[gpui_kit::test]
fn input_over_a_view_pane_marks_the_window_active(cx: &mut TestAppContext) {
    let pg = super::settings_continuity_tests::page(cx, "pane-active", (1440., 900.));
    pg.view.update(cx, |v, _| v.fx.pin_clock());
    let step = |cx: &mut TestAppContext| {
        pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.clock() + Duration::from_secs(1)));
        pg.view.read_with(cx, |v, _| v.fx.clock())
    };
    let mark = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.fx.busy_at());
    let sh = painted(cx, pg.w, "settings-pane").expect("Settings, drawn");
    let inside = point(sh.left() + sh.size.width / 2., sh.top() + px(400.));
    let t = step(cx);
    let ev = ScrollEvent {
        position: inside,
        delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    };
    input(cx, pg.w, PlatformInput::Scroll(ev));
    assert_eq!(mark(cx), Some(t), "a wheel over Settings");
    let t = step(cx);
    mouse(cx, pg.w, inside, true);
    assert_eq!(mark(cx), Some(t), "a drag over it");
    step(cx);
    mouse(cx, pg.w, inside, false);
    assert_eq!(mark(cx), Some(t), "the pointer only moving: not");
    let t = step(cx);
    press(cx, pg.w, "down");
    assert_eq!(mark(cx), Some(t), "a key");
}

/// An IME's composition in Settings' find field (a view pane's), through
/// the platform's input handler with no key event: each preedit, the
/// commit and a cancel mark the window active as they land; the field
/// redrawn alone (its caret's blink) does not (Shady #162 R3-P2-01, its
/// view-pane case).
#[gpui_kit::test]
fn an_ime_composition_in_a_view_pane_marks_the_window_active(cx: &mut TestAppContext) {
    let pg = super::settings_continuity_tests::page(cx, "pane-ime", (1440., 900.));
    motion_level(cx, &pg.view, Level::Off);
    pg.view.update(cx, |v, _| v.fx.pin_clock());
    let step = |cx: &mut TestAppContext| {
        pg.view.read_with(cx, |v, _| v.fx.set_clock(v.fx.clock() + Duration::from_secs(1)));
        pg.view.read_with(cx, |v, _| v.fx.clock())
    };
    let mark = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.fx.busy_at());
    let i = pg.view.read_with(cx, |v, _| v.settings_find.clone());
    cx.update_window(pg.w, |_, window, cx| i.update(cx, |s, cx| s.focus(window, cx))).expect("the window");
    settle(cx, pg.w, 8);
    let bounds = i.read_with(cx, |s, _| s.text_bounds()).expect("the find field drawn");
    let mut h = super::images_ui_tests::ime(cx, pg.w, &i, bounds);
    for (k, text) in ["に", "にほ", "二ほ"].into_iter().enumerate() {
        let t = step(cx);
        h.replace_and_mark_text_in_range(None, text, None);
        assert!(h.marked_text_range().is_some(), "preedit {k}: composing");
        assert_eq!(mark(cx), Some(t), "preedit {k}: heard as it lands");
    }
    let t = step(cx);
    h.replace_text_in_range(None, "日");
    assert_eq!(h.marked_text_range(), None, "committed");
    assert_eq!(mark(cx), Some(t), "the commit");
    step(cx);
    h.replace_and_mark_text_in_range(None, "a", None);
    let t = step(cx);
    h.replace_and_mark_text_in_range(None, "", None);
    assert_eq!(h.marked_text_range(), None, "cancelled");
    assert_eq!(mark(cx), Some(t), "the cancel");
    step(cx);
    i.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(mark(cx), Some(t), "a redraw alone: not");
}

fn click_at(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<Pixels>) {
    mouse(cx, w, at, false);
    let m = Modifiers::default();
    input(
        cx,
        w,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: m,
            click_count: 1,
            first_mouse: false,
        }),
    );
    input(cx, w, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: at, modifiers: m, click_count: 1 }));
    settle(cx, w, 4);
}

/// How far `kind`'s pane is scrolled, and whether the pointer is over it
/// (its bar's hitbox).
fn pane_state(cx: &mut TestAppContext, pg: &Page, kind: Kind) -> (f32, bool) {
    pg.view.read_with(cx, |v, _| match kind {
        Kind::Settings => (v.settings_scroll_y(), v.bars.settings.over()),
        _ => (f32::from(v.usage.scroll.offset().y), v.bars.usage.over()),
    })
}

/// `kind` opened in a split's new pane as it grows, its share held part
/// way (its view laid out at its landed width, the share clipping it).
/// Past the share, over the pane beside it, the view takes no hover, no
/// wheel and no click; inside the share it takes them. Then the share
/// grows a little more (the view's bounds the same) and it holds again.
fn takes_nothing_past_its_share(cx: &mut TestAppContext, kind: Kind) {
    let (pg, [_, n, b]) = three(cx, &format!("apart-grow-{kind:?}"), Level::Full);
    open_view(cx, &pg, kind);
    for (step, ms) in [(0, 70u64), (1, 40)] {
        hold_at(cx, &pg, ms);
        assert!(pg.view.read_with(cx, |v, _| v.panes.flight.is_some()), "{kind:?} {step}: the flight is held part way");
        let (sh, next) = (share(cx, &pg, n), share(cx, &pg, b));
        let landed = pg.view.read_with(cx, |v, _| v.panes.get(n).expect("the new pane").land.get().w);
        let w = f32::from(sh.size.width);
        assert!(w > 0.15 * landed && w < 0.85 * landed, "{kind:?} {step}: its share part way: {w} of {landed} px");
        // A point over the pane beside it, where the view is laid out but
        // clipped; and one in the share. Both at the list's height.
        let y = sh.top() + px(400.);
        let (out, inside) = (point(sh.right() + px(24.), y), point(sh.left() + sh.size.width / 2., y));
        assert!(
            next.contains(&out) && f32::from(out.x) < f32::from(sh.left()) + landed - 24.,
            "{kind:?} {step}: {out:?} is the neighbour's"
        );
        mouse(cx, pg.w, out, false);
        settle(cx, pg.w, 4);
        assert!(!pane_state(cx, &pg, kind).1, "{kind:?} {step}: past its share, no hover");
        let was = pane_state(cx, &pg, kind).0;
        wheel_at(cx, pg.w, out, 300.);
        assert_eq!(pane_state(cx, &pg, kind).0, was, "{kind:?} {step}: past its share, no wheel");
        if kind == Kind::Settings {
            // A fact row spans the view: its click opens it.
            let row = (0..9).find_map(|i| painted(cx, pg.w, &format!("row fact-{i}")).filter(|r| r.top() > sh.top() + px(120.)));
            let row = row.expect("a fact row laid out");
            assert!(f32::from(row.right()) > f32::from(out.x) + 24., "{kind:?} {step}: the row runs under the neighbour: {row:?}");
            click_at(cx, pg.w, point(out.x, row.center().y));
            assert!(
                pg.view.read_with(cx, |v, _| v.settings.view.borrow().as_ref().and_then(|s| s.open)).is_none(),
                "{kind:?} {step}: past its share, no click"
            );
        }
        mouse(cx, pg.w, inside, false);
        settle(cx, pg.w, 4);
        assert!(pane_state(cx, &pg, kind).1, "{kind:?} {step}: in its share, hovered");
        let was = pane_state(cx, &pg, kind).0;
        wheel_at(cx, pg.w, inside, 300.);
        assert!(pane_state(cx, &pg, kind).0 != was, "{kind:?} {step}: in its share, the wheel scrolls it");
        wheel_at(cx, pg.w, inside, -100_000.);
    }
}

#[gpui_kit::test]
fn settings_growing_takes_nothing_past_its_share(cx: &mut TestAppContext) {
    takes_nothing_past_its_share(cx, Kind::Settings);
}

#[gpui_kit::test]
fn usage_growing_takes_nothing_past_its_share(cx: &mut TestAppContext) {
    takes_nothing_past_its_share(cx, Kind::Usage);
}

// ── R2-A2: its own timers draw it ─────────────────────────────────────

/// Shady #118 R2-A2: a value another client changed glows (motion.md
/// §6.8) and its glow steps down on the motion's timers while a session
/// streams behind Settings, every 20 ms for 1.2 s. The steps are painted
/// as they come due (each control the pane built, as it built it): 1, ⅔,
/// ⅓, 0 at Full; 1, 0 at Reduced; none at Off. The pane draws for those
/// steps, and for the stream only where a beat's draw came between two of
/// the app's frames (Full: the rail's sessions spin), or the top bar
/// clock's (its second: it replays the app's frame as a beat does), which
/// breaks its cache: once uncached, and at most once more to record it
/// (bella `6b5c34c`, `pane_cache_tests`). Reduced and Off: no beat, so
/// only the clock's draws, at most one a second.
fn glow_steps_through_a_stream(cx: &mut TestAppContext, level: Level) {
    let (pg, dash) = daemon_page(cx, &format!("glow-{level:?}"), json!({"bash_timeout": "120"}));
    motion_level(cx, &pg.view, level);
    find(cx, pg.w, "bash_timeout");
    assert!(drawn(cx, pg.w, "field-bash_timeout = 120"), "the value in view");
    // The caret rests; nothing else moves.
    super::wait(cx, pg.w, &pg.view, 12_000);
    heard(cx, pg.w, &pg.view, vec![json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})]);
    settle(cx, pg.w, 8);
    dash.set("bash_timeout", json!("300"));
    pg.view.read_with(cx, |v, _| v.fx.glow_log.replace(Some(Vec::new())));
    changed(cx, &pg, |v| v.dash.config = Some(dash.snapshot()));
    let renders = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.fx.pane_renders.get());
    let uncached = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.fx.pane_uncached.get());
    let clock = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.fx.clock_alone.get());
    let (r0, u0, k0) = (renders(cx), uncached(cx), clock(cx));
    for k in 0..60 {
        // Both clocks on from the frame's (`test_kit`'s `wait`).
        super::wait(cx, pg.w, &pg.view, 20);
        heard(cx, pg.w, &pg.view, vec![json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": format!("word{k} ")}})]);
        settle(cx, pg.w, 2);
    }
    let log: Vec<f32> = pg.view.read_with(cx, |v, _| {
        let log = v.fx.glow_log.borrow();
        log.iter().flatten().filter(|(id, _)| id.as_ref() == "field-bash_timeout").map(|(_, k)| *k).collect()
    });
    let mut steps: Vec<f32> = Vec::new();
    for k in log {
        if steps.last().is_none_or(|l| (l - k).abs() > 1e-3) {
            steps.push(k);
        }
    }
    let want: &[f32] = match level {
        Level::Full => &[1., 2. / 3., 1. / 3., 0.],
        Level::Reduced => &[1., 0.],
        Level::Off => &[0.],
    };
    let close = steps.len() == want.len() && steps.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3);
    assert!(close, "{level:?}: the glow as painted, step by step: {steps:?}, not {want:?}");
    let (drew, broke, ticks) = (renders(cx) - r0, uncached(cx) - u0, clock(cx) - k0);
    assert!(ticks <= 2, "{level:?}: the clock's draws in the 1.2 s: {ticks}");
    assert!(level == Level::Full || broke <= ticks, "{level:?}: no beat, the cache broken by the clock's draws alone ({broke}, {ticks})");
    assert!(
        drew < want.len() as u64 + 1 + 2 * broke,
        "{level:?}: 60 stream events drew the pane {drew} times ({} steps, its cache broken {broke} times)",
        want.len() - 1
    );
    assert!(drawn(cx, pg.w, "field-bash_timeout = 300"), "{level:?}: the new value shown");
}

#[gpui_kit::test]
fn a_glow_steps_through_a_stream_full(cx: &mut TestAppContext) {
    glow_steps_through_a_stream(cx, Level::Full);
}

#[gpui_kit::test]
fn a_glow_steps_through_a_stream_reduced(cx: &mut TestAppContext) {
    glow_steps_through_a_stream(cx, Level::Reduced);
}

#[gpui_kit::test]
fn a_glow_steps_through_a_stream_off(cx: &mut TestAppContext) {
    glow_steps_through_a_stream(cx, Level::Off);
}

// ── its own pane's width and session ──────────────────────────────────

/// The THIS SESSION line Settings shows (its rows' head).
fn session_line(cx: &mut TestAppContext, pg: &Page) -> String {
    pg.view
        .read_with(cx, |v, _| {
            let b = v.settings.view.borrow();
            let s = b.as_ref().expect("Settings' view");
            s.inv.lines.iter().find(|l| l.contains("live values") || l.contains("no session open")).map(|l| l.to_string())
        })
        .expect("the session's line")
}

/// What each view's pane last laid out for: its width.
fn drew(cx: &mut TestAppContext, pg: &Page, kind: Kind) -> f32 {
    pg.view.read_with(cx, |v, cx| v.pane(kind).read(cx).drew)
}

/// The shared-width suspicion (Shady #118 round 2): Settings and Usage in
/// two panes of unequal width, a session in the third. Each view is laid
/// out for its own pane, whichever has the focus. Settings reads its own
/// pane's session: the focus elsewhere, it still shows it, and a change to
/// it draws Settings; a change to another pane's session doesn't.
#[gpui_kit::test]
fn each_view_is_its_own_panes(cx: &mut TestAppContext) {
    let (pg, [a, n, b]) = three(cx, "own-panes", Level::Reduced);
    land(cx, &pg);
    open_view(cx, &pg, Kind::Settings);
    // A session of its own on the right, then Usage over it.
    pg.view.update(cx, |v, cx| {
        v.focus_pane(b, KeysTo::Pane, cx);
    });
    settle(cx, pg.w, 8);
    pg.view.update(cx, |v, cx| {
        let other = crate::app::Open::Attach { session_id: crate::demo::FLAKY.into(), fallback: None, open: false };
        v.open_tab(other, crate::tabs::Place::Current);
        cx.notify();
    });
    settle(cx, pg.w, 8);
    open_view(cx, &pg, Kind::Usage);
    let live = |cx: &mut TestAppContext, id: PaneId| pg.view.read_with(cx, |v, _| v.panes.get(id).expect("a pane").live);
    assert!(live(cx, n) != live(cx, b), "the two views' panes on different sessions");
    let widths = |cx: &mut TestAppContext| [share(cx, &pg, n), share(cx, &pg, b)].map(|s| f32::from(s.size.width));
    let [wn, wb] = widths(cx);
    assert!((wn - wb).abs() > 100., "unequal panes: {wn}, {wb}");
    for (focus, what) in [(n, "Settings' pane focused"), (b, "Usage's pane focused"), (a, "the session's pane focused")] {
        pg.view.update(cx, |v, cx| {
            v.focus_pane(focus, KeysTo::Pane, cx);
            v.views_changed(cx);
        });
        settle(cx, pg.w, 8);
        assert_eq!([drew(cx, &pg, Kind::Settings), drew(cx, &pg, Kind::Usage)], widths(cx), "{what}: each view laid out for its pane");
    }
    // Settings' session, read with its own pane focused, then from others.
    pg.view.update(cx, |v, cx| v.focus_pane(n, KeysTo::Pane, cx));
    settle(cx, pg.w, 8);
    let own = session_line(cx, &pg);
    for focus in [b, a] {
        pg.view.update(cx, |v, cx| {
            v.focus_pane(focus, KeysTo::Pane, cx);
            v.views_changed(cx);
        });
        settle(cx, pg.w, 8);
        assert_eq!(session_line(cx, &pg), own, "the focus in pane {}: Settings shows its own pane's session", focus.index());
    }
    // The focus on Usage's pane: Settings' session changes, and Settings
    // draws it; the session behind Usage changes, and Settings doesn't draw.
    pg.view.update(cx, |v, cx| v.focus_pane(b, KeysTo::Pane, cx));
    settle(cx, pg.w, 8);
    let renders = |cx: &mut TestAppContext| pg.view.read_with(cx, |v, _| v.fx.pane_renders.get());
    let set_model = |cx: &mut TestAppContext, id: PaneId, model: &str| {
        let l = live(cx, id);
        pg.view.update(cx, |v, cx| {
            let stats = &mut v.model.lives[l].stats;
            let mut view = stats.view.clone().unwrap_or_default();
            view.model = model.into();
            stats.view = Some(view);
            cx.notify();
        });
        settle(cx, pg.w, 8);
    };
    let r0 = renders(cx);
    set_model(cx, n, "its-own-model");
    assert!(renders(cx) > r0, "Settings' session changed, the focus elsewhere: Settings draws");
    assert!(
        pg.view.read_with(cx, |v, _| {
            let b = v.settings.view.borrow();
            b.as_ref().is_some_and(|s| {
                s.inv.rows.iter().any(|r| r.id.scope == Scope::Session && r.key == "model" && r.shown.as_ref() == "its-own-model")
            })
        }),
        "and shows it"
    );
    let r1 = renders(cx);
    set_model(cx, b, "the-other-model");
    assert_eq!(renders(cx), r1, "another pane's session changed: Settings doesn't draw");
}
