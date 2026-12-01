//! Phosphor (spinners/NOTES.md, family 1): the lattice, evolved. The same
//! 3×3 grid of dots on whole device pixels and the same beat, but running
//! is a diagonal front of light crossing the grid and decaying behind it
//! (phosphor), and at 16 px a lit dot blooms from 2 to 4 px. Streaming
//! types its bottom row a dot a beat; reconnecting chases the ring; needs
//! you is the plus, pinging once from the centre out and then breathing
//! its centre.
//!
//! Every pose is a pure function of the shared beat (four ticks of
//! [`crate::spinner::TICK`]): a site repaints once a beat while it runs
//! (8 a second, what streaming cost before), phase-locked app-wide.

use std::time::Duration;

use gpui_kit::*;

use crate::motion::{QUICK, STAGGER, ease};
use crate::spinner::{
    Change, Family, Ink, LIFE, Moving, Outcome, PER_BEAT, Pat, Pen, Show, SpinnerStyle, ms, settle, settle_len, settle_moving, shot,
};

pub(crate) struct Phosphor;

/// An unlit dot's level (`mark` over the ground).
const UN: f32 = 0.16;

/// A dot: its level and whether it blooms (16 px: 4 px, else 2).
type Dot = (f32, bool);
/// A pose: each dot, row-major.
type Grid = [Dot; 9];

/// The ring: the 8 outer dots, clockwise from the top-left.
pub(crate) const RING: [usize; 8] = [0, 1, 2, 5, 8, 7, 6, 3];

/// The running front's period, in beats (750 ms).
const LAP: u32 = 6;

/// A dot's diagonal (0 at the top-left … 4 at the bottom-right).
fn diag(i: usize) -> u32 {
    (i % 3 + i / 3) as u32
}

/// `pat`'s pose at `beat` (`None`: its still).
fn grid(pat: Pat, beat: Option<u32>) -> Grid {
    let mut d = [(UN, false); 9];
    match pat {
        Pat::Run | Pat::Think | Pat::Workers => {
            let b = beat.unwrap_or(2);
            for (i, dot) in d.iter_mut().enumerate() {
                *dot = match (b + 4 * LAP - diag(i)) % LAP {
                    0 => (1., true),
                    1 => (0.66, true),
                    2 => (0.4, false),
                    3 => (0.24, false),
                    _ => (UN, false),
                };
            }
        }
        Pat::Stream => {
            let typed = beat.map_or(2, |b| b % 4);
            for i in 0..3 {
                d[i] = (0.3, false);
                d[3 + i] = (0.5, false);
                d[6 + i] = if (i as u32) < typed { (1., true) } else { (UN, false) };
            }
        }
        Pat::Queued => d[4] = (0.74, false),
        Pat::Needs => {
            for i in [1, 3, 4, 5, 7] {
                d[i] = (1., true);
            }
        }
        Pat::Reconnect => {
            let head = beat.unwrap_or(0) % 8;
            for (k, l) in [(1., true), (0.6, false), (0.34, false)].into_iter().enumerate() {
                d[RING[((head + 8 - k as u32) % 8) as usize]] = l;
            }
        }
    }
    d
}

/// `g` turned `slots` eighths of a turn (45° each) clockwise: the ring
/// shifted, the centre fixed.
fn turn(g: Grid, slots: i32) -> Grid {
    let mut out = g;
    for (i, &at) in RING.iter().enumerate() {
        out[RING[(i as i32 + slots).rem_euclid(8) as usize]] = g[at];
    }
    out
}

/// Paints `d` in the `n` px box: one dot a lit level, origins and sizes on
/// device pixels (a 2 px dot stays one solid square at 1.25× or 1.5×).
fn paint(pen: &mut dyn Pen, n: f32, d: &Grid, ink: Ink) {
    let (o, cell) = if n >= LIFE { ([1., 6., 11.], 4.) } else { ([1., 4., 7.], 2.) };
    for (i, &(a, big)) in d.iter().enumerate() {
        if a <= 0.004 {
            continue;
        }
        let (x, y) = (o[i % 3], o[i / 3]);
        let c = ink.at(a.min(1.));
        if n >= LIFE && !big { pen.dot(x + 1., y + 1., 2., c) } else { pen.dot(x, y, cell, c) }
    }
}

