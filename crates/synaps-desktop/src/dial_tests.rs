//! The dial ([`super`]): its range from the model's peak and the peak's
//! decay, a new peak, its scale's numerals at each width; the needle's
//! springs (weighted: about 8° past a first reading, never under idle revs
//! mid-turn, one tap at the peg after the turn, the self-test, the
//! flutter, then still: no wake); the lit ticks, the tell-tale, the lamp,
//! the band's pulse, the odometer's roll; its brightness (dimmed only once
//! the turn is done); its geometry (the readouts clear of the needle at
//! rest, of the numerals and of the band; the box inside the panel's
//! padding); what it draws (quads and sprites only, flat: no ring, no
//! glow) and what a turn's worst paint costs.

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
    // A new peak beat one (the lamp's flash, the plate); a first is none.
    assert!(!p.beat && r.beat && noted(Some(p), 400., t0).unwrap().beat);
}

/// A new peak (a call that beat the model's peak): its lamp's instant a
/// while ([`new_peak`]), its plate [`PLATE`] ([`plate`]); a first call's,
/// or a slower one's, none.
#[test]
fn a_new_peak_shows_a_while() {
    let t0 = Instant::now();
    note("claude-np", 150., t0);
    assert_eq!((new_peak("claude-np", t0), plate("claude-np", t0)), (None, None), "a first call beats nothing");
    let t1 = t0 + Duration::from_secs(5);
    note("claude-np", 140., t1);
    assert_eq!(new_peak("claude-np", t1), None, "slower: no new peak");
    note("claude-np", 174.5, t1);
    assert_eq!((new_peak("claude-np", t1), plate("claude-np", t1)), (Some((174.5, t1)), Some(174.5)));
    let late = t1 + PLATE;
    assert_eq!(
        (plate("claude-np", late - Duration::from_millis(1)), plate("claude-np", late)),
        (Some(174.5), None),
        "the plate: two seconds"
    );
    assert!(new_peak("claude-np", late).is_some(), "the lamp a little longer (its fade)");
    assert_eq!(new_peak("claude-np", t1 + Duration::from_secs(3)), None);
    assert_eq!(new_peak("anthropic/claude-np", t1), Some((174.5, t1)), "the model's, by its id");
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

const TICK: Duration = crate::spinner::TICK;

fn ms(t0: Instant, n: u64) -> Instant {
    t0 + Duration::from_millis(n)
}

/// `c` every millisecond from `t` for `n` ms.
fn every_ms(c: &Chase, t: Instant, n: u64) -> Vec<f64> {
    (0..=n).map(|k| c.at(ms(t, k))).collect()
}

/// Steps `c` as the layer would (each wake at least a tick) until it asks
/// none: the wakes and where it ends.
fn settle(c: &Chase, t0: Instant) -> (u32, Instant) {
    let (mut t, mut wakes) = (t0, 0);
    while let Some(w) = c.next(t) {
        t += w.max(TICK);
        wakes += 1;
        assert!(wakes < 400, "it settles");
    }
    (wakes, t)
}

/// What it reads, like a car's: a live or held rate on the scale, idle
/// revs a tenth of the sweep (never 0), off at 0; on (a turn's brightness)
/// for all but off; its springs.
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
    assert!(Needle::Live(1.).on() && Needle::Held(1.).on() && Needle::Idle.on() && !Needle::Off.on());
    assert_eq!((Needle::Live(1.).gait(true), Needle::Held(1.).gait(false)), (WEIGHTED, WEIGHTED));
    assert_eq!((Needle::Idle.gait(false), Needle::Idle.gait(true), Needle::Off.gait(false)), (START, SETTLE, END));
    const {
        assert!(
            WEIGHTED.z < 1. && END.z < 1. && START.z >= 1. && SETTLE.z >= 1. && SETTLE.w < START.w,
            "weighted to a rate and 0, critical to idle"
        )
    };
}

/// The weighted needle: past a first reading by about 8 % of its swing
/// (8–10° from idle revs, at a quarter second), back, and at it (no wake)
/// within about a second; re-aimed, it goes on from where it shows at the
/// speed it has.
#[test]
fn a_first_reading_is_passed_by_about_8_degrees_then_settles() {
    let t0 = Instant::now();
    let mut c = Chase::rest(IDLE, t0);
    assert_eq!((c.at(t0), c.next(t0)), (IDLE, None), "at rest: no wake");
    c.aim(0.48, t0, WEIGHTED, Needle::Live(1.).floor(0.48));
    let v = every_ms(&c, t0, 2000);
    let (peak_ms, top) = v.iter().copied().enumerate().fold((0, 0.), |m, (k, x)| if x > m.1 { (k, x) } else { m });
    let (over, swing) = (top - 0.48, 0.48 - IDLE);
    assert!(over > 0.06 * swing && over < 0.11 * swing, "{:.2}° over a {:.0}° swing", over * 270., swing * 270.);
    assert!(over * 270. > 7. && over * 270. < 10., "about 8°: {:.2}", over * 270.);
    assert!((200..=330).contains(&peak_ms), "at a quarter second or so: {peak_ms} ms");
    let (wakes, t) = settle(&c, t0);
    assert_eq!(c.at(t), 0.48, "settled on its reading");
    let took = t.duration_since(t0);
    assert!(took > Duration::from_millis(300) && took < Duration::from_millis(1500), "{took:?}, {wakes} wakes");
    assert_eq!(c.next(t + Duration::from_secs(5)), None);
    // Re-aimed mid-flight: no jump, and the speed it had carries it on.
    let mut c = Chase::rest(0., t0);
    c.aim(1., t0, WEIGHTED, 0.);
    let mid = ms(t0, 60);
    let (shown, after) = (c.at(mid), c.at(ms(t0, 70)));
    c.aim(0.2, mid, WEIGHTED, 0.2f64.min(IDLE));
    assert_eq!(c.at(mid), shown, "no jump at a new reading");
    assert!(c.at(ms(t0, 62)) > shown && after > shown, "its weight: still rising a moment");
    // Each wake moves it a step at least, or is its last.
    let mut c = Chase::rest(0., t0);
    c.aim(0.4, t0, WEIGHTED, 0.);
    let mut t = t0;
    while let Some(w) = c.next(t) {
        let (a, b) = (c.at(t), c.at(t + w));
        assert!((b - a).abs() >= STEP - 1e-12 || c.settled(t + w) || w == TICK * 64, "a wake for a step: {a} → {b} in {w:?}");
        t += w;
    }
}

/// Mid-turn it never shows under idle revs: falling to them (critically
/// damped, from rest or still moving down fast), or swinging past a
/// reading over them; a reading under them it never passes; from 0 it
/// rises to idle revs and stops there. Only the turn over does it go to
/// 0: [`the_turn_end_taps_the_peg_once`].
#[test]
fn mid_turn_it_never_goes_under_idle_revs() {
    let t0 = Instant::now();
    let low = |c: &Chase| every_ms(c, t0, 6000).into_iter().fold(f64::MAX, f64::min);
    let mut c = Chase::rest(0.7, t0);
    c.aim(IDLE, t0, SETTLE, Needle::Idle.floor(IDLE));
    assert!(low(&c) >= IDLE, "from a hold: {}", low(&c));
    assert_eq!(c.at(ms(t0, 6000)), IDLE);
    // Still falling fast when the reading goes to idle revs.
    let mut c = Chase::rest(0.95, t0);
    c.aim(0.3, t0, WEIGHTED, 0.3f64.min(IDLE));
    c.aim(IDLE, ms(t0, 60), SETTLE, 0.);
    assert!(c.at(ms(t0, 60)) > 0.5, "moving fast");
    assert!(every_ms(&c, ms(t0, 60), 6000).iter().all(|v| *v >= IDLE), "never under idle revs");
    // A rate a hair over idle revs, from the top: its swing stops there.
    let mut c = Chase::rest(1., t0);
    c.aim(IDLE + 0.01, t0, WEIGHTED, Needle::Live(1.).floor(IDLE + 0.01));
    assert!(low(&c) >= IDLE, "{}", low(&c));
    let mut c = Chase::rest(0.9, t0);
    c.aim(0.05, t0, WEIGHTED, Needle::Live(1.).floor(0.05));
    assert!(low(&c) >= 0.05, "a reading under idle revs, never under it: {}", low(&c));
    // The turn's start, from 0: up to idle revs, never over.
    let mut c = Chase::rest(0., t0);
    c.aim(IDLE, t0, START, 0.);
    let v = every_ms(&c, t0, 3000);
    assert!(v.iter().all(|x| *x <= IDLE) && v.windows(2).all(|w| w[1] >= w[0]), "rising, stopping at idle revs");
    assert_eq!(c.at(ms(t0, 3000)), IDLE);
}

