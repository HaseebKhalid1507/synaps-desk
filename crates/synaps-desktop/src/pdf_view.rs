//! RED STUB (the tests first): the PDF viewer's pages as numbers (file-viewer p3-pdf-spike.md §9, P3b):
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
    pub(crate) fn new(sizes: &[(f32, f32)]) -> Column {
        let _ = sizes;
        Column::default()
    }

    pub(crate) fn pages(&self) -> usize {
        self.pts.len() + self.tops.len()
    }

    pub(crate) fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    pub(crate) fn page(&self, i: usize) -> (f32, f32, f32, f32) {
        let _ = i;
        (0., 0., 0., 0.)
    }

    pub(crate) fn room(&self, port: (f32, f32)) -> Room {
        Room { img: (1., 1.), port, fit: 1. }
    }

    pub(crate) fn visible(&self, p: Placed, port: (f32, f32)) -> Range<usize> {
        let _ = (p, port);
        0..0
    }

    pub(crate) fn current(&self, p: Placed, port: (f32, f32)) -> usize {
        let _ = (p, port);
        0
    }

    pub(crate) fn to_page(&self, room: &Room, z: Zoom, i: usize) -> Zoom {
        let _ = (room, i);
        z
    }

    pub(crate) fn ask(&self, i: usize, s: f32, dpr: f32) -> Ask {
        let _ = (s, dpr);
        Ask { page: i, scale: 1., box_w: 1, box_h: 1 }
    }

    pub(crate) fn rasters(&self, pages: Range<usize>, s: f32, dpr: f32, share: u64) -> Vec<Ask> {
        let _ = (pages, s, dpr, share);
        Vec::new()
    }
}

pub(crate) fn resolved(room: &Room, z: Zoom) -> Zoom {
    let _ = room;
    z
}

pub(crate) fn placed(room: &Room, z: Zoom) -> Placed {
    room.place(z)
}

pub(crate) fn opened(room: &Room) -> Zoom {
    let _ = room;
    Zoom::FIT
}

pub(crate) fn pan(room: &Room, z: Zoom, d: (f32, f32)) -> Zoom {
    let _ = (room, d);
    z
}

pub(crate) fn zoom_words(room: &Room, z: Zoom) -> String {
    let _ = (room, z, zoom::MAX, BOX_MAX, SCALE_MAX, PX_PER_PT, GAP, PAD);
    String::new()
}

pub(crate) fn page_words(current: usize, pages: usize) -> String {
    let _ = (current, pages);
    String::new()
}

#[cfg(test)]
#[path = "pdf_view_tests.rs"]
mod tests;
