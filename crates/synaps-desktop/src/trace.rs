//! Trace (spinners/NOTES.md, family 2): a signal runs the square. The
//! idle glyph is a hollow square; running, a comet of light runs its edge
//! on a hairline track, its head easing ahead of its tail so it stretches
//! round the corners and closes up. Streaming is the square as a page, a
//! line typing; queued its four corners, not drawn yet; reconnecting two
//! halves of a broken link chasing each other; needs you the square
//! closed and lit round a breathing pip, its ping the square going out
//! once. Its ends close the square (or cut the comet) under the mark, in a
//! square hairline frame at 16 px.
//!
//! Every pose is the mock's (`spinners/src/engine.js`, TRACE) at 1×: whole
//! px, opaque quads. Running moves on every quarter beat (31.25 ms) of its
//! 12-beat lap, 45 of them pose changes: the layer's dearest family.

use std::sync::LazyLock;
use std::time::Duration;

use gpui_kit::*;

use crate::motion::{BASE, QUICK, ease};
use crate::spinner::{
    Change, Family, Ink, LIFE, Lap, Moving, Outcome, PER_BEAT, Pat, Pen, Px, Show, SpinnerStyle, ease_at, ms, round, settle, settle_len,
    settle_moving, shot, tick_ms,
};

pub(crate) struct Trace;

/// The track's level under the comet.
const TRACK: f32 = 0.26;
/// An unlit cell's level (streaming's page).
const UN: f32 = 0.16;
/// The comet's lap: 12 beats (1.5 s, 48 ticks).
const CYCLE: f64 = 1500.;
/// The bands behind the head (the TUI's ▓▒░): opaque, never a gradient.
const BANDS: [f32; 3] = [0.2, 0.4, 0.66];

/// The square in an `n` px box: its origin, side and the track's width.
#[derive(Clone, Copy)]
struct Geo {
    x: f32,
    y: f32,
    s: f32,
    th: f32,
}

impl Geo {
    fn of(n: f32) -> Geo {
        if n >= LIFE { Geo { x: 2., y: 2., s: 12., th: 2. } } else { Geo { x: 1., y: 1., s: 8., th: 2. } }
    }

    /// A side's run along the centre line.
    fn l(self) -> f32 {
        self.s - self.th
    }

    /// The whole lap round the square.
    fn p(self) -> f32 {
        4. * self.l()
    }
}

/// Lights the track from `a` to `b` (px along it, clockwise from the
/// top-left; rounded as the mock rounds them, in f64), side by side.
fn lit(px: &mut Px, g: Geo, a: f64, b: f64, level: f32, c: Hsla) {
    let l = g.l();
    let (mut a, b) = (round(a) as f32, round(b) as f32);
    if b - a >= 4. * l {
        px.frame(g.x, g.y, g.s, g.s, g.th, level, c);
        return;
    }
    while a <= b {
        let k = (a / l).floor();
        let end = b.min((k + 1.) * l);
        let (o1, o2) = (a - k * l, end - k * l);
        let w = o2 - o1 + g.th;
        match (k as i32).rem_euclid(4) {
            0 => px.qc(g.x + o1, g.y, w, g.th, level, c),
            1 => px.qc(g.x + l, g.y + o1, g.th, w, level, c),
            2 => px.qc(g.x + l - o2, g.y + l, w, g.th, level, c),
            _ => px.qc(g.x, g.y + l - o2, g.th, w, level, c),
        }
        if end >= b {
            break;
        }
        a = end;
    }
}

/// The comet's tail and head at `t` ms (px along the track): both ease
/// round the lap, the head first, so it stretches and closes.
fn comet(g: Geo, t: f64) -> (f64, f64) {
    let p = g.p() as f64;
    let f = (t % CYCLE) / CYCLE;
    let tail = p * (0.3 * f + 0.7 * ease_at(&ease::INOUT, (f - 0.36) / 0.64));
    let head = p * (0.3 * f + 0.7 * ease_at(&ease::INOUT, f / 0.64)) + 0.16 * p;
    (tail, head)
}

