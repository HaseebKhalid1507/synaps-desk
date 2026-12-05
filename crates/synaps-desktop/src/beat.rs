//! The window's content: the app's view, cached, and the beat layer over it
//! (motion.md §10 amendment 13).
//!
//! A beat changes a few pixels: a running glyph's 1 px scan row, a
//! breathing cell. Redrawing the app's view for it (its render, layout,
//! prepaint and paint, ~2.5 ms) is most of what a beat cost. So the app's
//! view is a cached view: GPUI replays its last frame until something it
//! drew from changes (it is notified: an event, a hover, a scroll, a
//! focus, a resize, a refresh). The glyphs that change on the beat alone
//! are drawn still and record where they were painted
//! ([`crate::motion::Site`]); a beat wakes only the [`BeatLayer`], which
//! paints their rows over the replayed frame and arms the next beat.
//!
//! The layer is a deferred draw, in its place among the app's ([`z`]):
//! after the view panes drawn apart, which are cached views inside deferred
//! draws (the app's cache replays them on a beat, and the range a nested
//! view recorded holds only while nothing painted before it changes length,
//! as the layer does from one pose to the next: GPUI keeps that range as it
//! was, and merging #118 its view panes' replays ran past the scene); and
//! under what is drawn over the panes, every menu, the palette,
//! tooltips and drags, as the glyphs are. A rail row sliding over the rail
//! is drawn under it too, so the lead's own glyph is over its row; what the
//! row passes over is cut from the layer's sites as its ground is painted
//! ([`crate::motion::Motion::cover`]).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::AppView;
use crate::motion::Motion;

/// The window root's view: the app, cached, the right panel's LIVE
/// section where the app keeps its place ([`crate::rail_stats::port`]),
/// and the beat layer.
pub(crate) struct Shell {
    app: Entity<AppView>,
    beat: Entity<BeatLayer>,
    stats: Entity<crate::rail_stats::RailStats>,
    slot: Rc<crate::rail_stats::Slot>,
    fx: Rc<Motion>,
}

#[cfg(test)]
impl Shell {
    /// The app's view (`test_waits`: a test's window to its view).
    pub(crate) fn app(&self) -> Entity<AppView> {
        self.app.clone()
    }

    /// The beat layer (tests: a beat-only frame).
    pub(crate) fn beat(&self) -> Entity<BeatLayer> {
        self.beat.clone()
    }

    /// The right panel's LIVE section (tests: a rail-only frame).
    pub(crate) fn stats(&self) -> Entity<crate::rail_stats::RailStats> {
        self.stats.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Measuring (tests, `--features measure`): a draw begins, before
        // any view under the root renders ([`crate::measure`]).
        #[cfg(all(test, feature = "measure"))]
        crate::measure::began(_window);
        // The kit's flag held to a pinned level's before anything of this
        // frame reads it: gpui-base's own reader may have written it.
        crate::motion::hold(cx);
        // The window-paint meter (PLAN §3.6): the root isn't cached, so its
        // paint is every window draw: a frame that renders the app, one that
        // reuses its cache, and a beat's. Painted first, it holds the flag
        // for each mouse event first too.
        let fx = self.fx.clone();
        let app = self.app.downgrade();
        let meter = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                fx.window_paints.set(fx.window_paints.get() + 1);
                crate::motion::hold_on_input(window);
                crate::scrollbar::watch_releases(window, app.clone());
            },
        )
        .absolute()
        .size_0();
        let live = {
            let a = self.app.read(cx);
            let usage = a.visible_on_screen(crate::tabs::Kind::Usage);
            // Usage's effects paint only while its pane is on screen.
            self.fx.usage.set_shown(usage);
            a.usage_live.clone().filter(|_| usage)
        };
        let page = {
            let a = self.app.read(cx);
            a.page.clone().map(|page| (page, a.page_key_context()))
        };
        let page = page.map(|(page, ctx)| crate::page::ports(&page, &crate::app::Keys(self.app.downgrade()), ctx, cx)).unwrap_or_default();
        let app = self.app.clone().cached(StyleRefinement::default().size_full()).into_any_element();
        // Measuring: the app's element timed, and marks A to D among the
        // deferred draws: A..B the app's own (its view pane), B..C Live
        // now, C..D the page's ports and the beat layer ([`crate::measure`]).
        #[cfg(all(test, feature = "measure"))]
        let (app, mark) = (crate::measure::watched(app), |n: u8| Some(crate::measure::marker(n)));
        #[cfg(not(all(test, feature = "measure")))]
        let mark = |_: u8| None::<AnyElement>;
        let shell = div()
            .relative()
            .size_full()
            .child(meter)
            .children(mark(0).map(|m| crate::beat::layer(m, z::APART)))
            .child(app)
            .children(mark(1).map(|m| crate::beat::layer(m, z::APART)))
            // After the app: drawn over its panel, at the place it keeps,
            // as a view of its own (the app is not its parent).
            .child(crate::rail_stats::port(&self.stats, &self.slot))
            // Usage's Live now, over the place its pane keeps: a deferred
            // draw after the pane's own ([`z::APART`], in the order
            // deferred), under the beat layer; only while Usage is on
            // screen (its view made when Usage first shows).
            .when_some(live, |d, live| d.child(crate::beat::layer(crate::usage_live_view::port(&live, &self.fx), z::APART)))
            .children(mark(2).map(|m| crate::beat::layer(m, z::APART)))
            // A page's views, over the place its pane keeps (agent pages:
            // [`crate::page`]): drawn from here, where nothing above them
            // is ever replayed, with the app's keys.
            .children(page);
        // Tests: an element's handler, painted after the meter's
        // (`motion::probe_input`).
        #[cfg(test)]
        let shell = shell.child(canvas(|_, _, _| {}, |_, _, window, _| crate::motion::probe_input(window)).absolute().size_0());
        shell.child(crate::beat::over(self.beat.clone(), z::BEAT)).children(mark(3).map(|m| crate::beat::over(m, z::BEAT)))
    }
}

