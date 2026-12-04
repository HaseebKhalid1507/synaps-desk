//! Agent pages, R3 step 1 (SPEC §8.2): the topology a page is drawn in,
//! on stand-in blocks, so the isolation gate (I1 to I8) can hold it before
//! any block kind is built on it. No block kind is here: every view draws
//! fake content at the caps.
//!
//! ```text
//! AppView
//! └ the pane's slot
//!   └ apart → SHELL           slots only: no text, no content
//!       ├ apart → HEAD        the two zones and the state line
//!       ├ the grid's scroll area, a slot a block
//!       │   └ apart → BLOCK i  its header and body (block 1: its overlay, apart again)
//!       └ apart → DOCK        the tail and the composer
//! ```
//!
//! Every view counts its renders ([`Gate`]), and each view's element is
//! timed as it is prepainted ([`Timed`]): for a view that renders, that is
//! its render, its layout and its prepaint together (gpui-pre 0.3.12
//! `view.rs:570-580`).
//!
//! **Its cache only from the frame before** ([`Gate::keeps`]). GPUI replays
//! a cached view by the ranges it recorded the last time its element was
//! prepainted (`view.rs:552-561`), read against the window's last frame
//! (`window.rs:4244-4290`). A view drawn apart inside the shell is
//! prepainted only in a frame the shell renders: a frame that reuses the
//! shell replays it with the shell and leaves its record as it was, so the
//! next frame the shell renders would replay it by a stale record. So a
//! child is drawn from its cache only when the window's previous draw
//! prepainted it, as [`crate::motion::Motion::pane_cache_holds`] does for a
//! pane; otherwise it renders.

#![cfg_attr(not(test), allow(dead_code))]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::fonts::TextPx as _;
use crate::motion::Motion;

/// Blocks on a page at its cap (SPEC §1.8).
pub(crate) const BLOCKS: usize = 24;
/// Rows a block draws (F7's cap is 24 a block; a dense page's blocks show
/// what their height holds).
pub(crate) const ROWS: usize = 10;
/// Quads a block's chart paints: 24 blocks of them and their text are the
/// page's 12,000 primitives on screen (F8).
pub(crate) const CHART: usize = 240;
/// The dock's tail: its rows (F7).
pub(crate) const TAIL: usize = 24;
/// The head's height.
pub(crate) const HEAD_H: f32 = 64.;
/// The dock's width.
pub(crate) const DOCK_W: f32 = 300.;
/// A block's height in the dense grid, and the gap.
pub(crate) const BLOCK_H: f32 = 176.;
const GAP: f32 = 4.;
/// The dense grid: 6 blocks a row (a span of 2 of 12), 4 rows, and a
/// row's room more below them so the grid scrolls.
const COLS: usize = 6;

/// A page's views ([`Gate`]'s counts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Which {
    Shell,
    Head,
    Block(usize),
    Dock,
}

/// What on a page can be pointed at ([`Gate::log`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Surface {
    /// The grid's scroll area: the shell's only painted element.
    Grid,
    Head,
    /// A block's body.
    Block(usize),
    /// A block's button (a tab stop).
    Button(usize),
    /// Block 0's form field (it keeps the focus and an IME composition).
    Field,
    /// Block 0's own scroll.
    Scroll,
    /// Block 0's grab (and the last block's): a press captures the pointer
    /// (a drag begun on the page).
    Grab,
    /// Block 1's overlay (an ask, a provenance list), across block 2.
    Overlay,
    /// The dock's tail.
    Tail,
    /// The dock's composer.
    Composer,
}

/// What a surface was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Got {
    Hover,
    Move,
    Wheel,
    Down,
    Up,
    /// A move while it holds the pointer.
    Drag,
}