/// The comet from `tail` to `head` at `k`: three bands behind its head.
fn draw_comet(px: &mut Px, g: Geo, tail: f64, head: f64, k: f32, c: Hsla) {
    let bw = g.th as f64;
    let room = (((head - tail) / bw).floor() - 1.).clamp(0., BANDS.len() as f64) as usize;
    for i in 0..room {
        let a = tail + i as f64 * bw;
        lit(px, g, a, a + bw - 1., BANDS[BANDS.len() - room + i] * k, c);
    }
    lit(px, g, tail + room as f64 * bw, head, k, c);
}

/// The comet at `tick` (`None`: its still, a side lit).
fn comet_at(g: Geo, tick: Option<u32>) -> (f64, f64) {
    tick.map_or((0., g.l() as f64), |t| comet(g, tick_ms(t)))
}

static RUN: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Trace, Pat::Run, 48));
static STREAM: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Trace, Pat::Stream, 4 * PER_BEAT));
/// Both sizes' halves come round in 30 beats (10 at 16 px, 6 at 10).
static RECONNECT: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Trace, Pat::Reconnect, 30 * PER_BEAT));

fn lap(pat: Pat) -> Option<&'static Lap> {
    match pat {
        Pat::Run | Pat::Think | Pat::Workers => Some(&RUN),
        Pat::Stream => Some(&STREAM),
        Pat::Reconnect => Some(&RECONNECT),
        Pat::Queued | Pat::Needs => None,
    }
}

