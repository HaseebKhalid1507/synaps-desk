//! #62's split-pane motion tests (fix/split-motion-tails), through the
//! view (`AppView`) against a client on a real socket: the divider on the
//! window's pixels, a takeover's carry, a ride past its start, a panels'
//! flight's wraps, the drop targets. Moved out of `split_tests.rs`, which
//! is protected and stays as on main (Shady #62 r3 R3-2); its helpers
//! these tests use are copied here as they are there, but for the waits:
//! those are `test_waits`' (#74), shared with `split_tests`, never a copy
//! (Shady #62 r5 R5-1: a copy kept the busy channel's way past the
//! backstop that #74 closed). At the end, one restore test on the same
//! harness (fix/restored-panes-hang).

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Entity, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};
use synaps_client::{Client, ClientOptions, Endpoint, Event, Identity};

use crate::app::AppView;
use crate::test_waits;

pub(crate) const A: &str = "20261121-020000-aaaa";
pub(crate) const B: &str = "20261121-020000-bbbb";

pub(crate) struct Conn {
    pub(crate) r: BufReader<UnixStream>,
    pub(crate) w: UnixStream,
    /// The attach frame the daemon read on it (null before one).
    pub(crate) asked: Value,
}

impl Conn {
    pub(crate) fn send(&mut self, v: Value) {
        let _ = writeln!(self.w, "{v}");
    }
}

// ── `split_tests`' helpers, as they are there ───────────────────────────

/// `Hello` → `Welcome` (session A listed), an empty list for the control
/// connection, every `Attach` handed to the test.
fn start(name: &str) -> (PathBuf, mpsc::Receiver<Conn>) {
    start_listing(name, true)
}

/// [`start`]; `lists`: whether it answers `sessions` at all (never: the
/// test's own polls are the only lists, whenever an attach asks).
fn start_listing(name: &str, lists: bool) -> (PathBuf, mpsc::Receiver<Conn>) {
    let dir = std::env::temp_dir().join(format!("synaps-desktop-split-motion-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("d.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut c = Conn { w: stream.try_clone().unwrap(), r: BufReader::new(stream), asked: Value::Null };
                let mut line = String::new();
                if !c.r.read_line(&mut line).is_ok_and(|n| n > 0) {
                    return;
                }
                c.send(json!({"type": "welcome", "protocol_version": 3, "daemon_version": "0.0.0-fake", "pid": 1, "profile": null,
                    "sessions": [{"id": A, "model": "m", "lifecycle": "live"}, {"id": B, "model": "m", "lifecycle": "live"}],
                    "progressive_tool_disclosure": false, "generation": 1, "features": ["owned_sessions"]}));
                line.clear();
                while c.r.read_line(&mut line).is_ok_and(|n| n > 0) {
                    let f: Value = serde_json::from_str(&line).unwrap_or_default();
                    line.clear();
                    match f["type"].as_str() {
                        Some("sessions") if lists => c.send(json!({"type": "session_list", "sessions": []})),
                        Some("attach") => {
                            c.asked = f;
                            let _ = tx.send(c);
                            return;
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (path, rx)
}

/// [`open`] at `w`×`h`.
fn open_sized(cx: &mut TestAppContext, w: f32, h: f32) -> (AnyWindowHandle, Entity<AppView>) {
    let wv = cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        crate::fonts::register(cx);
        let (theme, raw, _, _) = crate::theme::resolve_theme(None, None, None, None, None);
        crate::theme::apply(crate::theme::Choice { theme, raw, accent: None, text: 16 }, cx);
        crate::app::bind_keys(cx);
        // The layout lands in one frame (split.md §10 at Reduced): what
        // these tests read is where the panes are; the motion tests pin Full.
        cx.set_global(crate::motion::Setting { level: Some(crate::motion::Level::Reduced), lock: None });
        crate::motion::Level::apply(cx);
        let bounds = Bounds { origin: Default::default(), size: size(px(w), px(h)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        crate::beat::open_window(options, cx, true, |window, cx| {
            cx.new(|cx| {
                let v = AppView::new(None, Some(crate::demo::events()), window, cx);
                v.fx.pin_clock();
                v
            })
        })
        .expect("a test window")
    });
    cx.run_until_parked();
    wv
}

/// `Attached` for `sid`, one pending confirm (`prompt`) if any.
pub(crate) fn attached(sid: &str, prompt: Option<u64>) -> Value {
    let prompts: Vec<Value> = prompt
        .map(|id| {
            json!({"id": id, "kind": "confirm", "title": "Confirm tool call",
            "prompt": "Extension: guard\nTool: edit\n\nMessage from guard:\nok\n\nAllow this tool call?"})
        })
        .into_iter()
        .collect();
    json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared",
        "meta": {"id": sid, "model": "m", "lifecycle": "live"},
        "conversation": conversation(), "pending_prompts": prompts})
}

/// A short conversation (a list with rows: a prompt's card is drawn as one).
fn conversation() -> Value {
    let messages = synaps_client::synthetic::history(4, 7);
    json!({"api_messages": messages, "messages_len": messages.len()})
}

fn key(cx: &mut TestAppContext, window: AnyWindowHandle, k: &str) {
    let keystroke = gpui_kit::Keystroke::parse_with_os(k, cx.update(|cx| cx.platform_info().os)).expect("a keystroke");
    let down = gpui_kit::PlatformInput::KeyDown(gpui_kit::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.update_window(window, |_, w, cx| {
        w.dispatch_event(down, cx);
    })
    .expect("the window");
    cx.run_until_parked();
    cx.update_window(window, |_, w, cx| {
        w.dispatch_event(gpui_kit::PlatformInput::KeyUp(gpui_kit::KeyUpEvent { keystroke }), cx);
    })
    .expect("the window");
    cx.run_until_parked();
    let _ = cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

/// A new press of `k`: the input clock past a repeat's `FoldKeys::PAIR`
/// first (`crate::app::next_press`: no frame, no wall time), then [`key`].
fn press(cx: &mut TestAppContext, window: AnyWindowHandle, k: &str) {
    crate::app::next_press();
    key(cx, window, k);
}

/// A frame drawn (its top runs what was deferred to it: the keys' move).
pub(crate) fn frame(cx: &mut TestAppContext, window: AnyWindowHandle) {
    cx.run_until_parked();
    let _ = cx.update_window(window, |_, window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
}

/// The user's part before an agent's first call (Shady #253 B1): the
/// lane starts watching (as Any's switch or an agent's first turn starts
/// it), a frame draws the watch, and the pointer moves once, outside the
/// window: its button known released, and no lease on any region. Until
/// the watch has seen the pointer, every admission is `busy: gesture`;
/// the boundary's own tests (`control_ui_tests`, `control_live_ui_tests`)
/// take that as it comes.
pub(crate) fn pointer_seen(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| v.lane_watch(cx));
    frame(cx, window);
    VisualTestContext::from_window(window, cx).simulate_mouse_move(gpui_kit::point(px(-8.), px(-8.)), None, gpui_kit::Modifiers::none());
    assert!(view.read_with(cx, |v, _| v.lane.watching && !v.lane.blind()), "the pointer seen");
}

/// One 144 Hz frame on the test's clock, drawn (`test_kit`'s
/// `fluid_frame`). Timer by timer, the clock at each one's deadline (#52:
/// `ui_tests`' `fluid_frame`).
fn frame_144(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>) {
    let dt = Duration::from_micros(6944);
    let (t0, at) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    let _end = cx.executor().timer(dt);
    loop {
        cx.dispatcher.advance_clock_to_next_timer();
        let t = cx.executor().now() - t0;
        view.read_with(cx, |v, _| v.fx.set_clock(at + t));
        cx.run_until_parked();
        if t >= dt {
            break;
        }
    }
    view.update(cx, |_, cx| cx.notify());
    cx.update_window(window, |_, w, cx| w.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// From now on, `shot` of the view at each frame drawn, in order (#60
/// L1: a [`frame_144`] can draw two frames, a motion timer's and its own,
/// so a step's view after it is not every frame's).
fn draws<T: 'static>(cx: &mut TestAppContext, view: &Entity<AppView>, shot: impl Fn(&AppView) -> T + 'static) -> Rc<RefCell<Vec<T>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    view.update(cx, |v, _| v.on_draw = Some(Rc::new(move |v: &AppView| l.borrow_mut().push(shot(v)))));
    log
}

/// A selector's bounds as drawn: left, top, width, height.
fn drawn(cx: &mut TestAppContext, window: AnyWindowHandle, sel: String) -> Option<[f32; 4]> {
    let b = VisualTestContext::from_window(window, cx).debug_bounds(sel.leak())?;
    Some([f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height)])
}

pub(crate) fn level(cx: &mut TestAppContext, l: crate::motion::Level) {
    cx.update(|cx| {
        cx.set_global(crate::motion::Setting { level: Some(l), lock: None });
        crate::motion::Level::apply(cx);
    });
}

/// The waits this module calls are `test_waits`' (Shady #62 r5 R5-1).
/// Its own tests take `until` and `recv` through a closed channel and a
/// busy one; this one takes `feed` through a view: a backlog past the
/// pump's batch is taken one batch a look, so each look draws and
/// checks (the copy it replaces drained the channel first, so a channel
/// that never emptied never let it look), and a closed channel fails at
/// once, named (the copy spun to its deadline).
#[gpui_kit::test]
fn the_feed_this_module_waits_with_looks_a_batch_at_a_time_and_fails_at_once_when_closed(cx: &mut TestAppContext) {
    let (window, view) = open_sized(cx, 1280., 800.);
    let (tx, rx) = async_channel::unbounded::<Event>();
    let backlog = 2 * crate::model::MAX_BATCH + 5;
    for _ in 0..backlog {
        tx.try_send(Event::Status(synaps_client::Status::Connecting)).expect("queued");
    }
    test_waits::feed(cx, window, &view, &rx, "its first look", |_| true);
    assert_eq!(rx.len(), backlog - crate::model::MAX_BATCH, "one look, one batch");
    drop(tx);
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        test_waits::feed(cx, window, &view, &rx, "an event that never comes", |_| false);
    }));
    let said = failed.expect_err("a closed channel fails").downcast::<String>().map(|s| *s).unwrap_or_default();
    assert!(said.contains("the client closed before an event that never comes"), "{said}");
    assert!(rx.is_empty(), "the backlog applied before it failed");
}

// ── fix/split-motion-tails ──────────────────────────────────────────────

/// `split_tests`' `on_a` in a window `w` × `h`.
#[allow(clippy::type_complexity)]
pub(crate) fn on_a_at(
    cx: &mut TestAppContext,
    name: &str,
    size: (f32, f32),
) -> (AnyWindowHandle, Entity<AppView>, Client, Conn, mpsc::Receiver<Conn>, async_channel::Receiver<Event>) {
    on_a_listing(cx, name, size, true)
}

/// [`on_a_at`]; `lists`: [`start_listing`]'s.
#[allow(clippy::type_complexity)]
pub(crate) fn on_a_listing(
    cx: &mut TestAppContext,
    name: &str,
    (w, h): (f32, f32),
    lists: bool,
) -> (AnyWindowHandle, Entity<AppView>, Client, Conn, mpsc::Receiver<Conn>, async_channel::Receiver<Event>) {
    let (window, view) = open_sized(cx, w, h);
    let (path, attaches) = start_listing(name, lists);
    let (client, events) = Client::spawn(ClientOptions::new(Endpoint::Socket(path), Identity::desktop())).expect("a client thread");
    test_waits::until(&events, "connected", |e| matches!(e, Event::Status(synaps_client::Status::Connected { .. })));
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        v.client = Some(client.clone());
        v.model.tabs.open(A, "a", crate::tabs::Place::Current);
        v.reconcile(None);
        cx.notify();
    });
    let mut a = test_waits::recv(&attaches).expect("A's attach at the daemon");
    a.send(attached(A, None));
    test_waits::feed(cx, window, &view, &events, "A attached", |v| v.model.lives[v.panes.cur.live].is_active(A));
    (window, view, client, a, attaches, events)
}

