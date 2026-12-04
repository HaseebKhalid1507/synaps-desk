//! The NOW section's speedometer: the output's tok/s on an analogue dial,
//! a flat, square reading of a tach (the 911's, the GT-R's), in its "GT"
//! look (dial-oomph, Take 4, Haseeb 12-04 04:15; it replaced Take 2, Lit):
//! a dark face, a long 270° sweep from the lower left, heavy major ticks
//! and thin minor ones that light in the accent behind the reading (red
//! past the model's recent peak), few upright numerals, a unit plate
//! (`×100 tok/s`), a redline band from the peak to the top (breathing
//! while a call streams over the peak), a weighted needle with a square
//! counterweight on a square hub with a pin, a tell-tale (the live
//! reading's recent high), a peak lamp over the unit plate, a hollow ghost
//! square at the turn's average. The odometer and the trip readout are
//! text, drawn by the section ([`crate::rail_stats`]); the odometer's
//! number rolls, one whole line, when whose rate it reads changes
//! ([`Roll`]). Flat palette colour only: no ring, no bloom, no gradient,
//! no radius.
//!
//! **Drawn with quads and sprites only**, never a GPUI path (a path costs
//! a full-window MSAA pass on every frame it is on): a tick, a band
//! segment, the tell-tale and the needle are sprites ([`svg`]: one atlas
//! tile each, at any turn), drawn turned on the spinners' pen
//! ([`Pen::sprite_at`]); the roll's two lines are glyphs.
//!
//! **The range** ([`top_for`]): the first of 1, 1.5, 2, 3, 4, 5, 6, 8 or
//! 10 times a power of ten at or above 1.1 times the model's recent peak:
//! the fastest call desk timed for that model ([`note`], [`peak`]), kept in
//! memory per model id on the window's thread for this run, decaying with
//! a half-life of [`HALF_LIFE`] (a call slower than the decayed peak keeps
//! the peak's clock; a faster one is the new peak, and if it beat one the
//! lamp flashes and the unit plate reads `PEAK n` for [`PLATE`]). Before
//! any call is timed: [`DEFAULT_TOP`].
//!
//! **What it reads** ([`Needle`]), like a car's: a call's live rate while
//! it streams; in a turn with none streaming (a tool's run, the wait for
//! the next call's first token, a pause, a call's first half second), the
//! rate it last read live (its call's real rate once its `Usage` says it)
//! held [`crate::pace::HOLD`], then idle revs ([`IDLE`] of the sweep, never
//! 0); the turn ended, or the session as last seen: off, 0.
//!
//! **It dims only when the turn is done** (Haseeb 12-04, 03:40; the
//! context-meter notes' delta to the dial-oomph spec): two levels, no
//! third. Through a turn, tool runs, the wait for the next call and pauses
//! included, the face's backlight, the ticks, the numerals, the band, the
//! needle's colour, the odometer's digits and the lit ticks are at full
//! ([`Look`]'s `[1]`); the turn done (or the session not running), one step
//! down (`[0]`, about 60 %). The ticks stay lit behind the needle, at idle
//! revs too (dark only through the self-test); they go out and fall asleep
//! behind the needle and the face steps down when the turn ends: the
//! moment the needle may go to 0. The level steps with the section's draw
//! at the turn's start and end; nothing fades.
//!
//! **The needle** ([`Chase`]): a spring in closed form (its place and speed
//! a function of time, re-aimed from wherever it is): weighted toward a
//! live or held rate ([`WEIGHTED`]: about 8° past a first reading, then
//! settled; never under idle revs mid-turn), its target nudged by the
//! flutter while live ([`FLUTTER`] of the latest quarter second's rate off
//! the window's: the real spread, never noise; the odometer keeps the
//! reading); critically damped to idle revs ([`START`] at a turn's start,
//! [`SETTLE`] after a call); the turn over, to 0 on [`END`], through the
//! peg and back once ([`TAP`] of how far: one tap), then still. At a
//! turn's start, before any reading, the self-test: up to the top and back
//! to idle revs ([`Chase::ignite`]), the ticks flashing as it passes, none
//! lit (decoration, never a rate: the odometer still says the last
//! call's). At Full it is the beat layer's ([`Site`]): a stepped frame
//! replays the app's and the section's cached frames and paints only what
//! differs from the section's frame ([`Bake`]) and the needle over them,
//! on the quarter-beat grid, only while something moves (the needle a
//! half-degree step, the light, the self-test, the tell-tale, the lamp's
//! decay, the pulse over the peak, the roll): no wake at rest, none while
//! it holds or idles. Reduced, Off, low power: no motion (no self-test,
//! flutter, pulse, tap or roll); everything at its value in the section's
//! frame ([`Drive::rested`]).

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

/// The fastest call timed, and when; whether it beat a peak before it
/// (a new peak: the lamp's flash, the plate's `PEAK n`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Peak {
    value: f64,
    at: Instant,
    beat: bool,
}

/// A new peak's plate: `PEAK n` over the unit plate this long.
pub(crate) const PLATE: Duration = Duration::from_secs(2);
/// A new peak's lamp: lit, then fading, this long at most.
const FLASH_LEN: Duration = Duration::from_millis(2500);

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
        p => Some(Peak { value: rate, at: now, beat: p.is_some() }),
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

/// `model`'s new peak (a call that beat the one before it) and when, while
/// its lamp may show at `now` ([`FLASH_LEN`]); none else.
pub(crate) fn new_peak(model: &str, now: Instant) -> Option<(f64, Instant)> {
    PEAKS.with(|t| t.borrow().get(&key(model)).filter(|p| p.beat && now >= p.at && now < p.at + FLASH_LEN).map(|p| (p.value, p.at)))
}

/// The unit plate reads `PEAK n` at `now`: `model`'s new peak, under
/// [`PLATE`] old.
pub(crate) fn plate(model: &str, now: Instant) -> Option<f64> {
    new_peak(model, now).filter(|(_, at)| now < *at + PLATE).map(|(v, _)| v)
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

/// Half a degree of the sweep: the needle's step.
pub(crate) const STEP: f64 = 0.5 / SWEEP_DEG as f64;
/// Within a quarter of a degree of its target it is there.
pub(crate) const SNAP: f64 = STEP / 2.;

/// Idle revs: a turn runs, no call streams, the last live rate's hold
/// over (a fraction of the sweep).
pub(crate) const IDLE: f64 = 0.10;
/// Over the top it stops here (a rate past the scale raises the scale).
pub(crate) const PEG_TOP: f64 = 1.03;

/// A spring: its natural frequency (rad/s) and damping ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gait {
    pub(crate) w: f64,
    pub(crate) z: f64,
}