/// The window's deferred draws, bottom to top (GPUI paints a lower priority
/// first, and equal ones in the order they were deferred).
pub(crate) mod z {
    /// What the app draws apart from its frame: a view pane ([`crate::views::apart`]),
    /// a rail row sliding over the rail (a lead).
    pub(crate) const APART: usize = 0;
    /// The beat layer ([`super::BeatLayer`]): after the view panes, whose
    /// cached paint keeps its place in the scene.
    pub(crate) const BEAT: usize = 1;
    /// What the app draws over the panes and the glyphs: the drop preview,
    /// the side panels' and dividers' grabs ([`crate::views::over_panes`]),
    /// the settle pass on the composer's edge.
    pub(crate) const OVER: usize = 2;
    /// The gear menu; the rail's readout card.
    pub(crate) const GEAR: usize = 4;
    /// Context menus and hover cards.
    pub(crate) const MENU: usize = 5;
    /// The command palette, the op log.
    pub(crate) const PALETTE: usize = 6;
    /// The window's own: the link lost, its tracer.
    pub(crate) const TOP: usize = 7;
}

// ── One door for deferred draws (agent pages, SPEC §8.2) ─────────────

/// GPUI prepaints at most this many rounds of deferred draws; the next
/// panics (gpui-pre 0.3.12 `window.rs:4124-4125`).
#[cfg(test)]
pub(crate) const MAX_ROUNDS: usize = 10;

/// Where the draw being prepainted stands: its round of deferred draws (0:
/// the window's tree; GPUI prepaints round `n + 1` after all of round `n`,
/// `window.rs:4104-4181`). Every deferral is ours ([`defer`]), and each
/// sets it for what it prepaints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) round: usize,
}

thread_local! {
    static AT: Cell<At> = const { Cell::new(At { round: 0 }) };
}

/// Where the draw being prepainted now stands ([`At`]).
pub(crate) fn at() -> At {
    AT.with(Cell::get)
}

/// `f`, prepainted standing at `at`; as it was after.
pub(crate) fn within<R>(at: At, f: impl FnOnce() -> R) -> R {
    let was = AT.with(|c| c.replace(at));
    let out = f();
    AT.with(|c| c.set(was));
    out
}

