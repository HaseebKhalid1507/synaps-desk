//! The Usage view, Ledger (`telemetry-native/mock/NOTES.md`, its port
//! spec): one ruled column read top to bottom in a statement's order (the
//! balance, the accounts, then the history), each band between 1 px rules
//! with no box behind it: its title and note in the margin, the
//! instrument, and what it adds up to in the aside. A band folds to one
//! line that keeps its number; a fold chosen by hand is kept
//! ([`crate::usage::Folds`]). A header that stays put above the scroll (host
//! and range chips, the read's age, FOLD ALL / OPEN ALL, REFRESH, one line
//! per source). Everything shown is laid out once per load
//! ([`crate::usage::Board`]); the pointer only moves a readout. It draws in
//! a cached pane ([`crate::views::ViewPane`]), never because the session
//! behind it streams.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{AppView, Open, display, mono};
use crate::chart::{self, Ink, Spot};
use crate::fonts::TextPx as _;
use crate::tabs::Place;
use crate::theme::Palette;
use crate::usage::{self, Axes, Band, Board, Folds, NONE, PaceState, Pair, Range, SpendBy, Stack};
use crate::usage_fx::lit;
use crate::views::ViewCx;

/// The column at most (px), centred.
const COLUMN: f32 = 1480.;
/// At this pane and under the margin and aside narrow.
const WIDE: f32 = 1180.;
/// The day axis' gutters (px): Spend, Tokens and Cache share them, so a
/// day is one vertical line down the page.
const Y_AXIS: f32 = 52.;
const RIGHT: f32 = 8.;
/// Plot heights (px).
const H_SPEND: f32 = 248.;
const H_CHART: f32 = 152.;
const H_LANES: f32 = 196.;
const H_DENSITY: f32 = 176.;
/// A lane's label row over its bars (px).
const LANE_LABEL: f32 = 18.;

/// The charts the pointer can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chart {
    Spend,
    Prompt,
    Hit,
    Ttft,
    Total,
}

impl Chart {
    /// Its name in debug selectors.
    pub fn key(self) -> &'static str {
        match self {
            Chart::Spend => "spend",
            Chart::Prompt => "prompt",
            Chart::Hit => "hit",
            Chart::Ttft => "ttft",
            Chart::Total => "total",
        }
    }
}

impl Chart {
    /// The band it is drawn in.
    fn band(self) -> Band {
        match self {
            Chart::Spend => Band::Spend,
            Chart::Prompt => Band::Tokens,
            Chart::Hit => Band::Cache,
            Chart::Ttft | Chart::Total => Band::Latency,
        }
    }
}

/// The bands drawn, in order (Hosts is not drawn yet).
pub(crate) const DRAWN: [Band; 11] = [
    Band::Budget,
    Band::Accounts,
    Band::Live,
    Band::Spend,
    Band::Tokens,
    Band::Cache,
    Band::Latency,
    Band::When,
    Band::Who,
    Band::Sessions,
    Band::Data,
];

pub(crate) struct UsageUi {
    /// The chips: `None` is ALL.
    pub host: Option<String>,
    pub range: Range,
    pub by: SpendBy,
    pub board: Option<Arc<Board>>,
    pub loading: bool,
    pub error: Option<String>,
    /// Bumped per load; an older load's answer is dropped.
    pub generation: u64,
    /// The host chips last seen.
    pub chips: Vec<String>,
    pub fetched: Option<Instant>,
    /// The day under the pointer (a date on the page's one day axis), and
    /// the chart it is over (leaving that chart clears it).
    pub hover: Option<(Chart, String)>,
    /// The day locked, and when its brackets began to land.
    pub lock: Option<String>,
    pub locked_at: Option<Instant>,
    /// Budget's limit being edited; the figure typed refused.
    pub limit_edit: bool,
    pub limit_refused: bool,
    pub scroll: ScrollHandle,
    /// A selection made while a load ran: loaded after it.
    pub queued: bool,
    /// Tests: the loads asked for.
    #[cfg(test)]
    pub loads: usize,
    /// Tests: a synthetic view's loads go to the dash, not the demo's.
    #[cfg(test)]
    pub live: bool,
    /// The board last drawn and what it shows (its range and host): what
    /// the next draw's board is against it ([`crate::usage_fx::Landed`]).
    revealed: std::cell::Cell<Option<(usize, u64)>>,
    spots: [Spot; 5],
    /// Live now's tapes, by journal: what the store said, when it was
    /// asked and what the list said of the session then.
    pub tapes: std::collections::HashMap<String, crate::usage_live_view::Held>,
    /// Tapes asked for, rounds: one at a time.
    pub tapes_asked: u64,
    /// Rounds of tapes made ([`crate::usage_live_view::TapeAsk`]).
    pub tape_rounds: u64,
    /// Every tape asked again at the next round (REFRESH).
    pub tapes_again: bool,
    /// Each missed tape asked again at the next round (a board landed:
    /// the store's ingest on since).
    pub tapes_caught_up: bool,
    pub tapes_out: bool,
    /// Tests: what Live now drew, said (`l2 <id>=…`).
    #[cfg(test)]
    pub said: std::cell::RefCell<Vec<String>>,
    /// Tests: the bands but Live drawn, and Live's draws.
    #[cfg(test)]
    pub band_draws: std::cell::Cell<u64>,
    #[cfg(test)]
    pub live_draws: std::cell::Cell<u64>,
    /// Tests: the pane's draws (its renders).
    #[cfg(test)]
    pub pane_draws: std::cell::Cell<u64>,
    /// Tests: Live's timer armed, and woken.
    #[cfg(test)]
    pub tick_arms: u64,
    #[cfg(test)]
    pub tick_wakes: u64,
}

impl UsageUi {
    /// A synthetic view's loads go to the dash (tests: [`Self::live`]).
    pub fn loads_live(&self) -> bool {
        #[cfg(test)]
        return self.live;
        #[cfg(not(test))]
        false
    }

    pub fn new(host: Option<String>, range: Range) -> Self {
        UsageUi {
            host,
            range,
            by: SpendBy::default(),
            board: None,
            loading: false,
            error: None,
            generation: 0,
            chips: Vec::new(),
            fetched: None,
            hover: None,
            lock: None,
            locked_at: None,
            limit_edit: false,
            limit_refused: false,
            scroll: ScrollHandle::new(),
            queued: false,
            #[cfg(test)]
            loads: 0,
            #[cfg(test)]
            live: false,
            revealed: Default::default(),
            spots: Default::default(),
            tapes: Default::default(),
            tapes_asked: 0,
            tape_rounds: 0,
            tapes_again: false,
            tapes_caught_up: false,
            tapes_out: false,
            #[cfg(test)]
            said: Default::default(),
            #[cfg(test)]
            band_draws: Default::default(),
            #[cfg(test)]
            live_draws: Default::default(),
            #[cfg(test)]
            pane_draws: Default::default(),
            #[cfg(test)]
            tick_arms: 0,
            #[cfg(test)]
            tick_wakes: 0,
        }
    }

    fn spot(&self, c: Chart) -> Spot {
        self.spots[c as usize].clone()
    }

    /// A new board. (Its plots are quads laid out as they paint: nothing
    /// is kept between boards.)
    pub fn clear_paths(&mut self) {}
}

/// A tab stop in Usage's scroll, in the page's order: a fold title, a
/// button of Spend's switch, a Sessions row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    Title(Band),
    By(SpendBy),
    Row(usize),
    /// Budget's limit button.
    Limit,
}

impl Stop {
    /// Every stop there can be.
    pub const N: usize = Band::ALL.len() + SpendBy::ALL.len() + usage::SESSION_ROWS + 1;

    fn ix(self) -> usize {
        match self {
            Stop::Title(b) => b as usize,
            Stop::By(by) => Band::ALL.len() + by as usize,
            Stop::Row(i) => Band::ALL.len() + SpendBy::ALL.len() + i.min(usage::SESSION_ROWS - 1),
            Stop::Limit => Self::N - 1,
        }
    }

    /// Each stop that can be drawn (the titles of the bands that fold).
    pub fn all() -> impl Iterator<Item = Stop> {
        std::iter::once(Stop::Limit).chain(
            Band::ALL
                .into_iter()
                .filter(|b| b.folds())
                .map(Stop::Title)
                .chain(SpendBy::ALL.map(Stop::By))
                .chain((0..usage::SESSION_ROWS).map(Stop::Row)),
        )
    }

    /// Its debug selector.
    #[cfg(test)]
    pub fn sel(self) -> String {
        match self {
            Stop::Title(b) => format!("usage-fold {}", b.key()),
            Stop::By(by) => format!("spend-by {}", by.label()),
            Stop::Row(i) => format!("usage-session {i}"),
            Stop::Limit => "usage-limit".into(),
        }
    }
}

/// The header's chips a window can focus: ALL and the host chips, then the
/// ranges.
const HOST_CHIPS: usize = 16;

/// Usage's keyboard focus, each a tab stop, and where each stop in the
/// scroll was last laid out (its window bounds, and the scroll's offset
/// then): a stop keyboard focus reaches is scrolled into view
/// ([`AppView::usage_show`]). Kept with the window, not with [`UsageUi`],
/// which the settings' load replaces.
pub(crate) struct Stops {
    focus: Vec<FocusHandle>,
    /// The header's chips: [`HOST_CHIPS`] hosts (ALL first), then the ranges.
    chips: Vec<FocusHandle>,
    at: Rc<[Cell<Option<Laid>>]>,
    /// A fold toggled from the keyboard, until the frame that draws it
    /// ([`KeepTitle`]); the title's layout this frame.
    keep: Rc<Cell<Option<Keep>>>,
    mark: Rc<Cell<Option<LayoutId>>>,
}

/// A fold toggled from the keyboard: its band, the screen y its title's
/// top keeps, and the scroll's offset at the key (scrolled since, by the
/// wheel, the scrollbar or FOLD ALL, the page is no longer the key's).
#[derive(Clone, Copy, Debug)]
struct Keep {
    band: Band,
    top: f32,
    offset: Pixels,
}

/// A title's window bounds, its underline in them, and the scroll's offset
/// when it was laid out.
type Laid = (Bounds<Pixels>, Pixels);

impl Stops {
    pub fn new(cx: &App) -> Self {
        Stops {
            focus: (0..Stop::N).map(|_| cx.focus_handle().tab_stop(true)).collect(),
            chips: (0..HOST_CHIPS + Range::ALL.len()).map(|_| cx.focus_handle().tab_stop(true)).collect(),
            at: (0..Stop::N).map(|_| Cell::new(None)).collect(),
            keep: Rc::default(),
            mark: Rc::default(),
        }
    }

    pub fn focus(&self, b: Band) -> &FocusHandle {
        self.stop(Stop::Title(b))
    }

    pub fn stop(&self, s: Stop) -> &FocusHandle {
        &self.focus[s.ix()]
    }

    /// Host chip `i` (ALL is 0); none past [`HOST_CHIPS`].
    pub fn host_chip(&self, i: usize) -> Option<&FocusHandle> {
        self.chips.get(i).filter(|_| i < HOST_CHIPS)
    }

    pub fn range_chip(&self, r: Range) -> &FocusHandle {
        &self.chips[HOST_CHIPS + Range::ALL.iter().position(|x| *x == r).unwrap_or(0)]
    }

