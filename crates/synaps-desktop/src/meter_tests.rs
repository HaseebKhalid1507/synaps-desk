//! The context meter ([`super`]): its grid at each width, the cells a
//! share lights and whose they are (by largest remainder: the lit count
//! never moves with the split), lit against outlined (measured against
//! estimated), the mark where it stood, the rail; the motion (a print, a
//! drain, the crossing: short, closed-form, then no wake); its two levels
//! (dimmed only once the turn is done); what it draws (quads and sprites
//! only) and what its worst paint costs.

use std::prelude::v1::test;
use std::time::{Duration, Instant};

use super::*;
use crate::contents::Row;
use crate::spinner::{Prim, Recorder};

fn breakdown(rows: &[(Part, u64)], total: Option<u64>) -> Breakdown {
    let sum = rows.iter().map(|r| r.1).sum::<u64>();
    Breakdown {
        total,
        sum: total.unwrap_or(sum),
        rows: rows.iter().map(|&(part, tokens)| Row { part, tokens, share: tokens as f64 / sum.max(1) as f64 }).collect(),
        top: Vec::new(),
        system_known: true,
        scale: 1.,
        unpaired: None,
    }
}

/// The mock's session at 127.9k of 200k (its parts, in thousands).
fn rows() -> Vec<(Part, u64)> {
    [(Part::System, 4_200), (Part::Rest, 14_600), (Part::User, 3_900), (Part::Assistant, 16_800), (Part::Thinking, 11_300)]
        .into_iter()
        .chain([(Part::ToolCalls, 9_400), (Part::ToolResults, 52_600), (Part::Images, 5_600)])
        .collect()
}

fn palette(name: &str) -> crate::theme::Palette {
    let raw = &crate::palettes::THEMES.iter().find(|(k, _)| *k == name).unwrap_or_else(|| panic!("{name}")).1;
    crate::theme::Palette::of(&crate::theme::resolve(raw, None).0)
}

/// 20 columns of 5, the pitch `floor((w + 2) / 20)`: 8, 12 and 16 px cells
/// (gap 2) at the 240, 320 and 420 px rail's padding widths; 76, 96 and
/// 116 px tall; filled bottom to top, then left to right; the rail under
/// exactly the last five columns.
#[test]
fn the_grid_at_each_width() {
    for (w, pitch, h) in [(208., 10., 76.), (280., 14., 96.), (372., 18., 116.)] {
        let g = Grid::of(w);
        assert_eq!((g.pitch, g.h, g.span), (pitch, h, 20. * pitch - 2.), "{w}");
        assert!(g.span <= w, "{w}: inside the padding");
        assert_eq!(g.cell(0), (0., 4. * pitch, pitch - 2.), "the first: bottom left");
        assert_eq!(g.cell(4), (0., 0., pitch - 2.), "a column's fifth: its top");
        assert_eq!(g.cell(5).0, pitch, "then the next column");
        assert_eq!(g.cell(99), (19. * pitch, 0., pitch - 2.), "the last: top right");
        let (rx, ry, rw) = g.rail();
        assert_eq!((rx, rx + rw), (g.cell(HOT0).0, g.span), "{w}: under the last five columns");
        assert!(ry > g.cell(0).1 + g.cell(0).2 && g.tick_y() > ry + 2. && g.label_y() + 8. <= g.h, "{w}: rail, ticks, numerals inside");
    }
    assert_eq!(HOT0, (HOT * N as f64).ceil() as usize, "75 % a column's edge");
    assert_eq!(
        (crate::rail_stats::meter_grid(240.).h, crate::rail_stats::meter_grid(320.).h, crate::rail_stats::meter_grid(420.).h),
        (76., 96., 116.)
    );
}

/// One cell a per cent: none at nothing, one at the least, the whole grid
/// past the window.
#[test]
fn a_share_lights_its_cells() {
    assert_eq!(
        [cells(0.), cells(f64::NAN), cells(0.001), cells(0.004), cells(0.639), cells(0.75), cells(1.), cells(2.5)],
        [0, 0, 1, 1, 64, 75, 100, 100]
    );
}

