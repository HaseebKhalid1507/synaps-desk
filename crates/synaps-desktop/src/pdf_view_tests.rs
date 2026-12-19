use super::*;
use crate::pdf_proto::{PAGE_PT_MAX, RenderReq, render_args_ok};

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn near64(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// A column of sizes the parent takes.
fn col(sizes: &[(f32, f32)]) -> Column {
    Column::new(sizes).expect("sizes the parent takes")
}

/// Letter, A4 landscape, a receipt (80 mm × 600 mm), a business card.
fn mixed() -> Column {
    col(&[(612., 792.), (842., 595.), (226.8, 1700.8), (252., 144.)])
}

/// The pages any of which is in column rows `y0..y1` (points), one by one.
fn seen(c: &Column, y0: f64, y1: f64) -> Range<usize> {
    let v: Vec<usize> = (0..c.pages())
        .filter(|&i| {
            let (_, t, _, h) = c.page(i);
            t < y1 && t + h > y0
        })
        .collect();
    match (v.first(), v.last()) {
        (Some(&a), Some(&b)) => a..b + 1,
        _ => 0..0,
    }
}

/// The helper takes it.
fn takes(a: Ask) -> bool {
    render_args_ok(&RenderReq { req: 1, doc: 1, gen_: 1, page: 0, scale: a.scale, box_w: a.box_w, box_h: a.box_h })
}

/// Where a frame's column point `p` is drawn, down (logical px).
fn down(f: Frame, y: f64) -> f32 {
    f.port((0., y)).1
}

#[test]
fn the_column_stacks_its_pages_centred_with_gaps() {
    let c = mixed();
    assert_eq!(c.pages(), 4);
    assert!(near(72. * PX_PER_PT, 96.), "an inch is 96 logical px at 100%");
    assert!(near64(per_pt(1.) * 72., 96.));
    let pt = |v: f32| f64::from(v);
    assert_eq!(c.size().0, pt(842.) + 2. * GAP, "the widest and a gap each side");
    assert_eq!(c.size().1, pt(792.) + pt(595.) + pt(1700.8) + pt(144.) + 5. * GAP);
    assert_eq!(c.page(0), ((pt(842.) - pt(612.)) / 2. + GAP, GAP, pt(612.), pt(792.)), "centred");
    assert_eq!(c.page(1), (GAP, GAP + pt(792.) + GAP, pt(842.), pt(595.)), "the widest fills it");
    let (_, y3, _, h3) = c.page(3);
    assert_eq!(y3 + h3 + GAP, c.size().1, "a gap under the last");
    let none = col(&[]);
    assert_eq!((none.pages(), none.size()), (0, (2. * GAP, GAP)));
    assert_eq!(none.visible(Frame { corner: (0., 0.), per_pt: 1. }, (800., 600.)), 0..0);
    assert_eq!(none.current(Frame { corner: (0., 0.), per_pt: 1. }, (800., 600.)), 0);
    assert_eq!(page_words(0, 0), "No pages");
}

/// R204-03: a page is the size the parent took, a sub-point one too, at
/// its own aspect; what the parent refuses makes no column.
#[test]
fn a_column_keeps_the_sizes_the_parent_takes_and_makes_up_none() {
    let tiny = f32::from_bits(1);
    let sizes = [(0.5, 0.25), (612., 792.), (0.75, 0.375), (2e-30, 1e-30), (f32::MIN_POSITIVE, PAGE_PT_MAX), (tiny, tiny)];
    let c = col(&sizes);
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let (_, _, pw, ph) = c.page(i);
        assert_eq!((pw, ph), (f64::from(w), f64::from(h)), "page {i}: as the parent took it");
        assert!(ph > 0. && pw > 0., "page {i}");
    }
    for i in 1..sizes.len() {
        let ((_, t, _, h), (_, next, _, _)) = (c.page(i - 1), c.page(i));
        assert!((next - (t + h + GAP)).abs() < 1e-9, "page {i}: under the one before, nothing raised");
    }
    assert_eq!(c.size().0, 612. + 2. * GAP);
    // The smallest is still found where it is: the viewport's top on its
    // top draws it, a viewport ending there doesn't.
    for i in [0, 3, 5] {
        let (_, t, _, _) = c.page(i);
        assert_eq!(c.visible(Frame { corner: (0., t), per_pt: 1. }, (800., 1e-3)), i..i + 1, "page {i}");
        assert_eq!(c.visible(Frame { corner: (0., t - 1.), per_pt: 1. }, (800., 1.)), 0..0, "page {i}");
    }
    // A page's bottom isn't its top plus its height, rounded: (1 + 2^-23)
    // × 2^-28 pt under a top near 2^20 pt ends 2^-51 pt past where that
    // sum rounds to, and from there it is still in view.
    let h = (1. + f32::EPSILON) * 2f32.powi(-28);
    let mut sizes = vec![(612., PAGE_PT_MAX); 70];
    sizes.push((612., h));
    let s = col(&sizes);
    let (_, t, _, ph) = s.page(70);
    let y0 = t + ph;
    assert!(y0 - t < ph, "the sum rounds down: {}", y0 - t);
    assert_eq!(s.visible(Frame { corner: (0., y0), per_pt: 1. }, (800., 1.)), 70..71);
    // What the parent refuses, the column refuses: no page is made up.
    for bad in [0., -0., -1., f32::NAN, f32::INFINITY, f32::NEG_INFINITY, PAGE_PT_MAX * 1.0001] {
        assert!(!crate::pdf_proto::side_ok(bad), "{bad}");
        assert_eq!(Column::new(&[(612., 792.), (bad, 792.)]), None, "{bad} across");
        assert_eq!(Column::new(&[(612., bad)]), None, "{bad} down");
    }
    assert!(Column::new(&vec![(1., 1.); PAGES_MAX as usize]).is_some());
    assert_eq!(Column::new(&vec![(1., 1.); PAGES_MAX as usize + 1]), None, "past the parent's page cap");
    // Its rasters at its own size and aspect, which the helper takes: 0.5
    // × 0.25 pt at SCALE_MAX is 32 × 16 (a point's would be 64 × 64).
    let a = c.ask(0, 1., 1.);
    assert_eq!((a.scale, a.box_w, a.box_h), (SCALE_MAX, 32, 16));
    let b = c.ask(2, 1., 1.);
    assert_eq!((b.box_w, b.box_h), (48, 24));
    let t = c.ask(3, 1., 1.);
    assert_eq!((t.box_w, t.box_h), (1, 1), "a pixel: the protocol's least");
    let tall = c.ask(4, 1., 1.);
    assert_eq!((tall.box_w, tall.box_h), (1, BOX_MAX));
    assert!(near(tall.scale, f32::from(BOX_MAX) / PAGE_PT_MAX));
    // Smaller within a share: still its own aspect.
    let r = c.rasters(0..1, 1., 1., 512);
    assert_eq!(r.iter().map(|a| (a.box_w, a.box_h)).collect::<Vec<_>>(), vec![(16, 8)]);
    for a in [a, b, t, tall, r[0]] {
        assert!(takes(a), "{a:?}");
    }
}

