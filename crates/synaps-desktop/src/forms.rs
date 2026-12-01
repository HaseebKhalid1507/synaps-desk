//! Round 2's shared drawing (spinners/NOTES.md "Port spec v2"): each
//! indicator's own clock (§1), the pen a family draws through (§2), what
//! every family shares (needs you's pings, the stream's three lines, the
//! marks) and the one choreography of a state change (§5).
//!
//! A family only draws its states, as a pure function of the state and
//! the indicator's clock ([`Family::draw`]). This file scales, shakes,
//! fades and warps that clock for a change, the same for every family,
//! and the beat layer draws it on the shared 32 Hz grid
//! ([`crate::spinner::TICK`]): a change costs no app frame.
//!
//! **The clock.** Every indicator reads the grid at its own phase and at
//! one of five rates, both hashed from a key its caller already has (a
//! session id, a worker id, a call's item): `τ = (tick + phase) × 31.25 ×
//! rate` ms. Not its place: a card that scrolls keeps its phase, and the
//! same key moves alike on every surface. `SYNAPS_DESK_SPINNER_CLOCKS=lockstep`
//! puts every clock back on the grid's (phase 0, rate 1), a debug switch.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::motion::{BASE, GLOW, Level, QUICK, ease};
use crate::spinner::{Family, Ink, LIFE, Outcome, Pat, Pen, Place, Show, Tones};

// ── the clock (§1) ────────────────────────────────────────────────────

/// The five rates a clock runs at.
pub(crate) const RATES: [f64; 5] = [0.88, 0.94, 1., 1.06, 1.13];
/// The grid's tick, in ms.
pub(crate) const TICK_MS: f64 = 31.25;
/// The debug switch: every clock on the grid's.
pub(crate) const ENV_CLOCKS: &str = "SYNAPS_DESK_SPINNER_CLOCKS";

/// FNV-1a 32 of the key's bytes (little-endian), then mixed (NOTES §1).
pub(crate) fn hash(key: u64) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in key.to_le_bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^ (h >> 12)
}

/// A form's own number `i` from its seed, 0..1 (engine2.js `rnd`).
pub(crate) fn rnd(seed: u32, i: u32) -> f64 {
    let mut h = (seed ^ (i + 1).wrapping_mul(0x9e37_79b1)).wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    f64::from(h) / 4_294_967_296.
}

/// Every clock on the grid's ([`ENV_CLOCKS`]`=lockstep`).
fn lockstep() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var(ENV_CLOCKS).as_deref() == Ok("lockstep"));
    *ON
}

/// An indicator's clock: the shared grid read at its own phase (in
/// ticks, up to 8 s apart) and rate, and its forms' own seed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clock {
    pub(crate) phase: u32,
    pub(crate) rate: f64,
    pub(crate) seed: u32,
}

impl Clock {
    /// The grid's own (the clocks off).
    pub(crate) const LOCKSTEP: Clock = Clock { phase: 0, rate: 1., seed: 0x51f1_5eed };

    /// `key`'s clock (the same on every surface, wherever it is drawn).
    pub(crate) fn of(key: u64) -> Clock {
        if lockstep() {
            return Clock::LOCKSTEP;
        }
        let h = hash(key);
        Clock { phase: h & 255, rate: RATES[((h >> 8) % 5) as usize], seed: h }
    }

    /// τ (ms) at `ms` on the window's clock (since its epoch).
    pub(crate) fn tau(&self, ms: f64) -> f64 {
        (ms + f64::from(self.phase) * TICK_MS) * self.rate
    }

    /// A form's two offsets (radians).
    pub(crate) fn s1(&self) -> f64 {
        TAU * rnd(self.seed, 31)
    }

    pub(crate) fn s2(&self) -> f64 {
        TAU * rnd(self.seed, 32)
    }
}

/// What a family draws a form at: its clock's τ (ms; none: its still),
/// how long needs you has been up (ms; none: not live), and its seeds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct At {
    pub(crate) t: Option<f64>,
    pub(crate) since: Option<f64>,
    pub(crate) seed: u32,
    pub(crate) s1: f64,
    pub(crate) s2: f64,
}

impl At {
    /// The still (Reduced, Off, low power, history).
    pub(crate) fn still(clock: Clock) -> At {
        At { t: None, since: None, seed: clock.seed, s1: clock.s1(), s2: clock.s2() }
    }

    pub(crate) fn of(clock: Clock, t: Option<f64>, since: Option<f64>) -> At {
        At { t, since, ..At::still(clock) }
    }
}

// ── curves ────────────────────────────────────────────────────────────

pub(crate) fn frac(x: f64) -> f64 {
    x - x.floor()
}

pub(crate) fn cl(x: f64) -> f64 {
    x.clamp(0., 1.)
}

pub(crate) fn lp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// `u` surging `m` times a unit: its speed swings between 1 − k and 1 + k,
/// never 0 (NOTES §4).
pub(crate) fn surge(u: f64, k: f64, m: f64) -> f64 {
    u - k / (TAU * m) * (TAU * m * u).sin()
}

/// A curve of `motion.rs`'s `ease`, or back-out (s = 1.4: the one new one).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ez {
    Out,
    In,
    InOut,
    Lin,
    Back,
}