/// Largest remainder in [`Part`]'s order: the count is always `n`, each
/// part within a cell of its share, parts in order; the split never
/// moves the count.
#[test]
fn the_cells_are_dealt_by_largest_remainder() {
    let r = rows();
    for n in [0, 1, 7, 64, 75, 100] {
        let d = deal(&r, n);
        assert_eq!(d.len(), n, "{n}");
        let sum: u64 = r.iter().map(|x| x.1).sum();
        for (part, t) in &r {
            let k = d.iter().filter(|p| *p == part).count() as f64;
            assert!((k - *t as f64 / sum as f64 * n as f64).abs() < 1., "{n} {part:?}: {k}");
        }
        let order: Vec<usize> = d.iter().map(|p| r.iter().position(|x| x.0 == *p).unwrap()).collect();
        assert!(order.windows(2).all(|w| w[0] <= w[1]), "in Part's order: {d:?}");
    }
    // Ties: the earlier part.
    assert_eq!(deal(&[(Part::User, 1), (Part::Assistant, 1)], 1), vec![Part::User]);
    assert!(deal(&[], 5).is_empty() && deal(&[(Part::User, 0)], 5).is_empty());
    // Another split, the same total: the same count lit.
    let b0 = breakdown(&r, Some(127_900));
    let b1 = breakdown(&[(Part::System, 100_000), (Part::ToolResults, 27_900)], Some(127_900));
    let (f0, f1) = (Fill::of(Some(127_900), Some(200_000), &b0, None), Fill::of(Some(127_900), Some(200_000), &b1, None));
    assert_eq!((f0.lit, f1.lit), (64, 64));
    assert_eq!((f1.part(0), f1.part(63)), (Part::System, Part::ToolResults));
}

/// Lit is measured, outlined is estimated: a measured context lights its
/// cells (red past 75 %); not measured (a compaction), the history's
/// estimate is outlined, nothing lit, and the mark stands where the
/// level was; no window size: nothing lit, nothing outlined.
#[test]
fn lit_is_measured_and_outlined_is_estimated() {
    let b = breakdown(&rows(), Some(127_900));
    let f = Fill::of(Some(127_900), Some(200_000), &b, Some(150_000));
    assert_eq!((f.lit, f.est, f.hot, f.stood), (64, 0, false, None), "measured: the mark gone");
    assert!(Fill::of(Some(150_000), Some(200_000), &b, None).hot, "75 %: hot");
    assert!(!Fill::of(Some(149_999), Some(200_000), &b, None).hot);
    let est = breakdown(&[(Part::System, 4_200), (Part::Compaction, 3_400), (Part::User, 300)], None);
    let f = Fill::of(None, Some(200_000), &est, Some(154_000));
    assert_eq!((f.lit, f.est, f.hot, f.stood), (0, 4, false, Some(77)), "an estimate, outlined; where it stood");
    let none = Fill::of(Some(127_900), None, &b, None);
    assert_eq!((none.lit, none.est, none.stood), (0, 0, None), "no window size");
    assert_eq!(Fill::of(Some(0), Some(200_000), &b, None).lit, 0);
}

fn fill(lit: u64, win: u64) -> Fill {
    Fill::of(Some(lit), Some(win), &breakdown(&rows(), Some(lit)), None)
}