fn beat(tick: Option<u32>) -> Option<u32> {
    tick.map(|t| t / PER_BEAT)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Family for Phosphor {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Phosphor
    }

    fn key(&self, pat: Pat, tick: Option<u32>) -> u32 {
        let pat = pat.legacy();
        let b = beat(tick);
        match pat {
            Pat::Run | Pat::Think | Pat::Workers => b.map_or(2, |b| b % LAP),
            Pat::Stream => b.map_or(2, |b| b % 4),
            Pat::Reconnect => b.map_or(0, |b| b % 8),
            Pat::Queued | Pat::Needs => 0,
        }
    }

    /// Every beat while it moves.
    fn next_change(&self, pat: Pat, tick: u32) -> Option<u32> {
        let pat = pat.legacy();
        pat.ambient().then(|| (tick / PER_BEAT + 1) * PER_BEAT)
    }

    fn pose(&self, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
        let pat = pat.legacy();
        if pat == Pat::Needs {
            return self.needs(pen, n, None, 0., ink);
        }
        paint(pen, n, &grid(pat, beat(tick)), ink);
    }

    /// The app's ping: a wave from the centre to the edges to the corners,
    /// lighting each as it passes, once; then the centre breathes.
    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink) {
        let mut d = grid(Pat::Needs, None);
        if let Some(k) = ping {
            let f = k * 4.;
            for (i, dot) in d.iter_mut().enumerate() {
                let ring = match i {
                    4 => 0.,
                    1 | 3 | 5 | 7 => 1.,
                    _ => 2.,
                };
                let boost = (1. - (ring - f).abs()).max(0.);
                if boost > 0.5 {
                    *dot = (1., true);
                } else if boost > 0.2 && dot.0 < 0.45 {
                    *dot = (0.45, false);
                }
            }
        }
        d[4].0 *= 1. - 0.6 * breath;
        paint(pen, n, &d, ink);
    }

    /// The app's round ring (`life/ring.svg`).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        pen.sprite(SharedString::new_static(crate::glyph::LIFE_RING), 0., 0., LIFE, c);
    }

    fn owns(&self, ch: &Change) -> Option<Duration> {
        match (ch.from, ch.to) {
            (f, Show::Mark(o)) if f.live() => Some(settle_len(o, lead(o), ch.tones)),
            (Show::Pat(Pat::Queued), Show::Pat(_)) => Some(ms(250)),
            (Show::Pat(_), Show::Pat(_)) => Some(2 * TURN),
            _ => None,
        }
    }

    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving {
        match (ch.from, ch.to) {
            // Fuse: every dot blooms full for 90 ms, then they go out
            // diagonal by diagonal under the mark (cancelled: no fuse, the
            // old pose goes out).
            (Show::Pat(from), Show::Mark(o)) => {
                let old = grid(from, beat(ch.old_tick));
                let cancel = o == Outcome::Cancelled;
                let start = if cancel { Duration::ZERO } else { ms(90) };
                let mut d = [(0., false); 9];
                for (i, dot) in d.iter_mut().enumerate() {
                    *dot = if !cancel && t < ms(90) {
                        (1., true)
                    } else {
                        let k = 1. - shot(t, start + STAGGER * diag(i), QUICK, &ease::LINEAR);
                        ((if cancel { old[i].0 } else { 0.74 }) * k, !cancel)
                    };
                }
                paint(pen, n, &d, ch.old_ink());
                settle(pen, n, o, t, lead(o), Some(ch.ground), ch.tones);
                settle_moving(t, lead(o))
            }
            // Ignite: the core blooms, and the new form leaves from it.
            (Show::Pat(Pat::Queued), Show::Pat(to)) => {
                let k = shot(t, Duration::ZERO, ms(250), &ease::OUT);
                let new = grid(to, beat(ch.new_tick));
                let mut d = new;
                for (i, dot) in d.iter_mut().enumerate() {
                    let from = if i == 4 { 1. } else { UN };
                    *dot = (lerp(from, new[i].0, k), new[i].1 || (i == 4 && t < ms(130)));
                }
                paint(pen, n, &d, ch.new_ink());
                Moving::Frame
            }
            // H2's turn, kept: the old pattern turned an eighth, then the
            // new one arriving from an eighth back.
            (Show::Pat(from), Show::Pat(to)) => {
                let d = if t < TURN { turn(grid(from, beat(ch.old_tick)), 1) } else { turn(grid(to, beat(ch.new_tick)), -1) };
                paint(pen, n, &d, ch.new_ink());
                Moving::Frame
            }
            _ => Moving::Frame,
        }
    }
}

/// Each of the turn's two poses (66 ms: 2 ticks at 30 Hz).
const TURN: Duration = ms(66);

