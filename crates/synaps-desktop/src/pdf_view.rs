//! The PDF viewer's pages as numbers (file-viewer p3-pdf-spike.md §9, P3b):
//! a document's page column from its Doc reply's sizes, where it is drawn,
//! the pages a frame draws, page N of M, and the rasters to ask the helper
//! for, within the viewers' bytes ([`crate::images::VIEWER_BYTES`]). The
//! viewer draws it and takes its input (P3b-1c); this is numbers alone,
//! like `zoom`.
//!
//! - **The column.** Pages one under another, each centred across it, a
//!   [`GAP`] between them and around them, in points: 100% is a page's
//!   physical size ([`PX_PER_PT`]; a `UserUnit` is ignored,
//!   p3-pdf-spike.md §7). Each page keeps the size the parent took
//!   ([`pdf_proto::side_ok`]: any positive side, a sub-point one too); a
//!   size it refuses makes no column ([`Column::new`]). It is made once,
//!   when the Doc reply lands, off the UI thread (O(pages)); a frame's
//!   questions after that are a binary search and the visible pages.
//! - **Where it is drawn: f64.** The parent takes 10,000 pages of up to
//!   14,400 pt: a column of up to 144,090,009 pt, under 2^28. Its tops, the
//!   point at the viewport's middle ([`Spot`]) and the viewport's corner
//!   ([`Frame`]) are f64: a page's top is exact while every height above
//!   it is a multiple of 2^-25 pt (every f32 of 0.25 pt and up is), else
//!   off by at most 2^-26 pt a page above it; a 1 px pan at 16× (3/64 pt)
//!   moves it at the end of the longest. A page's bottom is never its top plus its height
//!   (a sub-point page could end where it starts): it is asked of the page
//!   itself ([`Column::visible`]). What is drawn goes to f32 only relative
//!   to the frame's corner ([`Frame::port`]), small near the viewport.
//! - **Zoom.** `zoom`'s scales, its [`zoom::Room`] (Fit, steps, the
//!   readout): Fit is the column's width ([`Column::room`]), not the whole
//!   document; at Fit it still scrolls ([`Column::pan`]) and stays Fit as
//!   the pane is resized. Its bounds are `zoom`'s rule, in f64
//!   ([`Column::frame`]): `Room`'s f32 image never carries the column.
//! - **Rasters.** A page is asked for at the size it is drawn at, in device
//!   px, its long side rounded up to a [`BOX_STEP`] (a resize within a step
//!   renders nothing again) and at most [`BOX_MAX`]. The pages drawn
//!   together never pass the viewer's share of the viewers' bytes: past
//!   it, all are asked for smaller, by one factor, and where a pixel each
//!   is past it, only the pages it pays for ([`Column::rasters`]). At most
//!   [`RASTERS_MAX`] pages are asked for at once.
//! - **Zoom about a point** ([`Column::zoom_to`]): the column point under
//!   the cursor (or the viewport's middle) stays under it, in f64 from
//!   the frame it was drawn with to the one it will be (Shady #204's
//!   boundary): a step, a pad's scale, a pinch, Fit ↔ 100%.
//! - **Pages drawn**: those in view, at most [`DRAWN_MAX`] one by one, the
//!   rest of them one strip ([`Column::drawn`]): a frame's elements are
//!   bounded, whatever its pages' sizes.

use std::ops::Range;

use crate::pdf_proto::{self, BOX_MAX, PAGES_MAX, SCALE_MAX};
use crate::zoom::{self, Room, Zoom};

/// Logical px a point at 100% (96 a 72-point inch): a page's physical size.
pub(crate) const PX_PER_PT: f32 = 96. / 72.;
/// Between pages, and above the first and under the last (points: 12
/// logical px at 100%).
pub(crate) const GAP: f64 = 9.;
/// Fit's margin each side of the column (logical px; the image viewer's
/// padding).
pub(crate) const PAD: f32 = 16.;
/// A raster's long side steps (device px).
pub(crate) const BOX_STEP: u32 = 256;
/// The most pages asked for at once: a frame of more draws the rest as
/// placeholders (pages this small are a strip of slivers).
pub(crate) const RASTERS_MAX: usize = 32;
/// A raster's least bytes: a pixel, RGBA.
pub(crate) const ASK_MIN: u64 = 4;
/// The most pages a frame draws one by one: past them, the pages in view
/// are one strip.
pub(crate) const DRAWN_MAX: usize = 64;

/// One page's raster to ask for: its page, its scale (device px a point, as
/// the helper takes it) and its box (device px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ask {
    pub page: usize,
    pub scale: f32,
    pub box_w: u16,
    pub box_h: u16,
}

