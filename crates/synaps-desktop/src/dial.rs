//! The NOW section's speedometer: the output's tok/s on an analogue dial,
//! a flat, square reading of a tach (the 911's, the GT-R's): a dark face,
//! a long 270° sweep from the lower left, heavy major ticks and thin
//! minor ones, few upright numerals, a unit plate (`×100 tok/s`), a
//! redline band from the model's recent peak to the top of the scale, a
//! slim needle from a square hub, a hollow ghost square at the turn's
//! average. The odometer and the trip readout are text, drawn by the
//! section ([`crate::rail_stats`]).
//!
//! **Drawn with quads and sprites only**, never a GPUI path (a path costs
//! a full-window MSAA pass on every frame it is on): a tick, a band
//! segment and the needle are sprites ([`svg`]: one atlas tile each, at
//! any turn), drawn turned on the spinners' pen ([`Pen::sprite_at`]).
//!
//! **The range** ([`top_for`]): the first of 1, 1.5, 2, 3, 4, 5, 6, 8 or
//! 10 times a power of ten at or above 1.1 times the model's recent peak:
//! the fastest call desk timed for that model ([`note`], [`peak`]), kept in
//! memory per model id on the window's thread for this run, decaying with
//! a half-life of [`HALF_LIFE`] (a call slower than the decayed peak keeps
//! the peak's clock; a faster one is the new peak). Before any call is
//! timed: [`DEFAULT_TOP`].
//!
//! **What it reads** ([`Needle`]), like a car's: a call's live rate while
//! it streams; in a turn with none streaming (a tool's run, the wait for
//! the next call's first token, a pause, a call's first half second), the
//! rate it last read live (its call's real rate once its `Usage` says it)
//! held [`crate::pace::HOLD`], then idle revs ([`IDLE`] of the sweep, never
//! 0); the turn ended, or the session as last seen: off, 0.
//!
//! **The needle** ([`Chase`]): `shown += (target − shown) × (1 − e^(−dt/τ))`,
//! τ = 280 ms ([`TAU`]; settling down to idle revs or off, [`FALL`]), in
//! fractions of the sweep, from wherever it is when the target moves (the
//! section's 4 Hz tick, its draw at the hold's end): no overshoot, no
//! jitter. At Full (the numbers as last seen too) it is the beat layer's
//! ([`Site`]): a stepped frame replays the app's and the section's cached
//! frames and paints only the needle and its hub over them, on the
//! quarter-beat grid, only while it moves (a step is half a degree; within
//! a quarter of one it snaps and stops: no wake at rest, none while it
//! holds or idles). Reduced, Off, low power: no easing, the needle at its
//! target in the section's frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::forms::alpha;
use crate::spinner::{Pen, Place};
use crate::theme::Palette;

// ── the range ────────────────────────────────────────────────────────────

/// The top of the scale before any call of the model is timed.
pub(crate) const DEFAULT_TOP: f64 = 200.;
/// No scale is shorter.
const MIN_TOP: f64 = 10.;
const LADDER: [f64; 9] = [1., 1.5, 2., 3., 4., 5., 6., 8., 10.];

/// The scale's top for a rate: the first [`LADDER`] step times a power of
/// ten at or above 1.1 × `rate`.
pub(crate) fn top_for(rate: f64) -> f64 {
    let want = (rate * 1.1).max(MIN_TOP);
    if !want.is_finite() {
        return DEFAULT_TOP;
    }
    let p = 10f64.powi(want.log10().floor() as i32);
    LADDER.iter().map(|m| m * p).find(|t| *t >= want * (1. - 1e-12)).unwrap_or(10. * p)
}

/// The scale's top for the model's peak (none: [`DEFAULT_TOP`]).
pub(crate) fn top_of(peak: Option<f64>) -> f64 {
    peak.map_or(DEFAULT_TOP, top_for)
}

// ── the peak, per model ──────────────────────────────────────────────────

/// A peak halves in this long: an hour on, a call half as fast is the
/// range again.
pub(crate) const HALF_LIFE: Duration = Duration::from_secs(30 * 60);

/// The fastest call timed, and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Peak {
    value: f64,
    at: Instant,
}