/// The one place the app defers a draw (GPUI's `defer_draw`): `child`,
/// prepainted from the window's root in the round after the one being
/// prepainted now, painted at `priority`, clipped to `mask` (GPUI's own
/// `deferred` clips nothing). [`over`], [`layer`] and
/// [`crate::views::apart`] call it; a test holds every other deferral out
/// (`page_gate_tests::every_deferral_goes_through_the_helper`).
pub(crate) fn defer(window: &mut Window, child: AnyElement, priority: usize, mask: Option<ContentMask<Pixels>>) {
    let offset = window.element_offset();
    window.defer_draw(child, offset, priority, mask);
}

/// An overlay: over the panes and whatever a page draws, at `priority`
/// ([`z`]), in the round after the draw it stands in, as GPUI's `deferred`
/// (a page is one round deep, as a pane is: its views are drawn at
/// [`z::APART`] in round one, so prepainted before every overlay of that
/// round, which GPUI sorts by priority, and before every later round's).
#[track_caller]
pub(crate) fn over(child: impl IntoElement, priority: usize) -> AnyElement {
    later(child.into_any_element(), priority, std::panic::Location::caller())
}

/// A draw at a pane's level ([`z::APART`]): a rail row's lead, Usage's
/// Live, a page's views. Under every overlay.
#[track_caller]
pub(crate) fn layer(child: impl IntoElement, priority: usize) -> AnyElement {
    later(child.into_any_element(), priority, std::panic::Location::caller())
}

/// `child` deferred a round on: its [`Door`] in the tree (laid out there,
/// as GPUI's `deferred` lays its child out) defers its [`Landing`], which
/// prepaints `child` in its round.
fn later(child: AnyElement, priority: usize, site: &'static std::panic::Location<'static>) -> AnyElement {
    let at = Rc::new(Cell::new(At::default()));
    let landing = Landing { child, at: at.clone(), priority, site }.into_any_element();
    Door { landing: Some(landing), at, priority }.into_any_element()
}

/// Where a deferral stands in the tree ([`later`]).
struct Door {
    landing: Option<AnyElement>,
    /// The round its landing is prepainted in, set as it defers it.
    at: Rc<Cell<At>>,
    priority: usize,
}

/// What a [`Door`] deferred: its child, prepainted in its round.
struct Landing {
    child: AnyElement,
    at: Rc<Cell<At>>,
    #[cfg_attr(not(test), allow(dead_code))]
    priority: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    site: &'static std::panic::Location<'static>,
}

impl IntoElement for Door {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Door {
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
        (self.landing.as_mut().expect("laid out before it is deferred").request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        self.at.set(At { round: at().round + 1 });
        let landing = self.landing.take().expect("an element is prepainted once");
        defer(window, landing, self.priority, None);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

impl IntoElement for Landing {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Landing {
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
        let at = self.at.get();
        #[cfg(test)]
        rounds::note(self.site, at.round, self.priority);
        within(at, || self.child.prepaint(window, cx));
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

/// Tests: each deferred draw of ours as it was prepainted: where it was
/// made (`file:line`), its round and its priority.
#[cfg(test)]
pub(crate) mod rounds {
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Drawn {
        pub(crate) file: &'static str,
        pub(crate) line: u32,
        pub(crate) round: usize,
        pub(crate) priority: usize,
    }

    thread_local! {
        static LOG: RefCell<Option<Vec<Drawn>>> = const { RefCell::new(None) };
    }

    /// From now, each one noted.
    pub(crate) fn start() {
        LOG.with(|l| *l.borrow_mut() = Some(Vec::new()));
    }

    /// What was noted since [`start`] (and nothing more is).
    pub(crate) fn take() -> Vec<Drawn> {
        LOG.with(|l| l.borrow_mut().take()).unwrap_or_default()
    }

    pub(crate) fn note(at: &'static std::panic::Location<'static>, round: usize, priority: usize) {
        LOG.with(|l| {
            if let Some(l) = l.borrow_mut().as_mut() {
                l.push(Drawn { file: at.file(), line: at.line(), round, priority });
            }
        });
    }
}

/// Paints what changes on the beat alone, over the app's cached frame.
pub(crate) struct BeatLayer {
    fx: Rc<Motion>,
    app: EntityId,
}

impl Render for BeatLayer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (fx, app, me) = (self.fx.clone(), self.app, cx.entity_id());
        canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                fx.paint_beats(window, cx, app, me);
                #[cfg(test)]
                fx.beats_painted(cx);
            },
        )
        .absolute()
        .inset_0()
    }
}

/// The beat goes to the layer, unless `SYNAPS_DESKTOP_BEAT_IN_FRAME=1`
/// (measuring): then every beat is the app's frame, as before the layer.
/// The app reads it; tests open their windows either way explicitly.
pub(crate) fn layered_by_env() -> bool {
    std::env::var_os("SYNAPS_DESKTOP_BEAT_IN_FRAME").is_none_or(|v| v != "1")
}

/// Opens the app's window: [`gpui_kit::open_window`] with the app's view
/// under a [`Shell`], its beat on the layer (`layered`) or in its frame.
/// Returns the app's view.
pub(crate) fn open_window(
    options: WindowOptions,
    cx: &mut App,
    layered: bool,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<AppView>,
) -> anyhow::Result<(AnyWindowHandle, Entity<AppView>)> {
    let mut built = None;
    let (window, _) = gpui_kit::open_window(options, cx, |window, cx| {
        let app = build(window, cx);
        built = Some(app.clone());
        let fx = app.read(cx).fx.clone();
        if layered {
            fx.set_layer();
        }
        let beat = cx.new(|_| BeatLayer { fx: fx.clone(), app: app.entity_id() });
        let slot = app.read(cx).stats_slot.clone();
        let stats = cx.new(|cx| crate::rail_stats::RailStats::new(&app, slot.clone(), cx));
        app.update(cx, |v, _| v.rail_stats = Some(stats.clone()));
        cx.new(|_| Shell { app, beat, stats, slot, fx })
    })?;
    Ok((window, built.expect("open_window ran its build closure")))
}

/// Tests: the quads of a window's last frame, as GPUI composites them
/// (`Window::painted_quads`): what is drawn over what, not only where.
#[cfg(test)]
pub(crate) mod scene {
    use gpui_kit::*;

