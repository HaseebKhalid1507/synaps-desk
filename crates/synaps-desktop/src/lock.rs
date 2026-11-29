//! Lock (spinners/NOTES.md §"Port spec: Lock"; the default style): a
//! reticle. Four corner brackets ratchet a quarter turn round a pip,
//! pinching in as they go, then hold for twice as long; every state is
//! something the reticle does (open brackets: queued; a crosshair closed on
//! the pip: needs you; the frame of a cross or a dash: failed, cancelled;
//! gone, leaving the tick: done).
//!
//! Running steps every 5 beats on the quarter-beat grid: the first 6
//! ticks turn (five in-between poses and the landing), the other 14 hold
//! the rest pose, which a four-fold figure lands on again. So a running
//! site wakes the layer 6 times a step (9.6 a second), all of them on the
//! same ticks app-wide, and never while it holds.
//!
//! The 16 px turn is five pre-cut sprites (`lock/turn16~k.svg`, written
//! here as `glyph.rs` writes its cuts). At 10 px and 1× a turned 2 px arm
//! reads soft as a sprite: on bella every in-between pose had 36 to 52 of
//! its 196 pixels anti-aliased, between the ground and the mark. So the
//! 10 px turn, and every free rotation of a change, is the shape on whole
//! device pixels ([`raster`]: no pixel between the two, the same 6 wakes
//! a step); `SYNAPS_DESK_LOCK10=sprite` shows the sprites instead.

use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::time::Duration;

use gpui_kit::*;

use crate::motion::{BASE, SIG, ease, mix};
use crate::spinner::{
    Change, Family, Ink, LIFE, Moving, Outcome, PER_BEAT, Pat, Pen, Show, SpinnerStyle, TICK, mark, ms, settle, settle_len, settle_moving,
    shot,
};

pub(crate) struct Lock;

/// A step: 5 beats.
pub(crate) const STEP: u32 = 5 * PER_BEAT;
/// Its turn: the first 6 ticks (187.5 ms); the rest of the step holds.
pub(crate) const TURN: u32 = 6;
/// A turn sprite's margin round the box (a turned corner leans out).
const MARGIN: f32 = 2.;
/// Lit dots' level where the streaming row is not typed (the mock's).
const UNLIT: f32 = 0.16;

/// The reticle in an `n` px box (NOTES §Geometry).
struct Geo {
    /// The brackets' box: its origin and side.
    o: f32,
    s: f32,
    arm: f32,
    th: f32,
    pip: f32,
    /// How far a turn pinches in at its middle.
    pinch: f32,
}

fn geo(n: f32) -> Geo {
    if n >= LIFE {
        Geo { o: 2., s: 12., arm: 4., th: 2., pip: 4., pinch: 1.5 }
    } else {
        Geo { o: 0., s: 10., arm: 3., th: 2., pip: 2., pinch: 1. }
    }
}

/// Every corner (bit 0 top-left, clockwise).
const ALL: u8 = 0b1111;

/// The brackets' rects (x, y, w, h), their box inset `inset`: each is its
/// horizontal arm and the rest of its vertical one.
fn rects(g: &Geo, inset: f32, mask: u8) -> impl Iterator<Item = [f32; 4]> {
    let (lo, hi, a, th) = (g.o + inset, g.o + g.s - inset, g.arm, g.th);
    [(lo, lo, true, true), (hi, lo, false, true), (hi, hi, false, false), (lo, hi, true, false)]
        .into_iter()
        .enumerate()
        .filter(move |(i, _)| mask & (1 << i) != 0)
        .flat_map(move |(_, (cx, cy, right, down))| {
            [
                [if right { cx } else { cx - a }, if down { cy } else { cy - th }, a, th],
                [if right { cx } else { cx - th }, if down { cy + th } else { cy - a }, th, a - th],
            ]
        })
}

fn brackets(pen: &mut dyn Pen, g: &Geo, inset: f32, c: Hsla, mask: u8) {
    for [x, y, w, h] in rects(g, inset, mask) {
        pen.quad(x, y, w, h, c);
    }
}

fn pip(pen: &mut dyn Pen, n: f32, s: f32, c: Hsla) {
    if s > 0.01 {
        pen.quad((n - s) / 2., (n - s) / 2., s, s, c);
    }
}

