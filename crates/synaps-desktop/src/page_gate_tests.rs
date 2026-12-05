//! Agent pages, R3 step 1b: the isolation gate (`R3-ISOLATION-OPTIONS.md`
//! §6.5, I1 to I10, with Shady's corrections) on stand-in blocks drawn
//! from the window's root ([`crate::page`]), and the one door every
//! deferred draw goes through ([`crate::beat::over`]).
//!
//! I1 to I4, I4b, I7 to I10 are counts, order and reach, here. I5 and I6
//! are timings: `#[ignore]`d, run with the release test binary (the PR
//! body's numbers). Where a row has a grid and a block-port variant
//! ([`crate::page::Gate::block_ports`]), both are here.

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, EntityInputHandler as _, Focusable as _, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Point, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, Window, point, px,
};
use serde_json::{Value, json};

use super::answer_tests::heard;
use super::keys_tests::{press, prompt, prompt_pending};
use super::settings_continuity_tests::{Page, changed, mouse, painted, window};
use super::{motion_level, settle, wait};
use crate::app::AppView;
use crate::beat::scene::{Painted, quads};
use crate::motion::Level;
use crate::page::{self as pages, BLOCKS, DOCK_W, Got, HEAD_H, Len, POPUP, Phase, Rect, Surface, Which, fill_of, hover_fill};
use crate::pane::{KeysTo, PaneId};
use crate::tabs::Kind;

// ── the page in a window ──────────────────────────────────────────────

struct Pg {
    pg: Page,
    page: Entity<pages::Page>,
}

impl Pg {
    fn w(&self) -> AnyWindowHandle {
        self.pg.w
    }

    fn view(&self) -> &Entity<AppView> {
        &self.pg.view
    }

    fn gate(&self, cx: &mut TestAppContext) -> std::rc::Rc<pages::Gate> {
        self.page.read_with(cx, |p, _| p.gate.clone())
    }
}

/// The page tab opened in the focused pane: `blocks` stand-in blocks.
fn open_page(cx: &mut TestAppContext, pg: &Page, blocks: usize) -> Entity<pages::Page> {
    cx.update_window(pg.w, |_, window, cx| pg.view.update(cx, |v, cx| v.open_page(blocks, window, cx))).expect("the window");
    // Its tab's motion played out (the motion clock moves only when a test
    // moves it: in flight, the app asks for frame after frame).
    wait(cx, pg.w, &pg.view, 1000);
    assert_eq!(pg.view.read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::Page), "the page tab on screen");
    pg.view.read_with(cx, |v, _| v.page.clone()).expect("its page")
}

/// The demo window at `size` (Reduced: nothing moves), its page open.
fn page_window(cx: &mut TestAppContext, name: &str, size: (f32, f32), blocks: usize) -> Pg {
    let pg = window(cx, name, size);
    let page = open_page(cx, &pg, blocks);
    Pg { pg, page }
}

/// The window closed and its views gone (I8 opens hundreds).
fn close(cx: &mut TestAppContext, p: Pg) {
    // A drag still up (I8's drop layer) is the app's, not the window's: it
    // would hold off the next window's.
    cx.update_window(p.w(), |_, window, cx| {
        cx.stop_active_drag(window);
        window.remove_window();
    })
    .expect("the window");
    drop(p);
    cx.update(|_| {});
    cx.run_until_parked();
}

/// The layout's flight landed: 7 ms at a time on both clocks.
fn land(cx: &mut TestAppContext, pg: &Page) {
    for _ in 0..400 {
        wait(cx, pg.w, &pg.view, 7);
        if pg.view.read_with(cx, |v, _| v.panes.flight.is_none()) {
            return;
        }
    }
    panic!("the layout's flight never landed");
}

/// A 2400 × 900 window split in two at `level`: the page (`blocks`) in
/// one pane, the demo session in the other, focused (its stream is the
/// neighbour's). Returns the page's pane and the session's.
fn split_page(cx: &mut TestAppContext, name: &str, level: Level, blocks: usize) -> (Pg, PaneId, PaneId) {
    let pg = window(cx, name, (2400., 900.));
    changed(cx, &pg, |v| v.app_settings.split = true);
    cx.update_window(pg.w, |_, window, cx| pg.view.update(cx, |v, cx| v.split_pane(Some(crate::split::Side::Right), window, cx)))
        .expect("the window");
    land(cx, &pg);
    assert_eq!(pg.view.read_with(cx, |v, _| v.panes.len()), 2, "split in two");
    let mine = pg.view.read_with(cx, |v, _| v.panes.focused);
    let page = open_page(cx, &pg, blocks);
    let other = pg.view.read_with(cx, |v, _| v.reading_order().into_iter().find(|&p| p != mine)).expect("two panes");
    pg.view.update(cx, |v, cx| v.focus_pane(other, KeysTo::Pane, cx));
    settle(cx, pg.w, 8);
    assert_eq!(pg.view.read_with(cx, |v, _| v.model.tabs.view()), None, "the session's pane focused");
    motion_level(cx, &pg.view, level);
    settle(cx, pg.w, 8);
    (Pg { pg, page }, mine, other)
}

/// Each block a port of its own (`on`), or drawn in the grid; drawn so.
fn block_ports(cx: &mut TestAppContext, p: &Pg, on: bool) {
    let grid = p.page.read_with(cx, |pg, _| {
        pg.gate.block_ports.set(on);
        pg.grid.clone()
    });
    grid.update(cx, |_, cx| cx.notify());
    settle(cx, p.w(), 8);
}

/// Each view's renders so far.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Counts {
    head: u64,
    grid: u64,
    dock: u64,
    popup: u64,
    blocks: Vec<u64>,
}

impl Counts {
    fn since(&self, then: &Counts) -> Counts {
        Counts {
            head: self.head - then.head,
            grid: self.grid - then.grid,
            dock: self.dock - then.dock,
            popup: self.popup - then.popup,
            blocks: self.blocks.iter().zip(&then.blocks).map(|(a, b)| a - b).collect(),
        }
    }

    fn all(&self) -> u64 {
        self.head + self.grid + self.dock + self.popup + self.blocks.iter().sum::<u64>()
    }

    /// Every block `n` times, the rest as given.
    fn with(head: u64, grid: u64, dock: u64, blocks: Vec<u64>) -> Counts {
        Counts { head, grid, dock, popup: 0, blocks }
    }
}

fn counts(cx: &mut TestAppContext, page: &Entity<pages::Page>) -> Counts {
    page.read_with(cx, |p, _| Counts {
        head: p.gate.renders(Which::Head),
        grid: p.gate.renders(Which::Grid),
        dock: p.gate.renders(Which::Dock),
        popup: p.gate.renders(Which::Popup),
        blocks: (0..p.blocks.len()).map(|i| p.gate.renders(Which::Block(i))).collect(),
    })
}

/// The app's view's frames so far (each a render).
fn frames(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.fx.frames())
}

/// The window's draws so far.
fn draws(cx: &mut TestAppContext, view: &Entity<AppView>) -> u64 {
    view.read_with(cx, |v, _| v.fx.window_paints.get())
}

/// A value lands on block `i`.
fn value(cx: &mut TestAppContext, page: &Entity<pages::Page>, i: usize) {
    let b = page.read_with(cx, |p, _| p.blocks[i].clone());
    b.update(cx, |b, cx| {
        b.value += 1;
        cx.notify();
    });
}

/// The dock streams a row.
fn stream_dock(cx: &mut TestAppContext, page: &Entity<pages::Page>) {
    let d = page.read_with(cx, |p, _| p.dock.clone());
    d.update(cx, |d, cx| {
        d.lines += 1;
        cx.notify();
    });
}

/// The head's state line changes.
fn head_line(cx: &mut TestAppContext, page: &Entity<pages::Page>) {
    let h = page.read_with(cx, |p, _| p.head.clone());
    h.update(cx, |h, cx| {
        h.line += 1;
        cx.notify();
    });
}

/// The neighbour's session streams a word (as the daemon sends it).
fn word(k: usize) -> Value {
    json!({"ev": "stream", "event": {"kind": "llm", "llm": "text", "text": format!("word{k} ")}})
}

fn start_stream(cx: &mut TestAppContext, p: &Pg) {
    heard(cx, p.w(), p.view(), vec![json!({"ev": "stream", "event": {"kind": "llm", "llm": "response_start"}})]);
}

/// The window's root view.
fn shell(cx: &mut TestAppContext, w: AnyWindowHandle) -> Entity<crate::beat::Shell> {
    cx.update_window(w, |root, _, cx| {
        let root = root.downcast::<gpui_kit::base::Root>().unwrap_or_else(|_| panic!("a Base root"));
        root.read(cx).view().clone().downcast::<crate::beat::Shell>().unwrap_or_else(|_| panic!("the app's shell"))
    })
    .expect("the window")
}