/// Toward a live or held rate: weighted, about 8 % of its swing past a
/// first reading, settled in about a second.
pub(crate) const WEIGHTED: Gait = Gait { w: 13.5, z: 0.62 };
/// To idle revs at a turn's start, no call ended yet (critically damped).
pub(crate) const START: Gait = Gait { w: 9., z: 1. };
/// To idle revs after a call (critically damped: never under).
pub(crate) const SETTLE: Gait = Gait { w: 4.2, z: 1. };
/// The turn over, to 0: through the peg and back by [`TAP`] of how far
/// (one tap), then at rest.
pub(crate) const END: Gait = Gait { w: 6., z: 0.6 };
pub(crate) const TAP: f64 = 0.2;
/// The flutter: while live, the needle's target leans this share of the
/// latest quarter second's rate off the window's (a fraction of the
/// scale), at most to [`FLUTTER_TOP`].
pub(crate) const FLUTTER: f64 = 0.16;
pub(crate) const FLUTTER_TOP: f64 = 1.02;
/// The self-test's sweep up (critically damped: 98 % at its turn).
pub(crate) const SWEEP_UP: Gait = Gait { w: 13., z: 1. };
/// The self-test: up from the turn's start this long, then back to idle
/// revs; the ring dark until this long after the start.
pub(crate) const IGN_UP: Duration = Duration::from_millis(460);
pub(crate) const IGN_LEN: Duration = Duration::from_millis(1200);
/// A tick's flash as the self-test passes fades with this time constant,
/// and is gone this long after.
const WAVE_TAU: f64 = 0.16;
const WAVE_TAIL: Duration = Duration::from_millis(520);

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

    /// A turn runs: the dial at its in-turn brightness (it dims only once
    /// the turn is done, or the session is not running).
    pub(crate) fn on(self) -> bool {
        self != Needle::Off
    }

    /// Its spring: [`WEIGHTED`] to a rate; to idle revs [`START`] before
    /// any call of the turn `ended`, [`SETTLE`] after; [`END`] to 0.
    pub(crate) fn gait(self, ended: bool) -> Gait {
        match self {
            Needle::Live(_) | Needle::Held(_) => WEIGHTED,
            Needle::Idle if !ended => START,
            Needle::Idle => SETTLE,
            Needle::Off => END,
        }
    }

    /// The lowest it may show on its way to `to`: a rate's spring swings
    /// past its reading, never under idle revs (nor under a reading under
    /// them); the critically damped ones never pass their target anyway;
    /// to 0, the peg (it taps it: [`TAP`]).
    pub(crate) fn floor(self, to: f64) -> f64 {
        match self {
            Needle::Live(_) | Needle::Held(_) => to.min(IDLE),
            Needle::Idle | Needle::Off => 0.,
        }
    }
}

/// One aim of a spring, in closed form: from `from` at speed `v0` (sweeps a
/// second) at `at`, toward `to`; shown between `lo` and `hi`; on [`END`],
/// past the peg shown [`TAP`] of how far, this side (the tap).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    from: f64,
    v0: f64,
    at: Instant,
    to: f64,
    gait: Gait,
    lo: f64,
    hi: f64,
}

impl Spring {
    fn new(from: f64, v0: f64, at: Instant, to: f64, gait: Gait, floor: f64) -> Spring {
        let (mut lo, mut hi) = (floor.max(0.).min(from), PEG_TOP.max(from));
        // Critically damped: never past its target (its own side kept).
        if gait.z >= 1. {
            if from >= to {
                lo = lo.max(to);
            } else {
                hi = hi.min(to);
            }
        }
        Spring { from, v0, at, to, gait, lo, hi }
    }

    fn rest(v: f64, at: Instant) -> Spring {
        Spring { from: v, v0: 0., at, to: v, gait: WEIGHTED, lo: v, hi: v }
    }

    /// It taps the peg (to 0 on [`END`]): its first pass through 0 and
    /// its way back (seconds after `at`). Between them it shows [`TAP`] of
    /// how far past it is, this side (one tap); from its way back, at 0.
    fn tap(&self) -> Option<(f64, f64)> {
        if self.gait != END || self.to != 0. || self.from <= 0. {
            return None;
        }
        let (w, z) = (self.gait.w, self.gait.z);
        let wd = w * (1. - z * z).sqrt();
        let (a, b) = (self.from, (self.v0 + z * w * self.from) / wd);
        let c = (b.atan2(a) + std::f64::consts::FRAC_PI_2) / wd;
        Some((c, c + std::f64::consts::PI / wd))
    }

    /// Past the peg at `t`: the tap's share of it.
    fn tapped(&self, t: Instant) -> bool {
        self.tap().is_some_and(|(c, _)| t.saturating_duration_since(self.at).as_secs_f64() >= c)
    }

    /// Its place and speed at `t`, unbounded.
    fn raw(&self, t: Instant) -> (f64, f64) {
        let dt = t.saturating_duration_since(self.at).as_secs_f64();
        let (w, z, a, v0) = (self.gait.w, self.gait.z, self.from - self.to, self.v0);
        if z < 1. {
            let wd = w * (1. - z * z).sqrt();
            let b = (v0 + z * w * a) / wd;
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            (self.to + e * (a * c + b * s), e * ((b * wd - z * w * a) * c - (a * wd + z * w * b) * s))
        } else {
            let k = v0 + w * a;
            let e = (-w * dt).exp();
            (self.to + (a + k * dt) * e, (k - w * (a + k * dt)) * e)
        }
    }

    /// From `t` on, it never shows more than [`SNAP`] off its target: its
    /// swing's envelope is under it (and, critically damped, shrinking).
    fn settled(&self, t: Instant) -> bool {
        let dt = t.saturating_duration_since(self.at).as_secs_f64();
        let (w, z, a, v0) = (self.gait.w, self.gait.z, self.from - self.to, self.v0);
        if self.tap().is_some_and(|(_, back)| dt >= back) {
            true
        } else if z < 1. {
            let wd = w * (1. - z * z).sqrt();
            let b = (v0 + z * w * a) / wd;
            let k = if self.tapped(t) { TAP } else { 1. };
            k * (-z * w * dt).exp() * (a * a + b * b).sqrt() < SNAP
        } else {
            let (a, k) = (a.abs(), (v0 + w * a).abs());
            let peak = if k > 0. { (k - w * a) / (w * k) } else { 0. };
            dt >= peak && (a + k * dt) * (-w * dt).exp() < SNAP
        }
    }

    fn at(&self, t: Instant) -> f64 {
        if self.settled(t) {
            return self.to;
        }
        match self.raw(t).0 {
            x if self.tapped(t) => (TAP * x.abs()).min(self.hi),
            x => x.clamp(self.lo, self.hi),
        }
    }

    fn vel(&self, t: Instant) -> f64 {
        let (x, v) = self.raw(t);
        if self.settled(t) || x > self.hi {
            0.
        } else if self.tapped(t) {
            TAP * x.signum() * v
        } else if x < self.lo {
            0.
        } else {
            v
        }
    }
}

/// A turn's self-test: from its start, up to the top until [`IGN_UP`]
/// past it, then back to idle revs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ignition {
    pub(crate) start: Instant,
    /// Where and when it was seated (the section's draw at the turn's start).
    seat: Instant,
    from: f64,
    switch: Instant,
}

/// The needle on its springs (fractions of the sweep): `to` its reading,
/// its spring's target `by` (the flutter) off it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Chase {
    run: Spring,
    pub(crate) to: f64,
    by: f64,
    gait: Gait,
    /// The self-test, while it is this turn's: `run` its sweep up.
    pub(crate) ign: Option<Ignition>,
}

impl Chase {
    pub(crate) fn rest(v: f64, now: Instant) -> Chase {
        Chase { run: Spring::rest(v, now), to: v, by: 0., gait: WEIGHTED, ign: None }
    }

    /// The spring in force at `t` (the self-test's way back from its turn).
    fn phase(&self, t: Instant) -> Spring {
        match self.ign {
            Some(i) if t >= i.switch => Spring::new(self.run.at(i.switch), self.run.vel(i.switch), i.switch, self.to, self.gait, 0.),
            _ => self.run,
        }
    }

    /// Where it shows at `t`.
    pub(crate) fn at(&self, t: Instant) -> f64 {
        self.phase(t).at(t)
    }

    fn vel(&self, t: Instant) -> f64 {
        self.phase(t).vel(t)
    }

    /// At its reading for good from `t`.
    pub(crate) fn settled(&self, t: Instant) -> bool {
        self.ign.is_none_or(|i| t >= i.switch) && self.phase(t).settled(t)
    }

    /// Tests: [`Chase::aim_by`] with no flutter.
    #[cfg(test)]
    pub(crate) fn aim(&mut self, to: f64, now: Instant, gait: Gait, floor: f64) {
        self.aim_by(to, 0., now, gait, floor);
    }