/// Each surface's own fill: what is seen on top at a point is the fill of
/// the topmost quad there.
pub(crate) fn fill_of(s: Surface) -> Hsla {
    let n = match s {
        Surface::Grid => 1,
        Surface::Head => 2,
        Surface::Block(i) => 10 + i,
        Surface::Button(i) => 40 + i,
        Surface::Field => 70,
        Surface::Scroll => 71,
        Surface::Grab => 72,
        Surface::Overlay => 73,
        Surface::Tail => 74,
        Surface::Composer => 75,
    };
    hsla(n as f32 / 100., 0.61, 0.37, 1.)
}

/// Every page surface's hover fill.
pub(crate) fn hover_fill() -> Hsla {
    hsla(0.99, 0.61, 0.37, 1.)
}

/// A slot's place: x and width across the grid (a fraction, or px), y and
/// height in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: Len,
    pub(crate) y: f32,
    pub(crate) w: Len,
    pub(crate) h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Len {
    Frac(f32),
    Px(f32),
}

impl Len {
    fn length(self) -> Length {
        match self {
            Len::Frac(f) => relative(f).into(),
            Len::Px(p) => px(p).into(),
        }
    }
}

/// The geometry: the slots' rectangles, kept (SPEC §8.2: worked out off
/// the UI thread; here, set). The head and the dock in the shell's own
/// px when moved; the blocks in the grid's content.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub(crate) blocks: Vec<Rect>,
    /// The grid's content height.
    pub(crate) content_h: f32,
    pub(crate) head: Option<[f32; 4]>,
    pub(crate) dock: Option<[f32; 4]>,
    /// The grid fills the shell (the head and the dock where they are put).
    pub(crate) grid_full: bool,
}

impl Geometry {
    /// 24 blocks, 6 across and 4 down, all in view at 1440 × 900, the grid
    /// one row taller than that.
    pub(crate) fn dense(blocks: usize) -> Self {
        let w = 1. / COLS as f32;
        let blocks = (0..blocks)
            .map(|i| Rect { x: Len::Frac((i % COLS) as f32 * w), y: (i / COLS) as f32 * (BLOCK_H + GAP), w: Len::Frac(w), h: BLOCK_H })
            .collect::<Vec<_>>();
        let rows = blocks.len().div_ceil(COLS) + 1;
        Geometry { blocks, content_h: rows as f32 * (BLOCK_H + GAP), head: None, dock: None, grid_full: false }
    }
}

/// What a page's views keep between frames and count: the gate's meters.
pub(crate) struct Gate {
    fx: Rc<Motion>,
    renders: RefCell<HashMap<Which, u64>>,
    /// The window draw (its paints before it) each view's element was last
    /// prepainted in.
    drawn_at: RefCell<HashMap<Which, u64>>,
    /// The deferred round each view was last prepainted in.
    rounds: RefCell<HashMap<Which, usize>>,
    /// The shell's render, layout and prepaint, each time it rendered (ns).
    pub(crate) shell_ns: RefCell<Vec<u64>>,
    /// The shell's element, each time its cache held (ns).
    pub(crate) reuse_ns: RefCell<Vec<u64>>,
    /// Each block's render, layout and prepaint, each time it rendered (ns).
    pub(crate) block_ns: RefCell<Vec<u64>>,
    /// The layout nodes the shell's last render built.
    pub(crate) nodes: Cell<usize>,
    /// What each surface was given, in order.
    pub(crate) log: RefCell<Vec<(Surface, Got)>>,
    /// Off: every child drawn from its cache, whatever drew before (the
    /// topology as §8.2 has it; tests only).
    pub(crate) guard: Cell<bool>,
    /// On: the head, the blocks and the dock drawn in the shell's own draw,
    /// uncached (one level deep, as a pane is on main: I8's fixture).
    pub(crate) flat: Cell<bool>,
}

impl Gate {
    fn new(fx: Rc<Motion>) -> Self {
        Gate {
            fx,
            renders: RefCell::default(),
            drawn_at: RefCell::default(),
            rounds: RefCell::default(),
            shell_ns: RefCell::default(),
            reuse_ns: RefCell::default(),
            block_ns: RefCell::default(),
            nodes: Cell::new(0),
            log: RefCell::default(),
            guard: Cell::new(true),
            flat: Cell::new(false),
        }
    }

