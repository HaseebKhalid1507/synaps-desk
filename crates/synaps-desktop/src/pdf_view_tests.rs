use super::*;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// Near, for a sum over tens of thousands of px (f32: a few thousandths).
fn about(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

/// Letter, A4 landscape, a receipt (80 mm × 600 mm), a business card.
fn mixed() -> Column {
    Column::new(&[(612., 792.), (842., 595.), (226.8, 1700.8), (252., 144.)])
}

/// The pages any of which is in column rows `y0..y1`, one by one.
fn seen(c: &Column, y0: f32, y1: f32) -> Range<usize> {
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

#[test]
fn the_column_stacks_its_pages_centred_with_gaps() {
    let c = mixed();
    assert_eq!(c.pages(), 4);
    let px = |pt: f32| pt * PX_PER_PT;
    assert!(near(px(72.), 96.), "an inch is 96 logical px at 100%");
    let widest = px(842.);
    assert!(near(c.size().0, widest + 2. * GAP));
    assert!(near(c.size().1, px(792. + 595. + 1700.8 + 144.) + 5. * GAP));
    let (x, y, w, h) = c.page(0);
    assert!(near(x, (widest - px(612.)) / 2. + GAP) && near(y, GAP) && near(w, px(612.)) && near(h, px(792.)), "{:?}", c.page(0));
    let (x, y, w, _) = c.page(1);
    assert!(near(x, GAP) && near(y, GAP + px(792.) + GAP) && near(w, widest), "the widest fills it: {:?}", c.page(1));
    let (_, y3, _, h3) = c.page(3);
    assert!(near(y3 + h3 + GAP, c.size().1), "a gap under the last");
    // A page the parent let through at no size still has one.
    let z = Column::new(&[(0., 0.)]);
    assert!(near(z.page(0).2, PX_PER_PT) && near(z.page(0).3, PX_PER_PT));
    let none = Column::new(&[]);
    assert_eq!((none.pages(), none.size()), (0, (2. * GAP, GAP)));
    assert_eq!(none.visible(Placed { origin: (0., 0.), scale: 1. }, (800., 600.)), 0..0);
    assert_eq!(page_words(0, 0), "No pages");
}

#[test]
fn fit_is_the_width_and_a_document_opens_at_its_top() {
    let c = mixed();
    let room = c.room((1000., 700.));
    assert!(near(room.fit, (1000. - 2. * PAD) / c.size().0), "{}", room.fit);
    assert_eq!(room.img, c.size());
    // Its height doesn't change Fit: a long document isn't shrunk to fit.
    let long = Column::new(&[(612., 792.); 500]);
    assert!(near(long.room((1000., 700.)).fit, (1000. - 2. * PAD) / long.size().0));
    // A narrow page in a wide pane: scaled up, at most zoom's top.
    let sliver = Column::new(&[(1., 1.)]);
    assert_eq!(sliver.room((4000., 700.)).fit, zoom::MAX);
    let z = opened(&room);
    assert_eq!(z.scale, None, "at Fit");
    let p = placed(&room, z);
    assert!(near(p.scale, room.fit));
    assert!(near(p.origin.1, 0.), "its top at the viewport's: {p:?}");
    assert!(near(p.origin.0, PAD), "centred across, a margin each side: {p:?}");
    assert_eq!(c.current(p, room.port), 0);
    assert_eq!(page_words(c.current(p, room.port), c.pages()), "Page 1 / 4");
    assert_eq!(zoom_words(&room, z), format!("Fit · {}%", (room.fit * 100.).round()));
    assert_eq!(zoom_words(&room, Zoom { scale: Some(1.25), centre: (0., 0.) }), "125%");
    // Narrow pages in a wide pane, Fit well past 2×: still its top at the
    // viewport's top.
    let narrow = Column::new(&[(100., 792.); 3]);
    let r = narrow.room((1600., 500.));
    assert!(r.fit > 4., "{}", r.fit);
    let p = placed(&r, opened(&r));
    assert!(near(p.origin.1, 0.) && near(p.origin.0, PAD), "{p:?}");
    // Shorter than its pane: centred down too.
    let one = Column::new(&[(612., 792.)]);
    let r = one.room((1000., 4000.));
    let p = placed(&r, opened(&r));
    assert!(near(p.origin.1, (4000. - one.size().1 * r.fit) / 2.), "{p:?}");
}

#[test]
fn fit_scrolls_and_stays_fit_as_the_pane_changes() {
    let c = Column::new(&[(612., 792.); 20]);
    let room = c.room((900., 600.));
    let z = opened(&room);
    let down = pan(&room, z, (0., -500.));
    assert_eq!(down.scale, None, "a scroll at Fit stays Fit");
    let (was, now) = (placed(&room, z), placed(&room, down));
    assert!(near(now.origin.1, was.origin.1 - 500.) && near(now.origin.0, was.origin.0), "{was:?} → {now:?}");
    // Held in bounds: past the end, its bottom at the viewport's.
    let end = pan(&room, z, (0., -1e9));
    let p = placed(&room, end);
    assert!(about(p.origin.1 + c.size().1 * p.scale, 600.), "{p:?}");
    assert_eq!(c.current(p, room.port), 19);
    assert_eq!(pan(&room, z, (0., 1e9)), z, "already at the top");
    // Across, at Fit, it doesn't move: it is narrower than the pane.
    assert!(near(placed(&room, pan(&room, down, (300., 0.))).origin.0, now.origin.0));
    // The pane wider: still Fit, at the new width's scale.
    let wide = c.room((1500., 600.));
    assert!(near(placed(&wide, down).scale, wide.fit) && wide.fit > room.fit);
    // A scale: it pans across once it is wider than the pane.
    let zoomed = Zoom { scale: Some(3.), centre: down.centre };
    let moved = pan(&room, zoomed, (-100., 0.));
    assert_eq!(moved.scale, Some(3.));
    assert!(near(placed(&room, moved).origin.0, placed(&room, zoomed).origin.0 - 100.));
}

#[test]
fn the_visible_pages_are_found_at_each_end() {
    let c = mixed();
    let port = (800., 600.);
    for s in [0.05, 0.2, 0.5, 1., 2.5] {
        let mut y = -800.;
        while y < c.size().1 * s + 800. {
            let p = Placed { origin: (0., -y), scale: s };
            let want = seen(&c, y / s, (y + port.1) / s);
            assert_eq!(c.visible(p, port), want, "at {s}, {y}");
            y += 7.3;
        }
    }
    // Exactly at an edge: a page whose bottom is the viewport's top, or
    // whose top is its bottom, isn't drawn.
    let (_, t1, _, _) = c.page(1);
    let (_, t0, _, h0) = c.page(0);
    let at = |y0: f32, h: f32| c.visible(Placed { origin: (0., -y0), scale: 1. }, (800., h));
    assert_eq!(at(t0 + h0, GAP), 0..0, "the gap between the first two alone");
    assert_eq!(at(t0 + h0, GAP + 0.5), 1..2);
    assert_eq!(at(t0 + h0 - 0.5, GAP), 0..1);
    assert_eq!(at(0., t0), 0..0, "the gap above the first");
    assert_eq!(at(t1 - 10., 10.), 0..0);
    assert_eq!(at(c.size().1, 300.), 0..0, "past the end");
}

#[test]
fn ten_thousand_pages_agree_with_one_by_one() {
    // Mixed sizes, the parent's page cap.
    let sizes: Vec<(f32, f32)> = (0..10_000).map(|i| (200. + (i * 37 % 500) as f32, 100. + (i * 53 % 900) as f32)).collect();
    let c = Column::new(&sizes);
    assert_eq!(c.pages(), 10_000);
    let port = (1200., 900.);
    let h = c.size().1;
    for k in 0..200 {
        let s = [0.02, 0.1, 0.7, 3.][k % 4];
        let y = (k as f32 / 200.) * h * s;
        let p = Placed { origin: (0., -y), scale: s };
        assert_eq!(c.visible(p, port), seen(&c, y / s, (y + port.1) / s), "at {s}, {y}");
        // The page at the middle line, else the last above it.
        let mid = (y + port.1 / 2.) / s;
        let want = (0..c.pages()).rev().find(|&i| c.page(i).1 <= mid).unwrap_or(0);
        assert_eq!(c.current(p, port), want, "at {s}, {y}");
    }
}

#[test]
fn page_n_is_the_page_at_the_middle_line() {
    let c = mixed();
    let port = (800., 600.);
    let at = |mid: f32| c.current(Placed { origin: (0., port.1 / 2. - mid), scale: 1. }, port);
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
    let c = Column::new(&[(612., 792.); 30]);
    let room = c.room((900., 600.));
    for z in [opened(&room), Zoom { scale: Some(2.), centre: (100., 100.) }] {
        let to = c.to_page(&room, z, 7);
        assert_eq!(to.scale, z.scale, "the scale stays");
        let p = placed(&room, to);
        let (_, t, _, _) = c.page(7);
        assert!(about(p.origin.1 + (t - GAP) * p.scale, 0.), "{p:?}");
        assert_eq!(c.current(p, room.port), 7);
    }
    // In a pane taller than a page, the last page can't go to the top:
    // the column's end stays at the bottom. (In this one it can: a page is
    // taller than the pane.)
    let tall = c.room((900., 2000.));
    let p = placed(&tall, c.to_page(&tall, opened(&tall), 29));
    assert!(about(p.origin.1 + c.size().1 * p.scale, 2000.), "{p:?}");
    let p = placed(&room, c.to_page(&room, opened(&room), 29));
    assert!(about(p.origin.1 + (c.page(29).1 - GAP) * p.scale, 0.), "{p:?}");
    let none = c.to_page(&room, opened(&room), 99);
    assert!(near(placed(&room, none).origin.1, 0.), "no such page: the top");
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
    let dot = Column::new(&[(1., 1.)]).ask(0, 1., 1.);
    assert_eq!((dot.scale, dot.box_w, dot.box_h), (SCALE_MAX, 64, 64));
    // The helper's own check passes every one.
    for a in [a, l, big, t, dot] {
        let rq = crate::pdf_proto::RenderReq { req: 1, doc: 1, gen_: 1, page: 0, scale: a.scale, box_w: a.box_w, box_h: a.box_h };
        assert!(crate::pdf_proto::render_args_ok(&rq), "{a:?}");
    }
}

#[test]
fn the_pages_drawn_together_stay_within_the_share() {
    let c = Column::new(&[(612., 792.); 100]);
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
    let narrow = Column::new(&[(1., 792.), (100., 792.)]);
    let r = narrow.rasters(0..2, 1., 1., 2030);
    assert_eq!(r.iter().map(|a| (a.box_w, a.box_h)).collect::<Vec<_>>(), vec![(1, 56), (8, 56)]);
    assert!(r.iter().map(Ask::bytes).sum::<u64>() <= 2030);
    // A share too small for a pixel each: a pixel each, no endless loop.
    let r = c.rasters(0..4, 1., 1., 1);
    assert!(r.iter().all(|a| (a.box_w, a.box_h) == (1, 1)), "{r:?}");
}