impl Ez {
    /// At `x`, clamped to 0..1 first.
    pub(crate) fn at(self, x: f64) -> f64 {
        let x = cl(x);
        match self {
            Ez::Out => crate::spinner::ease_at(&ease::OUT, x),
            Ez::In => crate::spinner::ease_at(&ease::IN, x),
            Ez::InOut => crate::spinner::ease_at(&ease::INOUT, x),
            Ez::Lin => x,
            Ez::Back => {
                let (s, y) = (1.4, x - 1.);
                1. + (s + 1.) * y * y * y + s * y * y
            }
        }
    }
}

/// `e` at `(dt − delay) / dur` (ms), clamped.
pub(crate) fn sh(dt: f64, delay: f64, dur: f64, e: Ez) -> f64 {
    e.at((dt - delay) / dur)
}

// ── the pen (§2) ──────────────────────────────────────────────────────

/// The glow: a radial alpha falloff (stops `0:1, .18:.8, .36:.5, .55:.24,
/// .75:.08, 1:0`), drawn in a 2n px square and sized by the matrix.
pub(crate) const GLOW_PATH: &str = "spin/glow.svg";

/// The glow's stops (offset, alpha): spinners/NOTES.md v2 §2.
const GLOW_STOPS: [(f64, f64); 6] = [(0., 1.), (0.18, 0.8), (0.36, 0.5), (0.55, 0.24), (0.75, 0.08), (1., 0.)];

/// The glow's alpha `u` of the way out (0 centre, 1 edge).
pub(crate) fn glow_at(u: f64) -> f64 {
    GLOW_STOPS.windows(2).find(|w| u <= w[1].0).map_or(0., |w| lp(w[0].1, w[1].1, (u - w[0].0) / (w[1].0 - w[0].0)))
}

/// GPUI draws a monochrome sprite (an SVG's alpha mask) through text's
/// contrast and gamma correction (gpui-wgpu's `fs_mono_sprite`:
/// `apply_contrast_and_gamma_correction`, gamma 1.8, grayscale contrast
/// 1, both on the mask and by the colour's brightness), so a mask's faint
/// alpha comes out up to three times stronger: on bella the glow's tail
/// measured 0.13 where the mock (and its stops) have 0.05. Where that
/// renderer draws (Linux), the glow's tile is cut through the inverse, in
/// one of [`GLOW_BANDS`] bands of the mark's brightness; elsewhere (not
/// measured) the plain one.
pub(crate) const GLOW_BANDS: usize = 8;
const GLOW_CUTS: [&str; GLOW_BANDS] = [
    "spin/glow~0.svg",
    "spin/glow~1.svg",
    "spin/glow~2.svg",
    "spin/glow~3.svg",
    "spin/glow~4.svg",
    "spin/glow~5.svg",
    "spin/glow~6.svg",
    "spin/glow~7.svg",
];

/// A glow's sprite: [`GLOW_PATH`] or one of its cuts. Tests.
#[cfg(test)]
pub(crate) fn is_glow(path: &str) -> bool {
    path == GLOW_PATH || GLOW_CUTS.contains(&path)
}

/// What GPUI's mono sprite shader makes of mask sample `s` for a colour of
/// brightness `b` (REC. 601 of its sRGB): the shader's arithmetic, with
/// its default gamma (1.8) ratios and grayscale contrast (1).
pub(crate) fn mono(s: f64, b: f64) -> f64 {
    const N13: f64 = 65536. / (255. * 255.) * 4.;
    const N24: f64 = 256. / 255. * 4.;
    let g = [0.1469 / 4. * N13, -0.8911 / 4. * N24, 1.4644 / 4. * N13, -0.3234 / 4. * N24];
    let k = (4. * (0.75 - b)).clamp(0., 1.);
    let c = s * (k + 1.) / (s * k + 1.);
    let corr = (g[0] * b + g[1]) * c + (g[2] * b + g[3]);
    c + c * (1. - c) * corr
}

/// The mask sample [`mono`] turns into `t` (it rises with `s`).
pub(crate) fn mono_inv(t: f64, b: f64) -> f64 {
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..40 {
        let m = (lo + hi) / 2.;
        if mono(m, b) < t { lo = m } else { hi = m }
    }
    (lo + hi) / 2.
}

/// A colour's brightness as the shader reads it.
fn brightness(c: Hsla) -> f64 {
    let c = Rgba::from(c);
    f64::from(0.30 * c.r + 0.59 * c.g + 0.11 * c.b)
}

/// The glow's sprite for colour `c` on this platform.
pub(crate) fn glow_path(c: Hsla) -> &'static str {
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        GLOW_CUTS[((brightness(c) * GLOW_BANDS as f64) as usize).min(GLOW_BANDS - 1)]
    } else {
        GLOW_PATH
    }
}