/// The first vertical divider's x in the window, and the frame's instant,
/// as a frame drew it (`AppView::rects_drawn`: the centre's left and the
/// first pane's box; its right edge is the rule's left).
fn divider_drawn(v: &AppView) -> (Instant, Option<f32>) {
    let drawn = v.rects_drawn.borrow();
    let (o, rects) = &*drawn;
    (v.fx.now(), rects.first().map(|(_, r)| o.0 + r.x + r.w))
}

/// Each draw's instant and its first divider's x ([`divider_drawn`]).
type DividerDraws = Rc<RefCell<Vec<(Instant, Option<f32>)>>>;

/// Each draw's divider from `at` on, one per frame instant (a step can
/// draw twice at one instant: #60 L1), the frames with none dropped.
fn divider_path(seen: &DividerDraws, at: usize) -> Vec<(Instant, f32)> {
    let mut out: Vec<(Instant, f32)> = Vec::new();
    for &(t, x) in &seen.borrow()[at..] {
        let Some(x) = x else { continue };
        match out.last_mut() {
            Some(last) if last.0 == t => last.1 = x,
            _ => out.push((t, x)),
        }
    }
    out
}

/// The divider's wobble on the 2-panel settle (#59's note, #54's
/// neighbour): two panes, the rail wide and the right panel yielded to
/// them. The rail folds and the right panel comes back, then the rail
/// unfolds and the right panel yields again: both panels fly, the layout
/// rides neither (the panes are the tree in the centre each frame). Draw
/// by draw (#61's hook) the divider's x in the window moves one way only.
/// On two springs of their own the panels stepped their half-pixels on
/// alternate frames in the tail, so the centre's width (1920 − MARK − both)
/// went 1407.5 / 1408 / 1407.5 and the divider back half a pixel, four
/// times; the yielding panel is now drawn off the causing panel's progress
/// ([`crate::chrome::Tie`]). And at other widths, scales and shares (Shady
/// #62 M2): at 1500 px, 2×, 480/240, the panes rounded from the centre's
/// own edge put the divider at 971.5 then 971 (rail 476.5 → 477, the first
/// pane 495 → 494); they are rounded on the window's pixels now
/// ([`crate::split::Node::rects_in`]). Each flight starts from a frame
/// at rest and lands ([`landing`]) where the same fold or unfold at Off
/// draws the divider (Shady #62 r6 R6-2).
#[gpui_kit::test]
fn the_divider_moves_one_way_through_a_two_panel_settle(cx: &mut TestAppContext) {
    let mut fails = Vec::new();
    // The window, its scale, the panels' widths, the first pane's share.
    let cases = [
        (1920., 2., 480, 520, 0.5),
        (1500., 2., 480, 240, 0.5),
        (1500., 1.25, 400, 300, 0.5),
        (1700., 1.5, 480, 240, 0.38),
        (1920., 2., 300, 520, 0.62),
    ];
    for (n, (w, s, rail, right, share)) in cases.into_iter().enumerate() {
        let what = format!("{w} px at {s}×, rail {rail}, right {right}, share {share}");
        let (window, view, client, _a, _attaches, _events) = on_a_at(cx, &format!("settle-{n}"), (w, 1080.));
        VisualTestContext::from_window(window, cx).simulate_scale_factor_change(s);
        view.update(cx, |v, cx| {
            let mut p = v.panels;
            (p.rail_width, p.right_width) = (Some(rail), Some(right));
            v.panels = p;
            cx.notify();
        });
        frame(cx, window);
        key(cx, window, "ctrl-\\");
        for _ in 0..10 {
            frame(cx, window);
        }
        view.update(cx, |v, cx| {
            if let crate::split::Node::Split { ratios, .. } = &mut v.panes.tree {
                *ratios = vec![share, 1. - share];
            }
            v.panes.drawn = v.panes.tree.clone();
            cx.notify();
        });
        frame(cx, window);
        assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 2, "{what}: two panes");
        level(cx, crate::motion::Level::Full);
        // Each draw's divider and whether a flight was under way.
        let seen = draws(cx, &view, |v: &AppView| (divider_drawn(v), flying(v)));
        let path = |at: usize| -> Vec<(Instant, f32)> {
            let from: DividerDraws = Rc::new(RefCell::new(seen.borrow()[at..].iter().map(|d| d.0).collect()));
            divider_path(&from, 0)
        };
        let mut landed = Vec::new();
        for motion in ["fold", "unfold"] {
            // The frame before the flight, drawn at rest (Shady #62 r6 R6-2).
            frame_144(cx, window, &view);
            let before = seen.borrow().len() - 1;
            if seen.borrow()[before].1 {
                fails.push(format!("{what}, {motion}: the frame before was still moving"));
            }
            view.update(cx, |v, cx| v.toggle_panel(true, cx));
            let steps = settle(cx, window, &view, &seen, |d| d.1);
            let steps: Vec<usize> = steps.iter().map(|s| s - before).collect();
            fails.extend(landing(&format!("{what}, {motion}"), &seen.borrow()[before..], &steps, |d| d.1));
            let xs: Vec<f32> = path(before + 1).into_iter().map(|(_, x)| x).collect();
            assert!(xs.len() > 10 && xs[0] != xs[xs.len() - 1], "{what}, {motion}: the divider moved: {xs:?}");
            let dir = (xs[xs.len() - 1] - xs[0]).signum();
            for (i, d) in xs.windows(2).enumerate() {
                if (d[1] - d[0]) * dir < -0.01 {
                    fails.push(format!("{what}, {motion}, draw {}: the divider went back, {} -> {}", i + 1, d[0], d[1]));
                }
            }
            landed.push(xs[xs.len() - 1]);
        }
        // What the hook read is what was drawn: the rule's place, within
        // the device pixel GPUI snaps it to.
        let last = path(0).last().map(|p| p.1).expect("a divider drawn");
        let rule = drawn(cx, window, "pane-divider Row".into()).map(|b| b[0]).expect("the rule drawn");
        assert!((rule - last).abs() <= 1. / s + 0.01, "{what}: the rule at {rule}, the hook read {last}");
        // Where each landed is where it rests (Shady #62 r6 R6-2): the same
        // fold and unfold at Off, the panels and the panes there at once.
        level(cx, crate::motion::Level::Off);
        for (motion, x) in ["fold", "unfold"].into_iter().zip(landed) {
            view.update(cx, |v, cx| v.toggle_panel(true, cx));
            for _ in 0..3 {
                frame_144(cx, window, &view);
            }
            let at_rest = path(0).last().map(|p| p.1).expect("a divider drawn");
            eprintln!("SETTLE {what}, {motion}: landed at {x}, at rest (Off) {at_rest}");
            if (at_rest - x).abs() > 0.01 {
                fails.push(format!("{what}, {motion}: the divider landed at {x}, at rest it is at {at_rest}"));
            }
        }
        view.update(cx, |v, _| v.on_draw = None);
        view.update(cx, |v, _| v.client = None);
        let _ = client.shutdown();
    }
    assert!(fails.is_empty(), "{fails:#?}");
}

/// A layout flight taken over mid-flight turns with its velocity (the
/// panels' rule, `PanelFx::fly`: fluid.md §2.1). Ctrl+\, and 10 frames
/// into its flight Ctrl+W on the new pane: at 2560 (nothing yields: the
/// split on its own spring) and at 1920 (the right panel yields to it and
/// the split rides it; the close turns it back). The divider was moving
/// left at speed; Ctrl+W comes between two frames, as a hand's does, and
/// the close's own frame still moves it left at least half as fast (from
/// rest it turned at once: the close started a spring of its own at 0;
/// and the film's close (1920, the right panel folded: nothing yields)
/// drew the layout as the frame before, 0 px, a 14 ms hold: the carried
/// spring started at the close's frame, not at the frame that drew where
/// it starts), then turns once and goes right to the end, one pane left.
/// Every draw is read (#61's hook). Off: the close lands in its frame, as
/// before.
#[gpui_kit::test]
fn a_close_mid_split_turns_with_the_splits_velocity(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "panes-carry", (2560., 1080.));
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_width, p.right_width) = (Some(crate::theme::RAIL_WIDTHS.1), Some(crate::theme::RIGHT_WIDTHS.1));
        v.panels = p;
        cx.notify();
    });
    level(cx, crate::motion::Level::Full);
    let mut fails = Vec::new();
    for (what, w, yields) in [("its own spring", 2560., false), ("riding the right panel", 1920., true)] {
        VisualTestContext::from_window(window, cx).simulate_resize(size(px(w), px(1080.)));
        for _ in 0..3 {
            frame(cx, window);
        }
        // Every draw (#61's hook: Shady #62 r1, a step can draw twice).
        let seen = draws(cx, &view, divider_drawn);
        key(cx, window, "ctrl-\\");
        for _ in 0..10 {
            frame_144(cx, window, &view);
        }
        let (flying, yielded) = view.read_with(cx, |v, _| (v.panes.flight.is_some(), v.pane_yield.is_some_and(|y| y.1)));
        assert!(flying, "{what}: the split still in the air");
        assert_eq!(yielded, yields, "{what}: the right panel's yield");
        let k = divider_path(&seen, 0).len();
        // Ctrl+W between two frames, as a hand's comes: its frame is the
        // next one (a frame on), the first drawn after it.
        let at = view.read_with(cx, |v, _| v.fx.clock());
        view.read_with(cx, |v, _| v.fx.set_clock(at + Duration::from_micros(6944)));
        press(cx, window, "ctrl-w");
        let mut frames = 0;
        while view.read_with(cx, |v, _| v.panes.flight.is_some() || v.panel_fx.moving()) {
            frame_144(cx, window, &view);
            frames += 1;
            assert!(frames < 300, "{what}: the close never landed");
        }
        view.update(cx, |v, _| v.on_draw = None);
        let xs: Vec<f32> = divider_path(&seen, 0).into_iter().map(|(_, x)| x).collect();
        eprintln!("CARRY {what}: {k} frames of the split, then the close: {xs:?}");
        assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 1, "{what}: one pane left");
        let steps: Vec<f32> = xs.windows(2).map(|w| w[1] - w[0]).collect();
        let (before, after) = (steps[k - 2], steps[k - 1]);
        assert!(before < -4., "{what}: the split's divider moving left at speed: {before} px a frame");
        if !(after < 0. && after <= before * 0.5) {
            fails.push(format!("{what}: the close's own frame moved {after} px after {before} (at least half as fast, still left)"));
        }
        // One turn: left while it carries on, then right to the end.
        match steps[k - 1..].iter().position(|&s| s > 0.) {
            Some(turn) if steps[k - 1 + turn..].iter().all(|&s| s >= 0.) => {}
            _ => fails.push(format!("{what}: not one turn, then right to the end: {:?}", &steps[k - 1..])),
        }
    }
    assert!(fails.is_empty(), "{fails:#?}");
    // Off: a split and its close land each in its frame.
    level(cx, crate::motion::Level::Off);
    key(cx, window, "ctrl-\\");
    frame(cx, window);
    press(cx, window, "ctrl-w");
    frame(cx, window);
    assert_eq!(view.read_with(cx, |v, _| (v.panes.len(), v.panes.flight.is_some())), (1, false), "Off: landed in its frame");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