#[test]
fn fit_is_the_width_and_a_document_opens_at_its_top() {
    let c = mixed();
    let port = (1000., 700.);
    let room = c.room(port);
    let wide = |c: &Column| c.size().0 as f32 * PX_PER_PT;
    assert!(near(room.fit, (1000. - 2. * PAD) / wide(&c)), "{}", room.fit);
    assert_eq!(room.img, (wide(&c), c.size().1 as f32 * PX_PER_PT), "its size in page px");
    // Its height doesn't change Fit: a long document isn't shrunk to fit.
    let long = col(&[(612., 792.); 500]);
    assert!(near(long.room(port).fit, (1000. - 2. * PAD) / wide(&long)));
    // A narrow page in a wide pane: scaled up, at most zoom's top.
    let sliver = col(&[(1., 1.)]);
    assert_eq!(sliver.room((4000., 700.)).fit, zoom::MAX);
    let at = c.opened(port);
    assert_eq!(at.scale, None, "at Fit");
    let f = c.frame(port, at);
    assert!(near64(f.per_pt, per_pt(room.fit)));
    assert!(near(down(f, 0.), 0.), "its top at the viewport's: {f:?}");
    assert!(near(f.port((0., 0.)).0, PAD), "centred across, a margin each side: {f:?}");
    assert_eq!(c.current(f, port), 0);
    assert_eq!(page_words(c.current(f, port), c.pages()), "Page 1 / 4");
    assert_eq!(zoom_words(&room, at), format!("Fit · {}%", (room.fit * 100.).round()));
    assert_eq!(zoom_words(&room, Spot { scale: Some(1.25), centre: (0., 0.) }), "125%");
    // Narrow pages in a wide pane, Fit well past 2×: still its top at the
    // viewport's top.
    let narrow = col(&[(100., 792.); 3]);
    let wport = (1600., 500.);
    assert!(narrow.room(wport).fit > 4., "{}", narrow.room(wport).fit);
    let f = narrow.frame(wport, narrow.opened(wport));
    assert!(near(down(f, 0.), 0.) && near(f.port((0., 0.)).0, PAD), "{f:?}");
    // Shorter than its pane: centred down too.
    let one = col(&[(612., 792.)]);
    let tall = (1000., 4000.);
    let f = one.frame(tall, one.opened(tall));
    assert!(near(down(f, 0.), (4000. - (one.size().1 * f.per_pt) as f32) / 2.), "{f:?}");
}

