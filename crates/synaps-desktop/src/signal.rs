//! Signal (spinners/NOTES.md, family 4): a level meter. Bars on a
//! baseline, each a body at two thirds under a full 2 px cap: a wave runs
//! through them while it works, they scroll like output while it writes,
//! and they climb like signal strength while it connects. Queued is the
//! meter at its floor; needs you every bar up and held, rising one after
//! another as it pings, its caps breathing after. Its ends drop the level
//! under the mark (a failure spikes first; cancelled falls to the floor,
//! and the floor is the dash), in the app's round ring at 16 px.
//!
//! Every pose is the mock's (`spinners/src/engine.js`, SIGNAL) at 1×:
//! whole px, opaque quads, on the half beat (62.5 ms): running repaints 16
//! times a second, streaming 8.

use std::f64::consts::PI;
use std::sync::LazyLock;
use std::time::Duration;

use gpui_kit::*;

use crate::motion::ease;
use crate::spinner::{
    Change, Family, Ink, LIFE, Lap, Moving, Outcome, PER_BEAT, Pat, Pen, Px, Show, SpinnerStyle, ms, settle, settle_len, settle_moving,
    shot, tick_ms,
};

pub(crate) struct Signal;

/// The meter in an `n` px box.
struct Geo {
    xs: &'static [f32],
    w: f32,
    base: f32,
    h: f32,
}

fn geo(n: f32) -> Geo {
    if n >= LIFE { Geo { xs: &[1., 5., 9., 13.], w: 2., base: 14., h: 12. } } else { Geo { xs: &[1., 4., 7.], w: 2., base: 9., h: 8. } }
}

/// Its grid: the half beat. A tick's time on it, in ms.
fn half(tick: u32) -> f64 {
    tick_ms(tick / 2 * 2)
}

fn round(v: f64) -> f32 {
    crate::spinner::round(v) as f32
}

/// Bar `i`'s height in the wave at `t` ms: a raised cosine a second
/// round, each bar 0.17 of it behind the last.
fn wave(g: &Geo, t: f64, i: usize) -> f32 {
    let ph = t / 1000. - i as f64 * 0.17;
    let v = 0.5 - 0.5 * (2. * PI * ph).cos();
    round(2. + (g.h as f64 - 2.) * v.powf(1.5))
}

/// A hash of `k` to 0..1 (the mock's: streaming's levels).
fn hash(k: i64) -> f64 {
    let mut x = ((k as i32) as u32 ^ 0x9e37_79b9).wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    (x ^ (x >> 16)) as f64 / 4_294_967_296.
}

/// Streaming's bar `i` at beat `b`: the levels scroll left a bar a beat.
fn scrolled(g: &Geo, b: u32, i: usize) -> f32 {
    let n = g.xs.len() as i64;
    2. + round((g.h as f64 - 3.) * hash(b as i64 - (n - 1 - i as i64)))
}

/// The bars at heights `hs`, each at its level (`None`: lit, capped), in `c`.
fn bars(px: &mut Px, g: &Geo, hs: &[f32], levels: Option<&[f32]>, c: Hsla) {
    for (i, &x) in g.xs.iter().enumerate() {
        let (h, lv) = (hs[i], levels.map_or(1., |l| l[i]));
        if h <= 0. {
            continue;
        }
        // A meter: the body at two thirds, its top 2 px cap full.
        if h > 2. && lv >= 1. {
            px.qc(x, g.base - h + 2., g.w, h - 2., 0.62, c);
            px.qc(x, g.base - h, g.w, 2., 1., c);
        } else {
            px.qc(x, g.base - h, g.w, h, lv, c);
        }
    }
}

static RUN: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Signal, Pat::Run, 8 * PER_BEAT));
/// 5 steps of 2 beats at 16 px, 4 at 10: both come round in 40 beats.
static RECONNECT: LazyLock<Lap> = LazyLock::new(|| Lap::of(&Signal, Pat::Reconnect, 40 * PER_BEAT));