/// The glow's SVG: its stops as given (`band` none), or cut through
/// [`mono_inv`] at the middle of brightness band `band`, 25 of them.
fn glow_svg(band: Option<usize>) -> String {
    let stops: String = match band {
        None => GLOW_STOPS.iter().map(|&(o, a)| format!(r##"<stop offset="{o}" stop-color="#000" stop-opacity="{a}"/>"##)).collect(),
        Some(k) => (0..=24)
            .map(|i| {
                let u = f64::from(i) / 24.;
                let a = mono_inv(glow_at(u), (k as f64 + 0.5) / GLOW_BANDS as f64);
                format!(r##"<stop offset="{u:.4}" stop-color="#000" stop-opacity="{a:.4}"/>"##)
            })
            .collect(),
    };
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><defs><radialGradient id="g" cx="32" cy="32" r="32" gradientUnits="userSpaceOnUse">{stops}</radialGradient></defs><rect width="64" height="64" fill="url(#g)"/></svg>"##
    )
}
/// A solid square (a pip off the pixel grid).
pub(crate) const DOT_PATH: &str = "spin/dot.svg";
/// The pen's floor: nothing fainter is drawn.
const FLOOR: f32 = 0.012;

/// The sprites this file writes (`glyph::Sprites` serves them).
pub(crate) fn svg(path: &str) -> Option<String> {
    match path {
        GLOW_PATH => Some(glow_svg(None)),
        p if GLOW_CUTS.contains(&p) => Some(glow_svg(GLOW_CUTS.iter().position(|q| *q == p))),
        DOT_PATH => Some(r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8"><rect width="8" height="8" fill="#000"/></svg>"##.into()),
        _ => None,
    }
}

/// A shape a family turns: its sprite (one SVG a size) and its rects
/// about its centre (what [`raster`] puts on whole pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub(crate) path: &'static str,
    pub(crate) rects: &'static [[f32; 4]],
}

/// `c` at `a` of its alpha.
pub(crate) fn alpha(c: Hsla, a: f32) -> Hsla {
    Hsla { a: c.a * a, ..c }
}

/// A family's pen through a change (engine2.js `Pen`): everything at `k`
/// of its alpha, scaled `sc` about the box's centre and moved (`ox`,
/// `oy`); glows at `gk` more (the surface and the scheme). At rest: 1, 1,
/// 0, 0.
pub(crate) struct Fx<'a> {
    pub(crate) pen: &'a mut dyn Pen,
    pub(crate) n: f32,
    pub(crate) k: f32,
    pub(crate) sc: f32,
    pub(crate) ox: f32,
    pub(crate) oy: f32,
    pub(crate) gk: f32,
}

impl<'a> Fx<'a> {
    pub(crate) fn new(pen: &'a mut dyn Pen, n: f32, gk: f32) -> Self {
        Fx { pen, n, k: 1., sc: 1., ox: 0., oy: 0., gk }
    }

    pub(crate) fn reset(&mut self) {
        (self.k, self.sc, self.ox) = (1., 1., 0.);
    }

    fn x(&self, x: f32) -> f32 {
        (x - self.n / 2.) * self.sc + self.n / 2. + self.ox
    }

    fn y(&self, y: f32) -> f32 {
        (y - self.n / 2.) * self.sc + self.n / 2. + self.oy
    }

    /// A quad, `a` of `c`'s alpha (`paint_quad`: on device pixels).
    pub(crate) fn q(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla, a: f32) {
        let a = a * self.k;
        if a < FLOOR || w <= 0. || h <= 0. {
            return;
        }
        let (x0, y0) = (self.x(x), self.y(y));
        self.pen.quad(x0, y0, self.x(x + w) - x0, self.y(y + h) - y0, alpha(c, a));
    }

    /// A `t` px frame: four quads.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, c: Hsla, a: f32) {
        if a * self.k < FLOOR {
            return;
        }
        self.q(x, y, w, t, c, a);
        self.q(x, y + h - t, w, t, c, a);
        self.q(x, y + t, t, h - 2. * t, c, a);
        self.q(x + w - t, y + t, t, h - 2. * t, c, a);
    }

    /// The glow: radius `r` round (`cx`, `cy`), `a` at its centre.
    pub(crate) fn glow(&mut self, cx: f32, cy: f32, r: f32, c: Hsla, a: f32) {
        let a = a * self.k * self.gk;
        if a < FLOOR || r <= 0. {
            return;
        }
        let at = Place { cx: self.x(cx), cy: self.y(cy), rot: 0., sc: r * self.sc / self.n };
        self.pen.sprite_at(SharedString::new_static(glow_path(c)), 2. * self.n, at, alpha(c, a));
    }

    /// A solid square `size` px centred on (`cx`, `cy`), off the pixel
    /// grid (a sprite cut at `base` px, scaled).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dot(&mut self, cx: f32, cy: f32, size: f32, base: f32, c: Hsla, a: f32) {
        let a = a * self.k;
        if a < FLOOR || size <= 0. {
            return;
        }
        let at = Place { cx: self.x(cx), cy: self.y(cy), rot: 0., sc: size * self.sc / base };
        self.pen.sprite_at(SharedString::new_static(DOT_PATH), base, at, alpha(c, a));
    }

    /// `shape` turned `rot` and scaled `sc` about (`cx`, `cy`): its sprite,
    /// or at 10 px under 1.5 device pixels a px (where a turned 2 px arm
    /// reads soft) on whole device pixels ([`raster`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn turned(&mut self, shape: Shape, cx: f32, cy: f32, rot: f32, sc: f32, c: Hsla, a: f32) {
        let a = a * self.k;
        if a < FLOOR {
            return;
        }
        let (x, y, s) = (self.x(cx), self.y(cy), sc * self.sc);
        let dev = self.pen.scale();
        if self.n < LIFE && dev < 1.5 {
            let (bx, by) = ((x * dev).floor(), (y * dev).floor());
            for &(i, j, w) in raster(shape, self.n, x, y, rot, s, dev).iter() {
                self.pen.quad((bx + i as f32) / dev, (by + j as f32) / dev, w as f32 / dev, 1. / dev, alpha(c, a));
            }
            return;
        }
        self.pen.sprite_at(SharedString::new_static(shape.path), 2. * self.n, Place { cx: x, cy: y, rot, sc: s }, alpha(c, a));
    }
}