#[test]
fn fit_scrolls_and_stays_fit_as_the_pane_changes() {
    let c = col(&[(612., 792.); 20]);
    let port = (900., 600.);
    let at = c.opened(port);
    let moved = c.pan(port, at, (0., -500.));
    assert_eq!(moved.scale, None, "a scroll at Fit stays Fit");
    let (was, now) = (c.frame(port, at), c.frame(port, moved));
    assert!(near(down(now, 0.), down(was, 0.) - 500.) && near(now.port((0., 0.)).0, was.port((0., 0.)).0), "{was:?} → {now:?}");
    // Held in bounds: past the end, its bottom at the viewport's.
    let f = c.frame(port, c.pan(port, at, (0., -1e9)));
    assert!(near(down(f, c.size().1), 600.), "{f:?}");
    assert_eq!(c.current(f, port), 19);
    assert_eq!(c.pan(port, at, (0., 1e9)), at, "already at the top");
    // Across, at Fit, it doesn't move: it is narrower than the pane.
    assert!(near(c.frame(port, c.pan(port, moved, (300., 0.))).port((0., 0.)).0, now.port((0., 0.)).0));
    // The pane wider: still Fit, at the new width's scale.
    let wide = (1500., 600.);
    assert!(near64(c.frame(wide, moved).per_pt, per_pt(c.room(wide).fit)) && c.room(wide).fit > c.room(port).fit);
    // A scale: it pans across once it is wider than the pane.
    let zoomed = Spot { scale: Some(3.), centre: moved.centre };
    let across = c.pan(port, zoomed, (-100., 0.));
    assert_eq!(across.scale, Some(3.));
    assert!(near(c.frame(port, across).port((0., 0.)).0, c.frame(port, zoomed).port((0., 0.)).0 - 100.));
    // A scale out of range is held in it.
    assert_eq!(c.pan(port, Spot { scale: Some(99.), ..zoomed }, (0., 0.)).scale, Some(zoom::MAX));
    assert!(near64(c.frame(port, Spot { scale: Some(99.), ..zoomed }).per_pt, per_pt(zoom::MAX)));
}

#[test]
fn the_visible_pages_are_found_at_each_end() {
    let c = mixed();
    let port = (800., 600.);
    for s in [0.05, 0.2, 0.5, 1., 2.5] {
        let mut y = -800.;
        while y < c.size().1 * s + 800. {
            let f = Frame { corner: (0., y / s), per_pt: s };
            assert_eq!(c.visible(f, port), seen(&c, y / s, y / s + 600. / s), "at {s}, {y}");
            y += 7.3;
        }
    }
    // Exactly at an edge: a page whose bottom is the viewport's top, or
    // whose top is its bottom, isn't drawn.
    let (_, t1, _, _) = c.page(1);
    let (_, t0, _, h0) = c.page(0);
    let at = |y0: f64, h: f32| c.visible(Frame { corner: (0., y0), per_pt: 1. }, (800., h));
    assert_eq!(at(t0 + h0, 9.), 0..0, "the gap between the first two alone");
    assert_eq!(at(t0 + h0, 9.5), 1..2);
    assert_eq!(at(t0 + h0 - 0.5, 9.), 0..1);
    assert_eq!(at(0., t0 as f32), 0..0, "the gap above the first");
    assert_eq!(at(t1 - 9., 9.), 0..0);
    assert_eq!(at(c.size().1, 300.), 0..0, "past the end");
}

