//! Agent pages, R3 step 1b (`R3-ISOLATION-OPTIONS.md` §6, with Shady's
//! corrections): the page drawn from the window's root, on stand-in
//! blocks, so the isolation gate (I1 to I10) can hold it before any block
//! kind is built on it. No block kind is here: every view draws fake
//! content at the caps.
//!
//! ```text
//! the window's root (not cached: it renders in every draw)
//! ├ AppView (cached)
//! │   └ the page's pane: its slot (Slot): where the pane was laid out and
//! │     its clip; the page's own focus and key context
//! ├ the page's port, deferred at a pane's level (Port, z::APART)
//! │   └ the app's keys (crate::app::key_routing) → the page's keys
//! │       ├ GRID   a cached view: its blocks (views, drawn in it
//! │       │        uncached), block 1's overlay after them; its scroll
//! │       ├ HEAD   a cached view
//! │       └ DOCK   a cached view: its tail and its composer
//! └ the dock's menu, a port of its own (PopupPort, z::MENU)
//! ```
//!
//! **Visited or dropped.** GPUI replays a cached view by the ranges its
//! element recorded the last time it was prepainted and painted
//! (gpui-pre 0.3.12 `view.rs:552-565`, `:640-654`); a replay of an
//! ancestor copies the view's output and leaves its record as it was
//! (`window.rs:4244-4354`). The root is never replayed (it isn't cached),
//! so a view it draws is drawn in full in a frame (prepainted and painted)
//! or not drawn at all, and GPUI drops the state of one not drawn
//! (`window.rs:1199-1205`). [`Port`] draws its three views or none;
//! [`Gate::unpaired`] checks every frame.
//!
//! **Keys.** A port's dispatch parent is the root, not the app's view
//! (`window.rs:4753-4775`). The app's own key routing (its key context,
//! actions and key listeners, the app's) is put on the port as on the
//! app's root ([`crate::app::key_routing`]), so a page's field gets the
//! app's keys as a pane's field does; the page's own node under it holds a
//! prompt's keys, Tab and Esc.
//!
//! **Block ports** ([`Gate::block_ports`], parked in step 2: R4's data, not
//! a candidate): each block a cached view of its own, drawn by the port over
//! the grid at its place, so a value renders its block alone.
//!
//! **The chart's layer** (step 2): a block's chart quads, none touching
//! another, are painted in one stock paint layer (`Window::paint_layer`, as
//! GPUI paints a text line's glyphs): one bounds-tree insert for the chart,
//! not one per quad, when it is painted and each time it is replayed.
//!
//! Every view counts its renders and its visits ([`Gate`]); the port times
//! its own work and its views' ([`PortSample`]).

#![cfg_attr(not(test), allow(dead_code))]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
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
/// Quads a block's chart paints. F8's 12,000 primitives are the fixture's
/// intended density, not a count: step 2's census replays 5,816 quads (5,760
/// of them the charts') and, with a real text system, 3,104 glyphs a reuse
/// frame of the dense page. Each chart is one paint layer ([`Block`]).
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
/// The dock's menu: its size, and where it stands from the dock's
/// bottom-left (left of the dock, over the grid, past the pane's edge
/// where the dock is at it).
pub(crate) const POPUP: [f32; 4] = [-160., -260., 220., 200.];

/// A page's views ([`Gate`]'s counts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Which {
    Head,
    Grid,
    Block(usize),
    Dock,
    /// The dock's menu.
    Popup,
}

/// What on a page can be pointed at ([`Gate::log`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Surface {
    /// The grid's scroll area.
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
    /// The dock's menu.
    Popup,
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
        Surface::Popup => 76,
    };
    hsla(n as f32 / 100., 0.61, 0.37, 1.)
}

/// Every page surface's hover fill.
pub(crate) fn hover_fill() -> Hsla {
    hsla(0.99, 0.61, 0.37, 1.)
}