/// [`Fx`] as a pen: the app's marks drawn through a change (scaled,
/// shaken, faded) as the families' forms are.
impl Pen for Fx<'_> {
    fn quad(&mut self, x: f32, y: f32, w: f32, h: f32, c: Hsla) {
        self.q(x, y, w, h, c, 1.);
    }

    fn sprite(&mut self, path: SharedString, x: f32, y: f32, s: f32, c: Hsla) {
        self.sprite_at(path, s, Place { cx: x + s / 2., cy: y + s / 2., rot: 0., sc: 1. }, c);
    }

    fn sprite_at(&mut self, path: SharedString, s: f32, at: Place, c: Hsla) {
        if c.a * self.k < FLOOR {
            return;
        }
        let at = Place { cx: self.x(at.cx), cy: self.y(at.cy), rot: at.rot, sc: at.sc * self.sc };
        self.pen.sprite_at(path, s, at, alpha(c, self.k));
    }

    fn scale(&self) -> f32 {
        self.pen.scale()
    }
}

/// A raster's cache key: the shape, the turn (1/40 rad), the scale
/// (1/32), the device scale and the centre's quarter of a device pixel.
type RasterKey = (&'static str, i32, i32, u32, u8, u8);

/// A pose on whole pixels: its runs, `(x, y, width)` in device pixels.
type Runs = Rc<[(i32, i32, i32)]>;

thread_local! {
    /// The turned shapes on whole pixels (about 300 poses a shape at 1×).
    static RASTERS: RefCell<HashMap<RasterKey, Runs>> = RefCell::new(HashMap::new());
}

/// `shape` turned `rot` and scaled `sc` about (`x`, `y`) (px in the `n` px
/// box), on the device-pixel grid of scale `dev`: each device pixel it
/// covers at least half of (sampled 4 × 4), as runs `(i, j, w)` from the
/// centre's pixel. The turn is rounded to 1/40 rad, the scale to 1/32 and
/// the centre to a quarter of a device pixel, and each pose is cut once
/// (engine2.js `raster`).
pub(crate) fn raster(shape: Shape, n: f32, x: f32, y: f32, rot: f32, sc: f32, dev: f32) -> Rc<[(i32, i32, i32)]> {
    let (qr, qs) = ((rot * 40.).round(), (sc * 32.).round());
    let quarter = |v: f32| (((v * dev - (v * dev).floor()) * 4.).round() as u8).min(4);
    let (fx, fy) = (quarter(x), quarter(y));
    let key = (shape.path, qr as i32, qs as i32, dev.to_bits(), fx, fy);
    if let Some(r) = RASTERS.with(|m| m.borrow().get(&key).cloned()) {
        return r;
    }
    let (rot, sc) = (qr / 40., qs / 32.);
    let (sin, cos) = rot.sin_cos();
    let r = ((n * 0.75 + 2.) * dev).ceil() as i32;
    let inside = |px: f32, py: f32| {
        let (ux, uy) = ((px * cos + py * sin) / sc, (-px * sin + py * cos) / sc);
        shape.rects.iter().any(|q| ux >= q[0] && ux < q[0] + q[2] && uy >= q[1] && uy < q[1] + q[3])
    };
    let (ofx, ofy) = (f32::from(fx) / 4., f32::from(fy) / 4.);
    let mut runs = Vec::new();
    if sc > 0. {
        for j in -r..r {
            let mut run = None;
            for i in -r..=r {
                let mut k = 0;
                if i < r {
                    for u in 0..4 {
                        for v in 0..4 {
                            let px = (i as f32 - ofx + (u as f32 + 0.5) / 4.) / dev;
                            let py = (j as f32 - ofy + (v as f32 + 0.5) / 4.) / dev;
                            k += u32::from(inside(px, py));
                        }
                    }
                }
                match (k >= 8, run) {
                    (true, None) => run = Some(i),
                    (false, Some(i0)) => {
                        runs.push((i0, j, i - i0));
                        run = None;
                    }
                    _ => {}
                }
            }
        }
    }
    let runs: Rc<[(i32, i32, i32)]> = runs.into();
    RASTERS.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 3000 {
            m.clear();
        }
        m.insert(key, runs.clone());
    });
    runs
}

// ── what every family shares ──────────────────────────────────────────

/// Needs you pings every 1.5 s, each 0.9 s long, five of them, then holds.
pub(crate) const PING_EVERY: f64 = 1500.;
pub(crate) const PING_LEN: f64 = 900.;
pub(crate) const PINGS: f64 = 5.;
/// Needs you is still from here (6.9 s).
pub(crate) const NEEDS_LIFE: f64 = (PINGS - 1.) * PING_EVERY + PING_LEN;

