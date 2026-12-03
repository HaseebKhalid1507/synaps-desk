//! The dial ([`super`]): its range from the model's peak and the peak's
//! decay, its scale's numerals at each width, the needle's damping (no
//! overshoot, no jitter, a settle and then no wake), its geometry (the
//! readouts clear of the needle at rest and of the numerals; the box
//! inside the panel's padding) and what it draws (quads and sprites only).

use std::prelude::v1::test;
use std::time::{Duration, Instant};

use super::*;
use crate::spinner::{Prim, Recorder};

/// The range: the first of 1, 1.5, 2, 3, 4, 5, 6, 8, 10 × 10^k at or over
/// 1.1 × the peak (NOTES: 348 → 400, so 260 sits at two thirds); 200
/// before any call is timed.
#[test]
fn the_top_is_the_first_step_over_the_peak_and_a_tenth() {
    let cases = [
        (348., 400.),
        (181.8, 200.),
        (182., 300.),
        (90., 100.),
        (91., 150.),
        (500., 600.),
        (730., 1000.),
        (1., 10.),
        (2_500., 3_000.),
        (99_999., 150_000.),
    ];
    for (peak, top) in cases {
        assert_eq!(top_for(peak), top, "{peak}");
    }
    assert_eq!(top_of(None), DEFAULT_TOP);
    assert_eq!(top_of(Some(348.)), 400.);
    assert!((260. / top_of(Some(348.)) - 0.65).abs() < 0.01);
    assert_eq!(top_for(f64::INFINITY), DEFAULT_TOP, "no number: the default");
}

/// The peak decays with its half-life; a slower call keeps the peak's
/// clock, a faster one (or one over the decayed peak) is the new peak.
#[test]
fn the_peak_decays_and_a_faster_call_replaces_it() {
    let t0 = Instant::now();
    let p = noted(None, 300., t0).unwrap();
    assert_eq!(p.now(t0), 300.);
    assert!((p.now(t0 + HALF_LIFE) - 150.).abs() < 1e-6, "halved in its half-life");
    assert!((p.now(t0 + HALF_LIFE * 2) - 75.).abs() < 1e-6);
    // A slower call: the peak and its clock stand.
    let q = noted(Some(p), 200., t0 + Duration::from_secs(60)).unwrap();
    assert_eq!(q, p);
    // Past a half-life, 200 is over the decayed 150: the new peak.
    let r = noted(Some(p), 200., t0 + HALF_LIFE).unwrap();
    assert_eq!(r.now(t0 + HALF_LIFE), 200.);
    // Nothing timed is nothing.
    assert_eq!(noted(Some(p), f64::NAN, t0), Some(p));
    assert_eq!(noted(None, 0., t0), None);
}

/// Per model, `anthropic/m` and `m` alike, another provider's apart.
#[test]
fn peaks_are_kept_per_model() {
    let t0 = Instant::now();
    note("anthropic/claude-x", 320., t0);
    note("claude-x", 280., t0);
    note("bedrock/claude-x", 90., t0);
    assert_eq!(peak("claude-x", t0), Some(320.));
    assert_eq!(peak("anthropic/claude-x", t0), Some(320.));
    assert_eq!(peak("bedrock/claude-x", t0), Some(90.));
    assert_eq!(peak("claude-y", t0), None);
    assert_eq!(top_of(peak("claude-x", t0)), 400.);
}

fn labels(s: &Scale) -> Vec<&str> {
    s.labels.iter().map(|(_, t)| t.as_str()).collect()
}

