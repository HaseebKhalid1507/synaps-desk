//! The context meter (context-meter `NOTES.md`, Take 3, Grid, Haseeb
//! 12-04): a hundred square cells, twenty columns of five, each 1 % of
//! the model's window, filled bottom to top then left to right, lit in its
//! part's colour (the breakdown is the meter).
//!
//! **Honesty.** How many cells are lit is the measured number
//! (`Stats::context`, the last model call's prompt as its own `Usage`
//! said it: `clamp(round(ratio × 100), 1, 100)` over 0); whose they are is
//! the estimate (`contents::breakdown`, dealt by largest remainder in
//! [`Part`]'s order, so the lit count never changes with the split). **A
//! lit cell is measured; an outlined cell is an estimate**: after a
//! compaction (the context not measured) the history's estimate is
//! outlined cells, and an ink outline marks the cell the level reached
//! before it, until a call measures the context again. 75 % ([`HOT`]) is
//! the one marker: the red rail under the last five columns. No window
//! size: no cell lit, no numerals.
//!
//! **Two levels** (Haseeb 12-04, 03:40, as the dial's): full for the whole
//! turn, tool runs and pauses included; the turn done, the lit colours one
//! step down (`mix(ground, c, 0.6)`), no soft tile. They step with the
//! section's draw; nothing fades. A lit colour under 1.6:1 against an
//! unlit cell is stepped toward ink a tenth at a time until it is over.
//!
//! **Motion** (decoration, never a level the context did not have): a
//! call's end prints the new cells in order, each from ink to its colour;
//! crossing 75 % flashes the rail once; a compaction drains the grid from
//! the top down, last column first, then prints the estimate's outlines.
//! A run of cells, lit or outlined, is 30 ms a cell, closer past 14 (all
//! under way by [`RUN`]); a drain is out by [`DRAIN`], before the outlines.
//! The section's frame holds what stays put; the beat layer paints only
//! what moves, for at most [`Move::dur`] (under 1.4 s) after the context
//! changed: it never wakes while a call streams with no change, at rest or
//! between turns. At its end (and after, and still) it paints where the
//! meter went and nothing else, so the frame under it needs no new draw.
//! Reduced motion / Off: no layer, the section draws it all.
//! Quads and sprites only (the soft tile is the dial's [`GLOW`] tile,
//! tinted), never a path; square, no radius.

use std::time::{Duration, Instant};

use gpui_kit::{ContentMask, Hsla, Pixels, Point};

use crate::contents::{Breakdown, Part};
use crate::dial::{GLOW, GLOW_TILE, contrast};
use crate::forms::alpha;
use crate::motion::mix;
use crate::spinner::{Pen, Place};
use crate::theme::Palette;

/// The cells: 20 columns of 5.
pub(crate) const N: usize = 100;
/// The share the context turns red at, and the rail's first cell (a
/// column's edge: the last five columns).
pub(crate) const HOT: f64 = crate::rail_stats::HOT;
pub(crate) const HOT0: usize = 75;
/// A lit colour's floor against an unlit cell.
const FLOOR: f32 = 1.6;
/// A printing cell's ink, fading (the self-test tick's): its time constant.
const FLASH: f64 = 0.16;
/// The drain's head over the unlit colour: `motion.rs`'s four opaque steps.
const SWEEP: [f32; 4] = crate::motion::SWEEP_LEVELS;

/// The meter's box, `w` px wide: its pitch (`floor((w + 2) / 20)`, gap 2),
/// the cells' span and its height (`5 × pitch + 26`: the cells, the rail,
/// the ticks and the numerals).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grid {
    pub(crate) pitch: f32,
    pub(crate) span: f32,
    pub(crate) h: f32,
}

impl Grid {
    pub(crate) fn of(w: f32) -> Grid {
        let p = ((w + 2.) / 20.).floor();
        Grid { pitch: p, span: 20. * p - 2., h: 5. * p + 26. }
    }