/// Where the mark starts writing on after the fuse (cancelled: at once).
fn lead(o: Outcome) -> Duration {
    if o == Outcome::Cancelled { ms(40) } else { ms(150) }
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui_kit's glob brings its own `test`; the builtin one here.
    use crate::spinner::{Prim, Recorder};
    use std::prelude::v1::test;

    fn ink() -> Ink {
        Ink { mark: hsla(0.9, 0.8, 0.6, 1.), ground: hsla(0.6, 0.2, 0.12, 1.) }
    }

    /// A turn is a ring shift: eight are a whole turn, the centre fixed, and
    /// the plus is its own quarter turn.
    #[test]
    fn a_turn_is_a_ring_shift() {
        let p = grid(Pat::Needs, None);
        assert_eq!(turn(turn(p, 1), -1), p);
        assert_eq!(turn(p, 8), p);
        assert_eq!(turn(p, 2), p, "the plus is its own quarter turn");
        assert_ne!(turn(p, 1), p, "and an × at 45°");
        let run = grid(Pat::Run, Some(3));
        for k in 0..8 {
            assert_eq!(turn(run, k)[4], run[4], "the centre holds");
        }
    }

    /// Running: a front of light crosses the grid diagonal by diagonal, one
    /// a beat, over a 6-beat lap; its head dots bloom.
    #[test]
    fn the_front_crosses_a_diagonal_a_beat() {
        for b in 0..12u32 {
            let g = grid(Pat::Run, Some(b));
            for (i, d) in g.iter().enumerate() {
                let lit = d.0 == 1.;
                assert_eq!(lit, (b % LAP) == diag(i), "beat {b}, dot {i}");
                assert_eq!(d.1, matches!((b + 4 * LAP - diag(i)) % LAP, 0 | 1), "beat {b}, dot {i}: the head and its wake bloom");
            }
        }
        assert_eq!(grid(Pat::Run, None), grid(Pat::Run, Some(2)), "its still: the front across the middle");
        assert_eq!(Phosphor.next_change(Pat::Run, 5), Some(8));
        assert_eq!(Phosphor.next_change(Pat::Queued, 5), None);
        let wakes = (0..32).filter(|t| Phosphor.key(Pat::Run, Some(*t)) != Phosphor.key(Pat::Run, Some(t + 1))).count();
        assert_eq!(wakes, 8, "8 a second");
    }

    /// At 16 px a lit dot blooms 2 → 4 px on its 5-px grid (1, 6, 11); an
    /// unlit one is 2 px in its middle. At 10 px every dot is 2 px (1, 4, 7).
    #[test]
    fn lit_dots_bloom_at_16_px() {
        let mut r = Recorder::new(1.);
        Phosphor.pose(&mut r, 16., Pat::Needs, None, ink());
        let sizes: Vec<(f32, f32, f32)> =
            r.prims.iter().map(|p| if let Prim::Quad(x, y, w, _, _) = p { (*x, *y, *w) } else { panic!() }).collect();
        assert_eq!(sizes.len(), 9);
        assert_eq!(sizes[4], (6., 6., 4.), "the centre lit, bloomed");
        assert_eq!(sizes[0], (2., 2., 2.), "a corner unlit, 2 px in its cell");
        let mut r = Recorder::new(1.);
        Phosphor.pose(&mut r, 10., Pat::Needs, None, ink());
        assert!(r.prims.iter().all(|p| matches!(p, Prim::Quad(_, _, 2., 2., _))));
        assert!(matches!(r.prims[4], Prim::Quad(4., 4., 2., 2., _)));
    }

    /// Each state's still pose is its own shape: never colour alone.
    #[test]
    fn every_phosphor_still_is_its_own() {
        let all = [Pat::Run, Pat::Stream, Pat::Queued, Pat::Needs, Pat::Reconnect];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(grid(*a, None), grid(*b, None), "{a:?} {b:?}");
            }
        }
    }

    /// Needs you's ping: a wave from the centre to the corners over its
    /// one-shot; the breath dims the centre to 40 %.
    #[test]
    fn needs_you_pings_out_and_breathes() {
        let dots = |ping: Option<f32>, breath: f32| {
            let mut r = Recorder::new(1.);
            Phosphor.needs(&mut r, 10., ping, breath, ink());
            r.prims.iter().map(Prim::color).collect::<Vec<_>>()
        };
        let still = dots(None, 0.);
        assert_eq!(still.len(), 9, "the plus's nine dots, lit or not");
        assert_eq!(dots(Some(0.5), 0.)[0], ink().at(1.), "half way: the corners lit");
        assert_eq!(dots(Some(0.5), 0.)[4], still[4]);
        assert_ne!(dots(Some(0.), 0.)[0], ink().at(1.), "at its start the corners are dark");
        assert_eq!(dots(None, 1.)[4], ink().at(1. - 0.6), "the centre at 40 %");
    }
}
