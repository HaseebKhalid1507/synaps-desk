//! Shift (spinners/NOTES.md, family 3): one block, shifting its weight.
//! A solid block walks the four quarters of its box over a faint bed: its
//! leading edge reaches, the trailing edge follows, it rests a beat.
//! Streaming is a caret working a line; queued the first quarter's
//! outline; reconnecting the block shuttling the middle row; needs you the
//! block held dead centre, four pips locking in from the corners. Its
//! ends stamp the outcome: the block fills its box in the outcome's colour
//! with the mark cut out of it, then wipes off it (cancelled: the block is
//! pressed flat into the dash).
//!
//! Every pose is the mock's (`spinners/src/engine.js`, SHIFT) at 1×: whole
//! px, opaque quads. Running moves on 9 quarter beats of each 4-beat side
//! and rests on the other 7 (10 wakes a second).

use std::sync::LazyLock;
use std::time::Duration;

use gpui_kit::*;

use crate::motion::{BASE, GLOW, QUICK, ease, mix};
use crate::spinner::{
    Change, Family, Ink, LIFE, Lap, Moving, Outcome, PER_BEAT, Pat, Pen, Px, Show, SpinnerStyle, ease_at, mark, mark_still, ms, near,
    settle_len, shot, tick_ms,
};

pub(crate) struct Shift;

/// The bed's level under the block.
const GHOST: f32 = 0.13;
/// A side: 4 beats (16 ticks), 9 of them moving.
const STEP: f64 = 500.;
/// The quarters in walking order: top-left, top-right, bottom-right, bottom-left.
const QUARTERS: [(f32, f32); 4] = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)];
/// The stamp: its fill, the wipe that ends it.
const STAMP: Duration = ms(420);

/// The box's quarters in an `n` px box: their origin and side.
fn geo(n: f32) -> (f32, f32) {
    if n >= LIFE { (2., 6.) } else { (1., 4.) }
}

/// The block's rect (x, y, w, h) at `t` ms: the step's side from one
/// quarter to the next, its leading edge on `inout`, the trailing edge
/// `out` 3 ticks behind.
fn block(n: f32, t: f64) -> [f32; 4] {
    let (o, c) = geo(n);
    let tick = crate::spinner::TICK.as_secs_f64() * 1e3;
    let k = ((t / STEP).floor() as usize) % 4;
    let u = t % STEP;
    let (a, b) = (QUARTERS[k], QUARTERS[(k + 1) % 4]);
    let lead = ease_at(&ease::INOUT, u / (6. * tick)) as f32;
    let trail = ease_at(&ease::OUT, (u - 3. * tick) / (6. * tick)) as f32;
    let lo = |p: f32, q: f32| o + c * if q >= p { p + trail * (q - p) } else { p + lead * (q - p) };
    let hi = |p: f32, q: f32| o + c * if q >= p { p + 1. + lead * (q - p) } else { p + 1. + trail * (q - p) };
    let (x0, x1, y0, y1) = (lo(a.0, b.0), hi(a.0, b.0), lo(a.1, b.1), hi(a.1, b.1));
    [x0, y0, x1 - x0, y1 - y0]
}

/// The block at `tick` (`None`: its still, the top half).
fn block_at(n: f32, tick: Option<u32>) -> [f32; 4] {
    let (o, c) = geo(n);
    tick.map_or([o, o, 2. * c, c], |t| block(n, tick_ms(t)))
}

static RUN: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Shift, Pat::Run, 16 * PER_BEAT));
static STREAM: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Shift, Pat::Stream, 8 * PER_BEAT));
static RECONNECT: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Shift, Pat::Reconnect, 8 * PER_BEAT));