    /// Cell `j`'s square: its left, its top and its side.
    pub(crate) fn cell(&self, j: usize) -> (f32, f32, f32) {
        let p = self.pitch;
        ((j / 5) as f32 * p, (4 - j % 5) as f32 * p, p - 2.)
    }

    /// The rail under the last five columns: its left, top and width.
    pub(crate) fn rail(&self) -> (f32, f32, f32) {
        let x = self.cell(HOT0).0;
        (x, 5. * self.pitch + 1., self.span - x)
    }

    /// The ticks' top (0, ¼, ½, ¾, the window), under the rail.
    pub(crate) fn tick_y(&self) -> f32 {
        5. * self.pitch + 5.
    }

    /// The numerals' line (its middle).
    pub(crate) fn label_y(&self) -> f32 {
        5. * self.pitch + 18.
    }

    /// Fraction `f` of the span.
    pub(crate) fn x(&self, f: f32) -> f32 {
        f * self.span
    }
}

/// How many cells a share lights: none at 0 (or nothing), one at the
/// least, the whole grid past the window.
pub(crate) fn cells(share: f64) -> usize {
    if share > 0. { ((share * N as f64).round() as usize).clamp(1, N) } else { 0 }
}

/// `n` cells dealt to `rows` (in [`Part`]'s order) by largest remainder:
/// each cell's part, in order. Ties go to the earlier part.
pub(crate) fn deal(rows: &[(Part, u64)], n: usize) -> Vec<Part> {
    let sum: u64 = rows.iter().map(|r| r.1).sum();
    if sum == 0 || n == 0 {
        return Vec::new();
    }
    let raw: Vec<f64> = rows.iter().map(|r| r.1 as f64 / sum as f64 * n as f64).collect();
    let mut k: Vec<usize> = raw.iter().map(|r| r.floor() as usize).collect();
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|a, b| (raw[*b] - raw[*b].floor()).total_cmp(&(raw[*a] - raw[*a].floor())).then(a.cmp(b)));
    let left = n - k.iter().sum::<usize>();
    for i in order.into_iter().take(left) {
        k[i] += 1;
    }
    rows.iter().zip(k).flat_map(|(r, c)| std::iter::repeat_n(r.0, c)).collect()
}

/// What the meter shows: the cells lit (measured) or outlined (the
/// estimate), each one's part, past 75 %, and the cell the level reached
/// before a compaction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fill {
    pub(crate) lit: usize,
    pub(crate) est: usize,
    who: [u8; N],
    pub(crate) hot: bool,
    pub(crate) stood: Option<usize>,
}

impl Default for Fill {
    fn default() -> Fill {
        Fill { lit: 0, est: 0, who: [0; N], hot: false, stood: None }
    }
}

/// [`Part`]'s order: a part's place in [`Look::part`].
const PARTS: [Part; 9] = [
    Part::System,
    Part::Rest,
    Part::Compaction,
    Part::User,
    Part::Assistant,
    Part::Thinking,
    Part::ToolCalls,
    Part::ToolResults,
    Part::Images,
];

impl Fill {
    /// The context `context` (measured) of `window`, its parts `b`, the
    /// last measured `before` a compaction.
    pub(crate) fn of(context: Option<u64>, window: Option<u64>, b: &Breakdown, before: Option<u64>) -> Fill {
        let Some(win) = window.filter(|w| *w > 0) else { return Fill::default() };
        let share = |t: u64| t as f64 / win as f64;
        let n = cells(share(context.unwrap_or(b.sum)));
        let rows: Vec<(Part, u64)> = b.rows.iter().map(|r| (r.part, r.tokens)).collect();
        let mut who = [0; N];
        for (j, part) in deal(&rows, n).into_iter().enumerate() {
            who[j] = PARTS.iter().position(|p| *p == part).unwrap_or(0) as u8;
        }
        Fill {
            lit: if context.is_some() { n } else { 0 },
            est: if context.is_some() { 0 } else { n },
            who,
            hot: context.is_some_and(|c| share(c) >= HOT),
            stood: before.filter(|_| context.is_none()).map(|b| cells(share(b))).filter(|n| *n > 0),
        }
    }