    /// The stop in the scroll that has keyboard focus.
    #[cfg(test)]
    pub fn focused(&self, window: &Window) -> Option<Stop> {
        Stop::all().find(|s| self.stop(*s).is_focused(window))
    }
}

/// Usage's scroll, around it: a fold toggled from the keyboard keeps its
/// title's screen y, then shows it whole if that leaves it clipped (a
/// title the mouse focused half out of view, or one scrolled away since).
/// The title's new layout is read before the scroll's own prepaint applies
/// the offset (which GPUI then clamps to what the page can scroll), so the
/// frame that draws the fold draws the title in place. The keep is the
/// key's until that frame: the title no longer focused, or the page
/// scrolled since, it is dropped.
struct KeepTitle {
    child: AnyElement,
    keep: Rc<Cell<Option<Keep>>>,
    mark: Rc<Cell<Option<LayoutId>>>,
    scroll: ScrollHandle,
    /// The kept title's focus.
    focus: Option<FocusHandle>,
}

impl IntoElement for KeepTitle {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for KeepTitle {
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
        self.mark.set(None);
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        view: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let off = self.scroll.offset();
        if let Some(k) = self.keep.take()
            && let Some(id) = self.mark.get()
            && self.focus.as_ref().is_some_and(|f| f.is_focused(window))
            && off.y == k.offset
        {
            // Its place on the page as laid out, from the view's top (the
            // page unscrolled); the offset that keeps its screen y, then
            // the least move that shows it whole in the view.
            let at = window.layout_bounds(id);
            let top = f32::from(at.top() - view.top());
            let y = k.top - f32::from(view.top()) - top;
            let y = usage::reveal(top, top + f32::from(at.size.height), y, f32::from(view.size.height), f32::INFINITY).unwrap_or(y);
            self.scroll.set_offset(point(off.x, px(y)));
        }
        self.child.prepaint(window, cx);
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

/// The band grid at a pane's width (port spec §1): a column of at most
/// 1,480 px with 32 px at its sides (16 under 900); a band is a 200 px
/// margin, the instrument and a 328 px aside with 32 px gaps; at 1,180 px
/// and under 168 / 288 / 24; under 900 one column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lay {
    pub narrow: bool,
    pub side: f32,
    pub w: f32,
    pub margin: f32,
    pub aside: f32,
    pub gap: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Lay {
    pub fn of(pane: f32) -> Lay {
        let narrow = pane < Folds::NARROW;
        let side = if narrow { 16. } else { 32. };
        let w = (pane - 2. * side).clamp(240., COLUMN).floor();
        let (margin, aside, gap) = if narrow {
            (0., 0., 16.)
        } else if pane <= WIDE {
            (168., 288., 24.)
        } else {
            (200., 328., 32.)
        };
        let (top, bottom) = if narrow { (16., 24.) } else { (24., 32.) };
        Lay { narrow, side, w, margin, aside, gap, top, bottom }
    }

    /// The instrument's width: what the margin (and the aside) leave.
    pub fn instrument(&self, aside: bool) -> f32 {
        if self.narrow { self.w } else { self.w - self.margin - self.gap - if aside { self.aside + self.gap } else { 0. } }
    }

    /// The aside's content width (inside its rule and padding).
    fn aside_inner(&self) -> f32 {
        if self.narrow { self.w } else { self.aside - 24. }
    }
}

/// One band's open parts.
pub(crate) struct Parts {
    pub controls: Option<AnyElement>,
    pub note: Option<SharedString>,
    pub body: AnyElement,
    pub aside: Option<AnyElement>,
}

fn sans(text: impl Into<SharedString>, size: f32, line: f32, color: Hsla) -> Div {
    div().text_px(size).line_height(px(line)).text_color(color).child(text.into())
}

/// Readouts and tables: 400 12.5/20 mono.
fn ro(text: impl Into<SharedString>, color: Hsla) -> Div {
    mono(text, 12.5, color).line_height(px(20.))
}

/// A column head or a label: 600 12/16 display, tracked capitals.
fn cap(text: impl Into<SharedString>, p: &Palette) -> Div {
    display(text, 12., p.dim).line_height(px(16.))
}

fn note(t: impl Into<SharedString>, p: &Palette) -> Div {
    sans(t, 13., 20., p.dim).whitespace_normal()
}

/// Tokens, or a dash for none known.
fn tokens_or(v: Option<u64>) -> String {
    v.map(usage::tokens).unwrap_or_else(|| NONE.into())
}

fn swatch(c: Hsla) -> Div {
    div().size(px(8.)).flex_none().bg(c)
}

/// An 8 px square drawn hollow: nothing known.
fn hollow(p: &Palette) -> Div {
    div().size(px(8.)).flex_none().border_2().border_color(p.frame)
}

/// The keyboard's focus on a chip, a switch button or a row (`on`: the
/// canvas) or the limit button (`raised`): a 1 px ring inside its box, the
/// accent at 60 % over it, more where that would not stand 3:1 off it,
/// on toward the ink where the accent itself would not (the selection
/// keeps its 2 px `focus` mark).
pub(crate) fn ring_color(p: &Palette, on: Hsla) -> Hsla {
    crate::theme::ring(on, p.focus, p.ink)
}

/// Where a stop records its layout: the stops' places, its own, the scroll.
type Record = (Rc<[Cell<Option<Laid>>]>, usize, ScrollHandle);

/// The keyboard's ring on a chip, a switch button or a row: a canvas over
/// its box (`out`: how far its borders reach past its padding box, top,
/// left, bottom), painting a 1 px outline inside the box while `focus`
/// has the keyboard's focus (a click's focus shows none). Out of the flow:
/// nothing moves. A stop in the scroll records where it was laid out
/// (`at`: its reveal reads it).
fn ring(focus: FocusHandle, color: Hsla, out: (f32, f32, f32), at: Option<Record>) -> AnyElement {
    div()
        .absolute()
        .top(px(-out.0))
        .left(px(-out.1))
        .right_0()
        .bottom(px(-out.2))
        .child(
            canvas(
                move |b, _, _| {
                    if let Some((at, ix, scroll)) = &at {
                        at[*ix].set(Some((b, scroll.offset().y)));
                    }
                },
                move |b, _, window, _| {
                    if focus.is_focused(window) && window.last_input_was_keyboard() {
                        window.paint_quad(outline(b, color, BorderStyle::Solid));
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// `items` in rows of `across`, each `w` wide, 16 px apart, rows `gap`
/// apart: explicit rows, so an exact fit never wraps one short.
fn rows(items: Vec<Div>, across: usize, w: f32, gap: f32) -> Div {
    let mut out = v_flex().gap(px(gap));
    let mut items = items.into_iter().peekable();
    while items.peek().is_some() {
        out = out.child(h_flex().items_start().gap(px(16.)).children(items.by_ref().take(across.max(1)).map(|i| i.w(px(w)).flex_none())));
    }
    out
}

/// How many across, each at least `min` wide, 16 px apart, in `inner`;
/// and each one's width.
fn across(inner: f32, min: f32, most: usize) -> (usize, f32) {
    let n = (((inner + 16.) / (min + 16.)).floor() as usize).clamp(1, most);
    (n, ((inner - 16. * (n - 1) as f32) / n as f32).floor())
}

/// A label cut to its column, with an ellipsis (as the mock's `dt`).
fn label(text: &str, p: &Palette) -> Div {
    cap(usage::tracked(text), p).w_full().overflow_hidden().text_ellipsis()
}

/// Pressed or not, for assistive technology.
fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

/// The aside's rule: `line` at 62 % on the canvas.
fn rule_color(p: &Palette) -> Hsla {
    crate::theme::mix_hsla(p.canvas, p.line, 0.62)
}

pub(crate) fn ink(p: &Palette) -> Ink {
    Ink {
        series: [p.s1, p.s2, p.s3, p.s4, p.s5, p.s_rest],
        grid: p.line,
        rule: p.dim,
        hover: crate::theme::mix_hsla(p.canvas, p.focus, 0.07),
        locked: crate::theme::mix_hsla(p.canvas, p.focus, 0.12),
        focus: p.focus,
        frame: p.frame,
        warn: p.warn_mark,
        mark: p.ink,
        err: p.err,
    }
}

/// The fold's mark: a 9 px minus, a plus when folded, two 1 px quads.
fn plus_minus(plus: bool, p: &Palette) -> Div {
    div()
        .relative()
        .size(px(9.))
        .flex_none()
        .child(div().absolute().left_0().top(px(4.)).w(px(9.)).h(px(1.)).bg(p.dim))
        .when(plus, |d| d.child(div().absolute().left(px(4.)).top_0().w(px(1.)).h(px(9.)).bg(p.dim)))
}

/// A folded band's line: the range (if it is the range's), then label and
/// value pairs with their series squares.
fn fold_line(band: Band, range: Option<&str>, pairs: &[Pair], p: &Palette, fx: &Rc<crate::motion::Motion>) -> Div {
    let mut row = h_flex().flex_wrap().gap_x(px(16.)).items_center().min_h(px(20.));
    if let Some(r) = range {
        let r = usage::tracked(r);
        let said = format!("usage-line {} @{r}", band.key());
        row = row.child(display(r, 12., p.prose).line_height(px(20.)).debug_selector(move || said.clone()));
    }
    for x in pairs {
        let sq = x.square.map(|i| swatch(if i == usage::WARN { p.warn_mark } else { p.series(i) }));
        row = row.child(
            h_flex()
                .gap(px(6.))
                .items_center()
                .when_some(sq, |d, s| d.child(s))
                .when(!x.key.is_empty(), |d| d.child(ro(x.key.clone(), p.dim)))
                .when(!x.value.is_empty(), |d| d.child(lit(fx, band, true, x.value.clone(), ro(x.value.clone(), p.ink))))
                .debug_selector(|| format!("usage-line {} {}={}", band.key(), x.key, x.value)),
        );
    }
    row
}

impl AppView {
    fn usage_chip(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        if self.usage.host != host {
            self.usage.host = host;
            self.usage_load(cx);
            self.views_changed(cx);
        }
    }

    pub(crate) fn usage_range(&mut self, r: Range, cx: &mut Context<Self>) {
        if self.usage.range != r {
            self.usage.range = r;
            self.usage_load(cx);
            self.views_changed(cx);
        }
    }

    /// A band's title clicked: folded or opened, as chosen by hand (kept
    /// and saved with the panels); instant, nothing below it animates.
    /// Pressed from the keyboard (`keys`), its title keeps its place on
    /// screen, the focus marked on it (open and folded bands are padded
    /// differently): the scroll takes up the shift; left clipped, it is
    /// shown whole. A click scrolls nothing, and drops a key's keep the
    /// frame has not drawn yet.
    pub(crate) fn usage_fold(&mut self, b: Band, narrow: bool, keys: bool, cx: &mut Context<Self>) {
        // Where it was last drawn (any scroll since has drawn it again).
        let keep = self.usage_stops.at[b as usize].get().filter(|_| keys).map(|(at, _)| Keep {
            band: b,
            top: f32::from(at.top()),
            offset: self.usage.scroll.offset().y,
        });
        self.usage_stops.keep.set(keep);
        let mut p = self.panels;
        let was = p.usage_folds;
        p.usage_folds = p.usage_folds.toggled(b, narrow);
        self.usage_folds_moved(was, p.usage_folds, narrow);
        self.set_panels_pub(p, cx);
        self.views_changed(cx);
    }

    /// The bands a fold by hand moved: each printed, or its line lit
    /// ([`crate::usage_fx`]).
    fn usage_folds_moved(&self, was: Folds, now: Folds, narrow: bool) {
        let (at, level) = (self.fx.now(), self.fx.level());
        for b in DRAWN.into_iter().filter(|b| b.folds()) {
            let (a, z) = (was.shut(b, narrow), now.shut(b, narrow));
            if a != z {
                self.fx.usage.folded(b, !z, at, level);
            }
        }
    }

    /// FOLD ALL, or OPEN ALL when every band is folded: each set by hand,
    /// and the page back at its top (a keep not drawn yet dropped).
    pub(crate) fn usage_fold_all(&mut self, narrow: bool, cx: &mut Context<Self>) {
        self.usage_stops.keep.set(None);
        let f = self.panels.usage_folds;
        let shut = !f.all_shut(&DRAWN, narrow);
        self.usage_folds_moved(f, f.all(shut), narrow);
        self.set_usage_folds(f.all(shut), Band::folding(), cx);
        self.usage.scroll.set_offset(point(px(0.), px(0.)));
        self.views_changed(cx);
    }

    /// A stop in the scroll keyboard focus reached (a fold title, a button
    /// of Spend's switch, a Sessions row): the page scrolled as little as it
    /// can to show it whole ([`usage::reveal`]). A click's focus, under the
    /// pointer already, moves nothing.
    pub(crate) fn usage_show(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        if !window.last_input_was_keyboard() {
            return;
        }
        let Some((at, y0)) = self.usage_stops.at[stop.ix()].get() else { return };
        let s = &self.usage.scroll;
        let (view, now) = (s.bounds(), s.offset());
        let top = f32::from(at.top() - view.top() - y0);
        let bottom = top + f32::from(at.size.height);
        if let Some(y) = usage::reveal(top, bottom, f32::from(now.y), f32::from(view.size.height), f32::from(s.max_offset().y)) {
            s.set_offset(point(now.x, px(y)));
            // Focus is heard in the draw that moved it, where a notify only
            // marks the view (GPUI's focus phase): drawn again after it, or
            // at motion Off (no frame comes after) it waited for the next
            // input.
            cx.defer_in(window, |this, _, cx| this.views_changed(cx));
        }
    }

    /// What the board drawn now is against the last drawn: the first
    /// (none drawn, or none since), another range or host, or a read of
    /// the same; Usage's effects start from it ([`crate::usage_fx`]).
    pub(crate) fn usage_landed(&self) -> crate::usage_fx::Landed {
        use crate::usage_fx::Landed;
        let Some(b) = self.usage.board.as_ref() else {
            self.usage.revealed.set(None);
            return Landed::Same;
        };
        let ptr = Arc::as_ptr(b) as usize;
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (b.range.label(), &self.usage.host).hash(&mut h);
            h.finish()
        };
        let landed = match self.usage.revealed.get() {
            None => Landed::Arrival,
            Some((p, _)) if p == ptr => Landed::Same,
            Some((_, k)) if k != key => Landed::Regrow,
            Some(_) => Landed::Refresh,
        };
        self.usage.revealed.set(Some((ptr, key)));
        landed
    }

    /// The pointer over chart `c`'s `day` (none: it left `c`): every chart
    /// and readout shows that day (port spec §3).
    fn usage_hover(&mut self, c: Chart, day: Option<String>, cx: &mut Context<Self>) {
        let h = day.map(|d| (c, d));
        if self.usage.hover != h && (h.is_some() || self.usage.hover.as_ref().is_some_and(|x| x.0 == c)) {
            self.usage.hover = h;
            self.views_changed(cx);
        }
    }

    /// A day clicked: locked, its brackets landing (at Full); the locked
    /// day clicked again, released.
    fn usage_lock(&mut self, day: String, cx: &mut Context<Self>) {
        let again = self.usage.lock.as_deref() == Some(day.as_str());
        self.usage.lock = (!again).then_some(day);
        self.usage.locked_at = (!again).then(|| self.fx.now());
        self.usage.hover = None;
        self.views_changed(cx);
    }

    /// Escape: the lock released. Whether there was one.
    pub(crate) fn usage_unlock(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.usage.lock.take().is_some();
        if had {
            self.views_changed(cx);
        }
        had
    }

    /// The day under the pointer, on any day chart.
    pub(crate) fn usage_pointed(&self) -> Option<&str> {
        self.usage.hover.as_ref().map(|h| h.1.as_str())
    }

    /// The day the page shows: the pointer's, else the one locked.
    fn usage_day(&self) -> Option<&str> {
        self.usage_pointed().or(self.usage.lock.as_deref())
    }

    /// The day marked on a chart of `s`'s days: locked (no pointer, or the
    /// pointer on the lock), its brackets landing; or the pointer's.
    fn mark(&self, s: &Stack) -> Option<chart::DayMark> {
        let day = self.usage_day()?;
        let ix = s.days.iter().position(|d| d == day)?;
        let locked = self.usage.lock.is_some() && (self.usage.hover.is_none() || self.usage_pointed() == self.usage.lock.as_deref());
        let land = if locked {
            self.fx.shot(self.usage.locked_at, std::time::Duration::ZERO, chart::LAND, &chart::LAND_EASE, crate::motion::Kind::Spatial)
        } else {
            1.
        };
        Some(chart::DayMark { ix, locked, land })
    }

    /// The limit's button: its field, holding the limit, has the keyboard.
    fn usage_limit_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.panels.usage_limit.map(|l| l.to_string()).unwrap_or_default();
        self.limit_input.update(cx, |s, cx| s.set_value(text, window, cx));
        self.usage.limit_edit = true;
        self.usage.limit_refused = false;
        let f = self.limit_input.read(cx).focus_handle(cx);
        window.focus(&f, cx);
        self.views_changed(cx);
    }

    /// Enter in the limit's field: the figure kept (emptied: no limit),
    /// the field gone, its button focused; a figure that is none refused,
    /// said, the field kept.
    pub(crate) fn usage_limit_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match usage::parse_limit(&self.limit_input.read(cx).value()) {
            Ok(l) => {
                self.set_usage_limit(l, cx);
                self.usage_limit_close(window, cx);
            }
            Err(_) => {
                self.usage.limit_refused = true;
                self.views_changed(cx);
            }
        }
    }

    /// The limit's field gone (Escape: the limit as it was), its button
    /// focused.
    pub(crate) fn usage_limit_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.usage.limit_edit = false;
        self.usage.limit_refused = false;
        window.focus(self.usage_stops.stop(Stop::Limit), cx);
        self.views_changed(cx);
    }

    /// A board landed: drawn; a lock whose day it has not got released,
    /// the pointer's day forgotten.
    pub(crate) fn set_usage_board(&mut self, board: Arc<Board>, cx: &mut Context<Self>) {
        if self.usage.lock.as_deref().is_some_and(|d| !board.has_day(d)) {
            self.usage.lock = None;
        }
        self.usage.hover = None;
        self.usage.board = Some(board);
        self.views_changed(cx);
    }

    /// A plot on the day axis: its y labels in the 52 px gutter, the x
    /// labels under it, 8 px at its right, and the pointer's day.
    #[allow(clippy::too_many_arguments)]
    fn plot(&self, c: Chart, s: &Arc<Stack>, height: f32, axes: &Axes, body: AnyElement, p: &Palette, cx: &ViewCx) -> AnyElement {
        let scale = axes.scale;
        let mut ylab = div().relative().w(px(Y_AXIS)).h(px(height)).flex_none();
        for (v, l) in &axes.y {
            let top = height * (1. - scale.at(*v)) - 8.;
            ylab = ylab.child(mono(l.clone(), 12., p.dim).absolute().right(px(8.)).top(px(top.max(-4.))));
        }
        let n = s.days.len().max(1);
        let mut xlab = div().relative().h(px(20.)).ml(px(Y_AXIS)).mr(px(RIGHT)).flex_1();
        for (i, l) in &axes.x {
            xlab = xlab.child(mono(l.clone(), 12., p.dim).absolute().top(px(4.)).left(relative(*i as f32 / n as f32)));
        }
        let area = self.pointed(c, s, div().relative().flex_1().min_w_0().h(px(height)).child(body), cx);
        v_flex()
            .w_full()
            .child(h_flex().w_full().child(ylab).child(area).child(div().w(px(RIGHT)).flex_none()))
            .child(h_flex().w_full().child(xlab))
            .into_any_element()
    }

    /// `area` reads the pointer's day for chart `c`.
    fn pointed(&self, c: Chart, s: &Arc<Stack>, area: Div, cx: &ViewCx) -> Stateful<Div> {
        let (stack, spot) = (s.clone(), self.usage.spot(c));
        area.id(("plot", c as usize))
            .debug_selector(move || format!("usage-plot {}", c.key()))
            .on_mouse_move(cx.listener({
                let (stack, spot) = (stack.clone(), spot.clone());
                move |this, ev: &MouseMoveEvent, _, cx| {
                    let day = chart::day_at(&spot, &stack, ev.position.x).map(|i| stack.days[i].clone());
                    this.usage_hover(c, day, cx);
                }
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if let Some(i) = chart::day_at(&spot, &stack, ev.position().x) {
                    this.usage_lock(stack.days[i].clone(), cx);
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered {
                    this.usage_hover(c, None, cx);
                }
            }))
    }

    /// The row above a plot: the hovered day and each series' value, or with
    /// no hover each line's label (the range total, or for values that do
    /// not add up its last known day: formatted once per load). It is also
    /// the legend; `extra`: what the hovered day adds (a release).
    fn readout(&self, c: Chart, s: &Stack, fmt: fn(f64) -> String, total_label: &str, extra: Option<&str>, p: &Palette) -> AnyElement {
        let day = self.usage_day().and_then(|d| s.days.iter().position(|x| x == d));
        let mut row = h_flex().flex_wrap().gap_x(px(16.)).items_center().min_h(px(20.));
        row = row.child(display(day.map(|i| usage::day_label(&s.days[i])).unwrap_or_else(|| total_label.to_string()), 12., p.prose));
        for l in &s.series {
            let v = match day {
                Some(i) => l.values[i].map(fmt).unwrap_or_else(|| NONE.into()),
                None => l.label.clone(),
            };
            let said = format!("usage-ro {} {}={v}", c.key(), l.key);
            row = row.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(swatch(p.series(l.color)))
                    .child(ro(l.key.clone(), p.dim))
                    .child(lit(&self.fx, c.band(), false, v.clone(), ro(v, p.ink)))
                    .debug_selector(move || said.clone()),
            );
        }
        if let Some(e) = extra.filter(|_| day.is_some()) {
            row = row.child(ro(e.to_string(), p.dim));
        }
        row.into_any_element()
    }

    /// The Usage view, `pane` px wide.
    pub(crate) fn render_usage(&self, pane: f32, p: &Palette, cx: &ViewCx) -> AnyElement {
        #[cfg(test)]
        {
            self.usage.pane_draws.set(self.usage.pane_draws.get() + 1);
            let (n, frame) = (self.usage.pane_draws.get(), self.fx.frames());
            crate::wakes::note(|| format!("USAGE PANE DRAWS (#{n}, in app frame {frame})"));
        }
        self.fx.usage.pane_render(self.usage_landed(), self.usage.loading, self.fx.now(), self.fx.level());
        let lay = Lay::of(pane);
        let left = ((pane - lay.w) / 2.).floor().max(0.);
        let header = self.usage_header(left, &lay, p, cx);
        let mut column =
            v_flex().w(px(lay.w)).flex_none().pb(px(64.)).when(self.usage.board.is_some(), |d| d.debug_selector(|| "usage-board".into()));
        for (i, band) in self.usage_bands(&lay, p, cx).into_iter().enumerate() {
            column = column.child(self.band(band.0, band.1, band.2, i == 0, &lay, p, cx));
        }
        let scroll = div()
            .id("usage-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.usage.scroll)
            .child(h_flex().w_full().pl(px(left)).debug_selector(|| "usage-column".into()).child(column));
        let s = &self.usage_stops;
        let scroll = KeepTitle {
            child: scroll.into_any_element(),
            keep: s.keep.clone(),
            mark: s.mark.clone(),
            scroll: self.usage.scroll.clone(),
            focus: s.keep.get().map(|k| s.focus(k.band).clone()),
        };
        let bar = crate::scrollbar::Bar::new(self.usage.scroll.clone(), &self.bars.usage);
        v_flex().size_full().bg(p.canvas).child(header).child(scroll).child(bar).into_any_element()
    }

    /// Each band drawn: its id, title, and its parts open or its line folded.
    #[allow(clippy::type_complexity)]
    fn usage_bands(&self, lay: &Lay, p: &Palette, cx: &ViewCx) -> Vec<(Band, &'static str, Result<Parts, AnyElement>)> {
        let folds = self.panels.usage_folds;
        let shut = |b: Band| folds.shut(b, lay.narrow);
        let mut out = Vec::new();
        let board = self.usage.board.clone();
        match &board {
            Some(b) => out.push((Band::Budget, b.month.title(), Ok(self.budget(b, lay, p, cx)))),
            None => {
                let (text, color) = match &self.usage.error {
                    Some(e) => (e.clone(), p.err),
                    None => ((if self.usage.loading { "Reading the telemetry store…" } else { NONE }).to_string(), p.dim),
                };
                let body = sans(text, 14., 22., color).whitespace_normal().into_any_element();
                out.push((Band::Budget, "B U D G E T", Ok(Parts { controls: None, note: None, body, aside: None })));
            }
        }
        let accounts = if shut(Band::Accounts) { Err(self.accounts_folded(p)) } else { Ok(self.accounts_parts(lay, p)) };
        out.push((Band::Accounts, "A C C O U N T S", accounts));
        out.push((Band::Live, "L I V E   N O W", Ok(self.live_parts(lay, p))));
        let Some(b) = board else { return out };
        let range = b.range.label();
        let f = &b.folded;
        let history: [(Band, &'static str, &[Pair], bool); 7] = [
            (Band::Spend, "S P E N D   O V E R   T I M E", &f.spend, true),
            (Band::Tokens, "T O K E N S", &f.tokens, true),
            (Band::Cache, "C A C H E   H I T   R A T E", &f.cache, true),
            (Band::Latency, "L A T E N C Y", &f.latency, true),
            (Band::When, "W H E N", &f.when, true),
            (Band::Who, "W H O   S P E N T   I T", &f.who, true),
            (Band::Sessions, "S E S S I O N S", &f.sessions, true),
        ];
        // Spend, Tokens, Cache and Latency folded follow the day shown.
        let day = self.usage_day().map(|d| (d, usage::day_label(d)));
        for (id, title, pairs, ranged) in history {
            let on = day.as_ref().and_then(|(d, label)| Some((b.folded_on(id, d)?, label.as_str())));
            let parts = if shut(id) {
                Err(match &on {
                    Some((pairs, label)) => fold_line(id, Some(label), pairs, p, &self.fx),
                    None => fold_line(id, ranged.then_some(range), pairs, p, &self.fx),
                }
                .into_any_element())
            } else {
                Ok(match id {
                    Band::Spend => self.spend(&b, lay, p, cx),
                    Band::Tokens => self.tokens(&b, lay, p, cx),
                    Band::Cache => self.cache(&b, lay, p, cx),
                    Band::Latency => self.latency(&b, lay, p, cx),
                    Band::When => self.when(&b, lay, p),
                    Band::Who => self.who_spent(&b, lay, p),
                    _ => self.sessions(&b, lay, p, cx),
                })
            };
            out.push((id, title, parts));
        }
        let data =
            if shut(Band::Data) { Err(fold_line(Band::Data, None, &f.data, p, &self.fx).into_any_element()) } else { Ok(self.data(&b, p)) };
        out.push((Band::Data, "D A T A", data));
        out
    }

    /// A band: its rule (`frame` above the first, `line` the rest), then
    /// its title row and parts on the grid, or folded its title and line.
    #[allow(clippy::too_many_arguments)]
    fn band(
        &self,
        id: Band,
        title: &'static str,
        parts: Result<Parts, AnyElement>,
        first: bool,
        lay: &Lay,
        p: &Palette,
        cx: &ViewCx,
    ) -> AnyElement {
        #[cfg(test)]
        if id != Band::Live {
            self.usage.band_draws.set(self.usage.band_draws.get() + 1);
        }
        let shut = parts.is_err();
        let state = if shut { "folded" } else { "open" };
        let head = self.band_title(id, title, shut, lay, p, cx);
        // Where it paints, for Usage's effects (its title row ends a line
        // under its top padding).
        let (fx, title_end) = (self.fx.clone(), lay.top + 20.);
        let site = canvas(|_, _, _| {}, move |b, _, window, _| fx.usage.band(id, b, window.content_mask(), title_end)).absolute().inset_0();
        let out = div()
            .relative()
            .w(px(lay.w))
            .border_t_1()
            .border_color(if first { p.frame } else { p.line })
            .debug_selector(move || format!("usage-band {} {state}", id.key()))
            .child(site);
        let parts = match parts {
            Err(line) => {
                let line = div().flex_1().min_w_0().child(line);
                return if lay.narrow {
                    out.py(px(12.)).child(v_flex().gap(px(4.)).child(head).child(line)).into_any_element()
                } else {
                    out.py(px(12.))
                        .child(h_flex().items_center().gap(px(lay.gap)).child(div().w(px(lay.margin)).flex_none().child(head)).child(line))
                        .into_any_element()
                };
            }
            Ok(parts) => parts,
        };
        let out = out.pt(px(lay.top)).pb(px(lay.bottom));
        let rule = rule_color(p);
        if lay.narrow {
            // Title row (controls at its right), instrument, note, aside.
            let quiet = matches!(id, Band::Budget | Band::Accounts | Band::Live);
            out.child(
                v_flex()
                    .gap(px(12.))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap(px(12.))
                            .items_center()
                            .child(head)
                            .child(div().flex_1())
                            .when_some(parts.controls, |d, c| d.child(c)),
                    )
                    .child(parts.body)
                    .when_some(parts.note.filter(|_| !quiet), |d, n| d.child(note(n, p)))
                    .when_some(parts.aside, |d, a| d.child(div().w_full().pt(px(12.)).border_t_1().border_color(rule).child(a))),
            )
            .into_any_element()
        } else {
            let margin = v_flex()
                .w(px(lay.margin))
                .flex_none()
                .gap(px(12.))
                .child(head)
                .when_some(parts.controls, |d, c| d.child(c))
                .when_some(parts.note, |d, n| d.child(note(n.clone(), p).debug_selector(move || format!("usage-note {}={n}", id.key()))));
            out.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(lay.gap))
                    .child(margin)
                    .child(div().flex_1().min_w_0().child(parts.body))
                    .when_some(parts.aside, |d, a| {
                        d.child(div().w(px(lay.aside)).flex_none().pl(px(24.)).border_l_1().border_color(rule).child(a))
                    }),
            )
            .into_any_element()
        }
    }

    /// A band's title: 600 16/20 display; a band that folds has it as a
    /// button with its plus or minus.
    fn band_title(&self, id: Band, title: &'static str, shut: bool, lay: &Lay, p: &Palette, cx: &ViewCx) -> AnyElement {
        let t = display(title, crate::fonts::size::D_L, if shut { p.prose } else { p.header }).line_height(px(20.));
        if !id.folds() {
            return t.debug_selector(move || format!("usage-{}-title {title}", id.key())).into_any_element();
        }
        let narrow = lay.narrow;
        // Where it is laid out (its box, the underline in it), for a
        // keyboard focus that reaches it.
        let (at, scroll, ix) = (self.usage_stops.at.clone(), self.usage.scroll.clone(), id as usize);
        let button = h_flex()
            .id(("usage-fold", id as usize))
            .track_focus(self.usage_stops.focus(id))
            .role(Role::Button)
            .aria_label(usage::untracked(title))
            .aria_expanded(!shut)
            .gap(px(10.))
            .items_center()
            .cursor_pointer()
            // The keyboard's focus: a 2 px `focus` underline, in the
            // title's own height.
            .border_b_2()
            .border_color(gpui_kit::transparent_black())
            .mb(px(-2.))
            .focus_visible(|s| s.border_color(p.focus))
            .child(t)
            .child(plus_minus(shut, p))
            .debug_selector(move || format!("usage-fold {}", id.key()))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| this.usage_fold(id, narrow, ev.is_keyboard(), cx)));
        // The kept title's box, its underline in it (the wrapper's layout
        // ends 2 px short, over the underline's negative margin).
        let s = &self.usage_stops;
        let button = if s.keep.get().is_some_and(|k| k.band == id) {
            crate::agent_rail_view::Mark::new(button.into_any_element(), s.mark.clone()).into_any_element()
        } else {
            button.into_any_element()
        };
        div().child(button).on_children_prepainted(move |b, _, _| at[ix].set(b.first().map(|b| (*b, scroll.offset().y)))).into_any_element()
    }

