//! Lock (spinners/NOTES.md "Port spec v2" §4; the default style): a
//! reticle. Every state is a different thing the same object does, so the
//! states read from the motion with the colour taken away: the brackets
//! turn for a tool, hunt on the diagonal while it thinks, hold round the
//! lines of a stream, frame three circling pips for workers, hand one lit
//! corner round while it waits its turn, and close to a crosshair that
//! pings when it needs you; reconnecting, a pip sweeps between them.
//!
//! No working form ever holds: its speed is eased (it surges and slows),
//! never zero. Each is a pure function of the indicator's own clock
//! ([`crate::forms::At`]), drawn by the beat layer on the shared grid; the
//! changes are the shared choreography ([`crate::forms::render`]).
//!
//! The figure is bigger than its box: 20 px brackets round the 16 px box,
//! 14 px round the 10 px one, and a glow in the mark's colour. Turned, the
//! brackets are one sprite (`lock/brackets16.svg`, `lock/brackets10.svg`)
//! moved by a `TransformationMatrix`; at 10 px under 1.5 device pixels a
//! px, where a turned 2 px arm reads soft, they are put on whole pixels
//! ([`crate::forms::raster`]). At rest they are eight quads.

use std::f64::consts::{PI, TAU};

use gpui_kit::*;

use crate::forms::{At, Ez, Fx, Shape, cl, frac, lines3, needs_beat, ping, surge};
use crate::spinner::{Family, Ink, LIFE, Pat, Pen, SpinnerStyle};

pub(crate) struct Lock;

/// A quarter turn (ms).
pub(crate) const TURN: f64 = 640.;
/// The corner handed round while queued (ms), and its cross-fade.
const HAND: f64 = 560.;

/// The reticle in an `n` px box (NOTES v2 §4's table).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geo {
    /// The brackets' square, their arm and its thickness.
    pub(crate) s: f32,
    pub(crate) arm: f32,
    pub(crate) th: f32,
    pub(crate) pip: f32,
    /// A worker's pip, and how far thinking's pip wanders.
    pub(crate) od: f32,
    pub(crate) wander: f32,
    /// The stream's lines: their tops, their x and their width.
    pub(crate) ys: [f32; 3],
    pub(crate) lx: f32,
    pub(crate) lw: f32,
}

pub(crate) fn geo(n: f32) -> Geo {
    if n >= LIFE {
        Geo { s: 20., arm: 7., th: 3., pip: 6., od: 4., wander: 3., ys: [3., 7., 11.], lx: 2., lw: 12. }
    } else {
        Geo { s: 14., arm: 5., th: 2., pip: 4., od: 3., wander: 2., ys: [1., 4., 7.], lx: 1., lw: 8. }
    }
}

/// The four corner brackets of an `s` px square about its centre (bit 0
/// top-left, clockwise): each its horizontal arm and the rest of its
/// vertical one.
pub(crate) const fn brk(s: f32, arm: f32, th: f32) -> [[f32; 4]; 8] {
    let h = s / 2.;
    [
        [-h, -h, arm, th],
        [-h, -h + th, th, arm - th],
        [h - arm, -h, arm, th],
        [h - th, -h + th, th, arm - th],
        [h - arm, h - th, arm, th],
        [h - th, h - arm, th, arm - th],
        [-h, h - th, arm, th],
        [-h, h - arm, th, arm - th],
    ]
}

const BRK16: [[f32; 4]; 8] = brk(20., 7., 3.);
const BRK10: [[f32; 4]; 8] = brk(14., 5., 2.);
/// The turned brackets: one sprite a size.
pub(crate) const SHAPE16: Shape = Shape { path: "lock/brackets16.svg", rects: &BRK16 };
pub(crate) const SHAPE10: Shape = Shape { path: "lock/brackets10.svg", rects: &BRK10 };

/// A turned brackets sprite's SVG: the shape in a 2n px square about its
/// centre (room for any turn: the corners reach 14.1 px at 16, 9.9 at 10).
pub(crate) fn svg(path: &str) -> Option<String> {
    let (shape, n) = match path {
        "lock/brackets16.svg" => (SHAPE16, LIFE),
        "lock/brackets10.svg" => (SHAPE10, 10.),
        _ => return None,
    };
    let w = 2. * n;
    let d: String = shape.rects.iter().map(|[x, y, w, h]| format!("M{} {}h{w}v{h}h-{w}z", x + n, y + n)).collect();
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{w}" viewBox="0 0 {w} {w}"><path d="{d}" fill="#000"/></svg>"##
    ))
}