/// A block's place: x and width across the grid (a fraction, or px), y and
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

    /// In px, across `w`.
    fn px_of(self, w: f32) -> f32 {
        match self {
            Len::Frac(f) => f * w,
            Len::Px(p) => p,
        }
    }
}

/// The geometry: the blocks' rectangles, kept (SPEC §8.2: worked out off
/// the UI thread; here, set). The head and the dock in the pane's own px
/// when moved; the blocks in the grid's content.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub(crate) blocks: Vec<Rect>,
    /// The grid's content height.
    pub(crate) content_h: f32,
    pub(crate) head: Option<[f32; 4]>,
    pub(crate) dock: Option<[f32; 4]>,
    /// The grid fills the pane (the head and the dock where they are put).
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

/// A frame's draw of a view: prepainted, or painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Prepaint,
    Paint,
}

/// The port's work in a frame it drew the page: all of it (its build in
/// the root's render, its prepaint and its paint), the views' share of it
/// (their prepaint and paint, a render or a copy), and whether a view
/// rendered.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PortSample {
    pub(crate) total_ns: u64,
    pub(crate) views_ns: u64,
    pub(crate) rendered: bool,
}

/// What a page's views keep between frames and count: the gate's meters.
pub(crate) struct Gate {
    fx: Rc<Motion>,
    renders: RefCell<HashMap<Which, u64>>,
    /// Each view's draws: the window's frame, the view, the phase.
    visits: RefCell<Vec<(u64, Which, Phase)>>,
    /// The deferred round each view was last prepainted in.
    rounds: RefCell<HashMap<Which, usize>>,
    /// The port's frames ([`PortSample`]).
    pub(crate) samples: RefCell<Vec<PortSample>>,
    views_ns: Cell<u64>,
    /// The view being drawn now (a page view drawn inside another is
    /// noted: I10).
    drawing: Cell<Option<Which>>,
    /// Page views drawn inside another page view: (outer, inner).
    pub(crate) nested: RefCell<Vec<(Which, Which)>>,
    /// What each surface was given, in order.
    pub(crate) log: RefCell<Vec<(Surface, Got)>>,
    /// An Esc came while a page field composed: the composition's.
    esc_composing: Cell<bool>,
    /// On: the page drawn in the pane, apart and uncached (a view pane as
    /// on main: I8's fixture), and no port.
    pub(crate) flat: Cell<bool>,
    /// On: each block a port of its own ([`crate::page`]). Parked (step 2):
    /// R4's data only, not a candidate.
    pub(crate) block_ports: Cell<bool>,
    /// On (the page's way): each block's chart painted in one paint layer
    /// ([`Block`]). Off: quad by quad, as step 1b (step 2's A/B).
    pub(crate) layered: Cell<bool>,
    /// Tests: the charts painted in a layer.
    #[cfg(test)]
    pub(crate) chart_layers: Cell<u64>,
    /// Tests: this view's element prepainted and not painted (the wrapper
    /// [`Gate::unpaired`] has to catch).
    #[cfg(test)]
    pub(crate) skip_paint: Cell<Option<Which>>,
}

impl Gate {
    fn new(fx: Rc<Motion>) -> Self {
        Gate {
            fx,
            renders: RefCell::default(),
            visits: RefCell::default(),
            rounds: RefCell::default(),
            samples: RefCell::default(),
            views_ns: Cell::new(0),
            drawing: Cell::new(None),
            nested: RefCell::default(),
            log: RefCell::default(),
            esc_composing: Cell::new(false),
            flat: Cell::new(false),
            block_ports: Cell::new(false),
            layered: Cell::new(true),
            #[cfg(test)]
            chart_layers: Cell::new(0),
            #[cfg(test)]
            skip_paint: Cell::new(None),
        }
    }

    pub(crate) fn renders(&self, w: Which) -> u64 {
        self.renders.borrow().get(&w).copied().unwrap_or(0)
    }