/// Whole numerals in a unit the plate names: 400 is 0..4 ×100; 200 is
/// 0, 5 .. 20 ×10; 1000 is 0, 2 .. 10 ×100; narrow, more than six
/// numerals draw every other; the minor ticks between.
#[test]
fn the_scale_counts_whole_numerals_in_its_unit() {
    let s = scale(400., false);
    assert_eq!((labels(&s), s.unit_text(), s.majors(), s.subs), (vec!["0", "1", "2", "3", "4"], "×100 tok/s".into(), 4, 5));
    let s = scale(200., true);
    assert_eq!((labels(&s), s.unit_text()), (vec!["0", "5", "10", "15", "20"], "×10 tok/s".into()));
    let s = scale(1000., false);
    assert_eq!((labels(&s), s.unit_text(), s.subs), (vec!["0", "2", "4", "6", "8", "10"], "×100 tok/s".into(), 4));
    let s = scale(10., false);
    assert_eq!((labels(&s), s.unit_text()), (vec!["0", "2", "4", "6", "8", "10"], "tok/s".into()));
    let (wide, narrow) = (scale(800., false), scale(800., true));
    assert_eq!(labels(&wide).len(), 9);
    assert_eq!(labels(&narrow), vec!["0", "2", "4", "6", "8"], "fewer numerals at 240 px");
    for top in [10., 15., 20., 30., 40., 50., 60., 80., 100., 150., 200., 300., 400., 500., 600., 800., 1000., 1500., 3000., 1e5] {
        let s = scale(top, false);
        assert!((3..=8).contains(&s.majors()), "{top}: {s:?}");
        assert_eq!(s.labels.first().map(|l| l.0), Some(0.), "{top}");
        assert_eq!(s.labels.last().map(|l| l.0), Some(1.), "{top}: the top is labelled");
        assert_eq!(s.labels.last().map(|l| l.1.parse::<f64>().unwrap() * s.unit), Some(top), "{top}: {s:?}");
    }
    assert_eq!((s_frac(400., 600.), s_frac(400., -1.), s_frac(400., 200.)), (1., 0., 0.5), "pinned at its ends");
}

fn s_frac(top: f64, v: f64) -> f64 {
    scale(top, false).frac(v)
}

/// The needle: from where it shows toward its target, never past it
/// (no overshoot), the step each frame never larger than the one before
/// (no jitter); within a quarter of a degree it snaps there and asks no
/// wake.
#[test]
fn the_needle_is_damped_and_settles() {
    let t0 = Instant::now();
    let mut c = Chase::rest(0., t0);
    assert_eq!((c.at(t0), c.next(t0)), (0., None), "at rest: no wake");
    c.aim(0.65, t0, TAU);
    let tick = crate::spinner::TICK;
    let (mut last, mut step) = (0., f64::MAX);
    let mut t = t0;
    let mut wakes = 0;
    while let Some(w) = c.next(t) {
        t += w.max(tick);
        wakes += 1;
        let v = c.at(t);
        assert!(v <= 0.65 && v >= last, "{v} after {last}: no overshoot");
        assert!(v - last <= step + 1e-9, "the steps shrink: {} after {step}", v - last);
        (step, last) = (v - last, v);
        assert!(wakes < 200, "it settles");
    }
    assert_eq!(c.at(t), 0.65, "settled on its target");
    let settled = t.duration_since(t0);
    assert!(settled < Duration::from_millis(2200) && settled > Duration::from_millis(900), "{settled:?}");
    // Within a quarter degree of its target it is there (no crawl).
    let near = Chase { from: 0.65 + SNAP * 0.9, at: t0, to: 0.65, tau: TAU };
    assert_eq!((near.at(t0), near.next(t0)), (0.65, None));
    let step = Chase { from: 0.65 + STEP * 0.9, at: t0, to: 0.65, tau: TAU };
    assert!(step.at(t0) > 0.65 && step.next(t0).is_some(), "a step off: it moves there");
    // Re-aimed mid-flight it starts from where it shows (continuous).
    let mut c = Chase::rest(0., t0);
    c.aim(1., t0, TAU);
    let mid = t0 + Duration::from_millis(140);
    let shown = c.at(mid);
    c.aim(0.2, mid, TAU);
    assert_eq!(c.at(mid), shown, "no jump at a new target");
}

/// The 280 ms time constant: after τ, 63 % of the way.
#[test]
fn the_needle_moves_with_its_time_constant() {
    let t0 = Instant::now();
    let mut c = Chase::rest(0., t0);
    c.aim(1., t0, TAU);
    assert!((c.at(t0 + TAU) - (1. - (-1f64).exp())).abs() < 1e-6);
}

/// What it reads, like a car's: a live or held rate on the scale, idle
/// revs a tenth of the sweep (never 0), off at 0.
#[test]
fn the_needle_reads_live_held_idle_off() {
    let s = scale(400., false);
    assert_eq!(Needle::Live(100.).frac(&s), 0.25);
    assert_eq!(Needle::Held(300.).frac(&s), 0.75);
    assert_eq!((Needle::Idle.frac(&s), Needle::Off.frac(&s)), (IDLE, 0.));
    const { assert!(IDLE > 0.05 && IDLE < 0.2, "a small fixed share") };
    assert_eq!(
        (Needle::Live(5.).rate(), Needle::Held(6.).rate(), Needle::Idle.rate(), Needle::Off.rate()),
        (Some(5.), Some(6.), None, None)
    );
}