    /// A new reading `to` at `now`, on `gait`, its spring's target `by`
    /// off it (the flutter: the reading is still `to`), shown no lower
    /// than `floor` on the way: from where it shows then, at the speed it
    /// has (a new reading ends the self-test). The same reading, flutter
    /// and spring go on as they were.
    pub(crate) fn aim_by(&mut self, to: f64, by: f64, now: Instant, gait: Gait, floor: f64) {
        if to != self.to || by != self.by || gait != self.gait {
            let run = Spring::new(self.at(now), self.vel(now), now, to + by, gait, floor);
            *self = Chase { run, to, by, gait, ign: None };
        }
    }

    /// The self-test of the turn that started at `start`, seated `now`
    /// (once a turn): up to the top until [`IGN_UP`] past the start, then
    /// back to idle revs. Its reading is idle revs throughout.
    pub(crate) fn ignite(&mut self, start: Instant, now: Instant) {
        if self.ign.is_some_and(|i| i.start == start) {
            return;
        }
        let from = self.at(now);
        let run = Spring::new(from, self.vel(now), now, 1., SWEEP_UP, 0.);
        *self = Chase { run, to: IDLE, by: 0., gait: START, ign: Some(Ignition { start, seat: now, from, switch: start + IGN_UP }) };
    }

    /// How long from `t` until it has moved a step on (the next paint
    /// worth a wake), or is at its reading for good (its last); none:
    /// settled.
    pub(crate) fn next(&self, t: Instant) -> Option<Duration> {
        if self.settled(t) {
            return None;
        }
        let x = self.at(t);
        (1..=64u32)
            .map(|k| crate::spinner::TICK * k)
            .find(|d| self.settled(t + *d) || (self.at(t + *d) - x).abs() >= STEP)
            .or(Some(crate::spinner::TICK * 64))
    }

    /// The first instant from `t` (within 8 s) it shows at or under `v`.
    fn first_under(&self, v: f64, t: Instant) -> Option<Instant> {
        let step = Duration::from_micros(4_167);
        (0..1920u32).map(|k| t + step * k).find(|u| self.at(*u) <= v)
    }

    /// The self-test's sweep up, when the front passes fractions in
    /// order ([`Passes`]).
    fn passes(&self) -> Option<Passes> {
        self.ign.map(|i| Passes { ign: i, up: self.run, s: i.seat, x: i.from })
    }
}

/// When the self-test's sweep passed each fraction, asked in rising order.
struct Passes {
    ign: Ignition,
    up: Spring,
    s: Instant,
    x: f64,
}

impl Passes {
    fn pass(&mut self, f: f64) -> Instant {
        if f <= self.ign.from {
            return self.ign.seat;
        }
        let step = Duration::from_micros(2_083);
        while self.x < f && self.s < self.ign.switch {
            self.s += step;
            self.x = self.x.max(self.up.at(self.s));
        }
        if self.x >= f { self.s.min(self.ign.switch) } else { self.ign.switch }
    }

    /// Its flash at `f` at `t` (0..1): from the pass, fading.
    fn wave(&mut self, f: f64, t: Instant) -> f32 {
        let at = self.pass(f);
        if t < at {
            return 0.;
        }
        let k = (-(t - at).as_secs_f64() / WAVE_TAU).exp();
        if k > 0.04 { k as f32 } else { 0. }
    }
}

// ── the light: the ticks lit to the reading ──────────────────────────────

/// The light's rise and fall (time constants), no overshoot.
const LIGHT_UP: f64 = 0.12;
const LIGHT_DOWN: f64 = 0.3;
/// Going out, a fraction of the sweep a second.
const OUT_RATE: f64 = 0.6;
/// Under this it is out.
const LIT_EPS: f64 = 0.012;

/// How far the scale is lit (a fraction of the sweep).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Light {
    /// Toward a live or held reading, eased.
    Ease { from: f64, at: Instant, to: f64 },
    /// No rate to read: lit to the needle (from `on`: dark through the
    /// self-test). Mid-turn it stays lit there (idle revs); the turn
    /// over, it goes out at `out`, as the needle passes under `floor`.
    Follow { floor: f64, out: Option<Instant>, on: Option<Instant> },
    /// Out, or going out from `from` at `at` (dark: nothing read yet).
    Out { from: f64, at: Instant },
}

impl Light {
    fn rest(v: f64, now: Instant) -> Light {
        Light::Ease { from: v, at: now, to: v }
    }

    pub(crate) fn at(&self, t: Instant, needle: &Chase) -> f64 {
        match *self {
            Light::Ease { from, at, to } => {
                let tau = if to > from { LIGHT_UP } else { LIGHT_DOWN };
                let v = to + (from - to) * (-t.saturating_duration_since(at).as_secs_f64() / tau).exp();
                if (v - to).abs() < SNAP { to } else { v }
            }
            Light::Follow { on: Some(o), .. } if t < o => 0.,
            Light::Follow { floor, out: Some(o), .. } if t >= o => (floor - OUT_RATE * (t - o).as_secs_f64()).max(0.),
            Light::Follow { floor, out: Some(_), .. } => needle.at(t).max(floor),
            Light::Follow { floor, out: None, .. } => {
                let x = needle.at(t);
                if x > floor { x } else { 0. }
            }
            Light::Out { from, at } => (from - OUT_RATE * t.saturating_duration_since(at).as_secs_f64()).max(0.),
        }
    }

    /// Still moving at `t`: the next quarter beat (dark through the
    /// self-test: when it lights).
    fn next(&self, t: Instant, needle: &Chase) -> Option<Duration> {
        let moving = match *self {
            Light::Follow { on: Some(o), .. } if t < o => return Some(o - t),
            Light::Ease { to, .. } => self.at(t, needle) != to,
            Light::Follow { floor, out: Some(o), .. } => t < o + Duration::from_secs_f64(floor / OUT_RATE),
            Light::Follow { out: None, .. } => false,
            Light::Out { from, at } => t < at + Duration::from_secs_f64(from / OUT_RATE),
        };
        moving.then_some(crate::spinner::TICK)
    }
}

// ── the tell-tale: the live reading's recent high ────────────────────────

/// It holds a high this long, then falls; with nothing read it goes out
/// this long after the reading left.
const TELL_HOLD: Duration = Duration::from_millis(1400);
/// Its fall, a fraction of the sweep a second (only while a call streams).
const TELL_FALL: f64 = 0.3;
/// It shows only this far over the reading; it fades in and out (τ).
const TELL_GAP: f64 = 0.012;
const TELL_TAU: f64 = 0.08;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tell {
    /// The high: a fraction of `top`'s sweep (a new scale keeps its rate).
    hi: f64,
    top: f64,
    /// Live: it falls from then to the reading.
    falls: Option<Instant>,
    /// The reading it stands over (live, held); none: nothing read.
    over: Option<f64>,
    /// Nothing read: it goes out then.
    gone: Option<Instant>,
    /// Its alpha at its aim.
    a0: f64,
    at: Instant,
    still: bool,
}

impl Tell {
    /// At reading `r`, nothing kept: a live one its high (held from now).
    fn rest(r: &Reading, now: Instant, still: bool) -> Tell {
        let falls = matches!(r.needle, Needle::Live(_)).then_some(now + TELL_HOLD);
        Tell { hi: r.to, top: r.top, falls, over: r.needle.rate().map(|_| r.to), gone: None, a0: 0., at: now, still }
    }

    fn hi_at(&self, t: Instant) -> f64 {
        match (self.falls, self.over) {
            (Some(f), Some(r)) if t > f => (self.hi - TELL_FALL * (t - f).as_secs_f64()).max(r),
            _ => self.hi,
        }
    }

    fn want(&self, t: Instant) -> bool {
        match self.over {
            Some(r) => self.hi_at(t) > r + TELL_GAP,
            None => self.gone.is_some_and(|g| t < g),
        }
    }