/// The ping going out `since` ms after needs you came: 0..1 of it.
pub(crate) fn ping_at(since: Option<f64>) -> Option<f64> {
    let since = since.filter(|s| *s >= 0.)?;
    let i = (since / PING_EVERY).floor();
    if i >= PINGS {
        return None;
    }
    let u = (since - i * PING_EVERY) / PING_LEN;
    (u < 1.).then_some(u)
}

/// A square going out from the figure's edge to its reach's (the box
/// and half again), fading.
pub(crate) fn ping(fx: &mut Fx<'_>, u: Option<f64>, c: Hsla) {
    let Some(u) = u else { return };
    let n = f64::from(fx.n);
    let (m, h) = (n / 2., lp(n / 2. + 2., n, Ez::Out.at(u)));
    let w = if u < 0.4 { 2. } else { 1. };
    fx.frame((m - h) as f32, (m - h) as f32, (2. * h) as f32, (2. * h) as f32, w, c, (0.9 * (1. - u) * (1. - u)) as f32);
}

/// What a needs-you figure does besides: its ping, whether it is still
/// live, its recoil (px out) and its breath (0..1 dimmer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Beat {
    pub(crate) u: Option<f64>,
    pub(crate) live: bool,
    pub(crate) kick: f32,
    pub(crate) breath: f32,
}

pub(crate) fn needs_beat(since: Option<f64>) -> Beat {
    let u = ping_at(since);
    let live = since.is_some_and(|s| (0. ..NEEDS_LIFE).contains(&s));
    let kick = u.filter(|u| *u < 0.4).map_or(0., |u| 2. * (1. - Ez::Out.at(u / 0.4)));
    let breath = if live { 0.5 - 0.5 * (TAU * since.unwrap_or(0.) / PING_EVERY).cos() } else { 0. };
    Beat { u, live, kick: kick as f32, breath: breath as f32 }
}

/// Text being written (every family's streaming): three lines left to
/// right from `x0` at `ys`, `w` wide and `h` high, `u` of the way through
/// a write (none: the still, lines of falling length).
#[allow(clippy::too_many_arguments)]
pub(crate) fn lines3(fx: &mut Fx<'_>, x0: f32, ys: [f32; 3], w: f32, h: f32, u: Option<f64>, c: Hsla, cx: f32) {
    let Some(u) = u else {
        for (i, k) in [1., 0.7, 0.4].into_iter().enumerate() {
            fx.q(x0, ys[i], (w * k).round(), h, c, 0.9);
        }
        return;
    };
    let fade = 1. - sh(u, 0.8, 0.2, Ez::In);
    for (i, k) in [1., 0.72, 0.9].into_iter().enumerate() {
        let p = cl((u - i as f64 * 0.25) / 0.25);
        if p <= 0. {
            continue;
        }
        // In f64, as the mock's (f32 rounds a half-pixel the other way).
        let len = (f64::from(w) * p * k).max(1.) as f32;
        let fade = fade as f32;
        fx.q(x0, ys[i], len, h, c, 0.55 * fade);
        if p < 1. {
            fx.q(x0 + (len - h).max(0.), ys[i], len.min(h), h, c, fade);
            fx.glow(x0 + len, ys[i] + h / 2., cx * 1.2, c, 0.6 * fade);
        }
    }
}

/// An outcome's mark written to `p`, in its 16 px frame (the family's) at
/// `ring` of its strength; a done tick `hot` (1: lit `ok` … 0: at rest).
#[allow(clippy::too_many_arguments)]
pub(crate) fn mark(fx: &mut Fx<'_>, fam: &dyn Family, o: Outcome, p: f32, tones: Tones, hot: f32, ring: f32) {
    let col = tones.of(o, hot);
    let n = fx.n;
    if n >= LIFE
        && let Some(l) = o.frame()
        && l * ring >= FLOOR
    {
        fam.frame16(fx, alpha(col, l * ring));
    }
    crate::spinner::mark(fx, n, o, p, col);
}

// ── a site's form, and its change (§5) ────────────────────────────────

/// A state change in progress: from what, in what colour, since when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Turn {
    pub(crate) from: Show,
    pub(crate) old: Hsla,
    pub(crate) at: Instant,
}

/// What a site shows: its state, its colours, its glow's share (the
/// surface and the scheme), when needs you came (its pings), and a
/// change on its way in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Form {
    pub(crate) n: f32,
    pub(crate) show: Show,
    pub(crate) ink: Ink,
    pub(crate) tones: Tones,
    pub(crate) gk: f32,
    pub(crate) since: Option<Instant>,
    pub(crate) turn: Option<Turn>,
    /// Drawn still whatever the level (as last seen: Tool's still, dim, no
    /// glow).
    pub(crate) hold: bool,
}

/// A surface's share of the glow (NOTES v2 §2): cards, blocks, the
/// composer's cell and the agent rail 1; the rail, the tabs and the top
/// bar 0.8; worker chips 0.45.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Card,
    Chrome,
    Chip,
}