/// The turn over: down to 0 on [`END`], through the peg and back once (a
/// fifth of how far it ran past: a tap of a few degrees, under 10°), never
/// under 0 shown, then still within about 2 s.
#[test]
fn the_turn_end_taps_the_peg_once() {
    let t0 = Instant::now();
    for from in [0.7, 0.45, IDLE] {
        let mut c = Chase::rest(from, t0);
        c.aim(0., t0, Needle::Off.gait(false), Needle::Off.floor(0.));
        let v = every_ms(&c, t0, 4000);
        assert!(v.iter().all(|x| *x >= 0.), "{from}: never under the peg");
        let (meet, back) = c.run.tap().expect("to 0 on END: a tap");
        let hit = (meet * 1000.).ceil() as usize;
        assert!((250..700).contains(&hit), "{from}: at the peg {hit} ms after the end");
        assert!(v[hit - 1] < 0.02 * from && v[hit - 1] <= v[hit - 2], "{from}: falling onto it: {}", v[hit - 1]);
        assert!(v[(back * 1000.).ceil() as usize..].iter().all(|x| *x == 0.), "{from}: back on the peg, at rest");
        let tap = v[hit..].iter().copied().fold(0., f64::max);
        let rises = v[hit..].windows(2).filter(|w| w[1] > w[0] + 1e-9).count();
        assert!(tap > 0.008 * from && tap * 270. < 10., "{from}: a tap of {:.2}°", tap * 270.);
        assert!(rises > 0 && v[hit..].windows(3).filter(|w| w[1] > w[0] && w[1] >= w[2]).count() == 1, "{from}: one tap");
        let (_, t) = settle(&c, t0);
        assert!(c.at(t) == 0. && t.duration_since(t0) < Duration::from_millis(2300), "{from}: still by {:?}", t.duration_since(t0));
    }
    let tap = |from: f64| {
        let mut c = Chase::rest(from, t0);
        c.aim(0., t0, END, 0.);
        every_ms(&c, t0, 4000).into_iter().skip(200).fold(0., f64::max)
    };
    assert!(tap(0.7) > tap(IDLE), "a fifth of how far: further, a harder tap");
    // Only the turn's end taps: idle revs and rates are floors, not pegs.
    for (gait, to) in [(WEIGHTED, 0.), (SETTLE, IDLE), (START, IDLE)] {
        let mut c = Chase::rest(0.7, t0);
        c.aim(to, t0, gait, to);
        assert!(c.run.tap().is_none() && every_ms(&c, t0, 3000).iter().all(|x| *x >= to), "{gait:?}: never under {to}");
    }
}

/// The flutter: live, the needle's target leans [`FLUTTER`] of the latest
/// quarter second's rate off the window's, on the scale; the reading (and
/// the odometer, the light, the tell-tale) stays the reading; held, idle,
/// off or still: none; never past [`FLUTTER_TOP`], never under idle revs.
#[test]
fn the_flutter_leans_with_the_spread() {
    let live = |r: f64, spread: f64| Reading { spread, ..read(Needle::Live(r), 200.) };
    assert!((live(100., 20.).flutter() - 0.16 * 20. / 200.).abs() < 1e-12);
    assert!((live(100., -30.).flutter() + 0.16 * 30. / 200.).abs() < 1e-12);
    assert_eq!(Reading { spread: 20., ..read(Needle::Held(100.), 200.) }.flutter(), 0.);
    assert_eq!(Reading { spread: 20., ..read(Needle::Idle, 200.) }.flutter(), 0.);
    assert_eq!(live(100., f64::NAN).flutter(), 0.);
    let hot = live(200., 400.);
    assert!((hot.to + hot.flutter() - FLUTTER_TOP).abs() < 1e-12, "{}", hot.flutter());
    let low = live(24., -2000.);
    assert!((low.to + low.flutter() - IDLE).abs() < 1e-12, "never under idle revs");
    // Its spring's target, not its reading.
    let t0 = Instant::now();
    let mut d = Drive::rest(&read(Needle::Idle, 200.), t0, false);
    d.aim(&live(100., 20.), t0, false);
    assert_eq!(d.chase.to, 0.5, "the reading");
    let (_, t) = settle(&d.chase, t0);
    assert!((d.chase.at(t) - 0.516).abs() < 1e-9, "the needle leans: {}", d.chase.at(t));
    assert_eq!(d.pose(t).light, 0.5, "the ticks lit to the reading");
    let mut s = Drive::rest(&read(Needle::Idle, 200.), t0, true);
    s.aim(&live(100., 20.), t0, true);
    assert_eq!(s.pose(t0).needle, 0.5, "still: no flutter");
}

/// The self-test: at a turn's start, up to the top (98 % at its turn,
/// 0.46 s) and back to idle revs (within a degree by 1.25 s), its
/// reading idle revs all the while; once a turn; a live reading ends it
/// at once, from where it shows; then still.
#[test]
fn the_self_test_sweeps_up_and_back() {
    let t0 = Instant::now();
    let mut c = Chase::rest(0., t0);
    c.ignite(t0, t0);
    assert_eq!(c.to, IDLE, "its reading is idle revs, never the sweep");
    assert!(c.at(t0 + IGN_UP) >= 0.97, "{}", c.at(t0 + IGN_UP));
    assert!((c.at(ms(t0, 1250)) - IDLE).abs() * 270. < 2., "back by 1.25 s: {}", c.at(ms(t0, 1250)));
    for (k, v) in every_ms(&c, t0, 3000).into_iter().enumerate() {
        assert!(v <= 1., "{k} ms: never past the top");
        if k as u128 > IGN_UP.as_millis() {
            assert!(v >= IDLE, "{k} ms: back, never under idle revs: {v}");
        }
    }
    let again = c;
    c.ignite(t0, ms(t0, 120));
    assert_eq!(c, again, "once a turn");
    c.aim(IDLE, ms(t0, 200), START, 0.);
    assert_eq!(c, again, "its reading the same: it runs on");
    let (_, t) = settle(&c, t0);
    assert!(c.at(t) == IDLE && t.duration_since(t0) < Duration::from_millis(2200), "{:?}", t.duration_since(t0));
    // A live reading ends it.
    let mut d = Chase::rest(0., t0);
    d.ignite(t0, t0);
    let mid = ms(t0, 200);
    let v = d.at(mid);
    d.aim(0.6, mid, WEIGHTED, IDLE);
    assert!(d.ign.is_none() && d.at(mid) == v, "ended at once, from where it shows");
}

// ── the moving parts together ────────────────────────────────────────────

fn read(needle: Needle, top: f64) -> Reading {
    Reading { needle, to: needle.frac(&scale(top, false)), top, ..Reading::off() }
}

/// The wakes `d` asks from `t` as the layer would, until it asks none or
/// `until`: how many, and when the last.
fn wakes(d: &Drive, t: Instant, until: Instant) -> (u32, Instant) {
    let (mut t, mut n) = (t, 0);
    while let Some(w) = d.next(t) {
        t += w.max(TICK);
        n += 1;
        if t >= until {
            break;
        }
    }
    (n, t)
}