impl Ask {
    /// Its bytes, RGBA.
    pub(crate) fn bytes(&self) -> u64 {
        4 * u64::from(self.box_w) * u64::from(self.box_h)
    }
}

/// Where a document rests: its scale (`None`: Fit; else logical px a page
/// px, `zoom`'s) and the column point (points) at the viewport's middle.
/// The column's own [`Zoom`], in f64.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Spot {
    pub scale: Option<f32>,
    pub centre: (f64, f64),
}

/// Where a frame draws the column: the column point (points) at the
/// viewport's top-left, and logical px a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub corner: (f64, f64),
    pub per_pt: f64,
}

impl Frame {
    /// Column point `p` (points) in the viewport (logical px): f32 once
    /// the corner is taken off.
    pub(crate) fn port(&self, p: (f64, f64)) -> (f32, f32) {
        (((p.0 - self.corner.0) * self.per_pt) as f32, ((p.1 - self.corner.1) * self.per_pt) as f32)
    }
}

/// Logical px a point at scale `s` (logical px a page px).
fn per_pt(s: f32) -> f64 {
    f64::from(s) * 4. / 3.
}

/// One axis's centre at `per_pt`, `zoom`'s rule: the column (`len`
/// points) covers the viewport (`port` logical px) if it is bigger, else
/// is centred. (Not `clamp`: rounding at the edge can't panic it.)
fn axis(c: f64, per_pt: f64, len: f64, port: f32) -> f64 {
    let half = f64::from(port) / (2. * per_pt);
    if len * per_pt <= f64::from(port) { len / 2. } else { c.min(len - half).max(half) }
}

/// A document's page column (points).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Column {
    /// Each page's size, as the helper said them.
    pts: Vec<(f32, f32)>,
    /// Each page's top.
    tops: Vec<f64>,
    /// The widest page and a gap each side.
    width: f64,
    /// Top to bottom, gaps included.
    height: f64,
}

impl Column {
    /// The column of pages `sizes` (points, the Doc reply's). `None` if
    /// the parent's reader would refuse them: past [`PAGES_MAX`] pages, or
    /// a side it doesn't take ([`pdf_proto::side_ok`]). None is made up.
    /// O(pages): made once, off the UI thread.
    pub(crate) fn new(sizes: &[(f32, f32)]) -> Option<Column> {
        if sizes.len() > PAGES_MAX as usize || !sizes.iter().all(|&(w, h)| pdf_proto::side_ok(w) && pdf_proto::side_ok(h)) {
            return None;
        }
        let mut tops = Vec::with_capacity(sizes.len());
        let mut y = GAP;
        let mut width: f32 = 0.;
        for &(w, h) in sizes {
            tops.push(y);
            y += f64::from(h) + GAP;
            width = width.max(w);
        }
        Some(Column { pts: sizes.to_vec(), tops, width: f64::from(width) + 2. * GAP, height: y })
    }

    /// Its pages.
    pub(crate) fn pages(&self) -> usize {
        self.pts.len()
    }

    /// Its size (points), gaps included.
    pub(crate) fn size(&self) -> (f64, f64) {
        (self.width, self.height)
    }

    /// Page `i`'s place in the column (points): left, top, width, height.
    pub(crate) fn page(&self, i: usize) -> (f64, f64, f64, f64) {
        let (w, h) = (f64::from(self.pts[i].0), f64::from(self.pts[i].1));
        ((self.width - w) / 2., self.tops[i], w, h)
    }

    /// Its scales in viewport `port` (logical px): Fit is its width less
    /// [`PAD`] each side, at most [`zoom::MAX`]. For its scales alone (Fit,
    /// steps, the readout): where it is drawn is [`Column::frame`]'s.
    pub(crate) fn room(&self, port: (f32, f32)) -> Room {
        let (w, h) = ((self.width as f32) * PX_PER_PT, (self.height as f32) * PX_PER_PT);
        Room { img: (w, h), port, fit: ((port.0 - 2. * PAD).max(1.) / w).min(zoom::MAX) }
    }

    /// `at`'s scale here (Fit's at Fit, held in range): logical px a page
    /// px, `zoom`'s.
    pub(crate) fn scale(&self, port: (f32, f32), at: Spot) -> f32 {
        self.room(port).scale(Zoom { scale: at.scale, centre: (0., 0.) })
    }

    /// `at`'s scale here, logical px a point.
    fn per_pt(&self, port: (f32, f32), at: Spot) -> f64 {
        per_pt(self.scale(port, at))
    }

    /// The centre `c` at `per_pt` held in bounds, `zoom`'s rule.
    fn clamp(&self, port: (f32, f32), per_pt: f64, c: (f64, f64)) -> (f64, f64) {
        (axis(c.0, per_pt, self.width, port.0), axis(c.1, per_pt, self.height, port.1))
    }

