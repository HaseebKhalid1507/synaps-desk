//! Usage's charts on GPUI's `canvas()`: quads only (Ledger, `telemetry-native`
//! port spec §1). No paths and no chart library: percentiles are whiskers,
//! the hit rate is bars hanging from 100 %, the hover is a column wash.
//! Each plot is a pure function from its area to [`Quad`]s (tested as
//! geometry, every x and width on a whole pixel), painted when its pane
//! draws (data, a filter, the pointer, a scroll, its reveal). The data and
//! axes are laid out once per load ([`crate::usage::Board`]).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;

pub use crate::usage::Scale;
use crate::usage::{Density, Stack};

/// Where a plot was painted last (the pointer's day is read from it).
pub type Spot = Rc<Cell<Option<Bounds<Pixels>>>>;

/// A data colour at `alpha` (a stem, a density cell, the heatmap's steps):
/// opacity is for data only, so it lives here, and only here (design.md
/// §5; clippy's `disallowed-methods` holds the rest).
#[allow(clippy::disallowed_methods)]
pub(crate) fn fade(c: Hsla, alpha: f32) -> Hsla {
    c.opacity(alpha)
}

/// A cell scale's five steps: one colour at these alphas (port spec §1).
pub const STEPS: [f32; 5] = [0.16, 0.32, 0.52, 0.76, 1.];

/// A heatmap cell's colour: its step of 5 in `full` (data), an empty one
/// `empty` at half.
pub fn heat(empty: Hsla, full: Hsla, step: usize) -> Hsla {
    if step == 0 { fade(empty, 0.5) } else { fade(full, STEPS[(step - 1).min(4)]) }
}

/// The colours a chart paints with.
#[derive(Clone, Copy)]
pub struct Ink {
    pub series: [Hsla; 6],
    /// Rules and baselines (`line`).
    pub grid: Hsla,
    /// Text-strength marks: a p99 point, the request-level dots (`dim`).
    pub rule: Hsla,
    pub hover: Hsla,
    /// Ticks and the 100 % rule (`frame`).
    pub frame: Hsla,
    /// A miss, a slow day (`warn_mark`).
    pub warn: Hsla,
    /// A column's median (`ink`).
    pub mark: Hsla,
    /// A request cut off at the output limit (`err`).
    pub err: Hsla,
    /// The locked day's wash (`focus` at 0.12 on the canvas) and its
    /// brackets (`focus`).
    pub locked: Hsla,
    pub focus: Hsla,
}

/// The day the pointer is over or the one locked, on a plot (port spec
/// §2 `day_lock`): its column, whether it is the lock, and how far its
/// brackets have landed (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayMark {
    pub ix: usize,
    pub locked: bool,
    pub land: f32,
}

/// The brackets' landing on a lock (port spec §3, Full only): from 5 px
/// out, closing in 180 ms on `cubic-bezier(.2, .7, .2, 1)`, one play.
pub const LAND: Duration = Duration::from_millis(180);
pub const LAND_EASE: gpui_kit::base::motion::Easing = gpui_kit::base::motion::Easing::CubicBezier { x1: 0.2, y1: 0.7, x2: 0.2, y2: 1. };
const LAND_FROM: f32 = 5.;

/// The marked day's box on a plot of `n` days (left, width, top,
/// height): its column and 2 px either side, 9 px at least, from 3 px
/// above the plot to 4 below.
pub fn day_box(a: &Area, n: usize, i: usize) -> (f32, f32, f32, f32) {
    let col = a.col(n);
    let w = (col.round() + 4.).max(9.);
    ((a.x + col * i as f32 + col / 2. - w / 2.).round(), w, a.y - 3., a.h + 7.)
}

/// The marked day's wash, under the data: `focus` at 0.12 locked, at 0.07
/// the pointer's.
fn wash(a: &Area, n: usize, mark: Option<DayMark>, out: &mut Vec<Quad>) {
    if let Some(m) = mark.filter(|m| m.ix < n) {
        let (x, w, y, h) = day_box(a, n, m.ix);
        out.push(quad(x, y, w, h, if m.locked { Pen::Locked } else { Pen::Hover }));
    }
}

/// Its four corner brackets, over the data: 6 px arms 2 px thick, 2 px
/// outside the box; `focus` locked (landing: from 5 px out, fading in),
/// `frame` the pointer's.
fn brackets(a: &Area, n: usize, mark: Option<DayMark>, out: &mut Vec<Quad>) {
    let Some(m) = mark.filter(|m| m.ix < n) else { return };
    let (x, w, y, h) = day_box(a, n, m.ix);
    let land = m.land.clamp(0., 1.);
    let d = LAND_FROM * (1. - land);
    let pen = if m.locked { Pen::Focus } else { Pen::Frame };
    let (l, r, t, b) = (x - 2. - d, x + w + d, y - 2. - d, y + h + d);
    for q in [
        quad(l, t, 6., 2., pen),
        quad(l, t, 2., 6., pen),
        quad(r - 4., t, 6., 2., pen),
        quad(r, t, 2., 6., pen),
        quad(l, b - 4., 2., 6., pen),
        quad(l, b, 6., 2., pen),
        quad(r, b - 4., 2., 6., pen),
        quad(r - 4., b, 6., 2., pen),
    ] {
        out.push(if land < 1. { faded(q, land) } else { q });
    }
}

/// What a quad is painted with, resolved through [`Ink`] at paint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pen {
    Series(usize),
    Grid,
    Rule,
    Hover,
    Locked,
    Focus,
    Frame,
    Warn,
    Mark,
    Err,
}

/// One filled rectangle of a plot, on whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub pen: Pen,
    pub alpha: f32,
}

fn quad(x: f32, y: f32, w: f32, h: f32, pen: Pen) -> Quad {
    Quad { x: x.round(), y: y.round(), w: w.round(), h: h.round(), pen, alpha: 1. }
}

fn faded(q: Quad, alpha: f32) -> Quad {
    Quad { alpha, ..q }
}

/// A plot's area in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn of(b: Bounds<Pixels>) -> Area {
        Area { x: f32::from(b.origin.x), y: f32::from(b.origin.y), w: f32::from(b.size.width), h: f32::from(b.size.height) }
    }

    fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Day `i` of `n`'s column: its left edge and width.
    fn col(&self, n: usize) -> f32 {
        self.w / n.max(1) as f32
    }
}

/// A day's bar width: `round(col × 0.56)`, 1 to 14 px.
pub fn bar_w(col: f32) -> f32 {
    (col * 0.56).round().clamp(1., 14.)
}

/// A bar's left edge, centred in day `i`'s column.
fn bar_x(a: &Area, col: f32, i: usize, bw: f32) -> f32 {
    (a.x + col * i as f32 + (col - bw) / 2.).round()
}

/// How far a chart's columns have grown (Ledger animated,
/// `usage-animated/NOTES.md` #1 and #3): each column chases its height from
/// nothing, τ [`GROW_TAU`], from when a front reaches it. The pane always
/// paints a chart whole ([`Reveal::default`]); the beat layer paints it
/// growing while Usage's effects run ([`crate::usage_fx`]). Grid, axes and
/// figures are there at once.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reveal {
    /// None: whole.
    pub grow: Option<Grow>,
}

/// A chart growing: the frame's time, and when its front reaches a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grow {
    pub now: Instant,
    pub gate: Gate,
}