/// Where the mark starts writing on (cancelled: at once).
fn lead(o: Outcome) -> Duration {
    if o == Outcome::Cancelled { ms(50) } else { ms(170) }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Family for Trace {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Trace
    }

    fn key(&self, pat: Pat, tick: Option<u32>) -> u32 {
        let pat = pat.legacy();
        match (lap(pat), tick) {
            (Some(l), Some(t)) => l.key(t),
            (Some(_), None) => u32::MAX,
            (None, _) => 0,
        }
    }

    fn next_change(&self, pat: Pat, tick: u32) -> Option<u32> {
        let pat = pat.legacy();
        lap(pat)?.next_change(tick)
    }

    fn pose(&self, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
        let pat = pat.legacy();
        let g = Geo::of(n);
        let (x, y, s, th, l) = (g.x, g.y, g.s, g.th, g.l());
        let px = &mut Px { pen, ink };
        let c = ink.mark;
        match pat {
            Pat::Run | Pat::Think | Pat::Workers => {
                px.frame(x, y, s, s, 1., TRACK, c);
                let (tail, head) = comet_at(g, tick);
                draw_comet(px, g, tail, head, 1., c);
            }
            // The square as a page: two lines written, the third typing.
            Pat::Stream => {
                px.frame(x, y, s, s, 1., 0.4, c);
                let typed = tick.map_or(2., |t| ((t / PER_BEAT) % 4) as f32);
                if n >= LIFE {
                    px.q(5., 5., 6., 1., 0.5);
                    px.q(5., 7., 4., 1., 0.5);
                    px.q(5., 9., 6., 2., UN);
                    px.q(5., 9., 2. * typed, 2., 1.);
                } else {
                    px.q(3., 3., 4., 1., 0.5);
                    px.q(3., 5., 4., 2., UN);
                    px.q(3., 5., (typed * 4. / 3.).ceil(), 2., 1.);
                }
            }
            // Not drawn yet: its four corners.
            Pat::Queued => {
                for (cx, cy) in [(x, y), (x + l, y), (x + l, y + l), (x, y + l)] {
                    px.q(cx, cy, th, th, 0.74);
                }
            }
            Pat::Needs => self.needs(px.pen, n, None, 0., ink),
            // Two halves of a broken link, chasing each other a step a beat.
            Pat::Reconnect => {
                px.frame(x, y, s, s, 1., TRACK, c);
                let step = tick.map_or(0., |t| ((t / PER_BEAT) as f32 * th) as f64);
                let (half, l) = ((g.p() / 2.) as f64, l as f64);
                lit(px, g, step, step + l / 2. - 1., 0.9, c);
                lit(px, g, step + half, step + half + l / 2. - 1., 0.9, c);
            }
        }
    }

    /// Closed and lit round its pip, which breathes; the ping is the
    /// square going out 3 px, once, as it fades.
    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink) {
        let g = Geo::of(n);
        let px = &mut Px { pen, ink };
        if let Some(p) = ping.filter(|p| *p < 1.) {
            let k = ease_at(&ease::OUT, p.max(0.) as f64) as f32;
            let r = round(k as f64 * 3.) as f32;
            px.frame(g.x - r, g.y - r, g.s + 2. * r, g.s + 2. * r, 1., 0.7 * (1. - k), ink.mark);
        }
        px.frame(g.x, g.y, g.s, g.s, g.th, 1., ink.mark);
        let pip = if n >= LIFE { 4. } else { 2. };
        px.q((n - pip) / 2., (n - pip) / 2., pip, pip, 1. - 0.6 * breath);
    }

    /// A square hairline (the round ring's place).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        Px { pen, ink: Ink { mark: c, ground: c } }.frame(2., 2., 12., 12., 1., 1., c);
    }

    fn owns(&self, ch: &Change) -> Option<Duration> {
        match (ch.from, ch.to) {
            (f, Show::Mark(o)) if f.live() => Some(settle_len(o, lead(o), ch.tones)),
            (Show::Pat(Pat::Queued), t) if t.live() => Some(ms(220)),
            _ => None,
        }
    }

    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving {
        let g = Geo::of(n);
        let (x, y, s, l, p) = (g.x, g.y, g.s, g.l(), g.p());
        let dt = t.as_secs_f32() * 1e3;
        match ch.to {
            Show::Mark(o) => {
                let ink = ch.old_ink();
                let px = &mut Px { pen: &mut *pen, ink };
                let (tail, head) = comet_at(g, ch.old_tick);
                if o == Outcome::Cancelled {
                    // Cut: the comet stops where it was and its light decays.
                    px.frame(x, y, s, s, 1., TRACK * (1. - shot(t, Duration::ZERO, QUICK, &ease::OUT)), ink.mark);
                    draw_comet(px, g, tail, head, 1. - shot(t, Duration::ZERO, BASE, &ease::OUT), ink.mark);
                } else {
                    // The head runs on and closes the square; closed, it
                    // flashes its outcome and lets go.
                    let close = shot(t, Duration::ZERO, ms(150), &ease::OUT);
                    let gone = shot(t, ms(150), QUICK + ms(40), &ease::IN);
                    px.frame(x, y, s, s, 1., TRACK * (1. - gone), ink.mark);
                    let c = if dt > 110. { ch.tones.of(o, 1.) } else { ink.mark };
                    draw_comet(px, g, tail, head + (tail + p as f64 - head) * close as f64, 1. - gone, c);
                }
                settle(pen, n, o, t, lead(o), Some(ch.ground), ch.tones);
                settle_moving(t, lead(o))
            }
            // The corners draw out along their sides and close the track;
            // the comet leaves the first.
            Show::Pat(_) => {
                let ink = ch.new_ink();
                let px = &mut Px { pen, ink };
                let k = shot(t, Duration::ZERO, ms(220), &ease::OUT);
                for side in 0..4 {
                    let a = (side as f32 * l) as f64;
                    lit(px, g, a, a + (k * (l - g.th)) as f64, lerp(0.74, TRACK + 0.2, k), ink.mark);
                }
                if dt > 90. {
                    let (tail, head) = comet_at(g, ch.new_tick);
                    draw_comet(px, g, tail, head, shot(t, ms(90), ms(130), &ease::OUT), ink.mark);
                }
                Moving::Frame
            }
        }
    }
}