#[test]
fn ten_thousand_pages_agree_with_one_by_one() {
    // Mixed sizes, the parent's page cap.
    let sizes: Vec<(f32, f32)> = (0..10_000).map(|i| (200. + (i * 37 % 500) as f32, 100. + (i * 53 % 900) as f32)).collect();
    let c = col(&sizes);
    assert_eq!(c.pages(), 10_000);
    let port = (1200., 900.);
    let h = c.size().1;
    for k in 0..200 {
        let s = [0.02, 0.1, 0.7, 3.][k % 4];
        let y = (k as f64 / 200.) * h;
        let f = Frame { corner: (0., y), per_pt: s };
        assert_eq!(c.visible(f, port), seen(&c, y, y + 900. / s), "at {s}, {y}");
        // The page at the middle line, else the last above it.
        let mid = y + 450. / s;
        let want = (0..c.pages()).rev().find(|&i| c.page(i).1 <= mid).unwrap_or(0);
        assert_eq!(c.current(f, port), want, "at {s}, {y}");
    }
}

/// 2^-25 pt: every f32 of 0.25 pt and up is a whole number of them, and so
/// is every size [`the_admitted_extremes_against_an_exact_column`] takes.
const UNIT: f64 = 1. / (1u64 << 25) as f64;

/// The oracle, apart from [`Column`]: a column's tops, heights and end
/// counted exactly in [`UNIT`]s (i64), and its bottoms summed (exact).
struct Exact {
    tops: Vec<i64>,
    bottoms: Vec<i64>,
    end: i64,
}

impl Exact {
    fn of(sizes: &[(f32, f32)]) -> Exact {
        let units = |v: f32| {
            let u = f64::from(v) / UNIT;
            assert_eq!(u.fract(), 0., "{v} is whole UNITs");
            u as i64
        };
        let gap = units(9.);
        let (mut tops, mut bottoms, mut y) = (Vec::new(), Vec::new(), gap);
        for &(_, h) in sizes {
            tops.push(y);
            bottoms.push(y + units(h));
            y += units(h) + gap;
        }
        Exact { tops, bottoms, end: y }
    }

    /// The pages any of which is in rows `y0..y1` (UNITs).
    fn visible(&self, y0: i64, y1: i64) -> Range<usize> {
        let first = self.bottoms.partition_point(|&b| b <= y0);
        let last = self.tops.partition_point(|&t| t < y1);
        if first < last { first..last } else { 0..0 }
    }

    /// The last page whose top is at or above row `y`, else the first.
    fn current(&self, y: i64) -> usize {
        self.tops.partition_point(|&t| t <= y).saturating_sub(1)
    }
}

fn pt(u: i64) -> f64 {
    u as f64 * UNIT
}