/// Which brackets to draw and how: at rest as quads (`mask`'s corners, at
/// `s` px), or turned and scaled (all four, as one sprite or raster).
struct Brackets {
    s: f32,
    rot: f32,
    sc: f32,
    mask: u8,
    smooth: bool,
}

impl Brackets {
    fn rest(s: f32, mask: u8) -> Brackets {
        Brackets { s, rot: 0., sc: 1., mask, smooth: false }
    }
}

fn brackets(fx: &mut Fx<'_>, g: &Geo, b: Brackets, c: Hsla, a: f32) {
    let m = fx.n / 2.;
    if b.smooth {
        let shape = if fx.n >= LIFE { SHAPE16 } else { SHAPE10 };
        fx.turned(shape, m, m, b.rot, b.sc, c, a);
        return;
    }
    for (i, r) in brk(b.s, g.arm, g.th).iter().enumerate() {
        if b.mask & (1 << (i / 2)) != 0 {
            fx.q(m + r[0], m + r[1], r[2], r[3], c, a);
        }
    }
}

/// The pip: on whole px at rest (and at 10 px under 1.5×), else a sprite
/// at any fraction.
#[allow(clippy::too_many_arguments)]
fn pip(fx: &mut Fx<'_>, g: &Geo, cx: f32, cy: f32, size: f32, c: Hsla, a: f32, smooth: bool) {
    if !smooth || (fx.n < LIFE && fx.pen.scale() < 1.5) {
        let r = size.round();
        fx.q((cx - r / 2.).round(), (cy - r / 2.).round(), r, r, c, a);
    } else {
        fx.dot(cx, cy, size, g.pip, c, a);
    }
}

/// The crosshair: four ticks closed on the pip, `kick` px out.
fn crosshair(fx: &mut Fx<'_>, kick: f32, c: Hsla, pip_a: f32) {
    let n = fx.n;
    let (m, len, pip) = (n / 2., if n >= LIFE { 5. } else { 4. }, if n >= LIFE { 6. } else { 4. });
    fx.q(m - 1., -2. - kick, 2., len, c, 1.);
    fx.q(m - 1., n + 2. - len + kick, 2., len, c, 1.);
    fx.q(-2. - kick, m - 1., len, 2., c, 1.);
    fx.q(n + 2. - len + kick, m - 1., len, 2., c, 1.);
    fx.q(m - pip / 2., m - pip / 2., pip, pip, c, pip_a);
}