    pub(crate) fn renders(&self, w: Which) -> u64 {
        self.renders.borrow().get(&w).copied().unwrap_or(0)
    }

    fn rendered(&self, w: Which) {
        *self.renders.borrow_mut().entry(w).or_default() += 1;
    }

    /// The deferred round view `w` was last prepainted in.
    pub(crate) fn round(&self, w: Which) -> Option<usize> {
        self.rounds.borrow().get(&w).copied()
    }

    fn got(&self, s: Surface, g: Got) {
        self.log.borrow_mut().push((s, g));
    }

    /// View `w` may be drawn from its cache this frame: the window's last
    /// draw prepainted its element (so its record is that frame's).
    fn keeps(&self, w: Which) -> bool {
        let now = self.fx.window_paints.get();
        !self.guard.get() || self.drawn_at.borrow().get(&w).is_some_and(|&d| d + 1 == now)
    }

    fn prepainted(&self, w: Which, ns: u64, rendered: bool) {
        self.drawn_at.borrow_mut().insert(w, self.fx.window_paints.get());
        self.rounds.borrow_mut().insert(w, crate::beat::at().round);
        match (w, rendered) {
            (Which::Shell, true) => self.shell_ns.borrow_mut().push(ns),
            (Which::Shell, false) => self.reuse_ns.borrow_mut().push(ns),
            (Which::Block(_), true) => self.block_ns.borrow_mut().push(ns),
            _ => {}
        }
    }
}

/// A view's element, timed as it is prepainted: for a view that renders,
/// its render, layout and prepaint; for one whose cache holds, its reuse.
struct Timed {
    child: AnyElement,
    gate: Rc<Gate>,
    which: Which,
}