/// The self-test is no reading: no tick lit through it (the light 0 till
/// [`IGN_LEN`]), the needle's reading idle revs; the ticks wake as it
/// sweeps up (the front with the needle), each flashing as it passes; a
/// turn's brightness from its start. Then the ticks lit behind the needle
/// at idle revs, and no wake.
#[test]
fn the_self_test_lights_nothing() {
    let t0 = Instant::now();
    let mut d = Drive::rest(&read(Needle::Off, 200.), t0, false);
    d.aim(&Reading { start: Some(t0), ..read(Needle::Idle, 200.) }, t0, false);
    assert!(d.chase.ign.is_some());
    for k in 0..64u32 {
        let t = t0 + TICK * k;
        let p = d.pose(t);
        let light = if t < t0 + IGN_LEN { 0. } else { p.needle };
        assert_eq!((p.light, d.chase.to, p.on), (light, IDLE, true), "{k}: dark through it, idle revs, a turn's brightness");
        if t < t0 + IGN_UP {
            assert!(p.awake >= p.needle && p.awake < 1., "{k}: the front with the sweep: {} {}", p.awake, p.needle);
        }
    }
    assert_eq!(d.pose(t0 + IGN_UP).awake, 1.);
    // The flash: a tick the sweep just passed is ink-washed in the layer.
    let (g, s) = (Geo::of(320.), scale(200., false));
    let look = Look::of(&palette());
    let l = Layer::of(g, d, look, &s, Some(150.), t0);
    let mut r = Recorder::new(1.);
    l.paint(&mut r, ms(t0, 200));
    let flashed = r
        .prims
        .iter()
        .filter(|q| matches!(q, Prim::At(_, _, _, c) if *c != look.major[1] && *c != look.minor[1] && *c != look.needle[1]))
        .count();
    assert!(flashed > 10, "the wave: {flashed}");
    let (n, t) = wakes(&d, t0, ms(t0, 5000));
    assert!(t < ms(t0, 2300), "then still: {n} wakes to {:?}", t.duration_since(t0));
    assert_eq!(d.next(ms(t0, 3000)), None);
    assert_eq!(d.pose(ms(t0, 3000)).light, IDLE, "lit behind the needle at idle revs");
    // Not seen from its start (no self-test): lit behind the needle at once.
    let mut d = Drive::rest(&read(Needle::Off, 200.), t0, false);
    d.aim(&read(Needle::Idle, 200.), t0, false);
    assert!(d.chase.ign.is_none() && d.pose(ms(t0, 100)).light > 0.);
}

/// One paint's prims at `t`.
fn painted(l: &Layer, t: Instant) -> Vec<Prim> {
    let mut r = Recorder::new(1.);
    l.paint(&mut r, t);
    r.prims
}

fn faced(l: &Layer, g: &Geo, s: &Scale, peak: Option<f64>, look: &Look) -> Vec<Prim> {
    let mut r = Recorder::new(1.);
    face(&mut r, g, s, peak, None, look, &l.bake);
    r.prims
}

/// The colours of `path`'s sprites, in order.
fn tints(prims: &[Prim], path: &str) -> Vec<Hsla> {
    prims.iter().filter_map(|q| if let Prim::At(p, _, _, c) = q { (p.as_ref() == path).then_some(*c) } else { None }).collect()
}

fn needle_tint(prims: &[Prim]) -> Hsla {
    *prims
        .iter()
        .rev()
        .find_map(|q| if let Prim::At(p, _, _, c) = q { p.starts_with("dial/needle-w-").then_some(c) } else { None })
        .expect("the needle")
}

/// Haseeb 12-04: it dims only once the turn is done. A call streams, a
/// tool runs (the needle holds, then sits at idle revs): the face's
/// backlight, the ticks (those lit stay lit, to the needle), the band and
/// the needle's colour are as they were while it streamed. The turn ends:
/// the face steps down, the band and the needle dim, the light goes out
/// with the needle, the ticks fall asleep.
#[test]
fn a_tool_pause_keeps_its_brightness_and_the_turn_end_dims() {
    for (theme, p) in themes() {
        let look = Look::of(&p);
        let (g, s, peak) = (Geo::of(320.), scale(200., false), Some(170.));
        let t0 = Instant::now();
        let live = Reading { ended: true, ..read(Needle::Live(120.), 200.) };
        let mut d = Drive::rest(&live, t0, false);
        let stream = Layer::of(g, d, look, &s, peak, t0);
        d.aim(&Reading { ended: true, ..read(Needle::Held(120.), 200.) }, ms(t0, 250), false);
        let held = Layer::of(g, d, look, &s, peak, ms(t0, 1250));
        d.aim(&Reading { ended: true, ..read(Needle::Idle, 200.) }, ms(t0, 2250), false);
        let idle = Layer::of(g, d, look, &s, peak, ms(t0, 2250));
        let at_idle = ms(t0, 9000);
        assert_eq!((d.pose(at_idle).needle, d.next(at_idle)), (IDLE, None), "{theme}: settled at idle revs, no wake");
        assert!(d.pose(at_idle).light >= IDLE, "{theme}: lit to the needle at idle revs: {}", d.pose(at_idle).light);
        let face0 = faced(&stream, &g, &s, peak, &look);
        assert_eq!(tints(&face0, MAJOR_L)[..3], [look.lit; 3], "{theme}: lit to the reading in the accent");
        for (when, l, t) in [("streaming", &stream, ms(t0, 100)), ("holding", &held, ms(t0, 2000)), ("at idle revs", &idle, at_idle)] {
            let (f, paint) = (faced(l, &g, &s, peak, &look), painted(l, t));
            assert!(l.bake.on, "{theme} {when}: a turn");
            assert!(matches!(f[0], Prim::Quad(_, _, _, _, c) if c == look.face[1]), "{theme} {when}: the backlight on");
            assert_eq!(needle_tint(&paint), look.needle[1], "{theme} {when}: the needle bright");
            let band = tints(&f, BAND);
            assert!(!band.is_empty() && band.iter().all(|c| *c == look.band[1]), "{theme} {when}: the band bright");
            assert_eq!(tints(&f, MAJOR_L)[0], look.lit, "{theme} {when}: lit behind the needle");
            assert_eq!(tints(&f, MAJOR_L)[3..], tints(&face0, MAJOR_L)[3..], "{theme} {when}: the ticks over the light as they streamed");
            assert_eq!(tints(&f, MINOR_L)[12..], tints(&face0, MINOR_L)[12..], "{theme} {when}");
        }
        // The turn ends.
        let end = ms(t0, 10_000);
        d.aim(&read(Needle::Off, 200.), end, false);
        let off = Layer::of(g, d, look, &s, peak, end);
        let f = faced(&off, &g, &s, peak, &look);
        assert!(!off.bake.on && matches!(f[0], Prim::Quad(_, _, _, _, c) if c == look.face[0]), "{theme}: the face steps down");
        assert_eq!(needle_tint(&painted(&off, end)), look.needle[0], "{theme}: the needle dims");
        let rest = ms(t0, 14_000);
        let (p, paint) = (d.pose(rest), painted(&off, rest));
        assert_eq!((p.needle, p.light, p.awake, d.next(rest)), (0., 0., 0., None), "{theme}: out, asleep, at rest");
        assert!(tints(&paint, MAJOR_L).is_empty() && tints(&paint, MINOR_L).is_empty(), "{theme}: nothing over the face");
        assert!(tints(&f, BAND).iter().all(|c| *c == look.band[0]), "{theme}: the band dims");
        assert!(tints(&f, MAJOR_L).iter().all(|c| *c == look.major[0]), "{theme}: the ticks out and asleep");
        assert_ne!(look.face[0], look.face[1], "{theme}: the backlight shows");
        assert_ne!(look.needle[0], look.needle[1], "{theme}");
    }
}

/// The default theme, ocean and a light one (paper).
fn themes() -> Vec<(&'static str, crate::theme::Palette)> {
    ["default", "ocean", "paper"]
        .into_iter()
        .map(|n| {
            let raw = &crate::palettes::THEMES.iter().find(|(k, _)| *k == n).unwrap_or_else(|| panic!("{n}")).1;
            (n, crate::theme::Palette::of(&crate::theme::resolve(raw, None).0))
        })
        .collect()
}

