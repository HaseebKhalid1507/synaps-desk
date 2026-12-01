//! Round 2's seam (spinners/NOTES.md "Port spec v2"): the three families and the shared
//! choreography against the mock, and §8's tests.
//!
//! **The mock** (`spinners_v2_mock.txt`, written by
//! `spinners/v2port/golden2.mjs` from the mock's own `engine2.js`): every
//! Lock form at both sizes, still and at ten points of its clock (needs
//! you at six points of its pings), and twenty changes at Full and
//! Reduced, a frame a tick, as the mock's pen draws them at 1×. A quad is
//! compared where the app's pen puts it (edges on the px, at least one),
//! in its colour (within a byte) and its alpha (within 1/40); a sprite (a
//! turned bracket set, a pip off the grid, the glow) by its place, turn,
//! scale, colour and alpha; a mark's strokes by which, how far (16 px),
//! its scale and its shake.

use std::time::{Duration, Instant};

use gpui_kit::{Hsla, Rgba, rgb};

use crate::forms::{Clock, Form, Now, Surface, Turn, render};
use crate::motion::{Level, Motion};
use crate::spinner::{Ink, LIFE, Outcome, Pat, Prim, Probe, Recorder, Show, SpinnerStyle, TICK, Tones, set_style};

const MOCK: &str = include_str!("spinners_v2_mock.txt");
/// The same lines for Trace and Phosphor (`golden2.mjs trace`, `phosphor`).
const MOCK_TRACE: &str = include_str!("spinners_v2_trace_mock.txt");
const MOCK_PHOSPHOR: &str = include_str!("spinners_v2_phosphor_mock.txt");
/// The edge light (`golden2.mjs lane`): `len what|items`.
const MOCK_LANE: &str = include_str!("spinners_v2_lane_mock.txt");

/// The three families round 2 keeps (NOTES v2: Shift and Signal retired).
fn families() -> [&'static dyn crate::spinner::Family; 3] {
    [SpinnerStyle::Lock.family(), SpinnerStyle::Trace.family(), SpinnerStyle::Phosphor.family()]
}
const SEED: u32 = 0x2b7e_1516;

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

fn ground() -> Hsla {
    hex(0x102030)
}

fn tones() -> Tones {
    Tones { ok: hex(0x20e040), rest: hex(0x808890), err: hex(0xe02020), tone: hex(0x9090a0) }
}

/// The mock's states, as the app's.
fn show(st: &str) -> (Show, Hsla) {
    let (s, c) = match st {
        "tool" => (Show::Pat(Pat::Run), 0xf0e0d0),
        "think" => (Show::Pat(Pat::Think), 0xd0f0e0),
        "stream" => (Show::Pat(Pat::Stream), 0xe0d0f0),
        "workers" => (Show::Pat(Pat::Workers), 0xf0d0e0),
        "queued" => (Show::Pat(Pat::Queued), 0xc0c0c0),
        "needs" => (Show::Pat(Pat::Needs), 0xffd080),
        "reconnect" => (Show::Pat(Pat::Reconnect), 0xa0b0ff),
        "done" => (Show::Mark(Outcome::Done), 0x808890),
        "failed" => (Show::Mark(Outcome::Failed), 0xe02020),
        "denied" => (Show::Mark(Outcome::Denied), 0xe02020),
        "cancelled" => (Show::Mark(Outcome::Cancelled), 0x9090a0),
        "limit" => (Show::Mark(Outcome::Limit), 0x9090a0),
        _ => panic!("no state {st}"),
    };
    (s, hex(c))
}

/// One thing drawn, as the mock's pen says it.
#[derive(Clone, Debug, PartialEq)]
enum Item {
    Q([i32; 4], [u8; 3], i32),
    /// A sprite: its key (`b15`, `d`), its centre ×8, turn ×80, scale ×40
    /// (a dot: its size ×40).
    S(String, [i32; 4], [u8; 3], i32),
    G([i32; 3], [u8; 3], i32),
    /// A mark's strokes: which, its cut (16 px only), scale ×40, shake ×4.
    M(String, i32, [i32; 2], [u8; 3], i32),
}

fn bytes(c: Hsla) -> [u8; 3] {
    let c = Rgba::from(c);
    [c.r, c.g, c.b].map(|v| (v * 255.).round().clamp(0., 255.) as u8)
}

fn a40(c: Hsla) -> i32 {
    (c.a * 40. + 1e-4).floor() as i32
}

fn parse(n: u32, items: &str) -> Vec<Item> {
    let col = |s: &str| std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap());
    items
        .split(';')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let f: Vec<&str> = s.split(' ').collect();
            let i = |k: usize| f[k].parse::<i32>().unwrap();
            match f[0] {
                "q" => Item::Q([i(1), i(2), i(3), i(4)], col(f[5]), i(6)),
                "g" => Item::G([i(1), i(2), i(3)], col(f[4]), i(5)),
                "s" if f[1].starts_with('d') => {
                    let size: f64 = f[1][1..].parse().unwrap();
                    Item::S("d".into(), [i(2), i(3), i(4), (size * f64::from(i(5))).round() as i32], col(f[6]), i(7))
                }
                "s" => Item::S(f[1].into(), [i(2), i(3), i(4), i(5)], col(f[6]), i(7)),
                "m" => Item::M(f[1].into(), if n >= 16 { i(2) } else { 0 }, [i(3), i(4)], col(f[5]), i(6)),
                _ => panic!("{s}"),
            }
        })
        .collect()
}

/// What the app drew, as the mock's pen says it.
fn items(n: f32, prims: &[Prim]) -> Vec<Item> {
    let r = |v: f32| crate::spinner::round(f64::from(v)) as i32;
    prims
        .iter()
        .map(|p| match p {
            Prim::Quad(x, y, w, h, c) => {
                let (x0, y0) = (r(*x), r(*y));
                Item::Q([x0, y0, r(x + w).max(x0 + 1) - x0, r(y + h).max(y0 + 1) - y0], bytes(*c), a40(*c))
            }
            Prim::At(path, s, at, c) => match path.as_ref() {
                p if crate::forms::is_glow(p) => Item::G([r(at.cx * 4.), r(at.cy * 4.), r(at.sc * s / 2. * 4.)], bytes(*c), a40(*c)),
                crate::forms::DOT_PATH => Item::S("d".into(), [r(at.cx * 8.), r(at.cy * 8.), 0, r(at.sc * s * 40.)], bytes(*c), a40(*c)),
                // Phosphor's 16 px mark frame: the app's ring (r 6, 1.5 px).
                crate::glyph::LIFE_RING => Item::S("o6".into(), [r(at.cx * 8.), r(at.cy * 8.), 0, r(at.sc * 40.)], bytes(*c), a40(*c)),
                p if p.starts_with("lock/brackets") => {
                    Item::S("b15".into(), [r(at.cx * 8.), r(at.cy * 8.), r(at.rot * 80.), r(at.sc * 40.)], bytes(*c), a40(*c))
                }
                p => {
                    let name = ["tick", "cross", "dash", "slash", "ok", "failed"].into_iter().find(|k| p.contains(k)).unwrap_or("?");
                    let name = match name {
                        "ok" => "xtick",
                        "failed" => "xcross",
                        k => k,
                    };
                    let cut =
                        if n >= LIFE { p.rsplit('~').next().and_then(|k| k.trim_end_matches(".svg").parse().ok()).unwrap_or(0) } else { 0 };
                    Item::M(name.into(), cut, [r(at.sc * 40.), r((at.cx - n / 2.) * 4.)], bytes(*c), a40(*c))
                }
            },
            p => panic!("not drawn by round 2: {p:?}"),
        })
        .collect()
}