/// R204-02: the parent's limits (10,000 pages, 14,400 pt sides) with
/// sub-point and 2^-25 pt pages among them, against an exact column: every
/// top and height, every edge, page N and a jump to it, and small pans at
/// 16× near the end.
#[test]
fn the_admitted_extremes_against_an_exact_column() {
    let small: [(f32, f32); 5] = [(1., 1.), (0.5, 0.25), (PAGE_PT_MAX, UNIT as f32), (UNIT as f32 * 32., 0.375), (0.75, 1.)];
    let sizes: Vec<(f32, f32)> =
        (0..PAGES_MAX as usize).map(|i| if i % 5 == 4 { small[i / 5 % 5] } else { (PAGE_PT_MAX, PAGE_PT_MAX) }).collect();
    let c = col(&sizes);
    let x = Exact::of(&sizes);
    let n = c.pages();
    assert!(c.size().1 > 1e8, "{}", c.size().1);
    // Every top and height as it is: a positive extent each.
    for i in 0..n {
        let (_, t, _, h) = c.page(i);
        assert_eq!(t, pt(x.tops[i]), "page {i}'s top");
        assert_eq!(h, pt(x.bottoms[i] - x.tops[i]), "page {i}'s height");
        assert!(h > 0.);
    }
    assert_eq!(c.size().1, pt(x.end));
    // Every edge of every page, at 16 logical px a point, 1, and 1/16.
    let port = (800., 512.);
    for per_pt in [16., 1., 0.0625] {
        let len = (512. / per_pt / UNIT) as i64;
        for i in 0..n {
            let (t, b) = (x.tops[i], x.bottoms[i]);
            for y0 in [t, t - 1, t + 1, b, b - 1, b + 1, t - len, t - len + 1, b - len] {
                let got = c.visible(Frame { corner: (0., pt(y0)), per_pt }, port);
                assert_eq!(got, x.visible(y0, y0 + len), "page {i}, at {per_pt}, from {y0}");
            }
        }
    }
    // Page N, and a jump to it: its top a gap under the viewport's, at
    // 12× (16 logical px a point), the last pages too.
    let gap = (GAP / UNIT) as i64;
    let half = (16. / UNIT) as i64;
    for i in (0..n).step_by(97).chain(n - 40..n) {
        let at = c.to_page(port, Spot { scale: Some(12.), centre: (0., 0.) }, i);
        assert_eq!(at.scale, Some(12.));
        let f = c.frame(port, at);
        assert_eq!(f.per_pt, 16.);
        let corner = (x.tops[i] - gap).clamp(0, x.end - 2 * half);
        assert_eq!(f.corner.1, pt(corner), "page {i}");
        assert_eq!(c.current(f, port), x.current(corner + half), "page {i}");
        assert_eq!(down(f, c.page(i).1), ((pt(x.tops[i] - corner)) * 16.) as f32, "page {i}: drawn where it is");
        if corner == x.tops[i] - gap {
            assert_eq!(c.current(f, port), i);
            assert_eq!(down(f, c.page(i).1), 144., "page {i}: a gap under the top");
        }
    }
    // A pan of a logical px at 16× near the end moves it 3/64 pt, every
    // time, and a hundredth of one moves it too; back again, where it was.
    let near_end = c.to_page(port, Spot { scale: Some(zoom::MAX), centre: (0., 0.) }, n - 6);
    assert!(c.frame(port, near_end).corner.1 > 1e8);
    let mark = c.page(n - 6).1;
    for (step, times) in [(1f32, 200), (0.01, 100)] {
        let mut at = near_end;
        for k in 0..times {
            let next = c.pan(port, at, (0., -step));
            assert!(next.centre.1 > at.centre.1, "{step} px, pan {k}: {at:?}");
            let (a, b) = (c.frame(port, at), c.frame(port, next));
            assert!((down(a, mark) - down(b, mark) - step).abs() < 1e-4, "{step} px, pan {k}: drawn {step} px up");
            at = next;
        }
        let want = f64::from(step) * f64::from(times) * 3. / 64.;
        assert!((at.centre.1 - near_end.centre.1 - want).abs() < 1e-6, "{step} × {times}: {}", at.centre.1 - near_end.centre.1);
        for _ in 0..times {
            at = c.pan(port, at, (0., step));
        }
        assert!((at.centre.1 - near_end.centre.1).abs() < 1e-6, "{step} × {times} back");
    }
}

#[test]
fn page_n_is_the_page_at_the_middle_line() {
    let c = mixed();
    let port = (800., 600.);
    let at = |mid: f64| c.current(Frame { corner: (0., mid - 300.), per_pt: 1. }, port);
    let (_, t1, _, h1) = c.page(1);
    assert_eq!(at(t1 + h1 / 2.), 1);
    assert_eq!(at(t1), 1, "its top on the line");
    assert_eq!(at(t1 - 0.5), 0, "in the gap above it: the page before");
    assert_eq!(at(t1 + h1 + 1.), 1, "in the gap under it: still it");
    assert_eq!(at(1.), 0, "above the first: the first");
    assert_eq!(at(1e9), 3, "past the end: the last");
    assert_eq!(page_words(3, 4), "Page 4 / 4");
    assert_eq!(page_words(9, 4), "Page 4 / 4", "never past the last");
}

#[test]
fn a_page_goes_to_the_viewports_top() {
    let c = col(&[(612., 792.); 30]);
    let port = (900., 600.);
    for at in [c.opened(port), Spot { scale: Some(2.), centre: (100., 100.) }] {
        let to = c.to_page(port, at, 7);
        assert_eq!(to.scale, at.scale, "the scale stays");
        let f = c.frame(port, to);
        assert!(near64(f.corner.1, c.page(7).1 - GAP), "{f:?}");
        assert_eq!(c.current(f, port), 7);
    }
    // In a pane taller than a page, the last page can't go to the top:
    // the column's end stays at the bottom. (In this one it can: a page is
    // taller than the pane.)
    let tall = (900., 2000.);
    let f = c.frame(tall, c.to_page(tall, c.opened(tall), 29));
    assert!(near(down(f, c.size().1), 2000.), "{f:?}");
    let f = c.frame(port, c.to_page(port, c.opened(port), 29));
    assert!(near64(f.corner.1, c.page(29).1 - GAP), "{f:?}");
    let none = c.to_page(port, c.opened(port), 99);
    assert!(near64(c.frame(port, none).corner.1, 0.), "no such page: the top");
}