impl Peak {
    /// Its value at `now`, decayed.
    pub(crate) fn now(&self, now: Instant) -> f64 {
        let halves = now.saturating_duration_since(self.at).as_secs_f64() / HALF_LIFE.as_secs_f64();
        self.value * 0.5f64.powf(halves)
    }
}

/// `p` after a call timed at `rate`: the call if it is at or over the
/// decayed peak, else the peak as it was (its clock runs on).
pub(crate) fn noted(p: Option<Peak>, rate: f64, now: Instant) -> Option<Peak> {
    if !(rate.is_finite() && rate > 0.) {
        return p;
    }
    match p {
        Some(p) if p.now(now) > rate => Some(p),
        _ => Some(Peak { value: rate, at: now }),
    }
}

thread_local! {
    /// The window thread's peaks, by model id ([`key`]), for this run.
    static PEAKS: RefCell<HashMap<String, Peak>> = RefCell::default();
}

/// A model's id as the peaks keep it: `anthropic/m` is `m` (the default
/// provider's alias); another provider's `m` is another model.
fn key(model: &str) -> String {
    model.strip_prefix("anthropic/").unwrap_or(model).to_string()
}

/// A call of `model` ended timed at `rate` tok/s.
pub(crate) fn note(model: &str, rate: f64, now: Instant) {
    PEAKS.with(|t| {
        let mut t = t.borrow_mut();
        let k = key(model);
        if let Some(p) = noted(t.get(&k).copied(), rate, now) {
            t.insert(k, p);
        }
    });
}

/// `model`'s peak at `now`, decayed; none timed yet.
pub(crate) fn peak(model: &str, now: Instant) -> Option<f64> {
    PEAKS.with(|t| t.borrow().get(&key(model)).map(|p| p.now(now)))
}

// ── the scale ────────────────────────────────────────────────────────────

/// The scale for a top: its major step, the unit its numerals count in,
/// the minor ticks a major step holds, and the numerals drawn (each at
/// its fraction of the sweep).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Scale {
    pub(crate) top: f64,
    pub(crate) step: f64,
    pub(crate) unit: f64,
    pub(crate) subs: u32,
    pub(crate) labels: Vec<(f64, String)>,
}

impl Scale {
    /// Major steps.
    pub(crate) fn majors(&self) -> u32 {
        (self.top / self.step).round() as u32
    }

    /// The unit plate: `×100 tok/s`, or `tok/s` counting in ones.
    pub(crate) fn unit_text(&self) -> String {
        if self.unit <= 1. { "tok/s".into() } else { format!("×{} tok/s", self.unit.round() as u64) }
    }

    /// `v` tok/s as a fraction of the sweep (pinned at its ends).
    pub(crate) fn frac(&self, v: f64) -> f64 {
        if self.top > 0. && v.is_finite() { (v / self.top).clamp(0., 1.) } else { 0. }
    }
}

/// The scale to `top`: a major step of 1, 2 or 5 times a power of ten
/// (whole numerals in its unit) giving 3 to 8 steps, units first; a dial
/// under 90 px of radius with more than six numerals draws every other.
pub(crate) fn scale(top: f64, narrow: bool) -> Scale {
    let e0 = top.log10().floor() as i32;
    let mut found = None;
    'm: for m in [1., 2., 5.] {
        for e in (e0 - 2..=e0).rev() {
            let step = m * 10f64.powi(e);
            let n = top / step;
            if (n - n.round()).abs() < 1e-9 && (3..=8).contains(&(n.round() as i64)) {
                found = Some((m, step, 10f64.powi(e)));
                break 'm;
            }
        }
    }
    let (m, step, unit) = found.unwrap_or((1., top / 4., 1.));
    let n = (top / step).round() as u32;
    let every = if narrow && n + 1 > 6 && n.is_multiple_of(2) { 2 } else { 1 };
    let labels = (0..=n)
        .filter(|i| i % every == 0)
        .map(|i| (f64::from(i) / f64::from(n), format!("{}", (f64::from(i) * step / unit).round() as u64)))
        .collect();
    Scale { top, step, unit: unit.max(1.), subs: if m == 2. { 4 } else { 5 }, labels }
}