impl Surface {
    /// Its glow on `ground`: halved on paper (a light ground).
    pub(crate) fn glow(self, ground: Hsla) -> f32 {
        let k = match self {
            Surface::Card => 1.,
            Surface::Chrome => 0.8,
            Surface::Chip => 0.45,
        };
        if ground.l > 0.6 { k * 0.5 } else { k }
    }
}

/// The kinds of change (§5's table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Form to form, both moving (Reduced: stills, 120 ms).
    Fade,
    /// Onto a mark from a form that was not working (the app's settle).
    Settle,
    /// Work done: it runs faster, shrinks, goes `ok`; the tick lands.
    Resolve,
    /// Failed, denied: it stops, goes `err`, is shaken out.
    Break,
    /// Cancelled, limit: it coasts to a stop as its light drains.
    Wind,
    /// Needs you: the crosshair closes in.
    Lockon,
    /// Queued to working: it arrives from 40 % in a glow.
    Ignite,
}

/// A mark starts writing this long after the work goes (done).
const SETTLE: f64 = 110.;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// Which change `from` → `to` is at `level`, and how long it runs
/// (engine2.js `transOf`). None: no change (Off, or the same state).
pub(crate) fn kind(from: Show, to: Show, level: Level) -> Option<(Kind, Duration)> {
    if level == Level::Off || from == to {
        return None;
    }
    if level == Level::Reduced {
        return Some((Kind::Fade, QUICK));
    }
    let work = |s: Show| matches!(s, Show::Pat(p) if p.work());
    let d = |v: u64| Duration::from_millis(v);
    Some(match to {
        Show::Mark(o) if !work(from) && !matches!(from, Show::Pat(Pat::Needs | Pat::Reconnect)) => {
            (Kind::Settle, if o == Outcome::Done { d(40 + 400) + GLOW } else { d(40) + BASE })
        }
        Show::Mark(Outcome::Done) => (Kind::Resolve, d(110 + 400) + GLOW),
        Show::Mark(Outcome::Failed | Outcome::Denied) => (Kind::Break, d(520)),
        Show::Mark(_) => (Kind::Wind, d(520)),
        Show::Pat(Pat::Needs) => (Kind::Lockon, d(280)),
        _ if from == Show::Pat(Pat::Queued) && work(to) => (Kind::Ignite, d(440)),
        _ => (Kind::Fade, d(180)),
    })
}

/// It moves on its own in a round 2 family (every form but needs you,
/// which moves while its pings last).
pub(crate) fn moves(p: Pat) -> bool {
    p != Pat::Needs
}

/// The instant a site is drawn at, on the window's clock, and how: its
/// level, and whether the forms move (ambient: Full, not low power, the
/// link up).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Now {
    pub(crate) at: Instant,
    pub(crate) epoch: Instant,
    pub(crate) level: Level,
    pub(crate) ambient: bool,
}

impl Now {
    fn ms(&self, t: Instant) -> f64 {
        if t >= self.epoch { ms(t - self.epoch) } else { -ms(self.epoch - t) }
    }
}

/// The change `f` is in now, if one is on its way in.
pub(crate) fn active(f: &Form, now: &Now) -> Option<(Kind, Show)> {
    let now = &pending(f, now);
    let t = f.turn?;
    let (kind, dur) = kind(t.from, f.show, now.level)?;
    let dt = now.ms(now.at) - now.ms(t.at);
    (0. ..ms(dur)).contains(&dt).then_some((kind, t.from))
}

/// `now`, for `f`: a change born after it is drawn at its birth, its
/// first frame. The app's frame samples the clock as a change arrives,
/// the layer's paint in that frame floors it to the grid's tick before
/// (Shady #127 P2-1): there, the old form going out and the next tick
/// wanted, never the new state at rest first.
fn pending(f: &Form, now: &Now) -> Now {
    match f.turn {
        Some(t) if t.at > now.at && kind(t.from, f.show, now.level).is_some() => Now { at: t.at, ..*now },
        _ => *now,
    }
}

