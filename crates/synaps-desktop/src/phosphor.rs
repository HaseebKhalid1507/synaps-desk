//! Phosphor (spinners/NOTES.md "Port spec v2"; engine2.js `PHOSPHOR`): an
//! LED matrix of nine cells that fade and never step. Light circles the rim
//! for a tool, three columns pump for workers, cells twinkle while it
//! thinks, a stream types row by row, queued hands one light along the
//! middle row, needing you the plus burns and pings, reconnecting a column
//! of light sweeps from side to side.
//!
//! Nine quads on whole pixels, always, and the glow: nothing turns, nothing
//! is soft at 1×. Each form is a pure function of the indicator's own clock
//! ([`crate::forms::At`]); the changes are the shared choreography.

use std::f64::consts::{PI, TAU};

use gpui_kit::*;

use crate::forms::{At, Ez, Fx, cl, frac, needs_beat, ping, rnd, sh, surge};
use crate::spinner::{Family, Ink, LIFE, Pat, Pen, SpinnerStyle};

pub(crate) struct Phosphor;

/// The rim's cells, clockwise from the top-left.
const RING: [usize; 8] = [0, 1, 2, 5, 8, 7, 6, 3];
/// A cell's floor: unlit, it still glows this much.
pub(crate) const UNLIT: f64 = 0.13;

/// A cell's side in the `n` px box (the matrix starts 2 px out).
fn cell(n: f32) -> f32 {
    if n >= LIFE { 6. } else { 4. }
}

/// Cell `k`'s top-left.
fn xy(n: f32, k: usize) -> (f32, f32) {
    let s = cell(n) + 1.;
    (-2. + (k % 3) as f32 * s, -2. + (k / 3) as f32 * s)
}

/// The nine cells' light, each 0..1 (its floor not yet put under it).
type Cells = [f64; 9];