/// A live or held rate moves at [`TAU`] either way, and so does a rise to
/// idle revs (the engine starting); settling down to idle revs or off it
/// falls at [`FALL`], slower: after [`FALL`], 63 % of the way.
#[test]
fn it_settles_slower_than_it_rises() {
    assert!(FALL > TAU * 4, "{FALL:?}");
    for n in [Needle::Live(1.), Needle::Held(1.)] {
        assert_eq!((n.tau(0.2, 0.8), n.tau(0.8, 0.2)), (TAU, TAU), "{n:?}");
    }
    assert_eq!((Needle::Idle.tau(0.6, IDLE), Needle::Off.tau(IDLE, 0.)), (FALL, FALL));
    assert_eq!(Needle::Idle.tau(0., IDLE), TAU, "starting: up at once");
    let t0 = Instant::now();
    let mut c = Chase::rest(0.6, t0);
    c.aim(IDLE, t0, FALL);
    assert!((c.at(t0 + FALL) - (IDLE + 0.5 * (-1f64).exp())).abs() < 1e-6);
    assert!(c.trail(t0 + FALL).is_empty(), "falling: no trail");
}

/// The slow fall is damped as the rise: no overshoot, its steps never
/// larger than the one before, and then still (no wake).
#[test]
fn the_slow_fall_settles() {
    let t0 = Instant::now();
    let mut c = Chase::rest(1., t0);
    c.aim(0., t0, FALL);
    let tick = crate::spinner::TICK;
    let (mut last, mut step, mut t, mut wakes) = (1., f64::MAX, t0, 0);
    while let Some(w) = c.next(t) {
        t += w.max(tick);
        wakes += 1;
        let v = c.at(t);
        assert!(v >= 0. && v <= last, "{v} after {last}: no overshoot");
        assert!(last - v <= step + 1e-9, "the steps shrink: {} after {step}", last - v);
        (step, last) = (last - v, v);
        assert!(wakes < 600, "it settles");
    }
    assert_eq!(c.at(t), 0.);
    let settled = t.duration_since(t0);
    assert!(settled < Duration::from_secs(12) && settled > Duration::from_secs(5), "{settled:?}");
}

/// Rising, a faint trail behind it; falling or still, none.
#[test]
fn a_rising_needle_trails() {
    let t0 = Instant::now();
    let mut c = Chase::rest(0., t0);
    c.aim(0.8, t0, TAU);
    let t = t0 + Duration::from_millis(200);
    let trail = c.trail(t);
    assert_eq!(trail.len(), 3, "{trail:?}");
    assert!(trail.windows(2).all(|w| w[0].0 > w[1].0 && w[0].1 > w[1].1), "fainter further back: {trail:?}");
    assert!(trail.iter().all(|(v, _)| *v < c.at(t)));
    let mut f = Chase::rest(0.8, t0);
    f.aim(0., t0, TAU);
    assert!(f.trail(t).is_empty(), "falling: none");
    assert!(Chase::rest(0.4, t0).trail(t).is_empty(), "still: none");
}