    /// Tests: cell `j`'s part.
    #[cfg(test)]
    pub(crate) fn part(&self, j: usize) -> Part {
        PARTS[usize::from(self.who[j.min(N - 1)])]
    }
}

/// A run of cells, lit or outlined: all under way by this.
pub(crate) const RUN: f64 = 0.42;
/// A drain: its last cell's four steps done by this.
pub(crate) const DRAIN: f64 = 0.5;

/// A run of `n` cells' spacing: 30 ms, closer if `n` would take longer
/// than [`RUN`].
fn spacing(n: usize) -> f64 {
    0.03f64.min(RUN / n.max(1) as f64)
}

/// What moves when the meter goes from `a` to `b`, and how long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Move {
    pub(crate) kind: Kind,
    /// Past 75 % now, not before: the rail's flash, once.
    pub(crate) crossed: bool,
    pub(crate) dur: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    /// The cells from `from` to the new count light in order, `step`
    /// apart, each from ink to its colour.
    Print { from: usize, step: f64 },
    /// The lit cells go out from the last down to the first, `step` apart,
    /// the head ink (out by [`DRAIN`]); at [`EST_AT`] the estimate's
    /// outlines print, `out` apart.
    Drain { step: f64, out: f64 },
}

/// A drain's outlines print from this far in.
pub(crate) const EST_AT: f64 = 0.6;

impl Move {
    /// From `a` to `b`: a print (more cells lit), a drain (none lit now,
    /// some before), else nothing moves (a lower count, a new split: the
    /// section's draw).
    pub(crate) fn of(a: &Fill, b: &Fill) -> Option<Move> {
        let crossed = b.hot && !a.hot;
        let (kind, dur) = if b.lit > a.lit {
            let step = spacing(b.lit - a.lit);
            (Kind::Print { from: a.lit, step }, (b.lit - a.lit) as f64 * step + 0.5)
        } else if a.lit > 0 && b.lit == 0 {
            // The first cell's last step ends at DRAIN: it starts `a.lit - 1`
            // steps in and takes four.
            let (step, out) = (DRAIN / (a.lit + SWEEP.len() - 1) as f64, spacing(b.est));
            (Kind::Drain { step, out }, EST_AT + b.est as f64 * out + 0.2)
        } else {
            return None;
        };
        Some(Move { kind, crossed, dur: Duration::from_secs_f64(dur) })
    }
}

/// The meter's colours at a level: full for a turn (`on`), a step down
/// once it is done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) ground: Hsla,
    pub(crate) unlit: Hsla,
    pub(crate) ink: Hsla,
    pub(crate) part: [Hsla; 9],
    pub(crate) red: Hsla,
    pub(crate) rail: Hsla,
    pub(crate) minor: Hsla,
    /// The soft tile at the head of the light: in a turn only.
    pub(crate) bloom: bool,
}

/// `c` stepped toward `ink` a tenth at a time until it reads against
/// `unlit` (1.6:1).
pub(crate) fn lift(c: Hsla, unlit: Hsla, ink: Hsla) -> Hsla {
    let mut out = c;
    for k in 1..=10 {
        if contrast(out, unlit) >= FLOOR {
            break;
        }
        out = mix(c, ink, k as f32 / 10.);
    }
    out
}

impl Look {
    pub(crate) fn of(p: &Palette, on: bool) -> Look {
        let ground = p.chrome;
        let lv = |c: Hsla| lift(if on { c } else { mix(ground, c, 0.6) }, p.edge, p.ink);
        Look {
            ground,
            unlit: p.edge,
            ink: if on { p.ink } else { p.dim_ch },
            part: PARTS.map(|part| lv(crate::rail_stats::part_color(part, p))),
            red: lv(p.err_mark_ch),
            rail: mix(ground, p.err_mark_ch, if on { 0.6 } else { 0.34 }),
            minor: mix(ground, p.dim_ch, 0.6),
            bloom: on,
        }
    }
}