#[test]
fn a_page_is_asked_for_at_its_drawn_size_in_steps() {
    let c = mixed();
    // Letter at 100% on a 1× display: 816 × 1056 device px; its long side
    // rounded up to 1280 (5 steps).
    let a = c.ask(0, 1., 1.);
    assert_eq!((a.page, a.box_h), (0, 1280));
    assert!(near(a.scale, 1280. / 792.), "{a:?}");
    assert_eq!(a.box_w, (612. * a.scale - 1e-3).ceil() as u16);
    assert_eq!(a.bytes(), 4 * u64::from(a.box_w) * 1280);
    // Within a step, the same ask: a resize renders nothing again.
    assert_eq!(c.ask(0, 1.1, 1.), a);
    assert_eq!(c.ask(0, 1.2, 1.), a);
    assert_eq!(c.ask(0, 0.98, 1.), a);
    assert_ne!(c.ask(0, 0.95, 1.), a, "a step down");
    assert_ne!(c.ask(0, 1.3, 1.), a);
    // A 2× display: twice the device px.
    assert_eq!(c.ask(0, 1., 2.).box_h, 2304, "2112 rounded up");
    // Landscape: its long side across.
    let l = c.ask(1, 1., 1.);
    assert_eq!(l.box_w, 1280);
    assert!(l.box_h < l.box_w);
    // At most BOX_MAX, whatever the zoom.
    let big = c.ask(0, zoom::MAX, 2.);
    assert_eq!(big.box_h, BOX_MAX);
    assert!(near(big.scale, f32::from(BOX_MAX) / 792.));
    // Tiny: one step at least, and at most SCALE_MAX a point.
    let t = c.ask(3, 0.01, 1.);
    assert_eq!(t.box_w, 256);
    let dot = col(&[(1., 1.)]).ask(0, 1., 1.);
    assert_eq!((dot.scale, dot.box_w, dot.box_h), (SCALE_MAX, 64, 64));
    // The helper's own check passes every one.
    for a in [a, l, big, t, dot] {
        assert!(takes(a), "{a:?}");
    }
}