/// `f` drawn now, and whether it still moves on its own: a form that
/// moves (ambient), needs you while it pings, a change on its way in
/// (the next tick wanted). Engine2.js `renderSite2`.
pub(crate) fn render(pen: &mut dyn Pen, fam: &dyn Family, f: &Form, clock: Clock, now: &Now) -> bool {
    let now = &pending(f, now);
    let mut fx = Fx::new(pen, f.n, f.gk);
    let tau = |t: Instant| now.ambient.then(|| clock.tau(now.ms(t)));
    let t_now = tau(now.at).filter(|_| !f.hold);
    // How long needs you has been up (none: not ambient, or not known).
    let since = f.since.filter(|_| now.ambient).map(|s| now.ms(now.at) - now.ms(s));
    let moving = now.ambient
        && !f.hold
        && match f.show {
            Show::Pat(Pat::Needs) => since.is_some_and(|s| s < NEEDS_LIFE),
            Show::Pat(p) => moves(p),
            Show::Mark(_) => false,
        };
    let Some((turn, (kind, dur))) = f.turn.and_then(|t| kind(t.from, f.show, now.level).map(|k| (t, k))) else {
        state(&mut fx, fam, f.show, t_now, since, f.ink, f.tones, clock);
        return moving;
    };
    let dt = now.ms(now.at) - now.ms(turn.at);
    if dt >= ms(dur) {
        state(&mut fx, fam, f.show, t_now, since, f.ink, f.tones, clock);
        return moving;
    }
    let (from, to, c) = (turn.from, f.show, f.n / 2.);
    let ink_from = Ink { mark: turn.old, ground: f.ink.ground };
    let t_at = tau(turn.at);
    let n = f.n;
    match kind {
        Kind::Ignite => {
            fx.k = (1. - sh(dt, 0., 110., Ez::Out)) as f32;
            state(&mut fx, fam, from, None, None, ink_from, f.tones, clock);
            fx.reset();
            fx.glow(c, c, n * 0.95, f.ink.mark, (0.85 * (1. - sh(dt, 70., 370., Ez::Out))) as f32);
            fx.k = sh(dt, 0., 110., Ez::Out) as f32;
            fx.sc = lp(0.4, 1., Ez::Back.at(dt / 280.)) as f32;
            state(&mut fx, fam, to, t_now, since, f.ink, f.tones, clock);
            fx.reset();
        }
        Kind::Resolve => {
            let k = sh(dt, 0., 170., Ez::In);
            let ok = f.tones.ok;
            if k < 1. {
                fx.k = (1. - k) as f32;
                fx.sc = (1. - 0.7 * k) as f32;
                let ink = Ink { mark: crate::motion::mix(ink_from.mark, ok, k as f32), ..ink_from };
                state(&mut fx, fam, from, t_at.map(|t| t + dt * (1. + 3. * k)), None, ink, f.tones, clock);
                fx.reset();
            }
            let m = dt - SETTLE;
            if m >= 0. {
                let hot = (1. - sh(m, 400., ms(GLOW), Ez::Out)) as f32;
                fx.glow(c, c, n * 0.9, ok, (0.95 * (1. - sh(m, 0., 620., Ez::Out))) as f32);
                fx.sc = lp(1.5, 1., Ez::Out.at(m / 260.)) as f32;
                let Show::Mark(o) = to else { unreachable!() };
                mark(&mut fx, fam, o, sh(m, 0., ms(BASE), Ez::Lin) as f32, f.tones, hot, 1.);
                fx.reset();
            }
        }
        Kind::Break => {
            let amp = if n >= LIFE { 2.5 } else { 2. } * (1. - dt / 230.).max(0.);
            let err = f.tones.err;
            fx.ox = (amp * (TAU * dt / 76.).sin()) as f32;
            fx.glow(c, c, n * 0.95, err, (0.75 * (1. - sh(dt, 0., 440., Ez::Out))) as f32);
            fx.k = (1. - sh(dt, 50., 190., Ez::In)) as f32;
            state(&mut fx, fam, from, t_at, None, Ink { mark: err, ..ink_from }, f.tones, clock);
            fx.k = 1.;
            let Show::Mark(o) = to else { unreachable!() };
            mark(&mut fx, fam, o, sh(dt, 90., ms(BASE), Ez::Lin) as f32, f.tones, 0., sh(dt, 90., ms(QUICK), Ez::Out) as f32);
            fx.reset();
        }
        Kind::Wind => {
            let coast = t_at.map(|t| t + 170. * (1. - (-dt / 170.).exp()) * 1.6);
            let Show::Mark(o) = to else { unreachable!() };
            let tone = f.tones.of(o, 0.);
            fx.k = (1. - sh(dt, 120., 300., Ez::In)) as f32;
            fx.sc = (1. - 0.1 * sh(dt, 0., 420., Ez::Out)) as f32;
            let ink = Ink { mark: crate::motion::mix(ink_from.mark, tone, sh(dt, 0., 260., Ez::Out) as f32), ..ink_from };
            state(&mut fx, fam, from, coast, None, ink, f.tones, clock);
            fx.reset();
            mark(&mut fx, fam, o, sh(dt, 230., ms(BASE), Ez::Lin) as f32, f.tones, 0., sh(dt, 230., ms(QUICK), Ez::Out) as f32);
        }
        Kind::Lockon => {
            fx.k = (1. - sh(dt, 0., 120., Ez::Out)) as f32;
            state(&mut fx, fam, from, t_now, since, ink_from, f.tones, clock);
            fx.reset();
            fx.k = sh(dt, 0., 120., Ez::Out) as f32;
            fx.sc = lp(1.55, 1., Ez::Out.at(dt / 240.)) as f32;
            state(&mut fx, fam, to, t_now, since, f.ink, f.tones, clock);
            fx.reset();
        }
        Kind::Settle => {
            fx.k = (1. - sh(dt, 0., ms(QUICK), Ez::Out)) as f32;
            state(&mut fx, fam, from, None, None, ink_from, f.tones, clock);
            fx.reset();
            let Show::Mark(o) = to else { unreachable!() };
            let hot = if o == Outcome::Done { (1. - sh(dt, 440., ms(GLOW), Ez::Out)) as f32 } else { 0. };
            mark(&mut fx, fam, o, sh(dt, 40., ms(BASE), Ez::Lin) as f32, f.tones, hot, sh(dt, 40., ms(QUICK), Ez::Out) as f32);
        }
        Kind::Fade => {
            let p = sh(dt, 0., ms(dur), Ez::InOut);
            fx.k = (1. - p) as f32;
            state(&mut fx, fam, from, t_now, None, ink_from, f.tones, clock);
            fx.reset();
            fx.k = p as f32;
            fx.sc = if t_now.is_none() { 1. } else { (0.88 + 0.12 * p) as f32 };
            state(&mut fx, fam, to, t_now, since, f.ink, f.tones, clock);
            fx.reset();
        }
    }
    true
}