// ── the needle's motion ──────────────────────────────────────────────────

/// The needle's time constant.
pub(crate) const TAU: Duration = Duration::from_millis(280);
/// Half a degree of the sweep: the needle's step.
pub(crate) const STEP: f64 = 0.5 / SWEEP_DEG as f64;
/// Within a quarter of a degree of its target it is there.
pub(crate) const SNAP: f64 = STEP / 2.;

/// Idle revs: a turn runs, no call streams, the last live rate's hold
/// over (a fraction of the sweep).
pub(crate) const IDLE: f64 = 0.10;
/// Settling to idle revs, or off: slower than it rises.
pub(crate) const FALL: Duration = Duration::from_millis(1500);

/// What the needle reads, like a car's: a call's live rate; the turn
/// running but nothing streaming (a tool's run, the wait for the next
/// call's first token, a pause), the last live rate held for
/// [`crate::pace::HOLD`], then idle revs; no turn running, or the session
/// detached, off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Needle {
    Live(f64),
    Held(f64),
    Idle,
    Off,
}

impl Needle {
    /// The rate it reads, live or held (tok/s).
    pub(crate) fn rate(self) -> Option<f64> {
        match self {
            Needle::Live(r) | Needle::Held(r) => Some(r),
            Needle::Idle | Needle::Off => None,
        }
    }

    /// Its fraction of `scale`'s sweep.
    pub(crate) fn frac(self, scale: &Scale) -> f64 {
        match self {
            Needle::Live(r) | Needle::Held(r) => scale.frac(r),
            Needle::Idle => IDLE,
            Needle::Off => 0.,
        }
    }

    /// Its time constant from `from` toward `to`: [`TAU`] (a live or held
    /// rate either way, a rise to idle revs); [`FALL`] settling down to
    /// idle revs or off.
    pub(crate) fn tau(self, from: f64, to: f64) -> Duration {
        match self {
            Needle::Idle | Needle::Off if to < from => FALL,
            _ => TAU,
        }
    }
}

/// The needle, damped toward its target (fractions of the sweep).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Chase {
    from: f64,
    at: Instant,
    pub(crate) to: f64,
    /// Its time constant toward `to` ([`Needle::tau`]).
    pub(crate) tau: Duration,
}

impl Chase {
    pub(crate) fn rest(v: f64, now: Instant) -> Chase {
        Chase { from: v, at: now, to: v, tau: TAU }
    }

    fn raw(&self, t: Instant) -> f64 {
        let dt = t.saturating_duration_since(self.at).as_secs_f64();
        self.to + (self.from - self.to) * (-dt / self.tau.as_secs_f64()).exp()
    }

    /// Where it shows at `t` (within [`SNAP`] of its target: there).
    pub(crate) fn at(&self, t: Instant) -> f64 {
        let v = self.raw(t);
        if (v - self.to).abs() < SNAP { self.to } else { v }
    }

    /// A new target at `now`, `tau` its time constant: from where it
    /// shows then.
    pub(crate) fn aim(&mut self, to: f64, now: Instant, tau: Duration) {
        if to != self.to || tau != self.tau {
            *self = Chase { from: self.at(now), at: now, to, tau };
        }
    }

    /// How long from `t` until it has moved a step on (the next paint
    /// worth a wake), or, a step or less from its target, until it is
    /// there: each move no bigger than the one before (a step that would
    /// leave under a snap's worth goes half way: its snap no bigger);
    /// none: settled.
    pub(crate) fn next(&self, t: Instant) -> Option<Duration> {
        let d = (self.raw(t) - self.to).abs();
        if d < SNAP {
            return None;
        }
        let tau = self.tau.as_secs_f64();
        let wait = if d > STEP {
            let left = if d - STEP >= SNAP { d - STEP } else { d / 2. };
            tau * (d / left).ln()
        } else {
            tau * (d / SNAP).ln() + 0.001
        };
        Some(Duration::from_secs_f64(wait.max(0.)))
    }