    /// `[left, top, right, bottom]`, in logical px.
    pub(crate) type Rect = [f32; 4];

    /// One quad of the last frame: its draw order (of two that overlap,
    /// GPUI draws the higher over the lower), its bounds, what of them its
    /// clip shows, and its fill when solid.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Painted {
        pub(crate) order: u32,
        pub(crate) bounds: Rect,
        pub(crate) shown: Option<Rect>,
        pub(crate) solid: Option<Hsla>,
    }

    pub(crate) fn quads(cx: &mut TestAppContext, w: AnyWindowHandle) -> Vec<Painted> {
        cx.update_window(w, |_, window, _| {
            let s = window.scale_factor();
            let r = |b: Bounds<ScaledPixels>| {
                let (x, y) = (b.origin.x.as_f32() / s, b.origin.y.as_f32() / s);
                [x, y, x + b.size.width.as_f32() / s, y + b.size.height.as_f32() / s]
            };
            window
                .painted_quads()
                .into_iter()
                .map(|q| {
                    let bounds = r(q.bounds);
                    Painted { order: q.order, bounds, shown: meet(bounds, r(q.content_mask.bounds)), solid: q.background.as_solid() }
                })
                .collect()
        })
        .expect("the window")
    }

    /// Where `a` and `b` overlap, if they do.
    pub(crate) fn meet(a: Rect, b: Rect) -> Option<Rect> {
        let m = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
        (m[2] - m[0] > 0.01 && m[3] - m[1] > 0.01).then_some(m)
    }

    pub(crate) fn area(r: Rect) -> f32 {
        (r[2] - r[0]) * (r[3] - r[1])
    }

    /// `[x, y, w, h]` (a debug selector's bounds) as a [`Rect`].
    pub(crate) fn rect(b: [f32; 4]) -> Rect {
        [b[0], b[1], b[0] + b[2], b[1] + b[3]]
    }

    /// `a` lies in `b`, `slack` px around it allowed.
    pub(crate) fn within(a: Rect, b: Rect, slack: f32) -> bool {
        a[0] >= b[0] - slack && a[1] >= b[1] - slack && a[2] <= b[2] + slack && a[3] <= b[3] + slack
    }

    /// The same rect, to a hair.
    pub(crate) fn same(a: Rect, b: Rect) -> bool {
        (0..4).all(|i| (a[i] - b[i]).abs() < 0.5)
    }
}