/// A call's end prints the new cells (30 ms apart, the run under 0.42 s,
/// then half a second's fade), the rail flashing only as it crosses 75 %;
/// a compaction drains (the last cell's four steps done in 0.5 s) and
/// prints the estimate's outlines (as a print's run); a lower count, a new
/// split, or none: nothing moves. Every motion is under 1.4 s.
#[test]
fn what_moves_and_how_long() {
    let (a, b) = (fill(118_000, 200_000), fill(127_900, 200_000));
    let m = Move::of(&a, &b).expect("a print");
    assert_eq!(m.kind, Kind::Print { from: 59, step: 0.03 });
    assert!(!m.crossed && (m.dur.as_secs_f64() - (5. * 0.03 + 0.5)).abs() < 1e-9, "{m:?}");
    let big = Move::of(&Fill::default(), &fill(190_000, 200_000)).unwrap();
    assert!(matches!(big.kind, Kind::Print { from: 0, step } if (step - 0.42 / 95.).abs() < 1e-12), "the run capped: {big:?}");
    assert!(big.crossed && big.dur < Duration::from_millis(930));
    let hot = Move::of(&fill(160_000, 200_000), &fill(180_000, 200_000)).expect("a print past 75 %");
    assert!(!hot.crossed, "hot before and after: the rail flashed already: {hot:?}");
    let est = breakdown(&[(Part::System, 4_200), (Part::Compaction, 3_400)], None);
    let c = Fill::of(None, Some(200_000), &est, Some(154_000));
    let d = Move::of(&fill(154_000, 200_000), &c).expect("a drain");
    assert!(matches!(d.kind, Kind::Drain { step, .. } if (step - 0.5 / 80.).abs() < 1e-12), "77 cells, the last one's four steps: {d:?}");
    assert!(!d.crossed && (d.dur.as_secs_f64() - (EST_AT + 4. * 0.03 + 0.2)).abs() < 1e-9);
    assert_eq!(Move::of(&b, &a), None, "a lower count: no motion");
    assert_eq!(Move::of(&b, &b), None);
    assert_eq!(Move::of(&c, &c), None);
    for m in [m, big, d] {
        assert!(m.dur < Duration::from_millis(1400), "{m:?}");
    }
}

/// Paints of `mv` from `a` to `b` at `since`.
fn layer_at(g: &Grid, lk: &Look, (a, b, mv): (&Fill, &Fill, &Move), since: f64) -> (Vec<Prim>, Option<Duration>) {
    let mut r = Recorder::new(1.);
    let w = layer(&mut r, g, lk, (a, b, mv), since);
    (r.prims, w)
}

fn colours(prims: &[Prim]) -> Vec<Hsla> {
    prims.iter().filter(|q| matches!(q, Prim::Quad(..))).map(Prim::color).collect()
}

/// The print: each new cell from ink to its part's colour, in order; the
/// crossing's rail from ink to red with a soft tile, once; a wake every
/// quarter beat until it ends, then none (its paint as it ended: the
/// cells in their colours, the rail red).
#[test]
fn a_print_flashes_in_order_then_rests() {
    let (g, p) = (Grid::of(280.), palette("default"));
    let lk = Look::of(&p, true);
    let (a, b) = (fill(140_000, 200_000), fill(160_000, 200_000));
    let m = Move::of(&a, &b).unwrap();
    assert!(m.crossed && matches!(m.kind, Kind::Print { from: 70, .. }));
    let (q, w) = layer_at(&g, &lk, (&a, &b, &m), 0.);
    assert_eq!(w, Some(crate::spinner::TICK));
    assert_eq!(colours(&q)[0], mix(lk.part[usize::from(b.who[70])], lk.ink, 1.), "the first cell: ink");
    let (q, _) = layer_at(&g, &lk, (&a, &b, &m), 0.1);
    let cs = colours(&q);
    assert_eq!(cs.len(), 4 + 1, "four cells so far (30 ms apart), the rail not yet: {cs:?}");
    assert_eq!(cs[4], lk.rail, "the rail before the print reaches 75 %");
    let reach = 5. * 0.03;
    let (q, _) = layer_at(&g, &lk, (&a, &b, &m), reach);
    assert_eq!(*colours(&q).last().unwrap(), mix(lk.red, lk.ink, 1.), "the rail's flash: ink");
    assert_eq!(q.iter().filter(|x| matches!(x, Prim::At(..))).count(), 2, "the head's tile and the rail's");
    let end = m.dur.as_secs_f64();
    let (q, w) = layer_at(&g, &lk, (&a, &b, &m), end);
    assert_eq!(w, None, "over: no wake");
    let cs = colours(&q);
    assert_eq!(cs[..10], (70..80).map(|j| lk.part[usize::from(b.who[j])]).collect::<Vec<_>>(), "each in its colour");
    assert_eq!(*cs.last().unwrap(), lk.red, "the rail red");
    let (later, w) = layer_at(&g, &lk, (&a, &b, &m), end + 30.);
    assert_eq!((later, w), (q, None), "the same pose after, still");
}