fn lap(pat: Pat) -> Option<&'static Lap> {
    match pat {
        Pat::Run | Pat::Think | Pat::Workers => Some(&RUN),
        Pat::Stream => Some(&STREAM),
        Pat::Reconnect => Some(&RECONNECT),
        Pat::Queued | Pat::Needs => None,
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Family for Shift {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Shift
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
        let (o, c) = geo(n);
        let px = &mut Px { pen, ink };
        match pat {
            Pat::Run | Pat::Think | Pat::Workers => {
                px.q(o, o, 2. * c, 2. * c, GHOST);
                let [x, y, w, h] = block_at(n, tick);
                px.q(x, y, w, h, 1.);
            }
            // A caret working a line: it reaches right across the bottom
            // row and pulls up behind itself.
            Pat::Stream => {
                px.q(o, o, 2. * c, 2. * c, GHOST);
                px.q(o + 1., o + 1., 2. * c - 2., if n >= LIFE { 2. } else { 1. }, 0.5);
                let u = tick.map_or(0.25, |t| (tick_ms(t) % 1000.) / 1000.);
                let lead = ease_at(&ease::INOUT, u / 0.42) as f32;
                let trail = ease_at(&ease::INOUT, (u - 0.5) / 0.42) as f32;
                let (x0, x1) = (o + c * trail, o + c * (1. + lead));
                let x = if x0 >= o + c - 0.01 && lead >= 1. && u > 0.96 { o } else { x0 };
                px.q(x, o + c, x1 - x0, c, 1.);
            }
            Pat::Queued => px.frame(o, o, c, c, 1., 0.74, ink.mark),
            Pat::Needs => self.needs(px.pen, n, None, 0., ink),
            // Looking for the other end: it shuttles the middle row, a step a beat.
            Pat::Reconnect => {
                px.q(o, o + c / 2., 2. * c, c, GHOST);
                let b = tick.map_or(0, |t| (t / PER_BEAT) % 8);
                let s = if b < 4 { b } else { 8 - b } as f32;
                px.q(o + s * c / 4., o + c / 2., c, c, 0.9);
            }
        }
    }

    /// Held dead centre, its four pips locking in from the corners over
    /// 260 ms `out` as it pings; the block breathing after.
    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink) {
        let (o, c) = geo(n);
        let px = &mut Px { pen, ink };
        let pinging = ping.filter(|p| *p < 1.);
        let k = pinging.map_or(1., |p| ease_at(&ease::OUT, (p.max(0.) * crate::motion::SIG.as_secs_f32() * 1e3 / 260.) as f64) as f32);
        let off = (1. - k) * 3.;
        let lv = if pinging.is_some() { k } else { 1. };
        for (sx, sy) in QUARTERS {
            let at = |s: f32| if s > 0. { o + 2. * c - 2. + off } else { o - off };
            px.q(at(sx), at(sy), 2., 2., lv);
        }
        px.q(o + c / 2., o + c / 2., c, c, 1. - 0.6 * breath);
    }

    /// A square hairline (the round ring's place).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        Px { pen, ink: Ink { mark: c, ground: c } }.frame(2., 2., 12., 12., 1., 1., c);
    }

    fn owns(&self, ch: &Change) -> Option<Duration> {
        match (ch.from, ch.to) {
            (f, Show::Mark(Outcome::Cancelled)) if f.live() => Some(settle_len(Outcome::Cancelled, ms(120), ch.tones)),
            (f, Show::Mark(Outcome::Done)) if f.live() && !near(ch.tones.ok, ch.tones.rest) => Some(STAMP + ms(400) + GLOW),
            (f, Show::Mark(_)) if f.live() => Some(STAMP),
            (Show::Pat(Pat::Queued), t) if t.live() => Some(ms(160)),
            _ => None,
        }
    }

    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving {
        let (o, c) = geo(n);
        let ground = ch.ground;
        let r0 = if ch.from == Show::Pat(Pat::Run) { block_at(n, ch.old_tick) } else { [o, o, 2. * c, c] };
        match ch.to {
            // The block is pressed flat into the dash.
            Show::Mark(Outcome::Cancelled) => {
                let ink = ch.old_ink();
                let tone = ch.tones.of(Outcome::Cancelled, 0.);
                let k = shot(t, Duration::ZERO, BASE, &ease::OUT);
                let px = &mut Px { pen: &mut *pen, ink };
                px.q(o, o, 2. * c, 2. * c, GHOST * (1. - k));
                if t < BASE {
                    let d = if n >= LIFE { [5., 7., 6., 2.] } else { [1., 4., 8., 2.] };
                    let r: [f32; 4] = std::array::from_fn(|i| lerp(r0[i], d[i], k));
                    px.qc(r[0], r[1], r[2], r[3], 1., mix(ink.mark, tone, k));
                }
                let lv = Outcome::Cancelled.frame().unwrap_or(1.) * shot(t, ms(80), QUICK, &ease::OUT);
                if n >= LIFE && lv > 0.004 {
                    self.frame16(px.pen, mix(ground, tone, lv));
                }
                if t >= BASE {
                    mark_still(pen, n, Outcome::Cancelled, ch.tones, ground);
                    return Moving::Decay;
                }
                Moving::Frame
            }
            // Stamp: the block fills its box in the outcome's colour with
            // the mark cut out of it, then wipes off the mark.
            Show::Mark(o_) => {
                let ink = ch.old_ink();
                let tone = ch.tones.of(o_, 1.);
                let fill = shot(t, Duration::ZERO, ms(140), &ease::OUT);
                let wipe = shot(t, ms(260), ms(160), &ease::INOUT);
                let full = [o, o, 2. * c, 2. * c];
                let r: [f32; 4] = std::array::from_fn(|i| lerp(r0[i], full[i], fill));
                let cut = r[0] + r[2] * wipe;
                let hot = 1. - shot(t, STAMP + ms(400), GLOW, &ease::OUT);
                let p = shot(t, ms(90), ms(150), &ease::LINEAR);
                if wipe > 0. {
                    pen.clip(0., 0., cut, n, &mut |pen| {
                        if n >= LIFE
                            && let Some(l) = o_.frame()
                        {
                            self.frame16(pen, mix(ground, tone, l));
                        }
                        mark(pen, n, o_, 1., ch.tones.of(o_, hot));
                    });
                }
                if wipe < 1. {
                    Px { pen: &mut *pen, ink }.qc(
                        cut,
                        r[1],
                        r[0] + r[2] - cut,
                        r[3],
                        1.,
                        mix(ink.mark, tone, shot(t, Duration::ZERO, ms(100), &ease::OUT)),
                    );
                    pen.clip(cut, 0., n, n, &mut |pen| mark(pen, n, o_, p, ground));
                }
                if t < STAMP { Moving::Frame } else { Moving::Decay }
            }
            Show::Pat(_) => {
                let ink = ch.new_ink();
                let px = &mut Px { pen, ink };
                let k = shot(t, Duration::ZERO, ms(160), &ease::OUT);
                px.q(o, o, 2. * c, 2. * c, GHOST * k);
                px.frame(o, o, c, c, 1., 0.74 * (1. - k), ink.mark);
                px.q(o, o, c, c, k);
                Moving::Frame
            }
        }
    }
}
