//! The PDF viewer's pages as numbers (file-viewer p3-pdf-spike.md §9, P3b):
//! a document's page column from its Doc reply's sizes, where it is drawn
//! through the shared [`crate::zoom`], the pages a frame draws, page N of
//! M, and the rasters to ask the helper for, within the viewers' bytes
//! ([`crate::images::VIEWER_BYTES`]). The viewer draws it and takes its
//! input (P3b-1b); this is numbers alone, like `zoom`.
//!
//! - **The column.** Pages one under another, each centred across it, a
//!   [`GAP`] between them and around them. Its unit is the page px: a point
//!   at [`PX_PER_PT`], so 100% is a page's physical size (a `UserUnit` is
//!   ignored, p3-pdf-spike.md §7). It is made once, when the Doc reply
//!   lands, off the UI thread ([`Column::new`], O(pages)); a frame's
//!   questions after that are a binary search and the visible pages
//!   ([`Column::visible`], [`Column::current`]).
//! - **Zoom.** The column is `zoom`'s image: its [`zoom::Room`] places,
//!   pans and steps it. Fit is the column's width ([`Column::room`]), not
//!   the whole document; at Fit it still scrolls ([`placed`], [`pan`]),
//!   and stays Fit as the pane is resized.
//! - **Rasters.** A page is asked for at the size it is drawn at, in device
//!   px, its long side rounded up to a [`BOX_STEP`] (a resize within a step
//!   renders nothing again) and at most [`BOX_MAX`]. The pages drawn
//!   together stay within the viewer's share of the viewers' bytes: past
//!   it, all are asked for smaller, by one factor ([`Column::rasters`]). At
//!   most [`RASTERS_MAX`] pages are asked for at once.
#![cfg_attr(not(test), expect(dead_code, reason = "P3b-1b: the viewer draws it"))]

use std::ops::Range;

use crate::pdf_proto::{BOX_MAX, SCALE_MAX};
use crate::zoom::{self, Placed, Room, Zoom};

/// Logical px a point at 100% (96 a 72-point inch): a page's physical size.
pub(crate) const PX_PER_PT: f32 = 96. / 72.;
/// Between pages, and above the first and under the last (page px).
pub(crate) const GAP: f32 = 12.;
/// Fit's margin each side of the column (logical px; the image viewer's
/// padding).
pub(crate) const PAD: f32 = 16.;
/// A raster's long side steps (device px).
pub(crate) const BOX_STEP: u32 = 256;
/// The most pages asked for at once: a frame of more draws the rest as
/// placeholders (pages this small are a strip of slivers).
pub(crate) const RASTERS_MAX: usize = 32;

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

/// A document's page column (page px).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Column {
    /// Each page's size, in points (as the helper said them).
    pts: Vec<(f32, f32)>,
    /// Each page's top.
    tops: Vec<f32>,
    /// The widest page.
    width: f32,
    /// Top to bottom, gaps included.
    height: f32,
}

impl Column {
    /// The column of pages `sizes` (points; the Doc reply's, validated
    /// finite and positive by the parent's reader). O(pages): made once,
    /// off the UI thread.
    pub(crate) fn new(sizes: &[(f32, f32)]) -> Column {
        let pts: Vec<(f32, f32)> = sizes.iter().map(|&(w, h)| (w.max(1.), h.max(1.))).collect();
        let mut tops = Vec::with_capacity(pts.len());
        let mut y = GAP;
        let mut width: f32 = 0.;
        for &(w, h) in &pts {
            tops.push(y);
            y += h * PX_PER_PT + GAP;
            width = width.max(w * PX_PER_PT);
        }
        Column { pts, tops, width: width + 2. * GAP, height: y }
    }

    /// Its pages.
    pub(crate) fn pages(&self) -> usize {
        self.pts.len()
    }

    /// Its size (page px), gaps included.
    pub(crate) fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// Page `i`'s place in the column (page px): left, top, width, height.
    pub(crate) fn page(&self, i: usize) -> (f32, f32, f32, f32) {
        let (w, h) = (self.pts[i].0 * PX_PER_PT, self.pts[i].1 * PX_PER_PT);
        ((self.width - w) / 2., self.tops[i], w, h)
    }