/// The turn at its tick `u` (1..6): its angle (radians, clockwise) and
/// how far it pinches in (`sin(π·p)` of the size's pinch, `p` on `inout`).
pub(crate) fn turn_at(n: f32, u: u32) -> (f32, f32) {
    let p = ease::INOUT.sample(u as f32 / TURN as f32);
    (p * FRAC_PI_2, (PI * p).sin() * geo(n).pinch)
}

/// A running pose's key: its turn's tick (1..6), 0 at rest.
fn turn_tick(tick: Option<u32>) -> u32 {
    tick.map_or(0, |t| t % STEP).min(TURN) % TURN
}

const TURN16: [&str; 5] = ["lock/turn16~1.svg", "lock/turn16~2.svg", "lock/turn16~3.svg", "lock/turn16~4.svg", "lock/turn16~5.svg"];
const TURN10: [&str; 5] = ["lock/turn10~1.svg", "lock/turn10~2.svg", "lock/turn10~3.svg", "lock/turn10~4.svg", "lock/turn10~5.svg"];

/// A turn sprite's SVG (`lock/turn16~3.svg`: the 16 px brackets at the
/// turn's third tick), written from the table: its box with [`MARGIN`]
/// round it, the brackets pinched and turned about the centre.
pub(crate) fn svg(path: &str) -> Option<String> {
    let rest = path.strip_prefix("lock/turn")?.strip_suffix(".svg")?;
    let (n, k) = rest.split_once('~')?;
    let n: f32 = match n {
        "16" => 16.,
        "10" => 10.,
        _ => return None,
    };
    let k: u32 = k.parse().ok().filter(|k| (1..TURN).contains(k))?;
    let (angle, pinch) = turn_at(n, k);
    let (m, w) = (MARGIN, n + 2. * MARGIN);
    let c = n / 2.;
    let d: String = rects(&geo(n), pinch, ALL).map(|[x, y, w, h]| format!("M{x:.3} {y:.3}h{w}v{h}h-{w}z")).collect();
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{w}" viewBox="-{m} -{m} {w} {w}"><path d="{d}" fill="#000" transform="rotate({:.3} {c} {c})"/></svg>"##,
        angle.to_degrees()
    ))
}

/// `SYNAPS_DESK_LOCK10=sprite`: the 10 px turn as its sprites (the
/// softness evidence), not on whole pixels.
fn sprite10() -> bool {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var("SYNAPS_DESK_LOCK10").as_deref() == Ok("sprite"));
    *ON
}