impl IntoElement for Timed {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Timed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let before = self.gate.renders(self.which);
        let t = Instant::now();
        self.child.prepaint(window, cx);
        let ns = t.elapsed().as_nanos() as u64;
        self.gate.prepainted(self.which, ns, self.gate.renders(self.which) != before);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// `view` in its slot, from its cache when `keep` (filling the slot).
fn timed(view: AnyView, keep: bool, gate: &Rc<Gate>, which: Which) -> Timed {
    let child = if keep { view.cached(StyleRefinement::default().size_full()).into_any_element() } else { view.into_any_element() };
    Timed { child, gate: gate.clone(), which }
}

/// The page tab's element in its pane's slot: the shell, from its cache
/// when the pane's holds ([`crate::motion::Motion::pane_cache_holds`]), to
/// be drawn apart ([`crate::views::apart`]).
pub(crate) fn slot(shell: &Entity<Shell>, keep: bool, cx: &App) -> AnyElement {
    let gate = shell.read(cx).gate.clone();
    timed(AnyView::from(shell.clone()), keep, &gate, Which::Shell).into_any_element()
}

/// The pointer's events on `el`, logged as `s`'s; its own fill, a hover
/// fill, and the page's cursor.
fn listen(el: Stateful<Div>, s: Surface, gate: &Rc<Gate>) -> Stateful<Div> {
    let [a, b, c, d, e] = [0; 5].map(|_| gate.clone());
    el.bg(fill_of(s))
        .hover(|st| st.bg(hover_fill()))
        .cursor(CursorStyle::Crosshair)
        .on_hover(move |on, _, _| {
            if *on {
                a.got(s, Got::Hover);
            }
        })
        .on_mouse_move(move |_, _, _| b.got(s, Got::Move))
        .on_scroll(move |_, _, _| c.got(s, Got::Wheel))
        .on_mouse_down(MouseButton::Left, move |_, _, _| d.got(s, Got::Down))
        .on_mouse_up(MouseButton::Left, move |_, _, _| e.got(s, Got::Up))
}

fn text(s: impl Into<SharedString>) -> Div {
    div().h(px(14.)).text_px(12.).whitespace_nowrap().child(s.into())
}

// ── the views ─────────────────────────────────────────────────────────

/// The page's shell: its key context and focus scope, and slots.
pub(crate) struct Shell {
    pub(crate) gate: Rc<Gate>,
    pub(crate) head: Entity<Head>,
    pub(crate) blocks: Vec<Entity<Block>>,
    pub(crate) dock: Entity<Dock>,
    pub(crate) geometry: Geometry,
    pub(crate) scroll: ScrollHandle,
    pub(crate) focus: FocusHandle,
}

/// The page's key context (§6.9: the prompt's keys stop here).
pub(crate) const PAGE_CTX: &str = "AgentPage";

impl Shell {
    /// A stand-in page of `blocks` blocks (at most [`BLOCKS`]).
    pub(crate) fn make(fx: Rc<Motion>, blocks: usize, window: &mut Window, cx: &mut App) -> Entity<Shell> {
        let gate = Rc::new(Gate::new(fx));
        let head = cx.new(|_| Head { gate: gate.clone(), line: 0 });
        let blocks = (0..blocks.min(BLOCKS))
            .map(|i| {
                let field = (i == 0).then(|| cx.new(|cx| InputState::new(window, cx)));
                cx.new(|cx| Block {
                    gate: gate.clone(),
                    i,
                    value: 0,
                    button: cx.focus_handle().tab_stop(true),
                    field,
                    scroll: ScrollHandle::new(),
                    overlay: false,
                })
            })
            .collect::<Vec<_>>();
        let dock =
            cx.new(|cx| Dock { gate: gate.clone(), lines: 0, composer: cx.focus_handle().tab_stop(true), tail: ScrollHandle::new() });
        let geometry = Geometry::dense(blocks.len());
        cx.new(|cx| Shell { gate, head, blocks, dock, geometry, scroll: ScrollHandle::new(), focus: cx.focus_handle() })
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let g = self.gate.clone();
        g.rendered(Which::Shell);
        let view = |which: Which, v: AnyView| {
            if g.flat.get() {
                timed(v, false, &g, which).into_any_element()
            } else {
                crate::views::apart(timed(v, g.keeps(which), &g, which)).into_any_element()
            }
        };
        let slots = self.blocks.iter().zip(&self.geometry.blocks).enumerate().map(|(i, (b, r))| {
            div()
                .absolute()
                .left(r.x.length())
                .top(px(r.y))
                .w(r.w.length())
                .h(px(r.h))
                .child(view(Which::Block(i), AnyView::from(b.clone())))
        });
        let at = |d: Div, r: Option<[f32; 4]>, or: fn(Div) -> Div| match r {
            Some([x, y, w, h]) => d.left(px(x)).top(px(y)).w(px(w)).h(px(h)),
            None => or(d),
        };
        let full = self.geometry.grid_full;
        let head = at(div().absolute(), self.geometry.head, |d| d.left_0().top_0().right(px(DOCK_W)).h(px(HEAD_H)))
            .child(view(Which::Head, AnyView::from(self.head.clone())));
        let dock = at(div().absolute(), self.geometry.dock, |d| d.top_0().right_0().bottom_0().w(px(DOCK_W)))
            .child(view(Which::Dock, AnyView::from(self.dock.clone())));
        // The root, the grid, its content, the head's and the dock's slots
        // and their views; a slot and a view a block.
        g.nodes.set(5 + 2 + 2 * self.blocks.len());
        div()
            .id("page-shell")
            .key_context(PAGE_CTX)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .on_key_down(cx.listener(|_, ev: &KeyDownEvent, window, cx| {
                let m = &ev.keystroke.modifiers;
                if crate::app::card_key(&ev.keystroke).is_some() {
                    // A prompt's keys stop here (§6.9): none reaches a
                    // prompt above the page.
                    cx.stop_propagation();
                } else if ev.keystroke.key == "tab" && !(m.control || m.alt || m.platform || m.function) {
                    if m.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("page-grid")
                    .debug_selector(|| "page-grid".into())
                    .absolute()
                    .left_0()
                    .top(px(if full { 0. } else { HEAD_H }))
                    .bottom_0()
                    .right(px(if full { 0. } else { DOCK_W }))
                    .bg(fill_of(Surface::Grid))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().relative().w_full().h(px(self.geometry.content_h)).children(slots)),
            )
            .child(head)
            .child(dock)
    }
}

/// The head: the origin line, the title, and the state line (§6.1).
pub(crate) struct Head {
    gate: Rc<Gate>,
    /// The state line's change (I3).
    pub(crate) line: u64,
}

impl Render for Head {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.gate.rendered(Which::Head);
        listen(div().id("page-head").debug_selector(|| "page-head".into()), Surface::Head, &self.gate)
            .size_full()
            .flex()
            .flex_col()
            .p(px(6.))
            .child(text("AGENT PAGE · avante · ~/Projects/stand-in · r14 · 10:42 · …3f9a"))
            .child(text("A stand-in page: 24 blocks at their caps"))
            .child(text(format!("state · line {}", self.line)))
    }
}

/// A stand-in block: its header, rows, a chart of quads; a button; block
/// 0's field, scroll and grab; block 1's overlay across block 2.
pub(crate) struct Block {
    gate: Rc<Gate>,
    i: usize,
    /// Its value (I1: a value lands).
    pub(crate) value: u64,
    pub(crate) button: FocusHandle,
    pub(crate) field: Option<Entity<InputState>>,
    pub(crate) scroll: ScrollHandle,
    /// Block 1: its overlay shown.
    pub(crate) overlay: bool,
}

impl Render for Block {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (g, i, v) = (self.gate.clone(), self.i, self.value);
        g.rendered(Which::Block(i));
        let rows = (0..ROWS).map(|r| text(format!("{r:02} {:>6} {:>4}", (v + 1) * 7919 % 99991 + r as u64, i * r)));
        let body = listen(div().id(("page-body", i)).debug_selector(move || format!("page-body {i}")), Surface::Block(i), &g)
            .absolute()
            .inset_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .p(px(4.))
            .child(text(format!("BLOCK {i:02} · v{v}")))
            .children(rows);
        let chart = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let (x0, y0) = (b.origin.x, b.bottom() - px(24.));
                for q in 0..CHART {
                    let at = point(x0 + px((q % 60) as f32 * 1.5), y0 + px((q / 60) as f32 * 6.));
                    let h = ((q * 7 + v as usize) % 5) as f32 + 1.;
                    window.paint_quad(fill(Bounds::new(at, size(px(1.), px(h))), fill_of(Surface::Block(i))));
                }
            },
        )
        .absolute()
        .inset_0();
        let button = listen(div().id(("page-button", i)).debug_selector(move || format!("page-button {i}")), Surface::Button(i), &g)
            .track_focus(&self.button)
            .absolute()
            .right(px(4.))
            .top(px(4.))
            .w(px(28.))
            .h(px(16.));
        div()
            .size_full()
            .relative()
            .child(body)
            .child(chart)
            .child(button)
            .when_some(self.field.as_ref(), |d, f| {
                d.child(
                    listen(div().id("page-field").debug_selector(|| "page-field".into()), Surface::Field, &g)
                        .absolute()
                        .left(px(4.))
                        .top(px(24.))
                        .w(px(80.))
                        .h(px(24.))
                        .child(Input::new(f).appearance(false)),
                )
                .child(
                    listen(div().id("page-scroll").debug_selector(|| "page-scroll".into()), Surface::Scroll, &g)
                        .absolute()
                        .left(px(4.))
                        .top(px(56.))
                        .w(px(80.))
                        .h(px(48.))
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(div().flex().flex_col().children((0..12).map(|r| text(format!("s{r}"))))),
                )
                .child(grab(&g, i))
            })
            // The last block's grab: where I8's captured drag begins.
            .when(i + 1 == BLOCKS, |d| d.child(grab(&g, i)))
            .when(self.overlay, |d| {
                // An ask or a provenance list: its block's, drawn apart from
                // it, so over the sibling it crosses for the eye and the
                // pointer alike (§8.2).
                d.child(div().absolute().left(relative(0.75)).top(px(40.)).w(px(140.)).h(px(80.)).child(crate::views::apart(
                    listen(div().id("page-overlay").debug_selector(|| "page-overlay".into()), Surface::Overlay, &g).occlude().size_full(),
                )))
            })
    }
}