// ── #62 round 3 (Shady #62 r1: M1, M3, M4, draw by draw) ────────────────

/// One frame `dt` after the last on the test's clock, drawn: [`frame_144`]
/// at any rate (60 Hz; a late frame).
fn frame_dt(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>, dt: Duration) {
    let (t0, at) = (cx.executor().now(), view.read_with(cx, |v, _| v.fx.clock()));
    let _end = cx.executor().timer(dt);
    loop {
        cx.dispatcher.advance_clock_to_next_timer();
        let t = cx.executor().now() - t0;
        view.read_with(cx, |v, _| v.fx.set_clock(at + t));
        cx.run_until_parked();
        if t >= dt {
            break;
        }
    }
    view.update(cx, |_, cx| cx.notify());
    cx.update_window(window, |_, w, cx| w.simulate_next_frame(cx)).expect("the window");
    cx.run_until_parked();
}

/// The panels at their widest (480 / 520), the layout's moves at Full.
fn wide_panels(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_width, p.right_width) = (Some(crate::theme::RAIL_WIDTHS.1), Some(crate::theme::RIGHT_WIDTHS.1));
        v.panels = p;
        cx.notify();
    });
    frame(cx, window);
    level(cx, crate::motion::Level::Full);
}

/// Shady #62 M1: a close 1, 2 or 3 frames into a split the right panel
/// yields to (Ctrl+\ at 1920; the layout riding it, #51). The panel
/// turns back with its velocity a few px past where it was, and the
/// layout rides it on: draw by draw, the divider moves while the panel
/// does (the ride's progress held at −1 kept it still: the panel 12, then
/// 22 px on), and it turns once. A new pane on the left, and an overshoot
/// many times the way back: `split::tests::a_ride_past_its_start_keeps_every_pane_in_its_room`.
#[gpui_kit::test]
fn an_early_close_mid_ride_moves_with_its_panel(cx: &mut TestAppContext) {
    let mut fails = Vec::new();
    for k in 1..=3 {
        let what = format!("a split closed {k} frame(s) in");
        let (window, view, client, _a, _attaches, _events) = on_a_at(cx, &format!("early-{k}"), (1920., 1080.));
        wide_panels(cx, window, &view);
        let seen = draws(cx, &view, |v| {
            let (t, x) = divider_drawn(v);
            (t, x, v.panel_fx.sides[1].shown)
        });
        key(cx, window, "ctrl-\\");
        for _ in 0..k {
            frame_144(cx, window, &view);
        }
        let rides = view.read_with(cx, |v, _| v.panes.flight.as_ref().is_some_and(|f| f.ride.is_some()));
        assert!(rides, "{what}: the layout rides the right panel");
        let at = view.read_with(cx, |v, _| v.fx.clock());
        view.read_with(cx, |v, _| v.fx.set_clock(at + Duration::from_micros(6944)));
        key(cx, window, "ctrl-w");
        let mut frames = 0;
        while view.read_with(cx, |v, _| v.panes.flight.is_some() || v.panel_fx.moving()) {
            frame_144(cx, window, &view);
            frames += 1;
            assert!(frames < 300, "{what}: the close never landed");
        }
        view.update(cx, |v, _| v.on_draw = None);
        assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 1, "{what}: one pane left");
        // Frame by frame (one per instant): the divider, the panel.
        let mut path: Vec<(Instant, f32, f32)> = Vec::new();
        for &(t, x, p) in seen.borrow().iter() {
            let Some(x) = x else { continue };
            match path.last_mut() {
                Some(l) if l.0 == t => (l.1, l.2) = (x, p),
                _ => path.push((t, x, p)),
            }
        }
        // The ride moves the divider in proportion to the panel (its
        // ratio over the split's frames): held while the panel went
        // far enough to move it 1.5 px or more, it stood still.
        let k1 = (k + 1).min(path.len() - 1);
        let ratio = ((path[k1].1 - path[0].1) / (path[k1].2 - path[0].2)).abs();
        let mut i = 0;
        while i + 1 < path.len() {
            let mut j = i;
            while j + 1 < path.len() && path[j + 1].1 == path[i].1 {
                j += 1;
            }
            let swept = path[i..=j].windows(2).map(|w| (w[1].2 - w[0].2).abs()).sum::<f32>();
            if j > i && swept * ratio >= 1.5 {
                fails.push(format!(
                    "{what}: the divider held at {} for {} frames while the panel moved {swept} px (ratio {ratio:.2})",
                    path[i].1,
                    j - i
                ));
                break;
            }
            i = j + 1;
        }
        let steps: Vec<f32> = path.windows(2).map(|w| w[1].1 - w[0].1).filter(|d| *d != 0.).collect();
        let turns = steps.windows(2).filter(|w| w[0].signum() != w[1].signum()).count();
        if turns != 1 {
            fails.push(format!("{what}: the divider turned {turns} times: {steps:?}"));
        }
        eprintln!("EARLY {what}: {:?}", path.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>());
        view.update(cx, |v, _| v.client = None);
        let _ = client.shutdown();
    }
    assert!(fails.is_empty(), "{fails:#?}");
}

/// Shady #62 M3: a flight taken over starts from one frame, the last one
/// drawn: its position, its velocity and its instant. Ctrl+\ at 2560
/// (nothing yields: the split on its own spring), 10 frames at 144 Hz, 5
/// at 60 Hz, or 10 at 144 Hz and then 33 ms of nothing; then Ctrl+W. The close's
/// spring starts at that frame's instant with the split's velocity there,
/// carried (`Flight::carried`), not with its velocity a frame (or a wait)
/// later, planted a frame back.
#[gpui_kit::test]
fn a_takeover_starts_from_its_last_frames_position_velocity_and_instant(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "panes-m3", (2560., 1080.));
    wide_panels(cx, window, &view);
    let mut fails = Vec::new();
    for (what, dt, n, wait) in [("144 Hz", 6944, 10, 0), ("60 Hz", 16_667, 5, 0), ("144 Hz, then 33 ms", 6944, 10, 33_000)] {
        let dt = Duration::from_micros(dt);
        key(cx, window, "ctrl-\\");
        for _ in 0..n {
            frame_dt(cx, window, &view, dt);
        }
        let (drawn_at, v_old, old) = view.read_with(cx, |v, _| {
            let f = v.panes.flight.as_ref().expect("the split in the air");
            assert!(f.ride.is_none(), "{what}: on its own spring");
            let at = v.panes.drawn_at.expect("drawn");
            let v_old = v.fx.spring_velocity_at(crate::app::PANE_FLIGHT, at).expect("moving");
            (at, v_old, (f.from.clone(), f.to.clone(), f.travel))
        });
        let t = view.read_with(cx, |v, _| v.fx.clock());
        view.read_with(cx, |v, _| v.fx.set_clock(t + Duration::from_micros(wait) + dt / 2));
        press(cx, window, "ctrl-w");
        frame_dt(cx, window, &view, dt);
        let (v_new, want) = view.read_with(cx, |v, _| {
            let f = v.panes.flight.as_ref().expect("the close in the air");
            let (o, (w, h)) = (v.centre_at.get(), v.centre.get());
            let area = crate::split::Rect { x: o.0, y: o.1, w, h };
            (v.fx.spring_velocity_at(crate::app::PANE_FLIGHT, drawn_at), f.carried(&old, v_old, area))
        });
        eprintln!("M3 {what}: the split at {v_old} px/s; the close starts at {v_new:?}, carried {want}");
        match v_new {
            Some(v) if want.abs() > 1. && (v - want).abs() <= 1e-3 * want.abs() => {}
            _ => fails.push(format!("{what}: the close's spring at the last frame's instant {v_new:?}, carried from it {want}")),
        }
        let mut frames = 0;
        while view.read_with(cx, |v, _| v.panes.flight.is_some()) {
            frame_144(cx, window, &view);
            frames += 1;
            assert!(frames < 300, "{what}: never landed");
        }
        assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 1, "{what}: one pane again");
    }
    assert!(fails.is_empty(), "{fails:#?}");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// Shady #62 M4: a takeover mid-ride that changes no yield rides on.
/// Ctrl+\ at 1920 (the right panel yields to it, the layout rides the
/// panel), 10 frames in Ctrl+Shift+\ in the new pane: no yield changes,
/// and the split down rides the same flight on from where it was drawn
/// (it flew on its own spring from rest: the divider stopped while the
/// panel went on). Draw by draw (#61's hook) the vertical divider stays on
/// the ride's line, its x by the centre's width as drawn, to the end:
/// position and velocity go on as they were.
#[gpui_kit::test]
fn a_split_down_mid_ride_rides_on(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "panes-m4", (1920., 1080.));
    wide_panels(cx, window, &view);
    // Each draw: its instant, the vertical divider's x in the window and
    // the centre's width (where the panes end).
    let seen = draws(cx, &view, |v| {
        let (t, x) = divider_drawn(v);
        let w = v.rects_drawn.borrow().1.iter().map(|(_, r)| r.x + r.w).fold(0., f32::max);
        (t, x, w)
    });
    type Draws = Rc<RefCell<Vec<(Instant, Option<f32>, f32)>>>;
    let path = |seen: &Draws| {
        let mut out: Vec<(Instant, f32, f32)> = Vec::new();
        for &(t, x, w) in seen.borrow().iter() {
            let Some(x) = x else { continue };
            match out.last_mut() {
                Some(l) if l.0 == t => (l.1, l.2) = (x, w),
                _ => out.push((t, x, w)),
            }
        }
        out
    };
    key(cx, window, "ctrl-\\");
    for _ in 0..10 {
        frame_144(cx, window, &view);
    }
    let riding = view.read_with(cx, |v, _| v.panes.flight.as_ref().is_some_and(|f| f.ride.is_some()));
    assert!(riding, "the split rides the right panel");
    let before = path(&seen);
    let k = before.len();
    assert!(k >= 5, "the split drawn: {before:?}");
    let t = view.read_with(cx, |v, _| v.fx.clock());
    view.read_with(cx, |v, _| v.fx.set_clock(t + Duration::from_micros(3472)));
    key(cx, window, "ctrl-shift-\\");
    frame_144(cx, window, &view);
    let (rides, yields) = view.read_with(cx, |v, _| {
        let f = v.panes.flight.as_ref().expect("the split down in the air");
        (f.ride.is_some(), v.pane_yield.map(|y| (y.0, y.1)))
    });
    assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 3, "three panes");
    assert_eq!(yields, Some((false, true)), "the right panel still yielded, the rail not");
    assert!(rides, "the split down rides on: no yield changed and the panel still flies");
    let mut frames = 0;
    while view.read_with(cx, |v, _| v.panes.flight.is_some() || v.panel_fx.moving()) {
        frame_144(cx, window, &view);
        frames += 1;
        assert!(frames < 300, "never landed");
    }
    view.update(cx, |v, _| v.on_draw = None);
    let all = path(&seen);
    eprintln!("M4 (x, w): {:?}", all.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>());
    // The ride's slope (x by the centre's width), from its first draw
    // that moved to its last before the takeover.
    let first = before.iter().find(|p| (p.2 - before[0].2).abs() >= 1.).expect("the centre widening");
    let last = before[k - 1];
    assert!(last.2 - first.2 >= 20., "the ride well under way: {first:?} .. {last:?}");
    let slope = (last.1 - first.1) / (last.2 - first.2);
    assert!(slope < -0.2, "the vertical divider going left as the centre widens: {slope}");
    // Where it lands: the tree's, in the centre as drawn last.
    let end = *all.last().expect("drawn");
    let tree_x = view.read_with(cx, |v, _| {
        let (o, (w, h)) = (v.centre_at.get(), v.centre.get());
        let r = v.panes.tree.rects(crate::split::Rect { x: 0., y: 0., w, h })[0].1;
        o.0 + r.x + r.w
    });
    assert!((end.1 - tree_x).abs() <= 1., "it lands at the tree's: {} vs {tree_x}", end.1);
    assert!(end.2 - last.2 >= 20., "the panel still had a way to go: {last:?} .. {end:?}");
    // From the takeover to the end, on one line (x by the width) ...
    let after = (end.1 - last.1) / (end.2 - last.2);
    let mut fails = Vec::new();
    for p in &all[k..] {
        let want = last.1 + after * (p.2 - last.2);
        if (p.1 - want).abs() > 1.5 {
            fails.push(format!("x {} at w {} (the line: {want:.1})", p.1, p.2));
        }
    }
    assert!(fails.is_empty(), "after the takeover the divider leaves its line: {fails:?}");
    // ... the ride's: at the speed the centre moves, as before.
    assert!((after - slope).abs() <= 0.02, "the split down's slope {after} vs the ride's {slope}");
    assert!(all[k].1 <= last.1, "the split down's own frame still goes left: {} after {}", all[k].1, last.1);
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