/// `rects` turned `angle` (radians, clockwise) about the centre of the
/// `n` px box, on the device-pixel grid of scale `s`: each device pixel it
/// covers at least half of (sampled 4 × 4), clipped to the box, as runs of
/// whole-pixel quads (in px from the box).
pub(crate) fn raster(rects: &[[f32; 4]], n: f32, angle: f32, s: f32) -> Vec<[f32; 4]> {
    let dev = (n * s).round().max(1.) as i32;
    let c = n / 2.;
    let (sin, cos) = angle.sin_cos();
    let inside = |x: f32, y: f32| {
        let (dx, dy) = (x - c, y - c);
        let (ux, uy) = (c + dx * cos + dy * sin, c - dx * sin + dy * cos);
        rects.iter().any(|r| ux >= r[0] && ux < r[0] + r[2] && uy >= r[1] && uy < r[1] + r[3])
    };
    let covered = |i: i32, j: i32| {
        let mut k = 0;
        for a in 0..4 {
            for b in 0..4 {
                let (x, y) = ((i as f32 + (a as f32 + 0.5) / 4.) / s, (j as f32 + (b as f32 + 0.5) / 4.) / s);
                k += u32::from(inside(x, y));
            }
        }
        k >= 8
    };
    let mut out = Vec::new();
    for j in 0..dev {
        let mut run = None;
        for i in 0..=dev {
            match (i < dev && covered(i, j), run) {
                (true, None) => run = Some(i),
                (false, Some(i0)) => {
                    out.push([i0 as f32 / s, j as f32 / s, (i - i0) as f32 / s, 1. / s]);
                    run = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// A 10 px turn pose on whole pixels, by its tick and the scale's bits.
type Turn10 = ((u32, u32), std::rc::Rc<[[f32; 4]]>);

thread_local! {
    /// The 10 px turn's poses on whole pixels, by tick and scale: computed
    /// once each (the layer paints them 5 times a step).
    static TURNS10: RefCell<Vec<Turn10>> = const { RefCell::new(Vec::new()) };
}

fn turn10(u: u32, s: f32) -> std::rc::Rc<[[f32; 4]]> {
    let key = (u, s.to_bits());
    TURNS10.with(|t| {
        if let Some((_, q)) = t.borrow().iter().find(|(k, _)| *k == key) {
            return q.clone();
        }
        let (angle, pinch) = turn_at(10., u);
        let shape: Vec<[f32; 4]> = rects(&geo(10.), pinch, ALL).collect();
        let q: std::rc::Rc<[[f32; 4]]> = raster(&shape, 10., angle, s).into();
        let mut t = t.borrow_mut();
        if t.len() >= 4 * TURN as usize {
            t.clear();
        }
        t.push((key, q.clone()));
        q
    })
}

/// The brackets at the turn's tick `u` (1..6).
fn turned(pen: &mut dyn Pen, n: f32, u: u32, c: Hsla) {
    if n >= LIFE || sprite10() {
        let table = if n >= LIFE { &TURN16 } else { &TURN10 };
        pen.sprite(SharedString::new_static(table[(u - 1) as usize]), -MARGIN, -MARGIN, n + 2. * MARGIN, c);
    } else {
        for [x, y, w, h] in turn10(u, pen.scale()).iter() {
            pen.quad(*x, *y, *w, *h, c);
        }
    }
}

/// `shape` turned `angle` freely (a change's motion), on whole pixels.
fn turned_free(pen: &mut dyn Pen, n: f32, shape: &[[f32; 4]], angle: f32, c: Hsla) {
    if angle.abs() < 1e-4 {
        for [x, y, w, h] in shape {
            pen.quad(*x, *y, *w, *h, c);
        }
        return;
    }
    for [x, y, w, h] in raster(shape, n, angle, pen.scale()) {
        pen.quad(x, y, w, h, c);
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

impl Family for Lock {
    fn style(&self) -> SpinnerStyle {
        SpinnerStyle::Lock
    }

    fn key(&self, pat: Pat, tick: Option<u32>) -> u32 {
        match pat {
            Pat::Run => turn_tick(tick),
            Pat::Stream => tick.map_or(2, |t| (t / PER_BEAT) % 4),
            Pat::Reconnect => tick.map_or(0, |t| (t / (2 * PER_BEAT)) % 2),
            Pat::Queued | Pat::Needs => 0,
        }
    }

    /// Running: the next tick while it turns, else the next step's first
    /// turning tick (NOTES: `u = tick % 20`; 6 wakes a step). Streaming:
    /// the next beat. Reconnecting: every other beat.
    fn next_change(&self, pat: Pat, tick: u32) -> Option<u32> {
        match pat {
            Pat::Run => {
                let u = tick % STEP;
                Some(if u < TURN { tick + 1 } else { tick - u + STEP + 1 })
            }
            Pat::Stream => Some((tick / PER_BEAT + 1) * PER_BEAT),
            Pat::Reconnect => Some((tick / (2 * PER_BEAT) + 1) * 2 * PER_BEAT),
            Pat::Queued | Pat::Needs => None,
        }
    }

    fn pose(&self, pen: &mut dyn Pen, n: f32, pat: Pat, tick: Option<u32>, ink: Ink) {
        let g = geo(n);
        match pat {
            Pat::Run => {
                match turn_tick(tick) {
                    0 => brackets(pen, &g, 0., ink.mark, ALL),
                    u => turned(pen, n, u, ink.mark),
                }
                pip(pen, n, g.pip, ink.mark);
            }
            // The reticle as a field, a line typing across it.
            Pat::Stream => {
                brackets(pen, &g, 0., ink.at(0.5), ALL);
                let typed = self.key(pat, tick);
                let (xs, y, h) = if n >= LIFE { ([3., 7., 11.], 6., 4.) } else { ([1., 4., 7.], 4., 2.) };
                for (i, x) in xs.into_iter().enumerate() {
                    pen.quad(x, y, 2., h, ink.at(if (i as u32) < typed { 1. } else { UNLIT }));
                }
            }
            Pat::Queued => brackets(pen, &g, 0., ink.at(0.74), ALL),
            Pat::Needs => self.needs(pen, n, None, 0., ink),
            // Searching: the two diagonals answer each other.
            Pat::Reconnect => {
                let pair = if self.key(pat, tick) == 1 { 0b1010 } else { 0b0101 };
                brackets(pen, &g, 0., ink.at(0.22), ALL & !pair);
                brackets(pen, &g, 0., ink.at(0.9), pair);
            }
        }
    }

    /// Locked on: the reticle squared up as a crosshair (the app's plus),
    /// its ticks closing in from 4 px out over 320 ms `out` as it pings;
    /// its pip breathing after.
    fn needs(&self, pen: &mut dyn Pen, n: f32, ping: Option<f32>, breath: f32, ink: Ink) {
        let k = ping.map_or(1., |p| shot(SIG.mul_f32(p.clamp(0., 1.)), Duration::ZERO, ms(320), &ease::OUT));
        let off = (1. - k) * 4.;
        let c = ink.at((0.3 + k).min(1.));
        let (len, e) = if n >= LIFE { (3., 2.) } else { (2., 1.) };
        let m = n / 2. - 1.;
        pen.quad(m, e - off, 2., len, c);
        pen.quad(m, n - e - len + off, 2., len, c);
        pen.quad(e - off, m, len, 2., c);
        pen.quad(n - e - len + off, m, len, 2., c);
        pip(pen, n, geo(n).pip, ink.at(1. - 0.6 * breath));
    }

    /// At 16 px the brackets are a mark's frame (the round ring's place).
    fn frame16(&self, pen: &mut dyn Pen, c: Hsla) {
        brackets(pen, &geo(LIFE), 0., c, ALL);
    }

    fn owns(&self, ch: &Change) -> Option<Duration> {
        match (ch.from, ch.to) {
            (f, Show::Mark(Outcome::Done)) if f.live() => Some(settle_len(Outcome::Done, ms(140), ch.tones)),
            (f, Show::Mark(_)) if f.live() => Some(ms(310)),
            (Show::Pat(Pat::Queued), t) if t.live() => Some(ms(260)),
            _ => None,
        }
    }

    fn change(&self, pen: &mut dyn Pen, n: f32, ch: &Change, t: Duration) -> Moving {
        let g = geo(n);
        let (c, ps, ground) = (n / 2., g.pip, ch.ground);
        match ch.to {
            // Release: the brackets turn once more, close on the centre and
            // are gone; the pip fades; the tick is what is left.
            Show::Mark(Outcome::Done) => {
                let k = shot(t, Duration::ZERO, ms(170), &ease::INOUT);
                if k < 1. {
                    let shape: Vec<[f32; 4]> = rects(&g, k * (g.s / 2. - g.th), ALL).collect();
                    turned_free(pen, n, &shape, k * FRAC_PI_2, mix(ground, ch.old, 1. - 0.7 * k));
                }
                if t < ms(120) {
                    pip(pen, n, ps, mix(ground, ch.old, 1. - shot(t, ms(40), ms(80), &ease::OUT)));
                }
                settle(pen, n, Outcome::Done, t, ms(140), None, ch.tones);
                settle_moving(t, ms(140))
            }
            // The brackets stay as the mark's frame (they go at 10 px); the
            // pip becomes the mark.
            Show::Mark(o) => {
                let tone = ch.tones.of(o, 0.);
                let level = lerp(1., o.frame().unwrap_or(1.), shot(t, ms(60), BASE, &ease::OUT));
                let col = mix(ch.old, tone, shot(t, Duration::ZERO, ms(90), &ease::OUT));
                if o == Outcome::Cancelled {
                    // The pip flattens into the dash.
                    let k = shot(t, Duration::ZERO, ms(180), &ease::OUT);
                    if n >= LIFE {
                        brackets(pen, &g, 0., mix(ground, col, level), ALL);
                    } else if t < ms(180) {
                        brackets(pen, &g, 0., mix(ground, col, 1. - k), ALL);
                    }
                    if t < ms(180) {
                        let d = if n >= LIFE { [5., 7.25, 6., 1.5] } else { [1., 4., 8., 2.] };
                        let s0 = c - ps / 2.;
                        pen.quad(lerp(s0, d[0], k), lerp(s0, d[1], k), lerp(ps, d[2], k), lerp(ps, d[3], k), col);
                    } else {
                        mark(pen, n, o, 1., tone);
                    }
                    return Moving::Frame;
                }
                // Failed kicks out 1.5 px and back as it turns `err`.
                if n >= LIFE {
                    let kick = if o == Outcome::Failed { -1.5 * (PI * shot(t, Duration::ZERO, ms(220), &ease::OUT)).sin() } else { 0. };
                    brackets(pen, &g, kick, mix(ground, col, level), ALL);
                } else if t < ms(160) {
                    brackets(pen, &g, 0., mix(ground, col, 1. - shot(t, Duration::ZERO, ms(160), &ease::OUT)), ALL);
                }
                // The pip turns 45° and shrinks as the mark writes on.
                if t < ms(110) {
                    let k = shot(t, Duration::ZERO, ms(110), &ease::INOUT);
                    let s0 = c - ps / 2.;
                    turned_free(pen, n, &[[s0, s0, ps, ps]], k * FRAC_PI_4, mix(ground, col, 1. - k * 0.999));
                }
                mark(pen, n, o, shot(t, ms(70), BASE - ms(40), &ease::LINEAR), tone);
                Moving::Frame
            }
            // Acquire (queued → running): the pip lands, the brackets come
            // up to full and take their first turn 30 ms in.
            Show::Pat(_) => {
                let k = shot(t, Duration::ZERO, ms(140), &ease::OUT);
                let u = (t.saturating_sub(ms(30)).as_nanos() / TICK.as_nanos()) as u32;
                let col = mix(ground, ch.new, lerp(0.74, 1., k));
                if t > ms(30) && (1..TURN).contains(&u) {
                    turned(pen, n, u, col);
                } else {
                    brackets(pen, &g, 0., col, ALL);
                }
                pip(pen, n, ps * k, ch.new);
                Moving::Frame
            }
        }
    }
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

    /// NOTES' table: the five in-between poses' angles and pinches.
    #[test]
    fn the_turn_is_the_specs_table() {
        let table = [(2.5, 0.13, 0.09), (13.4, 0.68, 0.45), (45.0, 1.50, 1.00), (76.6, 0.68, 0.45), (87.5, 0.13, 0.09)];
        for (k, (deg, p16, p10)) in (1..TURN).zip(table) {
            let (a16, q16) = turn_at(16., k);
            let (a10, q10) = turn_at(10., k);
            assert!((a16.to_degrees() - deg).abs() < 0.1 && (a10 - a16).abs() < 1e-6, "{k}: {}°", a16.to_degrees());
            assert!((q16 - p16).abs() < 0.01 && (q10 - p10).abs() < 0.01, "{k}: {q16} {q10}");
        }
    }

    /// Running: a step is 5 beats, 6 wakes each (9.6 a second), on the
    /// same ticks for every running site; the rest pose holds 14 ticks.
    #[test]
    fn running_wakes_six_times_a_step() {
        let mut wakes = Vec::new();
        let mut t = 0;
        while t < 32 * 5 {
            let next = Lock.next_change(Pat::Run, t);
            assert!(next.is_some_and(|n| n > t), "running always wakes again, later: {next:?} after {t}");
            t = next.unwrap_or(u32::MAX);
            wakes.push(t);
        }
        assert_eq!(&wakes[..7], [1, 2, 3, 4, 5, 6, 21]);
        assert_eq!(wakes.iter().filter(|&&w| w <= 160).count(), 48, "5 s: 48 wakes, 9.6 a second");
        for t in 0..60 {
            let u = t % STEP;
            assert_eq!(Lock.key(Pat::Run, Some(t)) != 0, (1..6).contains(&u), "{t}: turning only on ticks 1–5 of a step");
        }
        assert_eq!(Lock.key(Pat::Run, None), 0, "the still pose is the rest pose");
        assert_eq!(Lock.next_change(Pat::Run, 26), Some(41));
        assert_eq!(Lock.next_change(Pat::Stream, 5), Some(8));
        assert_eq!(Lock.next_change(Pat::Reconnect, 5), Some(8));
        assert_eq!(Lock.next_change(Pat::Reconnect, 8), Some(16), "the pairs swap every 2 beats");
    }

    /// Release: the brackets turn and close first; the tick writes on only
    /// from 140 ms, over `base`, and is whole by 340.
    #[test]
    fn the_release_writes_the_tick_on_from_140_ms() {
        let ch = Change {
            from: Show::Pat(Pat::Run),
            to: Show::Mark(Outcome::Done),
            old: ink().mark,
            new: ink().mark,
            ground: ink().ground,
            tones: crate::spinner::Tones::one(ink().mark),
            old_tick: Some(3),
            new_tick: None,
        };
        let tick = |t: u64| {
            let mut r = Recorder::new(1.);
            Lock.change(&mut r, 16., &ch, ms(t));
            r.prims.iter().find_map(|p| match p {
                Prim::Sprite(path, ..) if path.starts_with("life/") => Some(path.to_string()),
                _ => None,
            })
        };
        for t in [0, 60, 120, 140] {
            assert_eq!(tick(t), None, "{t} ms: the brackets first");
        }
        assert!(tick(200).is_some_and(|p| !p.ends_with("~12.svg")), "writing on: {:?}", tick(200));
        assert!(tick(340).is_some_and(|p| p.ends_with("~12.svg")), "whole: {:?}", tick(340));
    }

    fn draw(n: f32, pat: Pat, tick: Option<u32>) -> Vec<Prim> {
        let mut r = Recorder::new(1.);
        Lock.pose(&mut r, n, pat, tick, ink());
        r.prims
    }

    /// The rest pose (NOTES §Geometry): 8 quads and the pip, every quad on
    /// whole pixels inside the box; the 16 px brackets in 2…14, the 10 px
    /// ones the whole box.
    #[test]
    fn the_rest_pose_is_eight_quads_and_a_pip() {
        let quads = |p: &[Prim]| {
            p.iter().map(|q| if let Prim::Quad(x, y, w, h, _) = q { [*x, *y, *w, *h] } else { panic!("{q:?}") }).collect::<Vec<_>>()
        };
        let q16 = quads(&draw(16., Pat::Run, None));
        assert_eq!(q16.len(), 9);
        assert_eq!(q16[8], [6., 6., 4., 4.], "the pip");
        assert_eq!(&q16[..2], [[2., 2., 4., 2.], [2., 4., 2., 2.]], "the top-left bracket: its arm, then the rest of its side");
        let q10 = quads(&draw(10., Pat::Run, None));
        assert_eq!(q10[8], [4., 4., 2., 2.]);
        assert_eq!(&q10[..2], [[0., 0., 3., 2.], [0., 2., 2., 1.]]);
        for (n, q) in [(16., &q16), (10., &q10)] {
            for r in q.iter() {
                assert!(
                    r.iter().all(|v| v.fract() == 0.) && r[0] >= 0. && r[1] >= 0. && r[0] + r[2] <= n && r[1] + r[3] <= n,
                    "{n}: {r:?}"
                );
            }
        }
        let (lo, hi) = q16.iter().fold((f32::MAX, 0f32), |(lo, hi), r| (lo.min(r[0]), hi.max(r[0] + r[2])));
        assert_eq!((lo, hi), (2., 14.));
    }

    /// The turn: 16 px a sprite and the pip; 10 px whole-pixel quads in the
    /// box, its pose at 45° four-fold symmetric.
    #[test]
    fn the_turn_is_a_sprite_or_whole_pixels() {
        let p = draw(16., Pat::Run, Some(3));
        assert_eq!(p.len(), 2, "the turned brackets and the pip: {p:?}");
        assert!(matches!(&p[0], Prim::Sprite(path, x, _, s, _) if &**path == "lock/turn16~3.svg" && *x == -2. && *s == 20.), "{p:?}");
        assert!(matches!(p[1], Prim::Quad(6., 6., 4., 4., _)) && p.len() == 2);
        assert_eq!(draw(16., Pat::Run, Some(23)), p, "every step turns alike");
        for s in [1., 1.5, 2.] {
            let q = turn10(3, s);
            let cells: std::collections::HashSet<(i32, i32)> = q
                .iter()
                .flat_map(|r| {
                    let (i0, j, w) = ((r[0] * s).round() as i32, (r[1] * s).round() as i32, (r[2] * s).round() as i32);
                    (i0..i0 + w).map(move |i| (i, j))
                })
                .collect();
            let dev = (10. * s).round() as i32;
            assert!(!cells.is_empty() && cells.iter().all(|&(i, j)| (0..dev).contains(&i) && (0..dev).contains(&j)), "{s}: in the box");
            for &(i, j) in &cells {
                assert!(cells.contains(&(dev - 1 - j, i)), "{s}: a quarter turn of the 45° pose is itself at ({i}, {j})");
            }
            for r in q.iter() {
                assert!(r.iter().all(|v| ((v * s).round() - v * s).abs() < 1e-3), "{s}: whole device pixels: {r:?}");
            }
        }
        // Unturned, the raster is the rest pose's own pixels.
        let shape: Vec<[f32; 4]> = rects(&geo(10.), 0., ALL).collect();
        let area: f32 = raster(&shape, 10., 0., 1.).iter().map(|r| r[2] * r[3]).sum();
        assert_eq!(area, 4. * (3. * 2. + 2. * 1.));
    }

    /// The turn sprites: served for both sizes, ticks 1–5 only, written from
    /// the table (the 45° one turned 45°, pinched 1.5 px).
    #[test]
    fn the_turn_sprites_are_written_from_the_table() {
        use gpui_kit::AssetSource as _;
        for n in ["16", "10"] {
            for k in 1..TURN {
                let path = format!("lock/turn{n}~{k}.svg");
                let svg = crate::glyph::Sprites.load(&path).unwrap().unwrap_or_else(|| panic!("{path}"));
                assert_eq!(&*svg, super::svg(&path).unwrap().as_bytes());
            }
            assert!(super::svg(&format!("lock/turn{n}~0.svg")).is_none() && super::svg(&format!("lock/turn{n}~6.svg")).is_none());
        }
        assert!(super::svg("lock/turn12~3.svg").is_none());
        let s = super::svg("lock/turn16~3.svg").unwrap();
        assert!(s.contains(r#"rotate(45.000 8 8)"#) && s.contains("M3.500 3.500h4v2h-4z"), "{s}");
        assert!(s.contains(r#"viewBox="-2 -2 20 20""#), "{s}");
        assert_eq!(TURN16.map(|p| super::svg(p).is_some()), [true; 5]);
        assert_eq!(TURN10.map(|p| super::svg(p).is_some()), [true; 5]);
    }

    /// Every state's still pose is its own shape (never colour alone), at
    /// both sizes.
    #[test]
    fn every_lock_still_is_its_own_shape() {
        for n in [16., 10.] {
            let shapes: Vec<Vec<[f32; 4]>> = [Pat::Run, Pat::Stream, Pat::Queued, Pat::Needs, Pat::Reconnect]
                .iter()
                .map(|&p| {
                    draw(n, p, None)
                        .iter()
                        .filter_map(|q| if let Prim::Quad(x, y, w, h, _) = q { Some([*x, *y, *w, *h]) } else { None })
                        .collect()
                })
                .collect();
            for i in 0..shapes.len() {
                for j in i + 1..shapes.len() {
                    // Queued and reconnecting are both the bare brackets (NOTES):
                    // all at 74 %, or faint with one diagonal pair lit.
                    if (i, j) == (2, 4) {
                        continue;
                    }
                    assert_ne!(shapes[i], shapes[j], "{n}: {i} and {j}");
                }
            }
        }
    }

    /// Needs you: the crosshair's ticks close in from 4 px out over 320 ms,
    /// once; the pip breathes to 40 %.
    #[test]
    fn needs_you_closes_in_then_breathes() {
        let ticks = |ping: Option<f32>| {
            let mut r = Recorder::new(1.);
            Lock.needs(&mut r, 16., ping, 0., ink());
            r.prims
        };
        assert!(ticks(None).len() >= 5, "the crosshair: four ticks and the pip: {:?}", ticks(None));
        assert!(matches!(ticks(Some(0.))[0], Prim::Quad(7., -2., 2., 3., _)), "{:?}", ticks(Some(0.)));
        assert_eq!(ticks(Some(0.6)), ticks(None), "closed by 320 ms");
        assert!(matches!(ticks(None)[0], Prim::Quad(7., 2., 2., 3., _)));
        let mut r = Recorder::new(1.);
        Lock.needs(&mut r, 16., None, 1., ink());
        assert_eq!(r.prims[4].color(), ink().at(1. - 0.6), "the pip at 40 %");
    }
}