    /// Spend's switch: in the margin stacked, the pressed one with a 2 px
    /// `focus` bar at its left; under 900 px a row, underlined.
    fn spend_switch(&self, lay: &Lay, p: &Palette, cx: &ViewCx) -> AnyElement {
        let mut out = if lay.narrow { h_flex().gap(px(14.)).items_center() } else { v_flex().gap(px(6.)) };
        let s = &self.usage_stops;
        for (i, by) in SpendBy::ALL.into_iter().enumerate() {
            let (pressed, label) = (self.usage.by == by, by.label());
            let bar = if pressed { p.focus } else { gpui_kit::transparent_black() };
            let stop = Stop::By(by);
            let at = (s.at.clone(), stop.ix(), self.usage.scroll.clone());
            let item = div()
                .id(("spend-by", i))
                .track_focus(s.stop(stop))
                .role(Role::Button)
                .aria_label(format!("Stack by {}", usage::untracked(label).to_lowercase()))
                .aria_toggled(toggled(pressed))
                .cursor_pointer()
                .child(display(label, 12., if pressed { p.ink } else { p.dim }).line_height(px(16.)));
            let (item, out_by) = if lay.narrow {
                (item.pb(px(3.)).border_b_2().border_color(bar), (0., 0., 2.))
            } else {
                (item.pl(px(10.)).border_l_2().border_color(bar), (0., 2., 0.))
            };
            let item = item.child(ring(s.stop(stop).clone(), ring_color(p, p.canvas), out_by, Some(at)));
            out = out.child(item.hover(|d| d.text_color(p.ink)).debug_selector(move || format!("spend-by {label}")).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.usage.by = by;
                    this.views_changed(cx);
                },
            )));
        }
        out.into_any_element()
    }

    fn usage_header(&self, left: f32, lay: &Lay, p: &Palette, cx: &ViewCx) -> impl IntoElement {
        // A chip: a button for the keyboard too (a stop, while there are
        // handles for it), its focus the ring, its selection the underline.
        let chip = |id: (&'static str, usize), label: SharedString, on: bool, focus: Option<&FocusHandle>, aria: String| {
            let said = label.clone();
            div()
                .id(id)
                .debug_selector(move || format!("{} {said}", id.0))
                .when_some(focus, |d, f| d.track_focus(f))
                .role(Role::Button)
                .aria_label(aria)
                .aria_toggled(toggled(on))
                .pb(px(3.))
                .border_b_2()
                .border_color(if on { p.focus } else { gpui_kit::transparent_black() })
                .cursor_pointer()
                .child(display(label, 12., if on { p.ink } else { p.dim }))
                .when_some(focus, |d, f| d.child(ring(f.clone(), ring_color(p, p.canvas), (0., 0., 2.), None)))
                .hover(|d| d.text_color(p.ink))
        };
        let stops = &self.usage_stops;
        let mut hosts = h_flex().gap(px(16.)).items_baseline();
        hosts = hosts.child(
            chip(("usage-host", 0), "A L L".into(), self.usage.host.is_none(), stops.host_chip(0), "All hosts".into())
                .on_click(cx.listener(|this, _, _, cx| this.usage_chip(None, cx))),
        );
        for (i, h) in self.usage.chips.iter().enumerate() {
            let on = self.usage.host.as_deref() == Some(h.as_str());
            let host = h.clone();
            hosts = hosts.child(
                chip(("usage-host", i + 1), usage::tracked(h).into(), on, stops.host_chip(i + 1), format!("Host {h}"))
                    .on_click(cx.listener(move |this, _, _, cx| this.usage_chip(Some(host.clone()), cx))),
            );
        }
        let mut ranges = h_flex().gap(px(14.)).items_baseline();
        for (i, r) in Range::ALL.into_iter().enumerate() {
            ranges = ranges.child(
                chip(("usage-range", i), r.label().into(), self.usage.range == r, Some(stops.range_chip(r)), r.words().into())
                    .on_click(cx.listener(move |this, _, _, cx| this.usage_range(r, cx))),
            );
        }
        let age = self.usage.board.as_ref().and_then(|b| b.generated_at).map(|g| usage::age(g, crate::views::now_ms()));
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .tab_index(0)
                .role(Role::Button)
                .aria_label(usage::untracked(label))
                .border_b_2()
                .border_color(gpui_kit::transparent_black())
                .focus_visible(|s| s.border_color(p.focus))
                .h(px(28.))
                .px(px(10.))
                .flex_none()
                .flex()
                .items_center()
                .bg(p.raised)
                .cursor_pointer()
                .child(display(label, 12., p.prose))
                .hover(|d| d.bg(p.press_ch))
                .debug_selector(move || format!("{id} {label}"))
        };
        let narrow = lay.narrow;
        let all_shut = self.panels.usage_folds.all_shut(&DRAWN, narrow);
        let fold_all = button("usage-fold-all", if all_shut { "O P E N   A L L" } else { "F O L D   A L L" })
            .on_click(cx.listener(move |this, _, _, cx| this.usage_fold_all(narrow, cx)));
        let refresh = button("usage-refresh", if self.usage.loading { "R E A D I N G" } else { "R E F R E S H" }).on_click(cx.listener(
            |this, _, _, cx| {
                // Live's tapes too (Shady #150 R1 P2-1).
                this.usage.tapes_again = true;
                this.usage_load(cx);
                this.usage_live_due(cx);
            },
        ));
        let sources = self.usage.board.as_ref().map(|b| b.sources.clone()).unwrap_or_default();
        let mut line = h_flex().gap_x(px(16.)).items_center().flex_wrap().min_h(px(20.));
        for s in &sources {
            let sq = if s.empty { hollow(p) } else { swatch(p.series(s.color)) };
            line = line.child(h_flex().gap(px(6.)).items_center().child(sq).child(mono(s.text.clone(), 12., p.dim)));
        }
        if let Some(e) = self.usage.error.as_ref().filter(|_| self.usage.board.is_some()) {
            line = line.child(mono(e.clone(), 12., p.err));
        }
        // The HTTP dash standing in for its socket: said where its numbers
        // are (`DashUi::stand_in`).
        if let Some(via) = self.dash.stand_in() {
            let said = via.clone();
            line = line.child(mono(format!("from {via}"), 12., p.warn).debug_selector(move || format!("usage-via {said}")));
        }
        // Its rule, where the refresh comet runs (under the column).
        let (fx, w) = (self.fx.clone(), lay.w);
        let rule = canvas(
            |_, _, _| {},
            move |b, _, window, _| fx.usage.rule(f32::from(b.left()) + left, w, f32::from(b.bottom()) - 1., window.content_mask()),
        )
        .absolute()
        .inset_0();
        v_flex().relative().flex_none().border_b_1().border_color(p.line).debug_selector(|| "usage-header".into()).child(rule).child(
            h_flex().w_full().pl(px(left)).child(
                v_flex()
                    .w(px(lay.w))
                    .flex_none()
                    .child(
                        h_flex()
                            .w_full()
                            .min_h(px(52.))
                            .py(px(10.))
                            .flex_wrap()
                            .gap_x(px(28.))
                            .gap_y(px(10.))
                            .items_center()
                            .child(display("U S A G E", crate::fonts::size::D_L, p.header))
                            .child(hosts)
                            .child(ranges)
                            .child(div().flex_1())
                            .child(
                                h_flex()
                                    .gap(px(16.))
                                    .items_center()
                                    .child(display("A P I - E Q U I V A L E N T   ·   L I S T   P R I C E", 12., p.dim))
                                    .when_some(age, |d, a| d.child(mono(format!("read {a} ago"), 12., p.dim)))
                                    .child(fold_all)
                                    .child(refresh),
                            ),
                    )
                    .child(line.pb(px(10.))),
            ),
        )
    }

    // ── the bands ──────────────────────────────────────────────────────

    fn accounts_parts(&self, lay: &Lay, p: &Palette) -> Parts {
        Parts {
            controls: None,
            note: Some(
                "What is left in each window, from the daemon's auth broker. A dash is a window that was not read, not an empty one."
                    .into(),
            ),
            body: self.accounts_block(lay.instrument(false), p),
            aside: None,
        }
    }

    /// Accounts folded: a login a line (its tightest window, its cooldown,
    /// or a dash and why), then the API keys. A read that failed says so
    /// first, as the open band does; what follows is the last read.
    fn accounts_folded(&self, p: &Palette) -> AnyElement {
        let a = &self.accounts;
        let mut out = h_flex().flex_wrap().gap_x(px(16.)).items_center().min_h(px(20.)).debug_selector(|| "usage-accounts-folded".into());
        let failed = a.error.as_ref().map(|e| ro(e.clone(), p.err).debug_selector(|| "usage-accounts-failed".into()));
        let Some(t) = &a.table else {
            return match failed {
                Some(f) => out.child(f),
                None => out.child(ro(if a.asking { "Reading account state…" } else { NONE }, p.dim)),
            }
            .into_any_element();
        };
        if let Some(f) = failed {
            out = out.child(f).child(ro("as last read:", p.dim));
        }
        for (i, f) in crate::accounts_view::folded(t).into_iter().enumerate() {
            let sq = match f.square {
                crate::accounts_view::Square::Ok => swatch(p.ok),
                crate::accounts_view::Square::Warn => swatch(p.warn_mark),
                crate::accounts_view::Square::Unknown => hollow(p),
            };
            let tone = match f.tone {
                crate::accounts::Tone::Warn | crate::accounts::Tone::Err => p.warn,
                crate::accounts::Tone::Dim => p.dim,
                crate::accounts::Tone::Plain => p.ink,
            };
            out = out.child(
                h_flex()
                    .debug_selector(|| format!("usage-account-line {i} {}", f.what))
                    .gap(px(6.))
                    .items_center()
                    .child(sq)
                    .child(ro(f.who, p.dim))
                    .child(ro(f.what, tone)),
            );
        }
        if !t.keys.is_empty() {
            out = out.child(h_flex().gap(px(6.)).child(ro("api keys", p.dim)).child(ro(format!("{}, no quota data", t.keys.len()), p.ink)));
        }
        out.into_any_element()
    }

    fn spend(&self, b: &Board, lay: &Lay, p: &Palette, cx: &ViewCx) -> Parts {
        let ink = ink(p);
        let by = match self.usage.by {
            SpendBy::Host => 0,
            SpendBy::Model => 1,
            SpendBy::Role => 2,
        };
        let s = &b.spend[by];
        // The allowance a day ruled across, on a scale that reaches it.
        let allowance = b.month.pace(self.panels.usage_limit.map(f64::from)).and_then(|x| x.allowance);
        let rule = usage::spend_rule(self.usage.host.is_none(), b.range, allowance);
        let ruled;
        let (axes, top) = match rule {
            Some(a) => {
                let top = s.max.max(a * 1.08);
                ruled = usage::Axes::linear_to(s, top, usage::money);
                (&ruled, top)
            }
            None => (&b.spend_axes[by], s.max),
        };
        let sc = chart::BarScale { top, ticks: axes.fracs(), rule: rule.map(|a| (a / top) as f32) };
        let controls = self.spend_switch(lay, p, cx);
        let bars =
            chart::bars(s.clone(), ink, sc, self.mark(s), b.request_ix[by], self.usage.spot(Chart::Spend), self.fx.clone(), Band::Spend);
        let range_label = format!("{} total", b.range.label());
        let key = rule.map(|a| {
            let text = format!("ALLOWANCE {} A DAY", usage::money(a));
            let said = text.clone();
            h_flex()
                .flex_none()
                .gap(px(8.))
                .items_center()
                .h(px(20.))
                .child(div().w(px(14.)).h(px(1.)).bg(p.warn_mark))
                .child(mono(text, 12., p.warn).line_height(px(16.)))
                .debug_selector(move || format!("usage-spend-allowance {said}"))
        });
        let head = h_flex()
            .items_start()
            .gap(px(16.))
            .child(div().flex_1().min_w_0().child(self.readout(Chart::Spend, s, usage::money, &range_label, None, p)))
            .children(key);
        let body = v_flex()
            .gap(px(8.))
            .child(head)
            .child(self.plot(Chart::Spend, s, H_SPEND, axes, bars.into_any_element(), p, cx))
            .when(b.request_ix[by].is_some(), |d| d.child(mono("┊ request-level from here (the dotted rule)", 12., p.dim)))
            .into_any_element();
        let aside = self.now_figures(b, lay, p);
        Parts {
            controls: Some(controls),
            note: (!b.notes.spend.is_empty()).then(|| b.notes.spend.clone().into()),
            body,
            aside: Some(aside),
        }
    }

    /// Spend's aside (port spec §2 `spend`): the now figures two across,
    /// each over its last 14 days.
    fn now_figures(&self, b: &Board, lay: &Lay, p: &Palette) -> AnyElement {
        let (n, w) = if lay.narrow { across(lay.aside_inner(), 128., 6) } else { across(lay.aside_inner(), 0., 2) };
        let allowance = b.month.pace(self.panels.usage_limit.map(f64::from)).and_then(|x| x.allowance).filter(|a| *a > 0.);
        let mut figures = Vec::new();
        for f in &b.now {
            let note = match (f.label, f.n, allowance) {
                ("burn", Some(burn), Some(a)) => format!("{:.1}× allowance", burn / (a / 24.)),
                _ => f.note.clone(),
            };
            let said = format!("usage-now {}={}", f.label, f.value);
            let top = f.strip.iter().flatten().copied().fold(0., f64::max).max(1e-9);
            let mut strip = h_flex().items_end().gap(px(1.)).h(px(18.)).max_w(px(132.)).border_b_1().border_color(p.line);
            for v in &f.strip {
                let h = v.filter(|v| *v > 0.).map_or(0., |v| (v / top * 18.).round().max(2.) as f32);
                strip = strip.child(div().flex_1().min_w(px(2.)).h(px(h)).bg(p.s1));
            }
            figures.push(
                v_flex()
                    .min_w_0()
                    .gap(px(2.))
                    .child(label(f.label, p))
                    .child(
                        lit(&self.fx, Band::Spend, false, f.value.clone(), display(f.value.clone(), 22., p.ink).line_height(px(26.)))
                            .debug_selector(move || said.clone()),
                    )
                    .when(!f.strip.is_empty(), |d| d.child(strip))
                    .child(mono(note, 12., p.dim).line_height(px(16.))),
            );
        }
        rows(figures, n, w, 16.).into_any_element()
    }

    /// Budget (port spec §2 `budget`): the month to date against the
    /// limit, every host whatever the filter. In the margin its state and
    /// the limit's button (or its field); the month's figure and the pace
    /// plot; the aside's facts.
    fn budget(&self, b: &Board, lay: &Lay, p: &Palette, cx: &ViewCx) -> Parts {
        let m = &b.month;
        let pace = m.pace(self.panels.usage_limit.map(f64::from));
        let (state, color) = match pace.as_ref().map(|x| x.state) {
            None => ("no limit set", p.dim),
            Some(PaceState::Under) => ("under pace", p.ok),
            Some(PaceState::Heading) => ("on course to go over", p.warn),
            Some(PaceState::Over) => ("over the limit", p.err),
            Some(PaceState::Unknown) => ("pace not known", p.dim),
        };
        let state = h_flex()
            .gap(px(8.))
            .items_center()
            .child(div().size(px(8.)).flex_none().bg(color))
            .child(display(usage::tracked(state), 12., color).line_height(px(16.)))
            .debug_selector(move || format!("usage-budget-state {state}"));
        let edit = self.limit_edit(pace.is_some(), p, cx);
        let controls = if lay.narrow {
            h_flex().gap(px(16.)).items_center().child(state).child(edit).into_any_element()
        } else {
            v_flex().gap(px(12.)).items_start().child(state).child(edit).into_any_element()
        };
        // The month's figure, then the pace plot.
        let spent = m.spent.map_or_else(|| NONE.to_string(), usage::money);
        // Some of it not known: what is, said to be part.
        let part = if m.whole || m.spent.is_none() { "" } else { " · some spend not known" };
        let (sub, said) = match &pace {
            Some(x) => (
                format!(
                    "of {} · {} · day {} of {} · all hosts{part}",
                    usage::money(x.limit),
                    m.spent.map_or_else(|| NONE.to_string(), |s| usage::pct(s / x.limit * 100.)),
                    m.dom,
                    m.days
                ),
                format!("usage-budget limit={}", usage::money(x.limit)),
            ),
            None => (format!("day {} of {} · all hosts{part}", m.dom, m.days), "usage-budget day".to_string()),
        };
        let big = h_flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(px(12.))
            .gap_y(px(4.))
            .child(
                lit(&self.fx, Band::Budget, false, spent.clone(), display(spent.clone(), 30., p.cost).line_height(px(32.)))
                    .debug_selector(move || format!("usage-budget spent={spent}")),
            )
            .child(ro(sub, p.dim).debug_selector(move || said.clone()));
        let w = lay.instrument(true).floor();
        let pin = chart::PaceIn {
            bricks: m.bricks.iter().map(|x| x.parts.clone()).collect(),
            spent: m.spent.unwrap_or(0.),
            projected: m.projected,
            limit: pace.as_ref().map(|x| (x.limit, x.even)),
        };
        let (_, labels) = chart::pace(w, &pin);
        let mut plot = div().relative().w(px(w)).h(px(chart::PACE_H)).debug_selector(|| "usage-plot budget".into()).child(chart::plot(
            move |a| chart::placed(chart::pace(a.w, &pin).0, &a),
            ink(p),
            None,
        ));
        for l in labels {
            let color = match l.pen {
                chart::Pen::Mark => p.ink,
                chart::Pen::Warn => p.warn,
                _ => p.dim,
            };
            let t = mono(l.text, 12., color).line_height(px(16.)).whitespace_nowrap().absolute().top(px(l.y));
            plot = plot.child(if l.ends { t.right(px(w - l.x)) } else { t.left(px(l.x)) });
        }
        let body = v_flex().gap(px(12.)).child(big).child(plot).into_any_element();
        // The aside: every host's burn, today, the allowance, where it ends.
        let burn = b.budget_burn;
        let fact = |label: &'static str, value: String, note: String, warn: bool| {
            let (v, n) = (value.clone(), note.clone());
            v_flex()
                .gap(px(2.))
                .min_w_0()
                .child(self::label(label, p))
                .child(
                    lit(
                        &self.fx,
                        Band::Budget,
                        false,
                        value.clone(),
                        display(value, 18., if warn { p.warn } else { p.ink }).line_height(px(24.)),
                    )
                    .debug_selector(move || format!("usage-fact {label}={v}")),
                )
                .when(!note.is_empty(), |d| {
                    d.child(
                        mono(note, 12., p.dim)
                            .line_height(px(16.))
                            .whitespace_normal()
                            .debug_selector(move || format!("usage-fact-note {label}={n}")),
                    )
                })
        };
        let burn_note = match (burn, pace.as_ref().and_then(|x| x.allowance).filter(|a| *a > 0.)) {
            (Some(v), Some(a)) => format!("{:.1}× the allowance", v / (a / 24.)),
            _ => String::new(),
        };
        let mut facts = vec![
            fact("burn, last hour", burn.map_or_else(|| NONE.into(), |v| format!("{}/h", usage::money(v))), burn_note, false),
            fact("today so far", m.bricks.last().and_then(|x| x.v).map_or_else(|| NONE.into(), usage::money), String::new(), false),
        ];
        let over = pace.as_ref().zip(m.projected).is_some_and(|(x, v)| v > x.limit);
        if let Some(x) = &pace {
            let value = x.allowance.map_or_else(|| NONE.into(), |a| format!("{}/day", usage::money(a)));
            facts.push(fact("allowance", value, x.allowance_said().into(), false));
        }
        let ends = match (&pace, m.projected) {
            (_, None) if m.spent.is_none() => "spend not known".into(),
            (_, None) if !m.whole => "some spend not known".into(),
            (_, None) => "no full day yet".into(),
            (Some(x), Some(v)) if over => {
                let day = x.limit_day.as_ref().map_or_else(String::new, |d| format!(" · limit hit {d}"));
                format!("{} over{day}", usage::dollars(v - x.limit))
            }
            (Some(x), Some(v)) => format!("{} to spare", usage::dollars(x.limit - v)),
            (None, Some(_)) => m.pace_said(),
        };
        let projected = m.projected.map_or_else(|| NONE.into(), usage::money);
        facts.push(fact(if over { "projected" } else { "on course for" }, projected, ends, over));
        let (n, w) = if lay.narrow { across(lay.aside_inner(), 118., 4) } else { across(lay.aside_inner(), 0., 2) };
        let aside = rows(facts, n, w, 12.);
        let note = format!(
            "For all hosts, at list price (compaction calls are not in the api-log). A brick is a day, split by host; {}",
            m.basis()
        );

        Parts { controls: Some(controls), note: Some(note.into()), body, aside: Some(aside.into_any_element()) }
    }

    /// The limit's button (a stop: its ring the keyboard's), or its field
    /// with what was refused.
    fn limit_edit(&self, set: bool, p: &Palette, cx: &ViewCx) -> AnyElement {
        if self.usage.limit_edit {
            return v_flex()
                .gap(px(4.))
                .child(
                    div()
                        .w(px(136.))
                        .font_family(crate::fonts::MONO)
                        .debug_selector(|| "usage-limit-field".into())
                        .child(gpui_kit::component::input::Input::new(&self.limit_input)),
                )
                .when(self.usage.limit_refused, |d| {
                    d.child(sans(usage::LIMIT_REFUSED, 12., 16., p.err).whitespace_normal().debug_selector(|| "usage-limit-refused".into()))
                })
                .into_any_element();
        }
        let label = if set { "E D I T   L I M I T" } else { "S E T   A   L I M I T" };
        let s = &self.usage_stops;
        let at = (s.at.clone(), Stop::Limit.ix(), self.usage.scroll.clone());
        div()
            .id("usage-limit")
            .debug_selector(|| "usage-limit".into())
            .track_focus(s.stop(Stop::Limit))
            .role(Role::Button)
            .aria_label(if set { "Edit the monthly limit" } else { "Set a monthly limit" })
            .relative()
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .bg(p.raised)
            .cursor_pointer()
            .child(display(label, 12., p.prose).debug_selector(move || format!("usage-budget-edit {label}")))
            .child(ring(s.stop(Stop::Limit).clone(), ring_color(p, p.raised), (0., 0., 0.), Some(at)))
            .hover(|d| d.bg(p.press_ch))
            .on_click(cx.listener(|this, _, window, cx| this.usage_limit_open(window, cx)))
            .into_any_element()
    }

    /// Tokens: a lane a quantity, each on its own scale; the aside what
    /// the prompt was made of.
    fn tokens(&self, b: &Board, lay: &Lay, p: &Palette, cx: &ViewCx) -> Parts {
        let s = b.prompt.clone();
        let hovered = self.mark(&s);
        let lanes = {
            let s = s.clone();
            chart::grown(
                move |a, r| chart::plot_lanes(a, &s, hovered, LANE_LABEL, r),
                ink(p),
                Some(self.usage.spot(Chart::Prompt)),
                self.fx.clone(),
                Band::Tokens,
            )
        };
        // Each lane's label, total and largest day, over its bars.
        let k = s.series.len();
        let lh = chart::lane_h(H_LANES, k);
        let mut labels = div().absolute().top_0().left_0().size_full();
        for (j, l) in s.series.iter().enumerate() {
            let max = l.values.iter().flatten().copied().fold(0., f64::max);
            labels = labels.child(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(j as f32 * (lh + chart::LANE_GAP)))
                    .h(px(LANE_LABEL - 2.))
                    .gap(px(8.))
                    .items_center()
                    .child(cap(usage::tracked(&l.key), p))
                    .child(ro(l.label.clone(), p.prose))
                    .child(div().flex_1())
                    .child(ro(if max > 0. { format!("top day {}", usage::tokens(max as u64)) } else { NONE.into() }, p.dim)),
            );
        }
        let area = div().relative().size_full().child(lanes).child(labels).into_any_element();
        let tok = |v: f64| usage::tokens(v as u64);
        let axes = Axes { scale: b.prompt_axes.scale, y: Vec::new(), x: b.prompt_axes.x.clone() };
        let body = v_flex()
            .gap(px(8.))
            .child(self.readout(Chart::Prompt, &s, tok, &format!("{} total", b.range.label()), None, p))
            .child(self.plot(Chart::Prompt, &s, H_LANES, &axes, area, p, cx))
            .into_any_element();
        let kv = |k: &'static str, v: String| {
            h_flex().gap(px(12.)).child(ro(k, p.dim).w(px(96.)).flex_none()).child(lit(
                &self.fx,
                Band::Tokens,
                false,
                v.clone(),
                ro(v, p.ink),
            ))
        };
        let aside = v_flex()
            .gap(px(4.))
            .child(cap("S A V E D   B Y   T H E   C A C H E", p))
            .child(kv("gross", usage::money_or(b.saved.0)))
            .child(kv("net", usage::money_or(b.saved.1)))
            .child(cap("W R I T E S", p).mt(px(8.)))
            .child(kv("5 min", tokens_or(b.writes.0)))
            .child(kv("1 hour", tokens_or(b.writes.1)))
            .child(kv("unknown", tokens_or(b.writes.2)))
            .into_any_element();
        let note = format!("Each lane has its own scale: cache reads run a hundred times the rest. {}", b.notes.tokens);
        let _ = lay;
        Parts { controls: None, note: Some(note.into()), body, aside: Some(aside) }
    }

    /// The hit rate, drawn as what missed; the aside why it missed and
    /// what keep-warm cost.
    fn cache(&self, b: &Board, lay: &Lay, p: &Palette, cx: &ViewCx) -> Parts {
        let ink = ink(p);
        let hit = b.hit.clone();
        let hovered = self.mark(&hit);
        let (scale, ticks, legacy) = (b.hit_axes.scale, b.hit_axes.fracs(), b.legacy_until);
        let marks: Vec<usize> = b.releases.iter().map(|r| r.0).collect();
        let plot = {
            let hit = hit.clone();
            chart::grown(
                move |a, r| chart::plot_miss(a, &hit, scale, &ticks, legacy, &marks, hovered, r),
                ink,
                Some(self.usage.spot(Chart::Hit)),
                self.fx.clone(),
                Band::Cache,
            )
        };
        let release = hovered.and_then(|h| b.releases.iter().find(|r| r.0 == h.ix)).map(|r| format!("release {}", r.1));
        let hit_total = b.cells.get(4).cloned().unwrap_or_default();
        let body = v_flex()
            .gap(px(8.))
            .child(self.readout(
                Chart::Hit,
                &hit,
                |v| format!("{v:.1} %"),
                &format!("{} · {hit_total}", b.range.label()),
                release.as_deref(),
                p,
            ))
            .child(self.plot(Chart::Hit, &hit, H_CHART, &b.hit_axes, plot.into_any_element(), p, cx))
            .when(b.hit_below > 0, |d| {
                d.child(mono(
                    format!(
                        "{} {} under {:.0} %: drawn at the floor",
                        b.hit_below,
                        if b.hit_below == 1 { "day" } else { "days" },
                        b.hit_axes.y.first().map_or(usage::HIT_FLOOR, |y| y.0)
                    ),
                    12.,
                    p.dim,
                ))
            })
            .when(!b.releases.is_empty(), |d| {
                d.child(
                    mono(format!("ticks: releases {}", b.releases.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(", ")), 12., p.dim)
                        .whitespace_normal(),
                )
            })
            .when(b.legacy_until.is_some(), |d| d.child(mono("grey: legacy log lines (no request rows)", 12., p.dim)))
            .into_any_element();
        let inner = lay.aside_inner();
        let miss_max = b.misses.iter().map(|m| m.1).max().unwrap_or(0).max(1);
        let mut aside = v_flex().gap(px(4.)).child(cap("W H Y   I T   M I S S E D", p));
        for (reason, n) in &b.misses {
            aside = aside.child(
                h_flex()
                    .h(px(20.))
                    .gap(px(8.))
                    .items_center()
                    .child(ro(reason.clone(), p.prose).flex_1().min_w_0().overflow_hidden().text_ellipsis())
                    .child(
                        div()
                            .w(px((inner * 0.25).min(80.)))
                            .h(px(4.))
                            .flex_none()
                            .bg(rule_color(p))
                            .child(div().h_full().w(relative(*n as f32 / miss_max as f32)).bg(p.s1)),
                    )
                    .child(ro(usage::thousands(*n), p.dim).w(px(56.)).flex_none().text_right()),
            );
        }
        if b.misses.is_empty() {
            aside = aside.child(ro(NONE, p.dim));
        }
        let kv = |k: &'static str, v: String| {
            h_flex().gap(px(12.)).child(ro(k, p.dim).w(px(96.)).flex_none()).child(lit(
                &self.fx,
                Band::Cache,
                false,
                v.clone(),
                ro(v, p.ink),
            ))
        };
        aside = aside
            .child(cap("K E E P - W A R M", p).mt(px(8.)))
            .child(kv("pings", usage::count_or(b.keepwarm.pings)))
            .child(kv("cost", usage::money_or(b.keepwarm.cost)))
            .child(kv("saved (gross)", usage::money_or(b.keepwarm.est_saved)));
        let note = format!("Bars hang from 100 %: the longer the bar, the more of that day was written again. {}", b.notes.cache);
        Parts { controls: None, note: Some(note.into()), body, aside: Some(aside.into_any_element()) }
    }

    /// Latency: first token and total a day side by side, each a whisker
    /// a day on a log scale; the aside where the time goes.
    fn latency(&self, b: &Board, lay: &Lay, p: &Palette, cx: &ViewCx) -> Parts {
        let ink = ink(p);
        let one = |c: Chart, s: &Arc<Stack>, axes: &Axes, hot: f64, label: &'static str| {
            let (stack, scale, ticks, hovered) = (s.clone(), axes.scale, axes.fracs(), self.mark(s));
            let body = chart::grown(
                move |a, r| chart::plot_whisk(a, &stack, scale, &ticks, hot, hovered, r),
                ink,
                Some(self.usage.spot(c)),
                self.fx.clone(),
                Band::Latency,
            );
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(8.))
                .child(cap(label, p))
                .child(self.readout(c, s, usage::secs, "latest day", None, p))
                .child(self.plot(c, s, H_CHART, axes, body.into_any_element(), p, cx))
        };
        let two = if lay.narrow || lay.instrument(true) < 560. { v_flex().gap(px(24.)) } else { h_flex().items_start().gap(px(32.)) };
        let body = two
            .w_full()
            .child(one(Chart::Ttft, &b.ttft, &b.ttft_axes, b.ttft_hot, "T I M E   T O   F I R S T   T O K E N"))
            .child(one(Chart::Total, &b.total, &b.total_axes, b.total_hot, "T O T A L   T I M E"))
            .into_any_element();
        let aside = v_flex()
            .gap(px(4.))
            .child(cap("W H E R E   T H E   T I M E   G O E S", p))
            .children(b.split.split("  ·  ").map(|s| ro(s.to_string(), p.prose).whitespace_normal()))
            .into_any_element();
        let note = format!(
            "Per day, on a log scale: a block at p50, a cap at p95, a point at p99. A day twice the median p95 is flagged. {}",
            b.notes.latency
        );
        Parts { controls: None, note: Some(note.into()), body, aside: Some(aside) }
    }

    /// When: the hour grid; the aside total time against prompt size.
    fn when(&self, b: &Board, lay: &Lay, p: &Palette) -> Parts {
        let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let room = lay.instrument(true) - 40.;
        let cw = ((room - 2. * 23.) / 24.).floor().clamp(6., 22.);
        let mut grid = v_flex().gap(px(2.));
        let mut hours = h_flex().gap(px(2.)).pl(px(40.));
        for h in 0..24 {
            hours = hours.child(div().w(px(cw)).child(if h % 6 == 0 { mono(format!("{h:02}"), 12., p.dim) } else { div() }));
        }
        grid = grid.child(hours);
        for (d, row) in b.heat.iter().enumerate() {
            let mut r = h_flex().gap(px(2.)).items_center().child(mono(days[d], 12., if d > 4 { p.dim } else { p.prose }).w(px(38.)));
            for &n in row {
                let step = if b.heat_max == 0 || n == 0 { 0 } else { ((n as f64 / b.heat_max as f64) * 5.).ceil() as usize };
                r = r.child(div().w(px(cw)).h(px(14.)).bg(crate::chart::heat(p.line, p.s1, step)));
            }
            grid = grid.child(r);
        }
        let body = v_flex()
            .gap(px(8.))
            .child(ro(format!("requests per hour, New York time · busiest {}", usage::thousands(b.heat_max)), p.dim))
            .child(grid)
            .into_any_element();
        let (xa, ya) = &b.scatter_axes;
        let (d, ticks) = (b.density.clone(), ya.fracs());
        let density = chart::plot(move |a| chart::plot_density(a, &d, &ticks), ink(p), None);
        let mut xs = div().relative().h(px(20.)).ml(px(Y_AXIS)).mr(px(RIGHT)).flex_1();
        for (v, l) in &xa.y {
            xs = xs.child(mono(l.clone(), 12., p.dim).absolute().top(px(4.)).left(relative(xa.scale.at(*v))));
        }
        let mut ys = div().relative().w(px(Y_AXIS)).h(px(H_DENSITY)).flex_none();
        for (v, l) in &ya.y {
            ys = ys.child(mono(l.clone(), 12., p.dim).absolute().right(px(8.)).top(px(H_DENSITY * (1. - ya.scale.at(*v)) - 8.)));
        }
        let aside = v_flex()
            .gap(px(8.))
            .child(cap("T O T A L   T I M E   B Y   P R O M P T   S I Z E", p))
            .child(
                v_flex()
                    .w_full()
                    .child(
                        h_flex()
                            .w_full()
                            .child(ys)
                            .child(div().flex_1().min_w_0().h(px(H_DENSITY)).child(density))
                            .child(div().w(px(RIGHT)).flex_none()),
                    )
                    .child(h_flex().w_full().child(xs)),
            )
            .child(note(
                "Requests binned by prompt tokens (across) and total time (up), both log. The bright tick is each column's median.",
                p,
            ))
            .into_any_element();
        Parts { controls: None, note: Some(b.notes.activity.clone().into()), body, aside: Some(aside) }
    }

    /// Who spent it: the models (and main against workers) beside the
    /// agents.
    fn who_spent(&self, b: &Board, lay: &Lay, p: &Palette) -> Parts {
        let two = !lay.narrow && lay.instrument(false) >= 720.;
        let half = if two { (lay.instrument(false) - 32.) / 2. } else { lay.instrument(false) };
        let bar =
            |frac: f32, c: Hsla| div().w(px(60.)).h(px(6.)).flex_none().bg(rule_color(p)).child(div().h_full().w(relative(frac)).bg(c));
        let row = || h_flex().h(px(26.)).gap(px(12.)).items_center().border_t_1().border_color(rule_color(p));
        let top = b.models.first().map(|m| m.1).unwrap_or(0.);
        let mut models = v_flex()
            .w(px(half))
            .child(h_flex().h(px(24.)).gap(px(12.)).child(cap("M O D E L", p).flex_1()).child(cap("S P E N D", p).w(px(200.)).flex_none()));
        for (i, (name, spend, share)) in b.models.iter().take(12).enumerate() {
            let frac = if top > 0. { (spend / top) as f32 } else { 0. };
            models = models.child(
                row()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.))
                            .items_center()
                            .child(swatch(p.series(i.min(5))))
                            .child(ro(name.clone(), p.prose).overflow_hidden().text_ellipsis()),
                    )
                    .child(
                        h_flex()
                            .w(px(200.))
                            .flex_none()
                            .gap(px(8.))
                            .items_center()
                            .child(bar(frac, p.series(i.min(5))))
                            .child(lit(&self.fx, Band::Who, false, usage::money(*spend), ro(usage::money(*spend), p.cost)))
                            .child({
                                let t = format!("{:.0} %", share * 100.);
                                lit(&self.fx, Band::Who, false, t.clone(), ro(t, p.dim))
                            }),
                    ),
            );
        }
        if b.models.len() > 12 {
            models = models.child(ro(format!("+ {} more", b.models.len() - 12), p.dim).pt(px(6.)));
        }
        let role_total: f64 = b.roles.iter().map(|r| r.1).sum();
        models = models.child(cap("M A I N   A N D   W O R K E R S", p).mt(px(16.)).mb(px(4.)));
        for (i, (name, v)) in b.roles.iter().enumerate() {
            models = models.child(
                row()
                    .child(swatch(p.series(i)))
                    .child(ro(name.clone(), p.prose).flex_1())
                    .child(lit(&self.fx, Band::Who, false, usage::money(*v), ro(usage::money(*v), p.cost)))
                    .child({
                        let t = if role_total > 0. { format!("{:.0} %", 100. * v / role_total) } else { NONE.into() };
                        lit(&self.fx, Band::Who, false, t.clone(), ro(t, p.dim))
                    }),
            );
        }
        let wide = half >= 560.;
        let mut agents = v_flex().w(px(half)).child(
            h_flex()
                .h(px(24.))
                .gap(px(12.))
                .child(cap("A G E N T", p).flex_1())
                .child(cap("R U N S", p).w(px(56.)).flex_none())
                .child(cap("R E Q U E S T S", p).w(px(80.)).flex_none())
                .child(cap("S P E N D", p).w(px(150.)).flex_none())
                .when(wide, |d| d.child(cap("M O D E L S", p).w(px(120.)).flex_none())),
        );
        let amax = b.agents.iter().filter_map(|a| a.spend).fold(0., f64::max);
        for a in b.agents.iter().take(20) {
            let frac = match a.spend {
                Some(s) if amax > 0. => (s / amax) as f32,
                _ => 0.,
            };
            agents = agents.child(
                row()
                    .child(ro(a.name.clone(), p.prose).flex_1().min_w_0().overflow_hidden().text_ellipsis())
                    .child(ro(usage::count_or(a.runs), p.prose).w(px(56.)).flex_none())
                    .child(ro(usage::count_or(a.requests), p.prose).w(px(80.)).flex_none())
                    .child(h_flex().w(px(150.)).flex_none().gap(px(8.)).items_center().child(bar(frac, p.s2)).child(lit(
                        &self.fx,
                        Band::Who,
                        false,
                        usage::money_or(a.spend),
                        ro(usage::money_or(a.spend), p.cost),
                    )))
                    .when(wide, |d| d.child(ro(a.models.join(", "), p.dim).w(px(120.)).flex_none().overflow_hidden().text_ellipsis())),
            );
        }
        if b.agents.len() > 20 {
            agents = agents.child(ro(format!("+ {} more agents", b.agents.len() - 20), p.dim).pt(px(6.)));
        }
        if b.agents.is_empty() {
            agents = agents.child(ro(NONE, p.dim).pt(px(6.)));
        }
        agents = agents.child(ro(format!("worker spend {}", usage::money(b.agents_total)), p.dim).pt(px(8.)));
        let body =
            (if two { h_flex().items_start().gap(px(32.)) } else { v_flex().gap(px(24.)) }).child(models).child(agents).into_any_element();
        let note = format!("{} {}", b.notes.models, b.notes.agents);
        Parts { controls: None, note: Some(note.into()), body, aside: None }
    }

    /// The top sessions by cost; a live one on this daemon opens in a tab.
    fn sessions(&self, b: &Board, lay: &Lay, p: &Palette, cx: &ViewCx) -> Parts {
        let wide = lay.instrument(false) >= 700.;
        let rule = rule_color(p);
        let mut sessions = v_flex().w_full().child(
            h_flex()
                .h(px(24.))
                .gap(px(12.))
                .child(cap("T I T L E", p).flex_1())
                .when(wide, |d| d.child(cap("H O S T", p).w(px(70.)).flex_none()).child(cap("S T A R T E D", p).w(px(70.)).flex_none()))
                .child(cap("M A I N", p).w(px(110.)).flex_none())
                .child(cap("W O R K E R S", p).w(px(70.)).flex_none())
                .child(cap("R E Q U E S T S", p).w(px(80.)).flex_none()),
        );
        for (i, s) in b.sessions.iter().enumerate() {
            let live = self.model.sessions.iter().find(|m| m.is(&s.id)).map(|m| m.id.clone());
            let title: SharedString = s.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| s.id.clone()).into();
            // A stop for the keyboard (Enter on a live one opens it, as a
            // click does), its focus the ring.
            let stop = (i < usage::SESSION_ROWS).then_some(Stop::Row(i));
            let focus =
                stop.map(|st| (self.usage_stops.stop(st).clone(), (self.usage_stops.at.clone(), st.ix(), self.usage.scroll.clone())));
            let live_row = live.is_some();
            let aria = if live_row { format!("Open {title} in a tab") } else { title.to_string() };
            sessions = sessions.child(
                h_flex()
                    .id(("usage-session", i))
                    .debug_selector(move || format!("usage-session {i}"))
                    .when_some(focus.as_ref(), |d, (f, _)| d.track_focus(f))
                    .role(if live_row { Role::Button } else { Role::Row })
                    .aria_label(aria)
                    .h(px(26.))
                    .gap(px(12.))
                    .items_center()
                    .border_t_1()
                    .border_color(rule)
                    .child(
                        sans(title, 13., 20., if live.is_some() { p.ink } else { p.prose })
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis(),
                    )
                    .when(wide, |d| {
                        d.child(ro(s.host.clone().unwrap_or_else(|| NONE.into()), p.dim).w(px(70.)).flex_none()).child(
                            ro(s.created.map(|t| usage::day_label(&usage::ny_day(t))).unwrap_or_else(|| NONE.into()), p.dim)
                                .w(px(70.))
                                .flex_none(),
                        )
                    })
                    .child(lit(
                        &self.fx,
                        Band::Sessions,
                        false,
                        usage::money_or(s.spend),
                        ro(usage::money_or(s.spend), p.cost).w(px(110.)).flex_none(),
                    ))
                    .child({
                        let t = usage::count_or(s.workers.filter(|w| *w > 0));
                        lit(&self.fx, Band::Sessions, false, t.clone(), ro(t, p.prose).w(px(70.)).flex_none())
                    })
                    .child(lit(
                        &self.fx,
                        Band::Sessions,
                        false,
                        usage::count_or(s.requests),
                        ro(usage::count_or(s.requests), p.prose).w(px(80.)).flex_none(),
                    ))
                    .when_some(live, |d, id| {
                        d.cursor_pointer().hover(|d| d.bg(p.acc_soft)).on_click(cx.listener(move |this, _, _, cx| {
                            let fallback = this.model.tab_fallback(&id);
                            this.open_tab(Open::Attach { session_id: id.clone(), fallback, open: false }, Place::New);
                            cx.notify();
                        }))
                    })
                    // Not live here: a stop that Enter and Space leave as it
                    // is (nothing under them hears the key).
                    .when(!live_row, |d| d.on_click(|_, _, _| {}))
                    .when_some(focus, |d, (f, at)| d.child(ring(f, ring_color(p, p.canvas), (1., 0., 0.), Some(at)))),
            );
        }
        let head =
            ro(format!("top {} of {} by cost · a live one opens in a tab", b.sessions.len(), usage::count_or(b.sessions_total)), p.dim);
        let body = v_flex().gap(px(8.)).child(head).child(sessions).into_any_element();
        Parts { controls: None, note: Some(b.notes.sessions.clone().into()), body, aside: None }
    }

    fn data(&self, b: &Board, p: &Palette) -> Parts {
        let rule = rule_color(p);
        let mut sources = v_flex().w_full().child(
            h_flex()
                .h(px(24.))
                .gap(px(12.))
                .child(cap("H O S T", p).w(px(80.)).flex_none())
                .child(cap("K I N D", p).w(px(120.)).flex_none())
                .child(cap("S I Z E", p).w(px(90.)).flex_none())
                .child(cap("R E A D", p).w(px(70.)).flex_none())
                .child(cap("P A T H", p).flex_1()),
        );
        for s in &b.ingest {
            let size = s.size.map(usage::bytes).unwrap_or_else(|| NONE.into());
            let read = match (s.offset, s.size) {
                (Some(o), Some(z)) if z > 0 => format!("{:.0} %", 100. * o as f64 / z as f64),
                _ => NONE.into(),
            };
            sources = sources.child(
                h_flex()
                    .h(px(26.))
                    .gap(px(12.))
                    .items_center()
                    .border_t_1()
                    .border_color(rule)
                    .child(ro(s.host.clone(), p.prose).w(px(80.)).flex_none())
                    .child(ro(s.kind.clone(), p.prose).w(px(120.)).flex_none())
                    .child(ro(size, p.prose).w(px(90.)).flex_none())
                    .child(ro(read, p.prose).w(px(70.)).flex_none())
                    .child(ro(crate::named::home_short(&s.path), p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis()),
            );
        }
        let body = v_flex()
            .gap(px(4.))
            .child(ro(format!("stops: {}", b.stops), p.prose).whitespace_normal())
            .child(ro(b.health_line.clone(), p.prose).whitespace_normal())
            .child(ro(b.ingest_line.clone(), p.prose).whitespace_normal())
            .child(sources.mt(px(8.)))
            .into_any_element();
        Parts {
            controls: None,
            note: Some("Each source file the store reads. Folders (spend by the folder a session began in) need the store's folders endpoint: not drawn.".into()),
            body,
            aside: None,
        }
    }
}