/// A state as a family draws it (engine2.js `drawState`): a mark at rest,
/// or the family's form at `t` (none: its still).
#[allow(clippy::too_many_arguments)]
pub(crate) fn state(fx: &mut Fx<'_>, fam: &dyn Family, s: Show, t: Option<f64>, since: Option<f64>, ink: Ink, tones: Tones, clock: Clock) {
    match s {
        Show::Mark(o) => mark(fx, fam, o, 1., tones, 0., 1.),
        Show::Pat(p) => fam.draw(fx, p, &At::of(clock, t, since.filter(|_| p == Pat::Needs)), ink),
    }
}

// ── the edge light (§7) ───────────────────────────────────────────────

/// A rail row's left edge (`vertical`) or a tab's top: a 2 px bar `len`
/// px long that the state lights (spinners/NOTES.md "Port spec v2" §7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lane {
    pub(crate) len: f32,
    pub(crate) vertical: bool,
    /// The state (none: one with no light).
    pub(crate) show: Option<Show>,
    pub(crate) ink: Ink,
    /// The row already shows a bar (selected, the current tab): only the
    /// bands, in this colour.
    pub(crate) lit: Option<Hsla>,
    pub(crate) tones: Tones,
    /// When needs you came.
    pub(crate) since: Option<Instant>,
    pub(crate) turn: Option<Turn>,
}

/// The light's four bands, head first (`motion.rs` `SWEEP_LEVELS`: the
/// TUI's `█ ▓ ▒ ░`).
const LANE_BANDS: [f64; 4] = [1., 0.66, 0.4, 0.2];
/// An outcome's flash on the bar: its strength and how long it decays.
const FLASH: f64 = 0.85;
const FLASH_LEN: f64 = 620.;

/// `l` drawn now (engine2.js `drawLane`), and whether it still moves (the
/// layer's next tick): working, a dim bar (none where the row shows its
/// own) and four bands running along it on the site's clock (a tool 1.5 s
/// a lap, workers too, streaming 0.9 s; thinking sweeps out over 2.2 s,
/// easing, and starts again); still, a steady bar. Needs you: the whole
/// bar lit, breathing while the pings last. An outcome straight from work
/// or needs you: a flash of its colour, decaying over 620 ms (done: from
/// 110 ms, as its mark). Reduced and Off: still, no flash.
pub(crate) fn lane(pen: &mut dyn Pen, l: &Lane, clock: Clock, now: &Now) -> bool {
    let len = f64::from(l.len);
    let mut fx = Fx::new(pen, 0., 1.);
    let mut q = |x: f64, w: f64, c: Hsla, a: f64| {
        let (x0, x1) = (x.clamp(0., len), (x + w).clamp(0., len));
        if x1 > x0 {
            let (x0, w) = (x0 as f32, (x1 - x0) as f32);
            if l.vertical { fx.q(0., x0, 2., w, c, a as f32) } else { fx.q(x0, 0., w, 2., c, a as f32) }
        }
    };
    let Some(show) = l.show else { return false };
    let full = now.level == Level::Full;
    if let (Some(turn), Show::Mark(o), true) = (l.turn, show, full)
        && matches!(turn.from, Show::Pat(p) if p.work() || p == Pat::Needs)
    {
        let dt = now.ms(now.at) - now.ms(turn.at);
        let delay = if o == Outcome::Done { SETTLE } else { 0. };
        if dt < delay + FLASH_LEN {
            q(0., len, l.tones.of(o, 1.), FLASH * (1. - sh(dt, delay, FLASH_LEN, Ez::Out)));
            return true;
        }
    }
    let t = now.ambient.then(|| clock.tau(now.ms(now.at)));
    match show {
        Show::Pat(p) if p.work() => {
            let col = l.lit.unwrap_or(l.ink.mark);
            if l.lit.is_none() {
                q(0., len, col, 0.16);
            }
            let Some(t) = t else {
                if l.lit.is_none() {
                    q(0., len, col, 0.3);
                }
                return false;
            };
            let band = crate::spinner::round(len / 7.).clamp(4., 12.);
            let lap = match p {
                Pat::Stream => 900.,
                Pat::Think => 2200.,
                _ => 1500.,
            };
            let u = if p == Pat::Think { 0.5 - 0.5 * (std::f64::consts::PI * frac(t / lap)).cos() } else { frac(t / lap) };
            let head = (len + band * 5.) * u;
            for (i, a) in LANE_BANDS.into_iter().enumerate() {
                q(head - band * (i as f64 + 1.), band, col, a);
            }
            true
        }
        Show::Pat(Pat::Needs) => {
            let since = l.since.filter(|_| now.ambient).map(|s| now.ms(now.at) - now.ms(s));
            let b = needs_beat(since);
            q(0., len, l.ink.mark, 1. - 0.45 * f64::from(b.breath));
            b.live
        }
        _ => false,
    }
}