/// The drain: from the top of the last column down, the head ink in
/// four opaque steps over the unlit colour, never a gradient; then the
/// estimate's outlines print; then still.
#[test]
fn a_compaction_drains_from_the_top_down() {
    let (g, p) = (Grid::of(280.), palette("default"));
    let lk = Look::of(&p, true);
    let est = breakdown(&[(Part::System, 4_200), (Part::Compaction, 3_400)], None);
    let (a, b) = (fill(100_000, 200_000), Fill::of(None, Some(200_000), &est, Some(100_000)));
    let m = Move::of(&a, &b).unwrap();
    let Kind::Drain { step, .. } = m.kind else { panic!("{m:?}") };
    let (q, _) = layer_at(&g, &lk, (&a, &b, &m), step * 2.5);
    let cs = colours(&q);
    assert_eq!(cs.len(), 50, "50 lit, the head among them");
    assert_eq!(cs[49], mix(lk.unlit, lk.ink, SWEEP[2] * 0.8), "the top: gone two steps since");
    assert_eq!(cs[47], mix(lk.unlit, lk.ink, SWEEP[0] * 0.8), "the head");
    assert_eq!(cs[46], lk.part[usize::from(a.who[46])], "under it, still lit");
    for level in SWEEP {
        assert!(cs.iter().filter(|c| **c == mix(lk.unlit, lk.ink, level * 0.8)).count() <= 1, "one cell a step");
    }
    let (q, _) = layer_at(&g, &lk, (&a, &b, &m), 0.5);
    assert!(q.is_empty(), "drained in 0.5 s: {} quads", q.len());
    let (q, w) = layer_at(&g, &lk, (&a, &b, &m), m.dur.as_secs_f64());
    assert_eq!((colours(&q).len(), w), (2 * b.est, None), "the outlines, two quads each; still");
}

/// A few lit cells to fewer outlined (Shady #156 P2-01: 2 → 1 left a
/// filled cell for good): at the drain's end, after it, and as
/// `Site::still` paints it, the layer paints the estimate's outlines and
/// nothing else; no old cell stays lit.
#[test]
fn a_small_drain_leaves_no_old_cell() {
    let (g, p) = (Grid::of(280.), palette("default"));
    for on in [true, false] {
        let lk = Look::of(&p, on);
        for (x, k) in [(2, 1), (1, 0), (2, 0), (3, 1), (3, 0), (4, 0), (4, 1), (5, 2)] {
            let (a, b) = (lit(x), outlined(k, x));
            assert_eq!((a.lit, b.lit, b.est), (x, 0, k));
            let m = Move::of(&a, &b).expect("a drain");
            let want: Vec<Hsla> = (0..k).flat_map(|j| [lk.part[usize::from(b.who[j])], lk.ground]).collect();
            let end = m.dur.as_secs_f64();
            for since in [end, end + 0.1, end + 60.] {
                let (q, w) = layer_at(&g, &lk, (&a, &b, &m), since);
                assert_eq!((colours(&q), w), (want.clone(), None), "{x} lit → {k} outlined, {since:.2} s in");
            }
            let site = Site {
                origin: gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                mask: ContentMask { bounds: gpui_kit::Bounds::default() },
                grid: g,
                look: lk,
                from: a,
                to: b,
                mv: m,
                at: Instant::now(),
            };
            let mut r = Recorder::new(1.);
            site.still(&mut r);
            assert_eq!(colours(&r.prims), want, "{x} → {k}: still");
            let mut r = Recorder::new(1.);
            assert_eq!(site.paint(&mut r, site.at + m.dur), None, "{x} → {k}: at its deadline");
            assert_eq!(colours(&r.prims), want, "{x} → {k}: at its deadline");
        }
    }
}