/// Two items alike: positions exact, colours within a byte, alpha within
/// 1/40, a dot's size within 1/20 px (the mock rounds its scale).
fn alike(a: &Item, b: &Item) -> bool {
    let col = |x: &[u8; 3], y: &[u8; 3]| x.iter().zip(y).all(|(p, q)| p.abs_diff(*q) <= 1);
    let al = |x: i32, y: i32| (x - y).abs() <= 1;
    match (a, b) {
        (Item::Q(p, c, x), Item::Q(q, d, y)) => p == q && col(c, d) && al(*x, *y),
        (Item::G(p, c, x), Item::G(q, d, y)) => p == q && col(c, d) && al(*x, *y),
        (Item::S(k, p, c, x), Item::S(l, q, d, y)) => {
            // A dot's size: the mock's key holds it, its scale ×40 rounded.
            k == l && p[..3] == q[..3] && (p[3] - q[3]).abs() <= if k == "d" { 5 } else { 0 } && col(c, d) && al(*x, *y)
        }
        (Item::M(k, u, p, c, x), Item::M(l, v, q, d, y)) => k == l && u == v && p == q && col(c, d) && al(*x, *y),
        _ => false,
    }
}

fn clock() -> Clock {
    Clock { phase: 17, rate: 1.06, seed: SEED }
}

/// `fam`'s `st` at `t` (needs you up `since` ms), on the pen at 1×.
fn draw_at(fam: &dyn crate::spinner::Family, n: f32, st: &str, t: Option<f64>, since: Option<f64>) -> Vec<Prim> {
    let (s, mark) = show(st);
    let mut r = Recorder::new(1.);
    let mut fx = crate::forms::Fx::new(&mut r, n, 1.);
    crate::forms::state(&mut fx, fam, s, t, since, Ink { mark, ground: ground() }, tones(), clock());
    r.prims
}

/// A change `dt` ms in, from `from` to `to`, at `level` (the mock's clock:
/// phase 17, rate 1.06; the change at 20 s).
fn turn_at(fam: &dyn crate::spinner::Family, n: f32, level: Level, from: &str, to: &str, dt: f64) -> Vec<Prim> {
    let ((from, old), (to, mark)) = (show(from), show(to));
    let epoch = Instant::now();
    let at = epoch + Duration::from_secs(20);
    let f = Form {
        n,
        show: to,
        ink: Ink { mark, ground: ground() },
        tones: tones(),
        gk: 1.,
        since: Some(at),
        turn: Some(Turn { from, old, at }),
        hold: false,
    };
    let now = Now { at: at + Duration::from_secs_f64(dt / 1e3), epoch, level, ambient: level == Level::Full };
    let mut r = Recorder::new(1.);
    render(&mut r, fam, &f, clock(), &now);
    r.prims
}

/// Every line of the mock, drawn by the app: the forms, then the changes.
#[test]
fn lock_is_the_mocks() {
    is_the_mocks(SpinnerStyle::Lock.family(), MOCK);
}

/// Trace (engine2.js `TRACE.draw`): light on a square track, on the same
/// seam, every form and every change as the mock draws them.
#[test]
fn trace_is_the_mocks() {
    is_the_mocks(SpinnerStyle::Trace.family(), MOCK_TRACE);
}

/// Phosphor (engine2.js `PHOSPHOR.draw`): an LED matrix of nine cells.
#[test]
fn phosphor_is_the_mocks() {
    is_the_mocks(SpinnerStyle::Phosphor.family(), MOCK_PHOSPHOR);
}

/// Phosphor's choice in Settings (Shady #128 P2): the mock's running still
/// (which lights no cell whole, its brightest 0.71) with its brightest
/// cell lit whole, so its structural stroke reads at `MARK` as painted;
/// every other cell its share of the brightest (the mock's light ÷
/// 0.7062, before the floor: the top-left, 0.124 in the mock and drawn at
/// the floor there, is 0.176 here), the unlit ones still at the floor;
/// the same nine places and the same glow. Settings' only: the app's
/// still stays the mock's (`phosphor_is_the_mocks`), and Lock's and
/// Trace's previews are their stills.
#[test]
fn phosphors_preview_is_its_still_lit_whole() {
    use crate::phosphor::UNLIT;
    let ink = Ink { mark: Hsla::from(rgb(0xe8132f)), ground: Hsla::from(rgb(0x171920)) };
    let rec = |f: &dyn Fn(&mut Recorder)| {
        let mut r = Recorder::new(1.);
        f(&mut r);
        r.prims
    };
    for n in [10., LIFE] {
        for s in SpinnerStyle::ALL {
            let still = rec(&|r| crate::spinner::pose_of(s.family(), r, n, Pat::Run, None, ink));
            let prev = rec(&|r| crate::spinner::preview_pose(s, r, n, ink));
            if s != SpinnerStyle::Phosphor {
                assert_eq!(prev, still, "{n} px {s:?}: its preview is its still");
                continue;
            }
            let cells = |p: &[Prim]| -> Vec<([f32; 4], f32)> {
                p.iter()
                    .filter_map(|x| match x {
                        Prim::Quad(x, y, w, h, c) => Some(([*x, *y, *w, *h], c.a)),
                        _ => None,
                    })
                    .collect()
            };
            let others = |p: &[Prim]| -> Vec<Prim> { p.iter().filter(|x| !matches!(x, Prim::Quad(..))).cloned().collect() };
            let (a, b) = (cells(&still), cells(&prev));
            assert_eq!(others(&prev), others(&still), "{n} px: the same glow");
            assert_eq!(a.len(), 9, "{n} px: nine cells");
            assert_eq!(a.iter().map(|c| c.0).collect::<Vec<_>>(), b.iter().map(|c| c.0).collect::<Vec<_>>(), "{n} px: the same places");
            let top = a.iter().map(|c| c.1).fold(0., f32::max);
            assert!((top - 0.7062).abs() < 0.001, "{n} px: the mock's still, its brightest {top}");
            let whole: Vec<usize> = (0..9).filter(|&k| b[k].1 >= 0.999).collect();
            let head = (0..9).find(|&k| a[k].1 == top).unwrap();
            assert_eq!(whole, vec![head], "{n} px: its brightest cell, and only it, lit whole: {b:?}");
            for k in 0..9 {
                let (was, now) = (a[k].1, b[k].1);
                if f64::from(was) > UNLIT + 1e-4 {
                    assert!((now - was / top).abs() < 1e-3, "{n} px cell {k}: {was} of {top}, so {}, not {now}", was / top);
                }
            }
            // Row by row: the mock's head at 2.4 round the rim
            // (`exp(-d / 1.15)` behind it, `(d - 7)^1.6` ahead), the centre
            // 0.6; each ÷ 0.7062, then the floor.
            let want = [0.1756, 0.4191, 1., UNLIT as f32, 0.8496, 0.3269, UNLIT as f32, UNLIT as f32, UNLIT as f32];
            let now: Vec<f32> = b.iter().map(|c| c.1).collect();
            assert!(now.iter().zip(want).all(|(x, y)| (x - y).abs() < 1e-3), "{n} px: the cells {now:?}, not {want:?}");
        }
    }
}