// ── #62 round 4 (Shady #62 r3: R3-1, R3-3) ──────────────────────────────

/// Shady #62 r3 R3-1: a panels' flight from a fractional origin rewraps
/// each pane once. At 1280 px, 125 %, rail 247 and right 240, two equal
/// panes: the right panel yields to them. The rail folds and the right
/// panel comes back on its tie: the centre only widens (1000.8 at 279.2
/// to 1008 at 32). Each column rewraps once, for its landed box, in the
/// flight's first frame (widening, revealed: `crate::turns::Reveal`). The
/// frozen centre was laid out at the landing's origin, where the same
/// width is a fraction wider a pane (the panes are rounded on the window's
/// pixels): pane 0 went 467 → 468 at the start and → 472 as they landed.
/// Then the rail unfolds (the centre narrows): one rewrap, in the flight's
/// first frame.
/// Every draw (#61's hook), from the frame before each flight, at rest;
/// each lands ([`landing`]) on the columns the same fold or unfold draws
/// at Off (Shady #62 r6 R6-2).
#[gpui_kit::test]
fn a_panels_flight_from_a_fractional_origin_rewraps_each_pane_once(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "wrap-origin", (1280., 1080.));
    VisualTestContext::from_window(window, cx).simulate_scale_factor_change(1.25);
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_width, p.right_width) = (Some(247), Some(240));
        v.panels = p;
        cx.notify();
    });
    frame(cx, window);
    key(cx, window, "ctrl-\\");
    for _ in 0..10 {
        frame(cx, window);
    }
    let order = view.read_with(cx, |v, _| v.reading_order());
    assert_eq!(order.len(), 2, "two panes");
    assert_eq!(view.read_with(cx, |v, _| v.pane_yield.map(|y| y.1)), Some(true), "the right panel yielded to them");
    level(cx, crate::motion::Level::Full);
    let ids = order.clone();
    // Each draw: whether the panels fly, each pane's column, whether a
    // flight (theirs or the layout's) was under way.
    let seen = draws(cx, &view, move |v: &AppView| {
        let cols: Vec<f32> = ids.iter().map(|id| v.panes.get(*id).map_or(f32::NAN, |p| p.layout.column)).collect();
        (v.panel_fx.moving(), cols, flying(v))
    });
    let mut fails = Vec::new();
    let mut landed = Vec::new();
    for (motion, widens) in [("fold", true), ("unfold", false)] {
        // The frame before the flight, drawn at rest (Shady #62 r6 R6-2).
        frame_144(cx, window, &view);
        let at = seen.borrow().len() - 1;
        view.update(cx, |v, cx| v.toggle_panel(true, cx));
        let steps = settle(cx, window, &view, &seen, |d| d.2);
        let got: Vec<(bool, Vec<f32>, bool)> = seen.borrow()[at..].to_vec();
        if got[0].2 {
            fails.push(format!("{motion}: the frame before the flight was still moving"));
        }
        let steps: Vec<usize> = steps.iter().map(|s| s - at).collect();
        fails.extend(landing(motion, &got, &steps, |d| d.2));
        assert!(got.iter().any(|d| d.0), "{motion}: the panels flew");
        landed.push(got[got.len() - 1].1.clone());
        for (i, id) in order.iter().enumerate() {
            let path: Vec<(bool, f32)> = got.iter().map(|(moving, cols, _)| (*moving, cols[i])).collect();
            let (before, landed) = (path[0].1, path[path.len() - 1].1);
            eprintln!("WRAP {motion}, pane {i} ({id:?}): {path:?}");
            let mut columns: Vec<f32> = path.iter().map(|p| p.1).collect();
            columns.dedup();
            if columns.len() > 2 {
                fails.push(format!("{motion}: pane {i}'s column rewrapped more than once: {columns:?}"));
            }
            if landed != before && (landed > before) != widens {
                fails.push(format!("{motion}: pane {i}'s column went {before} -> {landed}"));
            }
            // Either way, the landed one from the flight's first frame
            // (widening, revealed: `crate::turns::Reveal`).
            let held = landed;
            if let Some(&(_, c)) = path.iter().find(|&&(moving, c)| moving && c != held) {
                fails.push(format!("{motion}: pane {i}'s column {c} in the flight (the frame before {before}, landed {landed})"));
            }
        }
    }
    // Where each landed is where it rests (Shady #62 r6 R6-2): the same
    // fold and unfold at Off, the panels and the panes there at once.
    level(cx, crate::motion::Level::Off);
    for (motion, cols) in ["fold", "unfold"].into_iter().zip(landed) {
        view.update(cx, |v, cx| v.toggle_panel(true, cx));
        for _ in 0..3 {
            frame_144(cx, window, &view);
        }
        let at_rest = seen.borrow().last().map(|d| d.1.clone()).expect("a draw");
        eprintln!("WRAP {motion}: landed on {cols:?}, at rest (Off) {at_rest:?}");
        if at_rest != cols {
            fails.push(format!("{motion}: the columns landed on {cols:?}, at rest they are {at_rest:?}"));
        }
    }
    view.update(cx, |v, _| v.on_draw = None);
    assert!(fails.is_empty(), "{fails:#?}");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// Shady #62 r3 R3-3: the drop targets are the panes as drawn, on the
/// window's pixels. At rest at 1280 px, 125 %, rail 221 (drawn 220.8) and
/// the right panel yielded, two equal panes: each pane's drop body has its
/// drawn box's left and width (rounded from the centre's own edge, the
/// first pane's ended at 733.8 in the window, drawn at 734).
#[gpui_kit::test]
fn the_drop_targets_are_the_panes_as_drawn_at_a_fractional_origin(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "drop-origin", (1280., 1080.));
    VisualTestContext::from_window(window, cx).simulate_scale_factor_change(1.25);
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_width, p.right_width) = (Some(221), Some(240));
        v.panels = p;
        cx.notify();
    });
    frame(cx, window);
    key(cx, window, "ctrl-\\");
    for _ in 0..10 {
        frame(cx, window);
    }
    let (bodies, (origin, rects)) = view.read_with(cx, |v, _| (v.drop_bodies(), v.rects_drawn.borrow().clone()));
    assert_eq!(rects.len(), 2, "two panes drawn");
    assert!(origin.0.fract().abs() > 0.01, "the centre at a fractional left: {origin:?}");
    for (id, r) in &rects {
        let b = bodies.iter().find(|(i, _)| i == id).map(|(_, b)| *b).expect("a drop body for each pane");
        assert!(
            (b.x - r.x).abs() < 0.01 && (b.w - r.w).abs() < 0.01,
            "pane {id:?}: its drop body {b:?}, drawn {r:?} (the centre at {origin:?})"
        );
    }
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

// ── #62 rounds 5 and 6 (Shady #62 r4 R4-1; r5 R5-2, R5-3) ───────────────

/// An action in a row of [`every_flight_rewraps_each_pane_at_most_once`].
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Ctrl-\ on the focused pane.
    Split,
    Equalise,
    /// The rightmost pane closes.
    CloseLast,
    /// The rail folds or unfolds.
    Rail,
}

fn take_step(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>, step: Step) {
    match step {
        Step::Split => key(cx, window, "ctrl-\\"),
        Step::Equalise => {
            cx.update_window(window, |_, w, cx| view.update(cx, |v, cx| v.app_act(crate::palette::AppAct::Equalise, w, cx)))
                .expect("the window");
        }
        Step::CloseLast => view.update(cx, |v, cx| {
            let last = *v.reading_order().last().expect("a pane");
            v.in_pane(last, |v| v.close_pane());
            cx.notify();
        }),
        Step::Rail => view.update(cx, |v, cx| v.toggle_panel(true, cx)),
    }
}

/// What a row lands on (Shady #62 r5 R5-2: its landing is checked, never
/// its last frame taken for one): its panes, an equalised tree, the
/// rail folded or open (`None`: either).
#[derive(Clone, Copy, Debug)]
struct Lands {
    panes: usize,
    equal: bool,
    rail_folded: Option<bool>,
}

/// One draw (#61's hook, every frame drawn): the layout's flight, by its
/// target (`None`: none), whether a panel flies, each pane's column.
#[derive(Clone, Debug)]
struct Draw<P> {
    flight: Option<String>,
    panels: bool,
    cols: Vec<(P, f32)>,
}

impl<P> Draw<P> {
    fn moving(&self) -> bool {
        self.flight.is_some() || self.panels
    }
}

/// The 144 Hz steps a flight has to land in, and the quiet steps after
/// it ([`quiet_steps`]) that count as landed.
const CAP: usize = 400;
const RESTING: usize = 5;

/// Whether `v` has a flight under way: the layout's or a panel's.
fn flying(v: &AppView) -> bool {
    v.panes.flight.is_some() || v.panel_fx.moving()
}