    /// The column in viewport `port` (logical px): Fit is its width less
    /// [`PAD`] each side, at most [`zoom::MAX`].
    pub(crate) fn room(&self, port: (f32, f32)) -> Room {
        let fit = ((port.0 - 2. * PAD).max(1.) / self.width.max(1.)).min(zoom::MAX);
        Room { img: (self.width, self.height), port, fit }
    }

    /// The pages any of which is in the viewport, the column drawn at `p`
    /// (none: `0..0`): a binary search each end.
    pub(crate) fn visible(&self, p: Placed, port: (f32, f32)) -> Range<usize> {
        let s = p.scale.max(f32::MIN_POSITIVE);
        let (y0, y1) = (-p.origin.1 / s, (port.1 - p.origin.1) / s);
        let first = self.tops.partition_point(|&t| t < y0).saturating_sub(1);
        let first = if first < self.pages() && self.bottom(first) <= y0 { first + 1 } else { first };
        let last = self.tops.partition_point(|&t| t < y1);
        if first < last { first..last } else { 0..0 }
    }

    /// The page at the viewport's middle line, else the last one above it
    /// (page N of M, from 0): a binary search.
    pub(crate) fn current(&self, p: Placed, port: (f32, f32)) -> usize {
        let y = (port.1 / 2. - p.origin.1) / p.scale.max(f32::MIN_POSITIVE);
        self.tops.partition_point(|&t| t <= y).saturating_sub(1)
    }

    /// Where the column is drawn for page `i`'s top at the viewport's top
    /// (page N typed, a page key), at `z`'s scale.
    pub(crate) fn to_page(&self, room: &Room, z: Zoom, i: usize) -> Zoom {
        let s = room.scale(resolved(room, z));
        let top = self.tops.get(i).map_or(0., |&t| t - GAP);
        Zoom { scale: z.scale, centre: room.clamp(s, (z.centre.0, top + room.port.1 / (2. * s))) }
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
    /// scale `s` on a display of `dpr`, within `share` bytes together: each
    /// as [`Column::ask`] makes it; past `share`, all smaller by one factor,
    /// each long side rounded down to a step (under one, to a pixel).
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
            if total(&smaller) <= share || smaller.iter().all(|a| a.box_w.max(a.box_h) == 1) {
                return smaller;
            }
            k *= 0.9;
        }
    }

    /// Page `i`'s bottom (page px).
    fn bottom(&self, i: usize) -> f32 {
        self.tops[i] + self.pts[i].1 * PX_PER_PT
    }
}

/// `z` as `zoom` places it: Fit (the column's width) is Fit's scale with
/// its own centre, so it scrolls.
pub(crate) fn resolved(room: &Room, z: Zoom) -> Zoom {
    Zoom { scale: Some(z.scale.unwrap_or(room.fit)), centre: z.centre }
}

/// Where `z` draws the column.
pub(crate) fn placed(room: &Room, z: Zoom) -> Placed {
    room.place(resolved(room, z))
}

/// A document opened: at Fit, its top-left corner held in bounds, so its
/// top is at the viewport's top (across, Fit centres it: it is narrower
/// than the pane; a column shorter than the pane is centred down too).
pub(crate) fn opened(room: &Room) -> Zoom {
    Zoom { scale: None, centre: room.clamp(room.fit.max(f32::MIN_POSITIVE), (0., 0.)) }
}

/// `z` moved `d` (logical px: a wheel, a drag), held in bounds; Fit stays
/// Fit.
pub(crate) fn pan(room: &Room, z: Zoom, d: (f32, f32)) -> Zoom {
    let moved = room.pan(resolved(room, z), d);
    Zoom { scale: z.scale.and(moved.scale), centre: moved.centre }
}

/// The readout: `Fit · 63%`, `125%`.
pub(crate) fn zoom_words(room: &Room, z: Zoom) -> String {
    let pct = (room.scale(resolved(room, z)) * 100.).round();
    if z.scale.is_none() { format!("Fit · {pct}%") } else { format!("{pct}%") }
}

/// Page N of M: `Page 3 / 12`.
pub(crate) fn page_words(current: usize, pages: usize) -> String {
    if pages == 0 { "No pages".into() } else { format!("Page {} / {pages}", current.min(pages - 1) + 1) }
}

#[cfg(test)]
#[path = "pdf_view_tests.rs"]
mod tests;