fn is_the_mocks(fam: &dyn crate::spinner::Family, mock: &str) {
    let opt = |s: &str| (s != "null").then(|| s.parse::<f64>().unwrap());
    let (mut lines, mut bad) = (0, Vec::new());
    for line in mock.lines().filter(|l| !l.starts_with('#')) {
        let (head, body) = line.split_once('|').unwrap();
        let w: Vec<&str> = head.split(' ').collect();
        let n: u32 = w[0].parse().unwrap();
        let nf = n as f32;
        let prims = match w[1] {
            "still" => draw_at(fam, nf, w[2], None, None),
            "at" => draw_at(fam, nf, w[2], opt(w[3]), opt(w[4])),
            "turn" => {
                let level = if w[2] == "full" { Level::Full } else { Level::Reduced };
                turn_at(fam, nf, level, w[3], w[4], w[5].parse().unwrap())
            }
            k => panic!("{k}"),
        };
        let (want, got) = (parse(n, body), items(nf, &prims));
        // The app's 10 px limit writes on its own way (its two quads by
        // width, as the rail's glyph always has: NOTES, "the app's marks
        // stay"); the mock's grows the bar down. Its colour is the tone.
        let skip = |i: &Item| n < 16 && w.get(4) == Some(&"limit") && matches!(i, Item::Q(_, c, _) if *c == [0x90, 0x90, 0xa0]);
        let (want, got): (Vec<Item>, Vec<Item>) =
            (want.into_iter().filter(|i| !skip(i)).collect(), got.into_iter().filter(|i| !skip(i)).collect());
        lines += 1;
        if want.len() != got.len() || want.iter().zip(&got).any(|(a, b)| !alike(a, b)) {
            bad.push(format!("{head}\n  mock {want:?}\n  app  {got:?}"));
        }
    }
    assert!(lines > 1200, "{lines} lines");
    assert!(
        bad.is_empty(),
        "{:?}: {} of {lines} lines differ:\n{}",
        fam.style(),
        bad.len(),
        bad.iter().take(6).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// NOTES v2: three families, not five. Shift and Signal are retired: a
/// saved `shift` or `signal` (or a run's) resolves to the default
/// (Phosphor, Haseeb: not a pick of Lock), said to no one (it was a
/// choice, not a typo); Settings offers the three; every family draws
/// round 2's forms on its site's own clock.
#[test]
fn shift_and_signal_are_retired_to_the_default() {
    assert_eq!(SpinnerStyle::ALL.map(SpinnerStyle::key).to_vec(), ["phosphor", "lock", "trace"], "the three, the default first");
    for old in ["shift", "signal", "Signal", " shift "] {
        assert_eq!(SpinnerStyle::resolve(None, Some(old)), (SpinnerStyle::default(), Vec::<String>::new()), "saved {old:?}");
        assert_eq!(SpinnerStyle::resolve(Some(old), Some("trace")), (SpinnerStyle::default(), Vec::<String>::new()), "a run's {old:?}");
    }
    assert_eq!(SpinnerStyle::resolve(None, Some("phosphor")).0, SpinnerStyle::Phosphor);
    assert_eq!(SpinnerStyle::resolve(None, Some("trace")).0, SpinnerStyle::Trace);
    assert_eq!(SpinnerStyle::resolve(None, Some("comet")).1.len(), 1, "a name it never knew is still said");
    // Round 2's forms (a family is its `draw`): every one draws each.
    for s in SpinnerStyle::ALL {
        assert_eq!(s.family().style(), s);
        for p in Pat::ALL {
            let mut r = Recorder::new(1.);
            crate::spinner::pose_of(s.family(), &mut r, 16., p, Some(40), Ink { mark: hex(0xffffff), ground: ground() });
            assert!(!r.prims.is_empty(), "{s:?} draws {p:?}");
        }
    }
}

// ── §7: the edge light ────────────────────────────────────────────────

/// The mock's lane states, as the app's (none: a state with no light).
fn lane_show(st: &str) -> (Option<Show>, Hsla) {
    match st {
        "idle" => (None, hex(0xc0c0c0)),
        st => {
            let (s, c) = show(st);
            (Some(s), c)
        }
    }
}

/// The light's colour on a row that already shows a bar (the mock's `LIT`).
const LIT: u32 = 0xd0c0ff;

/// A rail row's or a tab's edge light (`vertical`: the row's left edge;
/// else the tab's top), as the app draws it: still (`t` none), `t` ms
/// into its state, or `dt` ms into a change from `from`.
fn lane_at(len: f32, st: &str, t: Option<f64>, from: Option<&str>, bar: bool, vertical: bool) -> Vec<Prim> {
    let (show, mark) = lane_show(st);
    let epoch = Instant::now();
    let at = epoch + Duration::from_secs(20);
    let l = crate::forms::Lane {
        len,
        vertical,
        show,
        ink: Ink { mark, ground: ground() },
        lit: bar.then(|| hex(LIT)),
        tones: tones(),
        since: Some(at),
        // From a state with no light (idle): no change of its own.
        turn: from.and_then(|f| lane_show(f).0.map(|from| Turn { from, old: lane_show(f).1, at })),
    };
    let now = match t {
        Some(t) => Now { at: at + Duration::from_secs_f64(t / 1e3), epoch, level: Level::Full, ambient: true },
        None => Now { at, epoch, level: Level::Reduced, ambient: false },
    };
    let mut r = Recorder::new(1.);
    crate::forms::lane(&mut r, &l, clock(), &now);
    r.prims
}

/// §7, every line of the mock (two lengths, with and without the row's
/// own bar): working, a bar at 0.16 and four bands running along it (tool
/// 1.5 s a lap, streaming 0.9 s, thinking sweeping out over 2.2 s and
/// starting again); still, a steady bar; needs you, the whole bar lit,
/// breathing while the pings last; an outcome from work, a flash of its
/// colour decaying over 620 ms. A row's left edge is the same light turned down the row.
#[test]
fn the_edge_light_is_the_mocks() {
    let (mut lines, mut bad) = (0, Vec::new());
    for line in MOCK_LANE.lines().filter(|l| !l.starts_with('#')) {
        let (head, body) = line.split_once('|').unwrap();
        let w: Vec<&str> = head.split(' ').collect();
        let len: f32 = w[0].parse().unwrap();
        let want = parse(16, body);
        for vertical in [false, true] {
            let prims = match w[1] {
                "still" => lane_at(len, w[2], None, None, w[3] == "true", vertical),
                "at" => lane_at(len, w[2], Some(w[3].parse().unwrap()), None, w[4] == "true", vertical),
                "turn" => lane_at(len, w[3], Some(w[4].parse().unwrap()), Some(w[2]), w[5] == "true", vertical),
                k => panic!("{k}"),
            };
            // Down the row: the mock's x is the app's y.
            let got: Vec<Item> = items(16., &prims)
                .into_iter()
                .map(|i| match i {
                    Item::Q([x, y, w, h], c, a) if vertical => Item::Q([y, x, h, w], c, a),
                    i => i,
                })
                .collect();
            lines += 1;
            if want.len() != got.len() || want.iter().zip(&got).any(|(a, b)| !alike(a, b)) {
                bad.push(format!("{head} vertical {vertical}\n  mock {want:?}\n  app  {got:?}"));
            }
        }
    }
    assert!(lines > 2400, "{lines} lines");
    assert!(bad.is_empty(), "{} of {lines} lines differ:\n{}", bad.len(), bad.iter().take(6).cloned().collect::<Vec<_>>().join("\n"));
}

/// §7: the light moves (the layer's next tick) while it works, while needs
/// you pings and while an outcome's flash lasts; else it is still. Never
/// at Reduced or Off.
#[test]
fn the_edge_light_moves_only_while_it_has_to() {
    let epoch = Instant::now();
    let at = epoch + Duration::from_secs(20);
    let moves = |st: &str, from: Option<&str>, dt: f64, level: Level| {
        let (show, mark) = lane_show(st);
        let l = crate::forms::Lane {
            len: 44.,
            vertical: true,
            show,
            ink: Ink { mark, ground: ground() },
            lit: None,
            tones: tones(),
            since: Some(at),
            turn: from.map(|f| Turn { from: lane_show(f).0.unwrap(), old: lane_show(f).1, at }),
        };
        let now = Now { at: at + Duration::from_secs_f64(dt / 1e3), epoch, level, ambient: level == Level::Full };
        crate::forms::lane(&mut Recorder::new(1.), &l, clock(), &now)
    };
    for st in ["tool", "think", "stream", "workers"] {
        assert!(moves(st, None, 500., Level::Full), "{st} works");
        for level in [Level::Reduced, Level::Off] {
            assert!(!moves(st, None, 500., level), "{st} {level:?}: still");
        }
    }
    assert!(moves("needs", None, 6000., Level::Full) && !moves("needs", None, 7000., Level::Full), "needs you: while the pings last");
    for st in ["idle", "queued", "reconnect", "done"] {
        assert!(!moves(st, None, 500., Level::Full), "{st}: no light that moves");
    }
    assert!(moves("done", Some("tool"), 700., Level::Full) && !moves("done", Some("tool"), 740., Level::Full), "done: 110 ms, then 620");
    assert!(moves("failed", Some("think"), 600., Level::Full) && !moves("failed", Some("think"), 630., Level::Full), "failed: 620 ms");
    assert!(!moves("done", Some("queued"), 100., Level::Full), "from a state that was not working: no flash");
    assert!(!moves("failed", Some("tool"), 100., Level::Reduced), "Reduced: no flash");
}

// ── §1: the clock ─────────────────────────────────────────────────────

/// A clock is its key's hash (FNV-1a over its 8 bytes, then mixed): its
/// phase the low byte (ticks), its rate one of five, its seed the hash;
/// τ is the grid at its phase and rate. Values from the spec's formula,
/// worked by hand in Python.
#[test]
fn a_clock_is_its_keys_hash() {
    assert_eq!(crate::forms::hash(0), 0x16ab_53b8);
    assert_eq!(crate::forms::hash(42), 0x1670_7d94);
    let c = Clock::of(42);
    assert_eq!((c.phase, c.seed, c.rate), (0x94, 0x1670_7d94, 1.13));
    assert_eq!(Clock::of(0).rate, 0.94);
    assert_eq!(Clock { phase: 10, rate: 1.06, seed: 0 }.tau(1000.), (1000. + 312.5) * 1.06);
    assert_eq!(Clock::LOCKSTEP.tau(62.5), 62.5, "the clocks off: the grid's");
    assert!((crate::forms::rnd(SEED, 31) - 0.713_189_475_936_815_1).abs() < 1e-12, "engine2.js rnd");
    // Spread: every rate in use, phases across the 256.
    let clocks: Vec<Clock> = (0..1000u64).map(Clock::of).collect();
    for r in crate::forms::RATES {
        assert!(clocks.iter().filter(|c| c.rate == r).count() > 150, "rate {r}");
    }
    let phases: std::collections::HashSet<u32> = clocks.iter().map(|c| c.phase).collect();
    assert!(phases.len() > 240, "{} phases", phases.len());
}

/// §8: two sites with different keys differ in pose on the same tick; the
/// same key gives the same pose wherever it is (after a scroll: the clock
/// is the key's alone) and on another surface (its glow aside).
#[test]
fn keys_differ_and_a_key_is_the_same_everywhere() {
    let epoch = Instant::now();
    let now = Now { at: epoch + Duration::from_millis(40_000), epoch, level: Level::Full, ambient: true };
    let draw = |key: u64, n: f32, pat: Pat, gk: f32| {
        let f = Form {
            n,
            show: Show::Pat(pat),
            ink: Ink { mark: hex(0xf0e0d0), ground: ground() },
            tones: tones(),
            gk,
            since: Some(epoch),
            turn: None,
            hold: false,
        };
        let mut r = Recorder::new(1.);
        render(&mut r, &crate::lock::Lock, &f, Clock::of(key), &now);
        r.prims.into_iter().filter(|p| !matches!(p, Prim::At(path, ..) if crate::forms::is_glow(path))).collect::<Vec<_>>()
    };
    for n in [16., 10.] {
        for pat in [Pat::Run, Pat::Think, Pat::Stream, Pat::Workers, Pat::Queued, Pat::Reconnect] {
            let poses: Vec<_> = (1..=25u64).map(|k| draw(k, n, pat, 1.)).collect();
            let pairs = (0..25).flat_map(|i| (i + 1..25).map(move |j| (i, j))).filter(|&(i, j)| poses[i] != poses[j]).count();
            // Workers' pips are on whole px and the stream's lines on the
            // write's quarters: two clocks can meet on one.
            // Queued holds half of each hand (its lit corner, 280 ms).
            let floor = match pat {
                Pat::Queued => 270,
                // Whole px: the reconnecting pip lingers at each end, the
                // workers' pips and the stream's lines step.
                Pat::Reconnect | Pat::Workers | Pat::Stream => 280,
                _ => 290,
            };
            assert!(pairs >= floor, "{pat:?} {n}: {pairs} of 300 pairs differ");
            assert_eq!(draw(7, n, pat, 1.), draw(7, n, pat, 0.45), "{pat:?} {n}: the same key on another surface");
        }
    }
    assert_eq!(Clock::of(99), Clock::of(99), "a key's clock: its own, wherever it is drawn");
}

/// §1: the keys the sites give are their own: 25 rows' calls, a block's
/// steps, 25 workers, each a key of its own in a space of its own, so
/// each a clock of its own (a space is the key's top 16 bits: a space
/// or'd into the id's low bits folded 25 calls onto 4 clocks).
#[test]
fn each_site_has_a_key_and_a_clock_of_its_own() {
    use std::collections::HashSet;
    let workers: Vec<u64> = (1..=25).map(|k| crate::glyph::worker_key(&format!("sa_{k}"))).collect();
    let rows: Vec<u64> = (0..25u64).map(|r| crate::blocks::life_key(r, None)).collect();
    let steps: Vec<u64> = ["a", "b", "c", "d"].iter().map(|s| crate::blocks::life_key(7, Some(s))).collect();
    for (what, keys) in [("workers", &workers), ("block rows", &rows), ("steps", &steps)] {
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len(), "{what}: a key each");
        let clocks: HashSet<(u32, u64)> = keys.iter().map(|k| Clock::of(*k)).map(|c| (c.phase, c.rate.to_bits())).collect();
        assert!(clocks.len() * 5 >= keys.len() * 4, "{what}: {} clocks for {}", clocks.len(), keys.len());
    }
    let spaces: HashSet<u64> = [workers[0], rows[0], crate::glyph::NEEDS_KEY].iter().map(|k| k >> 48).collect();
    assert_eq!(spaces.len(), 3, "each in its own space");
}

/// §8: every moving state's still differs in shape from every other's, at
/// both sizes, in one ink with the glow ignored.
#[test]
fn every_still_is_its_own_shape() {
    for fam in families() {
        every_still_is_its_own_shape_in(fam);
    }
}

fn every_still_is_its_own_shape_in(fam: &dyn crate::spinner::Family) {
    for n in [16., 10.] {
        let stills: Vec<(Pat, Vec<Prim>)> = Pat::ALL
            .iter()
            .map(|&p| {
                let mut r = Recorder::new(1.);
                crate::spinner::pose_of(fam, &mut r, n, p, None, Ink { mark: hex(0xffffff), ground: ground() });
                (p, r.prims.into_iter().filter(|x| !matches!(x, Prim::At(path, ..) if crate::forms::is_glow(path))).collect())
            })
            .collect();
        for (i, (p, a)) in stills.iter().enumerate() {
            assert!(!a.is_empty(), "{:?} {p:?} {n}: drawn", fam.style());
            for (q, b) in &stills[i + 1..] {
                assert_ne!(a, b, "{:?}: {p:?} and {q:?} at {n}: one still", fam.style());
            }
        }
    }
}

/// §2: a glow's strength is the state's × the surface's (cards, blocks,
/// the composer cell 1; the rail, tabs and top bar 0.8; worker chips
/// 0.45) × the scheme's (paper: half); drawn, its alpha scales by it and
/// nothing else does.
#[test]
fn the_glow_is_the_surfaces_share() {
    let (dark, paper) = (hex(0x102030), hex(0xf4f0e8));
    let all = [Surface::Card, Surface::Chrome, Surface::Chip];
    assert_eq!(all.map(|s| s.glow(dark)), [1., 0.8, 0.45]);
    assert_eq!(all.map(|s| s.glow(paper)), [0.5, 0.4, 0.225]);
    let drawn = |gk: f32| {
        let mut r = Recorder::new(1.);
        let mut fx = crate::forms::Fx::new(&mut r, LIFE, gk);
        let ink = Ink { mark: hex(0xf0e0d0), ground: dark };
        crate::forms::state(&mut fx, &crate::lock::Lock, Show::Pat(Pat::Run), Some(1000.), None, ink, tones(), clock());
        r.prims
    };
    let (one, chip) = (drawn(1.), drawn(Surface::Chip.glow(dark)));
    assert_eq!(one.len(), chip.len());
    let mut glows = 0;
    for (a, b) in one.iter().zip(&chip) {
        match (a, b) {
            (Prim::At(p, _, _, ca), Prim::At(q, _, _, cb)) if crate::forms::is_glow(p) => {
                assert_eq!(p, q);
                assert!((cb.a - ca.a * 0.45).abs() < 1e-4, "the glow at 0.45: {} of {}", cb.a, ca.a);
                glows += 1;
            }
            _ => assert_eq!(a, b, "only the glow scales"),
        }
    }
    assert!(glows > 0, "Tool's glow drawn");
}

/// §2, as GPUI draws it: a mono sprite's mask goes through text's contrast
/// and gamma correction (gpui-wgpu `fs_mono_sprite`), so on Linux the
/// glow's tile is cut through its inverse, in eight bands of the mark's
/// brightness. [`crate::forms::mono`] is the shader's arithmetic: bella's
/// capture of the card's running Lock (night city's accent, brightness
/// 0.51, at 0.62) read 0.127, 0.093, 0.066 and 0.035 at 12 to 15 px out,
/// where the shader gives 0.114, 0.084, 0.063, 0.031 and the stops alone
/// 0.050, 0.037, 0.025, 0.012. Each cut, drawn, is the stops: within 0.03
/// anywhere in its band, 0.01 at its middle.
#[test]
fn the_glow_is_cut_through_gpuis_sprite_gamma() {
    use crate::forms::{GLOW_BANDS, glow_at, glow_path, is_glow, mono, mono_inv, svg};
    let pink = 0.30 * 251. / 255. + 0.59 * 66. / 255. + 0.11 * 148. / 255.;
    for (u, seen) in [(12. / 16., 0.127), (13. / 16., 0.093), (14. / 16., 0.066), (15. / 16., 0.035)] {
        let drawn = 0.62 * mono(glow_at(u), pink);
        assert!((drawn - seen).abs() < 0.015, "{u}: the shader {drawn:.3}, bella {seen}");
        assert!(0.62 * glow_at(u) < seen * 0.5, "{u}: the stops alone are under half of it");
    }
    for k in 0..GLOW_BANDS {
        let mid = (k as f64 + 0.5) / GLOW_BANDS as f64;
        for i in 0..=40 {
            let u = f64::from(i) / 40.;
            for (b, tol) in [(mid, 0.01), (k as f64 / GLOW_BANDS as f64, 0.03), ((k + 1) as f64 / GLOW_BANDS as f64, 0.03)] {
                let t = glow_at(u);
                assert!(
                    (mono(mono_inv(t, mid), b) - t).abs() <= tol,
                    "band {k}, b {b:.3}, u {u}: {:.3} for {t:.3}",
                    mono(mono_inv(t, mid), b)
                );
            }
        }
    }
    // The mark's brightness picks its band; every cut is served, a radial
    // gradient falling from 1 to 0.
    let cuts: std::collections::HashSet<&str> =
        [0x000000, 0x404040, 0x808080, 0xc0c0c0, 0xffffff, 0xfb4294, 0x20e040].map(|c| glow_path(hex(c))).into_iter().collect();
    for p in &cuts {
        assert!(is_glow(p));
        let s = svg(p).expect("served");
        let ops: Vec<f64> = s.split("stop-opacity=\"").skip(1).map(|t| t.split('"').next().unwrap().parse().unwrap()).collect();
        assert!(ops.first() == Some(&1.) && ops.last() == Some(&0.) && ops.windows(2).all(|w| w[1] <= w[0]), "{p}: {ops:?}");
    }
    // Each cut is the stops through the inverse at its band's middle.
    for k in 0..GLOW_BANDS {
        let s = svg(&format!("spin/glow~{k}.svg")).expect("every cut is served");
        let mid = (k as f64 + 0.5) / GLOW_BANDS as f64;
        let num =
            |t: &str, key: &str| -> Vec<f64> { t.split(key).skip(1).map(|t| t.split('"').next().unwrap().parse().unwrap()).collect() };
        let (us, ops) = (num(&s, "offset=\""), num(&s, "stop-opacity=\""));
        assert_eq!(us.len(), 25, "band {k}");
        for (u, a) in us.into_iter().zip(ops) {
            assert!(
                (mono(a, mid) - glow_at(u)).abs() < 0.002,
                "band {k}, u {u}: {a} draws {:.4}, the stops {:.4}",
                mono(a, mid),
                glow_at(u)
            );
        }
    }
    if cfg!(target_os = "linux") {
        assert!(cuts.len() >= 4, "{cuts:?}");
        assert!(glow_path(hex(0x000000)) != glow_path(hex(0xffffff)));
    }
}

// ── §5: the choreography ──────────────────────────────────────────────

/// Every state the choreography turns between.
fn states() -> Vec<Show> {
    Pat::ALL
        .iter()
        .map(|p| Show::Pat(*p))
        .chain([Outcome::Done, Outcome::Failed, Outcome::Denied, Outcome::Cancelled, Outcome::Limit].map(Show::Mark))
        .collect()
}

/// §5's table: which change each is and how long it runs; Reduced: the
/// 120 ms cross-fade; Off and the same state: none.
#[test]
fn each_change_is_its_kind() {
    use crate::forms::{Kind, kind};
    let d = Duration::from_millis;
    let (q, tool, think, needs, rec) =
        (Show::Pat(Pat::Queued), Show::Pat(Pat::Run), Show::Pat(Pat::Think), Show::Pat(Pat::Needs), Show::Pat(Pat::Reconnect));
    let m = Show::Mark;
    assert_eq!(kind(q, tool, Level::Full), Some((Kind::Ignite, d(440))));
    assert_eq!(kind(q, Show::Pat(Pat::Workers), Level::Full), Some((Kind::Ignite, d(440))));
    assert_eq!(kind(tool, m(Outcome::Done), Level::Full), Some((Kind::Resolve, d(990))));
    assert_eq!(kind(needs, m(Outcome::Done), Level::Full), Some((Kind::Resolve, d(990))), "needs you answered: the work's");
    assert_eq!(kind(think, m(Outcome::Failed), Level::Full), Some((Kind::Break, d(520))));
    assert_eq!(kind(rec, m(Outcome::Denied), Level::Full), Some((Kind::Break, d(520))));
    assert_eq!(kind(tool, m(Outcome::Cancelled), Level::Full), Some((Kind::Wind, d(520))));
    assert_eq!(kind(tool, m(Outcome::Limit), Level::Full), Some((Kind::Wind, d(520))));
    assert_eq!(kind(tool, needs, Level::Full), Some((Kind::Lockon, d(280))));
    assert_eq!(kind(think, tool, Level::Full), Some((Kind::Fade, d(180))));
    assert_eq!(kind(q, m(Outcome::Done), Level::Full), Some((Kind::Settle, d(920))));
    assert_eq!(kind(q, m(Outcome::Failed), Level::Full), Some((Kind::Settle, d(240))));
    assert_eq!(kind(tool, m(Outcome::Done), Level::Reduced), Some((Kind::Fade, d(120))));
    assert_eq!(kind(tool, m(Outcome::Done), Level::Off), None);
    assert_eq!(kind(tool, tool, Level::Full), None);
}

/// §8: no change has a frame with nothing drawn (the glow aside), at
/// either size, at Full or Reduced: every pair of states, every 5 ms.
#[test]
fn no_change_has_an_empty_frame() {
    let epoch = Instant::now();
    let at = epoch + Duration::from_secs(20);
    let mut blank = Vec::new();
    for fam in families() {
        for level in [Level::Full, Level::Reduced] {
            for n in [16., 10.] {
                for from in states() {
                    for to in states() {
                        let Some((_, dur)) = crate::forms::kind(from, to, level) else { continue };
                        let f = Form {
                            n,
                            show: to,
                            ink: Ink { mark: hex(0xf0e0d0), ground: ground() },
                            tones: tones(),
                            gk: 0.,
                            since: Some(at),
                            turn: Some(Turn { from, old: hex(0xd0f0e0), at }),
                            hold: false,
                        };
                        let mut t = Duration::ZERO;
                        while t <= dur + Duration::from_millis(5) {
                            let now = Now { at: at + t, epoch, level, ambient: level == Level::Full };
                            let mut p = Probe::new(ground());
                            render(&mut p, fam, &f, clock(), &now);
                            if p.lit == 0 {
                                blank.push(format!("{:?} {level:?} {n} {from:?} → {to:?} at {t:?}", fam.style()));
                            }
                            t += Duration::from_millis(5);
                        }
                    }
                }
            }
        }
    }
    assert!(blank.is_empty(), "{} blank frames: {:?}", blank.len(), &blank[..blank.len().min(8)]);
}

// ── §8: the layer's cadence ───────────────────────────────────────────

/// A form at a 16 px site.
fn form(pat: Pat) -> Form {
    Form {
        n: LIFE,
        show: Show::Pat(pat),
        ink: Ink { mark: hex(0xf0e0d0), ground: ground() },
        tones: tones(),
        gk: 1.,
        since: None,
        turn: None,
        hold: false,
    }
}

/// A form drawn by a frame: its element, and its site recorded where the
/// frame would paint it (the layer takes it: [`crate::glyph::form_layered`]).
fn put(fx: &std::rc::Rc<Motion>, f: Form, key: u64) {
    let _ = crate::glyph::form(fx, f, key);
    if crate::glyph::form_layered(fx, &f, key) {
        let b = gpui_kit::Bounds::new(
            gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
            gpui_kit::size(gpui_kit::px(800.), gpui_kit::px(800.)),
        );
        fx.site(crate::motion::Site {
            origin: gpui_kit::point(gpui_kit::px(40.), gpui_kit::px(key as f32 % 700.)),
            mask: gpui_kit::ContentMask { bounds: b },
            beat: crate::motion::Beat::Form(f),
            clock: Clock::of(key),
        });
    }
}

/// A layered window's motion at `level` (low power: `low`), a frame begun.
fn fx_at(level: Level, low: bool) -> (std::rc::Rc<Motion>, Instant) {
    let t0 = Instant::now();
    let fx = std::rc::Rc::new(Motion::new(t0));
    fx.set_layer();
    fx.begin_frame(level, low, t0 + Duration::from_millis(5));
    (fx, t0)
}

/// §8: 25 running (and 1, and 250): the layer's one timer at the next
/// tick, never more than 32 presents a second, the app's view asked for
/// nothing; each its own clock.
#[test]
fn twenty_five_running_present_at_most_32_a_second() {
    let moving: Vec<Pat> = Pat::ALL.into_iter().filter(|p| *p != Pat::Needs).collect();
    for (count, pats) in [(1, vec![Pat::Run]), (25, moving), (250, vec![Pat::Run, Pat::Workers, Pat::Think])] {
        let (fx, _) = fx_at(Level::Full, false);
        for k in 0..count {
            put(&fx, form(pats[k % pats.len()]), k as u64);
        }
        assert!(fx.site_count() >= count.min(25), "{count}: each on the layer ({})", fx.site_count());
        assert_eq!(fx.demand(), (false, None), "{count}: no app frame, no app timer");
        let wakes = fx.layer_wakes(1, 32 * 3);
        assert!(wakes.len() <= 96 && wakes.len() >= 94, "{count}: {} wakes in 3 s", wakes.len());
        assert!(wakes.windows(2).all(|w| w[1] == w[0] + 1), "{count}: one a tick");
    }
}

/// §8: idle, Reduced, Off and low power: no timer armed and nothing on the
/// layer, in every family; a still form (a mark, needs you held) asks for
/// nothing at Full either.
#[test]
fn still_reduced_off_and_low_power_arm_nothing() {
    for s in SpinnerStyle::ALL {
        set_style(s);
        for (level, low) in [(Level::Full, false), (Level::Reduced, false), (Level::Off, false), (Level::Full, true)] {
            let (fx, t0) = fx_at(level, low);
            let idle = level == Level::Full && !low;
            if !idle {
                for (k, g) in
                    [crate::glyph::Glyph::Run, crate::glyph::Glyph::Workers, crate::glyph::Glyph::Opening, crate::glyph::Glyph::Queued]
                        .into_iter()
                        .enumerate()
                {
                    let _ = crate::glyph::spinning(&fx, g, hex(0xf0e0d0), ground(), k as u64);
                }
                let p = crate::theme::Palette::of(&crate::theme::resolve(&crate::palettes::THEMES[0].1, None).0);
                for l in [crate::glyph::Life::Run, crate::glyph::Life::Think, crate::glyph::Life::Stream, crate::glyph::Life::Workers] {
                    let _ = crate::glyph::indicator(&fx, l, p.card_d, &p, None, None, 3);
                }
                let _ = crate::glyph::indicator(&fx, crate::glyph::Life::Wait, p.card_d, &p, None, Some(t0), 4);
                // Every form, and a change into each, as round 2 records them.
                for (k, pat) in Pat::ALL.into_iter().enumerate() {
                    let turn = Turn { from: Show::Pat(Pat::Queued), old: hex(0xc0c0c0), at: t0 - Duration::from_millis(1) };
                    put(&fx, Form { since: Some(t0), ..form(pat) }, 10 + k as u64);
                    put(&fx, Form { since: Some(t0), turn: (level != Level::Reduced).then_some(turn), ..form(pat) }, 20 + k as u64);
                }
            }
            put(&fx, Form { show: Show::Mark(Outcome::Done), ..form(Pat::Run) }, 5);
            put(&fx, form(Pat::Needs), 6);
            assert_eq!(fx.demand(), (false, None), "{s:?} {level:?} low power {low}: no timer");
            assert_eq!(fx.site_count(), 0, "{s:?} {level:?} low power {low}: nothing on the layer");
        }
    }
    set_style(SpinnerStyle::default());
}

/// Shady #127 P2-1: a change the app's frame saw between two grid ticks
/// (the frame samples the clock; the layer floors it to the tick before).
/// The layer's paint at that tick, in the same frame, is the change's
/// first frame (the old form going out), never the new state at rest, and
/// it wants the next tick; the change plays on each tick after (the app
/// asked for nothing), then the site rests and, alone, the timer goes.
/// Born 1, 5, 16 and 30 ms past tick 0 and tick 7; alone, and beside a
/// form that runs on (it keeps the timer: the mark first, then the change,
/// was its flash).
#[test]
fn a_change_born_between_ticks_starts_at_the_tick_before_it() {
    let changes = [
        (Pat::Run, Show::Mark(Outcome::Done)),
        (Pat::Run, Show::Mark(Outcome::Failed)),
        (Pat::Run, Show::Mark(Outcome::Denied)),
        (Pat::Run, Show::Mark(Outcome::Cancelled)),
        (Pat::Run, Show::Mark(Outcome::Limit)),
        (Pat::Queued, Show::Pat(Pat::Run)),
        (Pat::Run, Show::Pat(Pat::Needs)),
    ];
    let tick_ms = TICK.as_secs_f64() * 1e3;
    for beside in [false, true] {
        for k in [0u32, 7] {
            for off in [1u64, 5, 16, 30] {
                for (from, to) in changes {
                    let what = format!("{from:?} to {to:?}, {off} ms past tick {k}, beside a runner: {beside}");
                    let t0 = Instant::now();
                    let born = t0 + TICK * k + Duration::from_millis(off);
                    let fx = std::rc::Rc::new(Motion::new(t0));
                    fx.set_layer();
                    fx.begin_frame(Level::Full, false, born);
                    let f = Form { show: to, turn: Some(Turn { from: Show::Pat(from), old: hex(0xc0c0c0), at: born }), ..form(Pat::Run) };
                    put(&fx, f, 1);
                    if beside {
                        put(&fx, form(Pat::Run), 2);
                    }
                    assert_eq!(
                        (fx.site_count(), fx.demand()),
                        (1 + usize::from(beside), (false, None)),
                        "{what}: on the layer, no app frame"
                    );
                    let draw = |at: Instant, f: &Form| {
                        let mut r = Recorder::new(1.);
                        render(
                            &mut r,
                            crate::spinner::family(),
                            f,
                            Clock::of(1),
                            &Now { at, epoch: t0, level: Level::Full, ambient: true },
                        );
                        r.prims
                    };
                    let rest = |j: u32| draw(t0 + TICK * j, &Form { turn: None, ..f });
                    let first = draw(born, &f);
                    assert_ne!(first, rest(k), "{what}: its first frame is not the new state at rest");
                    let kind = crate::forms::kind(Show::Pat(from), to, Level::Full).map(|k| (k.0, Show::Pat(from)));
                    let tick_k = Now { at: t0 + TICK * k, epoch: t0, level: Level::Full, ambient: true };
                    assert_eq!(crate::forms::active(&f, &tick_k), kind, "{what}: at the tick before it, the change it is in");
                    // The first tick the change is over at.
                    let (_, dur) = crate::forms::kind(Show::Pat(from), to, Level::Full).unwrap();
                    let over = ((born - t0).as_secs_f64() * 1e3 + dur.as_secs_f64() * 1e3) / tick_ms;
                    assert!(over.fract() > 1e-6, "{what}: the end between two ticks");
                    let end = over.ceil() as u32;
                    let ambient = matches!(to, Show::Pat(p) if p != Pat::Needs);
                    for j in k..end + 4 {
                        let (prims, next) = fx.layer_paint(j).swap_remove(0);
                        if j == k {
                            assert_eq!(prims, first, "{what}: the tick before it, in its frame: its first frame");
                        }
                        if j < end {
                            assert_eq!(next, Some(j + 1), "{what}: tick {j}: the next tick wanted");
                        } else {
                            assert_eq!(prims, rest(j), "{what}: tick {j}: over, at rest");
                            assert_eq!(next, ambient.then_some(j + 1), "{what}: tick {j}: over");
                        }
                    }
                    if !beside && !ambient {
                        assert_eq!(
                            fx.layer_wakes(k, 64),
                            (k + 1..=end).collect::<Vec<u32>>(),
                            "{what}: a wake a tick through it, then none"
                        );
                    }
                    // A turn that is no change (from as it shows: no kind) is
                    // not pending: its state at the tick, as with none.
                    let same = Form { turn: Some(Turn { from: to, old: hex(0xc0c0c0), at: born }), ..f };
                    assert_eq!(draw(t0 + TICK * k, &same), rest(k), "{what}: no change, nothing pending");
                }
            }
        }
    }
}

/// §5 on the layer: a change is drawn there, a tick at a time, until it is
/// over, then the site rests (a mark) or moves on (a form); Reduced draws
/// its 120 ms cross-fade in the app's frames; needs you pings for 6.9 s,
/// then holds.
#[test]
fn a_change_plays_on_the_layer_then_rests() {
    let (fx, t0) = fx_at(Level::Full, false);
    let at = t0 + Duration::from_millis(5);
    let done =
        Form { show: Show::Mark(Outcome::Done), turn: Some(Turn { from: Show::Pat(Pat::Run), old: hex(0xf0e0d0), at }), ..form(Pat::Run) };
    put(&fx, done, 1);
    assert_eq!((fx.site_count(), fx.demand()), (1, (false, None)), "on the layer, no app frame");
    let wakes = fx.layer_wakes(1, 64);
    // 990 ms from 5 ms in: every tick to 995 ms, then none.
    assert_eq!(wakes, (2..=32).collect::<Vec<u32>>(), "its last frame: the first tick past 990 ms");
    // A start: its frames, then the working form's every tick.
    let (fx, t0) = fx_at(Level::Full, false);
    let start = Form { turn: Some(Turn { from: Show::Pat(Pat::Queued), old: hex(0xc0c0c0), at: t0 }), ..form(Pat::Run) };
    put(&fx, start, 2);
    assert_eq!(fx.layer_wakes(1, 64).len(), 63, "it moves on");
    // Needs you: its pings, then still.
    let (fx, t0) = fx_at(Level::Full, false);
    put(&fx, Form { since: Some(t0), ..form(Pat::Needs) }, 3);
    let wakes = fx.layer_wakes(1, 32 * 10);
    assert_eq!(*wakes.last().unwrap(), (6900. / 31.25f64).ceil() as u32, "five pings, 6.9 s, then held");
    // Reduced: the app's frames for 120 ms, nothing on the layer.
    let (fx, t0) = fx_at(Level::Reduced, false);
    put(&fx, Form { turn: Some(Turn { at: t0, ..done.turn.unwrap() }), ..done }, 1);
    assert_eq!((fx.site_count(), fx.demand().0), (0, true), "Reduced: the cross-fade's frames, in the app");
    let _ = TICK;
}