    /// Every view's renders.
    fn all_renders(&self) -> u64 {
        self.renders.borrow().values().sum()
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

    /// The window frame a draw is in: the root's meter counts it as it
    /// paints, after every prepaint of the frame and before every deferred
    /// paint ([`crate::beat::Shell`]).
    fn frame(&self, phase: Phase) -> u64 {
        let n = self.fx.window_paints.get();
        if phase == Phase::Prepaint { n + 1 } else { n }
    }

    fn visit(&self, w: Which, phase: Phase) {
        self.visits.borrow_mut().push((self.frame(phase), w, phase));
    }

    /// The frames from `from` on in which a view was drawn, each view and
    /// its phases.
    pub(crate) fn frames_since(&self, from: u64) -> BTreeMap<u64, Vec<(Which, Phase)>> {
        let mut out: BTreeMap<u64, Vec<(Which, Phase)>> = BTreeMap::new();
        for &(f, w, p) in self.visits.borrow().iter().filter(|v| v.0 >= from) {
            out.entry(f).or_default().push((w, p));
        }
        out
    }

    /// The last frame a view was drawn in.
    pub(crate) fn last_frame(&self) -> u64 {
        self.visits.borrow().last().map_or(0, |v| v.0)
    }

    /// The frames (from `from` on) where a view was prepainted and not
    /// painted, painted and not prepainted, or drawn twice: each, said.
    pub(crate) fn unpaired(&self, from: u64) -> Vec<String> {
        let mut bad = Vec::new();
        for (f, draws) in self.frames_since(from) {
            let of = |ph: Phase| {
                let mut v: Vec<Which> = draws.iter().filter(|d| d.1 == ph).map(|d| d.0).collect();
                v.sort();
                v
            };
            let (pre, paint) = (of(Phase::Prepaint), of(Phase::Paint));
            let mut once = pre.clone();
            once.dedup();
            if once.len() != pre.len() {
                bad.push(format!("frame {f}: a view prepainted twice: {pre:?}"));
            }
            if pre != paint {
                bad.push(format!("frame {f}: prepainted {pre:?}, painted {paint:?}"));
            }
        }
        bad
    }
}

/// A page view's element, counted and timed: each phase it is drawn in
/// ([`Gate::visit`]), the time its phases take (its render where it
/// renders: an uncached view in its layout, a cached one in its prepaint,
/// `view.rs:493-506`, `:570-575`), and a page view drawn inside another.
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
        let child = &mut self.child;
        let t = Instant::now();
        let id = child.request_layout(window, cx);
        self.gate.views_ns.set(self.gate.views_ns.get() + t.elapsed().as_nanos() as u64);
        (id, ())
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
        let g = self.gate.clone();
        let outer = g.drawing.replace(Some(self.which));
        if let Some(outer) = outer {
            g.nested.borrow_mut().push((outer, self.which));
        }
        g.visit(self.which, Phase::Prepaint);
        g.rounds.borrow_mut().insert(self.which, crate::beat::at().round);
        let child = &mut self.child;
        let t = Instant::now();
        child.prepaint(window, cx);
        g.views_ns.set(g.views_ns.get() + t.elapsed().as_nanos() as u64);
        g.drawing.set(outer);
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
        #[cfg(test)]
        if self.gate.skip_paint.get() == Some(self.which) {
            return;
        }
        self.gate.visit(self.which, Phase::Paint);
        let t = Instant::now();
        self.child.paint(window, cx);
        self.gate.views_ns.set(self.gate.views_ns.get() + t.elapsed().as_nanos() as u64);
    }
}