    /// Rising: where it showed 50, 100 and 150 ms before `t`, each with its
    /// alpha (the faint trailing sweep); none falling or still.
    pub(crate) fn trail(&self, t: Instant) -> Vec<(f64, f32)> {
        let now = self.at(t);
        if self.to <= now + STEP {
            return Vec::new();
        }
        [(50, 0.22), (100, 0.14), (150, 0.07)]
            .into_iter()
            .filter_map(|(ms, a)| {
                let v = self.at(t.checked_sub(Duration::from_millis(ms))?.max(self.at));
                (v < now - STEP).then_some((v, a))
            })
            .collect()
    }
}

// ── the geometry ─────────────────────────────────────────────────────────

/// The sweep, degrees: from the lower left (−135° off 12 o'clock) over
/// the top to the lower right.
pub(crate) const SWEEP_DEG: f32 = 270.;
const START_DEG: f32 = -135.;
/// Around the rim: the band, the ghost.
const M: f32 = 14.;
const MAJOR_LEN: f32 = 10.;
const MINOR_LEN: f32 = 5.;
const HUB: f32 = 12.;
/// The readouts: the odometer's and the trip's heights, and between.
pub(crate) const ODO_H: f32 = 20.;
pub(crate) const TRIP_H: f32 = 16.;
const READ_GAP: f32 = 4.;
/// The odometer's caption (whose rate it reads): its line, and its
/// widest (`no call boundaries`: 18 mono characters at 12 px).
pub(crate) const CAP_H: f32 = 16.;
pub(crate) const CAP_W: f32 = 18. * 0.6 * 12.;

/// The dial's box: its radius (the ticks' outer ends), width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geo {
    pub(crate) r: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

impl Geo {
    /// The dial for a rail `rail` px wide: radius 84 under 280, 96 under
    /// 380, 104 from 380.
    pub(crate) fn of(rail: f32) -> Geo {
        let r = if rail < 280. {
            84.
        } else if rail < 380. {
            96.
        } else {
            104.
        };
        let g = Geo { r, w: 2. * (r + M), h: 0. };
        Geo { h: (g.trip_y() + TRIP_H + 4.).round(), ..g }
    }

    /// Fewer numerals.
    pub(crate) fn narrow(&self) -> bool {
        self.r < 90.
    }

    pub(crate) fn centre(&self) -> (f32, f32) {
        (self.w / 2., M + self.r)
    }

    /// Fraction `f` of the sweep, radians clockwise from 12 o'clock.
    pub(crate) fn angle(f: f64) -> f32 {
        (START_DEG + SWEEP_DEG * f.clamp(0., 1.) as f32).to_radians()
    }

    /// The point at fraction `f`, `r` px from the centre.
    pub(crate) fn at(&self, f: f64, r: f32) -> (f32, f32) {
        let (cx, cy) = self.centre();
        let a = Self::angle(f);
        (cx + r * a.sin(), cy - r * a.cos())
    }

    /// Numerals' centres: inside the ticks.
    pub(crate) fn numeral_r(&self) -> f32 {
        self.r - MAJOR_LEN - 12.
    }

    /// The unit plate's centre: above the hub.
    pub(crate) fn unit_at(&self) -> (f32, f32) {
        let (cx, cy) = self.centre();
        (cx, cy - 0.42 * self.r)
    }

    /// The odometer's centre line, and the trip readout's top.
    pub(crate) fn odo_y(&self) -> f32 {
        self.centre().1 + 0.5 * self.r + 2.
    }

    /// The caption's top: under the odometer, where its widest clears the
    /// sweep's feet. They run down the ends' rays (as far out as down,
    /// give or take the band's segment, 8 px across them): it sits where
    /// the rays are wider than it, or under the band's last segment,
    /// whichever is higher.
    pub(crate) fn cap_y(&self) -> f32 {
        let cy = self.centre().1;
        let under_odo = self.odo_y() + ODO_H / 2. + 2.;
        let inside = cy + CAP_W / 2. + 10.;
        let under_feet = cy + std::f32::consts::FRAC_1_SQRT_2 * (self.r + 3. + 4.) + 1.5 + 3.;
        under_odo.max(inside.min(under_feet)).ceil()
    }