/// The dial fits the panel's content at 240, 320 and 420 px; the sweep
/// starts lower left and ends lower right; the readouts lie inside the
/// box, below the hub, clear of the needle at rest, of the numerals and of
/// the ticks' ends.
#[test]
fn the_geometry_reads_at_every_width() {
    for (w, pad) in [(240., 16.), (320., 20.), (420., 24.)] {
        let g = Geo::of(w);
        assert!(g.w <= w - 2. * pad, "{w}: {g:?}");
        let (cx, cy) = g.centre();
        let (x0, y0) = g.at(0., g.r);
        let (x1, y1) = g.at(1., g.r);
        assert!(x0 < cx && y0 > cy && x1 > cx && y1 > cy, "{w}: 270° from the lower left");
        assert!(((y0 - cy) - (x1 - cx)).abs() < 0.01, "symmetric");
        let (_, top) = g.at(0.5, g.r);
        assert!((top - (cy - g.r)).abs() < 0.01, "the middle at 12 o'clock");
        // The odometer and the trip readout.
        let odo = [cx - 30., g.odo_y() - ODO_H / 2., cx + 30., g.odo_y() + ODO_H / 2.];
        let trip = [cx - 48., g.trip_y(), cx + 48., g.trip_y() + TRIP_H];
        assert!(trip[3] <= g.h, "{w}: inside the box");
        assert!(odo[1] > cy + HUB / 2., "{w}: under the hub");
        // The needle at rest: the segment from the hub to its tip at 0.
        let (tx, ty) = g.at(0., g.needle_len());
        for (name, r) in [("odometer", odo), ("trip", trip)] {
            for k in 0..=40 {
                let f = k as f32 / 40.;
                let (x, y) = (cx + (tx - cx) * f, cy + (ty - cy) * f);
                let inside = x > r[0] - 2. && x < r[2] + 2. && y > r[1] - 2. && y < r[3] + 2.;
                assert!(!inside, "{w}: the needle at rest crosses the {name} at ({x}, {y}): {r:?}");
            }
        }
        // The numerals (a 16 × 16 box at most two places wide) clear the readouts.
        for (f, t) in scale(800., g.narrow()).labels {
            let (x, y) = g.at(f, g.numeral_r());
            let n = [x - 8., y - 8., x + 8., y + 8.];
            for r in [odo, trip] {
                let meet = n[0] < r[2] && n[2] > r[0] && n[1] < r[3] && n[3] > r[1];
                assert!(!meet, "{w}: numeral {t} {n:?} over a readout {r:?}");
            }
        }
        // The ticks' ends at the sweep's ends clear the trip readout.
        let (ex, ey) = g.at(0., g.r);
        assert!(ex < trip[0] || ey < trip[1], "{w}: the 0 tick clear of the trip");
        // The odometer's caption (whose rate: `last call`, `live`, ...),
        // its widest whole: under the odometer, over the trip, clear of
        // the needle at rest, the numerals and every tick and band segment
        // (each a bar along its angle, 2 px of margin).
        let cap = [cx - CAP_W / 2., g.cap_y(), cx + CAP_W / 2., g.cap_y() + CAP_H];
        assert!(cap[1] >= odo[3] && cap[3] <= trip[1], "{w}: between the readouts: {cap:?}");
        assert!(cap[0] >= 0. && cap[2] <= g.w, "{w}: inside the box: {cap:?}");
        for k in 0..=40 {
            let f = k as f32 / 40.;
            let (x, y) = (cx + (tx - cx) * f, cy + (ty - cy) * f);
            assert!(
                !(x > cap[0] - 2. && x < cap[2] + 2. && y > cap[1] - 2. && y < cap[3] + 2.),
                "{w}: the needle at rest over the caption"
            );
        }
        for (f, t) in scale(800., g.narrow()).labels {
            let (x, y) = g.at(f, g.numeral_r());
            assert!(!(x - 8. < cap[2] && x + 8. > cap[0] && y - 8. < cap[3] && y + 8. > cap[1]), "{w}: numeral {t} over the caption");
        }
        // A bar: from `from` along `(ux, uy)` for `len`, `half` px each side.
        let clear = |from: (f32, f32), (ux, uy): (f32, f32), len: f32, half: f32, what: String| {
            for i in 0..=20 {
                for j in [-1., 0., 1.] {
                    let s = len * i as f32 / 20.;
                    let (x, y) = (from.0 + ux * s - uy * j * half, from.1 + uy * s + ux * j * half);
                    let over = x > cap[0] - 2. && x < cap[2] + 2. && y > cap[1] - 2. && y < cap[3] + 2.;
                    assert!(!over, "{w}: the {what} over the caption at ({x}, {y}): {cap:?}");
                }
            }
        };
        let sc = scale(800., g.narrow());
        let all = sc.majors() * sc.subs;
        for i in 0..=all {
            let f = f64::from(i) / f64::from(all);
            let a = Geo::angle(f);
            let (ux, uy) = (a.sin(), -a.cos());
            clear(g.at(f, g.r - MAJOR_LEN), (ux, uy), MAJOR_LEN, 1.25, format!("tick at {f}"));
            let (bx, by) = g.at(f, g.r + 3.);
            clear((bx + uy * 4., by - ux * 4.), (-uy, ux), 8., 1.5, format!("band at {f}"));
        }
        // The unit plate between the hub and the top numeral.
        let (_, uy) = g.unit_at();
        assert!(uy < cy - HUB && uy > cy - g.numeral_r() + 8., "{w}");
    }
    assert!(Geo::of(240.).narrow() && !Geo::of(320.).narrow());
}