    /// When what it wants changes after its aim, if it does.
    fn switch(&self) -> Option<Instant> {
        match (self.over, self.falls) {
            (Some(r), Some(f)) if self.hi > r + TELL_GAP => {
                Some(f.max(self.at) + Duration::from_secs_f64((self.hi - r - TELL_GAP) / TELL_FALL))
            }
            (None, _) => self.gone.filter(|g| *g > self.at),
            _ => None,
        }
    }

    fn shown_a(&self, t: Instant) -> f64 {
        let w = |t: Instant| if self.want(t) { 1. } else { 0. };
        if self.still {
            return w(t);
        }
        let ease = |a: f64, w: f64, dt: Duration| {
            let v = w + (a - w) * (-dt.as_secs_f64() / TELL_TAU).exp();
            if (v - w).abs() < 0.02 { w } else { v }
        };
        let w0 = w(self.at);
        match self.switch() {
            Some(s) if t > s => ease(ease(self.a0, w0, s - self.at), w(t), t - s),
            _ => ease(self.a0, w0, t.saturating_duration_since(self.at)),
        }
    }

    /// Where it shows at `t` and its alpha; none out.
    pub(crate) fn at(&self, t: Instant) -> Option<(f64, f32)> {
        let a = self.shown_a(t);
        (a > 0.02).then(|| (self.hi_at(t), a as f32))
    }

    fn next(&self, t: Instant) -> Option<Duration> {
        if self.still {
            return None;
        }
        let tick = crate::spinner::TICK;
        let shown = self.want(t) || self.shown_a(t) > 0.;
        let falling = matches!((self.falls, self.over), (Some(f), Some(r)) if t >= f && self.hi_at(t) > r);
        if (falling && shown) || self.shown_a(t) != (if self.want(t) { 1. } else { 0. }) {
            return Some(tick);
        }
        // Standing, shown: its fall's start, or its going out.
        let due = match (self.falls, self.over, self.gone) {
            (Some(f), Some(_), _) if t < f => Some(f),
            (_, None, Some(g)) if t < g => Some(g),
            _ => None,
        };
        due.filter(|_| shown).map(|d| d - t)
    }

    /// A new reading at `now` (`was` the one before), on a scale to `top`:
    /// a live reading over the high is the new high, held [`TELL_HOLD`],
    /// then it falls to the reading (`still`: no fall, the reading); held,
    /// it stands; nothing read, it stands and goes out [`TELL_HOLD`] after
    /// the reading left (`still`: at once).
    fn aim(&mut self, r: &Reading, was: Needle, now: Instant, still: bool) {
        let a = self.shown_a(now);
        let hi = if r.top > 0. && self.top > 0. { self.hi_at(now) * self.top / r.top } else { self.hi_at(now) };
        let mut n = Tell { hi, top: r.top, falls: self.falls, over: self.over, gone: self.gone, a0: a, at: now, still };
        match r.needle {
            Needle::Live(_) => {
                // Over the high, or the last one out (nothing read since,
                // past its going out): a new high.
                if r.to >= hi || (self.over.is_none() && !self.want(now)) {
                    (n.hi, n.falls) = (r.to, Some(now + TELL_HOLD));
                } else {
                    n.falls = Some(self.falls.filter(|f| *f > now).unwrap_or(now));
                }
                if still && n.falls.is_some_and(|f| now >= f) {
                    n.hi = r.to;
                }
                (n.over, n.gone) = (Some(r.to), None);
            }
            Needle::Held(_) => (n.over, n.falls, n.gone) = (Some(r.to), None, None),
            Needle::Idle | Needle::Off => {
                (n.over, n.falls) = (None, None);
                if was.rate().is_some() {
                    n.gone = Some(now + TELL_HOLD);
                }
                if still {
                    n.gone = None;
                }
            }
        }
        *self = n;
    }
}

// ── the moving parts together ────────────────────────────────────────────

/// What the dial reads at a draw of the section: the needle's reading and
/// its fraction `to` on a scale to `top`; whether a call of the turn has
/// ended; the turn's start, heard live; whether a live rate is at or over
/// the model's peak (before this call); a new peak's instant; live, the
/// latest quarter second's rate off the window's (tok/s: the flutter's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reading {
    pub(crate) needle: Needle,
    pub(crate) to: f64,
    pub(crate) top: f64,
    pub(crate) ended: bool,
    pub(crate) start: Option<Instant>,
    pub(crate) red: bool,
    pub(crate) flash: Option<Instant>,
    pub(crate) spread: f64,
}

impl Reading {
    /// No turn, nothing read.
    pub(crate) fn off() -> Reading {
        Reading { needle: Needle::Off, to: 0., top: DEFAULT_TOP, ended: false, start: None, red: false, flash: None, spread: 0. }
    }

    /// The needle's target off its reading: live, the flutter
    /// ([`FLUTTER`] of the spread, on the scale; the target at most
    /// [`FLUTTER_TOP`], never under idle revs); else none.
    pub(crate) fn flutter(&self) -> f64 {
        if !matches!(self.needle, Needle::Live(_)) || self.top.is_nan() || self.top <= 0. || !self.spread.is_finite() {
            return 0.;
        }
        let to = (self.to + FLUTTER * self.spread / self.top).clamp(self.to.min(IDLE), FLUTTER_TOP.max(self.to));
        to - self.to
    }
}

/// The ticks awake (in a turn's colours) up to a fraction.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Front {
    /// A turn runs: all (the self-test wakes them as it sweeps up).
    Up,
    /// The turn over: asleep behind the needle as it falls.
    Falls {
        from: f64,
        at: Instant,
    },
    Down,
}

/// The dial's moving parts: the needle, the light, the tell-tale, the
/// ticks' front, the red (the live rate over the peak, since), a new
/// peak's flash. `still`: no motion (Reduced, Off).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Drive {
    pub(crate) chase: Chase,
    pub(crate) light: Light,
    pub(crate) tell: Tell,
    front: Front,
    kind: Needle,
    red: Option<Instant>,
    flash: Option<Instant>,
    still: bool,
}

/// The lamp: lit while the live rate is over the peak; a new peak's flash
/// full this long, then fading (τ); the unit plate reads `PEAK n` [`PLATE`].
const FLASH_FULL: f64 = 0.35;
const FLASH_TAU: f64 = 0.5;

impl Drive {
    /// At its reading at once (a switch, a first reading, or still), with
    /// no memory of another.
    pub(crate) fn rest(r: &Reading, now: Instant, still: bool) -> Drive {
        Drive {
            chase: Chase::rest(r.to, now),
            light: Light::rest(if r.needle.on() { r.to } else { 0. }, now),
            tell: Tell::rest(r, now, still),
            front: if r.needle.on() { Front::Up } else { Front::Down },
            kind: r.needle,
            red: r.red.then_some(now),
            flash: r.flash,
            still,
        }
    }