    pub(crate) fn trip_y(&self) -> f32 {
        self.cap_y() + CAP_H + READ_GAP
    }

    /// The needle: its length from the hub, its tail behind it.
    pub(crate) fn needle_len(&self) -> f32 {
        (0.86 * self.r).round()
    }

    fn tail(&self) -> f32 {
        (0.16 * self.r).round()
    }

    /// The needle sprite's square (its centre the hub).
    fn needle_tile(&self) -> f32 {
        2. * (self.needle_len() + 2.)
    }
}

// ── the look ─────────────────────────────────────────────────────────────

/// The dial's colours, from the theme's roles: the face its deepest
/// surface, the scale in ink (dim at rest), the band the danger colour,
/// the needle the danger text (a step off the face at rest), the hub the
/// track colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) face: Hsla,
    pub(crate) major: Hsla,
    pub(crate) minor: Hsla,
    pub(crate) numeral: Hsla,
    pub(crate) band: Hsla,
    pub(crate) needle: Hsla,
    pub(crate) hub: Hsla,
    pub(crate) ghost: Hsla,
}

/// The darker of the panel's ground and the canvas: the face.
pub(crate) fn face_of(p: &Palette) -> Hsla {
    if crate::theme::luminance_hsla(p.canvas) < crate::theme::luminance_hsla(p.chrome) { p.canvas } else { p.chrome }
}

impl Look {
    pub(crate) fn of(p: &Palette, rest: bool) -> Look {
        let face = face_of(p);
        let dim = |c: Hsla| if rest { crate::motion::mix(face, c, 0.6) } else { c };
        Look {
            face,
            major: if rest { p.dim_ch } else { p.ink },
            minor: dim(p.dim_ch),
            numeral: if rest { p.dim_ch } else { p.ink },
            band: dim(p.err_mark_ch),
            needle: dim(p.err_ch),
            hub: p.edge,
            ghost: p.prose_ch,
        }
    }
}

// ── the drawing ──────────────────────────────────────────────────────────

pub(crate) const MAJOR: &str = "dial/major.svg";
pub(crate) const MINOR: &str = "dial/minor.svg";
pub(crate) const BAND: &str = "dial/band.svg";
const TICK_TILE: f32 = 12.;
const BAND_TILE: f32 = 8.;
/// The band's segments are this far apart along the arc (degrees); each
/// is longer, so they meet.
const BAND_STEP_DEG: f32 = 2.5;

fn needle_path(g: &Geo) -> SharedString {
    format!("dial/needle-{}.svg", g.r.round() as u32).into()
}

/// The face, on `pen` at the box's origin: the face plate, the band from
/// `peak` to the top, the ticks, the ghost at `ghost` tok/s. (The
/// numerals, the unit plate and the readouts are text, drawn over it.)
pub(crate) fn face(pen: &mut dyn Pen, g: &Geo, s: &Scale, peak: Option<f64>, ghost: Option<f64>, look: &Look) {
    pen.quad(0., 0., g.w, g.h, look.face);
    if let Some(from) = peak.filter(|p| *p > 0. && *p < s.top).map(|p| s.frac(p)) {
        let n = ((1. - from) as f32 * SWEEP_DEG / BAND_STEP_DEG).ceil().max(1.) as u32;
        for i in 0..=n {
            let f = from + (1. - from) * f64::from(i) / f64::from(n);
            let (x, y) = g.at(f, g.r + 3.);
            pen.sprite_at(BAND.into(), BAND_TILE, Place { cx: x, cy: y, rot: Geo::angle(f), sc: 1. }, look.band);
        }
    }
    let all = s.majors() * s.subs;
    for i in 0..=all {
        let f = f64::from(i) / f64::from(all.max(1));
        let major = i % s.subs == 0;
        let (path, len, c) = if major { (MAJOR, MAJOR_LEN, look.major) } else { (MINOR, MINOR_LEN, look.minor) };
        let (x, y) = g.at(f, g.r - len / 2.);
        pen.sprite_at(path.into(), TICK_TILE, Place { cx: x, cy: y, rot: Geo::angle(f), sc: 1. }, c);
    }
    if let Some(v) = ghost {
        let (x, y) = g.at(s.frac(v), g.r + 9.);
        hollow(pen, x - 3.5, y - 3.5, 7., look.ghost);
    }
}