impl Phosphor {
    /// Engine2.js `PHOSPHOR.draw`: `pat`'s cells at `at`, its glow drawn.
    fn cells(fx: &mut Fx<'_>, pat: Pat, at: &At, ink: Ink) -> Cells {
        let n = fx.n;
        let (c, col, t, half) = (n / 2., ink.mark, at.t, cell(n) / 2.);
        let mut a = [0f64; 9];
        match pat {
            // Light circles the rim, surging; the centre swells with it.
            Pat::Run => {
                let u = t.map_or(0.3, |t| frac(t / 1000.));
                let h = 8. * if t.is_some() { surge(u, 0.45, 4.) } else { u };
                for (i, &k) in RING.iter().enumerate() {
                    let d = (((h - i as f64) % 8.) + 8.) % 8.;
                    a[k] = if d > 7. { (d - 7.).powf(1.6) } else { (-d / 1.15).exp() };
                }
                a[4] = if t.is_some() { 0.42 + 0.3 * (PI * frac(4. * u)).sin().powi(2) } else { 0.6 };
                let i0 = (h.floor() as usize) % 8;
                let f = h - h.floor();
                let ((x0, y0), (x1, y1)) = (xy(n, RING[i0]), xy(n, RING[(i0 + 1) % 8]));
                let along = |a: f32, b: f32| (crate::forms::lp(f64::from(a), f64::from(b), f) as f32) + half;
                fx.glow(along(x0, x1), along(y0, y1), n * 0.75, col, 0.7);
            }
            // Three pistons, each at its own pace.
            Pat::Workers => {
                for (i, period) in [880., 1130., 1420.].into_iter().enumerate() {
                    let y = t.map_or([0., 2., 1.][i], |t| 1. + (TAU * t / period + i as f64 * 2.1).sin());
                    for j in 0..3 {
                        a[j * 3 + i] = cl(1. - (j as f64 - y).abs() * 0.82);
                    }
                }
                fx.glow(c, c, n, col, 0.4);
            }
            // The cells twinkle, each on its own period.
            Pat::Think => {
                for (k, v) in a.iter_mut().enumerate() {
                    *v = match t {
                        None => [0.9, 0., 0.3, 0., 0.6, 0., 0.3, 0., 0.9][k],
                        Some(t) => {
                            let k = k as u32;
                            let (period, ph) = (1100. + 1300. * rnd(at.seed, k), TAU * rnd(at.seed, k + 9));
                            (TAU * t / period + ph).sin().max(0.).powf(2.4)
                        }
                    };
                }
                fx.glow(c, c, n, col, 0.36);
            }
            // Typed row by row, then cleared.
            Pat::Stream => match t {
                None => a = [0.9, 0.9, 0.9, 0.9, 0.9, 0., 0.9, 0., 0.],
                Some(t) => {
                    let u = frac(t / 960.);
                    let p = u / 0.8 * 9.6;
                    let fade = 1. - sh(u, 0.82, 0.18, Ez::In);
                    for (k, v) in a.iter_mut().enumerate() {
                        let d = p - k as f64;
                        *v = if d <= 0. {
                            0.
                        } else if d < 1. {
                            (d * 2.5).min(1.) * fade
                        } else {
                            (0.5 + 0.5 * (-(d - 1.) / 1.1).exp()) * fade
                        };
                    }
                    if p < 9. {
                        let (x, y) = xy(n, (p.floor() as usize).min(8));
                        fx.glow(x + half, y + half, n * 0.7, col, (0.6 * fade) as f32);
                    }
                }
            },
            // In line: one light handed along the middle row.
            Pat::Queued => {
                const HAND: f64 = 560.;
                let (i, k) = match t {
                    None => (1, 1.),
                    Some(t) => ((t / HAND).floor().rem_euclid(3.) as usize, Ez::InOut.at(cl(t.rem_euclid(HAND) / 280.))),
                };
                for j in 0..3 {
                    let lit = if j == i {
                        k
                    } else if j == (i + 2) % 3 {
                        1. - k
                    } else {
                        0.
                    };
                    a[3 + j] = 0.2 + 0.62 * lit;
                }
            }
            // The plus burns; its corners flash with each ping.
            Pat::Needs => {
                let b = needs_beat(at.since);
                fx.glow(c, c, n, col, if b.live { 0.7 - 0.3 * b.breath } else { 0.4 });
                ping(fx, b.u, col);
                for k in [1, 3, 5, 7] {
                    a[k] = 1.;
                }
                a[4] = 1. - 0.4 * f64::from(b.breath);
                for k in [0, 2, 6, 8] {
                    a[k] = b.u.map_or(0., |u| 0.75 * (1. - Ez::Out.at(u * 1.6)));
                }
            }
            // Searching: a column of light sweeps from side to side.
            Pat::Reconnect => {
                let x = t.map_or(0., |t| 1. + (TAU * t / 1300.).sin());
                for (k, v) in a.iter_mut().enumerate() {
                    *v = cl(1. - ((k % 3) as f64 - x).abs() * 0.85);
                }
            }
        }
        a
    }

    /// The cells drawn, each at least [`UNLIT`].
    fn paint(fx: &mut Fx<'_>, a: Cells, col: Hsla) {
        let (n, s) = (fx.n, cell(fx.n));
        for (k, v) in a.into_iter().enumerate() {
            let (x, y) = xy(n, k);
            fx.q(x, y, s, s, col, v.max(UNLIT) as f32);
        }
    }
}

impl Family for Phosphor {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Phosphor
    }

    fn draw(&self, fx: &mut Fx<'_>, pat: Pat, at: &At, ink: Ink) {
        let a = Phosphor::cells(fx, pat, at, ink);
        Phosphor::paint(fx, a, ink.mark);
    }

    /// Settings' choice (Shady #128 P2): the running still, the mock's,
    /// lights no cell whole (its brightest 0.71, under `theme::MARK` as
    /// painted on many a choice's ground); here its brightest is lit
    /// whole and the rest keep their share of it. The app's still (rail,
    /// tabs, cards) stays the mock's.
    fn preview(&self, fx: &mut Fx<'_>, ink: Ink) {
        let mut a = Phosphor::cells(fx, Pat::Run, &At::still(crate::forms::Clock::LOCKSTEP), ink);
        let top = a.iter().copied().fold(0., f64::max);
        for v in &mut a {
            *v /= top;
        }
        Phosphor::paint(fx, a, ink.mark);
    }

    /// At 16 px a mark's frame is the app's ring (r 6, 1.5 px).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        pen.sprite(SharedString::new_static(crate::glyph::LIFE_RING), 0., 0., LIFE, c);
    }
}