/// `n` cells lit (the mock's parts).
fn lit(n: usize) -> Fill {
    fill(n as u64 * 2_000, 200_000)
}

/// `k` cells outlined (an estimate after a compaction from `x` lit).
fn outlined(k: usize, x: usize) -> Fill {
    let t = k as u64 * 2_000;
    let est = breakdown(&[(Part::System, t / 2), (Part::Compaction, t * 3 / 10), (Part::User, t - t / 2 - t * 3 / 10)], None);
    Fill::of(None, Some(200_000), &est, Some(x as u64 * 2_000))
}

/// What shows of `prims`: each cell's middle and its edge's pixel, the
/// rail's middle (the last quad over each: on top), and the tiles.
type Shown = (Vec<[Option<Hsla>; 2]>, Option<Hsla>, Vec<Prim>);

fn shown(g: &Grid, prims: &[Prim]) -> Shown {
    let (mut cells, mut rail) = (vec![[None; 2]; N], None);
    let (rx, ry, rw) = g.rail();
    let p = g.pitch;
    let over = |(x, y, w, h): (f32, f32, f32, f32), (sx, sy): (f32, f32)| sx >= x && sx < x + w && sy >= y && sy < y + h;
    for q in prims {
        let Prim::Quad(x, y, w, h, c) = *q else { continue };
        let r = (x, y, w, h);
        if over(r, (rx + rw / 2., ry + 1.)) {
            rail = Some(c);
        }
        let cols = (x / p).floor().max(0.) as usize..=(((x + w) / p).floor().max(0.) as usize).min(19);
        let rows = (y / p).floor().max(0.) as usize..=(((y + h) / p).floor().max(0.) as usize).min(4);
        for col in cols {
            for row in rows.clone() {
                let j = col * 5 + 4 - row;
                let (cx, cy, s) = g.cell(j);
                for (k, at) in [(cx + s / 2., cy + s / 2.), (cx + 0.5, cy + 0.5)].into_iter().enumerate() {
                    if over(r, at) {
                        cells[j][k] = Some(c);
                    }
                }
            }
        }
    }
    (cells, rail, prims.iter().filter(|q| !matches!(q, Prim::Quad(..))).cloned().collect())
}

/// The frame (holding what moves) under the layer's paint at `since`.
fn composite(g: &Grid, lk: &Look, (a, b, m): (&Fill, &Fill, &Move), since: f64) -> Shown {
    let mut r = Recorder::new(1.);
    face(&mut r, g, lk, b, Some((a, m)));
    let _ = layer(&mut r, g, lk, (a, b, m), since);
    shown(g, &r.prims)
}

/// Every motion ends where it goes (Shady #156 P2-01): the frame holding
/// what moves, under the layer's paint at its end, after it and as
/// `Site::still` paints it, shows each cell, the rail and the tiles as the
/// frame alone shows them at rest, so no draw of the section is needed:
/// every print (0–99 lit to more) and every drain (1–100 lit to 0–100
/// outlined), at both levels.
#[test]
fn every_motion_ends_where_it_goes() {
    let (g, p) = (Grid::of(280.), palette("default"));
    let (lits, outs): (Vec<Fill>, Vec<Vec<Fill>>) =
        ((0..=N).map(lit).collect(), (0..=N).map(|x| (0..=N).map(|k| outlined(k, x)).collect()).collect());
    for on in [true, false] {
        let lk = Look::of(&p, on);
        let check = |a: &Fill, b: &Fill| {
            let m = Move::of(a, b).expect("a motion");
            let end = m.dur.as_secs_f64();
            let mut r = Recorder::new(1.);
            face(&mut r, &g, &lk, b, None);
            let rest = shown(&g, &r.prims);
            for since in [end, f64::INFINITY] {
                assert!(
                    composite(&g, &lk, (a, b, &m), since) == rest,
                    "{on}: {} lit → {} lit, {} outlined, at {since}",
                    a.lit,
                    b.lit,
                    b.est
                );
            }
        };
        for (x, a) in lits.iter().enumerate() {
            for b in &lits[x + 1..] {
                check(a, b);
            }
        }
        for (a, row) in lits.iter().zip(&outs).skip(1) {
            for b in row {
                check(a, b);
            }
        }
    }
}