/// `view`, counted and timed ([`Timed`]): from its cache (filling its
/// place) or rendered. The one place a page view is cached.
fn timed(view: AnyView, cached: bool, gate: &Rc<Gate>, which: Which) -> Timed {
    let child = if cached { view.cached(StyleRefinement::default().size_full()).into_any_element() } else { view.into_any_element() };
    Timed { child, gate: gate.clone(), which }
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

// ── the page, its slot and its ports ──────────────────────────────────

/// Where the app's view laid the page's pane out, and its clip: written as
/// the app draws the pane, kept while the app's frame replays, cleared
/// when the app draws no pane for the page.
#[derive(Default)]
pub(crate) struct Slot {
    at: Cell<Option<(Bounds<Pixels>, ContentMask<Pixels>)>>,
}

impl Slot {
    pub(crate) fn clear(&self) {
        self.at.set(None);
    }

    /// Laid out, and not wholly outside its clip.
    pub(crate) fn shown(&self) -> bool {
        self.at.get().is_some_and(|(b, m)| b.intersects(&m.bounds))
    }

    /// Where it was laid out.
    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.at.get().map(|(b, _)| b)
    }

    /// Tests: the clip it was laid out in, moved (a pane squeezed to
    /// nothing as it goes).
    #[cfg(test)]
    pub(crate) fn clip_to(&self, mask: Bounds<Pixels>) {
        self.at.set(self.at.get().map(|(b, _)| (b, ContentMask { bounds: mask })));
    }
}

/// A page: its views, its slot, its focus. Not a view: the app's view
/// draws its slot, the window's root its ports.
pub(crate) struct Page {
    pub(crate) gate: Rc<Gate>,
    pub(crate) head: Entity<Head>,
    pub(crate) grid: Entity<Grid>,
    pub(crate) dock: Entity<Dock>,
    pub(crate) popup: Entity<Popup>,
    pub(crate) blocks: Vec<Entity<Block>>,
    pub(crate) geometry: Rc<RefCell<Geometry>>,
    /// The page's own focus, on its pane's slot in the app's view: where
    /// Esc in a page field returns, and where the page is when no field of
    /// it is focused.
    pub(crate) focus: FocusHandle,
    pub(crate) slot: Rc<Slot>,
}

/// The page's key context (§6.9: the prompt's keys stop here).
pub(crate) const PAGE_CTX: &str = "AgentPage";

/// The page's place in the window's Tab order (GPUI's tab paths, the kit
/// root's Tab: `focus_next`): its own focus, then its group (the head's
/// button first, then the grid's stops, then the dock's), after the app's.
const PAGE_TABS: isize = 1 << 20;

impl Page {
    /// A stand-in page of `blocks` blocks (at most [`BLOCKS`]).
    pub(crate) fn make(fx: Rc<Motion>, blocks: usize, window: &mut Window, cx: &mut App) -> Entity<Page> {
        let gate = Rc::new(Gate::new(fx));
        // The head's button first in the page's Tab order (its group, [`body`]),
        // though the head is drawn after the grid.
        let head = cx.new(|cx| Head { gate: gate.clone(), line: 0, button: cx.focus_handle().tab_stop(true).tab_index(-1) });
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
        let composer = cx.new(|cx| InputState::new(window, cx));
        let dock = cx.new(|_| Dock { gate: gate.clone(), lines: 0, composer, tail: ScrollHandle::new(), menu: false });
        let popup = cx.new(|_| Popup { gate: gate.clone(), rows: 6 });
        let geometry = Rc::new(RefCell::new(Geometry::dense(blocks.len())));
        let grid = cx.new(|_| Grid { gate: gate.clone(), blocks: blocks.clone(), geometry: geometry.clone(), scroll: ScrollHandle::new() });
        cx.new(|cx| Page {
            gate,
            head,
            grid,
            dock,
            popup,
            blocks,
            geometry,
            focus: cx.focus_handle().tab_index(PAGE_TABS),
            slot: Rc::default(),
        })
    }

    /// The geometry changed: the grid draws it (the port reads the head's
    /// and the dock's places every frame).
    pub(crate) fn set_geometry(&self, cx: &mut App, f: impl FnOnce(&mut Geometry)) {
        f(&mut self.geometry.borrow_mut());
        self.grid.update(cx, |_, cx| cx.notify());
    }