    /// A new reading at `now`, the same reading's going on: eased from
    /// where everything shows (`still`: there at once, the tell-tale's
    /// high kept).
    pub(crate) fn aim(&mut self, r: &Reading, now: Instant, still: bool) {
        if still {
            let (tell, was) = (self.tell, self.kind);
            *self = Drive::rest(r, now, true);
            self.tell = tell;
            self.tell.aim(r, was, now, true);
            return;
        }
        let was = self.kind;
        self.tell.aim(r, was, now, false);
        let before = self.chase;
        let ignite = r.needle == Needle::Idle && !r.ended && r.start.is_some_and(|s| now >= s && now < s + IGN_UP);
        match r.start {
            Some(s) if ignite => self.chase.ignite(s, now),
            _ => self.chase.aim_by(r.to, r.flutter(), now, r.needle.gait(r.ended), r.needle.floor(r.to)),
        }
        let moved = before != self.chase;
        let cur = self.light.at(now, &self.chase);
        let follow = |light: Light, floor: f64, chase: &Chase, out: bool, on: Option<Instant>| match light {
            Light::Follow { floor: f, on: o, .. } if f == floor && o == on && !moved => light,
            _ => Light::Follow { floor, out: if out { chase.first_under(floor, now) } else { None }, on },
        };
        // The self-test's window: the ticks unlit till it is done.
        let dark = self.chase.ign.map(|i| i.start + IGN_LEN).filter(|e| *e > now);
        self.light = match r.needle {
            Needle::Live(_) | Needle::Held(_) => match self.light {
                Light::Ease { to, .. } if to == r.to => self.light,
                _ => Light::Ease { from: cur, at: now, to: r.to },
            },
            // Mid-turn: lit behind the needle (never out; dark through
            // the self-test).
            Needle::Idle => follow(self.light, 0., &self.chase, false, dark),
            // The turn over: down with the needle, then out.
            Needle::Off if cur > LIT_EPS => follow(self.light, LIT_EPS, &self.chase, true, None),
            _ => match self.light {
                Light::Out { .. } => self.light,
                _ => Light::Out { from: cur, at: now },
            },
        };
        self.front = match (r.needle.on(), self.front) {
            (true, _) => Front::Up,
            (false, Front::Up) => Front::Falls { from: self.front_at(now), at: now },
            (false, f) => f,
        };
        self.red = if r.red { self.red.or(Some(now)) } else { None };
        self.flash = r.flash;
        self.kind = r.needle;
        self.still = false;
    }

    /// The ticks awake up to this fraction at `t`.
    fn front_at(&self, t: Instant) -> f64 {
        match self.front {
            Front::Up => match self.chase.ign {
                Some(i) if t < i.switch => self.chase.at(t).max(i.from).min(1.),
                _ => 1.,
            },
            Front::Falls { from, at } => {
                let v = (from - 3. * t.saturating_duration_since(at).as_secs_f64()).max(self.chase.at(t)).clamp(0., 1.);
                if v < 1e-6 { 0. } else { v }
            }
            Front::Down => 0.,
        }
    }

    /// The lamp at `t` (0..1).
    fn lamp(&self, t: Instant, still: bool) -> f32 {
        let flash = self.flash.filter(|f| t >= *f).map_or(0., |f| {
            let d = (t - f).as_secs_f64();
            if still {
                if d < PLATE.as_secs_f64() { 1. } else { 0. }
            } else if d < FLASH_FULL {
                1.
            } else {
                let k = (-(d - FLASH_FULL) / FLASH_TAU).exp();
                if k < 0.02 { 0. } else { k }
            }
        });
        flash.max(if self.red.is_some() { 1. } else { 0. }) as f32
    }

    /// What it shows at `t` (still: [`Drive::rested`]).
    pub(crate) fn pose(&self, t: Instant) -> Pose {
        if self.still {
            return self.rested(t);
        }
        Pose {
            needle: self.chase.at(t),
            light: self.light.at(t, &self.chase),
            awake: self.front_at(t),
            tell: self.tell.at(t),
            lamp: self.lamp(t, false),
            pulse: self.red.map(|s| (0.5 + 0.5 * (std::f64::consts::TAU * (t - s.min(t)).as_secs_f64()).cos()) as f32),
            on: self.kind.on(),
            wave: self.chase.ign.is_some_and(|i| t >= i.seat && t < i.switch + WAVE_TAIL),
        }
    }

    /// Everything at its value at `t`, nothing moving (Reduced, Off, low
    /// power): the needle at its reading, the ticks lit to it, the band
    /// full over the peak, the tell-tale and the lamp on or off.
    pub(crate) fn rested(&self, t: Instant) -> Pose {
        let lit = if self.kind.on() { self.chase.to } else { 0. };
        Pose {
            needle: self.chase.to,
            light: lit,
            awake: if self.kind.on() { 1. } else { 0. },
            tell: self.tell.want(t).then(|| (self.tell.hi_at(t), 1.)),
            lamp: self.lamp(t, true),
            pulse: self.red.map(|_| 1.),
            on: self.kind.on(),
            wave: false,
        }
    }

    /// What the section's frame holds, drawn at `now`: in a turn or not;
    /// the ticks awake; lit to where the light is and stays until the next
    /// draw (the lower of where it is and where it goes).
    pub(crate) fn bake(&self, now: Instant) -> Bake {
        let on = self.kind.on();
        let light = if self.still {
            self.rested(now).light
        } else if on {
            // A reading, or lit behind the needle: to the lowest it goes.
            self.light.at(now, &self.chase).min(self.chase.to)
        } else {
            0.
        };
        Bake { on, awake: if on { 1. } else { 0. }, light, pulsing: self.red.is_some() }
    }

    /// The wait from `t` to its next change worth a paint; none: at rest.
    pub(crate) fn next(&self, t: Instant) -> Option<Duration> {
        if self.still {
            return None;
        }
        let tick = crate::spinner::TICK;
        let mut n = [self.chase.next(t), self.light.next(t, &self.chase), self.tell.next(t)].into_iter().flatten().min();
        let mut at = |d: Duration| n = Some(n.map_or(d, |m| m.min(d)));
        if self.chase.ign.is_some_and(|i| t < i.switch + WAVE_TAIL) {
            at(tick);
        }
        if let Front::Falls { from, at: a } = self.front
            && from - 3. * t.saturating_duration_since(a).as_secs_f64() > self.chase.at(t)
        {
            at(tick);
        }
        if self.red.is_some() {
            at(tick);
        }
        if let Some(f) = self.flash.filter(|f| t >= *f) {
            let d = (t - f).as_secs_f64();
            if d < FLASH_FULL {
                at(Duration::from_secs_f64(FLASH_FULL - d));
            } else if self.lamp(t, false) > 0. {
                at(tick);
            }
        }
        n
    }
}

/// The moving parts at an instant, as the layer paints them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pose {
    pub(crate) needle: f64,
    pub(crate) light: f64,
    pub(crate) awake: f64,
    pub(crate) tell: Option<(f64, f32)>,
    pub(crate) lamp: f32,
    /// Over the peak, live: the band's breath (0..1).
    pub(crate) pulse: Option<f32>,
    /// A turn runs.
    pub(crate) on: bool,
    /// The self-test's flash runs.
    wave: bool,
}

/// What the section's cached frame holds: a turn running or not (its
/// brightness), the ticks awake up to `awake`, lit up to `light`, the band
/// breathing over the peak (the layer's) or not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bake {
    pub(crate) on: bool,
    pub(crate) awake: f64,
    pub(crate) light: f64,
    pub(crate) pulsing: bool,
}

// ── the geometry ─────────────────────────────────────────────────────────

/// The sweep, degrees: from the lower left (−135° off 12 o'clock) over
/// the top to the lower right.
pub(crate) const SWEEP_DEG: f32 = 270.;
const START_DEG: f32 = -135.;
/// Around the rim: the band, the tell-tale, the ghost.
const M: f32 = 18.;
/// The trip readout's height, and the gap between the readouts.
pub(crate) const TRIP_H: f32 = 16.;
const READ_GAP: f32 = 4.;
/// The odometer's caption (whose rate it reads): its line, and its
/// widest (`no call boundaries`: 18 mono characters at 12 px).
pub(crate) const CAP_H: f32 = 16.;
pub(crate) const CAP_W: f32 = 18. * 0.6 * 12.;
/// The lamp's square.
pub(crate) const LAMP: f32 = 8.;
/// The ghost's square.
pub(crate) const GHOST: f32 = 7.;

/// The dial's box: its radius (the ticks' outer ends), width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geo {
    pub(crate) r: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

impl Geo {
    /// The dial for a rail `rail` px wide: radius 86 under 280 (the rail
    /// has no more room), 118 under 380, 128 from 380.
    pub(crate) fn of(rail: f32) -> Geo {
        let r = if rail < 280. {
            86.
        } else if rail < 380. {
            118.
        } else {
            128.
        };
        let g = Geo { r, w: 2. * (r + M), h: 0. };
        Geo { h: (g.trip_y() + TRIP_H + 4.).round(), ..g }
    }