/// Every motion fits the budget (context-meter NOTES: under 1.4 s from
/// the change; Shady #156 P2-02: 21 outlines and up ran over): a run of
/// cells, lit or outlined, 30 ms apart or closer, all of it under way by
/// 0.42 s; a drain's old cells out by [`EST_AT`], before the outlines
/// print; a wake every quarter beat to its end, then none.
#[test]
fn every_motion_fits_its_budget() {
    let (g, lk) = (Grid::of(280.), Look::of(&palette("default"), true));
    let mut longest = 0f64;
    for x in 0..=N {
        let a = lit(x);
        for y in 0..=N {
            for b in [lit(y), outlined(y, x)] {
                let Some(m) = Move::of(&a, &b) else { continue };
                let end = m.dur.as_secs_f64();
                longest = longest.max(end);
                assert!(end < 1.4, "{x} lit → {} lit, {} outlined: {end:.3} s", b.lit, b.est);
                assert!(layer_at(&g, &lk, (&a, &b, &m), end - 1e-6).1.is_some(), "{x} → {y}: awake to its end");
                assert_eq!(layer_at(&g, &lk, (&a, &b, &m), end).1, None, "{x} → {y}: then still");
                match m.kind {
                    Kind::Print { from, .. } => {
                        let (q, _) = layer_at(&g, &lk, (&a, &b, &m), 0.42 + 1e-9);
                        assert_eq!(colours(&q).len(), b.lit - from + usize::from(m.crossed), "{x} → {y}: printed by 0.42 s");
                    }
                    Kind::Drain { .. } => {
                        let (q, _) = layer_at(&g, &lk, (&a, &b, &m), EST_AT - 1e-9);
                        assert!(q.is_empty(), "{x} lit → {y} outlined: drained before the outlines: {} quads", q.len());
                        let (q, _) = layer_at(&g, &lk, (&a, &b, &m), EST_AT + 0.42 + 1e-9);
                        assert_eq!(colours(&q).len(), 2 * b.est, "{x} → {y} outlined: all printing by {:.2} s", EST_AT + 0.42);
                    }
                }
            }
        }
    }
    for k in [21, 64, 100] {
        let m = Move::of(&lit(80), &outlined(k, 80)).expect("a drain");
        assert!(m.dur.as_secs_f64() <= EST_AT + 0.42 + 0.2 + 1e-9, "{k} outlined: {:?}", m.dur);
    }
    eprintln!("meter: the longest motion {longest:.3} s");
}