/// The 144 Hz steps after an action, up to [`CAP`], until the last
/// [`RESTING`] are quiet ([`quiet_steps`]) and the view rests: each
/// step's first draw in `seen` (`moving`: a draw's flight).
fn settle<T>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AppView>,
    seen: &Rc<RefCell<Vec<T>>>,
    moving: impl Fn(&T) -> bool,
) -> Vec<usize> {
    let mut steps = Vec::new();
    for _ in 0..CAP {
        steps.push(seen.borrow().len());
        frame_144(cx, window, view);
        if quiet_steps(&seen.borrow(), &steps, &moving) >= RESTING && !view.read_with(cx, |v, _| flying(v)) {
            break;
        }
    }
    steps
}

/// How many steps in a row end `draws` quiet (Shady #62 r6 R6-1): each
/// drew, and every draw it drew was at rest. A step can draw twice (#60
/// L1); one that drew a moving frame and then a resting one is not
/// quiet, and one that drew nothing shows nothing. `steps[i]`: step
/// `i`'s first draw; the last step runs to the end.
fn quiet_steps<T>(draws: &[T], steps: &[usize], moving: impl Fn(&T) -> bool) -> usize {
    let end = |i: usize| steps.get(i + 1).copied().unwrap_or(draws.len());
    (0..steps.len()).rev().take_while(|&i| steps[i] < end(i) && !draws[steps[i]..end(i)].iter().any(&moving)).count()
}

/// A flight's landing, judged on its draws (Shady #62 r5 R5-2, r6 R6-1,
/// R6-2): [`RESTING`] quiet steps at the end, within [`CAP`]; else it
/// never landed, named with `what` and its last draw.
fn landing<T: std::fmt::Debug>(what: &str, draws: &[T], steps: &[usize], moving: impl Fn(&T) -> bool) -> Option<String> {
    let quiet = quiet_steps(draws, steps, &moving);
    (quiet < RESTING).then(|| {
        format!(
            "{what}: never landed: {quiet} quiet steps of {RESTING} at the end of {} (cap {CAP}); the last draw {:?}",
            steps.len(),
            draws.last()
        )
    })
}

/// A row's verdict on its draws (Shady #62 r5 R5-2, R5-3): what fails,
/// each named with `row`. `starts[i]` is the last draw before phase `i`'s
/// action, with the columns it comes in with; the phase runs to the next
/// one's or to the row's end. `steps`: the first draw of each step after
/// the last action ([`settle`]).
/// - The draw before the first action is at rest, and each phase flies
///   after its action (not before it: a flight that never landed is the
///   last row's).
/// - A phase after the first takes over: the flight it comes in on is
///   under way, and its action starts another (a target of its own; an
///   action that changes nothing fails).
/// - In each phase, each pane in it from its first draw to its last
///   rewraps at most once.
/// - The row lands ([`landing`]): [`RESTING`] quiet steps at its end,
///   every draw in them at rest, within [`CAP`].
fn judge<P: PartialEq + std::fmt::Debug>(row: &str, draws: &[Draw<P>], starts: &[usize], steps: &[usize]) -> Vec<String> {
    let mut fails = Vec::new();
    let Some(&first) = starts.first() else { return vec![format!("{row}: no action")] };
    if draws[first].moving() {
        fails.push(format!("{row}: the frame before its action was still moving: {:?}", draws[first]));
    }
    for (n, &s) in starts.iter().enumerate() {
        let end = starts.get(n + 1).copied().unwrap_or(draws.len() - 1);
        let after = &draws[s + 1..=end];
        if !after.iter().any(Draw::moving) {
            fails.push(format!("{row}, phase {n}: nothing flew after its action"));
        }
        if n > 0 {
            let was = &draws[s].flight;
            if was.is_none() {
                fails.push(format!("{row}, phase {n}: no flight under way to take over"));
            }
            if !after.iter().any(|d| d.flight.is_some() && d.flight != *was) {
                fails.push(format!("{row}, phase {n}: its action started no flight of its own"));
            }
        }
        let phase = &draws[s..=end];
        let (incoming, out) = (&phase[0].cols, &phase[phase.len() - 1].cols);
        for (id, _) in incoming.iter().filter(|(id, _)| out.iter().any(|(o, _)| o == id)) {
            let mut columns: Vec<f32> = phase.iter().filter_map(|d| d.cols.iter().find(|(i, _)| i == id).map(|c| c.1)).collect();
            columns.dedup();
            if columns.len() > 2 {
                fails.push(format!("{row}, phase {n}: pane {id:?}'s column rewrapped {} times: {columns:?}", columns.len() - 1));
            }
        }
    }
    fails.extend(landing(row, draws, steps, Draw::moving));
    fails
}