/// Nothing wakes the layer at rest, holding or idling: each settled
/// reading asks no wake. Over the peak (live) the red breathes: a wake a
/// quarter beat; a new peak's lamp: full, then fading, then none.
#[test]
fn the_layer_wakes_only_while_something_moves() {
    let t0 = Instant::now();
    let mut d = Drive::rest(&read(Needle::Off, 200.), t0, false);
    assert_eq!(d.next(t0), None, "at rest");
    d.aim(&Reading { ended: true, ..read(Needle::Live(120.), 200.) }, t0, false);
    assert!(d.next(t0).is_some(), "rising");
    assert_eq!(d.next(ms(t0, 2000)), None, "a steady rate, settled");
    d.aim(&Reading { ended: true, ..read(Needle::Held(110.), 200.) }, ms(t0, 2000), false);
    assert_eq!(d.next(ms(t0, 4000)), None, "holding, settled");
    d.aim(&Reading { ended: true, ..read(Needle::Idle, 200.) }, ms(t0, 4000), false);
    assert!(d.next(ms(t0, 4000)).is_some(), "falling to idle revs");
    assert_eq!(d.next(ms(t0, 9000)), None, "at idle revs");
    // Over the peak, live: the red breathes, every quarter beat.
    d.aim(&Reading { ended: true, red: true, ..read(Needle::Live(180.), 200.) }, ms(t0, 9000), false);
    assert_eq!(d.next(ms(t0, 12_000)), Some(TICK), "the pulse");
    let p = (0..32).map(|k| d.pose(ms(t0, 12_000) + TICK * k).pulse.unwrap()).collect::<Vec<_>>();
    assert!(p.iter().copied().fold(1., f32::min) < 0.1 && p.iter().copied().fold(0., f32::max) > 0.9, "a breath a second: {p:?}");
    assert_eq!(d.pose(ms(t0, 12_000)).lamp, 1., "the lamp lit over the peak");
    // The call ends a new peak: the lamp flashes and fades.
    let end = ms(t0, 13_000);
    d.aim(&Reading { ended: true, flash: Some(end), ..read(Needle::Held(181.), 200.) }, end, false);
    assert_eq!((d.pose(ms(t0, 13_300)).lamp, d.pose(end).pulse), (1., None), "full, no pulse once still");
    let fading = d.pose(ms(t0, 13_800)).lamp;
    assert!(fading > 0.1 && fading < 0.6, "{fading}");
    assert!(d.next(ms(t0, 13_800)).is_some());
    assert_eq!(d.pose(ms(t0, 15_500)).lamp, 0.);
    assert_eq!(d.next(ms(t0, 15_500)), None, "the lamp out, held: still");
    // Still (Reduced, Off): never a wake.
    let mut s = Drive::rest(&read(Needle::Off, 200.), t0, true);
    s.aim(&Reading { red: true, start: Some(t0), ..read(Needle::Live(190.), 200.) }, t0, true);
    assert_eq!((s.next(t0), s.pose(t0).pulse, s.pose(t0).needle), (None, Some(1.), 0.95), "the pulse full, at its reading");
}

/// The tell-tale: the live reading's high, over the reading once it
/// drops; held 1.4 s, then falling (0.3 of the sweep a second) only while
/// a call streams; held, it stands; nothing read, it goes out 1.4 s after;
/// a new scale keeps its rate. Still: no fall, out with the reading gone.
#[test]
fn the_tell_tale_is_the_recent_high() {
    let t0 = Instant::now();
    let live = |r: f64| read(Needle::Live(r), 200.);
    let mut d = Drive::rest(&live(180.), t0, false);
    assert_eq!(d.pose(t0).tell, None, "at the reading: none");
    d.aim(&live(120.), ms(t0, 250), false);
    let tell = |d: &Drive, t: Instant| d.pose(t).tell.map(|(f, a)| ((f * 1000.).round() / 1000., a));
    assert_eq!(tell(&d, ms(t0, 900)).map(|t| (t.0, t.1 > 0.9)), Some((0.9, true)), "the high, shown");
    assert_eq!(tell(&d, ms(t0, 1350)).map(|t| t.0), Some(0.9), "held 1.4 s from its high");
    let fell = tell(&d, ms(t0, 2150)).unwrap().0;
    assert!((fell - (0.9 - 0.3 * 0.75)).abs() < 0.01, "falling 0.3 a second: {fell}");
    assert!(d.next(ms(t0, 2150)) == Some(TICK), "a wake for its fall");
    // Held: it stands (no wake for it).
    d.aim(&read(Needle::Held(120.), 200.), ms(t0, 2150), false);
    let stood = tell(&d, ms(t0, 3500)).unwrap().0;
    assert!((stood - fell).abs() < 0.005, "{stood} {fell}");
    assert_eq!(d.next(ms(t0, 3500)), None, "held, settled: no wake");
    // Nothing read: it stands 1.4 s, then goes out.
    d.aim(&Reading { ended: true, ..read(Needle::Idle, 200.) }, ms(t0, 4000), false);
    assert!(tell(&d, ms(t0, 5300)).is_some() && tell(&d, ms(t0, 5800)).is_none(), "out 1.4 s after");
    // A new high on a new scale: the same rate, a smaller share.
    let mut d = Drive::rest(&live(180.), t0, false);
    d.aim(&live(120.), ms(t0, 250), false);
    d.aim(&read(Needle::Live(130.), 400.), ms(t0, 500), false);
    assert_eq!(tell(&d, ms(t0, 900)).map(|t| t.0), Some(0.45), "180 on 400");
    // Still: shown at once, no fall, out at idle.
    let mut s = Drive::rest(&live(180.), t0, true);
    s.aim(&live(120.), ms(t0, 250), true);
    assert_eq!(s.pose(ms(t0, 250)).tell, Some((0.9, 1.)));
    s.aim(&read(Needle::Idle, 200.), ms(t0, 500), true);
    assert_eq!(s.pose(ms(t0, 500)).tell, None);
}

// ── the geometry ─────────────────────────────────────────────────────────