/// The face: one quad a cell (two for an outlined one), the rail, five
/// ticks, the mark's four, and in a turn the soft tile behind the last lit
/// cell; quads and sprites only. What moves is left to the layer.
#[test]
fn the_face_draws_quads_and_one_tile() {
    let (g, p) = (Grid::of(280.), palette("default"));
    let lk = Look::of(&p, true);
    let b = fill(127_900, 200_000);
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &lk, &b, None);
    let quads = r.prims.iter().filter(|q| matches!(q, Prim::Quad(..))).count();
    let tiles: Vec<_> = r.prims.iter().filter(|q| matches!(q, Prim::At(..))).collect();
    assert_eq!((quads, tiles.len()), (100 + 1 + 5, 1));
    assert!(matches!(tiles[0], Prim::At(path, _, _, _) if path.as_ref() == GLOW));
    assert!(crate::dial::svg(GLOW).is_some_and(|s| s.contains("radialGradient")), "the soft tile: one atlas tile");
    assert!(r.prims.iter().all(|q| matches!(q, Prim::Quad(..) | Prim::At(..))));
    let cs = colours(&r.prims);
    assert_eq!(cs[63], lk.part[usize::from(b.who[63])]);
    assert_eq!(cs[64], lk.unlit);
    // At rest: no tile; the colours a step down.
    let rest = Look::of(&p, false);
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &rest, &b, None);
    assert!(r.prims.iter().all(|q| matches!(q, Prim::Quad(..))), "no tile at rest");
    // An estimate, its mark: outlined cells, the mark's four quads.
    let est = breakdown(&[(Part::System, 4_200), (Part::Compaction, 3_400)], None);
    let c = Fill::of(None, Some(200_000), &est, Some(154_000));
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &lk, &c, None);
    assert_eq!(r.prims.len(), 100 + 2 * c.est + 1 + 4 + 5, "no tile: nothing lit");
    // A print under way: the face holds the old count, the layer the rest.
    let a = fill(100_000, 200_000);
    let m = Move::of(&a, &b).unwrap();
    let mut r = Recorder::new(1.);
    face(&mut r, &g, &lk, &b, Some((&a, &m)));
    let cs = colours(&r.prims);
    assert_eq!((cs[49] == lk.unlit, cs[50]), (false, lk.unlit), "50 lit in the face");
    assert!(r.prims.iter().all(|q| matches!(q, Prim::Quad(..))), "the tile the layer's");
}

/// Two levels (Haseeb 12-04): full for a turn, a step down (60 %) once it
/// is done, the ink dim and no tile; on every theme with every accent (20
/// × 7), at both, as drawn: a lit cell reads against an unlit one (1.6:1),
/// an estimate's outline against its ground (1.6:1), the mark where it
/// stood against its ground (3:1); the rail brighter in a turn.
#[test]
fn two_levels_and_a_lit_cell_reads() {
    let mut worst = [(f32::MAX, String::new()), (f32::MAX, String::new()), (f32::MAX, String::new())];
    for (n, raw) in &crate::palettes::THEMES {
        for acc in std::iter::once(None).chain(crate::theme::PRESETS.iter().map(|p| Some(p.1))) {
            let p = crate::theme::Palette::of(&crate::theme::resolve(raw, acc).0);
            for on in [true, false] {
                let lk = Look::of(&p, on);
                let at = |i: usize| format!("{n} {acc:06x?} {on}: part {i}");
                for (i, c) in lk.part.iter().chain([&lk.red]).enumerate() {
                    let (lit, out) = (contrast(*c, lk.unlit), contrast(*c, lk.ground));
                    assert!(lit >= FLOOR, "{}: lit on unlit {lit}", at(i));
                    assert!(out >= FLOOR, "{}: outline on its ground {out}", at(i));
                    for (w, v) in worst.iter_mut().zip([lit, out]) {
                        if v < w.0 {
                            *w = (v, at(i));
                        }
                    }
                }
                let mark = contrast(lk.ink, lk.ground);
                assert!(mark >= 3., "{n} {acc:06x?} {on}: the mark {mark}");
                if mark < worst[2].0 {
                    worst[2] = (mark, format!("{n} {acc:06x?} {on}"));
                }
                assert_eq!(lk.bloom, on);
            }
        }
    }
    eprintln!("meter contrast, worst: lit {:?}, outline {:?}, mark {:?}", worst[0], worst[1], worst[2]);
    for name in ["default", "ocean", "paper"] {
        let p = palette(name);
        let (full, rest) = (Look::of(&p, true), Look::of(&p, false));
        assert_eq!((full.ink, rest.ink), (p.ink, p.dim_ch), "{name}");
        assert_ne!(full.part[7], rest.part[7], "{name}: a step down");
        assert_ne!(full.rail, rest.rail, "{name}");
        assert_eq!(
            full.part[0],
            lift(crate::rail_stats::part_color(Part::System, &p), p.edge, p.ink),
            "{name}: full, as the roles give them"
        );
    }
    assert_eq!(lift(Hsla::white(), Hsla::black(), Hsla::white()), Hsla::white(), "over already: as it is");
}