    /// Where `at` draws the column in viewport `port`, held in bounds; Fit
    /// with its own centre, so it scrolls.
    pub(crate) fn frame(&self, port: (f32, f32), at: Spot) -> Frame {
        let s = self.per_pt(port, at);
        let c = self.clamp(port, s, at.centre);
        Frame { corner: (c.0 - f64::from(port.0) / (2. * s), c.1 - f64::from(port.1) / (2. * s)), per_pt: s }
    }

    /// A document opened in `port`: at Fit, its top-left corner held in
    /// bounds, so its top is at the viewport's top (across, Fit centres
    /// it: it is narrower than the pane; a column shorter than the pane is
    /// centred down too).
    pub(crate) fn opened(&self, port: (f32, f32)) -> Spot {
        Spot { scale: None, centre: self.clamp(port, self.per_pt(port, Spot::default()), (0., 0.)) }
    }

    /// `at` moved `d` (logical px: a wheel, a drag), held in bounds; Fit
    /// stays Fit.
    pub(crate) fn pan(&self, port: (f32, f32), at: Spot, d: (f32, f32)) -> Spot {
        let room = self.room(port);
        let scale = at.scale.map(|s| s.clamp(room.floor(), zoom::MAX));
        let s = self.per_pt(port, at);
        let c = self.clamp(port, s, at.centre);
        Spot { scale, centre: self.clamp(port, s, (c.0 - f64::from(d.0) / s, c.1 - f64::from(d.1) / s)) }
    }

    /// `at` at scale `to` (`None`: Fit; else held in range), the column
    /// point drawn under viewport point `q` (logical px) now kept under it,
    /// as far as the bounds let it. f64 from the frame `at` draws to the
    /// one it will (Shady #204): never through `Room`'s f32 placement.
    pub(crate) fn zoom_to(&self, port: (f32, f32), at: Spot, to: Option<f32>, q: (f32, f32)) -> Spot {
        let f = self.frame(port, at);
        let (qx, qy) = (f64::from(q.0), f64::from(q.1));
        let p = (f.corner.0 + qx / f.per_pt, f.corner.1 + qy / f.per_pt);
        let room = self.room(port);
        let scale = to.map(|s| s.clamp(room.floor(), zoom::MAX));
        let s = self.per_pt(port, Spot { scale, centre: (0., 0.) });
        let c = (p.0 - (qx - f64::from(port.0) / 2.) / s, p.1 - (qy - f64::from(port.1) / 2.) / s);
        let _ = c;
        // RED: the centre kept, not the point under `q`.
        Spot { scale, centre: self.clamp(port, s, at.centre) }
    }

    /// `n` notches ([`Room::stepped`]: stopping at Fit and 100% on the
    /// way) about viewport point `q`.
    pub(crate) fn step(&self, port: (f32, f32), at: Spot, n: f32, q: (f32, f32)) -> Spot {
        self.zoom_to(port, at, self.room(port).stepped(self.scale(port, at), n), q)
    }

    /// Fit ↔ 100% about viewport point `q` (a double-click, the readout).
    pub(crate) fn toggle(&self, port: (f32, f32), at: Spot, q: (f32, f32)) -> Spot {
        self.zoom_to(port, at, at.scale.is_none().then_some(1.), q)
    }

    /// `at`'s scale times `k` about viewport point `q` (a pad's scale: no
    /// stop at Fit or 100%).
    pub(crate) fn scaled(&self, port: (f32, f32), at: Spot, k: f32, q: (f32, f32)) -> Spot {
        self.zoom_to(port, at, Some(self.scale(port, at) * k), q)
    }

    /// `at` with page `i`'s top at the viewport's top (page N typed, a page
    /// key), held in bounds (none: the column's top).
    pub(crate) fn to_page(&self, port: (f32, f32), at: Spot, i: usize) -> Spot {
        let s = self.per_pt(port, at);
        let top = self.tops.get(i).map_or(0., |&t| t - GAP);
        Spot { scale: at.scale, centre: self.clamp(port, s, (at.centre.0, top + f64::from(port.1) / (2. * s))) }
    }

    /// The pages any of which is in viewport `port` as `f` draws it (none:
    /// `0..0`): a binary search each end. Page `i` is in it if its top is
    /// above the viewport's bottom and the viewport's top is less than its
    /// height under its top: asked of the page, its bottom never summed.
    pub(crate) fn visible(&self, f: Frame, port: (f32, f32)) -> Range<usize> {
        let (y0, y1) = (f.corner.1, f.corner.1 + f64::from(port.1) / f.per_pt);
        let first = self.tops.partition_point(|&t| t < y0).saturating_sub(1);
        let first = if first < self.pages() && y0 - self.tops[first] >= f64::from(self.pts[first].1) { first + 1 } else { first };
        let last = self.tops.partition_point(|&t| t < y1);
        if first < last { first..last } else { 0..0 }
    }