/// A beat's frame: the layer told to draw, the app's view replayed.
fn beat_only(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let beat = shell(cx, w).read_with(cx, |s, _| s.beat());
    beat.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A frame of the right panel's LIVE section alone (its view notified).
fn rail_only(cx: &mut TestAppContext, w: AnyWindowHandle) {
    let stats = shell(cx, w).read_with(cx, |s, _| s.stats());
    stats.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A frame of the app's own (something else changed in it).
fn app_frame(cx: &mut TestAppContext, view: &Entity<AppView>) {
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// A warm start (Shady §6.3): the app's frames back to back, so each page
/// view was drawn from its record in consecutive frames.
fn warm(cx: &mut TestAppContext, p: &Pg) {
    for _ in 0..3 {
        app_frame(cx, p.view());
        settle(cx, p.w(), 4);
    }
}

/// The page's views in a frame: the head, the grid, the dock, and the
/// blocks where they are ports.
fn page_views(cx: &mut TestAppContext, p: &Pg) -> Vec<Which> {
    let (ports, n) = p.page.read_with(cx, |pg, _| (pg.gate.block_ports.get(), pg.blocks.len()));
    let mut v = vec![Which::Head, Which::Grid, Which::Dock];
    if ports {
        v.extend((0..n).map(Which::Block));
    }
    v.sort();
    v
}

/// Every frame the window drew from `from` (its draw count before) on:
/// each drew every page view in full, prepainted and painted; the frames
/// that didn't, said.
fn each_frame_drew_the_page(cx: &mut TestAppContext, p: &Pg, from: u64) -> Vec<String> {
    let want = page_views(cx, p);
    let (to, gate) = (draws(cx, p.view()), p.gate(cx));
    let frames = gate.frames_since(from + 1);
    let mut bad = gate.unpaired(from + 1);
    for f in from + 1..=to {
        let mut pre: Vec<Which> =
            frames.get(&f).map(|d| d.iter().filter(|x| x.1 == Phase::Prepaint).map(|x| x.0).collect()).unwrap_or_default();
        pre.retain(|w| want.contains(w));
        pre.sort();
        if pre != want {
            bad.push(format!("frame {f}: drew {pre:?}, not every page view"));
        }
    }
    bad
}

/// A row's measured numbers, for the PR's table (`--nocapture`).
fn num(row: &str, what: impl std::fmt::Debug) {
    println!("GATE-NUM {row}: {what:?}");
}

// ── I1 to I4: who renders ─────────────────────────────────────────────

/// I1: one value lands on block i, 100 times, each its own frame. Renders
/// in the page, and the app's frames in those steps.
fn values(cx: &mut TestAppContext, ports: bool) -> (Counts, u64, Vec<String>) {
    let p = page_window(cx, &format!("i1-{ports}"), (1440., 900.), BLOCKS);
    block_ports(cx, &p, ports);
    warm(cx, &p);
    let i = 7;
    let (c0, f0, d0) = (counts(cx, &p.page), frames(cx, p.view()), draws(cx, p.view()));
    for _ in 0..100 {
        value(cx, &p.page, i);
        settle(cx, p.w(), 4);
    }
    let bad = each_frame_drew_the_page(cx, &p, d0);
    (counts(cx, &p.page).since(&c0), frames(cx, p.view()) - f0, bad)
}

/// I1, the grid: a value renders the grid (its blocks in it with it);
/// the head, the dock and the app's view 0.
#[gpui_kit::test]
fn i1_a_value_renders_the_grid(cx: &mut TestAppContext) {
    let (d, app, bad) = values(cx, false);
    num("I1 grid", (&d, app));
    assert_eq!(d, Counts::with(0, 100, 0, vec![100; BLOCKS]), "I1 (grid): the grid 100, its blocks with it; the head and the dock 0");
    assert_eq!(app, 0, "I1 (grid): the app's view 0");
    assert!(bad.is_empty(), "every frame drew every view in full: {bad:?}");
}

/// I1, block ports: a value renders its block alone; every other view,
/// the grid included, and the app's view 0.
#[gpui_kit::test]
fn i1_block_ports_a_value_renders_its_block(cx: &mut TestAppContext) {
    let (d, app, bad) = values(cx, true);
    num("I1 block ports", (&d, app));
    let mut want = vec![0; BLOCKS];
    want[7] = 100;
    assert_eq!(d, Counts::with(0, 0, 0, want), "I1 (block ports): block 7 100, nothing else");
    assert_eq!(app, 0, "I1 (block ports): the app's view 0");
    assert!(bad.is_empty(), "every frame drew every view in full: {bad:?}");
}

/// I1 with a neighbour's word before each value: the page's other views
/// 0, and the app's view 0 in each value's own step (the word's step
/// renders it: that is the neighbour's).
fn values_between_words(cx: &mut TestAppContext, ports: bool) -> (Counts, u64, u64) {
    let (p, _, _) = split_page(cx, &format!("i1-words-{ports}"), Level::Reduced, BLOCKS);
    block_ports(cx, &p, ports);
    start_stream(cx, &p);
    warm(cx, &p);
    let i = 7;
    let c0 = counts(cx, &p.page);
    let (mut in_values, mut in_words) = (0, 0);
    for k in 0..100 {
        let f = frames(cx, p.view());
        heard(cx, p.w(), p.view(), vec![word(k)]);
        let g = frames(cx, p.view());
        in_words += g - f;
        value(cx, &p.page, i);
        settle(cx, p.w(), 4);
        in_values += frames(cx, p.view()) - g;
    }
    (counts(cx, &p.page).since(&c0), in_values, in_words)
}

#[gpui_kit::test]
fn i1_between_a_neighbours_words_the_grid(cx: &mut TestAppContext) {
    let (d, in_values, in_words) = values_between_words(cx, false);
    num("I1 words grid", (&d, in_values, in_words));
    assert_eq!(d, Counts::with(0, 100, 0, vec![100; BLOCKS]), "the grid 100 (its blocks with it), the head and the dock 0");
    assert_eq!(in_values, 0, "the app's view in the values' steps");
    assert!(in_words >= 100, "the words rendered the app's view: {in_words}");
}

#[gpui_kit::test]
fn i1_between_a_neighbours_words_block_ports(cx: &mut TestAppContext) {
    let (d, in_values, in_words) = values_between_words(cx, true);
    num("I1 words block ports", (&d, in_values, in_words));
    let mut want = vec![0; BLOCKS];
    want[7] = 100;
    assert_eq!(d, Counts::with(0, 0, 0, want), "block 7 100, nothing else");
    assert_eq!(in_values, 0, "the app's view in the values' steps");
    assert!(in_words >= 100, "the words rendered the app's view: {in_words}");
}

/// I2: the dock streams for 30 s (10 rows a second). Renders: the dock
/// once a streamed frame; the head, the grid, the blocks and the app's
/// view (in the streamed steps) 0.
#[gpui_kit::test]
fn i2_the_dock_streaming_renders_the_dock(cx: &mut TestAppContext) {
    let p = page_window(cx, "i2", (1440., 900.), BLOCKS);
    warm(cx, &p);
    let (c0, d0) = (counts(cx, &p.page), draws(cx, p.view()));
    let mut app = 0;
    for _ in 0..300 {
        wait(cx, p.w(), p.view(), 100);
        let f = frames(cx, p.view());
        stream_dock(cx, &p.page);
        settle(cx, p.w(), 4);
        app += frames(cx, p.view()) - f;
    }
    let d = counts(cx, &p.page).since(&c0);
    num("I2", (&d, app));
    assert_eq!(d, Counts::with(0, 0, 300, vec![0; BLOCKS]), "I2: the dock, a frame a row; nothing else");
    assert_eq!(app, 0, "I2: the app's view in the streamed steps");
    let bad = each_frame_drew_the_page(cx, &p, d0);
    assert!(bad.is_empty(), "every frame drew every view in full: {bad:?}");
}

/// I3: the head's state line changes 100 times. Renders: the head 100;
/// the grid, the dock, the blocks and the app's view 0.
#[gpui_kit::test]
fn i3_the_heads_line_renders_the_head(cx: &mut TestAppContext) {
    let p = page_window(cx, "i3", (1440., 900.), BLOCKS);
    warm(cx, &p);
    let (c0, f0) = (counts(cx, &p.page), frames(cx, p.view()));
    for _ in 0..100 {
        head_line(cx, &p.page);
        settle(cx, p.w(), 4);
    }
    let d = counts(cx, &p.page).since(&c0);
    num("I3", (&d, frames(cx, p.view()) - f0));
    assert_eq!(d, Counts::with(100, 0, 0, vec![0; BLOCKS]), "I3: the head 100; nothing else");
    assert_eq!(frames(cx, p.view()) - f0, 0, "I3: the app's view 0");
}

/// I4: a neighbour pane streams for 30 s (10 words a second) at `level`,
/// from a warm start: every page view's renders, the app's frames, the
/// window's draws, and the frames that didn't draw the page in full.
fn neighbour_streams(cx: &mut TestAppContext, level: Level, ports: bool) -> (Counts, u64, u64, Vec<String>) {
    let (p, _, _) = split_page(cx, &format!("i4-{level:?}-{ports}"), level, BLOCKS);
    block_ports(cx, &p, ports);
    start_stream(cx, &p);
    warm(cx, &p);
    let (c0, f0, d0) = (counts(cx, &p.page), frames(cx, p.view()), draws(cx, p.view()));
    for k in 0..300 {
        wait(cx, p.w(), p.view(), 100);
        heard(cx, p.w(), p.view(), vec![word(k)]);
    }
    let bad = each_frame_drew_the_page(cx, &p, d0);
    (counts(cx, &p.page).since(&c0), frames(cx, p.view()) - f0, draws(cx, p.view()) - d0, bad)
}

fn i4(cx: &mut TestAppContext, level: Level, ports: bool) {
    let (d, app, drawn, bad) = neighbour_streams(cx, level, ports);
    num(&format!("I4 {level:?} block ports {ports}"), (d.all(), app, drawn, bad.len()));
    assert!(app >= 300, "the neighbour streamed: {app} app frames");
    assert_eq!(d.all(), 0, "I4 ({level:?}, block ports {ports}): no page view renders: {d:?}; app frames {app}, window draws {drawn}");
    assert!(bad.is_empty(), "I4: every window draw drew every page view, from its record: {bad:?}");
}

#[gpui_kit::test]
fn i4_reduced(cx: &mut TestAppContext) {
    i4(cx, Level::Reduced, false);
}

/// At Full the neighbour's glyph beats between the app's frames: beat-only
/// frames replay the app's view; the page is drawn by the root in each.
#[gpui_kit::test]
fn i4_full(cx: &mut TestAppContext) {
    i4(cx, Level::Full, false);
}

#[gpui_kit::test]
fn i4_full_block_ports(cx: &mut TestAppContext) {
    i4(cx, Level::Full, true);
}

/// The renders of one step (`f`), and whether the frames it drew drew
/// every page view in full.
fn one_step(cx: &mut TestAppContext, p: &Pg, f: impl FnOnce(&mut TestAppContext)) -> (Counts, u64, Vec<String>) {
    let (c0, d0) = (counts(cx, &p.page), draws(cx, p.view()));
    f(cx);
    let bad = each_frame_drew_the_page(cx, p, d0);
    (counts(cx, &p.page).since(&c0), draws(cx, p.view()) - d0, bad)
}

/// The page's tab hovered until its tooltip draws (GPUI refreshes the
/// window for it: every cached view renders, `div.rs:4013-4015`,
/// `window.rs:2590-2595`, `view.rs:552-558`). Its frame's renders.
fn tooltip(cx: &mut TestAppContext, p: &Pg) -> (Counts, Vec<String>) {
    let id = p.view().read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.kind == Kind::Page).map(|t| t.id)).expect("the page's tab");
    let tab = painted(cx, p.w(), &format!("tab {id}")).expect("its tab");
    mouse(cx, p.w(), tab.center(), false);
    settle(cx, p.w(), 8);
    let step = std::time::Duration::from_millis(50);
    for _ in 0..40 {
        let (c0, d0) = (counts(cx, &p.page), draws(cx, p.view()));
        cx.executor().advance_clock(step);
        cx.run_until_parked();
        let d = counts(cx, &p.page).since(&c0);
        if d.head > 0 {
            return (d, each_frame_drew_the_page(cx, p, d0));
        }
    }
    panic!("the tooltip never drew");
}

/// I4b, causal, one frame at a time (Shady §3's correction): an app-only
/// frame, a rail-only frame, a beat-only frame, each followed by the app's
/// frame: 0 page renders, every page view drawn in each from its record.
/// A tooltip's first frame refreshes the window: one fresh render of each
/// view (not a stale record), then 0 again on a beat and the app's frame.
fn i4b(cx: &mut TestAppContext, ports: bool) {
    let p = page_window(cx, &format!("i4b-{ports}"), (1440., 900.), BLOCKS);
    motion_level(cx, p.view(), Level::Off);
    block_ports(cx, &p, ports);
    warm(cx, &p);
    let w = p.w();
    let view = p.view().clone();
    let mut fails = Vec::new();
    let mut zero = |cx: &mut TestAppContext, what: &str, f: &dyn Fn(&mut TestAppContext)| {
        let (d, drawn, bad) = one_step(cx, &p, f);
        if d.all() != 0 || drawn == 0 || !bad.is_empty() {
            fails.push(format!("{what}: renders {d:?}, window draws {drawn}, {bad:?}"));
        }
    };
    zero(cx, "the app's frame", &|cx| app_frame(cx, &view));
    zero(cx, "a rail-only frame", &|cx| rail_only(cx, w));
    zero(cx, "the app's frame after it", &|cx| app_frame(cx, &view));
    zero(cx, "a beat-only frame", &|cx| beat_only(cx, w));
    zero(cx, "the app's frame after it", &|cx| app_frame(cx, &view));
    let (d, bad) = tooltip(cx, &p);
    let want = Counts::with(1, 1, 1, vec![1; BLOCKS]);
    zero(cx, "a beat-only frame after the tooltip's", &|cx| beat_only(cx, w));
    zero(cx, "the app's frame after it", &|cx| app_frame(cx, &view));
    num(&format!("I4b block ports {ports}"), (&d, fails.len()));
    assert_eq!(d, want, "the tooltip's refresh: one fresh render of each view");
    assert!(bad.is_empty(), "the tooltip's frame drew every view in full: {bad:?}");
    assert!(fails.is_empty(), "I4b (block ports {ports}):\n{}", fails.join("\n"));
}

#[gpui_kit::test]
fn i4b_frame_by_frame(cx: &mut TestAppContext) {
    i4b(cx, false);
}

#[gpui_kit::test]
fn i4b_frame_by_frame_block_ports(cx: &mut TestAppContext) {
    i4b(cx, true);
}

// ── I9, I10, and visited-or-dropped ───────────────────────────────────

/// Every block's body pointed at its middle: the blocks it didn't reach.
fn unreached(cx: &mut TestAppContext, p: &Pg) -> Vec<(usize, Vec<(Surface, Got)>)> {
    let mut wrong = Vec::new();
    for i in 0..BLOCKS {
        let b = body(cx, p.w(), i);
        let at = point(b.center().x, b.top() + px(30.));
        log(cx, &p.page);
        move_to(cx, p.w(), at, false);
        let got = log(cx, &p.page);
        if !got.contains(&(Surface::Block(i), Got::Move)) {
            wrong.push((i, got));
        }
    }
    wrong
}

/// The page's own quads as seen: each fill and where.
fn page_quads(cx: &mut TestAppContext, w: AnyWindowHandle) -> Vec<(String, [i32; 4])> {
    let mut v: Vec<_> = quads(cx, w)
        .into_iter()
        .filter(|q| page_fill(q.solid))
        .filter_map(|q| q.shown.map(|r| (format!("{:?}", q.solid), r.map(|x| x.round() as i32))))
        .collect();
    v.sort();
    v
}

/// I9: the 12-01 sequence with a page in the pane: a tooltip's first
/// frame, a beat-only frame, the app's frame. No abort; a fresh render on
/// the refresh, 0 after; every frame drew the page in full; what is seen
/// is what a fresh draw shows, and every block is reached at its middle.
fn i9(cx: &mut TestAppContext, ports: bool) {
    let p = page_window(cx, &format!("i9-{ports}"), (1440., 900.), BLOCKS);
    motion_level(cx, p.view(), Level::Off);
    block_ports(cx, &p, ports);
    warm(cx, &p);
    let (d, bad) = tooltip(cx, &p);
    num(&format!("I9 tooltip block ports {ports}"), &d);
    assert_eq!(d, Counts::with(1, 1, 1, vec![1; BLOCKS]), "the tooltip's refresh: one fresh render each");
    assert!(bad.is_empty(), "{bad:?}");
    let (b, _, bad) = one_step(cx, &p, |cx| beat_only(cx, p.w()));
    assert_eq!((b.all(), bad), (0, vec![]), "the beat-only frame");
    let (a, _, bad) = one_step(cx, &p, |cx| app_frame(cx, p.view()));
    assert_eq!((a.all(), bad), (0, vec![]), "the app's frame");
    let seen = page_quads(cx, p.w());
    // A fresh draw of everything to compare with.
    cx.update_window(p.w(), |_, window, _| window.refresh()).expect("the window");
    cx.run_until_parked();
    assert_eq!(page_quads(cx, p.w()), seen, "what was seen is what a fresh draw shows");
    let wrong = unreached(cx, &p);
    assert!(wrong.is_empty(), "blocks not reached at their middle: {wrong:?}");
}

#[gpui_kit::test]
fn i9_the_12_01_sequence(cx: &mut TestAppContext) {
    i9(cx, false);
}

#[gpui_kit::test]
fn i9_the_12_01_sequence_block_ports(cx: &mut TestAppContext) {
    i9(cx, true);
}

/// I10: no nested cache. Through values, the dock, the head, a neighbour's
/// words, beats and the app's frames, both variants: no page view drawn
/// inside another, and every page view drawn in round 1 (the root's
/// deferral, a pane's level). And the source: a page view is cached in one
/// place (`page::timed`), and drawn apart only in the fixture.
#[gpui_kit::test]
fn i10_no_nested_cache(cx: &mut TestAppContext) {
    let (p, _, _) = split_page(cx, "i10", Level::Full, BLOCKS);
    start_stream(cx, &p);
    for ports in [false, true] {
        block_ports(cx, &p, ports);
        for k in 0..20 {
            value(cx, &p.page, k % BLOCKS);
            stream_dock(cx, &p.page);
            head_line(cx, &p.page);
            settle(cx, p.w(), 4);
            heard(cx, p.w(), p.view(), vec![word(k)]);
            beat_only(cx, p.w());
            app_frame(cx, p.view());
        }
    }
    let (nested, rounds) = p.page.read_with(cx, |pg, _| {
        let all = [Which::Head, Which::Grid, Which::Dock].into_iter().chain((0..BLOCKS).map(Which::Block));
        (pg.gate.nested.borrow().clone(), all.map(|w| (w, pg.gate.round(w))).collect::<Vec<_>>())
    });
    assert!(nested.is_empty(), "page views drawn inside another: {nested:?}");
    assert!(rounds.iter().all(|(_, r)| *r == Some(1)), "every page view in round 1: {rounds:?}");
    let src = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/page.rs")).expect("page.rs");
    let code: Vec<&str> = src.lines().map(|l| l.split("//").next().unwrap_or("")).collect();
    let cached: Vec<_> = code.iter().enumerate().filter(|(_, l)| l.contains(".cached(")).map(|(n, _)| n + 1).collect();
    assert_eq!(cached.len(), 1, "one `.cached(` in page.rs (`timed`): lines {cached:?}");
    let timed_at = code.iter().position(|l| l.contains("fn timed(")).expect("fn timed");
    assert!(cached[0] > timed_at && cached[0] < timed_at + 4, "it is `timed`'s");
    let apart: Vec<_> = code.iter().enumerate().filter(|(_, l)| l.contains("views::apart(")).map(|(n, _)| n).collect();
    assert_eq!(apart.len(), 1, "one `views::apart(` in page.rs: the fixture's");
    assert!(code[apart[0] - 2].contains("if p.gate.flat.get()") && code[apart[0] - 3].contains("#[cfg(test)]"), "only the fixture's");
}

/// Shady's first correction: every cached view the root draws is drawn in
/// full in a frame (prepainted and painted) or not at all. A wrapper that
/// prepaints a view and skips its paint is caught.
#[gpui_kit::test]
fn a_view_prepainted_and_not_painted_is_caught(cx: &mut TestAppContext) {
    let p = page_window(cx, "paired", (1440., 900.), BLOCKS);
    warm(cx, &p);
    let gate = p.gate(cx);
    let d0 = draws(cx, p.view());
    gate.skip_paint.set(Some(Which::Dock));
    app_frame(cx, p.view());
    stream_dock(cx, &p.page);
    settle(cx, p.w(), 4);
    gate.skip_paint.set(None);
    let bad = gate.unpaired(d0 + 1);
    assert!(!bad.is_empty() && bad.iter().all(|b| b.contains("Dock")), "the dock prepainted, not painted: caught ({bad:?})");
    let d1 = draws(cx, p.view());
    app_frame(cx, p.view());
    value(cx, &p.page, 3);
    settle(cx, p.w(), 4);
    assert_eq!(gate.unpaired(d1 + 1), Vec::<String>::new(), "drawn in full again");
}

/// Hidden, a page is drawn by nothing (its views' states go); shown again,
/// each view renders once, afresh, and is drawn in full.
#[gpui_kit::test]
fn a_page_hidden_and_shown_again(cx: &mut TestAppContext) {
    let p = page_window(cx, "reshown", (1440., 900.), BLOCKS);
    warm(cx, &p);
    let gate = p.gate(cx);
    press(cx, p.w(), crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
    assert_eq!(p.view().read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::Usage), "Usage in the pane");
    let last = gate.last_frame();
    for _ in 0..3 {
        app_frame(cx, p.view());
        beat_only(cx, p.w());
    }
    assert_eq!(gate.last_frame(), last, "hidden: no page view drawn");
    assert!(painted(cx, p.w(), "page-grid").is_none(), "hidden: nothing of it painted");
    let (c0, d0) = (counts(cx, &p.page), draws(cx, p.view()));
    cx.update_window(p.w(), |_, window, cx| p.view().update(cx, |v, cx| v.open_page(BLOCKS, window, cx))).expect("the window");
    wait(cx, p.w(), p.view(), 1000);
    assert_eq!(counts(cx, &p.page).since(&c0), Counts::with(1, 1, 1, vec![1; BLOCKS]), "shown: one fresh render each");
    assert_eq!(each_frame_drew_the_page(cx, &p, d0 + 1), Vec::<String>::new());
    let wrong = unreached(cx, &p);
    assert!(wrong.is_empty(), "blocks not reached: {wrong:?}");
}

/// Visited or dropped, its slot wholly outside its clip (a pane squeezed
/// to nothing as it goes): the port draws none of its views, and nothing of
/// the page is painted, in a frame where the app's view replays (its slot
/// kept); drawn in full again once the app lays it out in its clip.
#[gpui_kit::test]
fn a_slot_outside_its_clip_draws_nothing(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let p = page_window(cx, &format!("clipped-out-{ports}"), (1440., 900.), BLOCKS);
        block_ports(cx, &p, ports);
        warm(cx, &p);
        let gate = p.gate(cx);
        let slot = p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the page's pane");
        p.page.read_with(cx, |pg, _| pg.slot.clip_to(gpui_kit::Bounds::new(slot.origin, gpui_kit::size(px(0.), px(0.)))));
        assert!(!p.page.read_with(cx, |pg, _| pg.slot.shown()), "the slot outside its clip");
        let last = gate.last_frame();
        let d0 = draws(cx, p.view());
        beat_only(cx, p.w());
        assert!(draws(cx, p.view()) > d0, "a frame drawn");
        assert_eq!(gate.last_frame(), last, "ports {ports}: no page view drawn: {:?}", gate.frames_since(last + 1));
        assert!(painted(cx, p.w(), "page-grid").is_none(), "nothing of it painted");
        let d1 = draws(cx, p.view());
        app_frame(cx, p.view());
        assert!(p.page.read_with(cx, |pg, _| pg.slot.shown()), "laid out in its clip again");
        assert_eq!(each_frame_drew_the_page(cx, &p, d1), Vec::<String>::new());
        close(cx, p);
    }
}

/// A page's pane closing: from the close on no page view is drawn (the
/// closing share carries no view tab, as a view pane's on main: it draws
/// its ground), its slot is cleared, so no port draws it, and what was
/// drawn was drawn in full; the page drawn again when it is opened.
#[gpui_kit::test]
fn a_closing_pane_draws_no_page(cx: &mut TestAppContext) {
    let (p, mine, _) = split_page(cx, "closing", Level::Full, BLOCKS);
    warm(cx, &p);
    let gate = p.gate(cx);
    let d0 = draws(cx, p.view());
    p.view().update(cx, |v, cx| {
        v.in_pane(mine, |v| {
            assert_eq!(v.model.tabs.view(), Some(Kind::Page), "the page's pane");
            v.close_pane();
        });
        cx.notify();
    });
    let mut flight = 0;
    for _ in 0..200 {
        wait(cx, p.w(), p.view(), 7);
        if p.view().read_with(cx, |v, _| v.panes.flight.is_none()) {
            break;
        }
        flight += 1;
    }
    assert!(flight > 2, "the close flew ({flight} steps)");
    assert_eq!(gate.unpaired(d0 + 1), Vec::<String>::new(), "drawn in full or not at all");
    let drawn: Vec<_> = gate.frames_since(d0 + 1).into_keys().collect();
    assert!(drawn.is_empty(), "no page view drawn from the close on: {drawn:?}");
    assert!(p.page.read_with(cx, |pg, _| !pg.slot.shown()), "no slot left: no port");
    let d1 = draws(cx, p.view());
    open_page(cx, &p.pg, BLOCKS);
    assert_eq!(each_frame_drew_the_page(cx, &p, d1), Vec::<String>::new(), "opened again: drawn in full");
    let wrong = unreached(cx, &p);
    assert!(wrong.is_empty(), "blocks not reached: {wrong:?}");
}

/// The window resized (the page's pane with it): the port follows its
/// slot, each view drawn in full every frame, every block reached where it
/// now is, and nothing drawn past the pane.
#[gpui_kit::test]
fn a_resized_pane_carries_its_page(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let p = page_window(cx, &format!("resize-{ports}"), (1440., 900.), BLOCKS);
        block_ports(cx, &p, ports);
        warm(cx, &p);
        let gate = p.gate(cx);
        let (d0, before) = (draws(cx, p.view()), p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the slot"));
        gpui_kit::VisualTestContext::from_window(p.w(), cx).simulate_resize(gpui_kit::size(px(1280.), px(820.)));
        land(cx, &p.pg);
        settle(cx, p.w(), 8);
        let after = p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the slot");
        assert_ne!(before, after, "the pane resized");
        assert_eq!(gate.unpaired(d0 + 1), Vec::<String>::new(), "drawn in full every frame");
        assert_eq!(each_frame_drew_the_page(cx, &p, d0), Vec::<String>::new());
        let grid = painted(cx, p.w(), "page-grid").expect("the grid");
        assert!(
            grid.right() <= after.right() + px(0.5) && grid.bottom() <= after.bottom() + px(0.5),
            "inside its pane: {grid:?} {after:?}"
        );
        let wrong = unreached(cx, &p);
        assert!(wrong.is_empty(), "block ports {ports}: blocks not reached: {wrong:?}");
        close(cx, p);
    }
}

// ── I5, I6: timings (release: the PR body's runs) ─────────────────────

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

/// p50, p99 and the largest, in ms, and how many.
fn spread(mut ns: Vec<u64>) -> (f64, f64, f64, usize) {
    assert!(!ns.is_empty(), "nothing timed");
    ns.sort_unstable();
    let at = |q: f64| ns[((ns.len() - 1) as f64 * q).round() as usize];
    (ms(at(0.5)), ms(at(0.99)), ms(*ns.last().unwrap()), ns.len())
}

/// The port's frames since `from` (its samples' index) in which no page
/// view rendered: (the port's own work, its views' share).
fn reuse_samples(gate: &pages::Gate, from: usize) -> (Vec<u64>, Vec<u64>) {
    let s = gate.samples.borrow();
    let reuse: Vec<_> = s[from..].iter().filter(|s| !s.rendered).copied().collect();
    (reuse.iter().map(|s| s.total_ns - s.views_ns).collect(), reuse.iter().map(|s| s.total_ns).collect())
}