/// Where the mark starts writing on.
fn lead(o: Outcome) -> Duration {
    if o == Outcome::Cancelled { ms(150) } else { ms(130) }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Family for Signal {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Signal
    }

    fn key(&self, pat: Pat, tick: Option<u32>) -> u32 {
        let pat = pat.legacy();
        match (pat, tick) {
            (Pat::Run | Pat::Think | Pat::Workers, Some(t)) => RUN.key(t),
            (Pat::Reconnect, Some(t)) => RECONNECT.key(t),
            (Pat::Stream, Some(t)) => t / PER_BEAT,
            (Pat::Run | Pat::Think | Pat::Workers | Pat::Stream | Pat::Reconnect, None) => u32::MAX,
            (Pat::Queued | Pat::Needs, _) => 0,
        }
    }

    /// Running: where the wave next moves a bar (on the half beat).
    /// Streaming: every beat. Reconnecting: every other beat.
    fn next_change(&self, pat: Pat, tick: u32) -> Option<u32> {
        let pat = pat.legacy();
        match pat {
            Pat::Run | Pat::Think | Pat::Workers => RUN.next_change(tick),
            Pat::Stream => Some((tick / PER_BEAT + 1) * PER_BEAT),
            Pat::Reconnect => RECONNECT.next_change(tick),
            Pat::Queued | Pat::Needs => None,
        }
    }

    fn pose(&self, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
        let pat = pat.legacy();
        let g = geo(n);
        let nb = g.xs.len();
        let px = &mut Px { pen, ink };
        let c = ink.mark;
        match pat {
            Pat::Run | Pat::Think | Pat::Workers => {
                let t = tick.map_or(420., half);
                let hs: Vec<f32> = (0..nb).map(|i| wave(&g, t, i)).collect();
                bars(px, &g, &hs, None, c);
            }
            Pat::Stream => {
                let b = tick.map_or(3, |t| t / PER_BEAT);
                let hs: Vec<f32> = (0..nb).map(|i| scrolled(&g, b, i)).collect();
                let lv: Vec<f32> = (0..nb).map(|i| if i == nb - 1 { 1. } else { 0.5 }).collect();
                bars(px, &g, &hs, Some(&lv), c);
            }
            Pat::Queued => bars(px, &g, &vec![2.; nb], Some(&vec![0.74; nb]), c),
            Pat::Needs => self.needs(px.pen, n, None, 0., ink),
            // Signal strength, climbing bar by bar and dropping out.
            Pat::Reconnect => {
                let b = tick.map_or(nb as u32, |t| (t / (2 * PER_BEAT)) % (nb as u32 + 1));
                let hs: Vec<f32> = (0..nb).map(|i| round((i + 1) as f64 * g.h as f64 / nb as f64)).collect();
                let lv: Vec<f32> = (0..nb).map(|i| if (i as u32) < b { 0.9 } else { 0.22 }).collect();
                bars(px, &g, &hs, Some(&lv), c);
            }
        }
    }

    /// Every bar up and held: they rise one after another as it pings,
    /// their bodies lit, then the caps breathe.
    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink) {
        let g = geo(n);
        let px = &mut Px { pen, ink };
        let since = ping.filter(|p| *p < 1.).map(|p| crate::motion::SIG.mul_f32(p.max(0.)));
        let body = 0.62 + 0.38 * since.map_or(0., |s| 1. - shot(s, ms(300), ms(300), &ease::OUT));
        for (i, &x) in g.xs.iter().enumerate() {
            let k = since.map_or(1., |s| shot(s, ms(45) * i as u32, ms(200), &ease::OUT));
            let h = round(lerp(2., g.h, k) as f64);
            px.q(x, g.base - h + 2., g.w, h - 2., body);
            px.q(x, g.base - h, g.w, 2., 1. - 0.6 * breath);
        }
    }

    /// The app's round ring (`life/ring.svg`).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        pen.sprite(SharedString::new_static(crate::glyph::LIFE_RING), 0., 0., LIFE, c);
    }

    fn owns(&self, ch: &Change) -> Option<Duration> {
        match (ch.from, ch.to) {
            (f, Show::Mark(o)) if f.live() => Some(settle_len(o, lead(o), ch.tones)),
            (Show::Pat(Pat::Queued), t) if t.live() => Some(ms(200)),
            _ => None,
        }
    }

    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving {
        let g = geo(n);
        let nb = g.xs.len();
        match ch.to {
            Show::Mark(o) => {
                let ink = ch.old_ink();
                let px = &mut Px { pen: &mut *pen, ink };
                let h0: Vec<f32> = (0..nb)
                    .map(|i| match (ch.from, ch.old_tick) {
                        (Show::Pat(Pat::Run), Some(tk)) => wave(&g, half(tk), i),
                        (Show::Pat(Pat::Run), None) => wave(&g, 420., i),
                        (Show::Pat(Pat::Stream), tk) => scrolled(&g, tk.map_or(3, |t| t / PER_BEAT), i),
                        _ => 2.,
                    })
                    .collect();
                if o == Outcome::Cancelled {
                    // The level drops to the floor, and the floor is the dash:
                    // drawn through 150 ms itself, where the dash's first
                    // stroke is still nothing (Shady #121 P3).
                    let k = shot(t, Duration::ZERO, ms(150), &ease::OUT);
                    if t <= ms(150) {
                        let hs: Vec<f32> = h0.iter().map(|h| round(lerp(*h, 2., k) as f64)).collect();
                        bars(px, &g, &hs, Some(&vec![1. - 0.5 * k; nb]), ink.mark);
                    }
                } else {
                    // A failure spikes first; then the bars fall away left
                    // to right under the mark.
                    let failed = o == Outcome::Failed;
                    let spike = if failed { shot(t, Duration::ZERO, ms(60), &ease::OUT) } else { 0. };
                    let c = if failed && t > ms(30) { ch.tones.err } else { ink.mark };
                    let from = if failed { ms(70) } else { Duration::ZERO };
                    let hs: Vec<f32> = h0
                        .iter()
                        .enumerate()
                        .map(|(i, h)| round((lerp(*h, g.h, spike) * (1. - shot(t, from + ms(25) * i as u32, ms(110), &ease::IN))) as f64))
                        .collect();
                    bars(px, &g, &hs, None, c);
                }
                settle(pen, n, o, t, lead(o), Some(ch.ground), ch.tones);
                settle_moving(t, lead(o))
            }
            // The meter comes up off its floor into the wave.
            Show::Pat(_) => {
                let ink = ch.new_ink();
                let k = shot(t, Duration::ZERO, ms(200), &ease::OUT);
                let now = ch.new_tick.map_or(420., tick_ms);
                let hs: Vec<f32> = (0..nb).map(|i| round(lerp(2., wave(&g, now, i), k) as f64)).collect();
                bars(&mut Px { pen, ink }, &g, &hs, None, ink.mark);
                Moving::Frame
            }
        }
    }
}