/// When a front reaches a point `f` (0..1) of the chart's width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate {
    /// Across the chart from `t0`, `d` to its right edge (another range, a
    /// band printed).
    Across { t0: Instant, d: Duration },
    /// The arrival: the band's front, from `t0`, across the band in `d` on
    /// WRITE; the chart is `x0` to `x0 + xw` of the band's width.
    Sweep { t0: Instant, d: Duration, x0: f32, xw: f32 },
}

/// A column's chase (the mock's: Spend's bars, 85 ms), and how near its
/// height it is grown.
pub const GROW_TAU: Duration = Duration::from_millis(85);
const GROWN: f32 = 0.995;

/// How long a column takes to grow from its gate: τ · ln(1 / (1 − grown)).
pub fn settle() -> Duration {
    GROW_TAU.mul_f32((1. / (1. - GROWN)).ln())
}

/// WRITE's inverse: the time (0..1) it reaches `y` (bisection, as the mock).
pub fn write_inv(y: f32) -> f32 {
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..18 {
        let m = (lo + hi) / 2.;
        if crate::motion::ease::WRITE.sample(m) < y {
            lo = m;
        } else {
            hi = m;
        }
    }
    (lo + hi) / 2.
}

impl Gate {
    pub fn at(&self, f: f32) -> Instant {
        let f = f.clamp(0., 1.);
        match *self {
            Gate::Across { t0, d } => t0 + d.mul_f32(f),
            Gate::Sweep { t0, d, x0, xw } => t0 + d.mul_f32(write_inv((x0 + xw * f).clamp(0., 1.))),
        }
    }
}

impl Reveal {
    /// Column `i` of `n`'s drawn height (0..1).
    pub fn column(&self, i: usize, n: usize) -> f32 {
        self.at((i as f32 + 0.5) / n.max(1) as f32)
    }

    /// How grown the point `f` of the width is.
    pub fn at(&self, f: f32) -> f32 {
        let Some(g) = self.grow else { return 1. };
        let gate = g.gate.at(f);
        if g.now < gate {
            return 0.;
        }
        let k = 1. - (-g.now.duration_since(gate).as_secs_f32() / GROW_TAU.as_secs_f32()).exp();
        if k >= GROWN { 1. } else { k }
    }

    /// Its least grown column's height (the right edge's; tests).
    #[cfg(test)]
    pub fn least(&self) -> f32 {
        self.at(1.)
    }

    /// When every column is grown (none: whole already).
    pub fn done_at(&self) -> Option<Instant> {
        self.grow.map(|g| g.gate.at(1.) + settle())
    }
}

/// The day the pointer is over, from where the plot was painted.
pub fn day_at(spot: &Spot, s: &Stack, x: Pixels) -> Option<usize> {
    let b = spot.get()?;
    let w = f32::from(b.size.width);
    (w > 0.).then(|| s.index_at((f32::from(x) - f32::from(b.origin.x)) / w)).flatten()
}

/// The y rules at `ticks` (0..1 up the plot) and the baseline.
fn grid(a: &Area, ticks: &[f32], out: &mut Vec<Quad>) {
    for &t in ticks {
        out.push(quad(a.x, (a.y + a.h * (1. - t)).floor(), a.w, 1., Pen::Grid));
    }
    out.push(quad(a.x, a.bottom() - 1., a.w, 1., Pen::Grid));
}

/// A bar plot's scale: its top (from 0), its y rules (0..1) and a rule
/// across (0..1: Spend's allowance).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarScale {
    pub top: f64,
    pub ticks: Vec<f32>,
    pub rule: Option<f32>,
}

/// Stacked daily bars on `sc`; `request_ix`: a dotted rule where
/// request-level data starts.
pub fn plot_bars(a: Area, s: &Stack, sc: &BarScale, mark: Option<DayMark>, request_ix: Option<usize>, reveal: Reveal) -> Vec<Quad> {
    let n = s.days.len();
    let mut out = Vec::new();
    grid(&a, &sc.ticks, &mut out);
    if n == 0 {
        return out;
    }
    wash(&a, n, mark, &mut out);
    let col = a.col(n);
    let bw = bar_w(col);
    for i in 0..n {
        let grown = reveal.column(i, n);
        if grown <= 0. {
            continue;
        }
        let x = bar_x(&a, col, i, bw);
        let mut y = a.bottom();
        for l in &s.series {
            let v = l.values[i].unwrap_or(0.);
            if v <= 0. {
                continue;
            }
            let h = ((v / sc.top) as f32 * a.h * grown).round().max(1.);
            y -= h;
            // A 1 px seam between stacked parts taller than 2 px.
            let seam = if h > 2. { 1. } else { 0. };
            out.push(quad(x, y + seam, bw, h - seam, Pen::Series(l.color.min(5))));
        }
    }
    if let Some(r) = request_ix.filter(|&r| r < n) {
        let x = (a.x + col * r as f32).floor();
        let mut y = a.y;
        while y < a.bottom() {
            out.push(quad(x, y, 1., 2., Pen::Rule));
            y += 5.;
        }
    }
    if let Some(r) = sc.rule.filter(|r| (0. ..=1.).contains(r)) {
        out.push(faded(quad(a.x, a.y + a.h * (1. - r), a.w, 1., Pen::Warn), 0.75));
    }
    brackets(&a, n, mark, &mut out);
    out
}

/// The hit rate drawn as what missed: a bar a day hanging from the 100 %
/// rule down to the day's rate on `scale` (`lo..100`); a miss over 5 % in
/// `warn`; days before `dim_until` (legacy) in `frame`; a 1 px tick at each
/// release (`marks`).
#[allow(clippy::too_many_arguments)]
pub fn plot_miss(
    a: Area,
    s: &Stack,
    scale: Scale,
    ticks: &[f32],
    dim_until: Option<usize>,
    marks: &[usize],
    mark: Option<DayMark>,
    reveal: Reveal,
) -> Vec<Quad> {
    let n = s.days.len();
    let mut out = Vec::new();
    for &t in ticks {
        out.push(quad(a.x, (a.y + a.h * (1. - t)).floor(), a.w, 1., Pen::Grid));
    }
    out.push(quad(a.x, a.y, a.w, 1., Pen::Frame));
    let Some(line) = s.series.first().filter(|_| n > 0) else { return out };
    wash(&a, n, mark, &mut out);
    let col = a.col(n);
    let bw = bar_w(col);
    for &m in marks.iter().filter(|&&m| m < n) {
        out.push(quad(a.x + col * m as f32 + col / 2., a.y, 1., a.h, Pen::Frame));
    }
    for (i, v) in line.values.iter().enumerate() {
        let Some(hit) = *v else { continue };
        let grown = reveal.column(i, n);
        if grown <= 0. {
            continue;
        }
        let h = ((1. - scale.at(hit)) * a.h * grown).round().max(1.);
        let pen = if dim_until.is_some_and(|d| i < d) {
            Pen::Frame
        } else if 100. - hit > MISS_WARN {
            Pen::Warn
        } else {
            Pen::Series(line.color.min(5))
        };
        out.push(quad(bar_x(&a, col, i, bw), a.y + 1., bw, h, pen));
    }
    brackets(&a, n, mark, &mut out);
    out
}

/// A day that missed more than this (%) is a miss (`warn`).
pub const MISS_WARN: f64 = 5.;