/// An estimate's cell: its part's outline on the ground, never filled.
fn hollow(pen: &mut dyn Pen, (x, y, s): (f32, f32, f32), c: Hsla, ground: Hsla) {
    pen.quad(x, y, s, s, c);
    pen.quad(x + 1., y + 1., s - 2., s - 2., ground);
}

/// A 1 px outline round `(x, y, w, h)`.
fn outline(pen: &mut dyn Pen, x: f32, y: f32, w: f32, h: f32, c: Hsla) {
    pen.quad(x, y, w, 1., c);
    pen.quad(x, y + h - 1., w, 1., c);
    pen.quad(x, y + 1., 1., h - 2., c);
    pen.quad(x + w - 1., y + 1., 1., h - 2., c);
}

/// The soft tile behind cell `j`, `a` strong.
fn bloom(pen: &mut dyn Pen, g: &Grid, j: usize, c: Hsla, a: f32) {
    let (x, y, s) = g.cell(j);
    let r = (s + 6.).max(13.);
    pen.sprite_at(GLOW.into(), GLOW_TILE, Place { cx: x + s / 2., cy: y + s / 2., rot: 0., sc: r / (GLOW_TILE / 2.) }, alpha(c, a));
}

/// The section's frame: the meter at `b`, but for what `mv` (from `a`)
/// moves, which the layer paints: the cells, the rail, the outlined
/// estimate, the mark where the level stood, the ticks. The numerals are
/// the section's text.
pub(crate) fn face(pen: &mut dyn Pen, g: &Grid, lk: &Look, b: &Fill, mv: Option<(&Fill, &Move)>) {
    let (lit, est) = match mv.map(|(a, m)| (a, m.kind)) {
        Some((a, Kind::Print { .. })) => (a.lit.min(b.lit), b.est),
        Some((_, Kind::Drain { .. })) => (0, 0),
        None => (b.lit, b.est),
    };
    if mv.is_none() && lit > 0 && lk.bloom {
        bloom(pen, g, lit - 1, lk.part[usize::from(b.who[lit - 1])], 0.4);
    }
    for j in 0..N {
        let r = g.cell(j);
        if j < lit {
            pen.quad(r.0, r.1, r.2, r.2, lk.part[usize::from(b.who[j])]);
        } else {
            pen.quad(r.0, r.1, r.2, r.2, lk.unlit);
            if j < est {
                hollow(pen, r, lk.part[usize::from(b.who[j])], lk.ground);
            }
        }
    }
    let (rx, ry, rw) = g.rail();
    let crossing = mv.is_some_and(|(_, m)| m.crossed);
    pen.quad(rx, ry, rw, 2., if b.hot && !crossing { lk.red } else { lk.rail });
    if let Some(j) = b.stood {
        let (x, y, s) = g.cell(j - 1);
        outline(pen, x - 1., y - 1., s + 2., s + 2., lk.ink);
    }
    for i in 0..=4 {
        let f = i as f32 / 4.;
        let x = (g.x(f) - if i == 4 { 1. } else { 0. }).round();
        pen.quad(x, g.tick_y(), 1., 4., if f64::from(f) >= HOT { lk.rail } else { lk.minor });
    }
}