/// Block `i`'s grab (block 0's, the last block's): a press on it captures
/// the pointer until its release, as a drag begun on the page.
fn grab(gate: &Rc<Gate>, i: usize) -> impl IntoElement {
    let g = gate.clone();
    let canvas = canvas(
        |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
        move |b, hit, window, _| {
            window.paint_quad(fill(b, fill_of(Surface::Grab)));
            window.set_cursor_style(CursorStyle::Crosshair, &hit);
            let (down, moved, up) = (g.clone(), g.clone(), g.clone());
            let id = hit.id;
            window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left && hit.is_hovered(window) {
                    window.capture_pointer(hit.id);
                    down.got(Surface::Grab, Got::Down);
                }
            });
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && window.captured_hitbox() == Some(id) {
                    moved.got(Surface::Grab, Got::Drag);
                }
            });
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left && window.captured_hitbox() == Some(id) {
                    window.release_pointer();
                    up.got(Surface::Grab, Got::Up);
                }
            });
        },
    )
    .size_full();
    div().absolute().left(px(4.)).top(px(112.)).w(px(80.)).h(px(24.)).debug_selector(move || format!("page-grab {i}")).child(canvas)
}

/// The dock: its tail (the session's last rows) and its composer.
pub(crate) struct Dock {
    gate: Rc<Gate>,
    /// Rows streamed in (I2).
    pub(crate) lines: u64,
    pub(crate) composer: FocusHandle,
    pub(crate) tail: ScrollHandle,
}