    /// The pages `f` draws in `port` one by one: those in view
    /// ([`Column::visible`]), at most [`DRAWN_MAX`]; and the rest of those
    /// in view, drawn as one strip (none: none).
    pub(crate) fn drawn(&self, f: Frame, port: (f32, f32)) -> (Range<usize>, Option<Range<usize>>) {
        let v = self.visible(f, port);
        // RED: every page in view, one by one.
        let _ = DRAWN_MAX;
        (v, None)
    }

    /// The page at the viewport's middle line, else the last one above it
    /// (page N of M, from 0): a binary search.
    pub(crate) fn current(&self, f: Frame, port: (f32, f32)) -> usize {
        let y = f.corner.1 + f64::from(port.1) / (2. * f.per_pt);
        self.tops.partition_point(|&t| t <= y).saturating_sub(1)
    }

    /// Page `i` asked for drawn at scale `s` (logical px a page px) on a
    /// display of `dpr` device px a logical px.
    pub(crate) fn ask(&self, i: usize, s: f32, dpr: f32) -> Ask {
        let long_pt = self.pts[i].0.max(self.pts[i].1);
        let long = long_pt * PX_PER_PT * s * dpr;
        let stepped = ((long / BOX_STEP as f32).ceil().max(1.) as u32 * BOX_STEP).min(u32::from(BOX_MAX));
        self.ask_long(i, stepped as f32)
    }

    /// Page `i` asked for with its long side `long` device px (at most
    /// [`BOX_MAX`], and at most [`SCALE_MAX`] a point).
    fn ask_long(&self, i: usize, long: f32) -> Ask {
        let (w, h) = self.pts[i];
        let scale = (long.min(f32::from(BOX_MAX)) / w.max(h)).min(SCALE_MAX);
        let side = |x: f32| ((x * scale - 1e-3).ceil() as u32).clamp(1, u32::from(BOX_MAX)) as u16;
        Ask { page: i, scale, box_w: side(w), box_h: side(h) }
    }

    /// The rasters for `pages` (the first [`RASTERS_MAX`] of them) drawn at
    /// scale `s` on a display of `dpr`, together at most `share` bytes,
    /// whatever `share` is: each as [`Column::ask`] makes it; past `share`,
    /// all smaller by one factor, each long side rounded down to a step
    /// (under one, to a pixel). Where a pixel each is past it, the first
    /// pages a pixel each pays for (the rest stay placeholders; none: no
    /// plan).
    pub(crate) fn rasters(&self, pages: Range<usize>, s: f32, dpr: f32, share: u64) -> Vec<Ask> {
        let pages = pages.start.min(self.pages())..pages.end.min(self.pages());
        let pages = pages.start..pages.end.min(pages.start + RASTERS_MAX);
        let asks: Vec<Ask> = pages.clone().map(|i| self.ask(i, s, dpr)).collect();
        let total = |a: &[Ask]| a.iter().map(Ask::bytes).sum::<u64>();
        let all = total(&asks);
        if all <= share {
            return asks;
        }
        let mut k = (share as f64 / all as f64).sqrt() as f32;
        loop {
            let smaller: Vec<Ask> = asks
                .iter()
                .map(|a| {
                    let long = f32::from(a.box_w.max(a.box_h)) * k;
                    let long =
                        if long >= BOX_STEP as f32 { (long / BOX_STEP as f32).floor() * BOX_STEP as f32 } else { long.floor().max(1.) };
                    self.ask_long(a.page, long)
                })
                .collect();
            if total(&smaller) <= share {
                return smaller;
            }
            if smaller.iter().all(|a| a.bytes() == ASK_MIN) {
                return smaller.into_iter().take((share / ASK_MIN) as usize).collect();
            }
            k *= 0.9;
        }
    }
}

/// The readout: `Fit · 63%`, `125%`.
pub(crate) fn zoom_words(room: &Room, at: Spot) -> String {
    room.words(Zoom { scale: at.scale, centre: (0., 0.) })
}

/// Page N of M: `Page 3 / 12`.
pub(crate) fn page_words(current: usize, pages: usize) -> String {
    if pages == 0 { "No pages".into() } else { format!("Page {} / {pages}", current.min(pages - 1) + 1) }
}

#[cfg(test)]
#[path = "pdf_view_tests.rs"]
mod tests;