/// [`judge`] on made-up draws (Shady #62 r5: each loophole, one row): a
/// flight frozen mid-way with its column still, a takeover rewrapping
/// twice in one phase (0 + 2, 2 + 0) though once in each flight on
/// average, an action that changes nothing taken for a takeover, a row
/// that starts mid-flight. And its landing, step by step (r6 R6-1,
/// R6-2): five steps that each draw a moving frame and then a resting
/// one, steps that draw nothing, a panels' flight with its column still,
/// and one that rewraps once and stalls, never at rest. Each fails; a
/// row that rewraps once a phase and lands on quiet steps holds, a step
/// that draws twice at rest included.
#[test]
fn the_tables_verdict_fails_each_loophole() {
    let d = |flight: Option<&str>, panels: bool, c: f32| Draw { flight: flight.map(str::to_owned), panels, cols: vec![(0_u8, c)] };
    let rest = |c: f32| d(None, false, c);
    let fly = |t: &str, c: f32| d(Some(t), false, c);
    let panel = |c: f32| d(None, true, c);
    // A row: its draws to its last action, then its steps, each step's
    // draws; as `judge` takes them.
    let row = |before: Vec<Draw<u8>>, steps: Vec<Vec<Draw<u8>>>| {
        let (mut draws, mut at) = (before, Vec::new());
        for s in steps {
            at.push(draws.len());
            draws.extend(s);
        }
        (draws, at)
    };
    let one = |draws: Vec<Draw<u8>>| draws.into_iter().map(|d| vec![d]).collect::<Vec<_>>();
    let still = |c: f32, n: usize| vec![vec![rest(c)]; n];
    // Each: its row, its phases' starts, and the failures it must give,
    // in order (none: it holds).
    type Case = (&'static str, (Vec<Draw<u8>>, Vec<usize>), Vec<usize>, Vec<&'static str>);
    let cases: Vec<Case> = vec![
        (
            "one rewrap, landed",
            row(vec![rest(672.)], [one(vec![fly("a", 445.), fly("a", 445.)]), still(445., RESTING)].concat()),
            vec![0],
            vec![],
        ),
        (
            "a takeover, one rewrap a phase",
            row(
                vec![rest(672.), fly("a", 445.), fly("a", 445.)],
                [one(vec![fly("b", 445.), fly("b", 589.)]), still(589., RESTING)].concat(),
            ),
            vec![0, 2],
            vec![],
        ),
        ("a panel's flight", row(vec![rest(672.)], [one(vec![panel(520.)]), still(520., RESTING)].concat()), vec![0], vec![]),
        (
            "landed on quiet steps that each draw twice",
            row(vec![rest(672.)], [vec![vec![fly("a", 445.), fly("a", 445.)]], vec![vec![rest(445.), rest(445.)]; RESTING]].concat()),
            vec![0],
            vec![],
        ),
        ("frozen mid-flight, its column still", row(vec![rest(672.)], one(vec![fly("a", 445.); CAP])), vec![0], vec!["never landed"]),
        (
            "at rest, short of five steps",
            row(vec![rest(672.)], [one(vec![fly("a", 445.), fly("a", 445.)]), still(445., RESTING - 1)].concat()),
            vec![0],
            vec!["never landed"],
        ),
        (
            "five steps, each a moving draw then a resting one",
            row(vec![rest(672.)], vec![vec![fly("a", 445.), rest(445.)]; RESTING]),
            vec![0],
            vec!["never landed"],
        ),
        (
            "five steps, one of them drawn",
            row(vec![rest(672.)], [one(vec![fly("a", 445.), rest(445.)]), vec![vec![]; RESTING - 1]].concat()),
            vec![0],
            vec!["never landed"],
        ),
        (
            "a panels' flight, its column still, never at rest",
            row(vec![rest(672.)], one(vec![panel(672.); CAP])),
            vec![0],
            vec!["never landed"],
        ),
        (
            "a panels' flight that rewraps once and stalls, never at rest",
            row(vec![rest(672.)], one(vec![panel(600.); CAP])),
            vec![0],
            vec!["never landed"],
        ),
        (
            "a takeover, 2 + 0",
            row(vec![rest(672.), fly("a", 600.), fly("a", 445.)], [one(vec![fly("b", 445.)]), still(445., RESTING)].concat()),
            vec![0, 2],
            vec!["phase 0: pane 0's column rewrapped 2 times"],
        ),
        (
            "a takeover, 0 + 2",
            row(
                vec![rest(672.), fly("a", 672.), fly("a", 672.)],
                [one(vec![fly("b", 600.), fly("b", 589.)]), still(589., RESTING)].concat(),
            ),
            vec![0, 2],
            vec!["phase 1: pane 0's column rewrapped 2 times"],
        ),
        (
            "a second action that changes nothing",
            row(vec![rest(672.), fly("a", 445.), fly("a", 445.)], [one(vec![fly("a", 445.)]), still(589., RESTING)].concat()),
            vec![0, 2],
            vec!["started no flight of its own"],
        ),
        (
            "a takeover of a flight that has landed",
            row(vec![rest(672.), fly("a", 445.), rest(445.)], [one(vec![fly("b", 589.)]), still(589., RESTING)].concat()),
            vec![0, 2],
            vec!["no flight under way to take over"],
        ),
        (
            "a row that starts mid-flight, its own action doing nothing",
            row(vec![fly("a", 445.)], still(445., RESTING)),
            vec![0],
            vec!["still moving", "nothing flew after its action"],
        ),
    ];
    let mut wrong = Vec::new();
    for (name, (draws, steps), starts, want) in &cases {
        let got = judge(name, draws, starts, steps);
        if got.len() != want.len() || !got.iter().zip(want).all(|(g, w)| g.contains(w)) {
            wrong.push(format!("{name}: wanted {want:?}, got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Shady #62 r4 R4-1: every flight, the panels', the layout's or both at
/// once, rewraps each pane's column at most once. Each flight lays its
/// starting tree out in its own starting centre, at that centre's left
/// edge: the panes are rounded on the window's pixels, so the same width
/// at another edge is another layout. A layout riding a yielding panel's
/// return read its start at the landing's edge: at 1200 px, 125 %, rail
/// 247 and right 240, three equal panes (both panels yielded to strips),
/// the rightmost closing brings the rail back, and pane 0, 378 wide, was
/// read 377.8: its column went 346 → 345 → 427. A table, at 100, 125 and
/// 150 %: in a window 2400 px wide, a split to two and to three, an
/// equalise, a close to two, and a split to three taken over six frames
/// in by an equalise (two phases), which leaves three equal panes; then
/// at 1200 and at 1500 px (a resize: a cut), a close to two (at 1200 px,
/// 125 %: the rail's return), the rail's fold and unfold, a split (down,
/// where a column has no room: no column moves) and a close. Every draw
/// (#61's hook), each row from the draw before its action, judged by
/// [`judge`] (Shady #62 r5 R5-2, R5-3): it starts at rest, flies after
/// each action, rewraps each pane at most once a phase and lands, on the
/// panes, the equalised tree or the rail it was for. The panes judged
/// are those in a phase from its first draw to its last: a split's new
/// pane and a closing one are not. The takeover is two layout flights on
/// their own springs (2400 px: nothing yields); a takeover of a ride
/// (`Ride.from_x` carried) is not a row.
#[gpui_kit::test]
fn every_flight_rewraps_each_pane_at_most_once(cx: &mut TestAppContext) {
    use Step::*;
    let lands = |panes: usize| Lands { panes, equal: false, rail_folded: None };
    let equal = Lands { equal: true, ..lands(3) };
    let wide: [(&[Step], &str, Lands); 5] = [
        (&[Split], "split to 2", lands(2)),
        (&[Split], "split to 3", lands(3)),
        (&[Equalise], "equalise", equal),
        (&[CloseLast], "close to 2", lands(2)),
        (&[Split, Equalise], "split to 3 taken over by an equalise", equal),
    ];
    let narrow: [(&[Step], &str, Lands); 5] = [
        (&[CloseLast], "close to 2", lands(2)),
        (&[Rail], "fold", Lands { rail_folded: Some(true), ..lands(2) }),
        (&[Rail], "unfold", Lands { rail_folded: Some(false), ..lands(2) }),
        (&[Split], "split to 3", lands(3)),
        (&[CloseLast], "close to 2 again", lands(2)),
    ];
    let mut fails = Vec::new();
    for (n, (w, s)) in [(1200., 1.25), (1200., 1.), (1200., 1.5), (1500., 1.), (1500., 1.25), (1500., 1.5)].into_iter().enumerate() {
        let (window, view, client, _a, _attaches, _events) = on_a_at(cx, &format!("wraps-{n}"), (2400., 1080.));
        VisualTestContext::from_window(window, cx).simulate_scale_factor_change(s);
        view.update(cx, |v, cx| {
            let mut p = v.panels;
            (p.rail_width, p.right_width) = (Some(247), Some(240));
            v.panels = p;
            cx.notify();
        });
        frame(cx, window);
        level(cx, crate::motion::Level::Full);
        let seen = draws(cx, &view, |v: &AppView| Draw {
            flight: v.panes.flight.as_ref().map(|f| format!("{:?}", f.to)),
            panels: v.panel_fx.moving(),
            cols: v.reading_order().iter().filter_map(|id| v.panes.get(*id).map(|p| (*id, p.layout.column))).collect(),
        });
        for (k, (row_steps, name, to)) in wide.into_iter().chain(narrow).enumerate() {
            if k == wide.len() {
                assert_eq!(view.read_with(cx, |v, _| v.panes.len()), 3, "{w} px, {s}: three panes");
                VisualTestContext::from_window(window, cx).simulate_resize(size(px(w), px(1080.)));
                for _ in 0..10 {
                    frame(cx, window);
                }
            }
            let row = format!("{} px, {}%, {name}", if k < wide.len() { 2400. } else { w }, s * 100.);
            let rail_was = view.read_with(cx, |v, _| v.pane_yield.is_some_and(|y| y.0));
            // Each action after the draw before it; a takeover six frames
            // into the flight before (about 42 ms: well inside it).
            let mut starts = Vec::new();
            for (i, &step) in row_steps.iter().enumerate() {
                for _ in 0..if i == 0 { 1 } else { 6 } {
                    frame_144(cx, window, &view);
                }
                starts.push(seen.borrow().len() - 1);
                take_step(cx, window, &view, step);
            }
            let steps = settle(cx, window, &view, &seen, Draw::moving);
            let at = starts[0];
            let (starts, steps): (Vec<usize>, Vec<usize>) =
                (starts.iter().map(|s| s - at).collect(), steps.iter().map(|s| s - at).collect());
            let got: Vec<Draw<crate::pane::PaneId>> = seen.borrow()[at..].to_vec();
            let row_fails = judge(&row, &got, &starts, &steps);
            let (rail_now, panes, equalised, rail_folded) = view.read_with(cx, |v, _| {
                let (w, h) = v.centre.get();
                let mut even = v.panes.tree.clone();
                even.equalise_all(crate::split::Rect { x: 0., y: 0., w, h });
                (v.pane_yield.is_some_and(|y| y.0), v.panes.len(), even == v.panes.tree, v.panels.rail_collapsed)
            });
            eprintln!("WRAPS {row}: {} draws, phases from {starts:?}, the rail yielded {rail_was} -> {rail_now}", got.len());
            for (id, _) in &got[0].cols {
                let mut columns: Vec<f32> = got.iter().filter_map(|d| d.cols.iter().find(|(i, _)| i == id).map(|c| c.1)).collect();
                columns.dedup();
                eprintln!("WRAPS {row}, pane {id:?}: {columns:?}");
            }
            fails.extend(row_fails);
            if panes != to.panes {
                fails.push(format!("{row}: landed on {panes} panes, not {}", to.panes));
            }
            if to.equal && !equalised {
                fails.push(format!("{row}: landed on a tree that is not equalised"));
            }
            if to.rail_folded.is_some_and(|f| f != rail_folded) {
                fails.push(format!("{row}: the rail folded {rail_folded}, not {:?}", to.rail_folded));
            }
            if n == 0 && k == wide.len() && !(rail_was && !rail_now) {
                fails.push(format!("{row}: the rail comes back from its strip (yielded {rail_was} -> {rail_now})"));
            }
        }
        view.update(cx, |v, _| {
            v.on_draw = None;
            v.client = None;
        });
        let _ = client.shutdown();
    }
    assert!(fails.is_empty(), "{fails:#?}");
}

// ── fix/rail-close-rewrap ───────────────────────────────────────────────

/// A draw of [`a_pane_growing_as_its_neighbour_closes_reveals_its_landed_column`]:
/// whether a flight was under way, the pane's box (its left edge in the
/// window, its width), its column, and its last row (left edge, width).
type RevealDraw = (bool, Option<(f32, f32)>, f32, Option<(f32, f32)>);

/// A pane growing as its neighbour closes widens as a rail's close does
/// (Haseeb, 2026-11-26: its column kept the old, narrow wrap until the
/// flight landed, then jumped; `crate::turns::Reveal`). 1100 px, both
/// panels folded (nothing yields), two panes; the right one closes: the
/// left pane's column is the landed one from the flight's first draw,
/// rewrapped once; its left edge (the far one from the edge that moves)
/// where it was, then a glide right, no faster than the centred column's,
/// to where it lands; its list's item width the column in every draw; the
/// flight lands ([`landing`]) and draws nothing after.
#[gpui_kit::test]
fn a_pane_growing_as_its_neighbour_closes_reveals_its_landed_column(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "reveal-close", (1100., 900.));
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_collapsed, p.right_collapsed) = (true, true);
        v.panels = p;
        cx.notify();
    });
    frame(cx, window);
    key(cx, window, "ctrl-\\");
    for _ in 0..10 {
        frame(cx, window);
    }
    let order = view.read_with(cx, |v, _| v.reading_order());
    assert_eq!(order.len(), 2, "two panes");
    let left = order[0];
    level(cx, crate::motion::Level::Full);
    // Each draw: whether a flight is under way, the left pane's box (its
    // left edge in the window, its width), its column, and its last row as
    // drawn (its left edge, the list's item width).
    let seen = draws(cx, &view, move |v: &AppView| {
        let (o, rects) = v.rects_drawn.borrow().clone();
        let r = rects.iter().find(|(i, _)| *i == left).map(|(_, r)| (o.0 + r.x, r.w));
        let p = v.panes.get(left).expect("the left pane");
        let row = p.list.bounds_for_item(p.disp.len().saturating_sub(1)).map(|b| (f32::from(b.left()), f32::from(b.size.width)));
        (flying(v), r, p.layout.column, row)
    });
    frame_144(cx, window, &view);
    let at = seen.borrow().len() - 1;
    // The right pane's last tab: the pane closes.
    press(cx, window, "ctrl-w");
    let steps = settle(cx, window, &view, &seen, |d| d.0);
    let got = seen.borrow()[at..].to_vec();
    eprintln!("REVEAL close: {got:?}");
    let mut fails: Vec<String> =
        landing("the close", &got, &steps.iter().map(|s| s - at).collect::<Vec<_>>(), |d| d.0).into_iter().collect();
    let (before, last) = (got[0], got[got.len() - 1]);
    let first = got.iter().position(|d| d.0).expect("it flew");
    let x = |d: &RevealDraw| d.3.expect("the row drawn").0;
    if before.0 || last.2 <= before.2 {
        fails.push(format!("the frame before at rest, the column widened: {before:?} -> {last:?}"));
    }
    if got[first].2 != last.2 {
        fails.push(format!("the landed column from the first draw: {:?}, landed {last:?}", got[first]));
    }
    let wraps: Vec<usize> = (1..got.len()).filter(|&i| got[i].2 != got[i - 1].2).collect();
    if wraps != vec![first] {
        fails.push(format!("one rewrap, at the first draw ({first}): {wraps:?}"));
    }
    if (x(&got[first]) - x(&before)).abs() > 1. {
        fails.push(format!("its left edge where it was: {before:?} -> {:?}", got[first]));
    }
    for (i, d) in got.iter().enumerate() {
        if d.3.map(|r| r.1) != Some(d.2) {
            fails.push(format!("draw {i}: the list's item width is the column: {d:?}"));
        }
    }
    for (i, p) in got[first..].windows(2).enumerate() {
        let step = (p[1].1.map_or(0., |r| r.1) - p[0].1.map_or(0., |r| r.1)).abs();
        if x(&p[1]) < x(&p[0]) || x(&p[1]) - x(&p[0]) > step / 2. + 1. {
            fails.push(format!("draw {}: a glide to the right: {p:?}", first + i + 1));
        }
    }
    if got.iter().rev().take_while(|d| !d.0).any(|d| (d.2, d.3) != (last.2, last.3)) {
        fails.push(format!("nothing moves after it lands: {last:?}"));
    }
    view.update(cx, |v, _| v.on_draw = None);
    assert!(fails.is_empty(), "{fails:#?}");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// The rail closing over two panes side by side (the divider rides the
/// rail: both edges of the left pane go left, its left one twice as far):
/// in each pane the landed column from the flight's first draw, rewrapped
/// once; its right edge (the far one: the side that leads takes all it
/// gains) where it was, never stepping back; then a glide left, never
/// faster than the pane's left edge, its right edge never past the pane's;
/// its list's item width the column in every draw; the flight lands and
/// draws nothing after. 1600 px, the right panel folded.
#[gpui_kit::test]
fn the_rail_closing_over_two_panes_holds_each_columns_far_edge(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "reveal-rail-two", (1600., 900.));
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_collapsed, p.right_collapsed) = (false, true);
        v.panels = p;
        cx.notify();
    });
    frame(cx, window);
    key(cx, window, "ctrl-\\");
    for _ in 0..10 {
        frame(cx, window);
    }
    let order = view.read_with(cx, |v, _| v.reading_order());
    let order: [crate::pane::PaneId; 2] = order.try_into().expect("two panes");
    assert!(view.read_with(cx, |v, _| v.panel_fx.sides[0].shown > 100.), "the rail open beside them");
    level(cx, crate::motion::Level::Full);
    let seen = draws(cx, &view, move |v: &AppView| {
        let (o, rects) = v.rects_drawn.borrow().clone();
        let each = order.map(|id| {
            let r = rects.iter().find(|(i, _)| *i == id).map(|(_, r)| (o.0 + r.x, r.w));
            let p = v.panes.get(id).expect("the pane");
            let row = p.list.bounds_for_item(p.disp.len().saturating_sub(1)).map(|b| (f32::from(b.left()), f32::from(b.size.width)));
            (r, p.layout.column, row)
        });
        (flying(v), each)
    });
    frame_144(cx, window, &view);
    let at = seen.borrow().len() - 1;
    view.update(cx, |v, cx| v.toggle_panel(true, cx));
    let steps = settle(cx, window, &view, &seen, |d| d.0);
    let got = seen.borrow()[at..].to_vec();
    let mut fails: Vec<String> =
        landing("the fold", &got, &steps.iter().map(|s| s - at).collect::<Vec<_>>(), |d| d.0).into_iter().collect();
    let first = got.iter().position(|d| d.0).expect("it flew");
    for pane in 0..2 {
        let d: Vec<_> = got.iter().map(|g| (g.0, g.1[pane])).collect();
        eprintln!("REVEAL two, pane {pane}: {d:?}");
        let (before, last) = (d[0].1, d[d.len() - 1].1);
        let (x, rect) = (|e: &EachDraw| e.2.expect("the row drawn").0, |e: &EachDraw| e.0.expect("the pane drawn"));
        if d[0].0 || last.1 <= before.1 {
            fails.push(format!("pane {pane}: the frame before at rest, the column widened: {before:?} -> {last:?}"));
        }
        let wraps: Vec<usize> = (1..d.len()).filter(|&i| d[i].1.1 != d[i - 1].1.1).collect();
        if d[first].1.1 != last.1 || wraps != vec![first] {
            fails.push(format!("pane {pane}: the landed column from the first draw, once: {wraps:?}, {:?}, landed {last:?}", d[first]));
        }
        let right = |e: &EachDraw| x(e) + e.1;
        if (right(&d[first].1) - right(&before)).abs() > 1. {
            fails.push(format!("pane {pane}: its right edge where it was: {before:?} -> {:?}", d[first].1));
        }
        for (i, (_, e)) in d.iter().enumerate() {
            if e.2.map(|r| r.1) != Some(e.1) {
                fails.push(format!("pane {pane}, draw {i}: the list's item width is the column: {e:?}"));
            }
            if right(e) > rect(e).0 + rect(e).1 + 0.5 {
                fails.push(format!("pane {pane}, draw {i}: its right edge inside the pane: {e:?}"));
            }
        }
        for (i, p) in d[first..].windows(2).enumerate() {
            let step = (rect(&p[1].1).0 - rect(&p[0].1).0).abs();
            if x(&p[1].1) > x(&p[0].1) || x(&p[0].1) - x(&p[1].1) > step + 1. {
                fails.push(format!("pane {pane}, draw {}: a glide left with the pane: {p:?}", first + i + 1));
            }
        }
        if d.iter().rev().take_while(|g| !g.0).any(|g| (g.1.1, g.1.2) != (last.1, last.2)) {
            fails.push(format!("pane {pane}: nothing moves after it lands: {last:?}"));
        }
    }
    view.update(cx, |v, _| v.on_draw = None);
    assert!(fails.is_empty(), "{fails:#?}");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// A pane in a draw of