    /// The page's text fields: block 0's, the composer.
    pub(crate) fn fields(&self, cx: &App) -> Vec<Entity<InputState>> {
        let mut out: Vec<_> = self.blocks.first().and_then(|b| b.read(cx).field.clone()).into_iter().collect();
        out.push(self.dock.read(cx).composer.clone());
        out
    }
}

/// The page's own keys, on its node in the port (and in the fixture's
/// pane): a prompt's keys stop here (§6.9: Ctrl/Cmd+Enter does nothing and
/// Esc denies nothing); Esc in a field returns the focus to the page
/// ([`Page::focus`]), unless it ended an IME composition (that Esc is the
/// IME's). Tab is the kit root's (`focus_next`, in [`PAGE_TABS`]' order).
fn page_keys(d: Stateful<Div>, p: &Page, cx: &App) -> Stateful<Div> {
    let (gate, g2, focus, fields) = (p.gate.clone(), p.gate.clone(), p.focus.clone(), p.fields(cx));
    d.key_context(PAGE_CTX)
        // The kit's `Escape` ends a composition before any key listener
        // runs: whether there was one is read here first.
        .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
            let composing = fields.iter().any(|f| f.update(cx, |s, cx| EntityInputHandler::marked_text_range(s, window, cx)).is_some());
            gate.esc_composing.set(composing);
        })
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            let m = &ev.keystroke.modifiers;
            let bare = !(m.control || m.alt || m.platform || m.function);
            if ev.keystroke.key == "escape" && bare && !m.shift {
                cx.stop_propagation();
                if !g2.esc_composing.take() {
                    window.focus(&focus, cx);
                }
            } else if crate::app::card_key(&ev.keystroke).is_some() {
                cx.stop_propagation();
            }
        })
}

/// The page's three views in its pane's box, cached (the port) or rendered
/// in place (a closing pane, the fixture): the grid, the blocks as ports
/// over it ([`Gate::block_ports`]), the head, the dock.
fn body(p: &Page, cached: bool, cx: &App) -> Stateful<Div> {
    let g = &p.gate;
    let geo = p.geometry.borrow();
    let full = geo.grid_full;
    let grid_at = |d: Div| if full { d.inset_0() } else { d.left_0().top(px(HEAD_H)).bottom_0().right(px(DOCK_W)) };
    let at = |d: Div, r: Option<[f32; 4]>, or: fn(Div) -> Div| match r {
        Some([x, y, w, h]) => d.left(px(x)).top(px(y)).w(px(w)).h(px(h)),
        None => or(d),
    };
    let grid = grid_at(div().absolute()).child(timed(p.grid.clone().into(), cached, g, Which::Grid));
    let blocks = (cached && g.block_ports.get()).then(|| {
        // Each block in the grid's view, at its place as the grid scrolled
        // ([`Grid`] draws an empty slot for it); one out of view, none.
        let s = p.grid.read(cx).scroll.clone();
        let (off, view) = (f32::from(s.offset().y), s.bounds());
        let (vw, vh) = (f32::from(view.size.width), f32::from(view.size.height));
        let shown = |r: &Rect| vh <= 0. || (r.y + off < vh && r.y + off + r.h > 0. && r.x.px_of(vw) < vw.max(1.));
        let ports = p.blocks.iter().zip(&geo.blocks).enumerate().filter(|(_, (_, r))| shown(r)).map(|(i, (b, r))| {
            div().absolute().left(r.x.length()).top(px(r.y + off)).w(r.w.length()).h(px(r.h)).child(timed(
                b.clone().into(),
                true,
                g,
                Which::Block(i),
            ))
        });
        grid_at(div().absolute().overflow_hidden()).children(ports)
    });
    let head = at(div().absolute(), geo.head, |d| d.left_0().top_0().right(px(DOCK_W)).h(px(HEAD_H))).child(timed(
        p.head.clone().into(),
        cached,
        g,
        Which::Head,
    ));
    let dock = at(div().absolute(), geo.dock, |d| d.top_0().right_0().bottom_0().w(px(DOCK_W))).child(timed(
        p.dock.clone().into(),
        cached,
        g,
        Which::Dock,
    ));
    page_keys(div().id("page"), p, cx)
        .tab_group()
        .tab_index(PAGE_TABS)
        .size_full()
        .relative()
        .child(grid)
        .children(blocks)
        .child(head)
        .child(dock)
}