impl Render for Dock {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let g = self.gate.clone();
        g.rendered(Which::Dock);
        let first = self.lines.saturating_sub(TAIL as u64);
        let rows = (first..self.lines.max(TAIL as u64)).map(|n| text(format!("{n:05} streamed words of the session, row {n}")));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                listen(div().id("page-tail").debug_selector(|| "page-tail".into()), Surface::Tail, &g)
                    .flex_1()
                    .min_h_0()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.tail)
                    .children(rows),
            )
            .child(
                listen(div().id("page-composer").debug_selector(|| "page-composer".into()), Surface::Composer, &g)
                    .track_focus(&self.composer)
                    .flex_none()
                    .h(px(48.))
                    .p(px(6.))
                    .child(text("Message the page's chat…")),
            )
    }
}

// Tests: the app's view's render, layout and prepaint, each frame it
// rendered (ns; agent pages' I5).
#[cfg(test)]
thread_local! {
    pub(crate) static APP_NS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// Tests: `child`'s prepaint timed into [`APP_NS`] when `drew` moved across it.
#[cfg(test)]
pub(crate) fn stopwatch(child: AnyElement, drew: impl Fn() -> u64 + 'static) -> AnyElement {
    Stopwatch { child, drew: Box::new(drew) }.into_any_element()
}

#[cfg(test)]
struct Stopwatch {
    child: AnyElement,
    drew: Box<dyn Fn() -> u64>,
}

#[cfg(test)]
impl IntoElement for Stopwatch {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

#[cfg(test)]
impl Element for Stopwatch {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let before = (self.drew)();
        let t = Instant::now();
        self.child.prepaint(window, cx);
        let ns = t.elapsed().as_nanos() as u64;
        if (self.drew)() != before {
            APP_NS.with(|v| v.borrow_mut().push(ns));
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
