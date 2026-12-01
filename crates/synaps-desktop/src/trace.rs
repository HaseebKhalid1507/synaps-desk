//! Trace (spinners/NOTES.md "Port spec v2"; engine2.js `TRACE`): light on
//! a square track. One comet laps for a tool, slow into each corner and
//! fast down each side; two tracks counter-rotate for workers; while it
//! thinks nothing travels, each side comes up and goes down on its own
//! period; a stream writes three lines; queued, one corner is handed
//! round; needing you, the whole track is lit and pings; reconnecting, a
//! light runs the top one way and the bottom the other.
//!
//! Quads only (4 to 14 a figure) and the glow: nothing turns, so nothing
//! goes soft at 1×. Each form is a pure function of the indicator's own
//! clock ([`crate::forms::At`]); the changes are the shared choreography.

use std::f64::consts::TAU;

use gpui_kit::*;

use crate::forms::{At, Ez, Fx, cl, frac, lines3, needs_beat, ping, rnd, surge};
use crate::spinner::{Family, Ink, LIFE, Pat, Pen, SpinnerStyle};

pub(crate) struct Trace;

/// The figure in an `n` px box: the track's square, its thickness, the
/// workers' inner track, the pip, the stream's lines (tops, height).
struct Geo {
    s: f32,
    th: f32,
    inner: f32,
    pip: f32,
    ys: [f32; 3],
    lh: f32,
}

fn geo(n: f32) -> Geo {
    if n >= LIFE {
        Geo { s: 20., th: 3., inner: 8., pip: 6., ys: [-1., 6., 13.], lh: 3. }
    } else {
        Geo { s: 14., th: 2., inner: 6., pip: 4., ys: [-1., 4., 9.], lh: 2. }
    }
}

/// A square track `s` px across, `th` thick, centred in the box: its four
/// sides tile it clockwise from the top-left, each `l` long, `p` a lap.
#[derive(Clone, Copy)]
struct Track {
    o: f64,
    s: f64,
    th: f64,
    l: f64,
    p: f64,
}

impl Track {
    fn of(n: f32, s: f32, th: f32) -> Track {
        let (n, s, th) = (f64::from(n), f64::from(s), f64::from(th));
        Track { o: n / 2. - s / 2., s, th, l: s - th, p: 4. * (s - th) }
    }

    /// Where `d` px along it is (its line's centre).
    fn at(&self, d: f64, dir: f64) -> (f32, f32) {
        let Track { o, th, l, p, .. } = *self;
        let m = jmod(if dir < 0. { -d } else { d }, p);
        let side = (m / l + 1e-9).floor().min(3.);
        let (r, h) = (m - side * l, th / 2.);
        let (x, y) = match side as u8 {
            0 => (o + r, o + h),
            1 => (o + l + h, o + r),
            2 => (o + th + l - r, o + l + h),
            _ => (o + h, o + th + l - r),
        };
        (x as f32, y as f32)
    }

    /// The track lit from `d0` to `d1` px along it (`dir` −1: anticlockwise).
    #[allow(clippy::too_many_arguments)]
    fn lit(&self, fx: &mut Fx<'_>, d0: f64, d1: f64, c: Hsla, a: f64, dir: f64) {
        let Track { o, s, th, l, p } = *self;
        let (d0, d1) = if dir < 0. { (-d1, -d0) } else { (d0, d1) };
        if d1 - d0 >= p {
            fx.frame(o as f32, o as f32, s as f32, s as f32, th as f32, c, a as f32);
            return;
        }
        let mut at = d0;
        for _ in 0..9 {
            if at >= d1 - 1e-6 {
                break;
            }
            let m = jmod(at, p);
            let side = (m / l + 1e-9).floor().min(3.);
            let r = m - side * l;
            let len = (l - r).min(d1 - at);
            let (x, y, w, h) = match side as u8 {
                0 => (o + r, o, len, th),
                1 => (o + l, o + r, th, len),
                2 => (o + th + l - r - len, o + l, len, th),
                _ => (o, o + th + l - r - len, th, len),
            };
            fx.q(x as f32, y as f32, w as f32, h as f32, c, a as f32);
            at += len;
        }
    }

    /// A comet: its head `hl` px long ending at `head`, four fading bands
    /// `bl` long behind it.
    #[allow(clippy::too_many_arguments)]
    fn comet(&self, fx: &mut Fx<'_>, head: f64, hl: f64, bl: f64, c: Hsla, dir: f64) {
        for (i, k) in TAIL.into_iter().enumerate() {
            let i = i as f64;
            self.lit(fx, head - hl - (i + 1.) * bl, head - hl - i * bl, c, k, dir);
        }
        self.lit(fx, head - hl, head, c, 1., dir);
    }

    fn frame(&self, fx: &mut Fx<'_>, c: Hsla, a: f32) {
        let (o, s) = (self.o as f32, self.s as f32);
        fx.frame(o, o, s, s, self.th as f32, c, a);
    }
}

/// A comet's tail, band by band.
const TAIL: [f64; 4] = [0.6, 0.36, 0.19, 0.08];

/// `a` mod `b` as the mock takes it (`((a % b) + b) % b`).
fn jmod(a: f64, b: f64) -> f64 {
    ((a % b) + b) % b
}

/// The mock's `Math.sign`: 0 at 0.
fn sign(v: f64) -> f64 {
    if v > 0. {
        1.
    } else if v < 0. {
        -1.
    } else {
        0.
    }
}