/// I5: the root's added work with the page on screen, in frames where
/// nothing of it changed (the app's own frames): the port's build,
/// layout, prepaint and paint, its views' copies apart. And the app's own
/// render with the page in the pane against the same window with Usage
/// there. Printed; both variants.
#[gpui_kit::test]
#[ignore]
fn i5_the_ports_work(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let p = page_window(cx, &format!("i5-{ports}"), (1440., 900.), BLOCKS);
        block_ports(cx, &p, ports);
        warm(cx, &p);
        let gate = p.gate(cx);
        let from = gate.samples.borrow().len();
        crate::page::APP_NS.with(|v| *v.borrow_mut() = Some(Vec::new()));
        for _ in 0..1000 {
            app_frame(cx, p.view());
        }
        let with_page = spread(crate::page::APP_NS.with(|v| v.borrow_mut().take().unwrap_or_default()));
        let (own, total) = reuse_samples(&gate, from);
        let (o50, o99, omax, n) = spread(own);
        let (t50, t99, tmax, _) = spread(total);
        println!(
            "i5_port (block ports {ports}): own work p50 {o50:.4} p99 {o99:.4} max {omax:.4} ms; with its views' copies p50 {t50:.4} p99 {t99:.4} max {tmax:.4} ms; over {n} reuse frames"
        );
        press(cx, p.w(), crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
        assert_eq!(p.view().read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::Usage), "Usage in the pane");
        warm(cx, &p);
        crate::page::APP_NS.with(|v| *v.borrow_mut() = Some(Vec::new()));
        for _ in 0..1000 {
            app_frame(cx, p.view());
        }
        let with_usage = spread(crate::page::APP_NS.with(|v| v.borrow_mut().take().unwrap_or_default()));
        println!(
            "i5_app (block ports {ports}): own render+layout+prepaint with the page p50 {:.4} p99 {:.4} max {:.4} ms; with Usage p50 {:.4} p99 {:.4} max {:.4} ms; difference p50 {:+.4} p99 {:+.4} ms",
            with_page.0,
            with_page.1,
            with_page.2,
            with_usage.0,
            with_usage.1,
            with_usage.2,
            with_page.0 - with_usage.0,
            with_page.1 - with_usage.1
        );
        close(cx, p);
    }
}

/// I6: reusing the dense page while a neighbour streams: the port's whole
/// work in a frame no page view rendered (its views' copies included);
/// and the whole window's word frame with the dense page against the same
/// window with an empty page, the two windows' words alternating. And the
/// render of the grid (all its blocks) and of a block alone, for R4.
/// Printed; both variants.
#[gpui_kit::test]
#[ignore]
fn i6_reusing_the_dense_page(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let (dense, _, _) = split_page(cx, &format!("i6-dense-{ports}"), Level::Reduced, BLOCKS);
        let (empty, _, _) = split_page(cx, &format!("i6-empty-{ports}"), Level::Reduced, 0);
        for p in [&dense, &empty] {
            block_ports(cx, p, ports);
            start_stream(cx, p);
            warm(cx, p);
        }
        let gate = dense.gate(cx);
        let from = gate.samples.borrow().len();
        let frame = |cx: &mut TestAppContext, p: &Pg, k: usize| {
            let (seq, sid) = super::answer_tests::attachment(cx, p.view());
            let e = word(k);
            let ev = synaps_client::protocol::decode_event(&e).expect("a word");
            let batch = vec![synaps_client::Event::session(seq, sid, 0, ev, std::sync::Arc::new(e))];
            let t = std::time::Instant::now();
            // The update flushes, and the test window draws there.
            p.view().update(cx, |v, cx| v.apply_batch(batch, cx));
            let ns = t.elapsed().as_nanos() as u64;
            settle(cx, p.w(), 4);
            ns
        };
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for k in 0..1200 {
            let (x, y) = (frame(cx, &dense, k), frame(cx, &empty, k));
            if k >= 100 {
                a.push(x);
                b.push(y);
            }
        }
        let (_, total) = reuse_samples(&gate, from);
        let (r50, r99, rmax, rn) = spread(total);
        let (da, db) = (spread(a), spread(b));
        println!("i6_port (block ports {ports}): reusing the dense page p50 {r50:.4} p99 {r99:.4} max {rmax:.4} ms over {rn} frames");
        println!(
            "i6_window (block ports {ports}): a word's frame with the dense page p50 {:.4} p99 {:.4} max {:.4} ms; with an empty page p50 {:.4} p99 {:.4} max {:.4} ms; difference p50 {:+.4} p99 {:+.4} ms",
            da.0,
            da.1,
            da.2,
            db.0,
            db.1,
            db.2,
            da.0 - db.0,
            da.1 - db.1
        );
        // What a value costs: the grid's render with its blocks, or a
        // block's alone (the port's frame, its views' renders in it).
        let from = gate.samples.borrow().len();
        for k in 0..400 {
            value(cx, &dense.page, k % BLOCKS);
            settle(cx, dense.w(), 4);
        }
        let rendered: Vec<u64> = gate.samples.borrow()[from..].iter().filter(|s| s.rendered).map(|s| s.total_ns).collect();
        let (v50, v99, vmax, vn) = spread(rendered);
        println!(
            "i6_value (block ports {ports}): the port's frame a value renders in p50 {v50:.4} p99 {v99:.4} max {vmax:.4} ms over {vn}"
        );
        close(cx, dense);
        close(cx, empty);
    }
}

// ── step 2: the chart in one paint layer ──────────────────────────────

/// The grid drawn again as it is (its blocks with it), `layered` or not.
fn grid_again(cx: &mut TestAppContext, p: &Pg, layered: bool) {
    let grid = p.page.read_with(cx, |pg, _| {
        pg.gate.layered.set(layered);
        pg.grid.clone()
    });
    grid.update(cx, |_, cx| cx.notify());
    settle(cx, p.w(), 8);
}

/// Step 2 (Shady's stock `paint_layer` experiment): each block's chart, its
/// non-overlapping quads, is painted in one paint layer, a draw of the
/// grid's one layer a block; off, none.
#[gpui_kit::test]
fn the_chart_paints_in_one_layer(cx: &mut TestAppContext) {
    let p = page_window(cx, "chart-layer", (1440., 900.), BLOCKS);
    warm(cx, &p);
    let gate = p.gate(cx);
    gate.chart_layers.set(0);
    grid_again(cx, &p, true);
    assert_eq!(gate.chart_layers.get(), BLOCKS as u64, "one layer a block's chart");
    gate.chart_layers.set(0);
    grid_again(cx, &p, false);
    assert_eq!(gate.chart_layers.get(), 0, "off: quad by quad");
    close(cx, p);
}

/// What the window's quads show: each quad (its place, what of it shows,
/// its fill) sorted, and every two that overlap where they show, which is
/// painted over which (the quads' draw sequence: GPUI sorts them by order,
/// stably).
fn picture(cx: &mut TestAppContext, w: AnyWindowHandle) -> (Vec<String>, Vec<(String, String, bool)>) {
    let qs = quads(cx, w);
    let key = |q: &Painted| format!("{:?} {:?} {:?}", q.bounds, q.shown, q.solid);
    let mut keys: Vec<String> = qs.iter().map(key).collect();
    keys.sort();
    // Pairs that overlap, found cell by cell (16 px).
    let mut cells: std::collections::HashMap<(i32, i32), Vec<usize>> = std::collections::HashMap::new();
    for (i, q) in qs.iter().enumerate() {
        let Some([x0, y0, x1, y1]) = q.shown else { continue };
        for cx_ in (x0 / 16.).floor() as i32..=(x1 / 16.).floor() as i32 {
            for cy in (y0 / 16.).floor() as i32..=(y1 / 16.).floor() as i32 {
                cells.entry((cx_, cy)).or_default().push(i);
            }
        }
    }
    let over = |a: [f32; 4], b: [f32; 4]| a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3]);
    let mut pairs = std::collections::BTreeSet::new();
    for ids in cells.values() {
        for (n, &i) in ids.iter().enumerate() {
            for &j in &ids[n + 1..] {
                let (a, b) = (&qs[i], &qs[j]);
                if !over(a.shown.unwrap(), b.shown.unwrap()) {
                    continue;
                }
                let (ka, kb) = (key(a), key(b));
                if ka == kb {
                    continue;
                }
                // (lower key, higher key, the lower key's painted first)
                pairs.insert(if ka < kb { (ka, kb, i < j) } else { (kb, ka, j < i) });
            }
        }
    }
    (keys, pairs.into_iter().collect())
}

/// Step 2: the chart in its layer shows what its quads did one by one: the
/// same quads, and every two that overlap painted in the same sequence.
/// Quads only, test text, one frame: the quads in every case are
/// [`a_layered_chart_draws_the_same_quads_in_every_case`]'s; the whole
/// scene (glyphs, every class) and its pixels, `page_stills`'.
#[gpui_kit::test]
fn a_layered_chart_shows_what_its_quads_did(cx: &mut TestAppContext) {
    let p = page_window(cx, "layered-same", (1440., 900.), BLOCKS);
    warm(cx, &p);
    grid_again(cx, &p, true);
    let (layered, lp) = picture(cx, p.w());
    grid_again(cx, &p, false);
    let (quads_, qp) = picture(cx, p.w());
    let chart = (0..BLOCKS).map(|i| format!("{:?}", Some(fill_of(Surface::Block(i))))).collect::<Vec<_>>();
    let charts = |k: &Vec<String>| k.iter().filter(|k| chart.iter().any(|c| k.ends_with(c.as_str()))).count();
    assert!(charts(&layered) >= BLOCKS * pages::CHART, "the charts' quads are in the picture: {}", charts(&layered));
    assert_eq!(layered.len(), quads_.len(), "as many quads");
    assert!(layered == quads_, "the same quads");
    let only = |a: &Vec<(String, String, bool)>, b: &Vec<(String, String, bool)>| {
        a.iter().filter(|x| b.binary_search(x).is_err()).take(5).cloned().collect::<Vec<_>>()
    };
    assert!(lp == qp, "the same overlaps, the same way up: layered only {:?}; quads only {:?}", only(&lp, &qp), only(&qp, &lp));
    num("step 2 layered = quads", (layered.len(), lp.len()));
    close(cx, p);
}

/// The page's quads in its two ways (the chart layered and quad by quad)
/// in each case: the page's own frame (the grid rendered), and the frame
/// after it (the port reused, the app's view rendered). Each case is the
/// same [`picture`] either way, and the reused frame the rendered one's.
/// Cases: the page at 1440 × 900; narrow (1000 × 700: the grid clipped
/// by its pane); the grid scrolled (its rows cut at the scroll's edge);
/// the dock's menu open over it; the app's command palette over it.
/// Quads only (the test platform has no glyphs, and GPUI shows a test only
/// its quads): every class, glyphs and the pixels are `page_stills`'.
#[gpui_kit::test]
fn a_layered_chart_draws_the_same_quads_in_every_case(cx: &mut TestAppContext) {
    let p = page_window(cx, "same-quads", (1440., 900.), BLOCKS);
    warm(cx, &p);
    let gate = p.gate(cx);
    let both = |cx: &mut TestAppContext, case: &str| {
        let mut got = Vec::new();
        for layered in [true, false] {
            grid_again(cx, &p, layered);
            let fresh = picture(cx, p.w());
            let n = gate.samples.borrow().len();
            app_frame(cx, p.view());
            settle(cx, p.w(), 4);
            let s = gate.samples.borrow()[n..].to_vec();
            assert!(!s.is_empty() && s.iter().all(|s| !s.rendered), "{case}: the next frame reused the page: {s:?}");
            let reused = picture(cx, p.w());
            assert!(reused == fresh, "{case}, layered {layered}: the reused frame shows the rendered one's");
            got.push(fresh);
        }
        let ((lk, lp), (qk, qp)) = (&got[0], &got[1]);
        assert!(lk == qk, "{case}: the same quads either way ({} and {})", lk.len(), qk.len());
        assert!(lp == qp, "{case}: the same overlaps, the same way up ({} and {} pairs)", lp.len(), qp.len());
        let chart = format!("{:?}", Some(fill_of(Surface::Block(0))));
        assert!(lk.iter().any(|k| k.ends_with(&chart)), "{case}: a chart's quads in it");
        num(&format!("step 3a quads {case}"), (lk.len(), lp.len()));
    };
    both(cx, "full");
    gpui_kit::VisualTestContext::from_window(p.w(), cx).simulate_resize(gpui_kit::size(px(1000.), px(700.)));
    land(cx, &p.pg);
    settle(cx, p.w(), 8);
    both(cx, "narrow");
    gpui_kit::VisualTestContext::from_window(p.w(), cx).simulate_resize(gpui_kit::size(px(1440.), px(900.)));
    land(cx, &p.pg);
    settle(cx, p.w(), 8);
    let at = p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the slot");
    wheel(cx, p.w(), point(at.left() + px(200.), at.top() + px(HEAD_H + 300.)), 150.);
    settle(cx, p.w(), 8);
    let off = p.page.read_with(cx, |pg, cx| pg.grid.read(cx).scroll.offset().y);
    assert!(off < px(-10.), "the grid scrolled: {off:?}");
    both(cx, "scrolled");
    let dock = p.page.read_with(cx, |pg, _| pg.dock.clone());
    dock.update(cx, |d, cx| {
        d.menu = true;
        cx.notify();
    });
    settle(cx, p.w(), 8);
    both(cx, "menu");
    dock.update(cx, |d, cx| {
        d.menu = false;
        cx.notify();
    });
    settle(cx, p.w(), 8);
    cx.update_window(p.w(), |_, window, cx| p.view().update(cx, |v, cx| v.open_palette(crate::palette::Mode::Commands, window, cx)))
        .expect("the window");
    settle(cx, p.w(), 8);
    both(cx, "palette");
    close(cx, p);
}

// ── step 2: the timings (release; POLICY.md) ──────────────────────────

/// A drive's frames in one window: the port's (total, views, rendered)
/// and the window's whole draws (GPUI's own `Window::draw` time).
struct Pop {
    port: Vec<pages::PortSample>,
    draws: Option<gpui_kit::FrameDurationSnapshot>,
    app: Vec<u64>,
    /// GPUI's record of each of its draws ([`Draws`]).
    frames: Vec<gpui_kit::FrameTiming>,
}

fn draw_times(cx: &mut TestAppContext, w: AnyWindowHandle) -> gpui_kit::FrameDurationSnapshot {
    cx.update_window(w, |_, window, _| window.frame_duration_snapshot()).expect("the window")
}

/// Blocks of 50 steps on each window in turn (`order`), the first block
/// of each its warm-up: each window's port samples, draws and the app's
/// own render+layout+prepaint ([`crate::page::APP_NS`]).
fn drive(cx: &mut TestAppContext, wins: &[&Pg], blocks: usize, step: &mut dyn FnMut(&mut TestAppContext, &Pg, usize)) -> Vec<Pop> {
    let mut pops: Vec<Pop> = wins.iter().map(|_| Pop { port: Vec::new(), draws: None, app: Vec::new(), frames: Vec::new() }).collect();
    let mut dr = Draws::new();
    let mut k = 0;
    for b in 0..blocks {
        for (wi, p) in wins.iter().enumerate() {
            let gate = p.gate(cx);
            let from = gate.samples.borrow().len();
            let before = draw_times(cx, p.w());
            dr.take(p.w());
            crate::page::APP_NS.with(|v| *v.borrow_mut() = Some(Vec::new()));
            for _ in 0..50 {
                step(cx, p, k);
                k += 1;
            }
            let app = crate::page::APP_NS.with(|v| v.borrow_mut().take().unwrap_or_default());
            let after = draw_times(cx, p.w());
            let frames = dr.take(p.w());
            if b == 0 {
                continue;
            }
            let pop = &mut pops[wi];
            pop.port.extend(gate.samples.borrow()[from..].iter().copied());
            pop.app.extend(app);
            pop.frames.extend(frames);
            let mut d = after.draw_duration_histogram.clone();
            d.subtract(&before.draw_duration_histogram).expect("the draws since");
            match &mut pop.draws {
                Some(acc) => acc.draw_duration_histogram.add(&d).expect("the draws"),
                None => {
                    let mut acc = after.clone();
                    acc.draw_duration_histogram = d;
                    pop.draws = Some(acc);
                }
            }
        }
    }
    pops
}

/// One line a measure: `STEP2|text|drive|window|measure|n|p50|p99|max` (ms).
fn row(text: &str, drive: &str, win: &str, what: &str, ns: Vec<u64>) {
    if ns.is_empty() {
        println!("STEP2|{text}|{drive}|{win}|{what}|0|-|-|-");
        return;
    }
    let (p50, p99, max, n) = spread(ns);
    println!("STEP2|{text}|{drive}|{win}|{what}|{n}|{p50:.4}|{p99:.4}|{max:.4}");
}

/// A drive's rows: the port's frames where no page view rendered (reuse)
/// or where one did (fresh), its own work in the reuse frames, the app's
/// own, and the window's draws (hdrhistogram quantiles, 3 figures).
fn rows(text: &str, drive: &str, names: &[&str], pops: Vec<Pop>) {
    for (name, pop) in names.iter().zip(pops) {
        let reuse: Vec<_> = pop.port.iter().filter(|s| !s.rendered).collect();
        row(text, drive, name, "port_reuse", reuse.iter().map(|s| s.total_ns).collect());
        row(text, drive, name, "port_reuse_own", reuse.iter().map(|s| s.total_ns - s.views_ns).collect());
        row(text, drive, name, "port_fresh", pop.port.iter().filter(|s| s.rendered).map(|s| s.total_ns).collect());
        if !pop.app.is_empty() {
            row(text, drive, name, "app_own", pop.app);
        }
        if let Some(d) = pop.draws {
            let h = &d.draw_duration_histogram;
            if !h.is_empty() {
                println!(
                    "STEP2|{text}|{drive}|{name}|window_draw|{}|{:.4}|{:.4}|{:.4}",
                    h.len(),
                    ms(h.value_at_quantile(0.5)),
                    ms(h.value_at_quantile(0.99)),
                    ms(h.max())
                );
            }
        }
        phase_rows(text, drive, name, "", &pop.frames);
    }
}

fn ns(d: std::time::Duration) -> u64 {
    d.as_nanos() as u64
}

/// The draws' rows from GPUI's record of each (exact, not the
/// histogram's 3 figures): the whole draw, and its phases (the views'
/// render and layout requests; layout and prepaint, deferred draws
/// included; paint; the rest: the scene's finish and sort, the frame's
/// swap). `at` names a step's frames.
fn phase_rows(text: &str, drive: &str, win: &str, at: &str, f: &[gpui_kit::FrameTiming]) {
    if f.is_empty() {
        return;
    }
    let ph = |t: &gpui_kit::FrameTiming| [ns(t.phases.request_layout), ns(t.phases.prepaint), ns(t.phases.paint)];
    let rest = |t: &gpui_kit::FrameTiming| ns(t.draw_duration()).saturating_sub(ph(t).iter().sum());
    row(text, drive, win, &format!("draw{at}"), f.iter().map(|t| ns(t.draw_duration())).collect());
    for (i, what) in ["ph_layout", "ph_prepaint", "ph_paint"].iter().enumerate() {
        row(text, drive, win, &format!("{what}{at}"), f.iter().map(|t| ph(t)[i]).collect());
    }
    row(text, drive, win, &format!("ph_rest{at}"), f.iter().map(rest).collect());
}