/// The dial a fifth bigger where the rail allows: radius 86, 118, 128 at
/// 240, 320, 420 (boxes 208×215, 272×251, 292×266) inside the panel's
/// padding; the sweep from the lower left to the lower right; the
/// readouts inside the box, below the hub, clear of the needle at rest, of
/// the numerals, of the ticks and of the band; the band, the tell-tale and
/// the ghost outside the ticks; the lamp between the top numeral and the
/// unit plate.
#[test]
fn the_geometry_reads_at_every_width() {
    for (w, pad, size) in [(240., 16., (208., 215.)), (320., 20., (272., 251.)), (420., 24., (292., 266.))] {
        let g = Geo::of(w);
        assert_eq!((g.w, g.h), size, "{w}");
        assert!(g.w <= w - 2. * pad, "{w}: {g:?}");
        let (cx, cy) = g.centre();
        let (x0, y0) = g.at(0., g.r);
        let (x1, y1) = g.at(1., g.r);
        assert!(x0 < cx && y0 > cy && x1 > cx && y1 > cy, "{w}: 270° from the lower left");
        assert!(((y0 - cy) - (x1 - cx)).abs() < 0.01, "symmetric");
        let (_, top) = g.at(0.5, g.r);
        assert!((top - (cy - g.r)).abs() < 0.01, "the middle at 12 o'clock");
        // The band, the tell-tale and the ghost outside the ticks, the
        // ghost inside the box and clear of the band and the tell-tale.
        let (gx, gy) = g.at(0.5, g.ghost_r());
        assert!(gy - GHOST / 2. >= 0. && gx > 0., "{w}: the ghost inside");
        assert!(g.band_r() - 1.5 >= g.r && g.tell_r() - 1. >= g.r, "{w}: outside the ticks");
        assert!(g.band_r() + 4.5 < g.ghost_r() - GHOST / 2. && g.tell_r() + 3.5 < g.ghost_r() - GHOST / 2., "{w}: the ghost clear");
        // The odometer and the trip readout.
        let (ow, oh, _) = g.odo();
        let odo = [cx - ow / 2., g.odo_y() - oh / 2., cx + ow / 2., g.odo_y() + oh / 2.];
        let trip = [cx - 48., g.trip_y(), cx + 48., g.trip_y() + TRIP_H];
        assert!(trip[3] <= g.h, "{w}: inside the box");
        assert!(odo[1] > cy + g.hub() / 2., "{w}: under the hub");
        let (tx, ty) = g.at(0., g.needle_len());
        for (name, r) in [("odometer", odo), ("trip", trip)] {
            for k in 0..=40 {
                let f = k as f32 / 40.;
                let (x, y) = (cx + (tx - cx) * f, cy + (ty - cy) * f);
                let inside = x > r[0] - 2. && x < r[2] + 2. && y > r[1] - 2. && y < r[3] + 2.;
                assert!(!inside, "{w}: the needle at rest crosses the {name} at ({x}, {y}): {r:?}");
            }
        }
        for (f, t) in scale(800., g.narrow()).labels {
            let (x, y) = g.at(f, g.numeral_r());
            let n = [x - 8., y - 8., x + 8., y + 8.];
            for r in [odo, trip] {
                let meet = n[0] < r[2] && n[2] > r[0] && n[1] < r[3] && n[3] > r[1];
                assert!(!meet, "{w}: numeral {t} {n:?} over a readout {r:?}");
            }
        }
        let (ex, ey) = g.at(0., g.r);
        assert!(ex < trip[0] || ey < trip[1], "{w}: the 0 tick clear of the trip");
        // The caption: between the readouts, inside the box, clear of the
        // needle at rest, the numerals, every tick and every ring segment
        // (2 px of margin).
        let cap = [cx - CAP_W / 2., g.cap_y(), cx + CAP_W / 2., g.cap_y() + CAP_H];
        assert!(cap[1] >= odo[3] && cap[3] <= trip[1], "{w}: between the readouts: {cap:?}");
        assert!(cap[0] >= 0. && cap[2] <= g.w, "{w}: inside the box: {cap:?}");
        let over = |x: f32, y: f32| x > cap[0] - 2. && x < cap[2] + 2. && y > cap[1] - 2. && y < cap[3] + 2.;
        for k in 0..=40 {
            let f = k as f32 / 40.;
            assert!(!over(cx + (tx - cx) * f, cy + (ty - cy) * f), "{w}: the needle at rest over the caption");
        }
        // A numeral's box: its text at 0.6 em a character and its size, 1 px
        // round (a lone `0` at 420 sits by the caption's corner).
        for (f, t) in scale(800., g.narrow()).labels {
            let (x, y) = g.at(f, g.numeral_r());
            let (hw, hh) = (0.3 * g.numeral_px() * t.chars().count() as f32 + 1., g.numeral_px() / 2. + 1.);
            assert!(!(x - hw < cap[2] && x + hw > cap[0] && y - hh < cap[3] && y + hh > cap[1]), "{w}: numeral {t} over the caption");
        }
        let sc = scale(800., g.narrow());
        let all = sc.majors() * sc.subs;
        let (_, len, _) = g.tick(true);
        for i in 0..=all {
            let f = f64::from(i) / f64::from(all);
            let a = Geo::angle(f);
            let (ux, uy) = (a.sin(), -a.cos());
            let (bx, by) = g.at(f, g.r - len);
            for s in 0..=20 {
                let d = len * s as f32 / 20.;
                assert!(!over(bx + ux * d, by + uy * d), "{w}: the tick at {f} over the caption");
            }
        }
        for j in 0..=108 {
            let f = f64::from(j) / 108.;
            let (x, y) = g.at(f, g.band_r());
            // A band segment (8×3), turned: its corners within 4.3 px.
            for (dx, dy) in [(-4.3, -4.3), (4.3, -4.3), (-4.3, 4.3), (4.3, 4.3), (0., 0.)] {
                assert!(!over(x + dx, y + dy), "{w}: the band at {f} over the caption");
            }
        }
        // The unit plate between the hub and the top numeral; the lamp
        // over it, under the numeral.
        let (_, uy) = g.unit_at();
        let (_, ly) = g.lamp_at();
        assert!(uy < cy - g.hub() && uy > cy - g.numeral_r() + 8., "{w}");
        assert!(ly + LAMP / 2. < uy - 8. && ly - LAMP / 2. > cy - g.numeral_r() + 8., "{w}: the lamp between: {ly} {uy}");
    }
    assert!(Geo::of(240.).narrow() && !Geo::of(320.).narrow());
    assert!(!Geo::of(240.).big() && Geo::of(320.).big());
    assert_eq!((Geo::of(240.).tick(true).1, Geo::of(320.).tick(true).1, Geo::of(320.).tick(false).1), (10., 12., 6.));
}

fn palette() -> crate::theme::Palette {
    crate::theme::Palette::of(&crate::theme::resolve(&crate::palettes::THEMES[0].1, None).0)
}

/// The face: one quad of face, the band from the peak to the top, every
/// tick (lit in the accent to the reading), the ghost's four quads, the
/// lamp's; sprites and quads only, flat (no ring, no glow). The layer: the
/// weighted needle a sprite turned to its value, the hub and the pin quads
/// over it.
#[test]
fn it_draws_quads_and_sprites_only() {
    let p = palette();
    let (g, s) = (Geo::of(320.), scale(400., false));
    let look = Look::of(&p);
    let t0 = Instant::now();
    let d = Drive::rest(&read(Needle::Live(200.), 400.), t0, false);
    let l = Layer::of(g, d, look, &s, Some(348.), t0);
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &s, Some(348.), Some(300.), &look, &l.bake);
    let quads = r.prims.iter().filter(|q| matches!(q, Prim::Quad(..))).count();
    let n = |path: &str| tints(&r.prims, path).len();
    assert_eq!(quads, 1 + 4 + 1, "the face, the ghost, the lamp");
    let band = ((1. - s.frac(348.)) as f32 * SWEEP_DEG / 2.5).ceil() as usize + 1;
    assert_eq!((n(MAJOR_L), n(MINOR_L), n(BAND), n("dial/glow.svg")), (5, 16, band, 0), "4 major steps of 5, the band, no glow");
    assert!(r.prims.iter().all(|q| matches!(q, Prim::Quad(..) | Prim::At(..))));
    assert!(matches!(r.prims[0], Prim::Quad(0., 0., w, h, c) if w == g.w && h == g.h && c == look.face[1]));
    let majors = tints(&r.prims, MAJOR_L);
    assert_eq!(majors[..3], [look.lit; 3], "lit to the reading (half way) in the accent");
    assert_eq!(majors[3..], [look.major[1]; 2], "over it, unlit");
    assert!(tints(&r.prims, BAND).iter().all(|c| *c == look.band[1]));
    // Lit past the peak: red.
    let hot = Layer::of(g, Drive::rest(&read(Needle::Live(380.), 400.), t0, false), look, &s, Some(348.), t0);
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &s, Some(348.), None, &look, &hot.bake);
    assert_eq!(*tints(&r.prims, MAJOR_L).last().unwrap(), look.major[1], "the top tick over the reading: unlit");
    assert_eq!(tints(&r.prims, MINOR_L)[15], look.red, "a tick past the peak, under the reading: red");
    // The layer at rest over it: the needle, the hub and the pin.
    let paint = painted(&l, t0);
    assert_eq!(paint.len(), 3, "{paint:?}");
    match (&paint[0], &paint[1], &paint[2]) {
        (Prim::At(path, _, at, c), Prim::Quad(..), Prim::Quad(_, _, 4., 4., pin)) => {
            assert_eq!(path.to_string(), "dial/needle-w-118.svg");
            assert_eq!((at.cx, at.cy, at.rot), (g.centre().0, g.centre().1, 0.), "turned about the hub, at 12 o'clock half way");
            assert_eq!((*c, *pin), (p.err_ch, look.base), "the needle in the danger colour, not the accent");
        }
        other => panic!("{other:?}"),
    }
    // Over the peak, live: the band breathes (25 % to full danger mark),
    // the lamp lit; the tell-tale a bar.
    let mut d = Drive::rest(&read(Needle::Live(390.), 400.), t0, false);
    d.aim(&Reading { red: true, ..read(Needle::Live(390.), 400.) }, t0, false);
    d.aim(&Reading { red: true, ..read(Needle::Live(360.), 400.) }, ms(t0, 100), false);
    let l = Layer::of(g, d, look, &s, Some(348.), ms(t0, 100));
    let paint = painted(&l, ms(t0, 600));
    let pulse = tints(&paint, BAND);
    assert!(!pulse.is_empty() && pulse.iter().all(|c| c.a >= 0.25 && c.a <= 1.), "{pulse:?}");
    assert_eq!(tints(&paint, TELL).len(), 1, "the tell-tale over the reading");
    assert!(paint.iter().any(|q| matches!(q, Prim::Quad(_, _, 8., 8., c) if c.a == 1.)), "the lamp");
}