/// What the beat layer paints over the frame: the cells `mv` moves from
/// `a` to `b`, at `since` into it (past its end, as they end: the frame
/// holds them so at its next draw), and the wait to its next change.
pub(crate) fn layer(pen: &mut dyn Pen, g: &Grid, lk: &Look, (a, b, mv): (&Fill, &Fill, &Move), since: f64) -> Option<Duration> {
    let e = |t: f64| (-t / FLASH).exp() as f32;
    let col = |f: &Fill, j: usize| lk.part[usize::from(f.who[j])];
    let end = mv.dur.as_secs_f64();
    let t = since.min(end);
    match mv.kind {
        Kind::Print { from, step } => {
            let mut head = None;
            for j in from..b.lit {
                let tj = t - (j - from) as f64 * step;
                if tj < 0. {
                    break;
                }
                head = Some((j, tj));
                let (x, y, s) = g.cell(j);
                pen.quad(x, y, s, s, if since >= end { col(b, j) } else { mix(col(b, j), lk.ink, e(tj)) });
            }
            if let Some((j, tj)) = head.filter(|_| lk.bloom) {
                let k = if since >= end { 0. } else { e(tj) };
                bloom(pen, g, j, col(b, j), 0.4 + 0.2 * k);
            }
        }
        Kind::Drain { step, out } => {
            // Over: where it went, the old cells none of it.
            let gone = if since < end { t / step } else { f64::INFINITY };
            for j in 0..a.lit {
                let (x, y, s) = g.cell(j);
                let d = gone - (a.lit - 1 - j) as f64;
                if d < 0. {
                    pen.quad(x, y, s, s, col(a, j));
                } else if d < 4. {
                    pen.quad(x, y, s, s, mix(lk.unlit, lk.ink, SWEEP[d as usize] * 0.8));
                }
            }
            for j in 0..b.est {
                let tj = t - EST_AT - j as f64 * out;
                if tj < 0. {
                    break;
                }
                hollow(pen, g.cell(j), if since >= end { col(b, j) } else { mix(col(b, j), lk.ink, e(tj)) }, lk.ground);
            }
        }
    }
    if mv.crossed {
        let at0 = match mv.kind {
            Kind::Print { from, step } => HOT0.saturating_sub(from) as f64 * step,
            Kind::Drain { .. } => 0.,
        };
        let (rx, ry, rw) = g.rail();
        let tr = t - at0;
        if tr >= 0. {
            pen.quad(rx, ry, rw, 2., if since >= end { lk.red } else { mix(lk.red, lk.ink, e(tr)) });
            if lk.bloom && since < end {
                pen.sprite_at(
                    GLOW.into(),
                    GLOW_TILE,
                    Place { cx: rx, cy: ry + 1., rot: 0., sc: 13. / 14. },
                    alpha(lk.red, 0.5 * (-tr / 0.3).exp() as f32),
                );
            }
        } else {
            pen.quad(rx, ry, rw, 2., lk.rail);
        }
    }
    (since < end).then_some(crate::spinner::TICK)
}

/// The meter's moving cells, recorded by the section as it paints (drawn
/// apart from the app, as the dial's [`crate::dial::Site`]); none while
/// nothing moved since the section's draw, or it draws them itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Site {
    pub(crate) origin: Point<Pixels>,
    pub(crate) mask: ContentMask<Pixels>,
    pub(crate) grid: Grid,
    pub(crate) look: Look,
    pub(crate) from: Fill,
    pub(crate) to: Fill,
    pub(crate) mv: Move,
    /// When the context changed.
    pub(crate) at: Instant,
}

impl Site {
    /// Its paint at `t`, and the wait to its next change (none: still).
    pub(crate) fn paint(&self, pen: &mut dyn Pen, t: Instant) -> Option<Duration> {
        layer(pen, &self.grid, &self.look, (&self.from, &self.to, &self.mv), t.saturating_duration_since(self.at).as_secs_f64())
    }

    /// As it ends (low power).
    pub(crate) fn still(&self, pen: &mut dyn Pen) {
        layer(pen, &self.grid, &self.look, (&self.from, &self.to, &self.mv), f64::INFINITY);
    }
}

/// A numeral of the window: `0`, a whole `k` or [`crate::stats::compact`].
pub(crate) fn short(n: u64) -> String {
    if n == 0 {
        "0".into()
    } else if n.is_multiple_of(1000) && n < 1_000_000 {
        format!("{}k", n / 1000)
    } else {
        crate::stats::compact(n)
    }
}

#[cfg(test)]
#[path = "meter_tests.rs"]
mod tests;