fn palette() -> crate::theme::Palette {
    crate::theme::Palette::of(&crate::theme::resolve(&crate::palettes::THEMES[0].1, None).0)
}

/// The face: one quad of face, the band's segments from the peak to the
/// top, every tick (heavy majors in ink, thin minors), the ghost's four
/// quads; sprites and quads only. The needle: a sprite turned to its
/// value, the hub a quad over it; its trail faint needles under it.
#[test]
fn it_draws_quads_and_sprites_only() {
    let p = palette();
    let (g, s) = (Geo::of(320.), scale(400., false));
    let look = Look::of(&p, false);
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &s, Some(348.), Some(300.), &look);
    let quads = r.prims.iter().filter(|q| matches!(q, Prim::Quad(..))).count();
    let ticks = |path: &str| r.prims.iter().filter(|q| matches!(q, Prim::At(p, ..) if p.as_ref() == path)).count();
    assert_eq!(quads, 1 + 4, "the face and the ghost");
    assert_eq!((ticks(MAJOR), ticks(MINOR)), (5, 16), "4 major steps of 5");
    let band = ticks(BAND);
    assert!((6..=16).contains(&band), "the band, 348 to 400 over 35°, a segment each 2.5°: {band}");
    assert!(matches!(r.prims[0], Prim::Quad(0., 0., w, h, c) if w == g.w && h == g.h && c == look.face));
    for q in &r.prims {
        if let Prim::At(path, _, at, c) = q {
            if path.as_ref() == MAJOR {
                assert_eq!(*c, p.ink, "majors in ink");
            }
            if path.as_ref() == BAND {
                assert_eq!(*c, p.err_mark_ch, "the redline in the danger colour");
                let f = ((at.rot.to_degrees() + 135.) / 270.) as f64;
                assert!(f >= s.frac(348.) - 1e-3, "the band starts at the peak: {f}");
            }
        }
    }
    // No peak known: no band.
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &s, None, None, &look);
    assert!(!r.prims.iter().any(|q| matches!(q, Prim::At(p, ..) if p.as_ref() == BAND)));
    assert_eq!(r.prims.iter().filter(|q| matches!(q, Prim::Quad(..))).count(), 1, "no ghost without an average");
    // The needle.
    let mut r = Recorder::new(1.);
    needle(&mut r, &g, 0.5, &[(0.4, 0.2)], &look);
    assert_eq!(r.prims.len(), 3, "{:?}", r.prims);
    let (cx, cy) = g.centre();
    match (&r.prims[0], &r.prims[1], &r.prims[2]) {
        (Prim::At(_, _, t, tc), Prim::At(path, _, at, c), Prim::Quad(..)) => {
            assert!(tc.a < c.a, "the trail is faint");
            assert!(t.rot < at.rot);
            assert_eq!((at.cx, at.cy, at.rot), (cx, cy, 0.), "turned about the hub, at 12 o'clock half way");
            assert!(path.starts_with("dial/needle-"));
            assert_eq!(*c, p.err_ch, "the needle in the danger colour, not the accent");
        }
        other => panic!("{other:?}"),
    }
}

/// At rest the dial dims: the scale in the dim role, the needle a step
/// toward the face; the face itself is the darker of the panel and the
/// canvas.
#[test]
fn at_rest_it_dims() {
    let p = palette();
    let (live, rest) = (Look::of(&p, false), Look::of(&p, true));
    assert_eq!((rest.major, rest.numeral), (p.dim_ch, p.dim_ch));
    assert_ne!(rest.needle, live.needle);
    assert_eq!(live.face, rest.face);
    let lum = crate::theme::luminance_hsla;
    assert!(lum(live.face) <= lum(p.chrome) && lum(live.face) <= lum(p.canvas));
}

/// Every sprite's SVG parses as the app serves it.
#[test]
fn the_sprites_are_served() {
    for path in [MAJOR, MINOR, BAND, "dial/needle-84.svg", "dial/needle-96.svg", "dial/needle-104.svg"] {
        let svg = svg(path).unwrap_or_else(|| panic!("{path}"));
        assert!(svg.starts_with("<svg") && svg.contains("fill=\"#000\""), "{path}: {svg}");
    }
    assert!(svg("dial/needle-x.svg").is_none() && svg("dial/other.svg").is_none());
}