/// Percentiles a day on `scale` (log): a 3 px block at p50 (series 0), a
/// 1 px stem to a cap at p95 (series 1), a 2 px point at p99 (series 2, if
/// there is one). A day whose p95 is over `hot` is `warn`.
pub fn plot_whisk(a: Area, s: &Stack, scale: Scale, ticks: &[f32], hot: f64, mark: Option<DayMark>, reveal: Reveal) -> Vec<Quad> {
    let n = s.days.len();
    let mut out = Vec::new();
    grid(&a, ticks, &mut out);
    let Some(p50) = s.series.first().filter(|_| n > 0) else { return out };
    wash(&a, n, mark, &mut out);
    let (p95, p99) = (s.series.get(1), s.series.get(2));
    let col = a.col(n);
    let bw = (col * 0.56).round().clamp(3., 13.);
    let y_of = |v: f64| (a.y + a.h * (1. - scale.at(v))).round();
    for i in 0..n {
        let Some(mid) = p50.values[i] else { continue };
        if reveal.column(i, n) <= 0. {
            continue;
        }
        let x = bar_x(&a, col, i, bw);
        let xc = x + (bw / 2.).floor();
        let y50 = y_of(mid);
        let top = p95.and_then(|l| l.values[i]);
        let pen = if top.is_some_and(|t| t > hot) { Pen::Warn } else { Pen::Series(p50.color.min(5)) };
        if let Some(t) = top {
            let y95 = y_of(t).min(y50);
            out.push(faded(quad(xc, y95, 1., y50 - y95, pen), 0.6));
            out.push(quad(x + 1., y95, bw - 2., 1., pen));
        }
        if let Some(v) = p99.and_then(|l| l.values[i]) {
            out.push(quad(xc - 1., y_of(v) - 1., 2., 2., Pen::Rule));
        }
        out.push(quad(x, y50 - 1., bw, 3., pen));
    }
    brackets(&a, n, mark, &mut out);
    out
}

/// The lanes' gap (px).
pub const LANE_GAP: f32 = 10.;

/// Each lane's height for `k` lanes in `h` px.
pub fn lane_h(h: f32, k: usize) -> f32 {
    ((h - LANE_GAP * (k.max(1) - 1) as f32) / k.max(1) as f32).floor()
}

/// One lane of bars a series, each on its own scale (they differ a
/// thousandfold): `pad` px for its label row, then its bars down to its
/// baseline, a 4 px tick at its top right.
pub fn plot_lanes(a: Area, s: &Stack, mark: Option<DayMark>, pad: f32, reveal: Reveal) -> Vec<Quad> {
    let n = s.days.len();
    let k = s.series.len();
    let mut out = Vec::new();
    if k == 0 {
        return out;
    }
    wash(&a, n, mark, &mut out);
    let lh = lane_h(a.h, k);
    let col = a.col(n);
    let bw = bar_w(col);
    for (j, l) in s.series.iter().enumerate() {
        let y0 = a.y + j as f32 * (lh + LANE_GAP);
        let base = y0 + lh;
        out.push(quad(a.x, base, a.w, 1., Pen::Grid));
        out.push(quad(a.x + a.w - 4., y0 + pad, 4., 1., Pen::Frame));
        let max = l.values.iter().flatten().copied().fold(0., f64::max);
        if max <= 0. {
            continue;
        }
        for (i, v) in l.values.iter().enumerate() {
            let v = v.unwrap_or(0.);
            let grown = reveal.column(i, n);
            if v <= 0. || grown <= 0. {
                continue;
            }
            let h = ((v / max) as f32 * (lh - pad - 2.) * grown).round().max(1.);
            out.push(quad(bar_x(&a, col, i, bw), base - h, bw, h, Pen::Series(l.color.min(5))));
        }
    }
    brackets(&a, n, mark, &mut out);
    out
}

/// A sample binned once ([`Density`]): a cell a bin at five steps of
/// series 0, a 2 px `ink` mark at each column's median, the y rules.
pub fn plot_density(a: Area, d: &Density, ticks: &[f32]) -> Vec<Quad> {
    let mut out = Vec::new();
    grid(&a, ticks, &mut out);
    if d.nx == 0 || d.ny == 0 || d.max == 0 {
        return out;
    }
    let (cw, ch) = (a.w / d.nx as f32, a.h / d.ny as f32);
    for j in 0..d.ny {
        for i in 0..d.nx {
            let c = d.cells[j * d.nx + i];
            if c == 0 {
                continue;
            }
            let step = (((c as f32 / d.max as f32).sqrt() * 5.).floor() as usize).min(4);
            let x = (a.x + i as f32 * cw).round() + 1.;
            let y = (a.y + a.h - (j + 1) as f32 * ch).round() + 1.;
            out.push(faded(quad(x, y, cw.round() - 1., ch.round() - 1., Pen::Series(0)), STEPS[step]));
        }
    }
    for (i, m) in d.medians.iter().enumerate() {
        if let Some(m) = m {
            out.push(quad((a.x + i as f32 * cw).round() + 1., (a.y + a.h * (1. - m)).round() - 1., cw.round() - 1., 2., Pen::Mark));
        }
    }
    out
}

fn color(ink: &Ink, q: &Quad) -> Hsla {
    let c = match q.pen {
        Pen::Series(i) => ink.series[i.min(5)],
        Pen::Grid => ink.grid,
        Pen::Rule => ink.rule,
        Pen::Hover => ink.hover,
        Pen::Locked => ink.locked,
        Pen::Focus => ink.focus,
        Pen::Frame => ink.frame,
        Pen::Warn => ink.warn,
        Pen::Mark => ink.mark,
        Pen::Err => ink.err,
    };
    if q.alpha < 1. { fade(c, q.alpha) } else { c }
}

/// A plot on `canvas()`: `quads` laid out for the area painted, each a
/// filled rectangle. Where it was painted goes to `spot` (the pointer's
/// day is read from it).
pub fn plot(quads: impl Fn(Area) -> Vec<Quad> + 'static, ink: Ink, spot: Option<Spot>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            if let Some(s) = &spot {
                s.set(Some(b));
            }
            paint_quads(window, &ink, quads(Area::of(b)));
        },
    )
    .size_full()
}

/// A plot whose columns grow (Spend, Tokens, Cache, Latency): painted
/// whole, and recorded for the beat layer (in `band`), which paints it
/// growing while Usage's effects run ([`crate::usage_fx`]).
pub fn grown(
    quads: impl Fn(Area, Reveal) -> Vec<Quad> + 'static,
    ink: Ink,
    spot: Option<Spot>,
    fx: Rc<crate::motion::Motion>,
    band: crate::usage::Band,
) -> impl IntoElement {
    let quads: Rc<dyn Fn(Area, Reveal) -> Vec<Quad>> = Rc::new(quads);
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            if let Some(s) = &spot {
                s.set(Some(b));
            }
            fx.usage.chart(band, b, window.content_mask(), quads.clone(), ink);
            paint_quads(window, &ink, quads(Area::of(b), Reveal::default()));
        },
    )
    .size_full()
}

/// `quads` painted in `ink`.
pub fn paint_quads(window: &mut Window, ink: &Ink, quads: Vec<Quad>) {
    for q in quads {
        if q.w > 0. && q.h > 0. {
            window.paint_quad(fill(Bounds::new(point(px(q.x), px(q.y)), size(px(q.w), px(q.h))), color(ink, &q)));
        }
    }
}

/// Budget's pace plot's height (px).
pub const PACE_H: f32 = 88.;

/// The month for the pace plot: a brick a day (each host's part: its
/// colour, dollars), what is spent, the projection, and against a limit,
/// the limit and the even pace.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaceIn {
    pub bricks: Vec<Vec<(usize, f64)>>,
    pub spent: f64,
    /// None: no projection drawn.
    pub projected: Option<f64>,
    pub limit: Option<(f64, f64)>,
}