/// [`the_rail_closing_over_two_panes_holds_each_columns_far_edge`]: its
/// box (its left edge in the window, its width), its column, and its last
/// row (left edge, width).
type EachDraw = (Option<(f32, f32)>, f32, Option<(f32, f32)>);

// ── fix/restored-panes-hang ─────────────────────────────────────────────

/// Split panes step 5 (architecture §5 ¶4): the same session saved in two
/// panes restores on one store with one attach. The second pane's turn
/// at the first list finds its store asked for the session already, and
/// sends nothing. Before, it detached the first pane's attach and sent
/// another: the client says `Detached` for the first, and when that
/// first attach reached the daemon before its detach, `split_tests`'
/// twin test answered it and waited for the live one to the backstop
/// (about 2 % of runs under load).
#[gpui_kit::test]
fn the_same_session_in_two_restored_panes_attaches_once(cx: &mut TestAppContext) {
    let (window, view) = open_sized(cx, 1280., 800.);
    let (path, attaches) = start("restore-once");
    let (client, events) = Client::spawn(ClientOptions::new(Endpoint::Socket(path), Identity::desktop())).expect("a client thread");
    test_waits::until(&events, "connected", |e| matches!(e, Event::Status(synaps_client::Status::Connected { .. })));
    let saved = |s: &str| crate::tabs::Saved { sessions: vec![s.to_string()], active: Some(0), ..Default::default() };
    let layout = crate::theme::Layout {
        focused: 0,
        tree: crate::theme::LayoutNode::Split {
            axis: crate::split::Axis::Row,
            ratios: vec![0.3, 0.7],
            kids: vec![crate::theme::LayoutNode::Pane(0), crate::theme::LayoutNode::Pane(1)],
        },
        panes: vec![saved(A), saved(A)],
    };
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        v.client = Some(client.clone());
        v.model.tabs = crate::tabs::Tabs::default();
        v.reconcile(None);
        v.restore_layout = Some(layout);
        cx.notify();
    });
    frame(cx, window);
    // The first list: both panes' tabs confirmed in one pass.
    let metas: Vec<synaps_client::protocol::SessionMeta> =
        [A, B].iter().map(|id| serde_json::from_value(json!({"id": id, "model": "m", "lifecycle": "live"})).expect("a session")).collect();
    view.update(cx, |v, cx| v.apply_batch(vec![Event::Sessions(metas)], cx));
    frame(cx, window);
    let mut a = test_waits::next_attach(cx, window, &attaches, "A's attach");
    a.send(attached(A, None));
    // The client's events up to the attach: none detaches. A detach of
    // the first attach comes before anything of a second.
    test_waits::until(&events, "A attached", |e| {
        assert!(!matches!(e, Event::Detached { .. }), "the restore detached an attachment it had sent: {e:?}");
        matches!(e, Event::Attached { .. })
    });
    assert!(attaches.recv_timeout(Duration::from_millis(300)).is_err(), "one attach at the daemon");
    drop(a);
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

// ── app-control D1c: the scoped cut (DESIGN v4.1 §4.4 R3-4; §6, D1's
// gates 1–3). Each region's site, cut and not: cut, its first frame drawn
// is its landed state and nothing moves in the frames after; uncut, the
// same change moves (each test's control). The level is the user's, and a
// flight outside the cut flies on.

/// One frame drawn, as the cut tests read it: the layout drawn and its
/// flight; each side panel's width, motion and tie; the current pane's
/// tabs (id, width), ghosts and indicator; its column's layer; its list's
/// offset and whether it scrolls.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Seen {
    pub(crate) layout: String,
    pub(crate) flight: bool,
    pub(crate) panels: [(f32, bool, bool); 2],
    pub(crate) tabs: Vec<(u64, f32)>,
    pub(crate) ghosts: usize,
    pub(crate) indicator: bool,
    pub(crate) layer: bool,
    pub(crate) offset: f32,
    pub(crate) scrolling: bool,
}

fn seen(v: &AppView) -> Seen {
    let p = &v.panes.cur;
    Seen {
        layout: format!("{:?}", v.panes.drawn),
        flight: v.panes.flight.is_some(),
        panels: [0, 1].map(|i| {
            let f = &v.panel_fx.sides[i];
            (f.shown, f.moving, f.tie.is_some())
        }),
        tabs: v.tabs_drawn_for_test(),
        ghosts: p.tab_fx.ghosts_for_test(),
        indicator: v.indicator_moving_for_test(),
        layer: p.layer.is_some(),
        offset: -f32::from(p.list.scroll_px_offset_for_scrollbar().y),
        scrolling: p.scroller.active(),
    }
}

/// Something in `s` moves.
pub(crate) fn moves(s: &Seen) -> bool {
    s.flight || s.panels.iter().any(|p| p.1 || p.2) || s.ghosts > 0 || s.indicator || s.layer || s.scrolling
}

/// 144 Hz frames until nothing has moved for five (at most 400), then 30
/// more: past `RAPID` (150 ms), so the next column change is no rapid one.
pub(crate) fn rest(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>) {
    let mut quiet = 0;
    for _ in 0..400 {
        frame_144(cx, window, view);
        quiet = if moves(&view.read_with(cx, |v, _| seen(v))) { 0 } else { quiet + 1 };
        if quiet >= 5 {
            break;
        }
    }
    for _ in 0..30 {
        frame_144(cx, window, view);
    }
    let s = view.read_with(cx, |v, _| seen(v));
    assert!(!moves(&s), "at rest: {s:?}");
}

/// `act` in one update of the view (no frame between what it arms and
/// what it changes), then 144 Hz frames: the first `n` drawn from it on.
pub(crate) fn after(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<AppView>,
    n: usize,
    act: impl FnOnce(&mut AppView, &mut gpui_kit::Window, &mut gpui_kit::Context<AppView>),
) -> Vec<Seen> {
    let log = draws(cx, view, seen);
    cx.update_window(window, |_, w, cx| {
        view.update(cx, |v, cx| {
            act(v, w, cx);
            cx.notify();
        })
    })
    .expect("the window");
    for _ in 0..4 * n {
        if log.borrow().len() >= n {
            break;
        }
        frame_144(cx, window, view);
    }
    view.update(cx, |v, _| v.on_draw = None);
    let log = log.borrow();
    assert!(log.len() >= n, "{n} frames drawn: {log:?}");
    log[..n].to_vec()
}

/// The panels open at their widest (480 / 520), at Full.
pub(crate) fn open_wide(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<AppView>) {
    view.update(cx, |v, cx| {
        let mut p = v.panels;
        (p.rail_collapsed, p.right_collapsed) = (false, false);
        (p.rail_width, p.right_width) = (Some(crate::theme::RAIL_WIDTHS.1), Some(crate::theme::RIGHT_WIDTHS.1));
        v.panels = p;
        cx.notify();
    });
    frame(cx, window);
    level(cx, crate::motion::Level::Full);
    rest(cx, window, view);
}

/// The level as the window's frame and the user's setting have it.
fn levels(cx: &mut TestAppContext, view: &Entity<AppView>) -> (crate::motion::Level, crate::motion::Level) {
    (view.read_with(cx, |v, _| v.fx.level()), cx.update(|cx| crate::motion::Level::current(cx)))
}