/// The page in its pane, in the app's view: its slot (where the pane was
/// laid out and its clip, for the root's port, and the page's focus), or,
/// in a closing pane, the page drawn in place as it was (no port draws it
/// those frames: the slot cleared here decides both).
pub(crate) fn in_pane(page: &Entity<Page>, closing: bool, cx: &App) -> AnyElement {
    let p = page.read(cx);
    if closing {
        p.slot.clear();
        return body(p, false, cx).into_any_element();
    }
    let anchor = div().id("page-slot").debug_selector(|| "page-slot".into()).size_full().track_focus(&p.focus);
    #[cfg(test)]
    if p.gate.flat.get() {
        p.slot.clear();
        return anchor.child(crate::views::apart(body(p, false, cx))).into_any_element();
    }
    let slot = p.slot.clone();
    anchor
        .key_context(PAGE_CTX)
        // A prompt's keys stop here (from the page itself, Tab goes into
        // it: [`PAGE_TABS`]).
        .on_key_down(move |ev: &KeyDownEvent, _, cx| {
            if crate::app::card_key(&ev.keystroke).is_some() {
                cx.stop_propagation();
            }
        })
        .child(canvas(move |b, window, _| slot.at.set(Some((b, window.content_mask()))), |_, _, _, _| {}).size_full())
        .into_any_element()
}

/// The window root's draws for a page: its port (its three views) at a
/// pane's level, and the dock's menu when it is open, each deferred one
/// round from the root. `keys`, `ctx`: the app's key routing and context.
pub(crate) fn ports(page: &Entity<Page>, keys: &crate::app::Keys, ctx: Option<KeyContext>, cx: &App) -> Vec<AnyElement> {
    let t = Instant::now();
    let p = page.read(cx);
    let el = crate::app::key_routing(div().id("page-keys"), keys, ctx).size_full().child(body(p, true, cx));
    let built = t.elapsed().as_nanos() as u64;
    let mut out = vec![crate::beat::layer(Port { page: page.clone(), el: Some(el.into_any_element()), built }, crate::beat::z::APART)];
    if p.dock.read(cx).menu {
        out.push(crate::beat::over(PopupPort { page: page.clone() }, crate::beat::z::MENU));
    }
    out
}

/// The page's views drawn by the window's root at its pane's [`Slot`],
/// under the pane's clip, in its prepaint and its paint alike; nothing at
/// all when the slot is cleared or out of its clip.
struct Port {
    page: Entity<Page>,
    el: Option<AnyElement>,
    /// Its build in the root's render (ns).
    built: u64,
}

impl IntoElement for Port {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Port {
    type RequestLayoutState = ();
    /// The page, its clip, its prepaint's time with the build's, and every
    /// view's renders before.
    type PrepaintState = Option<(AnyElement, ContentMask<Pixels>, u64, u64)>;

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
        let style = Style { position: Position::Absolute, ..Style::default() };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let t = Instant::now();
        let (gate, slot) = {
            let p = self.page.read(cx);
            (p.gate.clone(), p.slot.clone())
        };
        let el = self.el.take();
        let (b, mask) = slot.at.get().filter(|_| slot.shown() && !gate.flat.get())?;
        let mut el = el?;
        let before = gate.all_renders();
        gate.views_ns.set(0);
        window.with_content_mask(Some(mask), |window| el.prepaint_as_root(b.origin, b.size.into(), window, cx));
        Some((el, mask, self.built + t.elapsed().as_nanos() as u64, before))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((el, mask, pre, before)) = state else { return };
        let t = Instant::now();
        window.with_content_mask(Some(*mask), |window| el.paint(window, cx));
        let gate = self.page.read(cx).gate.clone();
        gate.samples.borrow_mut().push(PortSample {
            total_ns: *pre + t.elapsed().as_nanos() as u64,
            views_ns: gate.views_ns.get(),
            rendered: gate.all_renders() != *before,
        });
    }
}