// ── step 3a: each draw recorded and tagged ────────────────────────────

/// GPUI's record of each window draw (its profiler's trace: when the draw
/// began and ended, and its phases): the draws since the last look. The
/// trace is the process's, so timing tests only (one test at a time).
/// Recording costs the draw nothing: GPUI takes the end time first.
struct Draws(gpui_kit::FrameTimingCollector);

impl Draws {
    fn new() -> Self {
        gpui_kit::set_trace_enabled(true);
        Draws(gpui_kit::FrameTimingCollector::new())
    }

    /// Window `w`'s draws since the last look.
    fn take(&mut self, w: AnyWindowHandle) -> Vec<gpui_kit::FrameTiming> {
        self.0
            .collect_unseen()
            .into_iter()
            .filter_map(|e| match e {
                gpui_kit::FrameEvent::Draw(t) if t.window_id == w.window_id() => Some(t),
                _ => None,
            })
            .collect()
    }
}

/// A draw and what it was: the step that made it and what the step saw
/// (`step/view on screen/app rendered/view pane rendered/the page port's
/// frame`, and `xN` when the step drew N frames), and the port's frame.
#[derive(Clone)]
struct Tagged {
    tag: String,
    draw: gpui_kit::FrameTiming,
    port: Option<pages::PortSample>,
}

/// The page's port's frames so far: its gate and how many.
fn port_mark(cx: &mut TestAppContext, view: &Entity<AppView>) -> Option<(std::rc::Rc<pages::Gate>, usize)> {
    let page = view.read_with(cx, |v, _| v.page.clone())?;
    let gate = page.read_with(cx, |p, _| p.gate.clone());
    let n = gate.samples.borrow().len();
    Some((gate, n))
}

/// `f` run, then each draw it made in window `w`, tagged `step` with what
/// it saw: the view on screen after it, whether the app's view rendered
/// (its frames), whether a view pane did (its render time moved), and the
/// page port's frame for each draw when the port drew in each (fresh: a
/// page view rendered; `reuse`; `none`: the port didn't draw). A page made
/// by `f` counts from its first frame. How many draws.
fn bracket(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    dr: &mut Draws,
    step: &str,
    out: &mut Vec<Tagged>,
    f: impl FnOnce(&mut TestAppContext),
) -> usize {
    let (a0, u0, p0) = (frames(cx, view), view.read_with(cx, |v, _| v.fx.pane_ns.get()), port_mark(cx, view));
    dr.take(w);
    f(cx);
    let draws = dr.take(w);
    let dest = match view.read_with(cx, |v, _| v.model.tabs.view()) {
        Some(Kind::Page) => "page",
        Some(Kind::Usage) => "usage",
        Some(_) => "view",
        None => "session",
    };
    let app = u8::from(frames(cx, view) != a0);
    let pane = u8::from(view.read_with(cx, |v, _| v.fx.pane_ns.get()) != u0);
    let ports: Vec<pages::PortSample> = match (port_mark(cx, view), p0) {
        (Some((g, _)), Some((g0, n))) if std::rc::Rc::ptr_eq(&g, &g0) => g.samples.borrow()[n..].to_vec(),
        (Some((g, _)), _) => g.samples.borrow().clone(),
        (None, _) => Vec::new(),
    };
    let n = draws.len();
    let mapped = ports.len() == n;
    for (i, draw) in draws.into_iter().enumerate() {
        let port = mapped.then(|| ports[i]);
        let pt = match port {
            Some(s) if s.rendered => "fresh",
            Some(_) => "reuse",
            None if ports.is_empty() => "none",
            None => "port?",
        };
        let many = if n > 1 { format!("/x{n}") } else { String::new() };
        out.push(Tagged { tag: format!("{step}/{dest}/app{app}/pane{pane}/{pt}{many}"), draw, port });
    }
    n
}

/// The frames the window asks for, one bracket each, a 144 Hz frame on
/// both clocks before each (a transition's motion moves as it would on
/// screen), until it asks for none (at most `max`).
fn next_frames(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    view: &Entity<AppView>,
    dr: &mut Draws,
    step: &str,
    out: &mut Vec<Tagged>,
    max: usize,
) {
    let dt = std::time::Duration::from_micros(6944);
    for _ in 0..max {
        let mut ran = 0;
        bracket(cx, w, view, dr, step, out, |cx| {
            view.read_with(cx, |v, _| v.fx.set_clock(v.fx.tick() + dt));
            cx.executor().advance_clock(dt);
            cx.run_until_parked();
            ran = cx.update_window(w, |_, window, cx| window.simulate_next_frame(cx)).expect("the window");
            cx.run_until_parked();
        });
        if ran == 0 {
            return;
        }
    }
}

/// A round trip on a page that is kept: Usage shown by its key, then the
/// frames it asks for, 144 Hz apart; the page shown again (`open_page`:
/// the same page), its frames, then a second on both clocks (anything
/// still moving played out: `page:clock`).
fn round_trip(cx: &mut TestAppContext, p: &Pg, dr: &mut Draws, out: &mut Vec<Tagged>) {
    let (w, view) = (p.w(), p.view().clone());
    let usage = crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1;
    // The key, down and up (no frames after it: those are `usage:next`'s).
    bracket(cx, w, &view, dr, "usage:switch", out, |cx| {
        super::keys_tests::down(cx, w, usage);
        super::keys_tests::up(cx, w, usage);
        cx.run_until_parked();
        crate::app::next_press();
    });
    next_frames(cx, w, &view, dr, "usage:next", out, 400);
    bracket(cx, w, &view, dr, "page:switch", out, |cx| {
        cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_page(BLOCKS, window, cx))).expect("the window");
        cx.run_until_parked();
    });
    next_frames(cx, w, &view, dr, "page:next", out, 400);
    bracket(cx, w, &view, dr, "page:clock", out, |cx| wait(cx, w, &view, 1000));
}

/// A step's tagged frames as rows: each tag's draws, and per step (its
/// tags together) the draws, their phases, and the port's fresh and
/// reused frames. And the slowest frames, each with its tag and phases
/// (`SLOW|text|drive|win|rank|draw|layout|prepaint|paint|rest|tag`).
fn tagged_rows(text: &str, drive: &str, win: &str, f: &[Tagged]) {
    let mut tags: Vec<&str> = f.iter().map(|t| t.tag.as_str()).collect();
    tags.sort_unstable();
    tags.dedup();
    for tag in tags {
        row(text, drive, win, &format!("draw@{tag}"), f.iter().filter(|t| t.tag == tag).map(|t| ns(t.draw.draw_duration())).collect());
    }
    let mut steps: Vec<&str> = f.iter().map(|t| t.tag.split('/').next().unwrap_or("")).collect();
    steps.sort_unstable();
    steps.dedup();
    for step in steps {
        let of: Vec<&Tagged> = f.iter().filter(|t| t.tag.split('/').next() == Some(step)).collect();
        let draws: Vec<gpui_kit::FrameTiming> = of.iter().map(|t| t.draw).collect();
        phase_rows(text, drive, win, &format!("@{step}"), &draws);
        for (what, fresh) in [("port_fresh", true), ("port_reuse", false)] {
            let s: Vec<u64> = of.iter().filter_map(|t| t.port).filter(|s| s.rendered == fresh).map(|s| s.total_ns).collect();
            if !s.is_empty() {
                row(text, drive, win, &format!("{what}@{step}"), s);
            }
        }
    }
    let mut slow: Vec<&Tagged> = f.iter().collect();
    slow.sort_by_key(|t| std::cmp::Reverse(t.draw.draw_duration()));
    for (rank, t) in slow.iter().take(12).enumerate() {
        let d = &t.draw;
        let p = [ns(d.phases.request_layout), ns(d.phases.prepaint), ns(d.phases.paint)];
        let all = ns(d.draw_duration());
        println!(
            "SLOW|{text}|{drive}|{win}|{rank}|{:.4}|{:.4}|{:.4}|{:.4}|{:.4}|{}",
            ms(all),
            ms(p[0]),
            ms(p[1]),
            ms(p[2]),
            ms(all.saturating_sub(p.iter().sum())),
            t.tag
        );
    }
}

/// S2-P2-1's warm round trips, `per` a block on each window in turn, the
/// first block of each its warm-up: each direction's frames apart, each
/// frame tagged ([`bracket`]).
fn trips(cx: &mut TestAppContext, text: &str, wins: &[&Pg], names: &[&str], blocks: usize, per: usize) {
    let mut dr = Draws::new();
    let mut all: Vec<Vec<Tagged>> = wins.iter().map(|_| Vec::new()).collect();
    for b in 0..blocks {
        for (wi, p) in wins.iter().enumerate() {
            let layered = p.gate(cx).layered.get();
            let mut out = Vec::new();
            for _ in 0..per {
                round_trip(cx, p, &mut dr, &mut out);
            }
            assert_eq!(p.gate(cx).layered.get(), layered, "the page kept");
            if b > 0 {
                all[wi].extend(out);
            }
        }
    }
    for (name, f) in names.iter().zip(all) {
        tagged_rows(text, "trip", name, &f);
    }
}

/// A first show (S2-P2-1): the page absent, made and opened in window
/// `w` (its build, `Page::make`, and its apply, the tab opened, timed
/// apart), then its frames to rest, tagged ([`bracket`]). (build, apply).
fn first_show(cx: &mut TestAppContext, w: AnyWindowHandle, view: &Entity<AppView>, dr: &mut Draws, out: &mut Vec<Tagged>) -> (u64, u64) {
    assert!(view.read_with(cx, |v, _| v.page.is_none()), "no page before the first show");
    let (mut build, mut apply) = (0, 0);
    bracket(cx, w, view, dr, "first:open", out, |cx| {
        cx.update_window(w, |_, window, cx| {
            view.update(cx, |v, cx| {
                let t = std::time::Instant::now();
                let page = pages::Page::make(v.fx.clone(), BLOCKS, window, cx);
                let t1 = std::time::Instant::now();
                v.page = Some(page);
                v.open_view(Kind::Page, cx);
                (build, apply) = (ns(t1 - t), ns(t1.elapsed()));
            })
        })
        .expect("the window");
        cx.run_until_parked();
    });
    next_frames(cx, w, view, dr, "first:next", out, 400);
    bracket(cx, w, view, dr, "first:clock", out, |cx| wait(cx, w, view, 1000));
    assert_eq!(view.read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::Page), "the page on screen");
    (build, apply)
}