/// A hollow square: four 1 px quads.
pub(crate) fn hollow(pen: &mut dyn Pen, x: f32, y: f32, n: f32, c: Hsla) {
    pen.quad(x, y, n, 1., c);
    pen.quad(x, y + n - 1., n, 1., c);
    pen.quad(x, y + 1., 1., n - 2., c);
    pen.quad(x + n - 1., y + 1., 1., n - 2., c);
}

/// The moving part, on `pen` at the box's origin: the trail's faint
/// needles, the needle at fraction `v`, the hub over it.
pub(crate) fn needle(pen: &mut dyn Pen, g: &Geo, v: f64, trail: &[(f64, f32)], look: &Look) {
    let (cx, cy) = g.centre();
    let (path, tile) = (needle_path(g), g.needle_tile());
    for &(t, a) in trail {
        pen.sprite_at(path.clone(), tile, Place { cx, cy, rot: Geo::angle(t), sc: 1. }, alpha(look.needle, a));
    }
    pen.sprite_at(path, tile, Place { cx, cy, rot: Geo::angle(v), sc: 1. }, look.needle);
    pen.quad(cx - HUB / 2., cy - HUB / 2., HUB, HUB, look.hub);
}

/// The sprites' SVGs (the app's [`crate::glyph::Sprites`] serves them):
/// a tick a bar along its tile's height, the band's segment one along
/// its width, the needle (pointing up, its hub the tile's centre) a slim
/// taper with a short counterweight.
pub(crate) fn svg(path: &str) -> Option<String> {
    let doc = |s: f32, body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{s}" height="{s}" viewBox="0 0 {s} {s}">{body}</svg>"#)
    };
    match path {
        MAJOR => Some(doc(TICK_TILE, r##"<rect x="4.75" y="1" width="2.5" height="10" fill="#000"/>"##.into())),
        MINOR => Some(doc(TICK_TILE, r##"<rect x="5.5" y="3.5" width="1" height="5" fill="#000"/>"##.into())),
        BAND => Some(doc(BAND_TILE, r##"<rect x="0" y="2.5" width="8" height="3" fill="#000"/>"##.into())),
        _ => {
            let r: f32 = path.strip_prefix("dial/needle-")?.strip_suffix(".svg")?.parse().ok()?;
            let g = Geo { r, w: 0., h: 0. };
            let (s, len, tail) = (g.needle_tile(), g.needle_len(), g.tail());
            let c = s / 2.;
            let pts = [(c - 0.5, c - len), (c + 0.5, c - len), (c + 1.75, c), (c + 2.5, c + tail), (c - 2.5, c + tail), (c - 1.75, c)];
            let d: Vec<String> = pts.iter().map(|(x, y)| format!("{x} {y}")).collect();
            Some(doc(s, format!(r##"<path d="M{}Z" fill="#000"/>"##, d.join(" L"))))
        }
    }
}

// ── the beat layer's site ────────────────────────────────────────────────

/// The needle as the beat layer paints it ([`crate::motion::Motion::paint_beats`]):
/// the box's origin (under its clip), its geometry, motion and colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Site {
    pub(crate) origin: Point<Pixels>,
    pub(crate) mask: ContentMask<Pixels>,
    pub(crate) geo: Geo,
    pub(crate) chase: Chase,
    pub(crate) look: Look,
}

impl Site {
    /// Its paint at `t`, and the wait to its next step (none: settled).
    pub(crate) fn paint(&self, pen: &mut dyn Pen, t: Instant) -> Option<Duration> {
        needle(pen, &self.geo, self.chase.at(t), &self.chase.trail(t), &self.look);
        self.chase.next(t)
    }

    /// Still: at its target (low power, the layer off).
    pub(crate) fn still(&self, pen: &mut dyn Pen) {
        needle(pen, &self.geo, self.chase.to, &[], &self.look);
    }
}

#[cfg(test)]
#[path = "dial_tests.rs"]
mod tests;