/// Gates 1 and 2, the layout: a cut close or split is drawn landed in its
/// first frame, and nothing moves after it. Uncut, the split flies.
#[gpui_kit::test]
fn a_cut_split_or_close_is_drawn_landed_and_nothing_moves_after(cx: &mut TestAppContext) {
    use crate::motion::Level::Full;
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "cut-layout", (1600., 900.));
    level(cx, Full);
    rest(cx, window, &view);
    let right = Some(crate::split::Side::Right);
    let s = after(cx, window, &view, 2, |v, w, cx| v.split_pane(right, w, cx));
    assert!(s[0].flight, "uncut, the split flies: {s:?}");
    rest(cx, window, &view);
    // What the change touches: the layout, the panels it may yield, and
    // the panes' tabs (a split's new pane, `PaneId(1)`, opens one).
    let panes = vec![crate::pane::PaneId::FIRST, crate::pane::PaneId::nth(1)];
    let layout = crate::cut::Cut { layout: true, panels: [true, true], tabs: panes, ..Default::default() };
    let tree = |cx: &mut TestAppContext| view.read_with(cx, |v, _| format!("{:?}", v.panes.tree));
    let s = after(cx, window, &view, 3, |v, _, _| {
        v.cut(layout.clone());
        let last = *v.reading_order().last().expect("a pane");
        v.in_pane(last, |v| v.close_pane());
    });
    assert!(!s[0].flight && s[0].layout == tree(cx), "a cut close is drawn landed: {s:?}");
    assert!(!moves(&s[0]) && s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    let s = after(cx, window, &view, 3, |v, w, cx| {
        v.cut(layout.clone());
        v.split_pane(right, w, cx);
    });
    assert!(!s[0].flight && s[0].layout == tree(cx), "a cut split is drawn landed: {s:?}");
    assert!(!moves(&s[0]) && s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    assert_eq!(levels(cx, &view), (Full, Full), "the level is the user's");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// Gates 1–3, a panel: a cut toggle is drawn landed in its first frame and
/// nothing moves after; uncut, it flies. With the user's own toggle of the
/// rail in the same frame, a cut of the right panel lands the right one
/// only: the rail flies on (G4 sees it), and the level stays the user's.
#[gpui_kit::test]
fn a_cut_panel_lands_and_leaves_the_users_flight(cx: &mut TestAppContext) {
    use crate::motion::Level::Full;
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "cut-panels", (1920., 1080.));
    open_wide(cx, window, &view);
    let s = after(cx, window, &view, 2, |v, _, cx| v.toggle_panel(true, cx));
    assert!(s[0].panels[0].1, "uncut, the rail flies: {s:?}");
    rest(cx, window, &view);
    let rail = crate::cut::Cut { panels: [true, false], ..Default::default() };
    let s = after(cx, window, &view, 3, |v, _, cx| {
        v.cut(rail);
        v.toggle_panel(true, cx);
    });
    assert!(!s[0].panels[0].1, "cut, the rail is drawn landed: {s:?}");
    assert!(!moves(&s[0]) && s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    let wide = view.read_with(cx, |v, _| v.panel_fx.sides[0].shown);
    let right = crate::cut::Cut { panels: [false, true], ..Default::default() };
    let s = after(cx, window, &view, 3, |v, _, cx| {
        v.toggle_panel(true, cx);
        v.cut(right);
        v.toggle_panel(false, cx);
    });
    assert!(!s[0].panels[1].1 && s[1..].iter().all(|x| x.panels[1] == s[0].panels[1]), "the right is drawn landed: {s:?}");
    assert!(s.iter().all(|x| x.panels[0].1), "the user's rail flies on: {s:?}");
    assert!(s[0].panels[0].0 <= wide && s[2].panels[0].0 < s[0].panels[0].0, "and moves frame by frame: {wide} {s:?}");
    assert!(view.read_with(cx, |v, _| v.panel_fx.moving()), "G4 sees the user's flight");
    assert_eq!(levels(cx, &view), (Full, Full), "the level is the user's");
    rest(cx, window, &view);
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// Gate 1, a yield: two panes at 1920 with the panels at their widest (the
/// right one yields: `split_tests`' `a_yielding_panel_flies_with_the_move_
/// that_made_it`). Uncut, the rail's fold brings the right back tied to
/// the rail's flight; its unfold (the user's, uncut) yields it again, and
/// that yield, cut, is drawn landed and untied in its first frame though
/// the rail it is tied to flies on.
#[gpui_kit::test]
fn a_cut_yield_lands_though_tied_to_a_flight_outside_the_cut(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "cut-tie", (1920., 1080.));
    open_wide(cx, window, &view);
    let _ = after(cx, window, &view, 1, |v, w, cx| v.split_pane(Some(crate::split::Side::Right), w, cx));
    rest(cx, window, &view);
    let s = after(cx, window, &view, 3, |v, _, cx| v.toggle_panel(true, cx));
    assert!(s.iter().any(|x| x.panels[1].2), "uncut, the right comes back tied to the rail: {s:?}");
    rest(cx, window, &view);
    let right = crate::cut::Cut { panels: [false, true], ..Default::default() };
    let s = after(cx, window, &view, 3, |v, _, cx| {
        v.cut(right);
        v.toggle_panel(true, cx);
    });
    assert!(!s[0].panels[1].1 && !s[0].panels[1].2, "the cut yield is drawn landed, untied: {s:?}");
    assert!(s[0].panels[0].1, "the rail flies: {s:?}");
    assert!(s[1..].iter().all(|x| x.panels[1] == s[0].panels[1]), "the right moves no more: {s:?}");
    rest(cx, window, &view);
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// Gates 1 and 2, a tab strip and its column: `view.open`'s tab (Settings)
/// opens at its width in its first frame, and closing it leaves no ghost,
/// the indicator where it goes and A's column with no layer; nothing moves
/// after either. Uncut, the tab opens from 0, and closing it leaves a
/// ghost and brings A's column in as a layer.
#[gpui_kit::test]
fn a_cut_tab_opens_and_closes_at_its_width_and_its_column_arrives_still(cx: &mut TestAppContext) {
    use crate::app::TabKey;
    use crate::palette::AppAct;
    let (window, view, client, _a, _attaches, _events) = on_a_at(cx, "cut-tabs", (1280., 800.));
    level(cx, crate::motion::Level::Full);
    rest(cx, window, &view);
    let a = view.read_with(cx, |v, _| v.model.tabs.iter().next().map(|t| t.id).expect("A's tab"));
    let new = |x: &Seen| x.tabs.iter().find(|t| t.0 != a).map_or(0., |t| t.1);
    let s = after(cx, window, &view, 3, |v, w, cx| v.app_act(AppAct::Settings, w, cx));
    assert!(new(&s[0]) < new(&s[2]), "uncut, the tab opens from 0: {s:?}");
    rest(cx, window, &view);
    let s = after(cx, window, &view, 3, |v, _, cx| v.tab_act(TabKey::Close, cx));
    assert!(s[0].ghosts > 0 && s.iter().any(|x| x.layer), "uncut, a ghost, and A's column as a layer: {s:?}");
    rest(cx, window, &view);
    let tabs = crate::cut::Cut { tabs: vec![crate::pane::PaneId::FIRST], ..Default::default() };
    let s = after(cx, window, &view, 3, |v, w, cx| {
        v.cut(tabs.clone());
        v.app_act(AppAct::Settings, w, cx);
    });
    assert!(new(&s[0]) > 0. && !moves(&s[0]), "cut, the tab opens at its width: {s:?}");
    assert!(s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    rest(cx, window, &view);
    let s = after(cx, window, &view, 3, |v, _, cx| {
        v.cut(tabs.clone());
        v.tab_act(TabKey::Close, cx);
    });
    assert!(s[0].tabs.len() == 1 && !moves(&s[0]), "cut, no ghost, the indicator there, no layer: {s:?}");
    assert!(s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}

/// [`on_a_at`] with a long conversation: a list that scrolls.
fn on_long(
    cx: &mut TestAppContext,
    name: &str,
    (w, h): (f32, f32),
) -> (AnyWindowHandle, Entity<AppView>, Client, Conn, mpsc::Receiver<Conn>, async_channel::Receiver<Event>) {
    let (window, view) = open_sized(cx, w, h);
    let (path, attaches) = start(name);
    let (client, events) = Client::spawn(ClientOptions::new(Endpoint::Socket(path), Identity::desktop())).expect("a client thread");
    test_waits::until(&events, "connected", |e| matches!(e, Event::Status(synaps_client::Status::Connected { .. })));
    view.update(cx, |v, cx| {
        v.app_settings.split = true;
        v.client = Some(client.clone());
        v.model.tabs.open(A, "a", crate::tabs::Place::Current);
        v.reconcile(None);
        cx.notify();
    });
    let mut a = test_waits::recv(&attaches).expect("A's attach at the daemon");
    let messages = synaps_client::synthetic::history(120, 7);
    a.send(json!({"type": "attached", "client": 2, "input_owner": 2, "client_input": "shared",
        "meta": {"id": A, "model": "m", "lifecycle": "live"},
        "conversation": {"api_messages": messages, "messages_len": messages.len()}, "pending_prompts": []}));
    test_waits::feed(cx, window, &view, &events, "A attached", |v| v.model.lives[v.panes.cur.live].is_active(A));
    (window, view, client, a, attaches, events)
}

/// Gates 1 and 2, a scroll: a cut glide is where it was going in its first
/// frame, and so is a glide to the end whose end is farther than it was
/// asked for (a reply landed meanwhile: `Scroller::to_end`); nothing moves
/// after either. Uncut, the glide is on its way.
#[gpui_kit::test]
fn a_cut_scroll_lands_where_its_glide_was_going(cx: &mut TestAppContext) {
    let (window, view, client, _a, _attaches, _events) = on_long(cx, "cut-scroll", (1280., 800.));
    level(cx, crate::motion::Level::Full);
    rest(cx, window, &view);
    let up = |v: &mut AppView, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<AppView>| {
        let h = f32::from(v.panes.cur.list.viewport_bounds().size.height);
        let cut = v.panes.cur.scroller.jump(-400., false, h, v.fx.clock());
        assert_eq!(cut, 0., "no pre-cut");
    };
    let o0 = view.read_with(cx, |v, _| seen(v).offset);
    let s = after(cx, window, &view, 2, up);
    assert!(s[0].scrolling && s[0].offset > o0 - 399., "uncut, the glide is on its way: {o0} {s:?}");
    rest(cx, window, &view);
    let o1 = view.read_with(cx, |v, _| seen(v).offset);
    assert!(o1 < o0 - 300., "it went up: {o0} → {o1}");
    let scroll = crate::cut::Cut { scroll: vec![crate::pane::PaneId::FIRST], ..Default::default() };
    let s = after(cx, window, &view, 3, |v, w, cx| {
        v.cut(scroll.clone());
        up(v, w, cx);
    });
    // Landed, not on its way: up its 400 px (rows coming into view are
    // measured, so not to the pixel), and still.
    assert!(!s[0].scrolling && o1 - s[0].offset > 300., "cut, the glide is drawn landed: {o1} {s:?}");
    assert!(s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    let s = after(cx, window, &view, 3, |v, _, _| {
        v.cut(scroll.clone());
        let h = f32::from(v.panes.cur.list.viewport_bounds().size.height);
        let cut = v.panes.cur.scroller.to_end(400., h, v.fx.clock());
        assert_eq!(cut, 0., "no pre-cut");
        v.panes.cur.list.pause_following_tail();
    });
    let end = view.read_with(cx, |v, _| v.panes.cur.list.is_scrolled_to_end());
    assert!(!s[0].scrolling && end == Some(true), "cut, the glide to the end is drawn at the end: {end:?} {s:?}");
    assert!(s[1..].iter().all(|x| *x == s[0]), "nothing moves after it: {s:?}");
    view.update(cx, |v, _| v.client = None);
    let _ = client.shutdown();
}