/// `n` first shows of each kind, the process warm (its text system, the
/// fonts shaped and rasterized before): in a new window each
/// (`first_new`: the window's own glyphs only in its atlas), and in one
/// window, its page dropped and made again (`first_same`: its atlas holds
/// the page's glyphs). Rows: the build, the apply, each step's draws and
/// phases, the port's first frame, and each trial's draws to rest.
fn first_shows(cx: &mut TestAppContext, text: &str, n: usize) {
    let mut dr = Draws::new();
    for kind in ["first_new", "first_same"] {
        let (mut builds, mut applies, mut to_rest, mut out) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let same = (kind == "first_same").then(|| window(cx, &format!("s3-{text}-same"), (1440., 900.)));
        for k in 0..n + 2 {
            let fresh = same.is_none().then(|| window(cx, &format!("s3-{text}-new-{k}"), (1440., 900.)));
            let pg = same.as_ref().or(fresh.as_ref()).expect("a window");
            let (w, view) = (pg.w, pg.view.clone());
            if same.is_some() && view.read_with(cx, |v, _| v.page.is_some()) {
                // Usage on screen, the page dropped: the next is made anew.
                press(cx, w, crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
                settle(cx, w, 8);
                view.update(cx, |v, cx| {
                    v.page = None;
                    cx.notify();
                });
                settle(cx, w, 8);
            }
            for _ in 0..3 {
                app_frame(cx, &view);
                settle(cx, w, 4);
            }
            let mut mine = Vec::new();
            let (b, a) = first_show(cx, w, &view, &mut dr, &mut mine);
            // The first two are the kind's warm-up.
            if k >= 2 {
                builds.push(b);
                applies.push(a);
                to_rest.push(mine.iter().map(|t| ns(t.draw.draw_duration())).sum());
                out.extend(mine);
            }
            if let Some(pg) = fresh {
                let page = view.read_with(cx, |v, _| v.page.clone()).expect("its page");
                close(cx, Pg { pg, page });
            }
        }
        if let Some(pg) = same {
            let page = pg.view.read_with(cx, |v, _| v.page.clone()).expect("its page");
            close(cx, Pg { pg, page });
        }
        first_rows(text, kind, builds, applies, to_rest, &out);
    }
}

fn first_rows(text: &str, kind: &str, builds: Vec<u64>, applies: Vec<u64>, to_rest: Vec<u64>, out: &[Tagged]) {
    row(text, kind, "-", "build", builds);
    row(text, kind, "-", "apply", applies);
    row(text, kind, "-", "draws_to_rest", to_rest);
    tagged_rows(text, kind, "-", out);
}

/// One first show in a process that has drawn nothing else but its
/// window (`first_cold`: the page's glyphs neither shaped nor in an
/// atlas). The campaign runs it as a process of its own, again and again.
#[cfg(feature = "stills")]
fn first_cold(cx: &mut TestAppContext, text: &str) {
    let pg = window(cx, &format!("s3-{text}-cold"), (1440., 900.));
    let (w, view) = (pg.w, pg.view.clone());
    for _ in 0..3 {
        app_frame(cx, &view);
        settle(cx, w, 4);
    }
    let mut dr = Draws::new();
    let mut out = Vec::new();
    let (b, a) = first_show(cx, w, &view, &mut dr, &mut out);
    let rest = out.iter().map(|t| ns(t.draw.draw_duration())).sum();
    first_rows(text, "first_cold", vec![b], vec![a], vec![rest], &out);
    let page = view.read_with(cx, |v, _| v.page.clone()).expect("its page");
    close(cx, Pg { pg, page });
}

/// Step 2's drives (POLICY.md), each its own population, on the dense
/// page layered and not, and the empty page where it applies:
/// a neighbour's stream (I6, F9, F13's Neighbour case), the app's own
/// frames (I5), beat-only frames, a value (F2/F6), the grid scrolled, the
/// warm Usage↔page round trip (its two directions apart, each frame
/// tagged: step 3a), a resize (F6), and first shows (the page absent
/// before: step 3a). `STEP2_FIRST=B` runs each drive's unlayered window
/// first.
fn step2(cx: &mut TestAppContext, text: &str) {
    let b_first = std::env::var("STEP2_FIRST").as_deref() == Ok("B");
    let pick = |a: usize, b: usize| if b_first { [b, a] } else { [a, b] };
    // The clock's cost (the timers' overhead: ~24 reads a frame).
    let t = std::time::Instant::now();
    let mut x = t;
    for _ in 0..1_000_000 {
        x = std::hint::black_box(std::time::Instant::now());
    }
    println!("STEP2|{text}|clock|-|ns_per_read|1000000|{:.2}|-|-", (x - t).as_nanos() as f64 / 1e6);
    // The split windows: the page, the neighbour's session streaming.
    let (sl, _, _) = split_page(cx, &format!("s2-{text}-sl"), Level::Reduced, BLOCKS);
    let (su, _, _) = split_page(cx, &format!("s2-{text}-su"), Level::Reduced, BLOCKS);
    let (se, _, _) = split_page(cx, &format!("s2-{text}-se"), Level::Reduced, 0);
    su.gate(cx).layered.set(false);
    for p in [&sl, &su, &se] {
        let layered = p.gate(cx).layered.get();
        grid_again(cx, p, layered);
        start_stream(cx, p);
        warm(cx, p);
    }
    let split = [&sl, &su, &se];
    let names3 = ["layered", "unlayered", "empty"];
    let [a, b] = pick(0, 1);
    let order3 = [a, b, 2];
    let wins: Vec<&Pg> = order3.iter().map(|&i| split[i]).collect();
    let names: Vec<&str> = order3.iter().map(|&i| names3[i]).collect();
    let pops = drive(cx, &wins, 12, &mut |cx, p, k| word_frame(cx, p, k));
    rows(text, "stream", &names, pops);
    let pops = drive(cx, &wins, 12, &mut |cx, p, _| app_frame(cx, p.view()));
    rows(text, "app", &names, pops);
    let pops = drive(cx, &wins, 12, &mut |cx, p, _| beat_only(cx, p.w()));
    rows(text, "beat", &names, pops);
    let wins2: Vec<&Pg> = pick(0, 1).iter().map(|&i| split[i]).collect();
    let names2: Vec<&str> = pick(0, 1).iter().map(|&i| names3[i]).collect();
    let pops = drive(cx, &wins2, 8, &mut |cx, p, k| {
        value(cx, &p.page, k % BLOCKS);
        settle(cx, p.w(), 4);
    });
    rows(text, "value", &names2, pops);
    let pops = drive(cx, &wins2, 8, &mut |cx, p, k| {
        let at = p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the slot");
        let at = point(at.left() + px(200.), at.top() + px(HEAD_H + 300.));
        wheel(cx, p.w(), at, if k % 2 == 0 { 60. } else { -60. });
    });
    rows(text, "scroll", &names2, pops);
    for p in [sl, su, se] {
        close(cx, p);
    }
    // The single windows: the page shown again, and resized.
    let l1 = page_window(cx, &format!("s2-{text}-l1"), (1440., 900.), BLOCKS);
    let u1 = page_window(cx, &format!("s2-{text}-u1"), (1440., 900.), BLOCKS);
    grid_again(cx, &u1, false);
    for p in [&l1, &u1] {
        warm(cx, p);
    }
    let single = [&l1, &u1];
    let wins1: Vec<&Pg> = pick(0, 1).iter().map(|&i| single[i]).collect();
    trips(cx, text, &wins1, &names2, 3, 50);
    let pops = drive(cx, &wins1, 3, &mut |cx, p, k| {
        let s = if k % 2 == 0 { gpui_kit::size(px(1280.), px(820.)) } else { gpui_kit::size(px(1440.), px(900.)) };
        gpui_kit::VisualTestContext::from_window(p.w(), cx).simulate_resize(s);
        land(cx, &p.pg);
        settle(cx, p.w(), 8);
    });
    rows(text, "resize", &names2, pops);
    // I5's AppView row: the page against Usage in a window of its own,
    // their frames alternating.
    let q = page_window(cx, &format!("s2-{text}-q"), (1440., 900.), BLOCKS);
    press(cx, q.w(), crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
    assert_eq!(q.view().read_with(cx, |v, _| v.model.tabs.view()), Some(Kind::Usage), "Usage in the pane");
    warm(cx, &q);
    let both = [&l1, &q];
    let order: Vec<usize> = if b_first { vec![1, 0] } else { vec![0, 1] };
    let wins: Vec<&Pg> = order.iter().map(|&i| both[i]).collect();
    let names: Vec<&str> = order.iter().map(|&i| ["page", "usage"][i]).collect();
    let pops = drive(cx, &wins, 12, &mut |cx, p, _| app_frame(cx, p.view()));
    rows(text, "i5", &names, pops);
    for p in [l1, u1, q] {
        close(cx, p);
    }
    first_shows(cx, text, 20);
    gpui_kit::set_trace_enabled(false);
}

/// Step 2's drives with the test platform's text system (it shapes no
/// glyph sprites).
#[gpui_kit::test]
#[ignore]
fn step2_test_text(cx: &mut TestAppContext) {
    step2(cx, "test-text");
}

/// Step 2's drives with the real Linux text system: the app's fonts
/// shaped, their glyphs rasterized and painted. It links the real platform,
/// so, as find's stills, only with the `stills` feature:
/// `cargo test -p synaps-desktop --release --features stills -- --ignored
/// page_gate_tests::step2_real_text`.
#[cfg(feature = "stills")]
#[test]
#[ignore]
fn step2_real_text() {
    gpui_kit::run_test(
        1,
        &[],
        0,
        &mut |dispatcher, _| {
            let text = gpui_kit::platform::current_platform(true).text_system();
            let mut cx = TestAppContext::build_with_text_system(dispatcher.clone(), Some("step2_real_text"), text);
            step2(&mut cx, "real-text");
            cx.run_until_parked();
            cx.update(|cx| {
                cx.background_executor().forbid_parking();
                cx.quit();
            });
            cx.run_until_parked();
        },
        None,
    );
}

/// The neighbour's session streams word `k`: its frames.
fn word_frame(cx: &mut TestAppContext, p: &Pg, k: usize) {
    let (seq, sid) = super::answer_tests::attachment(cx, p.view());
    let e = word(k);
    let ev = synaps_client::protocol::decode_event(&e).expect("a word");
    let batch = vec![synaps_client::Event::session(seq, sid, 0, ev, std::sync::Arc::new(e))];
    p.view().update(cx, |v, cx| v.apply_batch(batch, cx));
    settle(cx, p.w(), 4);
}

/// Step 3a's profile drive (never timed for a gate): the layered dense
/// page beside the session streaming, `STEP3_FRAMES` words (default
/// 10 000), each frame a reuse of the page, run under a sampling profiler
/// (real text; `--features stills`).
#[cfg(feature = "stills")]
#[test]
#[ignore]
fn step3_profile_layered_real_text() {
    gpui_kit::run_test(
        1,
        &[],
        0,
        &mut |dispatcher, _| {
            let text = gpui_kit::platform::current_platform(true).text_system();
            let mut cx = TestAppContext::build_with_text_system(dispatcher.clone(), Some("step3_profile"), text);
            let cx = &mut cx;
            let (p, _, _) = split_page(cx, "s3-profile", Level::Reduced, BLOCKS);
            grid_again(cx, &p, true);
            start_stream(cx, &p);
            warm(cx, &p);
            let n = std::env::var("STEP3_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(10_000);
            let gate = p.gate(cx);
            let from = gate.samples.borrow().len();
            let t = std::time::Instant::now();
            for k in 0..n {
                word_frame(cx, &p, k);
            }
            let secs = t.elapsed().as_secs_f64();
            let s: Vec<pages::PortSample> = gate.samples.borrow()[from..].to_vec();
            let fresh = s.iter().filter(|s| s.rendered).count();
            let (p50, p99, max, m) = spread(s.iter().map(|s| s.total_ns).collect());
            println!("PROFILE-DRIVE {n} words in {secs:.1} s; port frames {m} ({fresh} fresh): p50 {p50:.4} p99 {p99:.4} max {max:.4} ms");
            close(cx, p);
            cx.run_until_parked();
            cx.update(|cx| {
                cx.background_executor().forbid_parking();
                cx.quit();
            });
            cx.run_until_parked();
        },
        None,
    );
}

/// Step 3a's cold first show (real text): a process of its own, its one
/// window drawn, then the page made and shown. `--features stills`, as
/// [`step2_real_text`]; the campaign runs it as many processes.
#[cfg(feature = "stills")]
#[test]
#[ignore]
fn step3_first_cold_real_text() {
    gpui_kit::run_test(
        1,
        &[],
        0,
        &mut |dispatcher, _| {
            let text = gpui_kit::platform::current_platform(true).text_system();
            let mut cx = TestAppContext::build_with_text_system(dispatcher.clone(), Some("step3_first_cold"), text);
            first_cold(&mut cx, "real-text");
            gpui_kit::set_trace_enabled(false);
            cx.run_until_parked();
            cx.update(|cx| {
                cx.background_executor().forbid_parking();
                cx.quit();
            });
            cx.run_until_parked();
        },
        None,
    );
}

// ── the pointer ───────────────────────────────────────────────────────

/// `e` as the platform hands it over (the test window's input path), and
/// the frames it asks for.
fn ev<E: gpui_kit::InputEvent>(cx: &mut TestAppContext, w: AnyWindowHandle, e: E) {
    let mut vcx = gpui_kit::VisualTestContext::from_window(w, cx);
    vcx.simulate_event(e);
    vcx.run_until_parked();
    settle(cx, w, 4);
}

fn move_to(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<gpui_kit::Pixels>, held: bool) {
    let pressed_button = held.then_some(MouseButton::Left);
    ev(cx, w, MouseMoveEvent { position: at, pressed_button, modifiers: Modifiers::default() });
}

fn wheel(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<gpui_kit::Pixels>, dy: f32) {
    let delta = ScrollDelta::Pixels(point(px(0.), px(-dy)));
    ev(
        cx,
        w,
        ScrollEvent { position: at, delta, modifiers: Modifiers::default(), touch_phase: TouchPhase::Moved, source: ScrollSource::Pointer },
    );
}

fn down(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<gpui_kit::Pixels>) {
    ev(
        cx,
        w,
        MouseDownEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1, first_mouse: false },
    );
}

fn up(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<gpui_kit::Pixels>) {
    ev(cx, w, MouseUpEvent { button: MouseButton::Left, position: at, modifiers: Modifiers::default(), click_count: 1 });
}

fn log(cx: &mut TestAppContext, page: &Entity<pages::Page>) -> Vec<(Surface, Got)> {
    page.read_with(cx, |p, _| p.gate.log.borrow_mut().drain(..).collect())
}

/// A page's fill (or its hover fill).
fn page_fill(f: Option<gpui_kit::Hsla>) -> bool {
    let Some(f) = f else { return false };
    let same = |a: gpui_kit::Hsla, b: gpui_kit::Hsla| (a.h - b.h).abs() < 1e-4 && (a.s - b.s).abs() < 1e-4 && (a.l - b.l).abs() < 1e-4;
    let mut all = vec![
        Surface::Grid,
        Surface::Head,
        Surface::Field,
        Surface::Scroll,
        Surface::Grab,
        Surface::Overlay,
        Surface::Tail,
        Surface::Composer,
        Surface::Popup,
    ];
    all.extend((0..BLOCKS).flat_map(|i| [Surface::Block(i), Surface::Button(i)]));
    same(f, hover_fill()) || all.into_iter().any(|s| same(f, fill_of(s)))
}

fn holds(r: [f32; 4], at: Point<gpui_kit::Pixels>) -> bool {
    let (x, y) = (f32::from(at.x), f32::from(at.y));
    x > r[0] && x < r[2] && y > r[1] && y < r[3]
}

/// The pointer moved to `at` (`held`: a drag's) and the quad seen on top
/// there, a drag's ghost aside (GPUI paints it over everything at the
/// pointer, and it takes no pointer): the quads that move with the pointer
/// between two points 2 px apart.
fn seen_past_a_drag(cx: &mut TestAppContext, w: AnyWindowHandle, at: Point<gpui_kit::Pixels>, held: bool) -> Option<Painted> {
    move_to(cx, w, point(at.x - px(2.), at.y - px(2.)), held);
    let before = quads(cx, w);
    move_to(cx, w, at, held);
    let now = quads(cx, w);
    let moved = |q: &Painted| {
        !before.iter().any(|b| b.bounds == q.bounds)
            && before.iter().any(|b| b.bounds.iter().zip(q.bounds).all(|(x, y)| (y - x - 2.).abs() < 0.01))
    };
    let still: Vec<Painted> = now.into_iter().filter(|q| !(held && moved(q))).collect();
    seen(&still, at)
}

/// The quad seen on top at `at` in the last frame.
fn seen(qs: &[Painted], at: Point<gpui_kit::Pixels>) -> Option<Painted> {
    qs.iter().filter(|q| q.shown.is_some_and(|r| holds(r, at))).max_by_key(|q| q.order).copied()
}

// ── I7: order and reach in the pane ───────────────────────────────────

fn body(cx: &mut TestAppContext, w: AnyWindowHandle, i: usize) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    painted(cx, w, &format!("page-body {i}")).unwrap_or_else(|| panic!("block {i} painted"))
}

/// I7: blocks paint over the grid; block 1's overlay over the sibling it
/// crosses, for the eye and the pointer (the sibling gets nothing there),
/// and under a menu; every page view in round 1, as a pane is.
#[gpui_kit::test]
fn i7_blocks_over_the_grid_their_overlay_over_a_sibling_under_a_menu(cx: &mut TestAppContext) {
    let p = page_window(cx, "i7-order", (1440., 900.), BLOCKS);
    let (w, page) = (p.w(), p.page.clone());
    let b = body(cx, w, 4);
    let at = point(b.center().x, b.top() + px(60.));
    let top = seen(&quads(cx, w), at).expect("a quad there");
    assert!(top.solid.is_some_and(|f| f == fill_of(Surface::Block(4))), "a block over the grid: {top:?}");
    assert!(
        quads(cx, w)
            .iter()
            .any(|q| q.solid == Some(fill_of(Surface::Grid)) && q.order < top.order && q.shown.is_some_and(|r| holds(r, at))),
        "the grid under it"
    );
    // Block 1's overlay, across block 2.
    let b1 = page.read_with(cx, |s, _| s.blocks[1].clone());
    b1.update(cx, |b, cx| {
        b.overlay = true;
        cx.notify();
    });
    settle(cx, w, 4);
    let o = painted(cx, w, "page-overlay").expect("the overlay painted");
    let b2 = body(cx, w, 2);
    let at = point(o.right() - px(20.), o.center().y);
    assert!(holds([f32::from(b2.left()), f32::from(b2.top()), f32::from(b2.right()), f32::from(b2.bottom())], at), "over block 2");
    let top = seen(&quads(cx, w), at).expect("a quad there");
    assert_eq!(top.solid, Some(fill_of(Surface::Overlay)), "seen: the overlay over its sibling");
    log(cx, &page);
    move_to(cx, w, at, false);
    wheel(cx, w, at, 30.);
    down(cx, w, at);
    up(cx, w, at);
    let got = log(cx, &page);
    assert!(got.iter().all(|(s, _)| *s == Surface::Overlay), "reached: the overlay, the sibling nothing: {got:?}");
    assert!(got.contains(&(Surface::Overlay, Got::Down)) && got.contains(&(Surface::Overlay, Got::Up)), "the overlay took it: {got:?}");
    // The rounds: every page view in round 1, as a view pane on main.
    let r = |w: Which| page.read_with(cx, |s, _| s.gate.round(w));
    assert_eq!((r(Which::Head), r(Which::Grid), r(Which::Dock)), (Some(1), Some(1), Some(1)));
    // A menu over the overlay: seen and reached; the overlay gets nothing.
    let tab = p.view().read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.kind == Kind::Session).map(|t| t.id)).expect("a session tab");
    let at_menu = point(o.left() + px(10.), o.top() + px(10.));
    cx.update_window(w, |_, window, cx| {
        p.view().update(cx, |v, cx| v.open_session_menu(crate::app::SessionAt::Tab(tab), at_menu, window, cx))
    })
    .expect("the window");
    wait(cx, w, p.view(), 400);
    let hit = point(at_menu.x + px(30.), at_menu.y + px(2.));
    let top = seen(&quads(cx, w), hit).expect("a quad there");
    assert!(!page_fill(top.solid), "seen: the menu over the overlay: {top:?}");
    log(cx, &page);
    move_to(cx, w, hit, false);
    wheel(cx, w, hit, 30.);
    down(cx, w, hit);
    up(cx, w, hit);
    let got = log(cx, &page);
    assert!(got.is_empty(), "reached: the menu; the overlay and the blocks nothing: {got:?}");
}

/// I7: a block scrolled out takes no pointer: the grid scrolled down, a
/// point where block 0 is laid out but above the grid's top edge gives it
/// nothing (the head there takes it). Both variants.
#[gpui_kit::test]
fn i7_a_block_scrolled_out_takes_no_pointer(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let p = page_window(cx, &format!("i7-scroll-{ports}"), (1440., 900.), BLOCKS);
        block_ports(cx, &p, ports);
        let (w, page) = (p.w(), p.page.clone());
        let grid = painted(cx, w, "page-grid").expect("the grid");
        wheel(cx, w, point(grid.center().x, grid.center().y), 120.);
        settle(cx, w, 4);
        let at = point(grid.left() + px(20.), grid.top() - px(20.));
        if let Some(b0) = painted(cx, w, "page-body 0") {
            assert!(b0.top() < grid.top() - px(40.), "block 0 scrolled up past the grid's top: {b0:?} {grid:?}");
        }
        log(cx, &page);
        move_to(cx, w, at, false);
        wheel(cx, w, at, 10.);
        down(cx, w, at);
        up(cx, w, at);
        let got = log(cx, &page);
        assert!(!got.iter().any(|(s, _)| matches!(s, Surface::Block(_) | Surface::Button(_))), "scrolled out, no block took it: {got:?}");
        assert!(got.contains(&(Surface::Head, Got::Down)), "the head there took it: {got:?}");
        close(cx, p);
    }
}

/// I7: what a page draws past its pane's edge is clipped there, for the
/// eye and the pointer: the head moved across the page pane's right edge
/// (nothing in the page clips it: only the pane's clip, carried by the
/// port); past the edge, the right panel is seen and the head gets
/// nothing; inside, it is reached. Both variants.
#[gpui_kit::test]
fn i7_past_the_panes_edge_nothing_of_the_page(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let (p, _, _) = split_page(cx, &format!("i7-edge-{ports}"), Level::Reduced, BLOCKS);
        block_ports(cx, &p, ports);
        let slot = p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the page's pane");
        let sw = f32::from(slot.size.width);
        p.page.update(cx, |pg, cx| pg.set_geometry(cx, |g| g.head = Some([sw - 100., 100., 400., HEAD_H])));
        settle(cx, p.w(), 8);
        let head = painted(cx, p.w(), "page-head").expect("the head");
        assert!(head.right() > slot.right() + px(200.), "the head laid out past the pane's edge: {head:?} {slot:?}");
        let y = head.top() + px(30.);
        let (inside, past) = (point(slot.right() - px(40.), y), point(slot.right() + px(60.), y));
        let top = seen(&quads(cx, p.w()), past);
        assert!(!top.is_some_and(|q| page_fill(q.solid)), "seen past the edge: not the page: {top:?}");
        log(cx, &p.page);
        move_to(cx, p.w(), past, false);
        wheel(cx, p.w(), past, 10.);
        down(cx, p.w(), past);
        up(cx, p.w(), past);
        let got = log(cx, &p.page);
        assert!(got.is_empty(), "past the pane's edge the page got {got:?}");
        move_to(cx, p.w(), inside, false);
        assert!(log(cx, &p.page).contains(&(Surface::Head, Got::Move)), "inside the edge the head is reached");
        let top = seen(&quads(cx, p.w()), inside);
        assert!(top.is_some_and(|q| page_fill(q.solid)), "and seen there: {top:?}");
        close(cx, p);
    }
}

/// I7: each block reached at its middle after values and a neighbour's
/// words interleaved (the app's view replayed between them).
#[gpui_kit::test]
fn i7_each_block_is_reached_after_a_neighbours_words(cx: &mut TestAppContext) {
    for ports in [false, true] {
        let (p, _, _) = split_page(cx, &format!("words-{ports}"), Level::Reduced, BLOCKS);
        block_ports(cx, &p, ports);
        start_stream(cx, &p);
        for k in 0..20 {
            value(cx, &p.page, k % BLOCKS);
            settle(cx, p.w(), 4);
            heard(cx, p.w(), p.view(), vec![word(k)]);
            value(cx, &p.page, (k + 5) % BLOCKS);
            settle(cx, p.w(), 4);
        }
        let wrong = unreached(cx, &p);
        assert!(wrong.is_empty(), "block ports {ports}: blocks not reached at their middle: {wrong:?}");
        close(cx, p);
    }
}

// ── keys and focus: a real field in a port (Shady's third correction) ──

/// The focused element's handle, by what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    HeadButton,
    Field,
    Button(usize),
    Composer,
    /// The page's own focus (its slot).
    Page,
}

fn focused_at(cx: &mut TestAppContext, p: &Pg) -> Option<At> {
    let (head, field, buttons, composer, own) = p.page.read_with(cx, |pg, cx| {
        let f = pg.blocks[0].read(cx).field.clone().expect("block 0's field").read(cx).focus_handle(cx);
        let b: Vec<_> = pg.blocks.iter().map(|b| b.read(cx).button.clone()).collect();
        (pg.head.read(cx).button.clone(), f, b, pg.dock.read(cx).composer.read(cx).focus_handle(cx), pg.focus.clone())
    });
    cx.update_window(p.w(), |_, window, _| {
        if head.is_focused(window) {
            Some(At::HeadButton)
        } else if field.is_focused(window) {
            Some(At::Field)
        } else if composer.is_focused(window) {
            Some(At::Composer)
        } else if own.is_focused(window) {
            Some(At::Page)
        } else {
            buttons.iter().position(|b| b.is_focused(window)).map(At::Button)
        }
    })
    .expect("the window")
}

/// `text` typed, as the platform's input hands it over.
fn type_in(cx: &mut TestAppContext, w: AnyWindowHandle, text: &str) {
    gpui_kit::VisualTestContext::from_window(w, cx).simulate_input(text);
    settle(cx, w, 4);
}

