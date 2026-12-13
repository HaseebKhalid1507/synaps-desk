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

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::AppView;
use crate::motion::Motion;

/// The window root's view: the app, cached, the right panel's LIVE
/// section where the app keeps its place ([`crate::rail_stats::port`]),
/// the top bar's clock where the bar keeps its place
/// ([`crate::clock_view::port`]), and the beat layer.
pub(crate) struct Shell {
    app: Entity<AppView>,
    beat: Entity<BeatLayer>,
    stats: Entity<crate::rail_stats::RailStats>,
    slot: Rc<crate::rail_stats::Slot>,
    /// The top bar's clock, drawn where the bar keeps its place.
    clock: Entity<crate::clock_view::Clock>,
    clock_slot: Rc<crate::clock_view::Slot>,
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

    /// The top bar's clock.
    pub(crate) fn clock(&self) -> Entity<crate::clock_view::Clock> {
        self.clock.clone()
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
        // for each mouse event first too, and hears it first.
        let fx = self.fx.clone();
        let app = self.app.downgrade();
        #[cfg(test)]
        let clock = self.clock.clone();
        let meter = canvas(
            |_, _, _| {},
            move |_, _, window, _cx| {
                #[cfg(test)]
                fx.clock_drew(clock.read(_cx).ticks);
                fx.window_paints.set(fx.window_paints.get() + 1);
                crate::motion::hold_on_input(window);
                crate::motion::watch_input(&fx, window);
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
        let app = self.app.clone().cached(StyleRefinement::default().size_full()).into_any_element();
        // Measuring: the app's element timed, and marks A to D among the
        // deferred draws: A..B the app's own (its view pane), B..C Live
        // now, C..D the beat layer ([`crate::measure`]).
        #[cfg(all(test, feature = "measure"))]
        let (app, mark) = (crate::measure::watched(app), |n: u8| Some(crate::measure::marker(n)));
        #[cfg(not(all(test, feature = "measure")))]
        let mark = |_: u8| None::<AnyElement>;
        let shell = div()
            .relative()
            .size_full()
            .child(meter)
            .children(mark(0).map(|m| deferred(m).with_priority(z::APART)))
            .child(app)
            .children(mark(1).map(|m| deferred(m).with_priority(z::APART)))
            // After the app: drawn over its panel, at the place it keeps,
            // as a view of its own (the app is not its parent).
            .child(crate::rail_stats::port(&self.stats, &self.slot))
            // The top bar's clock, over the place the bar keeps (its tick
            // draws it alone: the app is not its parent).
            .child(crate::clock_view::port(&self.clock, &self.clock_slot))
            // Usage's Live now, over the place its pane keeps: a deferred
            // draw after the pane's own ([`z::APART`], in the order
            // deferred), under the beat layer; only while Usage is on
            // screen (its view made when Usage first shows).
            .when_some(live, |d, live| d.child(deferred(crate::usage_live_view::port(&live, &self.fx)).with_priority(z::APART)))
            .children(mark(2).map(|m| deferred(m).with_priority(z::APART)));
        // Tests: an element's handler, painted after the meter's
        // (`motion::probe_input`).
        #[cfg(test)]
        let shell = shell.child(canvas(|_, _, _| {}, |_, _, window, _| crate::motion::probe_input(window)).absolute().size_0());
        shell.child(deferred(self.beat.clone()).with_priority(z::BEAT)).children(mark(3).map(|m| deferred(m).with_priority(z::BEAT)))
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
        let clock_slot = app.read(cx).clock_slot.clone();
        let clock = cx.new(|cx| crate::clock_view::Clock::new(window, cx));
        cx.new(|_| Shell { app, beat, stats, slot, clock, clock_slot, fx })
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

    /// One quad of the last frame: its rank (of two that overlap, GPUI
    /// draws the higher rank over the lower), its bounds, what of them its
    /// mask shows, and its fill when solid.
    ///
    /// The rank is the quad's place in the scene, not its draw order. Since
    /// gpui-pre 0.3.15 (zed #66810) a quad painted over a quad shares its
    /// order, and GPUI draws the quads of one order in the scene's order
    /// (the scene sorts them by order, ties kept in paint order; the
    /// renderer's depth is the index). And a quad with a border or round
    /// corners (zed #66811) is painted as up to five quads with its bounds,
    /// each masked to its part: the interior with the fill, and a strip for
    /// each side (a plain border's strips filled with the border's colour,
    /// [`edges`]); a lookup by bounds can find them all.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Painted {
        pub(crate) rank: usize,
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
                .enumerate()
                .map(|(rank, q)| {
                    let bounds = r(q.bounds);
                    Painted { rank, bounds, shown: meet(bounds, r(q.content_mask.bounds)), solid: q.background.as_solid() }
                })
                .collect()
        })
        .expect("the window")
    }

    /// The border a quad of the scene paints: `[top, right, bottom, left]`,
    /// in its bounds' (scaled) px. A quad with border widths paints them
    /// (all of it, or the strip its mask leaves). Since gpui-pre 0.3.15
    /// (zed #66811) a plain border (square corners, solid, and opaque or
    /// over no fill) has none: GPUI paints each side as a quad of the
    /// border's colour with the box's bounds and no widths, masked to that
    /// side's strip, so the strip's thickness is that side's width.
    pub(crate) fn edges(q: &Quad) -> [f32; 4] {
        let e = &q.border_widths;
        let w = [e.top.0, e.right.0, e.bottom.0, e.left.0];
        if w.iter().any(|x| *x > 0.) || q.border_color.is_transparent() || q.background.as_solid() != Some(q.border_color) {
            return w;
        }
        let (b, m) = (q.bounds, q.content_mask.bounds);
        let [l, t, r, bt] =
            [b.left().0.max(m.left().0), b.top().0.max(m.top().0), b.right().0.min(m.right().0), b.bottom().0.min(m.bottom().0)];
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        let (left, right, top, bottom) = (near(l, b.left().0), near(r, b.right().0), near(t, b.top().0), near(bt, b.bottom().0));
        if r <= l || bt <= t || (left && right && top && bottom) {
            [0.; 4]
        } else if left && right && top {
            [bt - t, 0., 0., 0.]
        } else if left && right && bottom {
            [0., 0., bt - t, 0.]
        } else if left && !right {
            [0., 0., 0., r - l]
        } else if right && !left {
            [0., r - l, 0., 0.]
        } else {
            [0.; 4]
        }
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