/// The look, on every theme with every accent (20 × 7), as drawn: the
/// dim text at the text floor (4.5:1) on the face, lit and unlit; a
/// backlight on each (a step toward the accent, lowered as the floor
/// needs, never to none); a lit tick on the lit face at 4.5:1, a red one
/// at 3:1; on the default theme, ocean and paper the band a step under
/// the danger mark in a turn, two at rest.
#[test]
fn the_look_reads_on_dark_and_light_themes() {
    for (theme, p) in themes() {
        let look = Look::of(&p);
        assert!(contrast(look.band[1], look.face[1]) > contrast(look.band[0], look.face[0]), "{theme}: the band dims at rest");
    }
    let mut worst = [(f32::MAX, String::new()), (f32::MAX, String::new()), (f32::MAX, String::new())];
    for (n, raw) in &crate::palettes::THEMES {
        for acc in std::iter::once(None).chain(crate::theme::PRESETS.iter().map(|p| Some(p.1))) {
            let p = crate::theme::Palette::of(&crate::theme::resolve(raw, acc).0);
            let look = Look::of(&p);
            let at = format!("{n} {acc:06x?}");
            assert!(look.face[1] != look.face[0] && lit_k(&p, look.base) > 0., "{at}: a backlight");
            let dim = contrast(p.dim_ch, look.face[1]).min(contrast(p.dim_ch, look.face[0]));
            let (lit, red) = (contrast(look.lit, look.face[1]), contrast(look.red, look.face[1]));
            assert!(dim >= 4.5, "{at}: dim text on the face {dim}");
            assert!(lit >= 4.5, "{at}: a lit tick on the lit face {lit}");
            assert!(red >= 3., "{at}: a red tick on the lit face {red}");
            for (w, v) in worst.iter_mut().zip([dim, lit, red]) {
                if v < w.0 {
                    *w = (v, at.clone());
                }
            }
        }
    }
    eprintln!("dial contrast, worst: dim {:?}, lit tick {:?}, red tick {:?}", worst[0], worst[1], worst[2]);
}

/// Every sprite's SVG as the app serves it: the ticks, the band, the
/// tell-tale, the weighted needle at each radius (its counterweight a
/// square stub).
#[test]
fn the_sprites_are_served() {
    for path in [MAJOR, MINOR, MAJOR_L, MINOR_L, BAND, TELL, "dial/needle-w-86.svg", "dial/needle-w-118.svg", "dial/needle-w-128.svg"] {
        let svg = svg(path).unwrap_or_else(|| panic!("{path}"));
        assert!(svg.starts_with("<svg") && svg.ends_with("</svg>") && svg.contains("\"#000\""), "{path}: {svg}");
    }
    let n = svg("dial/needle-w-118.svg").unwrap();
    assert_eq!(n.matches(" L").count(), 7, "a taper and a stub: eight corners: {n}");
    assert!(svg("dial/needle-118.svg").is_none() && svg("dial/needle-w-x.svg").is_none() && svg("dial/other.svg").is_none());
}

/// The odometer's roll: the whole number, one line, the old leaving as the
/// new arrives (up when higher), eased (ease-out cubic) over [`ROLL`];
/// each line its own `≈`; then the new alone, and no wake.
#[test]
fn the_odometer_rolls_one_whole_line() {
    let t0 = Instant::now();
    let r = Roll { from: Odo::of(" 131.2", false), to: Odo::of(" 136.4", true), at: t0 };
    assert_eq!((r.from.text(), r.to.text(), r.up()), ("131.2", "136.4", true));
    let lines = r.lines(t0);
    assert_eq!((lines[0].0, lines[0].1, lines[1].1), (r.from, -0., 1.), "the old in place, the new a line under");
    let mid = r.lines(ms(t0, 120));
    assert!(mid[0].1 < -0.8 && mid[1].1 > 0. && mid[1].1 < 0.2, "eased: mostly there at half time: {mid:?}");
    assert!((mid[0].1 - mid[1].1 + 1.).abs() < 1e-6, "a line apart");
    assert_eq!(r.lines(t0 + ROLL), vec![(r.to, 0.)]);
    assert_eq!((r.next(ms(t0, 100)), r.next(t0 + ROLL)), (Some(TICK), None));
    let down = Roll { from: Odo::of("140.0", true), to: Odo::of("139.3", false), at: t0 };
    assert!(!down.up() && down.lines(ms(t0, 120))[1].1 < 0., "down: from above");
    assert_eq!(Odo::of("—", false).value(), None);
    // The layer wakes for it, and not after.
    let d = Drive::rest(&read(Needle::Live(120.), 200.), t0, false);
    let l = Layer { roll: Some(r), ..Layer::of(Geo::of(320.), d, Look::of(&palette()), &scale(200., false), None, t0) };
    assert_eq!((l.paint(&mut Recorder::new(1.), ms(t0, 100)), l.paint(&mut Recorder::new(1.), t0 + ROLL)), (Some(TICK), None));
}

// ── a turn's cost ────────────────────────────────────────────────────────

/// What the layer paints over a scripted turn (the mock's: a self-test,
/// a call streaming, a tool's run with its hold and idle revs, a second
/// call over the model's peak, the turn ending on a new peak), at the
/// quarter-beat grid, waking only when asked or when the section draws:
/// the paints, the most sprites and quads in one, and when the layer is
/// still.
pub(crate) struct Cost {
    pub(crate) paints: u32,
    pub(crate) sprites: usize,
    pub(crate) quads: usize,
    pub(crate) worst_at: f64,
    pub(crate) last_paint: f64,
    pub(crate) worst_ns: u128,
}

pub(crate) fn turn_cost(w: f32) -> Cost {
    let p = palette();
    let (g, look) = (Geo::of(w), Look::of(&p));
    let t0 = Instant::now();
    let s = scale(200., g.narrow());
    let peak = |t: f64| if t < 16.75 { 150. } else { 179.3 };
    // The section's draws: (s, reading).
    let mut draws: Vec<(f64, Reading)> = vec![(0., read(Needle::Off, 200.))];
    let at = |s: f64| t0 + Duration::from_secs_f64(s);
    draws.push((1., Reading { start: Some(at(1.)), ..read(Needle::Idle, 200.) }));
    let mut k = 0;
    let mut t = 2.75;
    while t < 6.75 {
        draws.push((t, Reading { start: Some(at(1.)), ..read(Needle::Live(108. + 31. * (1. - (-f64::from(k) * 0.4).exp())), 200.) }));
        (k, t) = (k + 1, t + 0.25);
    }
    draws.push((6.75, Reading { start: Some(at(1.)), ended: true, ..read(Needle::Held(139.), 200.) }));
    draws.push((8.75, Reading { start: Some(at(1.)), ended: true, ..read(Needle::Idle, 200.) }));
    let mut t = 13.;
    k = 0;
    while t < 16.75 {
        let r = 158. + 23. * (1. - (-f64::from(k) * 0.4).exp());
        draws.push((t, Reading { start: Some(at(1.)), ended: true, red: r >= peak(t), ..read(Needle::Live(r), 200.) }));
        (k, t) = (k + 1, t + 0.25);
    }
    draws.push((16.75, Reading { flash: Some(at(16.75)), ..read(Needle::Off, 200.) }));
    let mut d = Drive::rest(&draws[0].1, t0, false);
    let mut layer = Layer::of(g, d, look, &s, Some(peak(0.)), t0);
    let mut cost = Cost { paints: 0, sprites: 0, quads: 0, worst_at: 0., last_paint: 0., worst_ns: 0 };
    let mut next: Option<u32> = None;
    let mut di = 1;
    for tick in 0..(22 * 32) {
        let ts = f64::from(tick) / 32.;
        let mut drew = false;
        while di < draws.len() && draws[di].0 <= ts + 1e-9 {
            d.aim(&draws[di].1, at(draws[di].0), false);
            layer = Layer::of(g, d, look, &s, Some(peak(draws[di].0)), at(draws[di].0));
            (drew, di) = (true, di + 1);
        }
        if !drew && next.is_none_or(|n| tick < n) {
            continue;
        }
        let mut r = Recorder::new(1.);
        let t1 = Instant::now();
        let wait = layer.paint(&mut r, at(ts));
        let ns = t1.elapsed().as_nanos();
        let sprites = r.prims.iter().filter(|q| matches!(q, Prim::At(..))).count();
        if sprites > cost.sprites {
            (cost.sprites, cost.worst_at) = (sprites, ts);
        }
        cost.quads = cost.quads.max(r.prims.len() - sprites);
        cost.worst_ns = cost.worst_ns.max(ns);
        cost.paints += 1;
        next = wait.map(|w| tick + ((w.as_nanos().div_ceil(TICK.as_nanos())) as u32).max(1));
        if wait.is_some() || drew {
            cost.last_paint = ts;
        }
    }
    cost
}