/// Block 0's field focused.
fn focus_field(cx: &mut TestAppContext, p: &Pg) -> Entity<gpui_kit::component::input::InputState> {
    let field = p.page.read_with(cx, |pg, cx| pg.blocks[0].read(cx).field.clone()).expect("block 0's field");
    cx.update_window(p.w(), |_, window, cx| field.update(cx, |f, cx| f.focus(window, cx))).expect("the window");
    settle(cx, p.w(), 4);
    assert_eq!(focused_at(cx, p), Some(At::Field), "the field focused");
    field
}

fn field_text(cx: &mut TestAppContext, f: &Entity<gpui_kit::component::input::InputState>) -> String {
    f.read_with(cx, |s, _| s.value().to_string())
}

fn composing(cx: &mut TestAppContext, w: AnyWindowHandle, f: &Entity<gpui_kit::component::input::InputState>) -> bool {
    cx.update_window(w, |_, window, cx| f.update(cx, |s, cx| s.marked_text_range(window, cx).is_some())).expect("the window")
}

/// A field drawn by the root: typed into, edited by the kit's own keys
/// (select all, delete, a caret move, undo), an IME composition marked
/// and committed; the app's view renders for none of it (but the first
/// key after the pointer: GPUI refreshes the window for the modality),
/// and the composition holds through a value landing, the app's frame and
/// a beat.
#[gpui_kit::test]
fn keys_a_page_field_types_edits_and_composes(cx: &mut TestAppContext) {
    const REFRESH: &str = "the first key: the modality's refresh";
    let p = page_window(cx, "keys-type", (1440., 900.), BLOCKS);
    let mac = cfg!(target_os = "macos");
    let field = focus_field(cx, &p);
    // The app's frames in each step, and the page's renders.
    let mut app = Vec::new();
    let (mut f0, mut c0) = (frames(cx, p.view()), counts(cx, &p.page));
    let mut step = |cx: &mut TestAppContext, what: &'static str| {
        let (f, c) = (frames(cx, p.view()), counts(cx, &p.page));
        app.push((what, f - f0, c.since(&c0)));
        (f0, c0) = (f, c);
    };
    wait(cx, p.w(), p.view(), 600);
    step(cx, "the focus come, 600 ms");
    // The first key after the pointer: GPUI refreshes the window as the
    // input's modality changes (`window.rs:5873-5882`): every view fresh,
    // the app's too. Not the page's; the steps after it are.
    press(cx, p.w(), "right");
    step(cx, REFRESH);
    for c in ["h", "e", "l", "l", "o"] {
        type_in(cx, p.w(), c);
        step(cx, "typed a letter");
    }
    assert_eq!(field_text(cx, &field), "hello", "typed");
    press(cx, p.w(), "left");
    press(cx, p.w(), "left");
    step(cx, "left, left");
    type_in(cx, p.w(), "X");
    step(cx, "typed X");
    assert_eq!(field_text(cx, &field), "helXlo", "a caret move, then typed there");
    press(cx, p.w(), if mac { "cmd-a" } else { "ctrl-a" });
    step(cx, "select all");
    press(cx, p.w(), "backspace");
    step(cx, "backspace");
    assert_eq!(field_text(cx, &field), "", "selected all and deleted");
    press(cx, p.w(), if mac { "cmd-z" } else { "ctrl-z" });
    step(cx, "undo");
    assert_eq!(field_text(cx, &field), "helXlo", "undone");
    let (refresh, rest): (Vec<_>, Vec<_>) = app.iter().partition(|(what, _, _)| *what == REFRESH);
    let r = &refresh[0].2;
    assert!(r.head == 1 && r.dock == 1 && r.grid >= 1, "the modality's refresh: every page view fresh: {r:?}");
    let rest: Vec<_> = rest.iter().map(|(what, n, c)| (*what, *n, c.all())).collect();
    assert!(rest.iter().all(|(_, n, _)| *n == 0), "the app's view rendered for none of it (step, app frames, page renders): {rest:?}");
    // An IME composition, through a value, the app's frame and a beat.
    cx.update_window(p.w(), |_, window, cx| field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, "かな", None, window, cx)))
        .expect("the window");
    settle(cx, p.w(), 4);
    assert!(composing(cx, p.w(), &field), "composing");
    value(cx, &p.page, 0);
    settle(cx, p.w(), 4);
    app_frame(cx, p.view());
    beat_only(cx, p.w());
    assert!(composing(cx, p.w(), &field), "the composition held through a value, the app's frame and a beat");
    assert_eq!(focused_at(cx, &p), Some(At::Field), "and the focus");
    cx.update_window(p.w(), |_, window, cx| field.update(cx, |f, cx| f.replace_text_in_range(None, "仮名", window, cx)))
        .expect("the window");
    settle(cx, p.w(), 4);
    assert!(!composing(cx, p.w(), &field) && field_text(cx, &field).contains("仮名"), "committed: {}", field_text(cx, &field));
}

/// The field's dispatch: its node under the page's and the app's key
/// contexts (the app's keys routed onto the port), so the app's keys
/// reach the app from it as from a pane's field.
#[gpui_kit::test]
fn keys_a_page_fields_dispatch_path(cx: &mut TestAppContext) {
    let (p, _, _) = split_page(cx, "keys-path", Level::Reduced, BLOCKS);
    focus_field(cx, &p);
    let stack: Vec<String> =
        cx.update_window(p.w(), |_, window, _| window.context_stack().iter().map(|c| format!("{c:?}")).collect()).expect("the window");
    let has = |what: &str| stack.iter().any(|c| c.contains(what));
    assert!(has(pages::PAGE_CTX), "the page's context on its field's path: {stack:?}");
    assert!(has("Input"), "the field's own: {stack:?}");
    assert!(has(crate::app::PANES_CTX), "the app's (split on: its panes' keys): {stack:?}");
    let page_at = stack.iter().position(|c| c.contains(pages::PAGE_CTX)).unwrap();
    let input_at = stack.iter().rposition(|c| c.contains("Input")).unwrap();
    assert!(page_at < input_at, "the page's context above the field's: {stack:?}");
}

/// The app's allowed keys from a field of `kind`'s (the page's block 0
/// field, or Settings' find: a field of a view pane on main): what each
/// did. The field focused again before each (a key that opens a tab hides
/// the view).
fn app_keys_from(cx: &mut TestAppContext, kind: Kind) -> Vec<(&'static str, bool)> {
    let mac = cfg!(target_os = "macos");
    let p = page_window(cx, &format!("keys-app-{kind:?}"), (1440., 900.), BLOCKS);
    let focus = |cx: &mut TestAppContext| {
        cx.update_window(p.w(), |_, window, cx| {
            p.view().update(cx, |v, cx| match kind {
                Kind::Page => v.open_page(BLOCKS, window, cx),
                _ => v.open_view(kind, cx),
            })
        })
        .expect("the window");
        wait(cx, p.w(), p.view(), 1000);
        let f = match kind {
            Kind::Page => p.page.read_with(cx, |pg, cx| pg.blocks[0].read(cx).field.clone()).expect("block 0's field"),
            _ => p.view().read_with(cx, |v, _| v.settings_find.clone()),
        };
        cx.update_window(p.w(), |_, window, cx| f.update(cx, |f, cx| f.focus(window, cx))).expect("the window");
        settle(cx, p.w(), 4);
        let on = cx.update_window(p.w(), |_, window, cx| f.read(cx).focus_handle(cx).is_focused(window)).expect("the window");
        assert!(on, "{kind:?}'s field focused");
    };
    let mut out = Vec::new();
    focus(cx);
    let size0 = p.view().read_with(cx, |v, _| v.panels.text_size);
    press(cx, p.w(), if mac { "cmd-=" } else { "ctrl-=" });
    out.push(("text bigger", p.view().read_with(cx, |v, _| v.panels.text_size) > size0));
    focus(cx);
    let rail0 = p.view().read_with(cx, |v, _| v.panels.rail_collapsed);
    press(cx, p.w(), crate::app::panel_keys(mac).0);
    out.push(("the rail folds", p.view().read_with(cx, |v, _| v.panels.rail_collapsed) != rail0));
    let tabs = |cx: &mut TestAppContext| p.view().read_with(cx, |v, _| v.model.tabs.iter().count());
    focus(cx);
    let tabs0 = tabs(cx);
    press(cx, p.w(), if mac { "cmd-t" } else { "ctrl-t" });
    out.push(("Ctrl+T: a tab", tabs(cx) == tabs0 + 1));
    focus(cx);
    press(cx, p.w(), if mac { "cmd-t" } else { "ctrl-t" });
    out.push(("Ctrl+T again (its key-up reached the app): a tab", tabs(cx) == tabs0 + 2));
    focus(cx);
    press(cx, p.w(), crate::app::palette_keys(mac).1);
    out.push(("the palette", p.view().read_with(cx, |v, _| v.palette.is_some())));
    close(cx, p);
    out
}

/// The app's allowed keys from a page's field (text size, the rail's
/// fold, a new tab twice, the palette) do what they do from a view pane's
/// field on main (Settings' find), each of them.
#[gpui_kit::test]
fn keys_the_apps_keys_from_a_page_field(cx: &mut TestAppContext) {
    let main = app_keys_from(cx, Kind::Settings);
    let page = app_keys_from(cx, Kind::Page);
    assert_eq!(page, main, "from a page's field as from Settings' on main");
    // On main the second Ctrl+T, its view hidden by the first, reads as a
    // repeat here (the first's key-up goes to no view: `FoldKeys::STALE`);
    // the page is held to main's, not past it.
    let acts: Vec<_> = page.iter().filter(|(what, _)| !what.starts_with("Ctrl+T again")).collect();
    assert!(acts.iter().all(|(_, did)| *did), "every one acts: {page:?}");
}

/// A prompt's keys from a page's field, blocked (SPEC §6.9): with a
/// confirm prompt pending in the session's pane beside it, Ctrl/Cmd+Enter
/// and Esc answer nothing, and never reach the app's key-down listener;
/// a key not the prompt's does. The probe: from the app's own focus they
/// reach the app's listener.
#[gpui_kit::test]
fn keys_a_prompts_keys_stop_at_the_page(cx: &mut TestAppContext) {
    let (p, _, _) = split_page(cx, "keys-prompt", Level::Reduced, BLOCKS);
    prompt(cx, p.w(), p.view());
    let yes = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };
    p.view().read_with(cx, |v, _| *v.keys_heard.borrow_mut() = Some(Vec::new()));
    let heard_keys =
        |cx: &mut TestAppContext| p.view().read_with(cx, |v, _| v.keys_heard.borrow_mut().replace(Vec::new()).unwrap_or_default());
    for at in [At::Field, At::Button(3), At::Page] {
        match at {
            At::Field => {
                focus_field(cx, &p);
            }
            At::Button(i) => {
                let b = p.page.read_with(cx, |pg, cx| pg.blocks[i].read(cx).button.clone());
                cx.update_window(p.w(), |_, window, cx| window.focus(&b, cx)).expect("the window");
            }
            _ => {
                let f = p.page.read_with(cx, |pg, _| pg.focus.clone());
                cx.update_window(p.w(), |_, window, cx| window.focus(&f, cx)).expect("the window");
            }
        }
        settle(cx, p.w(), 4);
        heard_keys(cx);
        for k in [yes, "escape"] {
            press(cx, p.w(), k);
            prompt_pending(cx, p.view(), &format!("{k} from {at:?}"));
        }
        let got = heard_keys(cx);
        assert!(!got.iter().any(|k| k == "enter" || k == "escape"), "from {at:?}: the prompt's keys reached the app: {got:?}");
    }
    focus_field(cx, &p);
    heard_keys(cx);
    press(cx, p.w(), "pagedown");
    assert!(!heard_keys(cx).contains(&"pagedown".to_string()), "a prompt's scroll key stops at the page");
    press(cx, p.w(), "f5");
    assert_eq!(heard_keys(cx), ["f5"], "a key not the prompt's goes on to the app");
    // The probe: from the app's own focus the same keys reach the app.
    cx.update_window(p.w(), |_, window, cx| p.view().update(cx, |v, cx| window.focus(&v.focus, cx))).expect("the window");
    settle(cx, p.w(), 8);
    heard_keys(cx);
    press(cx, p.w(), "pagedown");
    press(cx, p.w(), yes);
    let got = heard_keys(cx);
    assert!(
        got.contains(&"pagedown".to_string()) && got.contains(&"enter".to_string()),
        "the probe: from the app's focus they reach it: {got:?}"
    );
}

/// Tab from the page goes in (the kit root's Tab, GPUI's tab order): the
/// head's button, every block's button in order (block 0's field after
/// its button), the composer; Shift+Tab walks back. Esc in a field returns
/// the focus to the page; Esc ending an IME composition doesn't (it is
/// the IME's).
#[gpui_kit::test]
fn keys_tab_crosses_head_grid_dock_and_esc_returns(cx: &mut TestAppContext) {
    let p = page_window(cx, "keys-tab", (1440., 900.), BLOCKS);
    let own = p.page.read_with(cx, |pg, _| pg.focus.clone());
    cx.update_window(p.w(), |_, window, cx| window.focus(&own, cx)).expect("the window");
    settle(cx, p.w(), 4);
    assert_eq!(focused_at(cx, &p), Some(At::Page));
    let mut walked = Vec::new();
    for _ in 0..(BLOCKS + 6) {
        press(cx, p.w(), "tab");
        let Some(at) = focused_at(cx, &p) else { panic!("Tab left the page after {walked:?}") };
        walked.push(at);
        if at == At::Composer {
            break;
        }
    }
    let mut want = vec![At::HeadButton];
    let field_first = walked.get(1) == Some(&At::Field);
    if field_first {
        want.push(At::Field);
    }
    want.push(At::Button(0));
    if !field_first {
        want.push(At::Field);
    }
    want.extend((1..BLOCKS).map(At::Button));
    want.push(At::Composer);
    assert_eq!(walked, want, "Tab: the head, the grid's blocks in order, the dock");
    for back in want.iter().rev().skip(1).take(3) {
        press(cx, p.w(), "shift-tab");
        assert_eq!(focused_at(cx, &p), Some(*back), "Shift+Tab walks back");
    }
    // Esc in a field: to the page.
    let field = focus_field(cx, &p);
    press(cx, p.w(), "escape");
    assert_eq!(focused_at(cx, &p), Some(At::Page), "Esc: back to the page");
    // Mid composition, Esc is the IME's: the field keeps the focus.
    let field2 = focus_field(cx, &p);
    assert_eq!(field.entity_id(), field2.entity_id());
    cx.update_window(p.w(), |_, window, cx| field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, "か", None, window, cx)))
        .expect("the window");
    settle(cx, p.w(), 4);
    press(cx, p.w(), "escape");
    assert_eq!(focused_at(cx, &p), Some(At::Field), "an Esc that ends a composition leaves the focus");
    press(cx, p.w(), "escape");
    assert_eq!(focused_at(cx, &p), Some(At::Page), "the next Esc returns it");
    // From the page, Tab goes in again.
    press(cx, p.w(), "tab");
    assert_eq!(focused_at(cx, &p), Some(At::HeadButton), "Tab from the page: its head");
}

/// The focus and the caret through the page's own frames: a value (its
/// field's block renders), scrolled half out of the grid and back, the
/// page hidden and shown again.
#[gpui_kit::test]
fn keys_the_focus_holds_through_values_a_scroll_and_a_hide(cx: &mut TestAppContext) {
    let p = page_window(cx, "keys-hold", (1440., 900.), BLOCKS);
    let field = focus_field(cx, &p);
    type_in(cx, p.w(), "abc");
    settle(cx, p.w(), 4);
    for _ in 0..5 {
        value(cx, &p.page, 0);
        settle(cx, p.w(), 4);
    }
    assert_eq!((focused_at(cx, &p), field_text(cx, &field)), (Some(At::Field), "abc".to_string()), "through values");
    let grid = painted(cx, p.w(), "page-grid").expect("the grid");
    wheel(cx, p.w(), point(grid.center().x, grid.center().y), 40.);
    wheel(cx, p.w(), point(grid.center().x, grid.center().y), -40.);
    assert_eq!(focused_at(cx, &p), Some(At::Field), "through a scroll");
    type_in(cx, p.w(), "d");
    settle(cx, p.w(), 4);
    assert_eq!(field_text(cx, &field), "abcd", "typed after it");
    press(cx, p.w(), crate::views::view_keys(cfg!(target_os = "macos"), cfg!(target_os = "linux")).1);
    cx.update_window(p.w(), |_, window, cx| p.view().update(cx, |v, cx| v.open_page(BLOCKS, window, cx))).expect("the window");
    wait(cx, p.w(), p.view(), 1000);
    assert_eq!(field_text(cx, &field), "abcd", "its text through a hide");
    focus_field(cx, &p);
    type_in(cx, p.w(), "e");
    settle(cx, p.w(), 4);
    assert_eq!(field_text(cx, &field), "abcde", "typed after it");
}

/// The app's keys follow (`pane::keys_at`): a page's fields are its pane's,
/// as Settings' are on main. Each leg, a view's field focused in pane A,
/// then: the app asks for the keys quietly (a view opened again, a find);
/// the other pane is focused, the keys following; A's strip turns to a
/// session (the model alone, no key asked) and the app asks quietly in the
/// same frame, the field still focused, no pane showing its view: the
/// window's, the quiet ask leaves it, and as the frame draws without it the
/// keys go to the app's root (M1), not to a composer. Where the keys end,
/// for Settings' find on main and for a page's field: the same in every leg.
#[gpui_kit::test]
fn keys_a_page_field_keeps_the_keys_as_a_views_field(cx: &mut TestAppContext) {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Leg {
        Quiet,
        OtherPane,
        Hidden,
    }
    let kept = |cx: &mut TestAppContext, kind: Kind, leg: Leg| {
        let (p, mine, other) = split_page(cx, &format!("follow-{kind:?}-{leg:?}"), Level::Reduced, BLOCKS);
        p.view().update(cx, |v, cx| v.focus_pane(mine, KeysTo::Pane, cx));
        settle(cx, p.w(), 8);
        if kind == Kind::Settings {
            p.view().update(cx, |v, cx| v.open_view(Kind::Settings, cx));
            wait(cx, p.w(), p.view(), 1000);
        }
        assert_eq!(p.view().read_with(cx, |v, _| v.model.tabs.view()), Some(kind), "{kind:?} in the focused pane");
        let f = match kind {
            Kind::Page => p.page.read_with(cx, |pg, cx| pg.blocks[0].read(cx).field.clone()).expect("block 0's field"),
            _ => p.view().read_with(cx, |v, _| v.settings_find.clone()),
        };
        cx.update_window(p.w(), |_, window, cx| f.update(cx, |f, cx| f.focus(window, cx))).expect("the window");
        settle(cx, p.w(), 4);
        match leg {
            Leg::Quiet => {}
            Leg::OtherPane => p.view().update(cx, |v, cx| v.focus_pane(other, KeysTo::Follow, cx)),
            Leg::Hidden => {
                let s = p.view().read_with(cx, |v, _| v.model.tabs.iter().position(|t| t.kind == Kind::Session)).expect("a session tab");
                p.view().update(cx, |v, _| v.model.tabs.focus(s));
            }
        }
        p.view().update(cx, |v, cx| {
            v.ask_keys(KeysTo::Quiet);
            cx.notify();
        });
        settle(cx, p.w(), 8);
        let on = cx
            .update_window(p.w(), |_, window, cx| {
                let v = p.view().read(cx);
                if f.read(cx).focus_handle(cx).is_focused(window) {
                    "the field"
                } else if v.focus.is_focused(window) {
                    "the app's root"
                } else if v.panes.cur.composer.read(cx).focus_handle(cx).is_focused(window) {
                    "a composer"
                } else {
                    "elsewhere"
                }
            })
            .expect("the window");
        close(cx, p);
        on
    };
    let mut legs = Vec::new();
    for leg in [Leg::Quiet, Leg::OtherPane, Leg::Hidden] {
        legs.push((leg, kept(cx, Kind::Settings, leg), kept(cx, Kind::Page, leg)));
    }
    num("keys follow", &legs);
    assert!(legs.iter().all(|(_, main, page)| main == page), "(leg, where the keys end from Settings' field, from the page's): {legs:?}");
    assert_eq!(legs[0], (Leg::Quiet, "the field", "the field"), "asked quietly, the field keeps them");
    assert_eq!(legs[2], (Leg::Hidden, "the app's root", "the app's root"), "no pane showing its view: the window's field, left to M1");
}