/// The numerals: 0, a whole `k`, else the compact count.
#[test]
fn the_numerals_are_short() {
    assert_eq!(
        [short(0), short(50_000), short(200_000), short(250), short(37_500), short(1_000_000)],
        ["0", "50k", "200k", "250", "37.5k", "1.00M"]
    );
}

/// What the layer paints over the mock's loop (*fills, then compacts*: four
/// call ends and a compaction), on the quarter-beat grid, waking only
/// while asked: the paints, the longest burst, the worst paint, and none
/// in the loop's last second or between the bursts.
pub(crate) struct Cost {
    pub(crate) paints: u32,
    pub(crate) longest: f64,
    pub(crate) quads: usize,
    pub(crate) sprites: usize,
    pub(crate) worst_ns: u128,
    pub(crate) idle_paints: u32,
}

pub(crate) fn loop_cost(w: f32) -> Cost {
    let (g, p) = (Grid::of(w), palette("default"));
    let lk = Look::of(&p, true);
    let est = breakdown(&[(Part::System, 4_200), (Part::Compaction, 3_400), (Part::User, 300)], None);
    let steps: Vec<(f64, Fill)> = vec![
        (0., fill(118_400, 200_000)),
        (4.5, fill(128_400, 200_000)),
        (9., fill(141_800, 200_000)),
        (13.5, fill(154_000, 200_000)),
        (14.5, Fill::of(None, Some(200_000), &est, Some(154_000))),
        (17.5, fill(24_100, 200_000)),
    ];
    let mut c = Cost { paints: 0, longest: 0., quads: 0, sprites: 0, worst_ns: 0, idle_paints: 0 };
    let mut cur: Option<(Fill, Fill, Move, f64)> = None;
    let mut si = 1;
    let mut awake_from = None;
    for tick in 0..(24 * 32) {
        let t = f64::from(tick) / 32.;
        if si < steps.len() && steps[si].0 <= t + 1e-9 {
            cur = Move::of(&steps[si - 1].1, &steps[si].1).map(|m| (steps[si - 1].1, steps[si].1, m, steps[si].0));
            si += 1;
        }
        let Some((a, b, m, at)) = cur else { continue };
        let since = t - at;
        let mut r = Recorder::new(1.);
        let t0 = Instant::now();
        let wait = layer(&mut r, &g, &lk, (&a, &b, &m), since);
        c.worst_ns = c.worst_ns.max(t0.elapsed().as_nanos());
        c.paints += 1;
        if t > 23. {
            c.idle_paints += 1;
        }
        let s = r.prims.iter().filter(|q| matches!(q, Prim::At(..))).count();
        (c.quads, c.sprites) = (c.quads.max(r.prims.len() - s), c.sprites.max(s));
        if wait.is_some() {
            awake_from.get_or_insert(at);
        } else {
            if let Some(f) = awake_from.take() {
                c.longest = c.longest.max(t - f);
            }
            cur = None;
        }
    }
    c
}

/// Five bursts in the loop, each under 1.4 s; the worst paint (the drain:
/// every cell still lit) about a hundred quads and two tiles; nothing in
/// the loop's last second.
#[test]
fn a_loops_layer_paints_are_short_bursts() {
    for w in [208., 280., 372.] {
        let c = loop_cost(w);
        eprintln!(
            "meter cost {w}: {} paints, longest {:.2} s, worst {} quads + {} sprites, slowest {} µs (debug, recorder)",
            c.paints,
            c.longest,
            c.quads,
            c.sprites,
            c.worst_ns / 1000
        );
        assert!(c.longest < 1.4 && c.paints < 5 * 45, "{w}: {} paints, {:.2} s", c.paints, c.longest);
        assert!(c.quads <= 120 && c.sprites <= 2, "{w}: {} quads, {} sprites", c.quads, c.sprites);
        assert_eq!(c.idle_paints, 0, "{w}: still at the end");
    }
}