/// The scripted turn's worst paint at each width: the self-test's (every
/// tick repainted once as its wave passes) under 80 sprites
/// and a handful of quads; the layer still 2.5 s after the turn's end.
#[test]
fn a_turns_worst_paint_is_bounded() {
    for w in [240., 320., 420.] {
        let c = turn_cost(w);
        eprintln!(
            "dial cost {w}: {} paints, worst {} sprites + {} quads at {:.2} s, last paint {:.2} s, slowest {} µs (debug, recorder)",
            c.paints,
            c.sprites,
            c.quads,
            c.worst_at,
            c.last_paint,
            c.worst_ns / 1000
        );
        assert!(c.sprites <= 80 && c.quads <= 4, "{w}: {} sprites, {} quads", c.sprites, c.quads);
        assert!(c.last_paint < 16.75 + 2.6, "{w}: still after the turn: {}", c.last_paint);
    }
}

// ── stills: what the pen draws, as SVG (no GPU) ─────────────────────────

/// `c` as an SVG colour and opacity.
fn css(c: Hsla) -> (String, f32) {
    let r = gpui_kit::Rgba::from(c);
    let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    (format!("#{:02x}{:02x}{:02x}", b(r.r), b(r.g), b(r.b)), r.a)
}

/// The prims at `(dx, dy)`, as SVG: quads as rects, sprites as their tile
/// (the app's own SVG) turned, scaled and tinted.
fn svg_of(prims: &[Prim], (dx, dy): (f32, f32)) -> String {
    let mut out = String::new();
    for q in prims {
        match q {
            Prim::Quad(x, y, w, h, c) => {
                let (f, a) = css(*c);
                out += &format!(r#"<rect x="{}" y="{}" width="{w}" height="{h}" fill="{f}" fill-opacity="{a}"/>"#, x + dx, y + dy);
            }
            Prim::At(path, s, at, c) => {
                let (f, a) = css(*c);
                let tile = svg(path).unwrap_or_default().replace("#000", &f);
                out += &format!(
                    r#"<g opacity="{a}" transform="translate({} {}) rotate({}) scale({}) translate({} {})">{tile}</g>"#,
                    at.cx + dx,
                    at.cy + dy,
                    at.rot.to_degrees(),
                    at.sc,
                    -s / 2.,
                    -s / 2.
                );
            }
            Prim::Sprite(..) => {}
        }
    }
    out
}

fn text(x: f32, y: f32, px: f32, c: Hsla, anchor: &str, t: &str) -> String {
    let (f, a) = css(c);
    format!(
        r#"<text x="{x}" y="{y}" font-family="DejaVu Sans Mono, monospace" font-size="{px}" fill="{f}" fill-opacity="{a}" text-anchor="{anchor}" dominant-baseline="central">{t}</text>"#
    )
}

/// One moment of a turn: the dial (its face, its numerals and plates, the
/// layer over it at `t`) and the Grid meter under it, as the 320 px rail
/// draws them.
struct Still<'a> {
    name: &'a str,
    drive: Drive,
    t: Instant,
    peak: Option<f64>,
    plate: Option<f64>,
    odo: (&'a str, bool, &'a str),
    meter: (crate::meter::Fill, Option<(crate::meter::Fill, crate::meter::Move, Instant)>),
    hero: (&'a str, &'a str, &'a str),
}

fn still_svg(st: &Still, p: &crate::theme::Palette) -> String {
    let (w, pad) = (320., 20.);
    let (g, s, look) = (Geo::of(w), scale(200., false), Look::of(p));
    let l = Layer::of(g, st.drive, look, &s, st.peak, st.t);
    let on = l.bake.on;
    let mut face_r = Recorder::new(1.);
    face(&mut face_r, &g, &s, st.peak, Some(131.3), &look, &l.bake);
    let mut layer_r = Recorder::new(1.);
    if st.drive.still {
        l.still(&mut layer_r, st.t);
    } else {
        l.paint(&mut layer_r, st.t);
    }
    let dx = (w - g.w) / 2.;
    let mut body = format!(r#"<rect width="{w}" height="560" fill="{}"/>"#, css(p.chrome).0);
    body += &text(pad, 18., 12., p.header, "start", "N O W");
    let top = 40.;
    body += &svg_of(&face_r.prims, (dx, top));
    for (f, t) in &s.labels {
        let (x, y) = g.at(*f, g.numeral_r());
        body += &text(x + dx, y + top, g.numeral_px(), if on { p.ink } else { p.dim_ch }, "middle", t);
    }
    let (ux, uy) = g.unit_at();
    let unit = st.plate.map_or_else(|| s.unit_text(), |v| format!("PEAK {v:.1}"));
    body += &text(ux + dx, uy + top, 12., if st.plate.is_some() { p.err_ch } else { p.dim_ch }, "middle", &unit);
    let (ow, oh, opx) = g.odo();
    let (cx, _) = g.centre();
    body += &svg_of(&[Prim::Quad(cx - ow / 2., g.odo_y() - oh / 2., ow, oh, p.raised)], (dx, top));
    let digits = if st.odo.1 {
        p.acc
    } else if on {
        p.ink
    } else {
        p.dim_ch
    };
    body += &text(cx + ow / 2. - 6. + dx, g.odo_y() + top, opx, digits, "end", st.odo.0);
    if st.odo.1 {
        body += &text(cx - ow / 2. + 6. + dx, g.odo_y() + top, 12., p.dim_ch, "start", "≈");
    }
    body += &text(cx + dx, g.cap_y() + 8. + top, 12., digits, "middle", st.odo.2);
    body += &svg_of(&layer_r.prims, (dx, top));
    // CONTEXT, under the dial.
    let y0 = top + g.h + 30.;
    body += &svg_of(&[Prim::Quad(0., y0 - 18., w, 1., p.edge)], (0., 0.));
    body += &text(pad, y0, 12., p.header, "start", "C O N T E X T");
    let hy = y0 + 36.;
    body += &text(
        pad,
        hy,
        28.,
        if st.hero.0 == "—" {
            p.dim_ch
        } else if on {
            p.ink
        } else {
            p.prose_ch
        },
        "start",
        st.hero.0,
    );
    body += &text(w - pad, hy - 8., 13., if on { p.ink } else { p.prose_ch }, "end", st.hero.1);
    body += &text(w - pad, hy + 9., 12., p.dim_ch, "end", st.hero.2);
    let (grid, mlook) = (crate::rail_stats::meter_grid(w), crate::meter::Look::of(p, on));
    let my = hy + 26.;
    let mut mr = Recorder::new(1.);
    crate::meter::face(&mut mr, &grid, &mlook, &st.meter.0, st.meter.1.as_ref().map(|(a, m, _)| (a, m)));
    if let Some((a, m, at)) = st.meter.1 {
        crate::meter::layer(&mut mr, &grid, &mlook, (&a, &st.meter.0, &m), st.t.saturating_duration_since(at).as_secs_f64());
    }
    body += &svg_of(&mr.prims, (pad, my));
    for (i, n) in ["0", "50k", "100k", "150k", "200k"].into_iter().enumerate() {
        let x = pad + grid.x(i as f32 / 4.);
        let anchor = ["start", "middle", "middle", "middle", "end"][i];
        body += &text(x, my + grid.label_y(), 12., p.dim_ch, anchor, n);
    }
    body += &text(w / 2., 548., 11., p.dim_ch, "middle", st.name);
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="560" viewBox="0 0 {w} 560">{body}</svg>"#)
}

/// Stills of a turn from the test kit's pen (the prims the GPU would
/// draw, no GPU): the self-test, streaming, over the peak, a tool's run at
/// idle revs, a new peak at the turn's end, the turn done, a compaction,
/// Reduced; on default, ocean and paper. `SYNAPS_STILLS=<dir>` writes
/// `<theme>-<n>-<moment>.svg` there (rsvg-convert makes the PNGs).
#[test]
#[ignore]
fn stills() {
    use crate::meter::{Fill, Move};
    let dir = std::env::var("SYNAPS_STILLS").expect("SYNAPS_STILLS=<dir>");
    std::fs::create_dir_all(&dir).unwrap();
    let t0 = Instant::now();
    let b = |n: u64| {
        let rows = [(crate::contents::Part::System, 4_200), (crate::contents::Part::Rest, 14_600), (crate::contents::Part::User, 3_900)]
            .into_iter()
            .chain([
                (crate::contents::Part::Assistant, 16_800),
                (crate::contents::Part::Thinking, 11_300),
                (crate::contents::Part::ToolCalls, 9_400),
            ])
            .chain([(crate::contents::Part::ToolResults, 52_600), (crate::contents::Part::Images, 5_600)]);
        let rows: Vec<crate::contents::Row> = rows.map(|(part, tokens)| crate::contents::Row { part, tokens, share: 0. }).collect();
        crate::contents::Breakdown { total: Some(n), sum: n, rows, top: Vec::new(), system_known: true, scale: 1., unpaired: None }
    };
    let fill = |n: u64| Fill::of(Some(n), Some(200_000), &b(n), None);
    let (f118, f128) = (fill(118_400), fill(128_400));
    let print = Move::of(&f118, &f128).map(|m| (f118, m, ms(t0, 0)));
    let compacted = Fill::of(None, Some(200_000), &crate::contents::Breakdown { sum: 7_900, total: None, ..b(7_900) }, Some(154_000));
    let drain = Move::of(&fill(154_000), &compacted).map(|m| (fill(154_000), m, ms(t0, 0)));
    // The turn, as the section would aim it.
    let mut d = Drive::rest(&read(Needle::Off, 200.), t0, false);
    d.aim(&Reading { start: Some(t0), ..read(Needle::Idle, 200.) }, t0, false);
    let selftest = d;
    let live = |r: f64, spread: f64, red: bool| Reading { start: Some(t0), spread, red, ..read(Needle::Live(r), 200.) };
    d.aim(&live(108., 0., false), ms(t0, 1750), false);
    d.aim(&live(131., 6., false), ms(t0, 3000), false);
    d.aim(&live(136.4, -4., false), ms(t0, 3250), false);
    let streaming = d;
    d.aim(&Reading { ended: true, ..read(Needle::Held(136.2), 200.) }, ms(t0, 4500), false);
    d.aim(&Reading { start: Some(t0), ended: true, ..read(Needle::Idle, 200.) }, ms(t0, 6500), false);
    let idle = d;
    d.aim(&Reading { ended: true, ..live(171., 5., true) }, ms(t0, 9000), false);
    d.aim(&Reading { ended: true, ..live(176., 8., true) }, ms(t0, 9250), false);
    let over = d;
    d.aim(&Reading { flash: Some(ms(t0, 10_000)), ..read(Needle::Off, 200.) }, ms(t0, 10_000), false);
    let new_peak = d;
    let mut still = Drive::rest(&read(Needle::Off, 200.), t0, true);
    still.aim(&live(136.4, 0., false), ms(t0, 3250), true);
    let stills = [
        Still {
            name: "self-test (0.3 s into the turn)",
            drive: selftest,
            t: ms(t0, 300),
            peak: Some(150.),
            plate: None,
            odo: ("131.2", false, "last call"),
            meter: (f118, None),
            hero: ("59.2%", "118.4k", "of 200k tokens"),
        },
        Still {
            name: "streaming (a quarter second after a reading)",
            drive: streaming,
            t: ms(t0, 3500),
            peak: Some(150.),
            plate: None,
            odo: ("136.4", true, "live"),
            meter: (f118, None),
            hero: ("59.2%", "118.4k", "of 200k tokens"),
        },
        Still {
            name: "a call ends: the meter prints",
            drive: idle,
            t: ms(t0, 4700),
            peak: Some(150.),
            plate: None,
            odo: ("136.2", false, "last call"),
            meter: (f128, print.map(|(a, m, _)| (a, m, ms(t0, 4500)))),
            hero: ("64.2%", "128.4k", "of 200k tokens"),
        },
        Still {
            name: "a tool runs: idle revs, still bright",
            drive: idle,
            t: ms(t0, 8500),
            peak: Some(150.),
            plate: None,
            odo: ("136.2", false, "last call"),
            meter: (f128, None),
            hero: ("64.2%", "128.4k", "of 200k tokens"),
        },
        Still {
            name: "over the peak: the band breathes, the lamp",
            drive: over,
            t: ms(t0, 9500),
            peak: Some(150.),
            plate: None,
            odo: ("176.0", true, "live"),
            meter: (f128, None),
            hero: ("64.2%", "128.4k", "of 200k tokens"),
        },
        Still {
            name: "a new peak at the turn's end",
            drive: new_peak,
            t: ms(t0, 10_300),
            peak: Some(176.),
            plate: Some(176.4),
            odo: ("176.4", false, "last call"),
            meter: (f128, None),
            hero: ("64.2%", "128.4k", "of 200k tokens"),
        },
        Still {
            name: "the turn done: one step down",
            drive: new_peak,
            t: ms(t0, 16_000),
            peak: Some(176.),
            plate: None,
            odo: ("176.4", false, "last call"),
            meter: (f128, None),
            hero: ("64.2%", "128.4k", "of 200k tokens"),
        },
        Still {
            name: "a compaction: the grid drains",
            drive: new_peak,
            t: ms(t0, 16_000),
            peak: Some(176.),
            plate: None,
            odo: ("176.4", false, "last call"),
            meter: (compacted, drain.map(|(a, m, _)| (a, m, ms(t0, 15_750)))),
            hero: ("—", "not measured", "of 200k tokens"),
        },
        Still {
            name: "after it: outlined estimate, where it stood",
            drive: new_peak,
            t: ms(t0, 18_000),
            peak: Some(176.),
            plate: None,
            odo: ("176.4", false, "last call"),
            meter: (compacted, None),
            hero: ("—", "not measured", "of 200k tokens"),
        },
        Still {
            name: "Reduced: streaming, no motion",
            drive: still,
            t: ms(t0, 3500),
            peak: Some(150.),
            plate: None,
            odo: ("136.4", true, "live"),
            meter: (f118, None),
            hero: ("59.2%", "118.4k", "of 200k tokens"),
        },
    ];
    for (theme, p) in themes() {
        for (i, st) in stills.iter().enumerate() {
            let slug: String = st.name.split(':').next().unwrap().replace([' ', '(', ')', '.', '\''], "-").replace("--", "-");
            std::fs::write(format!("{dir}/{theme}-{:02}-{}.svg", i + 1, slug.trim_matches('-')), still_svg(st, &p)).unwrap();
        }
    }
}