// ── I8: reach under an overlay ────────────────────────────────────────

/// An app overlay I8 lays a page surface under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    /// A session tab's menu, a pane's (the worker tabs', the tray's: the
    /// same helper at the same priority, the inventory's).
    Menu,
    /// The composer's picker (main has no other since #151: a choice).
    Picker,
    Palette,
    OpLog,
    /// The gear menu, the rail folded to its strip (else it is over the
    /// rail only).
    Gear,
    /// The rail's grab: it reaches 4 px into the centre.
    Grab,
    /// The drop layer: a tab dragged over the page's pane, held.
    Drop,
}

const OVERS: [Over; 7] = [Over::Menu, Over::Picker, Over::Palette, Over::OpLog, Over::Gear, Over::Grab, Over::Drop];

/// What a page surface lies under the overlay in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Its views rendered in the frame before.
    Fresh,
    /// Its views drawn from their records (an app frame since; the counts
    /// say none rendered).
    Reused,
    /// The grid scrolled.
    Scrolled,
    /// The surface runs past the pane's edge, clipped there.
    Clipped,
    /// An edit lands on it between each event (its views render).
    MidEdit,
    /// Block 0's field holds the focus and an IME composition.
    Ime,
    /// A press on block 0's grab captured the pointer; the drag goes over
    /// the overlay and is let go there.
    Captured,
    /// The page hidden (another tab in its pane) and shown again: its
    /// views' states gone, drawn afresh (the root draws it or nothing).
    Reshown,
}

const STATES: [State; 8] =
    [State::Fresh, State::Reused, State::Scrolled, State::Clipped, State::MidEdit, State::Ime, State::Captured, State::Reshown];

/// The page surfaces I8 lays under each overlay.
const SURFACES: [Surface; 8] = [
    Surface::Head,
    Surface::Block(5),
    Surface::Button(5),
    Surface::Field,
    Surface::Scroll,
    Surface::Tail,
    Surface::Composer,
    Surface::Grab,
];

/// Where `s` is in its place: its rectangle from the place's top-left,
/// for a place `w` wide and `h` tall.
fn in_slot(s: Surface, w: f32, h: f32) -> [f32; 4] {
    match s {
        Surface::Head | Surface::Block(_) => [0., 0., w, h],
        Surface::Button(_) => [w - 32., 4., w - 4., 20.],
        Surface::Field => [4., 24., 84., 48.],
        Surface::Scroll => [4., 56., 84., 104.],
        Surface::Grab => [4., 112., 84., 136.],
        Surface::Tail => [0., 0., w, h - 48.],
        Surface::Composer => [0., h - 48., w, h],
        _ => [0., 0., w, h],
    }
}

/// The page laid out so `s` lies under `at` (window px), alone there: its
/// place moved, every other block below the grid's end, the head and the
/// dock out of the pane unless they are `s`'s. `clip`: the place runs past
/// the pane's edge. The grid fills the pane (`grid_full`).
fn place(cx: &mut TestAppContext, p: &Pg, s: Surface, at: Point<gpui_kit::Pixels>, clip: bool, captured: bool) {
    let grid = painted(cx, p.w(), "page-grid").expect("the grid");
    let scroll = p.page.read_with(cx, |pg, cx| f32::from(pg.grid.read(cx).scroll.offset().y));
    // The pane's origin and size: the grid covers it.
    let (sx, sy, sw, sh_) = (f32::from(grid.left()), f32::from(grid.top()), f32::from(grid.size.width), f32::from(grid.size.height));
    let (ax, ay) = (f32::from(at.x) - sx, f32::from(at.y) - sy);
    let (w, h) = match s {
        Surface::Head => (400., HEAD_H),
        Surface::Tail | Surface::Composer => (DOCK_W, 400.),
        _ => (200., 176.),
    };
    let r = in_slot(s, w, h);
    // The place's left so the surface's middle is at `at`; past the edge.
    let (mut x, y) = (ax - (r[0] + r[2]) / 2., ay - (r[1] + r[3]) / 2.);
    let mut ww = w;
    if clip {
        // Grown away from `at` past the pane's edge; a surface kept to its
        // place's right edge (a button) grows to the left.
        if matches!(s, Surface::Button(_)) {
            ww = w + x + 60.;
            x = -60.;
        } else {
            ww = sw - x + 60.;
        }
    }
    // Out of the pane, at their own sizes (a 10-px dock squeezes its field).
    let (off_head, off_dock) = ([-5000., -5000., 400., HEAD_H], [-5000., -5000., DOCK_W, 400.]);
    p.page.update(cx, |pg, cx| {
        let n = pg.blocks.len();
        let target = match s {
            Surface::Block(i) | Surface::Button(i) => Some(i),
            Surface::Field | Surface::Scroll | Surface::Grab => Some(0),
            _ => None,
        };
        pg.set_geometry(cx, |g| {
            g.blocks = (0..n)
                .map(|i| match target {
                    Some(t) if t == i => Rect { x: Len::Px(x), y: y - scroll, w: Len::Px(ww), h },
                    // A drag begins on the last block's grab, at the pane's
                    // bottom right: clear of every overlay.
                    _ if captured && i + 1 == BLOCKS => Rect { x: Len::Px(sw - 220.), y: sh_ - 190. - scroll, w: Len::Px(200.), h: 176. },
                    _ => Rect { x: Len::Px(0.), y: 20_000., w: Len::Px(10.), h: 10. },
                })
                .collect();
            g.content_h = 30_000.;
            g.head = Some(if s == Surface::Head { [x, y, ww, h] } else { off_head });
            g.dock = Some(if matches!(s, Surface::Tail | Surface::Composer) { [x, y, ww, h] } else { off_dock });
        });
    });
    settle(cx, p.w(), 8);
}

/// The overlay `o` opened in the page's window; a point in it, where a
/// press does nothing but land on it.
fn open_over(cx: &mut TestAppContext, p: &Pg, o: Over) -> Point<gpui_kit::Pixels> {
    let (w, view) = (p.w(), p.view().clone());
    let grid = painted(cx, w, "page-grid").expect("the grid");
    let before = quads(cx, w);
    let new_rect = |cx: &mut TestAppContext| {
        // The largest quad the overlay brought.
        let after = quads(cx, w);
        after
            .into_iter()
            .filter(|q| !page_fill(q.solid) && !before.iter().any(|b| b.bounds == q.bounds))
            .filter_map(|q| q.shown)
            .max_by(|a, b| crate::beat::scene::area(*a).total_cmp(&crate::beat::scene::area(*b)))
            .unwrap_or_else(|| panic!("{o:?}: nothing drawn"))
    };
    match o {
        Over::Menu => {
            let tab =
                view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.kind == Kind::Session).map(|t| t.id)).expect("a session tab");
            let pt = point(grid.left() + px(300.), grid.top() + px(200.));
            cx.update_window(w, |_, window, cx| {
                view.update(cx, |v, cx| v.open_session_menu(crate::app::SessionAt::Tab(tab), pt, window, cx))
            })
            .expect("the window");
            // In: its enter played (the motion clock moved).
            wait(cx, w, &view, 400);
            let r = new_rect(cx);
            point(px(r[0] + 40.), px(r[1] + 2.))
        }
        Over::Picker => {
            let pt = point(grid.left() + px(300.), grid.bottom() - px(80.));
            cx.update_window(w, |_, window, cx| {
                view.update(cx, |v, cx| v.open_choice(crate::choice::Kind::Thinking, Some(pt), window, cx))
            })
            .expect("the window");
            wait(cx, w, &view, 400);
            assert!(view.read_with(cx, |v, _| v.choice.menu.is_some()), "the picker open");
            let r = new_rect(cx);
            point(px(r[0] + 40.), px(r[1] + 2.))
        }
        Over::Palette => {
            cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.open_palette(crate::palette::Mode::Commands, window, cx)))
                .expect("the window");
            // In: its enter played (the motion clock moved).
            wait(cx, w, &view, 400);
            let r = new_rect(cx);
            point(px(r[0] + 40.), px(r[1] + 3.))
        }
        Over::OpLog => {
            cx.update_window(w, |_, window, cx| view.update(cx, |v, cx| v.oplog_toggle(window, cx))).expect("the window");
            wait(cx, w, &view, 400);
            let r = painted(cx, w, "oplog").expect("the op log");
            point(r.left() + px(40.), r.top() + px(3.))
        }
        Over::Gear => {
            view.update(cx, |v, cx| {
                v.gear_menu = true;
                cx.notify();
            });
            // In: its enter played (the motion clock moved).
            wait(cx, w, &view, 400);
            let r = new_rect(cx);
            assert!(r[2] > f32::from(grid.left()) + 40., "the gear menu reaches into the centre: {r:?} {grid:?}");
            point(px(r[2] - 20.), px(r[1] + 2.))
        }
        Over::Grab => {
            let r = painted(cx, w, "rail-edge").expect("the rail's grab");
            assert!(r.right() > grid.left() + px(1.), "the grab reaches into the centre: {r:?} {grid:?}");
            point(grid.left() + px(1.), grid.top() + px(200.))
        }
        Over::Drop => {
            let tab =
                view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.kind == Kind::Session).map(|t| t.id)).expect("a session tab");
            let from = painted(cx, w, &format!("tab {tab}")).expect("its tab").center();
            let to = point(grid.left() + px(300.), grid.top() + px(300.));
            move_to(cx, w, from, false);
            down(cx, w, from);
            move_to(cx, w, point(from.x + px(8.), from.y + px(6.)), true);
            move_to(cx, w, to, true);
            let (on, hint, drag, split, tabs) = view.read_with(cx, |v, cx| {
                let tabs: Vec<_> = v.model.tabs.iter().map(|t| (t.id, t.kind)).collect();
                (v.dnd.on.is_some(), v.dnd.hint.is_some(), cx.has_active_drag(), v.split_on(), tabs)
            });
            if !on {
                eprintln!("I8 Drop: no drop layer: from {from:?} to {to:?}; hint {hint}, GPUI's drag {drag}, split {split}, tabs {tabs:?}");
            }
            to
        }
    }
}

/// Up still ([`open_over`]).
fn still_up(cx: &mut TestAppContext, p: &Pg, o: Over) -> bool {
    p.view().read_with(cx, |v, cx| match o {
        Over::Menu => v.smenu.is_some(),
        Over::Picker => v.choice.menu.is_some(),
        Over::Palette => v.palette.is_some(),
        Over::OpLog => v.oplog.is_some(),
        Over::Gear => v.gear_menu,
        Over::Grab => true,
        Over::Drop => v.dnd.on.is_some() && cx.has_active_drag(),
    })
}

/// One pairing: what the page's surfaces got, what was seen on top at the
/// point, and what moved of the focus and the composition.
#[derive(Clone, Debug, PartialEq)]
struct Took {
    got: Vec<(Surface, Got)>,
    page_seen: bool,
    hovered: bool,
    /// The focus where it was before the pointer came.
    focus_kept: bool,
    /// An IME composition still in the field (true outside [`State::Ime`]).
    composing: bool,
    /// The overlay still up after.
    up: bool,
    /// [`State::Reused`]: the page views that rendered in the app's frame
    /// before the pointer came, if any did.
    reused: Option<String>,
}

/// `s` under `o` at `at` in `state`: the pointer moved there, a wheel, a
/// press and a release (a drag's own: no press; a captured drag: begun on
/// block 0's grab, let go there).
fn pairing(cx: &mut TestAppContext, p: &Pg, o: Over, s: Surface, at: Point<gpui_kit::Pixels>, state: State) -> Took {
    let w = p.w();
    if state == State::Scrolled {
        let grid = p.page.read_with(cx, |pg, _| pg.grid.clone());
        grid.update(cx, |g, cx| {
            g.scroll.set_offset(point(px(0.), px(-90.)));
            cx.notify();
        });
        settle(cx, w, 4);
    }
    place(cx, p, s, at, state == State::Clipped, state == State::Captured);
    let field = p.page.read_with(cx, |pg, cx| pg.blocks[0].read(cx).field.clone()).expect("block 0's field");
    if state == State::Ime {
        cx.update_window(w, |_, window, cx| {
            field.update(cx, |f, cx| {
                f.focus(window, cx);
                f.replace_and_mark_text_in_range(None, "かな", None, window, cx);
            })
        })
        .expect("the window");
        settle(cx, w, 4);
    }
    let mut reused = None;
    if state == State::Reused {
        let c0 = counts(cx, &p.page);
        p.view().update(cx, |_, cx| cx.notify());
        settle(cx, w, 4);
        let d = counts(cx, &p.page).since(&c0);
        reused = (d.all() != 0).then(|| format!("{d:?}"));
    }
    if state == State::Reshown {
        let tab = p.view().read_with(cx, |v, _| v.model.tabs.iter().position(|t| t.kind == Kind::Session)).expect("a session tab");
        p.view().update(cx, |v, cx| v.tab_key(crate::app::TabKey::Nth(tab), cx));
        settle(cx, w, 8);
        cx.update_window(w, |_, window, cx| p.view().update(cx, |v, cx| v.open_page(BLOCKS, window, cx))).expect("the window");
        settle(cx, w, 8);
    }
    let edit = |cx: &mut TestAppContext| {
        if state == State::MidEdit {
            let b = match s {
                Surface::Block(i) | Surface::Button(i) => i,
                _ => 0,
            };
            value(cx, &p.page, b);
            head_line(cx, &p.page);
            stream_dock(cx, &p.page);
            settle(cx, w, 4);
        }
    };
    let grab = painted(cx, w, &format!("page-grab {}", BLOCKS - 1)).map(|b| b.center());
    let focused = |cx: &mut TestAppContext| cx.update_window(w, |_, window, cx| window.focused(cx)).expect("the window");
    let was = focused(cx);
    log(cx, &p.page);
    let held = o == Over::Drop || state == State::Captured;
    if state == State::Captured && o != Over::Drop {
        let g = grab.expect("the last block's grab on screen");
        move_to(cx, w, g, false);
        down(cx, w, g);
    }
    edit(cx);
    move_to(cx, w, at, held);
    let qs = quads(cx, w);
    let top = seen(&qs, at);
    let page_seen = top.is_some_and(|q| page_fill(q.solid));
    let hovered = qs.iter().any(|q| q.solid == Some(hover_fill()) && q.shown.is_some_and(|r| holds(r, at)));
    edit(cx);
    wheel(cx, w, at, 20.);
    if o != Over::Drop {
        if state != State::Captured {
            edit(cx);
            down(cx, w, at);
        }
        edit(cx);
        up(cx, w, at);
    }
    let got = log(cx, &p.page);
    let focus_kept = focused(cx) == was;
    let composing = state != State::Ime
        || cx
            .update_window(w, |_, window, cx| {
                field.read(cx).focus_handle(cx).is_focused(window) && field.update(cx, |f, cx| f.marked_text_range(window, cx)).is_some()
            })
            .expect("the window");
    let up = still_up(cx, p, o);
    Took { got, page_seen, hovered, focus_kept, composing, up, reused }
}

/// Every surface under `o` in `state`, the page drawn by its port, or
/// `flat`: in its pane, apart and uncached, as a view pane is on main (the
/// fixture). A fresh window each surface.
fn pairings(cx: &mut TestAppContext, o: Over, state: State, flat: bool) -> Vec<(Surface, Took)> {
    let mut out = Vec::new();
    for s in SURFACES {
        let name = format!("i8-{o:?}-{state:?}-{s:?}-{flat}");
        let p = page_window(cx, &name, (1440., 900.), BLOCKS);
        changed(cx, &p.pg, |v| v.app_settings.split = true);
        p.page.update(cx, |pg, cx| {
            pg.gate.flat.set(flat);
            pg.set_geometry(cx, |g| g.grid_full = true);
        });
        p.view().update(cx, |_, cx| cx.notify());
        if o == Over::Gear {
            p.view().update(cx, |v, cx| v.toggle_panel(true, cx));
            land(cx, &p.pg);
        }
        settle(cx, p.w(), 8);
        let at = open_over(cx, &p, o);
        let took = pairing(cx, &p, o, s, at, state);
        out.push((s, took));
        close(cx, p);
    }
    out
}

/// What I8 holds a pairing to: the page gets what a view pane drawn at
/// one level gets on main (`fixture`); under an overlay that occludes (a
/// menu, the palette, the op log) that is nothing, and the overlay is what
/// is seen; the focus goes where it goes on main, and a composition stays.
/// A captured drag is the grab's to its release, as on main.
fn judge(o: Over, state: State, s: Surface, t: &Took, fixture: &Took) -> Option<String> {
    let occludes = matches!(o, Over::Menu | Over::Picker | Over::Palette | Over::OpLog | Over::Gear);
    let page: Vec<_> = t.got.iter().filter(|(x, _)| *x != Surface::Grab || state != State::Captured).collect();
    let fail = if o == Over::Drop && !fixture.up {
        Some("unmeasured: the test raised no drop layer (GPUI's drag up, the desk's none)".into())
    } else if let Some(r) = &t.reused {
        Some(format!("the page rendered in the app's frame, not drawn from its records: {r}"))
    } else if t.up != fixture.up {
        Some(format!("the overlay up after: here {}, on main {}", t.up, fixture.up))
    } else if t.got != fixture.got {
        Some(format!("got {:?}, a pane on main {:?}", t.got, fixture.got))
    } else if occludes && t.up && (!page.is_empty() || t.page_seen || t.hovered) {
        Some(format!("under an occluding overlay: got {page:?}, page seen {}, hover {}", t.page_seen, t.hovered))
    } else if t.page_seen != fixture.page_seen || t.hovered != fixture.hovered {
        Some(format!("seen: page {} hover {}, on main page {} hover {}", t.page_seen, t.hovered, fixture.page_seen, fixture.hovered))
    } else if t.focus_kept != fixture.focus_kept {
        Some(format!("the focus: kept {}, on main {}", t.focus_kept, fixture.focus_kept))
    } else if t.composing != fixture.composing {
        Some(format!("the composition: kept {}, on main {}", t.composing, fixture.composing))
    } else {
        None
    };
    fail.map(|f| format!("{o:?} {state:?} {s:?}: {f}"))
}