    /// Fewer numerals.
    pub(crate) fn narrow(&self) -> bool {
        self.r < 90.
    }

    /// Bigger ticks, numerals, hub and odometer (from radius 90).
    pub(crate) fn big(&self) -> bool {
        self.r > 90.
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

    /// A tick's sprite, its length and its tile.
    pub(crate) fn tick(&self, major: bool) -> (&'static str, f32, f32) {
        match (major, self.big()) {
            (true, true) => (MAJOR_L, 12., 14.),
            (false, true) => (MINOR_L, 6., 14.),
            (true, false) => (MAJOR, 10., 12.),
            (false, false) => (MINOR, 5., 12.),
        }
    }

    pub(crate) fn hub(&self) -> f32 {
        if self.big() { 16. } else { 14. }
    }

    pub(crate) fn numeral_px(&self) -> f32 {
        if self.big() { 13. } else { 12. }
    }

    /// The odometer's plate (width, height) and its digits' size.
    pub(crate) fn odo(&self) -> (f32, f32, f32) {
        if self.big() { (82., 24., 19.) } else { (64., 20., 15.) }
    }

    /// Numerals' centres: inside the ticks.
    pub(crate) fn numeral_r(&self) -> f32 {
        self.r - self.tick(true).1 - if self.big() { 14. } else { 12. }
    }

    /// The band's segments' centres; the tell-tale's; the ghost's.
    pub(crate) fn band_r(&self) -> f32 {
        self.r + 3.
    }

    pub(crate) fn tell_r(&self) -> f32 {
        self.r + 3.5
    }

    pub(crate) fn ghost_r(&self) -> f32 {
        self.r + 13.5
    }

    /// The unit plate's centre: above the hub.
    pub(crate) fn unit_at(&self) -> (f32, f32) {
        let (cx, cy) = self.centre();
        (cx, cy - 0.42 * self.r)
    }

    /// The lamp's centre: over the unit plate.
    pub(crate) fn lamp_at(&self) -> (f32, f32) {
        let (cx, uy) = self.unit_at();
        (cx, (uy - if self.big() { 19. } else { 15. }).round())
    }

    /// The odometer's centre line.
    pub(crate) fn odo_y(&self) -> f32 {
        self.centre().1 + 0.5 * self.r + 2.
    }

    /// The caption's top: under the odometer, where its widest clears the
    /// sweep's feet. They run down the ends' rays (as far out as down,
    /// give or take the band's segment): it sits where the rays are wider
    /// than it, or under the band's last segment, whichever is higher.
    pub(crate) fn cap_y(&self) -> f32 {
        let cy = self.centre().1;
        let under_odo = self.odo_y() + self.odo().1 / 2. + 2.;
        let inside = cy + CAP_W / 2. + 10.;
        let under_feet = cy + std::f32::consts::FRAC_1_SQRT_2 * (self.r + 7.) + 4.5;
        under_odo.max(inside.min(under_feet)).ceil()
    }

    pub(crate) fn trip_y(&self) -> f32 {
        self.cap_y() + CAP_H + READ_GAP
    }

    /// The needle: its length from the hub, its counterweight behind it
    /// (its square stub's half width).
    pub(crate) fn needle_len(&self) -> f32 {
        (0.86 * self.r).round()
    }

    fn tail(&self) -> f32 {
        (0.2 * self.r).round()
    }

    fn stub(&self) -> f32 {
        if self.big() { 3.5 } else { 3. }
    }

    /// The needle sprite's square (its centre the hub).
    fn needle_tile(&self) -> f32 {
        2. * (self.needle_len() + 2.)
    }
}

// ── the look ─────────────────────────────────────────────────────────────

/// The dial's colours, from the theme's roles (flat: no gradient), each
/// in two states: `[0]` no turn running, `[1]` a turn running (the face a
/// step toward the accent: the backlight). Nothing dims while a turn runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub(crate) face: [Hsla; 2],
    /// The face unlit (the pin).
    pub(crate) base: Hsla,
    pub(crate) major: [Hsla; 2],
    pub(crate) minor: [Hsla; 2],
    /// The band, a step under the danger mark (it breathes to it).
    pub(crate) band: [Hsla; 2],
    /// Lit: in the accent; past the peak in the danger mark; the
    /// self-test's flash in ink.
    pub(crate) lit: Hsla,
    pub(crate) red: Hsla,
    pub(crate) wave: Hsla,
    pub(crate) needle: [Hsla; 2],
    pub(crate) hub: Hsla,
    pub(crate) ghost: Hsla,
    pub(crate) tell: Hsla,
    pub(crate) lamp_off: Hsla,
}

/// The darker of the panel's ground and the canvas: the face.
pub(crate) fn face_of(p: &Palette) -> Hsla {
    if crate::theme::luminance_hsla(p.canvas) < crate::theme::luminance_hsla(p.chrome) { p.canvas } else { p.chrome }
}