impl Family for Lock {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Lock
    }

    fn v2(&self) -> bool {
        true
    }

    /// Engine2.js `LOCK.draw`.
    fn draw(&self, fx: &mut Fx<'_>, pat: Pat, at: &At, ink: Ink) {
        let n = fx.n;
        let (g, m, col, t) = (geo(n), n / 2., ink.mark, at.t);
        match pat {
            // The turn never stops: it leans into each quarter and pinches
            // as it goes; the pip swells an eighth of a lap late.
            Pat::Run => {
                let u = t.map_or(0., |t| frac(t / TURN));
                let e = (PI * u).sin().powi(2);
                let e2 = if t.is_some() { (PI * frac(u + 0.375)).sin().powi(2) } else { 0. };
                fx.glow(m, m, n, col, 0.62);
                let turn = Brackets {
                    s: g.s,
                    rot: (PI / 2. * surge(u, 0.4, 1.)) as f32,
                    sc: (1. - 0.12 * e) as f32,
                    mask: 15,
                    smooth: t.is_some(),
                };
                brackets(fx, &g, turn, col, 1.);
                pip(fx, &g, m, m, g.pip * (1. + 0.3 * e2 as f32), col, 1., t.is_some());
            }
            // Hunting focus: nothing turns. The diagonals trade light, the
            // frame breathes a pixel, the pip wanders.
            Pat::Think => {
                let a = t.map_or(1., |t| 0.5 + 0.5 * (TAU * t / 1300.).sin());
                let out = t.map_or(0., |t| (0.5 + 0.5 * (TAU * t / 2100.).sin()).round()) as f32;
                let (px, py) = t.map_or((0., 0.), |t| {
                    let w = f64::from(g.wander);
                    (w * (TAU * t / 1700. + at.s1).sin(), w * (TAU * t / 2300. + at.s2).cos())
                });
                let (px, py) = (px as f32, py as f32);
                let s = g.s + 2. * out;
                fx.glow(m + px, m + py, n * 0.8, col, 0.55);
                brackets(fx, &g, Brackets::rest(s, 0b0101), col, (0.3 + 0.7 * a) as f32);
                let other = if t.is_some() { 0.3 + 0.7 * (1. - a) } else { 0.4 };
                brackets(fx, &g, Brackets::rest(s, 0b1010), col, other as f32);
                pip(fx, &g, m + px, m + py, g.pip - if t.is_some() { 0. } else { 2. }, col, 1., t.is_some());
            }
            // The brackets hold round three lines written left to right.
            Pat::Stream => {
                brackets(fx, &g, Brackets::rest(g.s, 15), col, 0.38);
                lines3(fx, g.lx, g.ys, g.lw, 2., t.map(|t| frac(t / 960.)), col, m);
            }
            // The frame holds; three pips circle inside it on a square
            // track, on whole px, slow into each corner.
            Pat::Workers => {
                let lo = -2. + g.th + 1.;
                let l = g.s - 2. * (g.th + 1.) - g.od;
                let p = 4. * l;
                let u = t.map_or(0.04, |t| surge(frac(t / 1400.), 0.4, 4.));
                let at = |d: f64| {
                    let (l, p) = (f64::from(l), f64::from(p));
                    let m = d.rem_euclid(p);
                    let side = (m / l).floor().min(3.);
                    let r = crate::spinner::round(m - side * l) as f32;
                    let l = l as f32;
                    match side as u8 {
                        0 => (lo + r, lo),
                        1 => (lo + l, lo + r),
                        2 => (lo + l - r, lo + l),
                        _ => (lo, lo + l - r),
                    }
                };
                fx.glow(m, m, n * 0.9, col, 0.42);
                brackets(fx, &g, Brackets::rest(g.s, 15), col, 0.6);
                for i in 0..3 {
                    let (x, y) = at(f64::from(p) * (u + f64::from(i) / 3.));
                    fx.q(x, y, g.od, g.od, col, 1.);
                }
            }
            // In line: one corner lit, handed round.
            Pat::Queued => {
                let (i, k) = match t {
                    None => (0, 1.),
                    Some(t) => ((t / HAND).floor().rem_euclid(4.) as u8, Ez::InOut.at(cl(t.rem_euclid(HAND) / 280.))),
                };
                for j in 0..4u8 {
                    let lit = if j == i {
                        k
                    } else if j == (i + 3) % 4 {
                        1. - k
                    } else {
                        0.
                    };
                    brackets(fx, &g, Brackets::rest(g.s, 1 << j), col, (0.3 + 0.62 * lit) as f32);
                }
            }
            // Locked on: a crosshair that pings five times, then holds.
            Pat::Needs => {
                let b = needs_beat(at.since);
                fx.glow(m, m, n, col, if b.live { 0.7 - 0.3 * b.breath } else { 0.4 });
                ping(fx, b.u, col);
                crosshair(fx, b.kick, col, 1. - 0.4 * b.breath);
            }
            // Searching: the pip sweeps from side to side between the
            // brackets, a two-step trail behind it.
            Pat::Reconnect => {
                let span = f64::from(g.s - 2. * g.th - g.pip);
                let (w, v) = t.map_or((0.5, 0.), |t| (0.5 - 0.5 * (TAU * t / 1300.).cos(), (TAU * t / 1300.).sin()));
                let x = crate::spinner::round(f64::from(-2. + g.th) + span * w) as f32;
                let y = m - g.pip / 2.;
                brackets(fx, &g, Brackets::rest(g.s, 15), col, 0.4);
                if t.is_some() {
                    fx.q(x - crate::spinner::round(3. * v) as f32, y, g.pip, g.pip, col, 0.3);
                    fx.q(x - crate::spinner::round(1.5 * v) as f32, y, g.pip, g.pip, col, 0.5);
                }
                fx.q(x, y, g.pip, g.pip, col, 1.);
            }
        }
    }

    /// At 16 px a mark's frame is the old brackets (12 px, arm 4, 2 thick).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        for [x, y, w, h] in brk(12., 4., 2.) {
            pen.quad(8. + x, 8. + y, w, h, c);
        }
    }
}