fn i8_state(cx: &mut TestAppContext, state: State) {
    let mut fails = Vec::new();
    for o in OVERS {
        let fixture = pairings(cx, o, state, true);
        let ported = pairings(cx, o, state, false);
        for ((s, t), (_, f)) in ported.iter().zip(&fixture) {
            fails.extend(judge(o, state, *s, t, f));
        }
    }
    assert!(fails.is_empty(), "I8 {state:?}: {} pairings failed:\n{}", fails.len(), fails.join("\n"));
}

#[gpui_kit::test]
fn i8_fresh(cx: &mut TestAppContext) {
    i8_state(cx, State::Fresh);
}

#[gpui_kit::test]
fn i8_reused(cx: &mut TestAppContext) {
    i8_state(cx, State::Reused);
}

#[gpui_kit::test]
fn i8_scrolled(cx: &mut TestAppContext) {
    i8_state(cx, State::Scrolled);
}

#[gpui_kit::test]
fn i8_clipped_at_the_panes_edge(cx: &mut TestAppContext) {
    i8_state(cx, State::Clipped);
}

#[gpui_kit::test]
fn i8_mid_edit(cx: &mut TestAppContext) {
    i8_state(cx, State::MidEdit);
}

#[gpui_kit::test]
fn i8_an_ime_composition_in_the_focused_field(cx: &mut TestAppContext) {
    i8_state(cx, State::Ime);
}

#[gpui_kit::test]
fn i8_a_drag_begun_on_the_page(cx: &mut TestAppContext) {
    i8_state(cx, State::Captured);
}

#[gpui_kit::test]
fn i8_hidden_and_shown_again(cx: &mut TestAppContext) {
    i8_state(cx, State::Reshown);
}

#[test]
fn i8_covers_every_state() {
    assert_eq!(STATES.len() * OVERS.len() * SURFACES.len(), 448, "I8's pairings: 8 states × 7 overlays × 8 surfaces");
}

/// I8's last part: a page's own overlay over the sibling it crosses, under
/// each app overlay: seen and reached as the app overlay.
#[gpui_kit::test]
fn i8_a_blocks_overlay_under_each_app_overlay(cx: &mut TestAppContext) {
    let mut fails = Vec::new();
    for o in [Over::Menu, Over::Picker, Over::Palette, Over::OpLog, Over::Gear] {
        let p = page_window(cx, &format!("i8-own-{o:?}"), (1440., 900.), BLOCKS);
        if o == Over::Gear {
            p.view().update(cx, |v, cx| v.toggle_panel(true, cx));
            land(cx, &p.pg);
        }
        p.page.update(cx, |pg, cx| pg.set_geometry(cx, |g| g.grid_full = true));
        settle(cx, p.w(), 8);
        let at = open_over(cx, &p, o);
        // Block 1 there, its overlay across block 2 under the point.
        place(cx, &p, Surface::Block(1), point(at.x - px(130.), at.y + px(8.)), false, false);
        let b1 = p.page.read_with(cx, |s, _| s.blocks[1].clone());
        b1.update(cx, |b, cx| {
            b.overlay = true;
            cx.notify();
        });
        settle(cx, p.w(), 4);
        let Some(ov) = painted(cx, p.w(), "page-overlay") else {
            fails.push(format!("{o:?}: the overlay not painted"));
            continue;
        };
        if !(ov.left() < at.x && at.x < ov.right() && ov.top() < at.y && at.y < ov.bottom()) {
            fails.push(format!("{o:?}: the overlay {ov:?} isn't under {at:?}"));
            continue;
        }
        log(cx, &p.page);
        move_to(cx, p.w(), at, false);
        let top = seen(&quads(cx, p.w()), at);
        wheel(cx, p.w(), at, 20.);
        down(cx, p.w(), at);
        up(cx, p.w(), at);
        let got = log(cx, &p.page);
        if top.is_some_and(|q| page_fill(q.solid)) || !got.is_empty() {
            fails.push(format!("{o:?}: seen {top:?}, the page got {got:?}"));
        }
        close(cx, p);
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// The dock's menu (a popup of the page's, its own port at `z::MENU`) up
/// with each app overlay, the two crossing at a point: the one seen on top
/// is the one reached, in every pairing; and which is on top is the
/// priority order (over the app's menus, the picker, the gear menu, the
/// grabs and the drop layer; under the palette and the op log).
#[gpui_kit::test]
fn a_pages_popup_with_each_app_overlay(cx: &mut TestAppContext) {
    let mut fails = Vec::new();
    for o in OVERS {
        let p = page_window(cx, &format!("popup-{o:?}"), (1440., 900.), BLOCKS);
        changed(cx, &p.pg, |v| v.app_settings.split = true);
        if o == Over::Gear {
            p.view().update(cx, |v, cx| v.toggle_panel(true, cx));
            land(cx, &p.pg);
        }
        let at = open_over(cx, &p, o);
        // The dock put so its menu's middle is at the point.
        let slot = p.page.read_with(cx, |pg, _| pg.slot.bounds()).expect("the slot");
        let [x, y, w, h] = POPUP;
        let (dx, dy) = (f32::from(at.x) - f32::from(slot.left()) - x - w / 2., f32::from(at.y) - f32::from(slot.top()) - y - h / 2.);
        let dock = p.page.read_with(cx, |pg, _| pg.dock.clone());
        p.page.update(cx, |pg, cx| pg.set_geometry(cx, |g| g.dock = Some([dx, dy - 400., DOCK_W, 400.])));
        dock.update(cx, |d, cx| {
            d.menu = true;
            cx.notify();
        });
        settle(cx, p.w(), 8);
        let Some(pop) = painted(cx, p.w(), "page-popup") else {
            fails.push(format!("{o:?}: the popup not painted"));
            close(cx, p);
            continue;
        };
        assert!(pop.left() < at.x && at.x < pop.right() && pop.top() < at.y && at.y < pop.bottom(), "{o:?}: the popup under the point");
        log(cx, &p.page);
        let held = o == Over::Drop;
        let top = seen_past_a_drag(cx, p.w(), at, held);
        let popup_seen = top.is_some_and(|q| q.solid == Some(fill_of(Surface::Popup)) || q.solid == Some(hover_fill()));
        wheel(cx, p.w(), at, 20.);
        if !held {
            down(cx, p.w(), at);
            up(cx, p.w(), at);
        }
        let got = log(cx, &p.page);
        let popup_reached = got.iter().any(|(s, _)| *s == Surface::Popup);
        let others: Vec<_> = got.iter().filter(|(s, _)| *s != Surface::Popup).collect();
        let want_on_top = !matches!(o, Over::Palette | Over::OpLog);
        if popup_seen != popup_reached || popup_seen != want_on_top || !others.is_empty() {
            fails.push(format!(
                "{o:?}: popup seen {popup_seen}, reached {popup_reached} (on top: {want_on_top}); others got {others:?}; seen {top:?}"
            ));
        }
        close(cx, p);
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

// ── one door for deferred draws ───────────────────────────────────────

/// Every deferred draw the desk makes goes through one door
/// (`beat::over`, `beat::layer`, `views::apart`, all three on
/// `beat::defer`): no `deferred(` and no `defer_draw(` anywhere else.
#[test]
fn every_deferral_goes_through_the_helper() {
    let (deferred, defer_draw) = (concat!("deferred", "("), concat!("defer_", "draw("));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("src").flatten().map(|e| e.path()).collect();
    files.extend(std::fs::read_dir(dir.join("agent_rail")).into_iter().flatten().flatten().map(|e| e.path()));
    for f in files.into_iter().filter(|f| f.extension().is_some_and(|e| e == "rs")) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(&f).expect("a source file");
        for (n, line) in src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if code.contains(deferred) || (code.contains(defer_draw) && !(name == "beat.rs" && code.contains("window.defer_"))) {
                found.push(format!("{name}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "deferred outside the one door:\n{}", found.join("\n"));
}

/// The inventory (SPEC §8.2): each site that defers, by file, through
/// which helper, at which priority (a call's last `z::`). A site added,
/// moved to another helper or another priority fails here until this
/// table (and the PR's) says it.
#[test]
fn the_inventory_is_the_table() {
    let want: &[(&str, &str, &str, usize)] = &[
        ("app.rs", "apart", "APART", 1),
        ("app.rs", "over", "GEAR", 1),
        ("app.rs", "over", "MENU", 1),
        ("beat.rs", "layer", "APART", 1),
        ("beat.rs", "over", "BEAT", 1),
        ("choice.rs", "over", "MENU", 1),
        ("chrome.rs", "layer", "APART", 1),
        ("chrome.rs", "over", "GEAR", 1),
        ("chrome.rs", "over", "TOP", 3),
        ("motion.rs", "over", "OVER", 1),
        ("oplog.rs", "over", "PALETTE", 1),
        // The page's port and its menu's; the fixture's pane (tests).
        ("page.rs", "apart", "APART", 1),
        ("page.rs", "layer", "APART", 1),
        ("page.rs", "over", "MENU", 1),
        ("palette.rs", "over", "PALETTE", 1),
        ("tray.rs", "over", "MENU", 1),
        ("views.rs", "over", "OVER", 1),
        ("wtabs.rs", "over", "MENU", 2),
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut have: Vec<(String, String, String, usize)> = Vec::new();
    for f in std::fs::read_dir(&dir).expect("src").flatten().map(|e| e.path()) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        if name.ends_with("_tests.rs") || f.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        // The code, its comments out.
        let src = std::fs::read_to_string(&f).expect("a source file");
        let code: String = src.lines().map(|l| format!("{}\n", l.split("//").next().unwrap_or(""))).collect();
        for (helper, call) in [("over", "beat::over("), ("layer", "beat::layer("), ("apart", "views::apart(")] {
            for (at, _) in code.match_indices(call) {
                // The call's arguments: to its closing paren.
                let args = &code[at + call.len()..];
                let mut depth = 1;
                let end = args
                    .char_indices()
                    .find(|&(_, c)| {
                        depth += match c {
                            '(' => 1,
                            ')' => -1,
                            _ => 0,
                        };
                        depth == 0
                    })
                    .map_or(args.len(), |(i, _)| i);
                let prio = match helper {
                    "apart" => "APART".to_string(),
                    _ => args[..end]
                        .rsplit("z::")
                        .next()
                        .map(|r| r.chars().take_while(|c| c.is_ascii_uppercase()).collect())
                        .unwrap_or_default(),
                };
                match have.iter_mut().find(|h| h.0 == name && h.1 == helper && h.2 == prio) {
                    Some(h) => h.3 += 1,
                    None => have.push((name.clone(), helper.to_string(), prio, 1)),
                }
            }
        }
    }
    have.sort();
    let mut want: Vec<_> = want.iter().map(|(f, h, p, n)| (f.to_string(), h.to_string(), p.to_string(), *n)).collect();
    want.sort();
    assert_eq!(have, want, "the inventory moved: update this table and the PR's");
}

/// Overlays up together (the grabs, the palette, the op log, a pane's
/// menu, the gear menu), in a window with a page (its menu up too) and the
/// same window with Settings there instead (main's view pane): the app's overlays prepainted in the same order (the order the
/// pointer reaches them in, `window.rs:1169-1184`), each frame's page draws
/// before every overlay (a page is one round deep, its draws at
/// `z::APART`), the page's menu among the overlays by its priority, and
/// the deepest round under GPUI's ten.
#[gpui_kit::test]
fn overlays_keep_their_order_with_a_page(cx: &mut TestAppContext) {
    let run = |cx: &mut TestAppContext, with_page: bool| {
        let pg = window(cx, &format!("order-{with_page}"), (1440., 900.));
        if with_page {
            let page = open_page(cx, &pg, BLOCKS);
            let (b1, dock) = page.read_with(cx, |s, _| (s.blocks[1].clone(), s.dock.clone()));
            b1.update(cx, |b, cx| {
                b.overlay = true;
                cx.notify();
            });
            dock.update(cx, |d, cx| {
                d.menu = true;
                cx.notify();
            });
        } else {
            // A view in the pane as on main (the same window but the page).
            pg.view.update(cx, |v, cx| v.open_view(Kind::Settings, cx));
            wait(cx, pg.w, &pg.view, 1000);
        }
        changed(cx, &pg, |v| v.app_settings.split = true);
        let tab = pg.view.read_with(cx, |v, _| v.model.tabs.iter().find(|t| t.kind == Kind::Session).map(|t| t.id)).expect("a tab");
        crate::beat::rounds::start();
        cx.update_window(pg.w, |_, window, cx| {
            pg.view.update(cx, |v, cx| {
                v.open_palette(crate::palette::Mode::Commands, window, cx);
                v.oplog_toggle(window, cx);
                v.open_session_menu(crate::app::SessionAt::Tab(tab), point(px(500.), px(300.)), window, cx);
                cx.notify();
            })
        })
        .expect("the window");
        settle(cx, pg.w, 8);
        pg.view.update(cx, |v, cx| {
            v.gear_menu = true;
            cx.notify();
        });
        settle(cx, pg.w, 8);
        crate::beat::rounds::take()
    };
    let main = run(cx, false);
    let now = run(cx, true);
    let app_overlays = |d: &[crate::beat::rounds::Drawn]| {
        d.iter()
            .filter(|d| d.priority > crate::beat::z::APART && !d.file.ends_with("page.rs"))
            .map(|d| (d.file, d.line))
            .collect::<Vec<_>>()
    };
    // A frame's draws: GPUI prepaints a frame's rounds in order, each by
    // priority (`window.rs:4104-4181`); the next frame begins where
    // (round, priority) goes back.
    let frames = |d: &[crate::beat::rounds::Drawn]| {
        let mut out: Vec<Vec<crate::beat::rounds::Drawn>> = Vec::new();
        for x in d {
            match out.last_mut() {
                Some(f) if f.last().is_some_and(|y| (y.round, y.priority) <= (x.round, x.priority)) => f.push(*x),
                _ => out.push(vec![*x]),
            }
        }
        out
    };
    let fullest = |d: &[crate::beat::rounds::Drawn]| {
        let fs = frames(d);
        let most = fs.iter().map(|f| app_overlays(f).len()).max().unwrap_or(0);
        fs.into_iter().rfind(|f| app_overlays(f).len() == most).unwrap_or_default()
    };
    let (a, b) = (fullest(&main), fullest(&now));
    assert!(!app_overlays(&b).is_empty(), "overlays drawn");
    assert_eq!(app_overlays(&b), app_overlays(&a), "the app's overlays prepainted in main's order, with a page");
    for f in frames(&now) {
        let page_last = f.iter().rposition(|d| d.file.ends_with("page.rs") && d.priority == crate::beat::z::APART);
        let first_over = f.iter().position(|d| d.priority > crate::beat::z::APART);
        if let (Some(pl), Some(fo)) = (page_last, first_over) {
            assert!(pl < fo, "the page's draws before every overlay in a frame: {f:?}");
        }
        // The page's menu: after the app's draws below `MENU` and at it,
        // before those above it.
        if let Some(pm) = f.iter().position(|d| d.file.ends_with("page.rs") && d.priority == crate::beat::z::MENU) {
            assert!(f[..pm].iter().all(|d| d.priority <= crate::beat::z::MENU || d.round < f[pm].round), "below the page's menu: {f:?}");
            assert!(
                f[pm + 1..].iter().all(|d| d.priority >= crate::beat::z::MENU || d.round > f[pm].round),
                "above the page's menu: {f:?}"
            );
        }
    }
    let page_rounds: Vec<usize> = now.iter().filter(|d| d.file.ends_with("page.rs")).map(|d| d.round).collect();
    assert!(!page_rounds.is_empty() && page_rounds.iter().all(|r| *r == 1), "the page's draws in round 1: {page_rounds:?}");
    let deepest = now.iter().map(|d| d.round).max().unwrap_or(0);
    num("overlay order", (app_overlays(&b), deepest));
    assert!(deepest <= crate::beat::MAX_ROUNDS, "the deepest round {deepest} under GPUI's ten");
}

/// The door's own rule, on a view of its own: a deferral is one round past
/// where it stands, an overlay in an overlay one past it, and the deepest
/// nest the inventory has (a choice inside a menu inside a pane drawn
/// apart inside another) is under GPUI's ten.
#[gpui_kit::test]
fn a_deferral_is_one_round_past_where_it_stands(cx: &mut TestAppContext) {
    use gpui_kit::{Context, IntoElement, ParentElement as _, Render, Styled as _, div};
    struct Nest;
    impl Render for Nest {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let choice = crate::beat::over(div().size_full(), crate::beat::z::MENU);
            let menu = crate::beat::over(div().size_full().child(choice), crate::beat::z::MENU);
            let inner = crate::views::apart(div().size_full().child(menu));
            let outer = crate::views::apart(div().size_full().child(inner));
            div()
                .size_full()
                .child(outer)
                .child(crate::beat::over(div().size_full(), crate::beat::z::PALETTE))
                .child(crate::beat::layer(div().size_full(), crate::beat::z::APART))
        }
    }
    let window = cx.add_window(|_, _| Nest);
    crate::beat::rounds::start();
    window.update(cx, |_, _, cx| cx.notify()).expect("the window");
    cx.run_until_parked();
    let d = crate::beat::rounds::take();
    let rounds = |p: usize| d.iter().filter(|x| x.priority == p).map(|x| x.round).collect::<Vec<_>>();
    assert_eq!(rounds(crate::beat::z::APART), vec![1, 1, 2], "a pane apart and a layer, then the pane apart in it");
    assert_eq!(rounds(crate::beat::z::PALETTE), vec![1], "a top-level overlay: round 1");
    assert_eq!(rounds(crate::beat::z::MENU), vec![3, 4], "a menu one round past its pane, a choice one past the menu");
    assert!(d.iter().all(|x| x.round <= crate::beat::MAX_ROUNDS), "under GPUI's ten: {d:?}");
}