impl Family for Trace {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Trace
    }

    /// Engine2.js `TRACE.draw`.
    fn draw(&self, fx: &mut Fx<'_>, pat: Pat, at: &At, ink: Ink) {
        let n = fx.n;
        let (g, c, col, t) = (geo(n), n / 2., ink.mark, at.t);
        let tr = Track::of(n, g.s, g.th);
        match pat {
            // Slow into each corner, fast down each side: four surges a lap.
            Pat::Run => {
                let head = tr.p * t.map_or(0.36, |t| surge(frac(t / 1150.), 0.45, 4.));
                let (gx, gy) = tr.at(head - 2., 1.);
                tr.frame(fx, col, 0.14);
                fx.glow(gx, gy, n * 0.75, col, 0.7);
                tr.comet(fx, head, tr.p * 0.2, tr.p * 0.085, col, 1.);
            }
            // Two tracks, counter-rotating.
            Pat::Workers => {
                let inner = Track::of(n, g.inner, 2.);
                let a = t.map_or(0.2, |t| surge(frac(t / 1500.), 0.4, 4.));
                let b = t.map_or(0.55, |t| frac(t / 1050.));
                tr.frame(fx, col, 0.13);
                inner.frame(fx, col, 0.13);
                let (gx, gy) = tr.at(tr.p * a - 2., 1.);
                fx.glow(gx, gy, n * 0.7, col, 0.6);
                tr.comet(fx, tr.p * a, tr.p * 0.16, tr.p * 0.07, col, 1.);
                inner.comet(fx, inner.p * b, inner.p * 0.2, inner.p * 0.1, col, -1.);
            }
            // Nothing travels: each side comes up and goes down on its own
            // period, the pip with them.
            Pat::Think => {
                for i in 0..4u32 {
                    let fi = f64::from(i);
                    let a = match t {
                        None => [1., 0.2, 0.55, 0.2][i as usize],
                        Some(t) => {
                            let period = 1150. + 1250. * rnd(at.seed, i);
                            (TAU * t / period + TAU * rnd(at.seed, i + 4)).sin().max(0.).powf(1.6)
                        }
                    };
                    tr.lit(fx, fi * tr.l, (fi + 1.) * tr.l, col, 0.16 + 0.84 * a, 1.);
                    if a > 0.5 && t.is_some() {
                        let (gx, gy) = tr.at((fi + 0.5) * tr.l, 1.);
                        fx.glow(gx, gy, n * 0.7, col, (0.55 * (a - 0.5) * 2.) as f32);
                    }
                }
                let b = t.map_or(0.6, |t| 0.5 + 0.5 * (TAU * t / 1900. + at.s1).sin());
                let p = g.pip;
                fx.q(c - p / 2. + 1., c - p / 2. + 1., p - 2., p - 2., col, (0.25 + 0.6 * b) as f32);
            }
            Pat::Stream => lines3(fx, tr.o as f32, g.ys, g.s, g.lh, t.map(|t| frac(t / 960.)), col, c),
            // In line: one corner of the track lit, handed round.
            Pat::Queued => {
                const HAND: f64 = 560.;
                let (i, k) = match t {
                    None => (0, 1.),
                    Some(t) => ((t / HAND).floor().rem_euclid(4.) as u32, Ez::InOut.at(cl(t.rem_euclid(HAND) / 280.))),
                };
                let arm = if n >= LIFE { 5. } else { 4. };
                tr.frame(fx, col, 0.26);
                for j in 0..4u32 {
                    let a = if j == i {
                        k
                    } else if j == (i + 3) % 4 {
                        1. - k
                    } else {
                        0.
                    };
                    if a > 0. {
                        let fj = f64::from(j);
                        tr.lit(fx, fj * tr.l - arm, fj * tr.l + tr.th + arm, col, 0.66 * a, 1.);
                    }
                }
            }
            // The whole track lit, recoiling with each ping.
            Pat::Needs => {
                let b = needs_beat(at.since);
                let kk = crate::spinner::round(f64::from(b.kick)) as f32;
                let (o, s) = (tr.o as f32, tr.s as f32);
                fx.glow(c, c, n, col, if b.live { 0.7 - 0.3 * b.breath } else { 0.4 });
                ping(fx, b.u, col);
                fx.frame(o - kk, o - kk, s + 2. * kk, s + 2. * kk, 2., col, 1.);
                fx.q(c - g.pip / 2., c - g.pip / 2., g.pip, g.pip, col, 1. - 0.4 * b.breath);
            }
            // Searching: a light runs the top one way and the bottom the
            // other, and back.
            Pat::Reconnect => {
                let (w, v) = t.map_or((0.2, 1.), |t| (0.5 - 0.5 * (TAU * t / 1300.).cos(), (TAU * t / 1300.).sin()));
                let s = f64::from(g.s);
                let hw = crate::spinner::round(s * 0.36);
                let x = (s - hw) * w;
                tr.frame(fx, col, 0.14);
                for (y, xx, d) in [(tr.o, tr.o + x, v), (tr.o + tr.l, tr.o + s - hw - x, -v)] {
                    if t.is_some() {
                        fx.q((xx - sign(d) * 3. * d.abs()) as f32, y as f32, hw as f32, tr.th as f32, col, 0.3);
                    }
                    fx.q(xx as f32, y as f32, hw as f32, tr.th as f32, col, 1.);
                }
            }
        }
    }

    /// At 16 px a mark's frame is a 1 px square (12 px).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        for [x, y, w, h] in [[2., 2., 12., 1.], [2., 13., 12., 1.], [2., 3., 1., 10.], [13., 3., 1., 10.]] {
            pen.quad(x, y, w, h, c);
        }
    }
}