/// A label on the pace plot: its text, its anchor's x and its top (local
/// px), whether it ends at the anchor (else starts there), its pen.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub ends: bool,
    pub pen: Pen,
}

/// 12 px mono's advance: which side of its mark a label fits.
const MONO_ADV: f32 = 7.3;

fn text_w(s: &str) -> f32 {
    s.chars().count() as f32 * MONO_ADV
}

/// The ruler's step: 1, 2 or 5 a power of ten, at most 8 across `top`;
/// and its minor step.
fn ruler_steps(top: f64) -> (f64, f64) {
    let mut p = 1.;
    loop {
        for m in [1., 2., 5.] {
            if top / (m * p) <= 8. {
                return (m * p, m * p / if m == 5. { 5. } else { 4. });
            }
        }
        p *= 10.;
    }
}

/// The month against its limit (port spec §2 `budget`), `w` px wide, in
/// local px: a dollar ruler, a brick a day split by host (today's at 0.6),
/// the limit's 2 px mark, the even-pace tick, a dotted run from what is
/// spent to the projection (past the limit `warn`); and their labels.
pub fn pace(w: f32, m: &PaceIn) -> (Vec<Quad>, Vec<Label>) {
    let (mut out, mut labels) = (Vec::new(), Vec::new());
    let top = m.limit.map_or(0., |l| l.0).max(m.projected.unwrap_or(0.)).max(m.spent).max(1.) * 1.035;
    let sx = |v: f64| ((v / top) as f32 * (w - 2.)).round();
    let (by, bh) = (24., 24.);
    let label = |text: String, x: f32, y: f32, ends: bool, pen: Pen| Label { text, x, y, ends, pen };
    // The limit's label first: the ruler's give way to it.
    let lim = m.limit.map(|(l, _)| {
        let (x, text) = (sx(l), format!("LIMIT {}", crate::usage::money(l)));
        let ends = x - 6. - text_w(&text) > 0.;
        (x, text_w(&text), ends, text)
    });
    let (step, minor) = ruler_steps(top);
    let mut i = 0.;
    while i * minor <= top {
        let v = i * minor;
        let major = ((v / step).round() * step - v).abs() < 1e-6;
        let x = sx(v);
        out.push(quad(x, if major { 10. } else { 14. }, 1., if major { 8. } else { 4. }, if major { Pen::Frame } else { Pen::Grid }));
        let clash =
            lim.as_ref().is_some_and(
                |(xl, lw, ends, _)| {
                    if *ends { x + 40. > xl - 12. - lw && x < xl + 6. } else { x + 40. > *xl && x < xl + 12. + lw }
                },
            );
        if major && x < w - 30. && !clash && (w > 520. || ((v / step).round() as u64).is_multiple_of(2)) {
            labels.push(label(crate::usage::money(v), x + 4., 0., false, Pen::Rule));
        }
        i += 1.;
    }
    if let Some((x, _, ends, text)) = lim.clone() {
        labels.push(label(text, if ends { x - 6. } else { x + 8. }, 0., ends, Pen::Mark));
    }
    // The track, then the bricks.
    out.push(faded(quad(0., by, w, bh, Pen::Grid), 0.3));
    let mut cum = 0.;
    let n = m.bricks.len();
    for (i, parts) in m.bricks.iter().enumerate() {
        let v: f64 = parts.iter().map(|p| p.1).sum();
        let (x0, x1) = (sx(cum), sx(cum + v));
        cum += v;
        if x1 - x0 < 1. {
            continue;
        }
        let (bw, alpha) = ((x1 - x0 - 1.).max(1.), if i + 1 == n { 0.6 } else { 1. });
        let mut y = by;
        for (k, &(c, pv)) in parts.iter().enumerate() {
            let last = k + 1 == parts.len();
            let h = if last { by + bh - y } else { ((pv / v) as f32 * bh).round() };
            if h > 0. {
                out.push(faded(quad(x0, y, bw, h - if !last && h > 2. { 1. } else { 0. }, Pen::Series(c)), alpha));
            }
            y += h;
        }
    }
    // The run to the projection (one known), the limit, the even pace,
    // the projection.
    let over = m.limit.zip(m.projected).is_some_and(|((l, _), p)| p > l);
    let xl = lim.as_ref().map_or(f32::INFINITY, |l| l.0);
    if let Some(p) = m.projected {
        let (xs, xp) = (sx(m.spent), sx(p));
        let mut x = xs + 3.;
        while x < xp - 1. {
            out.push(quad(x, by + 9., 3., 6., if over && x >= xl { Pen::Warn } else { Pen::Frame }));
            x += 6.;
        }
    }
    if let Some((_, even)) = m.limit {
        out.push(quad(xl, 8., 2., by + bh - 2., Pen::Mark));
        let (xe, text) = (sx(even), format!("EVEN PACE {}", crate::usage::money(even)));
        out.push(quad(xe, by + bh + 2., 1., 8., Pen::Frame));
        let ends = xe - 6. - text_w(&text) > 0.;
        labels.push(label(text, if ends { xe - 6. } else { xe + 6. }, by + bh + 6., ends, Pen::Rule));
    }
    let Some(p) = m.projected else { return (out, labels) };
    let (xp, pen) = (sx(p), if over { Pen::Warn } else { Pen::Frame });
    out.push(quad(xp, by - 3., 1., bh + 6., pen));
    out.push(faded(quad(xp, by + bh + 3., 1., 22., pen), 0.6));
    let text = format!("{}{}", if over { "PROJECTED " } else { "ON COURSE FOR " }, crate::usage::money(p));
    let ends = xp - 6. - text_w(&text) > 0.;
    labels.push(label(text, if ends { xp - 6. } else { xp + 6. }, by + bh + 22., ends, if over { Pen::Warn } else { Pen::Rule }));
    (out, labels)
}

/// Quads in local px, placed in `a`.
pub fn placed(qs: Vec<Quad>, a: &Area) -> Vec<Quad> {
    qs.into_iter().map(|q| Quad { x: q.x + a.x, y: q.y + a.y, ..q }).collect()
}

/// A tape's request every this many px (port spec §2 `tape`).
pub const TAPE_STEP: f32 = 4.;
/// A tape's height: its ticks, and the worker marks under its baseline.
pub const TAPE_H: f32 = 30.;

/// A live session's tape (port spec §2 `tape`): a 3 px tick a request
/// every [`TAPE_STEP`] px, the newest at the right, as tall as its share of
/// `window` (2 px at least; the whole window leaves 6 px over it for a
/// cap), `warn` under 90 % hit, a 2 px `err` cap 2 px over
/// one cut off at the output limit, a 1 px `frame` line through a
/// compaction; a worker's request a 3×4 `frame` mark under the baseline,
/// which is `line`, 7 px above the bottom. As many as fit, the newest.
pub fn plot_tape(a: Area, marks: &[crate::usage::Mark], window: u64) -> Vec<Quad> {
    let base = a.y + a.h - 7.;
    let mut out = vec![quad(a.x, base, a.w, 1., Pen::Grid)];
    let fit = (a.w / TAPE_STEP).floor().max(0.) as usize;
    let shown = &marks[marks.len().saturating_sub(fit)..];
    let full = (base - a.y - 6.).max(2.);
    let left = a.x + a.w - TAPE_STEP * shown.len() as f32;
    for (i, m) in shown.iter().enumerate() {
        let x = left + TAPE_STEP * i as f32;
        if m.compaction {
            out.push(quad(x + 1., a.y, 1., base - a.y, Pen::Frame));
        }
        if m.worker {
            out.push(quad(x, base + 2., 3., 4., Pen::Frame));
            continue;
        }
        let share = m.context as f32 / window.max(1) as f32;
        let h = (full * share).round().clamp(2., full);
        out.push(quad(x, base - h, 3., h, if m.cold { Pen::Warn } else { Pen::Series(0) }));
        if m.cut {
            out.push(quad(x, base - h - 4., 3., 2., Pen::Err));
        }
    }
    out
}