/// The dock's menu, drawn by the window's root over the dock, past the
/// pane's edge if it reaches it (a menu is not the pane's to clip), in the
/// round the page's views are in: so it is under the app's overlays above
/// its priority, for the eye and the pointer alike, and over the rest.
struct PopupPort {
    page: Entity<Page>,
}

impl IntoElement for PopupPort {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for PopupPort {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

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
        let style = Style { position: Position::Absolute, ..Style::default() };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (b, dock, mut el) = {
            let p = self.page.read(cx);
            let b = p.slot.bounds().filter(|_| p.slot.shown() && !p.gate.flat.get())?;
            let el = div().size_full().child(timed(p.popup.clone().into(), true, &p.gate, Which::Popup)).into_any_element();
            (b, p.geometry.borrow().dock, el)
        };
        // The dock's bottom-left, in the window.
        let (dx, dy) = match dock {
            Some([x, y, _, h]) => (f32::from(b.left()) + x, f32::from(b.top()) + y + h),
            None => (f32::from(b.right()) - DOCK_W, f32::from(b.bottom())),
        };
        let [x, y, w, h] = POPUP;
        el.prepaint_as_root(point(px(dx + x), px(dy + y)), size(px(w), px(h)).into(), window, cx);
        Some(el)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(el) = state {
            el.paint(window, cx);
        }
    }
}

// ── the views ─────────────────────────────────────────────────────────

/// The head: the origin line, the title, the state line (§6.1), and a
/// button (the page's first tab stop).
pub(crate) struct Head {
    gate: Rc<Gate>,
    /// The state line's change (I3).
    pub(crate) line: u64,
    pub(crate) button: FocusHandle,
}

impl Render for Head {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.gate.rendered(Which::Head);
        listen(div().id("page-head").debug_selector(|| "page-head".into()), Surface::Head, &self.gate)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .p(px(6.))
            .child(text("AGENT PAGE · avante · ~/Projects/stand-in · r14 · 10:42 · …3f9a"))
            .child(text("A stand-in page: 24 blocks at their caps"))
            .child(text(format!("state · line {}", self.line)))
            .child(
                div()
                    .id("page-head-button")
                    .debug_selector(|| "page-head-button".into())
                    .track_focus(&self.button)
                    .absolute()
                    .right(px(6.))
                    .top(px(6.))
                    .w(px(28.))
                    .h(px(16.)),
            )
    }
}

/// The grid: its scroll area, a slot a block, the blocks in it (each a
/// view, drawn in the grid's own draw: a value renders the grid), block
/// 1's overlay after them. With block ports, empty slots.
pub(crate) struct Grid {
    gate: Rc<Gate>,
    blocks: Vec<Entity<Block>>,
    geometry: Rc<RefCell<Geometry>>,
    pub(crate) scroll: ScrollHandle,
}

impl Render for Grid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let g = self.gate.clone();
        g.rendered(Which::Grid);
        let geo = self.geometry.borrow();
        let ports = g.block_ports.get();
        let place = |r: &Rect| div().absolute().left(r.x.length()).top(px(r.y)).w(r.w.length()).h(px(r.h));
        let slots = self.blocks.iter().zip(&geo.blocks).filter(|_| !ports).map(|(b, r)| place(r).child(AnyView::from(b.clone())));
        // An ask or a provenance list: its block's, drawn after every
        // block, so over the sibling it crosses for the eye and the
        // pointer alike (SPEC §8.2, Plan B).
        let overlay = self.blocks.get(1).zip(geo.blocks.get(1)).filter(|(b, _)| !ports && b.read(cx).overlay).map(|(_, r)| {
            place(r).child(
                listen(div().id("page-overlay").debug_selector(|| "page-overlay".into()), Surface::Overlay, &g)
                    .occlude()
                    .absolute()
                    .left(relative(0.75))
                    .top(px(40.))
                    .w(px(140.))
                    .h(px(80.)),
            )
        });
        div()
            .id("page-grid")
            .debug_selector(|| "page-grid".into())
            .size_full()
            .bg(fill_of(Surface::Grid))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().relative().w_full().h(px(geo.content_h)).children(slots).children(overlay))
    }
}