#[test]
fn the_pages_drawn_together_stay_within_the_share() {
    let c = col(&[(612., 792.); 100]);
    // Three Letter pages at 100%, 1×: 1280 long, well under 64 MiB.
    let three = c.rasters(0..3, 1., 1., 64 << 20);
    assert_eq!(three, (0..3).map(|i| c.ask(i, 1., 1.)).collect::<Vec<_>>(), "under the share: as asked");
    let exact = three.iter().map(Ask::bytes).sum::<u64>();
    assert_eq!(c.rasters(0..3, 1., 1., exact), three, "exactly the share: as asked");
    assert_ne!(c.rasters(0..3, 1., 1., exact - 1), three, "a byte over: smaller");
    // At 4×, 2×: each at BOX_MAX's height (4096 × 3165, 51.9 MB); two over
    // 64 MiB: both smaller, by one factor.
    let want = c.ask(0, 4., 2.);
    assert_eq!(want.box_h, BOX_MAX);
    for (n, share) in [(2, 64u64 << 20), (3, 32 << 20), (12, 8 << 20), (32, 1 << 20)] {
        let r = c.rasters(0..n, 4., 2., share);
        assert_eq!(r.len(), n);
        let total: u64 = r.iter().map(Ask::bytes).sum();
        assert!(total <= share, "{n} in {share}: {total}");
        assert!(r.windows(2).all(|w| (w[0].box_w, w[0].box_h) == (w[1].box_w, w[1].box_h)), "{n}: {r:?}");
        assert!(r[0].box_h < BOX_MAX && r[0].box_h > 0);
        // The largest step that fits, from the one factor.
        let step = [3072, 1792, 256, 102][[2, 3, 12, 32].iter().position(|&m| m == n).unwrap()];
        assert_eq!(r[0].box_h, step, "{n} in {share}");
        // Not much smaller than it must be: within a step and a tenth.
        let fair = ((share as f64 / n as f64) / (4. * 612. / 792.)).sqrt() as f32;
        assert!(f32::from(r[0].box_h) > fair * 0.9 - BOX_STEP as f32, "{n} in {share}: {} vs {fair}", r[0].box_h);
        assert_eq!(r.iter().map(|a| a.page).collect::<Vec<_>>(), (0..n).collect::<Vec<_>>());
    }
    // A step's multiple above a step; under one, pixels.
    let r = c.rasters(0..32, 4., 2., 1 << 20);
    assert!(r[0].box_h < BOX_STEP as u16);
    let r = c.rasters(0..2, 4., 2., 40 << 20);
    assert_eq!(u32::from(r[0].box_h) % BOX_STEP, 0, "{r:?}");
    // Mixed sizes: each its own, all by one factor, within the share.
    let m = mixed();
    let r = m.rasters(0..4, 3., 2., 16 << 20);
    assert!(r.iter().map(Ask::bytes).sum::<u64>() <= 16 << 20);
    assert_eq!(r.iter().map(|a| a.page).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
    // At most RASTERS_MAX at once; a range past the end is cut.
    let many = c.rasters(10..90, 0.05, 1., 64 << 20);
    assert_eq!(many.len(), RASTERS_MAX);
    assert_eq!((many[0].page, many[RASTERS_MAX - 1].page), (10, 10 + RASTERS_MAX - 1));
    assert_eq!(c.rasters(98..120, 1., 1., 64 << 20).len(), 2);
    assert!(c.rasters(120..130, 1., 1., 64 << 20).is_empty());
    // Rounded up across, the first try can be over: it tries again,
    // smaller (a sliver and a narrow page, 62 px tall at first: 2,232 B).
    let narrow = col(&[(1., 792.), (100., 792.)]);
    let r = narrow.rasters(0..2, 1., 1., 2030);
    assert_eq!(r.iter().map(|a| (a.box_w, a.box_h)).collect::<Vec<_>>(), vec![(1, 56), (8, 56)]);
    assert!(r.iter().map(Ask::bytes).sum::<u64>() <= 2030);
}

/// R204-01: whatever the share, a plan never passes it. Under a pixel each,
/// the first pages a pixel each pays for; none asked, none planned.
#[test]
fn a_plan_never_passes_its_share() {
    let c = col(&[(612., 792.); 100]);
    for n in [1usize, 4, RASTERS_MAX] {
        let min = ASK_MIN * n as u64;
        for share in [0, 1, ASK_MIN - 1, ASK_MIN, ASK_MIN + 1, min - 1, min, min + 3, 5 * min, 64 << 20] {
            let r = c.rasters(0..n, 4., 2., share);
            let total: u64 = r.iter().map(Ask::bytes).sum();
            assert!(total <= share, "{n} in {share}: {total}");
            assert_eq!(r.iter().map(|a| a.page).collect::<Vec<_>>(), (0..r.len()).collect::<Vec<_>>(), "{n} in {share}: the first");
            assert_eq!(r.len(), n.min((share / ASK_MIN) as usize), "{n} in {share}");
            if share < min {
                assert!(r.iter().all(|a| a.bytes() == ASK_MIN), "{n} in {share}: a pixel each");
            }
        }
    }
    assert!(c.rasters(0..4, 1., 1., 0).is_empty(), "no share: no plan");
    assert!(c.rasters(3..3, 1., 1., 64 << 20).is_empty(), "none asked");
    assert!(c.rasters(200..300, 1., 1., 64 << 20).is_empty(), "none there");
    // Any share, at any scale: within it, the first pages, as many as a
    // pixel each pays for, each one the helper takes.
    let m = mixed();
    for share in (0..80).chain([100, 1000, 4095, 65_536, 1 << 20, 16 << 20, 64 << 20]) {
        for s in [0.1, 1., 4., 16.] {
            let r = m.rasters(0..4, s, 2., share);
            assert!(r.iter().map(Ask::bytes).sum::<u64>() <= share, "{s} in {share}: {r:?}");
            assert_eq!(r.iter().map(|a| a.page).collect::<Vec<_>>(), (0..4usize.min((share / ASK_MIN) as usize)).collect::<Vec<_>>());
            assert!(r.iter().all(|&a| takes(a)), "{r:?}");
        }
    }
}

/// The column point under viewport point `q` as `f` draws it.
fn under(f: Frame, q: (f32, f32)) -> (f64, f64) {
    (f.corner.0 + f64::from(q.0) / f.per_pt, f.corner.1 + f64::from(q.1) / f.per_pt)
}

fn near2(a: (f64, f64), b: (f64, f64)) -> bool {
    near64(a.0, b.0) && near64(a.1, b.1)
}

/// P3b-1c-2, Shady #204's boundary: a zoom about a point keeps the column
/// point under it, in f64: to a scale, a step (stopping at Fit and 100%),
/// a scale times `k`, Fit ↔ 100%; and where the bounds don't let it, it's
/// held in them.
#[test]
fn a_zoom_keeps_the_point_under_the_cursor() {
    let c = mixed();
    let port = (800., 600.);
    let at = c.opened(port);
    let room = c.room(port);
    let q = (300., 250.);
    let p = under(c.frame(port, at), q);
    let two = c.zoom_to(port, at, Some(2.), q);
    assert_eq!(two.scale, Some(2.));
    assert!(near2(under(c.frame(port, two), q), p), "kept at 200%");
    assert_eq!(c.scale(port, two), 2.);
    // Held in range: past the most, the most.
    assert_eq!(c.zoom_to(port, at, Some(100.), q).scale, Some(zoom::MAX));
    assert_eq!(c.zoom_to(port, at, Some(0.), q).scale, Some(room.floor()));
    // A step from Fit, and back: Fit stops it.
    let s = c.step(port, at, 1., q);
    assert_eq!(s.scale, room.stepped(room.fit, 1.));
    assert!(s.scale.is_some_and(|x| x > room.fit) && near2(under(c.frame(port, s), q), p));
    assert_eq!(c.step(port, s, -2., q).scale, None, "out past Fit: Fit");
    assert_eq!(c.step(port, Spot { scale: Some(0.9), ..s }, 1., q).scale, Some(1.), "100% on the way");
    // A pad's scale: no stop.
    let k = c.scaled(port, two, 1.1, q);
    assert_eq!(k.scale, Some(2. * 1.1));
    assert!(near2(under(c.frame(port, k), q), p));
    // Fit ↔ 100%, about the point.
    let hundred = c.toggle(port, at, q);
    assert_eq!(hundred.scale, Some(1.));
    assert!(near2(under(c.frame(port, hundred), q), p));
    let fit = c.toggle(port, two, q);
    assert_eq!(fit.scale, None);
    assert!(near64(under(c.frame(port, fit), q).1, p.1), "down, kept (Fit scrolls)");
    // At the top, out about a point low in the viewport: held in bounds,
    // the column's top at the viewport's top.
    let out = c.zoom_to(port, two, Some(1.), (400., 590.));
    assert!(near64(c.frame(port, out).corner.1, 0.), "held at the top");
}

/// The boundary at its extreme: the longest column the parent takes, at
/// 16× near its end, zoomed about a point keeps it to f64's, never f32's
/// (an f32 there is 8 points off).
#[test]
fn a_zoom_at_the_end_of_the_longest_column_keeps_its_point() {
    let c = col(&vec![(PAGE_PT_MAX, PAGE_PT_MAX); PAGES_MAX as usize]);
    let port = (1000., 800.);
    let end = c.size().1 - 2000.;
    let at = Spot { scale: Some(zoom::MAX), centre: (c.size().0 / 2., end) };
    let q = (123., 456.);
    let p = under(c.frame(port, at), q);
    assert!(f64::from(p.1 as f32) != p.1, "a point f32 can't carry");
    for to in [Some(8.), Some(15.75), Some(zoom::MAX)] {
        let z = c.zoom_to(port, at, to, q);
        assert!(near2(under(c.frame(port, z), q), p), "{to:?}");
    }
}

/// P3b-1c-2: a frame draws the pages in view, at most [`DRAWN_MAX`] one by
/// one; the rest of those in view are one strip.
#[test]
fn a_frame_draws_at_most_drawn_max_pages_one_by_one() {
    let slivers = col(&vec![(612., 1.); 400]);
    let port = (800., 2400.);
    let f = slivers.frame(port, slivers.opened(port));
    let v = slivers.visible(f, port);
    assert!(v.len() > DRAWN_MAX);
    assert_eq!(slivers.drawn(f, port), (0..DRAWN_MAX, Some(DRAWN_MAX..v.end)));
    // Down the column: from the first in view.
    let down = slivers.pan(port, slivers.opened(port), (0., -3000.));
    let f = slivers.frame(port, down);
    let v = slivers.visible(f, port);
    assert!(v.start > 0);
    assert_eq!(slivers.drawn(f, port), (v.start..v.start + DRAWN_MAX, Some(v.start + DRAWN_MAX..v.end)));
    // Fewer in view: all, no strip; exactly DRAWN_MAX: no strip either.
    let c = mixed();
    let f = c.frame((800., 600.), c.opened((800., 600.)));
    assert_eq!(c.drawn(f, (800., 600.)), (c.visible(f, (800., 600.)), None));
    let exact = col(&vec![(612., 1.); DRAWN_MAX]);
    let f = exact.frame(port, exact.opened(port));
    assert_eq!(exact.visible(f, port), 0..DRAWN_MAX);
    assert_eq!(exact.drawn(f, port), (0..DRAWN_MAX, None));
}