/// A cache line's ticks (port spec §2 `expiry_ticks`): 30 across with a
/// 1 px gap, each `(w - 29) / 30` px (2 at least) and the area's height;
/// the first `lit` (what is left) `s1`, `warn` under a minute (`hot`), the
/// rest `line` at 0.7.
pub fn plot_expiry(a: Area, lit: Option<usize>, hot: bool) -> Vec<Quad> {
    const N: usize = crate::usage_live::TICKS;
    let tw = ((a.w - (N - 1) as f32) / N as f32).floor().max(2.);
    let lit = lit.unwrap_or(0).min(N);
    (0..N)
        .map(|i| {
            let x = a.x + (tw + 1.) * i as f32;
            if i < lit {
                quad(x, a.y, tw, a.h, if hot { Pen::Warn } else { Pen::Series(0) })
            } else {
                faded(quad(x, a.y, tw, a.h, Pen::Grid), 0.7)
            }
        })
        .collect()
}

/// [`grown`] of [`plot_bars`].
#[allow(clippy::too_many_arguments)]
pub fn bars(
    s: Arc<Stack>,
    ink: Ink,
    sc: BarScale,
    mark: Option<DayMark>,
    request_ix: Option<usize>,
    spot: Spot,
    fx: Rc<crate::motion::Motion>,
    band: crate::usage::Band,
) -> impl IntoElement {
    grown(move |a, r| plot_bars(a, &s, &sc, mark, request_ix, r), ink, Some(spot), fx, band)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        Area, BarScale, DayMark, Gate, Grow, LANE_GAP, Pen, Quad, Reveal, STEPS, Scale, bar_w, day_box, fade, heat, lane_h, plot_bars,
        plot_density, plot_expiry, plot_lanes, plot_miss, plot_tape, plot_whisk, settle, write_inv,
    };
    use crate::usage::{Density, Line, Mark, Stack};

    /// A tape (port spec §2 `tape`): the newest request at the right edge,
    /// a tick every 4 px, as tall as its share of the window over the
    /// baseline (7 px above the bottom), 2 px at least; a cold one `warn`,
    /// a cut one capped in `err`, a compaction's frame line the plot's
    /// height above the baseline; a worker's a 3×4 mark under it. Only the
    /// newest that fit; every quad on whole pixels.
    #[test]
    fn a_tape_is_a_tick_a_request() {
        let a = Area { x: 100., y: 50., w: 40., h: 30. };
        let base = 50. + 30. - 7.;
        let m = |context| Mark { context, ..Mark::default() };
        let marks = [
            m(1000),
            Mark { cold: true, ..m(500) },
            Mark { cut: true, ..m(23_000) },
            Mark { worker: true, ..m(9) },
            Mark { compaction: true, ..m(0) },
        ];
        let q = plot_tape(a, &marks, 23_000);
        let pen = |x: f32, p: Pen| q.iter().filter(|q| q.x == x && q.pen == p).copied().collect::<Vec<_>>();
        assert!(q.iter().any(|q| (q.x, q.y, q.w, q.h, q.pen) == (100., base, 40., 1., Pen::Grid)), "the baseline");
        // Five requests, the last at the right: x = 100 + 40 - 5·4 + i·4.
        let x = |i: usize| 120. + 4. * i as f32;
        // The tallest leaves 6 px over it for a cap.
        let full = base - 50. - 6.;
        assert_eq!(
            pen(x(0), Pen::Series(0)).iter().map(|q| (q.y, q.w, q.h)).collect::<Vec<_>>(),
            [(base - 2., 3., 2.)],
            "1k of 23k: 2 px at least"
        );
        assert_eq!(pen(x(1), Pen::Warn).len(), 1, "cold: warn");
        assert!(pen(x(1), Pen::Series(0)).is_empty());
        let tall = pen(x(2), Pen::Series(0));
        assert_eq!((tall[0].y, tall[0].h), (base - full, full), "the whole window");
        assert_eq!(pen(x(2), Pen::Err).iter().map(|q| (q.y, q.w, q.h)).collect::<Vec<_>>(), [(base - full - 4., 3., 2.)], "its cap");
        assert_eq!(pen(x(3), Pen::Frame).iter().map(|q| (q.y, q.w, q.h)).collect::<Vec<_>>(), [(base + 2., 3., 4.)], "a worker's: under");
        assert!(pen(x(3), Pen::Series(0)).is_empty(), "no tick of its own");
        assert_eq!(pen(x(4) + 1., Pen::Frame).iter().map(|q| (q.y, q.w, q.h)).collect::<Vec<_>>(), [(50., 1., base - 50.)], "a compaction");
        assert!(q.iter().all(|q| q.x.fract() == 0. && q.y.fract() == 0. && q.w.fract() == 0. && q.h.fract() == 0.));
        // Twenty fit in 80 px: the newest twenty.
        let many: Vec<Mark> = (0..30).map(|i| m(1000 * i)).collect();
        let q = plot_tape(Area { w: 80., ..a }, &many, 30_000);
        let ticks: Vec<&Quad> = q.iter().filter(|q| q.pen == Pen::Series(0)).collect();
        assert_eq!((ticks.len(), ticks[0].x, ticks[19].x), (20, 100., 176.));
        assert!(ticks[19].h > ticks[0].h, "the newest, the tallest");
        // The 11th to the 30th: 10k and 29k of 30k, of 17 px.
        assert_eq!((ticks[0].h, ticks[19].h), (6., 16.), "the newest twenty, not the oldest");
        assert!(plot_tape(a, &[], 1).iter().all(|q| q.pen == Pen::Grid), "none: the baseline alone");
    }

    /// A cache line's ticks (port spec §2 `expiry_ticks`): 30 at 2 px with
    /// 1 px gaps in 89 px; what is left lit in `s1`, under a minute `warn`,
    /// the rest `line` at 0.7; no countdown: none lit.
    #[test]
    fn a_cache_line_is_thirty_ticks() {
        let a = Area { x: 7., y: 3., w: 89., h: 8. };
        let q = plot_expiry(a, Some(27), false);
        assert_eq!(q.len(), 30);
        assert_eq!(q.iter().map(|q| q.x).collect::<Vec<_>>(), (0..30).map(|i| 7. + 3. * i as f32).collect::<Vec<_>>());
        assert!(q.iter().all(|q| (q.y, q.w, q.h) == (3., 2., 8.)));
        assert!(
            q[..27].iter().all(|q| (q.pen, q.alpha) == (Pen::Series(0), 1.))
                && q[27..].iter().all(|q| (q.pen, q.alpha) == (Pen::Grid, 0.7))
        );
        assert!(plot_expiry(a, Some(5), true)[..5].iter().all(|q| q.pen == Pen::Warn), "under a minute");
        assert!(plot_expiry(a, None, false).iter().all(|q| q.pen == Pen::Grid), "no countdown");
        assert!(plot_expiry(a, Some(40), false).iter().all(|q| q.pen == Pen::Series(0)), "never past the 30");
        assert_eq!(plot_expiry(Area { w: 20., ..a }, Some(1), false)[1].x, 7. + 3., "2 px at least");
    }

    const A: Area = Area { x: 10., y: 20., w: 300., h: 120. };

    /// `s` on its own max, `ticks` its rules, no rule across.
    fn sc(s: &Stack, ticks: &[f32]) -> BarScale {
        BarScale { top: s.max, ticks: ticks.to_vec(), rule: None }
    }

    fn stack(series: Vec<Vec<Option<f64>>>) -> Stack {
        let n = series.first().map_or(0, Vec::len);
        let days: Vec<String> = (0..n).map(|i| format!("2026-11-{:02}", i + 1)).collect();
        let series: Vec<Line> = series
            .into_iter()
            .enumerate()
            .map(|(c, values)| Line { key: format!("s{c}"), color: c, total: values.iter().flatten().sum(), values, label: String::new() })
            .collect();
        let max = (0..n).map(|i| series.iter().map(|l| l.values[i].unwrap_or(0.)).sum::<f64>()).fold(0., f64::max);
        Stack { days: days.into(), series, max }
    }

    fn whole(qs: &[Quad]) {
        for q in qs {
            assert!([q.x, q.y, q.w, q.h].iter().all(|v| v.fract() == 0.), "on whole pixels: {q:?}");
        }
    }

    fn of(qs: &[Quad], pen: Pen) -> Vec<Quad> {
        qs.iter().filter(|q| q.pen == pen).copied().collect()
    }

    #[test]
    fn scales_clamp_and_log() {
        assert_eq!(Scale::Linear(50., 100.).at(75.), 0.5);
        assert_eq!(Scale::Linear(50., 100.).at(10.), 0.);
        assert_eq!(Scale::Linear(1., 1.).at(5.), 0.);
        let l = Scale::Log(1f64.ln(), 100f64.ln());
        assert!((l.at(10.) - 0.5).abs() < 1e-6);
        assert_eq!(l.at(0.), 0.);
    }

    /// Bars are `round(col × 0.56)`, 1 to 14 px, centred in their day.
    #[test]
    fn a_bar_is_a_rounded_share_of_its_column() {
        assert_eq!((bar_w(0.5), bar_w(10.), bar_w(30.), bar_w(100.)), (1., 6., 14., 14.));
        let s = stack(vec![vec![Some(1.), Some(2.), None, Some(4.)]]);
        let qs = plot_bars(A, &s, &sc(&s, &[0.5]), None, None, Reveal::default());
        whole(&qs);
        let b = of(&qs, Pen::Series(0));
        assert_eq!(b.len(), 3, "a bar a day with spend");
        // Columns of 75 px: bars 14 wide, centred.
        assert_eq!(b.iter().map(|q| (q.x, q.w)).collect::<Vec<_>>(), [(41., 14.), (116., 14.), (266., 14.)]);
        // The tallest reaches the top; heights scale.
        assert_eq!(b[2].y + b[2].h, A.y + A.h);
        assert_eq!(b[2].y - 1., A.y, "the 1 px seam under the top");
        assert_eq!(b[0].h + 1., 30.);
        assert_eq!(of(&qs, Pen::Grid).len(), 2, "the tick's rule and the baseline");
    }

    /// Stacked parts with a seam; the request-level rule is dots of quads.
    #[test]
    fn stacks_seam_and_the_request_rule_is_dotted() {
        let s = stack(vec![vec![Some(3.), Some(1.)], vec![Some(1.), Some(0.)]]);
        let qs = plot_bars(A, &s, &sc(&s, &[]), Some(DayMark { ix: 1, locked: false, land: 1. }), Some(1), Reveal::default());
        whole(&qs);
        let (a, b) = (of(&qs, Pen::Series(0))[0], of(&qs, Pen::Series(1))[0]);
        assert_eq!(a.y + a.h, A.y + A.h, "the first series sits on the baseline");
        assert!(b.y + b.h < a.y + 1., "the second stacks on it");
        let dots = of(&qs, Pen::Rule);
        assert_eq!(dots.len(), 24, "a 2 px dot every 5 px down 120 px");
        assert!(dots.iter().all(|d| d.x == 160. && d.w == 1. && d.h == 2.));
        let wash = of(&qs, Pen::Hover);
        assert_eq!(
            wash.iter().map(|q| (q.x, q.y, q.w, q.h)).collect::<Vec<_>>(),
            [(158., 17., 154., 127.)],
            "the pointer's day: its column and 2 px either side, 3 px above the plot to 4 below"
        );
    }

    /// The hit rate hangs from 100 %: a bar a day as long as what missed;
    /// over 5 % a miss is `warn`; legacy days in `frame`; release ticks.
    #[test]
    fn misses_hang_from_the_top() {
        let s = stack(vec![vec![Some(100.), Some(98.), Some(90.), None, Some(99.)]]);
        let scale = Scale::Linear(80., 100.);
        let qs = plot_miss(A, &s, scale, &[0.5], Some(1), &[2], None, Reveal::default());
        whole(&qs);
        let bars: Vec<Quad> = qs.iter().filter(|q| matches!(q.pen, Pen::Series(_) | Pen::Warn)).copied().collect();
        assert!(bars.iter().all(|q| q.y == A.y + 1.), "every bar starts under the 100 % rule: {bars:?}");
        let warn = of(&qs, Pen::Warn);
        assert_eq!(warn.len(), 1, "only the 90 % day missed more than 5 %");
        assert_eq!(warn[0].h, 60., "10 % of a 20 % scale is half of 120 px");
        let ok = of(&qs, Pen::Series(0));
        assert_eq!(ok.iter().map(|q| q.h).collect::<Vec<_>>(), [12., 6.], "98 % and 99 %, as long as they missed");
        // The legacy day (index 0, 100 %) still shows: 1 px in `frame`.
        let frame = of(&qs, Pen::Frame);
        assert!(frame.iter().any(|q| (q.x, q.y, q.w, q.h) == (33., 21., 14., 1.)), "{frame:?}");
        assert!(frame.iter().any(|q| q.w == 1. && q.h == A.h && q.x == 160.), "the release tick, full height, mid-column");
        assert!(frame.iter().any(|q| q.y == A.y && q.w == A.w && q.h == 1.), "the 100 % rule");
    }

    /// Percentiles: a block at p50, a stem and cap at p95, a point at p99;
    /// a day over `hot` is `warn`, whole.
    #[test]
    fn whiskers_mark_three_percentiles() {
        let s = stack(vec![vec![Some(1_000.), Some(1_000.)], vec![Some(4_000.), Some(9_000.)], vec![Some(6_000.), None]]);
        let scale = Scale::Log(100f64.ln(), 10_000f64.ln());
        let qs = plot_whisk(A, &s, scale, &[], 8_000., None, Reveal::default());
        whole(&qs);
        let cool = of(&qs, Pen::Series(0));
        // Day 0: stem (0.6), cap, block.
        assert_eq!(cool.len(), 3, "{cool:?}");
        let (stem, cap, block) = (cool[0], cool[1], cool[2]);
        assert_eq!((stem.w, stem.alpha), (1., 0.6));
        assert_eq!(block.h, 3.);
        let y50 = (A.y + A.h * 0.5).round();
        assert_eq!(block.y, y50 - 1., "the block is centred on p50");
        assert_eq!(stem.y + stem.h, y50, "the stem runs from p95 down to p50");
        assert_eq!(cap.y, stem.y, "the cap sits on p95");
        assert_eq!(cap.w, block.w - 2.);
        assert_eq!(of(&qs, Pen::Rule).len(), 1, "one p99 point (day 1 has none)");
        assert_eq!(of(&qs, Pen::Warn).len(), 3, "day 1's p95 is over the hot line: all its marks warn");
    }

    /// Each lane has its own scale: its tallest day fills it, whatever the
    /// other lanes hold.
    #[test]
    fn lanes_scale_alone() {
        let s = stack(vec![vec![Some(1e9), Some(5e8)], vec![Some(10.), Some(20.)], vec![None, Some(0.)]]);
        let qs = plot_lanes(A, &s, None, 9., Reveal::default());
        whole(&qs);
        let lh = lane_h(A.h, 3);
        assert_eq!(lh, 33.);
        let (a, b) = (of(&qs, Pen::Series(0)), of(&qs, Pen::Series(1)));
        assert_eq!(a.iter().map(|q| q.h).collect::<Vec<_>>(), [22., 11.], "1e9 fills its lane (under its label, less 2 px); 5e8 half");
        assert_eq!(b.iter().map(|q| q.h).collect::<Vec<_>>(), [11., 22.], "20 fills its own");
        assert_eq!(b[0].y + b[0].h, A.y + lh + LANE_GAP + lh, "on lane 2's baseline");
        assert!(of(&qs, Pen::Series(2)).is_empty(), "an empty lane draws its baseline only");
        assert_eq!(of(&qs, Pen::Grid).len(), 3);
    }

    /// Density: cells at the five steps, the median of a column with four
    /// or more points as a 2 px mark.
    #[test]
    fn density_cells_step_and_medians_mark() {
        let d = Density::bin(&[(0.05, 0.1), (0.05, 0.1), (0.05, 0.1), (0.05, 0.9), (0.95, 0.5)], 2, 4);
        assert_eq!((d.nx, d.ny, d.max), (2, 4, 3));
        assert_eq!(d.cells, vec![3, 0, 0, 0, 0, 1, 1, 0]);
        assert_eq!(d.medians, vec![Some(0.1), None], "a column of fewer than four points has none");
        let qs = plot_density(A, &d, &[]);
        whole(&qs);
        let cells = of(&qs, Pen::Series(0));
        assert_eq!(cells.len(), 3);
        assert_eq!(cells.iter().map(|q| q.alpha).collect::<Vec<_>>(), [1., STEPS[2], STEPS[2]], "sqrt(1/3)·5 → step 2");
        assert_eq!(cells[0].w, 149., "a cell a bin, a 1 px gap");
        let m = of(&qs, Pen::Mark);
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].h, m[0].y), (2., (A.y + A.h * 0.9).round() - 1.));
    }

    /// The reveal grows the bars, never their geometry's grid.
    #[test]
    fn the_reveal_starts_from_nothing() {
        let s = stack(vec![vec![Some(1.); 4]]);
        let t = Instant::now();
        let grow = Grow { now: t, gate: Gate::Across { t0: t, d: Duration::from_millis(340) } };
        let qs = plot_bars(A, &s, &sc(&s, &[]), None, None, Reveal { grow: Some(grow) });
        assert!(of(&qs, Pen::Series(0)).is_empty(), "at its start nothing has grown");
        assert_eq!(of(&qs, Pen::Grid).len(), 1, "the baseline is there at once");
    }

    /// Across (another range, NOTES #3): a column's gate is its centre's
    /// share of 340 ms; from it the column chases its height, τ 85 ms,
    /// whole once 99.5 % there (τ · ln 200, 450 ms).
    #[test]
    fn a_column_chases_from_its_gate() {
        let t = Instant::now();
        let ms = |m: u64| Duration::from_millis(m);
        let at = |now: Instant| Reveal { grow: Some(Grow { now, gate: Gate::Across { t0: t, d: ms(340) } }) };
        // Column 1 of 4: its centre at 3/8, its gate 127.5 ms in.
        assert_eq!(at(t + ms(127)).column(1, 4), 0., "before its gate");
        let k = at(t + Duration::from_micros(127_500 + 85_000)).column(1, 4);
        assert!((k - (1. - (-1f32).exp())).abs() < 1e-3, "one τ after its gate: 1 − 1/e ({k})");
        assert_eq!(at(t + ms(128 + 451)).column(1, 4), 1., "whole by τ · ln 200");
        assert!((settle().as_secs_f32() - 0.085 * 200f32.ln()).abs() < 1e-4);
        assert_eq!(at(t).done_at(), Some(t + ms(340) + settle()), "done when the last column is");
        assert_eq!(Reveal::default().column(3, 4), 1., "no reveal: whole");
        assert_eq!(Reveal::default().done_at(), None);
    }

    /// The sweep (NOTES #1): the front crosses the band on WRITE; a chart
    /// from `x0` to `x0 + xw` of the band is reached as the front gets there.
    #[test]
    fn the_sweep_reaches_a_column_with_the_front() {
        let t = Instant::now();
        let d = Duration::from_millis(440);
        let g = Gate::Sweep { t0: t, d, x0: 0.25, xw: 0.5 };
        // The chart's middle is the band's middle: the front reaches it when
        // WRITE says it is halfway.
        let half = g.at(0.5).duration_since(t).as_secs_f32() / d.as_secs_f32();
        assert!((crate::motion::ease::WRITE.sample(half) - 0.5).abs() < 1e-3, "at half the band: {half}");
        assert_eq!(g.at(0.), t + d.mul_f32(write_inv(0.25)), "its left edge at a quarter of the band");
        assert!(g.at(1.) <= t + d, "within the band's sweep");
        for y in [0.1f32, 0.5, 0.9] {
            assert!((crate::motion::ease::WRITE.sample(write_inv(y)) - y).abs() < 1e-4, "WRITE's inverse at {y}");
        }
    }

    /// No paths: every chart is quads (port spec §5 step 1). The Usage
    /// view's files name no path call.
    /// The marked day (port spec §2 `day_lock`): a wash over its box (the
    /// column and 2 px either side, 9 px at least, 3 px above the plot to 4
    /// below), then four corner brackets, 6 px arms 2 px thick just outside
    /// it; `focus` and a deeper wash locked, `frame` and the light one the
    /// pointer's. Landing, the brackets start 5 px out.
    #[test]
    fn a_marked_day_is_a_wash_and_four_brackets() {
        let s = stack(vec![vec![Some(1.), Some(2.), Some(3.), Some(4.)]]);
        let locked = DayMark { ix: 1, locked: true, land: 1. };
        let qs = plot_bars(A, &s, &sc(&s, &[]), Some(locked), None, Reveal::default());
        whole(&qs);
        let (x, w, y, h) = day_box(&A, 4, 1);
        let col = A.w / 4.;
        let bw = (col.round() + 4.).max(9.);
        assert_eq!((x, w, y, h), ((A.x + col + col / 2. - bw / 2.).round(), bw, A.y - 3., A.h + 7.));
        assert_eq!(of(&qs, Pen::Locked).iter().map(|q| (q.x, q.y, q.w, q.h)).collect::<Vec<_>>(), [(x, y, w, h)]);
        let arms = of(&qs, Pen::Focus);
        assert_eq!(arms.len(), 8, "four corners, two arms each");
        assert!(arms.iter().all(|q| (q.w, q.h) == (6., 2.) || (q.w, q.h) == (2., 6.)));
        let (l, r, t, b) = (x - 2., x + w + 2., y - 2., y + h + 2.);
        assert_eq!(arms.iter().map(|q| q.x).fold(f32::MAX, f32::min), l);
        assert_eq!(arms.iter().map(|q| q.x + q.w).fold(0., f32::max), r);
        assert_eq!(arms.iter().map(|q| q.y).fold(f32::MAX, f32::min), t);
        assert_eq!(arms.iter().map(|q| q.y + q.h).fold(0., f32::max), b);
        // The wash under the bars, the brackets over them.
        let at = |p: Pen| qs.iter().position(|q| q.pen == p).unwrap();
        assert!(at(Pen::Locked) < at(Pen::Series(0)) && at(Pen::Series(0)) < at(Pen::Focus));
        // The pointer's day: the light wash, `frame` brackets.
        let qs = plot_bars(A, &s, &sc(&s, &[]), Some(DayMark { locked: false, ..locked }), None, Reveal::default());
        assert_eq!((of(&qs, Pen::Hover).len(), of(&qs, Pen::Frame).len(), of(&qs, Pen::Focus).len()), (1, 8, 0));
        // Landing: 5 px out at its start.
        let qs = plot_bars(A, &s, &sc(&s, &[]), Some(DayMark { land: 0., ..locked }), None, Reveal::default());
        let arms = of(&qs, Pen::Focus);
        assert_eq!(arms.iter().map(|q| q.x).fold(f32::MAX, f32::min), l - 5.);
        assert_eq!(arms.iter().map(|q| q.y + q.h).fold(0., f32::max), b + 5.);
        // A day off this plot: nothing.
        let qs = plot_bars(A, &s, &sc(&s, &[]), Some(DayMark { ix: 9, ..locked }), None, Reveal::default());
        assert!(of(&qs, Pen::Locked).is_empty() && of(&qs, Pen::Focus).is_empty());
    }

    /// Every day plot marks a day in the same box: on one day axis and the
    /// same gutters, a locked day is one line down the page.
    #[test]
    fn every_plot_marks_the_same_box() {
        let s = stack(vec![vec![Some(90.), Some(95.), None, Some(99.)], vec![Some(120.), Some(140.), None, Some(160.)]]);
        let m = Some(DayMark { ix: 3, locked: true, land: 1. });
        let scale = Scale::Log(1f64.ln(), 1000f64.ln());
        let boxes: Vec<Vec<Quad>> = vec![
            plot_bars(A, &s, &sc(&s, &[]), m, None, Reveal::default()),
            plot_miss(A, &s, Scale::Linear(50., 100.), &[], None, &[], m, Reveal::default()),
            plot_whisk(A, &s, scale, &[], f64::INFINITY, m, Reveal::default()),
            plot_lanes(A, &s, m, 9., Reveal::default()),
        ]
        .into_iter()
        .map(|qs| of(&qs, Pen::Locked).into_iter().chain(of(&qs, Pen::Focus)).collect())
        .collect();
        for b in &boxes[1..] {
            assert_eq!(b, &boxes[0]);
        }
        assert_eq!(boxes[0].len(), 9);
    }

    /// A mark on a stack with no bar to draw (B1-10): all 0, all unknown,
    /// or no series on another source's days; the same wash and brackets
    /// as over bars.
    #[test]
    fn a_mark_needs_no_bars() {
        let m = Some(DayMark { ix: 1, locked: true, land: 1. });
        let marks = |s: &Stack| {
            let qs = plot_bars(A, s, &sc(s, &[]), m, None, Reveal::default());
            [of(&qs, Pen::Locked), of(&qs, Pen::Focus)]
        };
        let want = marks(&stack(vec![vec![Some(1.), Some(2.), Some(3.)]]));
        assert_eq!((want[0].len(), want[1].len()), (1, 8));
        let none = Stack { days: stack(vec![vec![None; 3]]).days, series: Vec::new(), max: 0. };
        for (what, s) in [("all 0", stack(vec![vec![Some(0.); 3]])), ("all unknown", stack(vec![vec![None; 3]])), ("no series", none)] {
            assert_eq!(marks(&s), want, "{what}");
        }
    }

    /// Spend's allowance rule (port spec §2 `spend`): 1 px across the plot
    /// at its height on the scale, `warn` at 0.75; the bars on the same
    /// scale's top; none without one.
    #[test]
    fn the_allowance_is_ruled_across() {
        let s = stack(vec![vec![Some(1.), Some(2.)]]);
        let qs = plot_bars(A, &s, &BarScale { top: 4., ticks: Vec::new(), rule: Some(0.25) }, None, None, Reveal::default());
        let rule = of(&qs, Pen::Warn);
        assert_eq!(rule.len(), 1, "{qs:?}");
        let q = rule[0];
        assert_eq!((q.x, q.y, q.w, q.h, q.alpha), (A.x, (A.y + A.h * 0.75).round(), A.w, 1., 0.75));
        let bars = of(&qs, Pen::Series(0));
        assert_eq!(bars.iter().map(|b| b.h + 1.).collect::<Vec<_>>(), [30., 60.], "a quarter and half the plot, seam and all");
        let qs = plot_bars(A, &s, &sc(&s, &[]), None, None, Reveal::default());
        assert!(of(&qs, Pen::Warn).is_empty(), "no rule");
    }

    /// The pace plot with no projection known (B1-01, B1-05): the bricks,
    /// the limit and the even pace, and no run, mark or label to a month's
    /// end.
    #[test]
    fn no_projection_is_drawn_unknown() {
        let m =
            |projected| super::PaceIn { bricks: vec![vec![(0, 40.)], vec![(1, 60.)]], spent: 100., projected, limit: Some((300., 80.)) };
        let (qs, labels) = super::pace(600., &m(Some(250.)));
        let said = |l: &[super::Label]| l.iter().any(|l| l.text.starts_with("ON COURSE FOR") || l.text.starts_with("PROJECTED"));
        assert!(said(&labels) && !of(&qs, Pen::Frame).is_empty());
        let (none, labels) = super::pace(600., &m(None));
        assert!(!said(&labels), "{labels:?}");
        assert!(labels.iter().any(|l| l.text.starts_with("LIMIT")) && labels.iter().any(|l| l.text.starts_with("EVEN PACE")));
        let runs = |qs: &[Quad]| qs.iter().filter(|q| (q.w, q.h) == (3., 6.)).count();
        assert!(runs(&qs) > 0 && runs(&none) == 0, "no run to it");
        assert_eq!(of(&none, Pen::Series(0)).len() + of(&none, Pen::Series(1)).len(), 2, "the bricks");
    }

    #[test]
    fn no_paths_in_usage() {
        let (path, builder) = (concat!("paint", "_path"), concat!("Path", "Builder"));
        for (name, src) in [("chart.rs", include_str!("chart.rs")), ("usage_view.rs", include_str!("usage_view.rs"))] {
            assert!(!src.contains(path) && !src.contains(builder), "{name} paints a path");
        }
    }

    #[test]
    fn heat_steps_are_the_five() {
        let (e, f) = (gpui_kit::black(), gpui_kit::white());
        assert_eq!(heat(e, f, 1), fade(f, 0.16));
        assert_eq!(heat(e, f, 5), fade(f, 1.));
        assert_eq!(heat(e, f, 9), fade(f, 1.));
        assert_eq!(heat(e, f, 0), fade(e, 0.5));
    }
}