/// A stand-in block: its header, rows, a chart of quads; a button; block
/// 0's field, scroll and grab.
pub(crate) struct Block {
    gate: Rc<Gate>,
    i: usize,
    /// Its value (I1: a value lands).
    pub(crate) value: u64,
    pub(crate) button: FocusHandle,
    pub(crate) field: Option<Entity<InputState>>,
    pub(crate) scroll: ScrollHandle,
    /// Block 1: its overlay shown (the grid draws it).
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
        let gl = g.clone();
        let chart = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                // 60 across and 4 down, 1 px wide: 1.5 px apart across and
                // 6 px down, at most 5 px tall, so no two touch. Layered,
                // they are one paint layer as big as all of them: one draw
                // order, no bounds-tree query each (GPUI's
                // `Window::paint_layer`, for geometry that doesn't overlap).
                let (x0, y0) = (b.origin.x, b.bottom() - px(24.));
                let quads = (0..CHART).map(|q| {
                    let at = point(x0 + px((q % 60) as f32 * 1.5), y0 + px((q / 60) as f32 * 6.));
                    let h = ((q * 7 + v as usize) % 5) as f32 + 1.;
                    fill(Bounds::new(at, size(px(1.), px(h))), fill_of(Surface::Block(i)))
                });
                if gl.layered.get() {
                    let quads: Vec<_> = quads.collect();
                    let area = quads.iter().skip(1).fold(quads[0].bounds, |a, q| a.union(&q.bounds));
                    #[cfg(test)]
                    gl.chart_layers.set(gl.chart_layers.get() + 1);
                    window.paint_layer(area, |window| quads.into_iter().for_each(|q| window.paint_quad(q)));
                } else {
                    quads.for_each(|q| window.paint_quad(q));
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

/// The dock: its tail (the session's last rows) and its composer (a text
/// field: the page's last tab stop).
pub(crate) struct Dock {
    gate: Rc<Gate>,
    /// Rows streamed in (I2).
    pub(crate) lines: u64,
    pub(crate) composer: Entity<InputState>,
    pub(crate) tail: ScrollHandle,
    /// Its menu open ([`Popup`]).
    pub(crate) menu: bool,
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
                    .flex_none()
                    .h(px(48.))
                    .p(px(6.))
                    .child(Input::new(&self.composer).appearance(false)),
            )
    }
}

/// The dock's menu (a stand-in for the composer's pickers).
pub(crate) struct Popup {
    gate: Rc<Gate>,
    rows: usize,
}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let g = self.gate.clone();
        g.rendered(Which::Popup);
        listen(div().id("page-popup").debug_selector(|| "page-popup".into()), Surface::Popup, &g)
            .occlude()
            .size_full()
            .flex()
            .flex_col()
            .p(px(6.))
            .children((0..self.rows).map(|r| text(format!("option {r}"))))
    }
}

// Tests: the app's view's render, layout and prepaint, each frame it
// rendered (ns; agent pages' I5), while I5 holds a record here (`None`:
// nothing kept, so no other test's heap grows by a frame's sample).
#[cfg(test)]
thread_local! {
    pub(crate) static APP_NS: RefCell<Option<Vec<u64>>> = const { RefCell::new(None) };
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
            APP_NS.with(|v| v.borrow_mut().as_mut().map(|v| v.push(ns)));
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