/// WCAG 2 contrast of two colours.
pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (x, y) = (crate::theme::luminance_hsla(a), crate::theme::luminance_hsla(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// How far the lit face goes toward the accent: 6 %, less where the dim
/// text on it (the unit plate) would fall under the text floor, 4.5:1.
pub(crate) fn lit_k(p: &Palette, face: Hsla) -> f32 {
    let mut k = 6;
    while k > 0 && contrast(p.dim_ch, crate::motion::mix(face, p.acc, k as f32 / 100.)) < 4.5 {
        k -= 1;
    }
    k as f32 / 100.
}

impl Look {
    pub(crate) fn of(p: &Palette) -> Look {
        let face = face_of(p);
        let mf = |c: Hsla, t: f32| crate::motion::mix(face, c, t);
        Look {
            face: [face, mf(p.acc, lit_k(p, face))],
            base: face,
            major: [mf(p.dim_ch, 0.7), p.dim_ch],
            minor: [mf(p.dim_ch, 0.45), mf(p.dim_ch, 0.6)],
            band: [mf(p.err_mark_ch, 0.45), mf(p.err_mark_ch, 0.72)],
            lit: p.acc,
            red: p.err_mark_ch,
            wave: p.ink,
            needle: [mf(p.err_ch, 0.6), p.err_ch],
            hub: p.edge,
            ghost: p.prose_ch,
            tell: p.ink,
            lamp_off: p.edge,
        }
    }
}

/// A tick's colour under `b`: awake (a turn's) up to its front, lit in
/// the accent up to the light (red past the peak `pf`), the tick at the
/// light's head part lit.
fn tick_color(f: f64, major: bool, look: &Look, b: &Bake, gap: f64, pf: Option<f64>) -> Hsla {
    let up = b.awake > 1e-6 && f <= b.awake + 1e-6;
    let c = if major { look.major } else { look.minor }[usize::from(up)];
    if up && b.light > 0. {
        let k = ((b.light - f) / gap + 1.).clamp(0., 1.);
        let lit = if pf.is_some_and(|p| f >= p - 1e-9) { look.red } else { look.lit };
        if k >= 1. {
            return lit;
        } else if k > 0. {
            return crate::motion::mix(c, lit, k as f32);
        }
    }
    c
}

// ── the drawing ──────────────────────────────────────────────────────────

pub(crate) const MAJOR: &str = "dial/major.svg";
pub(crate) const MINOR: &str = "dial/minor.svg";
pub(crate) const MAJOR_L: &str = "dial/major-l.svg";
pub(crate) const MINOR_L: &str = "dial/minor-l.svg";
pub(crate) const BAND: &str = "dial/band.svg";
pub(crate) const TELL: &str = "dial/tell.svg";
const BAND_TILE: f32 = 8.;
const TELL_TILE: f32 = 8.;
/// The band's segments are this far apart along the arc (degrees); each
/// is longer, so they meet.
const BAND_STEP_DEG: f32 = 2.5;
/// The CONTEXT meter's soft tile ([`crate::meter`]: the dial has none),
/// served with the dial's: its tile (its radius half of it).
pub(crate) const GLOW: &str = "dial/glow.svg";
pub(crate) const GLOW_TILE: f32 = 28.;

fn needle_path(g: &Geo) -> SharedString {
    format!("dial/needle-w-{}.svg", g.r.round() as u32).into()
}

/// The ticks: (fraction, major) for every minor step.
fn ticks(s: &Scale) -> impl Iterator<Item = (f64, bool)> {
    let (all, subs) = (s.majors() * s.subs, s.subs);
    (0..=all).map(move |i| (f64::from(i) / f64::from(all.max(1)), i % subs == 0))
}

/// The band from `pf` to the top, each segment in `c`.
fn band(pen: &mut dyn Pen, g: &Geo, pf: f64, c: Hsla) {
    let n = ((1. - pf) as f32 * SWEEP_DEG / BAND_STEP_DEG).ceil().max(1.) as u32;
    for i in 0..=n {
        let f = pf + (1. - pf) * f64::from(i) / f64::from(n);
        let (x, y) = g.at(f, g.band_r());
        pen.sprite_at(BAND.into(), BAND_TILE, Place { cx: x, cy: y, rot: Geo::angle(f), sc: 1. }, c);
    }
}

fn tick_at(pen: &mut dyn Pen, g: &Geo, f: f64, major: bool, c: Hsla) {
    let (path, len, tile) = g.tick(major);
    let (x, y) = g.at(f, g.r - len / 2.);
    pen.sprite_at(path.into(), tile, Place { cx: x, cy: y, rot: Geo::angle(f), sc: 1. }, c);
}

/// The model's peak as a fraction of `s`'s sweep (past it, red): none
/// unknown, or at or past the top.
pub(crate) fn peak_frac(s: &Scale, peak: Option<f64>) -> Option<f64> {
    peak.filter(|p| *p > 0. && *p < s.top).map(|p| s.frac(p))
}

/// The face, on `pen` at the box's origin, as baked by `b`: the face plate
/// (backlit in a turn), the band from the peak to the top, the ticks, the
/// ghost at `ghost` tok/s, the lamp dark. (The numerals, the unit plate
/// and the readouts are text, drawn over it.)
pub(crate) fn face(pen: &mut dyn Pen, g: &Geo, s: &Scale, peak: Option<f64>, ghost: Option<f64>, look: &Look, b: &Bake) {
    pen.quad(0., 0., g.w, g.h, look.face[usize::from(b.on)]);
    let pf = peak_frac(s, peak);
    if let Some(pf) = pf {
        band(pen, g, pf, look.band[usize::from(b.on)]);
    }
    let gap = 1. / f64::from((s.majors() * s.subs).max(1));
    for (f, major) in ticks(s) {
        tick_at(pen, g, f, major, tick_color(f, major, look, b, gap, pf));
    }
    if let Some(v) = ghost {
        let (x, y) = g.at(s.frac(v), g.ghost_r());
        hollow(pen, (x - GHOST / 2.).round(), (y - GHOST / 2.).round(), GHOST, look.ghost);
    }
    let (lx, ly) = g.lamp_at();
    pen.quad(lx - LAMP / 2., ly - LAMP / 2., LAMP, LAMP, look.lamp_off);
}

/// A hollow square: four 1 px quads.
pub(crate) fn hollow(pen: &mut dyn Pen, x: f32, y: f32, n: f32, c: Hsla) {
    pen.quad(x, y, n, 1., c);
    pen.quad(x, y + n - 1., n, 1., c);
    pen.quad(x, y + 1., 1., n - 2., c);
    pen.quad(x + n - 1., y + 1., 1., n - 2., c);
}

/// The needle at fraction `v` in `c`, the hub over it in `hub`, the pin
/// in `pin`.
pub(crate) fn needle(pen: &mut dyn Pen, g: &Geo, v: f64, c: Hsla, (hub, pin): (Hsla, Hsla)) {
    let (cx, cy) = g.centre();
    let (path, tile) = (needle_path(g), g.needle_tile());
    pen.sprite_at(path, tile, Place { cx, cy, rot: Geo::angle(v), sc: 1. }, c);
    let h = g.hub();
    pen.quad(cx - h / 2., cy - h / 2., h, h, hub);
    pen.quad(cx - 2., cy - 2., 4., 4., pin);
}

/// The sprites' SVGs (the app's [`crate::glyph::Sprites`] serves them):
/// a tick a bar along its tile's height, the band's segment one along its
/// width, the tell-tale a 2×7 bar, the weighted needle (pointing up, its
/// hub the tile's centre) a taper with a square counterweight stub; and
/// the meter's soft tile (alpha falling off from its centre).
pub(crate) fn svg(path: &str) -> Option<String> {
    let doc = |s: f32, body: String| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{s}" height="{s}" viewBox="0 0 {s} {s}">{body}</svg>"#)
    };
    let bar = |s: f32, w: f32, h: f32| {
        doc(s, format!(r##"<rect x="{}" y="{}" width="{w}" height="{h}" fill="#000"/>"##, (s - w) / 2., (s - h) / 2.))
    };
    match path {
        MAJOR => Some(bar(12., 2.5, 10.)),
        MINOR => Some(bar(12., 1., 5.)),
        MAJOR_L => Some(bar(14., 3., 12.)),
        MINOR_L => Some(bar(14., 1.5, 6.)),
        BAND => Some(bar(BAND_TILE, 8., 3.)),
        TELL => Some(bar(TELL_TILE, 2., 7.)),
        GLOW => {
            let c = GLOW_TILE / 2.;
            let stops: String = [(0., 0.9), (0.25, 0.5), (0.55, 0.16), (1., 0.)]
                .iter()
                .map(|(o, a)| format!(r##"<stop offset="{o}" stop-color="#000" stop-opacity="{a}"/>"##))
                .collect();
            Some(doc(
                GLOW_TILE,
                format!(
                    r##"<defs><radialGradient id="g" cx="{c}" cy="{c}" r="{c}" gradientUnits="userSpaceOnUse">{stops}</radialGradient></defs><rect width="{GLOW_TILE}" height="{GLOW_TILE}" fill="url(#g)"/>"##
                ),
            ))
        }
        _ => {
            let r: f32 = path.strip_prefix("dial/needle-w-")?.strip_suffix(".svg")?.parse().ok()?;
            let g = Geo { r, w: 0., h: 0. };
            let (s, len, tail, k) = (g.needle_tile(), g.needle_len(), g.tail(), g.stub());
            let c = s / 2.;
            // The taper, then the stub: square, its step under the hub.
            let pts = [
                (c - 0.9, c - len),
                (c + 0.9, c - len),
                (c + 2.5, c),
                (c + k, c),
                (c + k, c + tail),
                (c - k, c + tail),
                (c - k, c),
                (c - 2.5, c),
            ];
            let d: Vec<String> = pts.iter().map(|(x, y)| format!("{x} {y}")).collect();
            Some(doc(s, format!(r##"<path d="M{}Z" fill="#000"/>"##, d.join(" L"))))
        }
    }
}

// ── the odometer's roll ──────────────────────────────────────────────────

/// The odometer's number as drawn (five places at most) and whether it is
/// an estimate (its `≈`, its digits in the accent).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Odo {
    text: [u8; 8],
    len: u8,
    pub(crate) est: bool,
}

impl Odo {
    pub(crate) fn of(s: &str, est: bool) -> Odo {
        let s = s.trim();
        let mut text = [0; 8];
        let n = s.len().min(8);
        text[..n].copy_from_slice(&s.as_bytes()[..n]);
        Odo { text, len: n as u8, est }
    }

    pub(crate) fn text(&self) -> &str {
        std::str::from_utf8(&self.text[..usize::from(self.len)]).unwrap_or("")
    }

    /// Its value, to say which way it rolls (none: not a number).
    fn value(&self) -> Option<f64> {
        self.text().parse().ok()
    }
}

/// The roll: [`ROLL`] long, ease-out cubic.
pub(crate) const ROLL: Duration = Duration::from_millis(240);

/// The odometer rolling from `from` to `to` since `at` (the source it
/// reads changed: last call → live, live → the call's measured rate): the
/// whole number one line, the old leaving as the new arrives (up when the
/// new is higher), under the plate's mask. Never a digit at a time, so the
/// plate shows no number that was not read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Roll {
    pub(crate) from: Odo,
    pub(crate) to: Odo,
    pub(crate) at: Instant,
}

impl Roll {
    pub(crate) fn up(&self) -> bool {
        match (self.from.value(), self.to.value()) {
            (Some(a), Some(b)) => b >= a,
            _ => true,
        }
    }

    /// How far it is at `t` (0..1), eased.
    pub(crate) fn eased(&self, t: Instant) -> f32 {
        let p = (t.saturating_duration_since(self.at).as_secs_f64() / ROLL.as_secs_f64()).min(1.) as f32;
        1. - (1. - p).powi(3)
    }

    /// The lines at `t`, each with its offset (a share of the plate's
    /// height, up negative): the old leaving, the new arriving; over, the
    /// new alone, in place.
    pub(crate) fn lines(&self, t: Instant) -> Vec<(Odo, f32)> {
        let e = self.eased(t);
        if e >= 1. {
            return vec![(self.to, 0.)];
        }
        let dir = if self.up() { 1. } else { -1. };
        vec![(self.from, -dir * e), (self.to, dir * (1. - e))]
    }

    fn next(&self, t: Instant) -> Option<Duration> {
        (t < self.at + ROLL).then_some(crate::spinner::TICK)
    }
}

// ── the beat layer's site ────────────────────────────────────────────────

/// What the layer paints over the section's frame: the dial's geometry,
/// its moving parts, its colours, what the frame holds ([`Bake`]), the
/// scale's ticks (minor steps, and a major's), the peak's fraction, the
/// odometer's roll (its digits' colours by level: `[0]` the turn done).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Layer {
    pub(crate) geo: Geo,
    pub(crate) drive: Drive,
    pub(crate) look: Look,
    pub(crate) bake: Bake,
    pub(crate) ticks: u32,
    pub(crate) subs: u32,
    pub(crate) pf: Option<f64>,
    pub(crate) roll: Option<Roll>,
}

impl Layer {
    pub(crate) fn of(geo: Geo, drive: Drive, look: Look, s: &Scale, peak: Option<f64>, now: Instant) -> Layer {
        let (ticks, subs, pf) = (s.majors() * s.subs, s.subs.max(1), peak_frac(s, peak));
        Layer { geo, drive, look, bake: drive.bake(now), ticks, subs, pf, roll: None }
    }

    /// Its paint at `t`, and the wait to its next change (none: at rest).
    pub(crate) fn paint(&self, pen: &mut dyn Pen, t: Instant) -> Option<Duration> {
        self.draw(pen, t, &self.drive.pose(t));
        [self.drive.next(t), self.roll.and_then(|r| r.next(t))].into_iter().flatten().min()
    }

    /// Still at `t`: everything at its value (Reduced, Off, low power).
    pub(crate) fn still(&self, pen: &mut dyn Pen, t: Instant) {
        self.draw(pen, t, &self.drive.rested(t));
    }

    /// `p` over the section's frame: the ticks that differ from it (and
    /// the self-test's flash), the band's breath over the peak, the
    /// tell-tale, the lamp, the needle.
    fn draw(&self, pen: &mut dyn Pen, t: Instant, p: &Pose) {
        let (g, lk, pf) = (&self.geo, &self.look, self.pf);
        let now = Bake { on: self.bake.on, awake: p.awake, light: p.light, pulsing: self.bake.pulsing };
        let n = self.ticks.max(1);
        let gap = 1. / f64::from(n);
        let mut waves = if p.wave { self.drive.chase.passes() } else { None };
        for i in 0..=n {
            let (f, major) = (f64::from(i) / f64::from(n), i % self.subs == 0);
            let mut c = tick_color(f, major, lk, &now, gap, pf);
            let w = waves.as_mut().map_or(0., |w| w.wave(f, t));
            if w > 0. {
                c = crate::motion::mix(c, lk.wave, w);
            }
            if c != tick_color(f, major, lk, &self.bake, gap, pf) {
                tick_at(pen, g, f, major, c);
            }
        }
        if let (Some(a), Some(pf)) = (p.pulse, pf) {
            band(pen, g, pf, alpha(lk.red, 0.25 + 0.75 * a));
        }
        if let Some((f, a)) = p.tell {
            let (x, y) = g.at(f, g.tell_r());
            pen.sprite_at(TELL.into(), TELL_TILE, Place { cx: x, cy: y, rot: Geo::angle(f), sc: 1. }, alpha(lk.tell, a));
        }
        if p.lamp > 0. {
            let (x, y) = g.lamp_at();
            pen.quad(x - LAMP / 2., y - LAMP / 2., LAMP, LAMP, alpha(lk.red, p.lamp));
        }
        needle(pen, g, p.needle, lk.needle[usize::from(p.on)], (lk.hub, lk.base));
    }
}

/// The dial as the beat layer paints it ([`crate::motion::Motion::paint_beats`]):
/// the box's origin (under its clip), its [`Layer`], and the odometer's
/// digits' colours (an estimate's; a call's by level) while it rolls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Site {
    pub(crate) origin: Point<Pixels>,
    pub(crate) mask: ContentMask<Pixels>,
    pub(crate) layer: Layer,
    pub(crate) digits: (Hsla, Hsla, Hsla),
}

impl Site {
    /// Its paint at `t`, and the wait to its next change (none: at rest).
    pub(crate) fn paint(&self, pen: &mut dyn Pen, t: Instant) -> Option<Duration> {
        self.layer.paint(pen, t)
    }

    /// Still at `t` (low power).
    pub(crate) fn still(&self, pen: &mut dyn Pen, t: Instant) {
        self.layer.still(pen, t);
    }

    /// The odometer's roll at `t`: its lines, glyphs under the plate's
    /// mask, each with its own `≈` (none is lent to the other); the number
    /// right-aligned as the section's.
    pub(crate) fn roll_text(&self, window: &mut Window, cx: &mut App, t: Instant) {
        let Some(roll) = self.layer.roll else { return };
        let g = &self.layer.geo;
        let (ow, oh, opx) = g.odo();
        let (cx0, oy) = (g.centre().0, g.odo_y());
        let (ox, oy) = (f32::from(self.origin.x) + cx0 - ow / 2., f32::from(self.origin.y) + oy - oh / 2.);
        let plate = Bounds::new(point(px(ox), px(oy)), size(px(ow), px(oh)));
        let (live, call, quiet) = self.digits;
        window.with_content_mask(Some(ContentMask { bounds: plate }), |window| {
            for (odo, k) in roll.lines(t) {
                let y = oy + k * oh;
                let run = |len: usize, color: Hsla| TextRun {
                    len,
                    font: font(crate::fonts::MONO),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let n = odo.text().to_string();
                let line =
                    window.text_system().shape_line(n.clone().into(), px(opx), &[run(n.len(), if odo.est { live } else { call })], None);
                let x = ox + ow - 6. - f32::from(line.width);
                let _ = line.paint(point(px(x), px(y)), px(oh), TextAlign::Left, None, window, cx);
                if odo.est {
                    let e = window.text_system().shape_line("≈".into(), px(12.), &[run("≈".len(), quiet)], None);
                    let _ = e.paint(point(px(ox + 6.), px(y)), px(oh), TextAlign::Left, None, window, cx);
                }
            }
        });
    }
}

#[cfg(test)]
#[path = "dial_tests.rs"]
mod tests;
