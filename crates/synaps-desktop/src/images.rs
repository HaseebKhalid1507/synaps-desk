//! Images in the transcript (Haseeb 2026-12-04: "when synaps reads an
//! image, it should also show in the desktop"). Desk only: the bytes are
//! already on the wire. The live `ToolResult` is a text preview, but every
//! round's `MessageHistory` has the raw messages, and a `read` of a PNG,
//! JPEG, GIF or WebP is a `tool_result` with an `image` block in them; a
//! pasted or attached image is one in a user message. The transcript keeps
//! them on their rows ([`Item::images`]); this module draws them.
//!
//! - **Rows.** A row's images ([`Slot`]s) are made once per change of the
//!   row ([`slots`]): their header read (format, size), their caption.
//!   Until its round's history lands, a read's own summary says its size
//!   (`Image: <path> (<w>x<h>, …)`): a quiet placeholder that tall holds
//!   its place, and the image fills it in.
//! - **Decoding** is off the UI thread ([`decode`]), and only for an image
//!   drawn (the list draws what is near the viewport): its bytes decoded to
//!   the size it is drawn at, in device pixels ([`Store::box_for`]), never
//!   bigger. At most [`FLIGHT`] at once; one landing draws the frame that
//!   asks for the next. One image is decoded once for every place it is
//!   drawn: the largest place's size serves the smaller ones, and a smaller
//!   place never makes it smaller ([`Store::thumb`]). The viewer decodes
//!   its image at the size its pane shows it (at most [`FULL_EDGE`], and
//!   every viewer on screen together under [`VIEWER_BYTES`]) while it is on
//!   screen, and lets it go when it is not.
//! - **Kept.** Decoded images are kept by their content's hash under a
//!   byte cap ([`THUMB_BYTES`], least recently drawn first; what the last
//!   frame drew stays), and the sources of images drawn this run, by their
//!   hash, under another ([`KEEP_BYTES`]; an image tab's last to go). The
//!   daemon may leave its words in an image's place (retired by history
//!   retention, left out over its limits): the row shows the image this
//!   transcript last saw there if this desk kept it, and only that one
//!   ([`synaps_client::transcript::ImageSource::Gone`]). Else one line,
//!   the reason and its path. A source this client cannot read is one line
//!   too, said as unavailable: never as retired.
//! - **Refused**, safely, as one line: base64 that does not decode, bytes
//!   that are no PNG, JPEG, GIF or WebP (whatever `media_type` says), an
//!   image over [`MAX_SIDE`] a side or [`MAX_PIXELS`] (a WebP's every
//!   frame checked before its decoder sees it: [`webp_frames`]), a `url`
//!   source (its URL as text, never fetched).
//!
//! At rest nothing runs: no timer, no frame. A frame draws a kept image as
//! is (a map lookup); it decodes nothing, and makes no caption.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::transcript::{Gone, ImageSource, Item, ItemKind, READ_IMAGE};

use crate::app::{AppView, mono};
use crate::tabs::ImageTab;
use crate::theme::{Metrics, Palette};
use crate::zoom;

/// An inline image is at most this tall (logical px).
pub(crate) const MAX_H: f32 = 320.;
/// The gap between images of one row (a strip), and above their caption.
pub(crate) const GAP: f32 = 8.;
/// A caption's room under its image: at least this wide.
pub(crate) const CAPTION_MIN_W: f32 = 160.;
/// The decoded images kept, in bytes (BGRA, 4 a pixel). 64 MiB: an image
/// drawn 320 px tall at 2× is at most ~4 MiB (a 1,500 px wide column),
/// typically 1 MiB at 1×. That holds several screens of them (a 2,160 px
/// window draws about six, overdraw included), so scrolling back over
/// what was just seen decodes nothing again, and it is the tab cache's
/// own budget ([`crate::app::TAB_CACHE_BYTES`]). The atlas holds the same
/// on the GPU; both go together.
pub(crate) const THUMB_BYTES: usize = 64 << 20;

/// The most times decodes' boxes are halved each way to fit what a frame
/// draws in [`THUMB_BYTES`] ([`Store::frame`]): at 16, a box is a pixel.
const LEVELS: u32 = 16;

/// `b` halved each way `level` times (a pixel at least).
fn halved(b: (u32, u32), level: u32) -> (u32, u32) {
    ((b.0 >> level).max(1), (b.1 >> level).max(1))
}
/// The viewers' images on screen, all together, in bytes: each viewer
/// decodes at most its share (this over the viewers on screen). 64 MiB:
/// one 4,096 px square, or a 4K pane at a pixel a pixel (33 MiB) with
/// room to spare; split panes share it.
pub(crate) const VIEWER_BYTES: usize = 64 << 20;
/// The sources (base64) of images drawn this run, kept by their hash for
/// when the daemon leaves its words in their place: while their row still
/// has them they cost nothing (the row's own). 32 MiB: at least six of the
/// largest a `read` sends (3.5 MB, 4.7 MB of base64), dozens of usual
/// screenshots. A source over it is never kept. An image tab owns no
/// source: it shows what is kept (its own go last), else one line.
pub(crate) const KEEP_BYTES: usize = 32 << 20;
/// Decodes at once.
pub(crate) const FLIGHT: usize = 2;
/// How long the decodes, and the window ([`crate::motion::Motion::busy_at`]:
/// input, a stream, motion), are idle before the scratch the decodes freed
/// is handed back ([`Trim`]).
pub(crate) const TRIM_IDLE: std::time::Duration = std::time::Duration::from_secs(1);
/// Larger than this, an image is not decoded: a side over it, or more
/// pixels than [`MAX_PIXELS`] (RGBA at 4 bytes a pixel: 160 MB while it
/// is decoded, freed as it is scaled down).
pub(crate) const MAX_SIDE: u32 = 8192;
pub(crate) const MAX_PIXELS: u64 = 40_000_000;
/// The most a decoder may allocate at once.
const MAX_ALLOC: u64 = 256 << 20;
/// The viewer decodes at most this long an edge (device px): a texture
/// every GPU takes, 64 MiB at most.
pub(crate) const FULL_EDGE: u32 = 4096;
/// The viewer's decode box steps (device px, each way): a pane resized
/// within a step decodes nothing again.
pub(crate) const VIEW_STEP: u32 = 256;
/// The most image places, sizes learned and captions a [`Store`] keeps
/// beside its images: past it, it forgets them all and learns again.
const NOTES_MAX: usize = 4096;
/// Inline decodes' width steps (device px): a column resized within a
/// step decodes nothing again.
const STEP: u32 = 128;
/// How much of a source's base64 its header is read from (a JPEG's size
/// can be past its EXIF).
const HEAD_B64: usize = 128 * 1024;

// ── what the bytes are ────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl Format {
    /// What the bytes say they are (never the `media_type`).
    pub(crate) fn sniff(d: &[u8]) -> Option<Self> {
        if d.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Png)
        } else if d.starts_with(&[0xff, 0xd8, 0xff]) {
            Some(Format::Jpeg)
        } else if d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a") {
            Some(Format::Gif)
        } else if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP") {
            Some(Format::Webp)
        } else {
            None
        }
    }

    fn image(self) -> image::ImageFormat {
        match self {
            Format::Png => image::ImageFormat::Png,
            Format::Jpeg => image::ImageFormat::Jpeg,
            Format::Gif => image::ImageFormat::Gif,
            Format::Webp => image::ImageFormat::WebP,
        }
    }
}

/// Why an image is not drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Its base64 does not decode, or its bytes do not.
    Corrupt,
    /// Not a PNG, JPEG, GIF or WebP.
    Unknown,
    /// Over [`MAX_SIDE`] a side or [`MAX_PIXELS`].
    Huge(u32, u32),
}

impl Refusal {
    pub(crate) fn words(self) -> String {
        match self {
            Refusal::Corrupt => "image can't be shown: its data is corrupt".into(),
            Refusal::Unknown => "image can't be shown: not a PNG, JPEG, GIF or WebP".into(),
            Refusal::Huge(w, h) => format!("image too large to show: {w}×{h}"),
        }
    }
}

/// Strict base64 (standard or URL-safe, `=` padding at the end only,
/// whitespace skipped): `None` for anything else.
pub(crate) fn b64(s: &str) -> Option<Vec<u8>> {
    b64_with(s, false)
}

/// [`b64`]; `partial`: a cut source (its head), whose last bits make no
/// byte, decodes too.
fn b64_with(s: &str, partial: bool) -> Option<Vec<u8>> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let (mut acc, mut n, mut pad) = (0u32, 0u32, 0usize);
    for c in s.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            pad += 1;
            continue;
        }
        if pad > 0 {
            return None;
        }
        acc = (acc << 6) | u32::from(val(c)?);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
            acc &= (1 << n) - 1;
        }
    }
    // A lone character (6 bits) is no byte; more than two `=` is no padding.
    ((n < 6 || partial) && pad <= 2).then_some(out)
}

/// Standard base64, padded (the demo's and the bench's images).
pub(crate) fn b64_encode(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// The decoded bytes of `data`'s first `max` base64 characters, strictly.
fn b64_head(data: &str, max: usize) -> Option<Vec<u8>> {
    let mut end = data.len().min(max);
    while !data.is_char_boundary(end) {
        end -= 1;
    }
    b64_with(&data[..end], end < data.len())
}

/// What an image's header says: its format and size, or why it is not
/// drawn (format, size; `None`: no size in its first bytes, the decode
/// will say).
pub(crate) fn head(bytes: &[u8]) -> Result<(Format, Option<(u32, u32)>), Refusal> {
    let f = Format::sniff(bytes).ok_or(Refusal::Unknown)?;
    let dims = crate::contents::dims(bytes);
    match dims {
        Some((0, _) | (_, 0)) => Err(Refusal::Corrupt),
        Some((w, h)) if huge(w, h) => Err(Refusal::Huge(w, h)),
        d => Ok((f, d)),
    }
}

fn huge(w: u32, h: u32) -> bool {
    w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
}

/// What a source's header says: its format, size (if its first bytes say
/// it) and its file's bytes.
pub(crate) type Head = (Format, Option<(u32, u32)>, u64);

/// A source's header, from its base64: what [`head`] says of its first
/// bytes; its file's size.
pub(crate) fn head_b64(data: &str) -> Result<Head, Refusal> {
    let bytes = b64_head(data, HEAD_B64).ok_or(Refusal::Corrupt)?;
    let (f, d) = head(&bytes)?;
    let pad = data.bytes().rev().take(2).filter(|c| *c == b'=').count() as u64;
    Ok((f, d, (data.len() as u64 / 4 * 3).saturating_sub(pad)))
}

/// A WebP's every frame checked before a decoder sees it (Shady #155
/// P1-01): the locked decoder allocates a lossy frame's planes for the
/// size its own bitstream says before it checks that size against the
/// canvas, so a tiny canvas around a 16,383 px frame would allocate
/// ~384 MiB first. Every chunk must lie inside the file; in an extended
/// WebP, every lossy (`VP8 `) or lossless (`VP8L`) bitstream must be
/// exactly the canvas, and in an animation's frame (`ANMF`) exactly that
/// frame, which must lie inside the canvas (an alpha chunk's next chunk,
/// which the decoder reads as lossy whatever it says, must be one). So
/// nothing the decoder reads is bigger than the canvas, which [`head`]
/// capped. A simple WebP's bitstream is its canvas: [`head`] read it. An
/// extended one must have an image (a bitstream, or an animation's frame).
///
/// What it checked is the file as far as its RIFF says it goes: those
/// bytes are what it returns, and all a decoder is given (Shady #155
/// R2-01: the locked decoder looks for chunks up to a VP8X's own length
/// past the RIFF's end, and would read a bitstream there).
pub(crate) fn webp_frames(d: &[u8]) -> Result<&[u8], Refusal> {
    let le24 = |b: &[u8], i: usize| Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, 0]));
    let le32 = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    // A chunk list: each (fourcc, payload), every one inside `b`.
    fn chunks(b: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
        let mut out = Vec::new();
        let mut at = 0usize;
        while at < b.len() {
            let tag: [u8; 4] = b.get(at..at + 4)?.try_into().ok()?;
            let len = u32::from_le_bytes(b.get(at + 4..at + 8)?.try_into().ok()?) as usize;
            let body = b.get(at + 8..(at + 8).checked_add(len)?)?;
            out.push((tag, body));
            at = at + 8 + len + (len & 1);
        }
        Some(out)
    }
    // A bitstream's size: a lossy keyframe's, a lossless one's.
    let lossy = |b: &[u8]| -> Option<(u32, u32)> {
        let keyframe = b.first()? & 1 == 0;
        (keyframe && b.get(3..6)? == [0x9d, 0x01, 0x2a])
            .then(|| {
                Some((
                    u32::from(u16::from_le_bytes([*b.get(6)?, *b.get(7)?]) & 0x3fff),
                    u32::from(u16::from_le_bytes([*b.get(8)?, *b.get(9)?]) & 0x3fff),
                ))
            })
            .flatten()
    };
    let lossless = |b: &[u8]| -> Option<(u32, u32)> {
        let h = le32(b, 1)?;
        (*b.first()? == 0x2f).then_some(((h & 0x3fff) + 1, ((h >> 14) & 0x3fff) + 1))
    };
    let end = le32(d, 4).and_then(|riff| 8usize.checked_add(riff as usize)).map_or(d.len(), |e| e.min(d.len()));
    let file = &d[..end];
    let check = || -> Option<bool> {
        let top = chunks(file.get(12..)?)?;
        let (first, vp8x) = top.first()?;
        if first != b"VP8X" {
            return Some(true);
        }
        if !top[1..].iter().any(|(tag, _)| matches!(tag, b"VP8 " | b"VP8L" | b"ANMF")) {
            return Some(false);
        }
        let canvas = (le24(vp8x, 4)? + 1, le24(vp8x, 7)? + 1);
        for (tag, b) in &top[1..] {
            match tag {
                b"VP8 " if lossy(b)? != canvas => return Some(false),
                b"VP8L" if lossless(b)? != canvas => return Some(false),
                b"ANMF" => {
                    let (x, y) = (le24(b, 0)? * 2, le24(b, 3)? * 2);
                    let frame = (le24(b, 6)? + 1, le24(b, 9)? + 1);
                    if u64::from(x) + u64::from(frame.0) > u64::from(canvas.0) || u64::from(y) + u64::from(frame.1) > u64::from(canvas.1) {
                        return Some(false);
                    }
                    let inner = chunks(b.get(16..)?)?;
                    for (n, (tag, b)) in inner.iter().enumerate() {
                        let after_alpha = n > 0 && &inner[n - 1].0 == b"ALPH";
                        match tag {
                            b"VP8L" if !after_alpha && lossless(b)? != frame => return Some(false),
                            _ if (tag == b"VP8 " || after_alpha) && lossy(b)? != frame => return Some(false),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Some(true)
    };
    match check() {
        Some(true) => Ok(file),
        _ => Err(Refusal::Corrupt),
    }
}

/// An image decoded to be drawn.
pub(crate) struct Decoded {
    pub image: Arc<RenderImage>,
    /// Its size as decoded (device px), its source's, and its bytes.
    pub size: (u32, u32),
    pub source: (u32, u32),
    pub bytes: usize,
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Decoded({}×{} of {}×{}, {} B)", self.size.0, self.size.1, self.source.0, self.source.1, self.bytes)
    }
}

/// Decode `data` (base64) to fit inside `max` (device px; never scaled
/// up), BGRA as GPUI draws it, its first frame (a GIF's, an animated
/// WebP's). Off the UI thread: it can take tens of ms. Its size is checked
/// before its pixels are allocated: [`huge`], and the decoder's buffer
/// under [`MAX_ALLOC`] (a WebP's frames first: [`webp_frames`]).
pub(crate) fn decode(data: &str, max: (u32, u32)) -> Result<Decoded, Refusal> {
    let bytes = b64(data).ok_or(Refusal::Corrupt)?;
    let (f, _) = head(&bytes)?;
    // A WebP's decoder sees only what was checked.
    let file = if f == Format::Webp { webp_frames(&bytes)? } else { &bytes[..] };
    let mut reader = image::ImageReader::with_format(Cursor::new(file), f.image());
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let refusal = |e| match e {
        image::ImageError::Limits(_) => Refusal::Huge(0, 0),
        _ => Refusal::Corrupt,
    };
    let decoder = reader.into_decoder().map_err(refusal)?;
    let (w, h) = image::ImageDecoder::dimensions(&decoder);
    if w == 0 || h == 0 {
        return Err(Refusal::Corrupt);
    }
    if huge(w, h) || image::ImageDecoder::total_bytes(&decoder) > MAX_ALLOC {
        return Err(Refusal::Huge(w, h));
    }
    let img = image::DynamicImage::from_decoder(decoder).map_err(refusal)?;
    drop(bytes);
    let source = (img.width(), img.height());
    let (mw, mh) = (max.0.max(1), max.1.max(1));
    let img = if source.0 > mw || source.1 > mh { img.thumbnail(mw, mh) } else { img };
    let mut rgba = img.into_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let size = rgba.dimensions();
    let bytes = rgba.as_raw().len();
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
    Ok(Decoded { image, size, source, bytes })
}

/// `source` scaled down to fit inside `target`, its aspect kept, never up:
/// the size a decode for `target` comes out at (device px), within a pixel.
pub(crate) fn inside(source: (u32, u32), target: (u32, u32)) -> (u32, u32) {
    let (sw, sh) = (f64::from(source.0.max(1)), f64::from(source.1.max(1)));
    let k = (f64::from(target.0.max(1)) / sw).min(f64::from(target.1.max(1)) / sh).min(1.);
    (((sw * k).round() as u32).max(1), ((sh * k).round() as u32).max(1))
}

/// `(w, h)` drawn inside `max_w` × `max_h` (logical px): its aspect kept,
/// never scaled up ([`fit_scale`]), whole pixels (rounded), at least 1.
#[allow(clippy::all)]
pub(crate) fn fit(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    if let Some(k) = crate::mutant::active() {
        match k {
            2 => return fit_m2(dims, max_w, max_h),
            3 => return fit_m3(dims, max_w, max_h),
            4 => return fit_m4(dims, max_w, max_h),
            5 => return fit_m5(dims, max_w, max_h),
            6 => return fit_m6(dims, max_w, max_h),
            7 => return fit_m7(dims, max_w, max_h),
            8 => return fit_m8(dims, max_w, max_h),
            9 => return fit_m9(dims, max_w, max_h),
            10 => return fit_m10(dims, max_w, max_h),
            11 => return fit_m11(dims, max_w, max_h),
            12 => return fit_m12(dims, max_w, max_h),
            13 => return fit_m13(dims, max_w, max_h),
            14 => return fit_m14(dims, max_w, max_h),
            _ => {}
        }
    }
    let k = fit_scale(dims, max_w, max_h);
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    ((w * k).round().clamp(1., mw), (h * k).round().clamp(1., mh))
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m2(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (0.0, 0.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m3(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (0.0, 1.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m4(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (0.0, -1.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m5(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (1.0, 0.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m6(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (1.0, 1.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m7(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (1.0, -1.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m8(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (-1.0, 0.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m9(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (-1.0, 1.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m10(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    (-1.0, -1.0) /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m11(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    let k = fit_scale(dims, max_w, max_h);
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    ((w + /* ~ changed by cargo-mutants ~ */ k).round().clamp(1., mw), (h * k).round().clamp(1., mh))
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m12(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    let k = fit_scale(dims, max_w, max_h);
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    ((w / /* ~ changed by cargo-mutants ~ */ k).round().clamp(1., mw), (h * k).round().clamp(1., mh))
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m13(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    let k = fit_scale(dims, max_w, max_h);
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    ((w * k).round().clamp(1., mw), (h + /* ~ changed by cargo-mutants ~ */ k).round().clamp(1., mh))
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_m14(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    let k = fit_scale(dims, max_w, max_h);
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    ((w * k).round().clamp(1., mw), (h / /* ~ changed by cargo-mutants ~ */ k).round().clamp(1., mh))
}

/// The scale [`fit`] draws `dims` at inside `max_w` × `max_h`: the least of
/// each way's, at most 1, before its pixels are rounded.
#[allow(clippy::all)]
pub(crate) fn fit_scale(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    if let Some(k) = crate::mutant::active() {
        match k {
            15 => return fit_scale_m15(dims, max_w, max_h),
            16 => return fit_scale_m16(dims, max_w, max_h),
            17 => return fit_scale_m17(dims, max_w, max_h),
            18 => return fit_scale_m18(dims, max_w, max_h),
            19 => return fit_scale_m19(dims, max_w, max_h),
            20 => return fit_scale_m20(dims, max_w, max_h),
            21 => return fit_scale_m21(dims, max_w, max_h),
            _ => {}
        }
    }
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    (mw / w).min(mh / h).min(1.)
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m15(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    0.0 /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m16(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    1.0 /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m17(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    -1.0 /* ~ changed by cargo-mutants ~ */
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m18(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    (mw % /* ~ changed by cargo-mutants ~ */ w).min(mh / h).min(1.)
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m19(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    (mw * /* ~ changed by cargo-mutants ~ */ w).min(mh / h).min(1.)
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m20(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    (mw / w).min(mh % /* ~ changed by cargo-mutants ~ */ h).min(1.)
}

#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
pub(crate) fn fit_scale_m21(dims: (u32, u32), max_w: f32, max_h: f32) -> f32 {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    (mw / w).min(mh * /* ~ changed by cargo-mutants ~ */ h).min(1.)
}

/// A strip's images are at least this tall (logical px): more than fit
/// at it wrap.
pub(crate) const STRIP_MIN_H: f32 = 96.;

/// The sizes a result's images are drawn at: one alone, [`fit`]; more, a
/// strip: one height for all, as tall as the row lets them all be (never
/// over `max_h` or any one's own height), but at least [`STRIP_MIN_H`]
/// (then the strip wraps). One too wide for the row at that height is
/// drawn as wide as the row and as tall as its aspect makes it: never
/// stretched (Shady #155 P3-01).
pub(crate) fn strip(dims: &[(u32, u32)], max_w: f32, max_h: f32) -> Vec<(f32, f32)> {
    if dims.len() <= 1 {
        return dims.iter().map(|d| fit(*d, max_w, max_h)).collect();
    }
    let aspects: Vec<f32> = dims.iter().map(|(w, h)| (*w).max(1) as f32 / (*h).max(1) as f32).collect();
    let room = max_w - GAP * (dims.len() - 1) as f32;
    let own = dims.iter().map(|d| d.1.max(1) as f32).fold(f32::INFINITY, f32::min);
    let h = (room / aspects.iter().sum::<f32>()).floor().min(max_h.floor()).min(own);
    let h = if h < STRIP_MIN_H { STRIP_MIN_H.min(max_h.floor()).min(own) } else { h }.max(1.);
    let mw = max_w.max(1.).floor();
    aspects.iter().map(|a| if a * h > mw { (mw, (mw / a).round().max(1.)) } else { ((a * h).floor().max(1.), h) }).collect()
}

/// `1.4 MB`, `312 KB`, `900 B`.
pub(crate) fn size_words(b: u64) -> String {
    match b {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / f64::from(1 << 20)),
        b if b >= 1 << 10 => format!("{} KB", b.div_ceil(1 << 10)),
        b => format!("{b} B"),
    }
}

// ── a row's images ────────────────────────────────────────────────────

/// One image as its row shows it, made once per change of the row.
#[derive(Clone, Debug)]
pub(crate) struct Slot {
    /// Which image it is ([`synaps_client::transcript::ImageBlock::key`]).
    pub key: Arc<str>,
    pub what: What,
    /// Its size, from its header (or a read's summary while its bytes are
    /// on their way); its file's bytes.
    pub dims: Option<(u32, u32)>,
    pub bytes: Option<u64>,
    /// What it is: a read's path, else `attached`.
    pub name: SharedString,
    /// Its caption ([`Slot::captioned`]), made once, never per frame.
    pub caption: SharedString,
}

/// Where a slot's image is.
#[derive(Clone, Debug)]
pub(crate) enum What {
    /// Here (base64), its header read; `hash`: its content's.
    Data {
        data: Arc<str>,
        hash: u64,
    },
    /// Not in the history ([`ImageSource::Gone`]): drawn from what this
    /// desk kept of the image that was there (`was`), if it did; else one
    /// line, why.
    Gone {
        why: Gone,
        was: Option<u64>,
    },
    /// A read's summary said it; its bytes come with its round's history.
    Coming,
    /// A URL: shown as text, never fetched.
    Url(SharedString),
    Refused(Refusal),
}

impl Slot {
    /// It with its caption made.
    pub(crate) fn captioned(mut self) -> Self {
        self.caption = self.make_caption();
        self
    }

    /// `1280×720 · 312 KB · ~/shots/a.png`: what is known of it.
    fn make_caption(&self) -> SharedString {
        let mut parts: Vec<String> = Vec::with_capacity(3);
        if let Some((w, h)) = self.dims {
            parts.push(format!("{w}×{h}"));
        }
        if let Some(b) = self.bytes {
            parts.push(size_words(b));
        }
        parts.push(self.name.to_string());
        parts.join(" · ").into()
    }

    /// The one line drawn in its place when there is no image to draw
    /// (`kept`: this desk has its source). An image gone says why, as the
    /// daemon's words or the history say it: never more.
    pub(crate) fn line(&self, kept: bool) -> Option<SharedString> {
        match &self.what {
            What::Gone { why, .. } if !kept => Some(format!("{} · {}", gone_words(why), self.name).into()),
            What::Url(u) => Some(format!("image at {u} · not fetched").into()),
            What::Refused(r) => Some(format!("{} · {}", r.words(), self.name).into()),
            _ => None,
        }
    }

    /// Its source's base64 and hash, if it is here.
    pub(crate) fn data(&self) -> Option<(&Arc<str>, u64)> {
        match &self.what {
            What::Data { data, hash } => Some((data, *hash)),
            _ => None,
        }
    }
}

/// Why an image is not in the history, said.
pub(crate) fn gone_words(why: &Gone) -> String {
    match why {
        Gone::Retired => "image omitted by history retention".into(),
        Gone::Unsendable => "image omitted: over the image limits".into(),
        Gone::Missing => "image not in the history".into(),
        Gone::NoData => "image unavailable: its source has no data".into(),
        Gone::Unsupported(kind) => format!("image unavailable: unsupported source “{kind}”"),
    }
}

/// A read's summary (`Image: <path> (<w>x<h>, <mime>, <n> KB)`): its
/// path, size and bytes.
pub(crate) fn summary(result: &str) -> Option<(&str, (u32, u32), u64)> {
    let line = result.strip_prefix(READ_IMAGE)?.lines().next()?;
    let (path, rest) = line.rsplit_once(" (")?;
    let mut parts = rest.strip_suffix(')')?.split(", ");
    let (w, h) = parts.next()?.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    let _mime = parts.next()?;
    let kb: u64 = parts.next()?.strip_suffix(" KB")?.parse().ok()?;
    Some((path, (w, h), kb * 1024))
}

/// A row's images (`path`: a tool row's path as shown, if it has one):
/// its history images; a read that said it read one, before its round's
/// history, the placeholder of that size. `None`: no images. Each is
/// named by its path, else its tool (`screenshot`), else `attached`.
pub(crate) fn slots(item: &Item, path: &str) -> Option<Arc<[Slot]>> {
    let name: SharedString = match item.tool.as_ref() {
        _ if !path.is_empty() => path.to_string().into(),
        Some(t) if item.kind == ItemKind::Tool && !t.name.is_empty() => t.name.clone().into(),
        _ => "attached".into(),
    };
    if let Some(images) = item.images.as_deref() {
        let out: Vec<Slot> = images
            .iter()
            .map(|b| {
                let mut s = Slot {
                    key: b.key.clone(),
                    what: What::Coming,
                    dims: None,
                    bytes: None,
                    name: name.clone(),
                    caption: SharedString::default(),
                };
                match &b.source {
                    ImageSource::Base64 { data, hash, .. } => match head_b64(data) {
                        Ok((_, dims, bytes)) => {
                            (s.dims, s.bytes) = (dims, Some(bytes));
                            s.what = What::Data { data: data.clone(), hash: *hash };
                        }
                        Err(r) => {
                            if let Refusal::Huge(w, h) = r {
                                s.dims = Some((w, h));
                            }
                            s.what = What::Refused(r);
                        }
                    },
                    ImageSource::Url(u) => s.what = What::Url(u.to_string().into()),
                    ImageSource::Gone { why, was } => s.what = What::Gone { why: why.clone(), was: *was },
                }
                s.captioned()
            })
            .collect();
        return Some(out.into());
    }
    let t = item.tool.as_ref().filter(|t| t.name == "read")?;
    let (p, dims, bytes) = summary(&t.result)?;
    let name = if path.is_empty() { p.to_string().into() } else { name };
    let s = Slot {
        key: format!("{}#0", t.tool_id).into(),
        what: What::Coming,
        dims: Some(dims),
        bytes: Some(bytes),
        name,
        caption: SharedString::default(),
    };
    Some(Arc::from([s.captioned()]))
}

// ── the store ─────────────────────────────────────────────────────────

/// A decoded image kept.
struct Pic {
    image: Arc<RenderImage>,
    /// Its size as decoded, and its source's (device px).
    size: (u32, u32),
    source: (u32, u32),
    bytes: usize,
    /// When it was last drawn: a tick, and the frame ([`Store::frame`]).
    used: u64,
    frame: u64,
}

impl Pic {
    fn new(d: Decoded, tick: u64, frame: u64) -> Self {
        Pic { image: d.image, size: d.size, source: d.source, bytes: d.bytes, used: tick, frame }
    }

    /// Whether it draws well in `target` (device px): at least as big as a
    /// decode for `target` would be (one decoded whole always is: a decode
    /// is never bigger than its source).
    fn serves(&self, target: (u32, u32)) -> bool {
        let want = inside(self.source, target);
        self.size.0 + 1 >= want.0 && self.size.1 + 1 >= want.1
    }

    fn area(&self) -> u64 {
        u64::from(self.size.0) * u64::from(self.size.1)
    }
}

/// A source kept, with what its row said of it.
struct Kept {
    data: Arc<str>,
    dims: Option<(u32, u32)>,
    bytes: Option<u64>,
    used: u64,
}

/// A caption's key: its slot's key, its image's hash, its size.
type CaptionKey = (Arc<str>, u64, Option<(u32, u32)>);

/// Tests: a box (device px).
#[cfg(test)]
pub(crate) type Px = (u32, u32);

/// When the scratch the decodes freed is handed back to the system
/// ([`crate::mem::trim`]). glibc keeps it in the arenas of the threads that
/// decoded, each a decode's full-size pixels (the bench's 60 reads: 11 to
/// 15 MiB after 7 decodes). Each decode that ends waits [`TRIM_IDLE`]; the
/// last one's wait, with none in flight, trims once the window too has been
/// quiet for [`TRIM_IDLE`]: no input, no stream landing, no motion asking
/// for frames ([`crate::motion::Motion::busy_at`]; glibc locks each arena
/// as it trims it, the UI thread's too: not under a scroll, a glide or a
/// stream, at any frame rate). Passive frames (a clock's second, a
/// countdown, a caret's blink) never put it off: it comes a wait after the
/// last activity. Nothing trims again before another decode ends.
pub(crate) struct Trim {
    /// Decodes ended.
    ended: u64,
    /// The decode whose wait trimmed last (0: none).
    trimmed: u64,
    /// What trims ([`crate::mem::trim`]; tests count its calls).
    pub(crate) op: Arc<dyn Fn() + Send + Sync>,
}

impl Default for Trim {
    fn default() -> Self {
        Trim { ended: 0, trimmed: 0, op: Arc::new(crate::mem::trim) }
    }
}

/// What a decode's wait comes to ([`Trim::due`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Due {
    /// Trim now.
    Now,
    /// The window was active in the wait: ask again this much later, a
    /// wait after its last activity (still this wait's: deferred, not
    /// spent).
    Later(std::time::Duration),
    /// Not this wait's: another decode ended since or one is in flight
    /// (its own end's wait decides), or this wait trimmed already.
    No,
}

impl Trim {
    /// A decode ended (a refusal too: it freed what it read): the number its
    /// wait goes by.
    pub(crate) fn ended(&mut self) -> u64 {
        self.ended += 1;
        self.ended
    }

    /// Decode `n`'s wait is over, the window quiet (not active) for
    /// `quiet`: trim now? Not if another ended since (its own wait
    /// decides), one is in flight (`flying`: its end will), or this one's
    /// wait trimmed already; later, if the window has not been quiet for
    /// [`TRIM_IDLE`].
    pub(crate) fn due(&mut self, n: u64, flying: bool, quiet: std::time::Duration) -> Due {
        if n != self.ended || flying || self.trimmed >= n {
            return Due::No;
        }
        if quiet < TRIM_IDLE {
            return Due::Later(TRIM_IDLE - quiet);
        }
        self.trimmed = n;
        Due::Now
    }
}

/// What this desk keeps of the images it drew (one per window: [`crate::app::AppView`]).
#[derive(Default)]
pub(crate) struct Store {
    /// Decoded inline images, one per content hash: the largest asked for
    /// serves every smaller place ([`Pic::serves`]).
    thumbs: HashMap<u64, Pic>,
    thumb_bytes: usize,
    /// The viewers' images, by content hash and the box decoded for: only
    /// those a viewer on screen asked for in the last frame.
    full: HashMap<(u64, (u32, u32)), Pic>,
    full_bytes: usize,
    /// What the viewers on screen asked for in the last frame.
    viewing: HashSet<(u64, (u32, u32))>,
    /// The viewers' cap, if not [`VIEWER_BYTES`] (tests: a small one).
    viewer_cap: Option<usize>,
    /// The inline images' cap, if not [`THUMB_BYTES`] (tests: a small one).
    thumb_cap: Option<usize>,
    /// Sources of images drawn, by content hash.
    kept: HashMap<u64, Kept>,
    kept_bytes: usize,
    /// Sizes decodes found that headers did not say (a JPEG's past the
    /// bytes its header is read from), by content hash.
    learned: HashMap<u64, (u32, u32)>,
    /// Captions made for an image shown otherwise than its row says it
    /// (kept for one gone, its size learned), by its key and hash.
    captions: HashMap<CaptionKey, SharedString>,
    /// Those that would not decode.
    failed: HashMap<u64, Refusal>,
    /// Decodes under way (hash, viewer's).
    flight: HashSet<(u64, bool)>,
    tick: u64,
    /// The frame being drawn (one a window draw: [`Store::frame`]).
    frame: u64,
    /// What it draws: each inline image's largest box (device px).
    drawn: HashMap<u64, (u32, u32)>,
    /// How many times each way inline decodes' boxes are halved: the
    /// fewest that fit what the last frame drew in [`THUMB_BYTES`] (Shady
    /// #155 R2-04). 0 but for a window drawing more than the cap holds.
    level: u32,
    /// Let go of: their atlas tiles go next ([`Store::take_gone`]).
    gone: Vec<Arc<RenderImage>>,
    /// Tests: decodes asked.
    pub(crate) asked: u64,
    /// When the decodes' freed scratch goes back.
    pub(crate) trim: Trim,
}

impl Store {
    /// The box an inline image is decoded for: what it is drawn at
    /// (`shown`, logical px) at `scale`, its width a step up.
    pub(crate) fn box_for(shown: (f32, f32), scale: f32) -> (u32, u32) {
        let w = (shown.0 * scale).ceil() as u32;
        let h = (shown.1 * scale).ceil() as u32;
        (w.div_ceil(STEP) * STEP, h.max(1))
    }

    /// The box a viewer decodes for: what it draws (`shown`, logical px)
    /// at `scale`, each way a step up, at most [`FULL_EDGE`], and at most
    /// its share of the viewers' `cap` ([`VIEWER_BYTES`]) with `viewers` on
    /// screen (made smaller, its aspect kept).
    #[cfg(test)]
    pub(crate) fn viewer_box(shown: (f32, f32), scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        Self::viewer_box_of(shown, None, scale, viewers, cap)
    }

    /// [`Store::viewer_box`], each way at most the image's own size too
    /// (`native`, if known) before its share: zoomed past it, the GPU
    /// scales it, and the box stays (no decode again for a scale it can't
    /// show better).
    #[allow(clippy::all)]
    pub(crate) fn viewer_box_of(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        if let Some(k) = crate::mutant::active() {
            match k {
                22 => return Self::viewer_box_of_m22(shown, native, scale, viewers, cap),
                23 => return Self::viewer_box_of_m23(shown, native, scale, viewers, cap),
                24 => return Self::viewer_box_of_m24(shown, native, scale, viewers, cap),
                25 => return Self::viewer_box_of_m25(shown, native, scale, viewers, cap),
                26 => return Self::viewer_box_of_m26(shown, native, scale, viewers, cap),
                27 => return Self::viewer_box_of_m27(shown, native, scale, viewers, cap),
                28 => return Self::viewer_box_of_m28(shown, native, scale, viewers, cap),
                29 => return Self::viewer_box_of_m29(shown, native, scale, viewers, cap),
                30 => return Self::viewer_box_of_m30(shown, native, scale, viewers, cap),
                31 => return Self::viewer_box_of_m31(shown, native, scale, viewers, cap),
                32 => return Self::viewer_box_of_m32(shown, native, scale, viewers, cap),
                33 => return Self::viewer_box_of_m33(shown, native, scale, viewers, cap),
                34 => return Self::viewer_box_of_m34(shown, native, scale, viewers, cap),
                35 => return Self::viewer_box_of_m35(shown, native, scale, viewers, cap),
                _ => {}
            }
        }
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m22(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        (0, 0) /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m23(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        (0, 1) /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m24(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        (1, 0) /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m25(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        (1, 1) /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m26(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| {
            ((v + /* ~ changed by cargo-mutants ~ */ scale).ceil().max(1.) as u32)
                .div_ceil(VIEW_STEP)
                .saturating_mul(VIEW_STEP)
                .min(FULL_EDGE)
        };
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m27(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| {
            ((v / /* ~ changed by cargo-mutants ~ */ scale).ceil().max(1.) as u32)
                .div_ceil(VIEW_STEP)
                .saturating_mul(VIEW_STEP)
                .min(FULL_EDGE)
        };
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m28(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 % /* ~ changed by cargo-mutants ~ */ (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m29(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 * /* ~ changed by cargo-mutants ~ */ (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m30(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap % /* ~ changed by cargo-mutants ~ */ viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m31(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap * /* ~ changed by cargo-mutants ~ */ viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m32(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) + /* ~ changed by cargo-mutants ~ */ 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m33(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) * f64::from(h) / /* ~ changed by cargo-mutants ~ */ 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m34(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) + /* ~ changed by cargo-mutants ~ */ f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_box_of_m35(shown: (f32, f32), native: Option<(u32, u32)>, scale: f32, viewers: usize, cap: usize) -> (u32, u32) {
        let (nw, nh) = native.map_or((u32::MAX, u32::MAX), |n| (n.0.max(1), n.1.max(1)));
        let step = |v: f32| ((v * scale).ceil().max(1.) as u32).div_ceil(VIEW_STEP).saturating_mul(VIEW_STEP).min(FULL_EDGE);
        let (w, h) = (step(shown.0).min(nw), step(shown.1).min(nh));
        if Self::in_share((w, h), viewers, cap) {
            return (w, h);
        }
        let k = ((cap / viewers.max(1)) as f64 / (f64::from(w) / /* ~ changed by cargo-mutants ~ */ f64::from(h) * 4.)).sqrt();
        (((f64::from(w) * k).floor() as u32).max(1), ((f64::from(h) * k).floor() as u32).max(1))
    }

    /// Box `b` (RGBA) is inside a viewer's share of `cap`, `viewers` on
    /// screen.
    #[allow(clippy::all)]
    pub(crate) fn in_share(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        if let Some(k) = crate::mutant::active() {
            match k {
                36 => return Self::in_share_m36(b, viewers, cap),
                37 => return Self::in_share_m37(b, viewers, cap),
                38 => return Self::in_share_m38(b, viewers, cap),
                39 => return Self::in_share_m39(b, viewers, cap),
                40 => return Self::in_share_m40(b, viewers, cap),
                41 => return Self::in_share_m41(b, viewers, cap),
                42 => return Self::in_share_m42(b, viewers, cap),
                43 => return Self::in_share_m43(b, viewers, cap),
                44 => return Self::in_share_m44(b, viewers, cap),
                _ => {}
            }
        }
        f64::from(b.0) * f64::from(b.1) * 4. <= (cap / viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m36(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        true /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m37(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        false /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m38(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) * f64::from(b.1) * 4. > /* ~ changed by cargo-mutants ~ */ (cap / viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m39(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) * f64::from(b.1) + /* ~ changed by cargo-mutants ~ */ 4. <= (cap / viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m40(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) * f64::from(b.1) / /* ~ changed by cargo-mutants ~ */ 4. <= (cap / viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m41(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) + /* ~ changed by cargo-mutants ~ */ f64::from(b.1) * 4. <= (cap / viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m42(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) / /* ~ changed by cargo-mutants ~ */ f64::from(b.1) * 4. <= (cap / viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m43(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) * f64::from(b.1) * 4. <= (cap % /* ~ changed by cargo-mutants ~ */ viewers.max(1)) as f64
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn in_share_m44(b: (u32, u32), viewers: usize, cap: usize) -> bool {
        f64::from(b.0) * f64::from(b.1) * 4. <= (cap * /* ~ changed by cargo-mutants ~ */ viewers.max(1)) as f64
    }

    /// The inline images' cap ([`THUMB_BYTES`]).
    pub(crate) fn thumb_cap(&self) -> usize {
        self.thumb_cap.unwrap_or(THUMB_BYTES)
    }

    /// Tests: the inline images' cap made `cap`.
    #[cfg(test)]
    pub(crate) fn cap_thumbs(&mut self, cap: usize) {
        self.thumb_cap = Some(cap);
    }

    /// The viewers' cap ([`VIEWER_BYTES`]).
    pub(crate) fn viewer_cap(&self) -> usize {
        self.viewer_cap.unwrap_or(VIEWER_BYTES)
    }

    /// Tests: the viewers' cap made `cap` (a small one shows the share
    /// with small images).
    #[cfg(test)]
    pub(crate) fn cap_viewers(&mut self, cap: usize) {
        self.viewer_cap = Some(cap);
    }

    /// A window draw begins: what it draws is drawn in this frame. Before
    /// it, the decodes' level is made the fewest halvings that fit what the
    /// last frame drew in [`THUMB_BYTES`] (fewer only once they fit in half
    /// of it: a level stays while what is drawn stays near its edge), and
    /// what is held is brought under it ([`Store::make_room`]): what the
    /// last frame drew stays unless it is bigger than its place now asks.
    pub(crate) fn frame(&mut self) {
        if !self.drawn.is_empty() {
            while self.level < LEVELS && self.need(self.level) > self.thumb_cap() {
                self.level += 1;
            }
            while self.level > 0 && self.need(self.level - 1) <= self.thumb_cap() / 2 {
                self.level -= 1;
            }
        }
        self.make_room(0, None);
        self.drawn.clear();
        self.frame += 1;
        self.viewing.clear();
    }

    /// The most bytes what this frame drew takes, decoded at `level`: each
    /// image once, for its largest box, a pixel's play each way (a decode
    /// may round up).
    fn need(&self, level: u32) -> usize {
        self.drawn
            .iter()
            .map(|(h, b)| {
                let b = halved(*b, level);
                let source = self.thumbs.get(h).map(|t| t.source).or_else(|| self.learned.get(h).copied());
                let (w, h) = source.map_or(b, |s| inside(s, b));
                (w as usize + 1) * (h as usize + 1) * 4
            })
            .sum()
    }

    /// Whether `t`, image `hash`'s decode, is bigger than its largest place
    /// in this frame asks at this level.
    fn oversized(&self, hash: u64, t: &Pic) -> bool {
        self.drawn.get(&hash).is_some_and(|b| {
            let want = inside(t.source, halved(*b, self.level));
            t.size.0 > want.0 + 1 || t.size.1 > want.1 + 1
        })
    }

    /// Room for `extra` more bytes of decoded inline images under
    /// [`THUMB_BYTES`] (`except`'s aside): the least recently drawn go
    /// first, never what this frame drew; then what it drew bigger than its
    /// place asks (asked again at its size). Whether there is room.
    fn make_room(&mut self, extra: usize, except: Option<u64>) -> bool {
        let frame = self.frame;
        while self.thumb_bytes + extra > self.thumb_cap() {
            let others = || self.thumbs.iter().filter(|(h, _)| Some(**h) != except);
            let old = others()
                .filter(|(_, t)| t.frame < frame)
                .min_by_key(|(_, t)| t.used)
                .or_else(|| others().filter(|(h, t)| self.oversized(**h, t)).max_by_key(|(_, t)| t.bytes))
                .map(|(h, _)| *h);
            let Some(t) = old.and_then(|h| self.thumbs.remove(&h)) else { return false };
            self.thumb_bytes -= t.bytes;
            self.gone.push(t.image);
        }
        true
    }

    /// Slot `s`'s source kept for when it goes from the history, by its
    /// hash (`tabs`: the images image tabs show, asked only if one must go
    /// to make room: theirs go last). One over [`KEEP_BYTES`] is never kept.
    pub(crate) fn keep(&mut self, s: &Slot, tabs: impl FnOnce() -> HashSet<u64>) {
        let Some((data, hash)) = s.data() else { return };
        self.tick += 1;
        if let Some(k) = self.kept.get_mut(&hash) {
            k.used = self.tick;
            return;
        }
        if data.len() > KEEP_BYTES {
            return;
        }
        self.kept.insert(hash, Kept { data: data.clone(), dims: s.dims, bytes: s.bytes, used: self.tick });
        self.kept_bytes += data.len();
        if self.kept_bytes <= KEEP_BYTES {
            return;
        }
        let tabs = tabs();
        while self.kept_bytes > KEEP_BYTES {
            let old = self.kept.iter().filter(|(h, _)| **h != hash).min_by_key(|(h, k)| (tabs.contains(h), k.used)).map(|(h, _)| *h);
            let Some(v) = old.and_then(|h| self.kept.remove(&h)) else { break };
            self.kept_bytes -= v.data.len();
        }
    }

    /// Image `hash`'s source, if this desk keeps it (an image tab's).
    pub(crate) fn source(&self, hash: u64) -> Option<Arc<str>> {
        self.kept.get(&hash).map(|k| k.data.clone())
    }

    /// Slot `s` as this desk has it: itself if its source is here (its size
    /// as a decode found it, if its header did not say); one gone with the
    /// source of the image that was there kept (its size and bytes as its
    /// row said); `None`: gone and not kept. A caption it needs is made
    /// once.
    pub(crate) fn resolve(&mut self, s: &Slot) -> Option<Slot> {
        match &s.what {
            What::Gone { was: Some(h), .. } => {
                let k = self.kept.get(h)?;
                let (data, dims, bytes) = (k.data.clone(), k.dims.or_else(|| self.learned.get(h).copied()), k.bytes);
                let r = Slot { what: What::Data { data, hash: *h }, dims, bytes, ..s.clone() };
                Some(self.captioned(r))
            }
            What::Gone { .. } => None,
            What::Data { hash, .. } if s.dims.is_none() => match self.learned.get(hash) {
                Some(d) => Some(self.captioned(Slot { dims: Some(*d), ..s.clone() })),
                None => Some(s.clone()),
            },
            _ => Some(s.clone()),
        }
    }

    /// `r` with its caption, made once for its key and hash.
    fn captioned(&mut self, mut r: Slot) -> Slot {
        let Some((_, hash)) = r.data() else { return r };
        if self.captions.len() > NOTES_MAX {
            self.captions.clear();
        }
        let key = (r.key.clone(), hash, r.dims);
        r.caption = match self.captions.get(&key) {
            Some(c) => c.clone(),
            None => {
                let c = r.make_caption();
                self.captions.insert(key, c.clone());
                c
            }
        };
        r
    }

    /// Image `hash` drawn in `target`: the one kept (at whatever size), and
    /// whether to decode it for `target` (the one kept is too small for it,
    /// none under way, it did not fail).
    pub(crate) fn thumb(&mut self, hash: u64, target: (u32, u32)) -> (Option<Arc<RenderImage>>, bool) {
        self.tick += 1;
        let (tick, frame) = (self.tick, self.frame);
        let b = self.drawn.entry(hash).or_insert(target);
        *b = (b.0.max(target.0), b.1.max(target.1));
        let target = self.decode_box(target);
        let have = self.thumbs.get_mut(&hash).map(|t| {
            (t.used, t.frame) = (tick, frame);
            (t.image.clone(), t.serves(target))
        });
        let want = !have.as_ref().is_some_and(|h| h.1) && !self.failed.contains_key(&hash) && !self.flight.contains(&(hash, false));
        (have.map(|h| h.0), want)
    }

    /// The box an image drawn in `target` is decoded for: halved each way
    /// as this frame's level says.
    pub(crate) fn decode_box(&self, target: (u32, u32)) -> (u32, u32) {
        halved(target, self.level)
    }

    /// Why image `hash` would not decode, if it did not.
    pub(crate) fn failed(&self, hash: u64) -> Option<Refusal> {
        self.failed.get(&hash).copied()
    }

    /// A decode may start (fewer than [`FLIGHT`] under way): it is under way.
    pub(crate) fn start(&mut self, hash: u64, full: bool) -> bool {
        if self.flight.len() >= FLIGHT || self.flight.contains(&(hash, full)) {
            return false;
        }
        self.asked += 1;
        self.flight.insert((hash, full))
    }

    /// A decode found image `hash`'s size: kept if its header did not say
    /// it (`sized`). Whether that is news.
    fn learn(&mut self, hash: u64, source: (u32, u32), sized: bool) -> bool {
        if sized || self.learned.get(&hash) == Some(&source) {
            return false;
        }
        if self.learned.len() > NOTES_MAX {
            self.learned.clear();
        }
        self.learned.insert(hash, source);
        true
    }

    /// An inline decode landed (`sized`: its row knew its size). The larger
    /// of it and the one kept stays: a smaller place never makes it
    /// smaller. Kept only if there is room under [`THUMB_BYTES`]
    /// ([`Store::make_room`]); else it goes, asked again next frame at the
    /// level that fits it. Whether it found a size its row did not know.
    pub(crate) fn landed(&mut self, hash: u64, sized: bool, r: Result<Decoded, Refusal>) -> bool {
        self.flight.remove(&(hash, false));
        self.tick += 1;
        let d = match r {
            Ok(d) => d,
            Err(e) => {
                self.failed.insert(hash, e);
                return false;
            }
        };
        let news = self.learn(hash, d.source, sized);
        let own = self.thumbs.get(&hash).map(|t| (t.area(), t.bytes));
        if own.is_some_and(|(area, _)| area >= u64::from(d.size.0) * u64::from(d.size.1)) {
            self.gone.push(d.image);
            return news;
        }
        if !self.make_room(d.bytes.saturating_sub(own.map_or(0, |o| o.1)), Some(hash)) {
            self.gone.push(d.image);
            return news;
        }
        if let Some(old) = self.thumbs.remove(&hash) {
            self.thumb_bytes -= old.bytes;
            self.gone.push(old.image);
        }
        self.thumb_bytes += d.bytes;
        self.thumbs.insert(hash, Pic::new(d, self.tick, self.frame));
        news
    }

    /// Image `hash` decoded for a row, at whatever size (the viewer's
    /// stand-in until its own lands).
    pub(crate) fn any_thumb(&self, hash: u64) -> Option<Arc<RenderImage>> {
        self.thumbs.get(&hash).map(|t| t.image.clone())
    }

    /// A viewer draws image `hash` in `target` ([`Store::viewer_box`]): the
    /// one decoded for it, else a stand-in (another viewer's, a row's), and
    /// whether to decode it for `target`.
    pub(crate) fn full(&mut self, hash: u64, target: (u32, u32)) -> (Option<Arc<RenderImage>>, bool) {
        self.viewing.insert((hash, target));
        let frame = self.frame;
        if let Some(p) = self.full.get_mut(&(hash, target)) {
            p.frame = frame;
            return (Some(p.image.clone()), false);
        }
        let stand_in = self.full.iter().filter(|((h, _), _)| *h == hash).max_by_key(|(_, p)| p.area()).map(|(_, p)| p.image.clone());
        let want = !self.failed.contains_key(&hash) && !self.flight.contains(&(hash, true));
        (stand_in.or_else(|| self.any_thumb(hash)), want)
    }

    /// The viewer's decode for `target` landed: kept only if a viewer on
    /// screen still asks for it, and every other viewer's image no viewer
    /// asks for goes. Whether it found a size its tab did not know.
    pub(crate) fn landed_full(&mut self, hash: u64, target: (u32, u32), sized: bool, r: Result<Decoded, Refusal>) -> bool {
        self.flight.remove(&(hash, true));
        self.tick += 1;
        let d = match r {
            Ok(d) => d,
            Err(e) => {
                self.failed.insert(hash, e);
                return false;
            }
        };
        let news = self.learn(hash, d.source, sized);
        self.full_bytes += d.bytes;
        if let Some(old) = self.full.insert((hash, target), Pic::new(d, self.tick, self.frame)) {
            self.full_bytes -= old.bytes;
            self.gone.push(old.image);
        }
        // It too, if no viewer asks for it any more.
        self.retain_full();
        news
    }

    /// The viewers' images no viewer on screen asked for in the last frame go.
    pub(crate) fn retain_full(&mut self) {
        let drop: Vec<(u64, (u32, u32))> = self.full.keys().filter(|k| !self.viewing.contains(k)).copied().collect();
        for k in drop {
            if let Some(p) = self.full.remove(&k) {
                self.full_bytes -= p.bytes;
                self.gone.push(p.image);
            }
        }
    }

    /// The images let go of since the last call (their atlas tiles go).
    pub(crate) fn take_gone(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.gone)
    }

    /// Decoded inline images' bytes, viewers' bytes, sources kept's bytes,
    /// and how many decodes are under way.
    pub(crate) fn sizes(&self) -> (usize, usize, usize, usize) {
        (self.thumb_bytes, self.full_bytes, self.kept_bytes, self.flight.len())
    }

    /// Tests: the bytes each map holds, counted again from what it holds
    /// (its images' pixels, its sources' base64), and its images' sizes.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, usize, usize) {
        let px = |p: &Pic| p.image.as_bytes(0).map_or(0, <[u8]>::len);
        (self.thumbs.values().map(px).sum(), self.full.values().map(px).sum(), self.kept.values().map(|k| k.data.len()).sum())
    }

    /// Tests: the viewers' images kept (hash, box, size decoded).
    #[cfg(test)]
    pub(crate) fn fulls(&self) -> Vec<(u64, Px, Px)> {
        self.full.iter().map(|((h, b), p)| (*h, *b, p.size)).collect()
    }

    /// Tests: images let go of whose tiles have not left the atlas yet.
    #[cfg(test)]
    pub(crate) fn gone_len(&self) -> usize {
        self.gone.len()
    }

    /// Tests: decoded inline images kept.
    #[cfg(test)]
    pub(crate) fn thumbs(&self) -> usize {
        self.thumbs.len()
    }
}

// ── drawing ───────────────────────────────────────────────────────────

/// A placeholder's size when its image's size is not known yet.
const UNKNOWN: (u32, u32) = (160, 160);

impl AppView {
    /// Row `id`'s images, under its card or its message (`user`): one at
    /// its aspect inside `max_w` × [`MAX_H`], more a strip ([`strip`]),
    /// each with its caption under it. A decoded one is drawn; else a
    /// quiet placeholder of its size, its decode asked if it is here. An
    /// image this desk cannot draw is one line. A click opens it in the
    /// image tab; a middle or Ctrl/Cmd click, in a tab of its own.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_images(
        &self,
        slots: &Arc<[Slot]>,
        id: u64,
        max_w: f32,
        user: bool,
        p: &Palette,
        m: &Metrics,
        cx: &Context<Self>,
    ) -> Div {
        let dim = if user { p.dim_u } else { p.dim_t };
        // Each as this desk has it, and the one line for what it can't draw.
        let shown: Vec<(Option<Slot>, Option<SharedString>)> = slots
            .iter()
            .map(|s| {
                let r = {
                    let mut store = self.images.borrow_mut();
                    store.keep(s, || self.image_tab_hashes());
                    store.resolve(s)
                };
                let line = match &r {
                    None => s.line(false),
                    Some(r) => r.line(true).or_else(|| {
                        r.data().and_then(|(_, h)| self.images.borrow().failed(h)).map(|e| format!("{} · {}", e.words(), r.name).into())
                    }),
                };
                (r.filter(|_| line.is_none()), line)
            })
            .collect();
        let dims: Vec<(u32, u32)> = shown.iter().filter_map(|(r, _)| r.as_ref()).map(|r| r.dims.unwrap_or(UNKNOWN)).collect();
        let sizes = strip(&dims, max_w, MAX_H);
        let alone = sizes.len() == 1;
        let mut sizes = sizes.into_iter();
        let mut out = h_flex().w_full().flex_wrap().items_start().gap(px(GAP)).debug_selector(move || format!("images {id}"));
        for (n, (s, (r, line))) in slots.iter().zip(shown).enumerate() {
            let key = s.key.clone();
            if let Some(line) = line {
                out = out.child(
                    mono(line, m.meta, dim)
                        .max_w(px(max_w))
                        .overflow_hidden()
                        .text_ellipsis()
                        .debug_selector(move || format!("image-line {key}")),
                );
                continue;
            }
            let (Some(r), Some((w, h))) = (r, sizes.next()) else { continue };
            let pic = r.data().and_then(|(data, hash)| {
                let target = Store::box_for((w, h), self.scale);
                let (have, want) = self.images.borrow_mut().thumb(hash, target);
                if want && self.images.borrow_mut().start(hash, false) {
                    let at = self.images.borrow().decode_box(target);
                    self.decode_thumb(data.clone(), hash, at, r.dims.is_some(), cx);
                }
                have
            });
            let k2 = key.clone();
            let body = match pic {
                Some(i) => {
                    img(i).object_fit(ObjectFit::Fill).w(px(w)).h(px(h)).debug_selector(move || format!("image {k2}")).into_any_element()
                }
                None => div().w(px(w)).h(px(h)).bg(p.well).debug_selector(move || format!("image-wait {k2}")).into_any_element(),
            };
            let caption = mono(r.caption.clone(), m.meta, dim).w_full().overflow_hidden().text_ellipsis();
            // Alone, its caption has room to be read; in a strip, its image's.
            let cell_w = if alone { w.max(CAPTION_MIN_W).min(max_w) } else { w };
            let cell = v_flex().flex_none().w(px(cell_w)).gap(px(4.)).child(body).child(caption);
            let opens = r.data().is_some();
            let cell = cell.id(("image", (id << 8) | n as u64)).debug_selector(move || format!("image-cell {key}")).when(opens, |d| {
                let (a, b) = (r.clone(), r);
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        let own = crate::tabstrip::click_place(ev, cx) == crate::tabs::Place::New;
                        this.open_image(&a, own, cx);
                    }))
                    .on_aux_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.is_middle_click() {
                            cx.stop_propagation();
                            this.open_image(&b, true, cx);
                        }
                    }))
            });
            out = out.child(cell);
        }
        out
    }

    /// Decode image `hash` for `target` off the UI thread (`sized`: its
    /// row knows its size); it lands, its row draws (and asks for the
    /// next). A size its row did not know: the rows showing it are
    /// measured again, once.
    fn decode_thumb(&self, data: Arc<str>, hash: u64, target: (u32, u32), sized: bool, cx: &Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { decode(&data, target) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.images.borrow_mut().landed(hash, sized, r) {
                    v.remeasure_images(hash);
                }
                v.decode_ended(cx);
                v.drop_gone(None, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The rows that draw image `hash` with no size of their own are
    /// measured again (a decode found it).
    fn remeasure_images(&mut self, hash: u64) {
        let shows = |s: &Slot| {
            s.dims.is_none()
                && match &s.what {
                    What::Data { hash: h, .. } => *h == hash,
                    What::Gone { was, .. } => *was == Some(hash),
                    _ => false,
                }
        };
        for pane in self.panes.iter_mut() {
            for (ix, d) in pane.disp.iter().enumerate() {
                let end = match d.kind {
                    crate::turns::Kind::Summary { end, .. } => end,
                    _ => d.item + 1,
                };
                let rows = pane.rows.get(d.item..end.max(d.item)).unwrap_or_default();
                if rows.iter().any(|r| r.images.as_deref().is_some_and(|s| s.iter().any(shows))) {
                    pane.list.remeasure_items(ix..ix + 1);
                }
            }
        }
    }

    /// The images every image tab shows (open in any pane, on screen or
    /// not), by hash.
    pub(crate) fn image_tab_hashes(&self) -> HashSet<u64> {
        self.panes
            .iter()
            .flat_map(|p| if p.id == self.panes.cur.id { self.model.tabs.iter() } else { p.parked.tabs.iter() })
            .filter_map(|t| t.image.as_ref().map(|i| i.hash))
            .collect()
    }

    /// The images let go of leave every window's atlas (`window`: the one
    /// being updated, if one is).
    pub(crate) fn drop_gone(&self, mut window: Option<&mut Window>, cx: &mut App) {
        let gone = self.images.borrow_mut().take_gone();
        for i in gone {
            cx.drop_image(i, window.as_deref_mut());
        }
    }

    /// Open slot `s`'s image in the image tab, or (`own`) a tab of its own.
    /// The tab owns no source: it shows what this desk keeps of it.
    #[allow(clippy::all)]
    pub(crate) fn open_image(&mut self, s: &Slot, own: bool, cx: &mut Context<Self>) {
        if let Some(k) = crate::mutant::active() {
            match k {
                45 => return self.open_image_m45(s, own, cx),
                46 => return self.open_image_m46(s, own, cx),
                _ => {}
            }
        }
        let Some(r) = self.images.borrow_mut().resolve(s) else { return };
        let Some((_, hash)) = r.data() else { return };
        let label = r.name.rsplit(['/', '\\']).find(|l| !l.is_empty()).unwrap_or("Image").to_string();
        let tab = ImageTab { key: r.key.clone(), hash, dims: r.dims, caption: r.caption.to_string(), own, view: Default::default() };
        if self.model.tabs.open_image(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn open_image_m45(&mut self, s: &Slot, own: bool, cx: &mut Context<Self>) {
        () /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn open_image_m46(&mut self, s: &Slot, own: bool, cx: &mut Context<Self>) {
        let Some(r) = self.images.borrow_mut().resolve(s) else { return };
        let Some((_, hash)) = r.data() else { return };
        let label = r.name.rsplit(['/', '\\']).find(|l|  /* ~ changed by cargo-mutants ~ */l.is_empty()).unwrap_or("Image").to_string();
        let tab = ImageTab { key: r.key.clone(), hash, dims: r.dims, caption: r.caption.to_string(), own, view: Default::default() };
        if self.model.tabs.open_image(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
    }

    /// The image tab on screen in this pane (`w` × `h`, logical px): its
    /// caption over its image, the zoom's readout at the caption's end
    /// (`Fit · 63%`; a click: Fit ↔ 100%). It opens at Fit: a pixel a
    /// pixel, scaled down to fit and never up. Zoomed ([`crate::zoom`]), it
    /// is drawn at its scale where its pan puts it, clipped to the pane;
    /// a step eases there ([`zoom::EASE`], `motion`'s: Reduced and Off
    /// jump), a pinch or a drag follows the hand. It is decoded for the
    /// size it is drawn at, at most its own ([`Store::viewer_box`]: at most
    /// [`FULL_EDGE`], its share of [`VIEWER_BYTES`]); a zoom past that is
    /// the GPU's. A new scale's box is asked once it settles
    /// ([`zoom::SETTLE`]): until then the image held is drawn stretched.
    /// Until it is decoded, a stand-in stretched to its size, else a
    /// placeholder. Its source gone from this desk and never decoded: one
    /// line.
    #[allow(clippy::all)]
    pub(crate) fn render_viewer(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        if let Some(k) = crate::mutant::active() {
            match k {
                48 => return self.render_viewer_m48(w, h, p, m, cx),
                49 => return self.render_viewer_m49(w, h, p, m, cx),
                50 => return self.render_viewer_m50(w, h, p, m, cx),
                51 => return self.render_viewer_m51(w, h, p, m, cx),
                52 => return self.render_viewer_m52(w, h, p, m, cx),
                53 => return self.render_viewer_m53(w, h, p, m, cx),
                54 => return self.render_viewer_m54(w, h, p, m, cx),
                55 => return self.render_viewer_m55(w, h, p, m, cx),
                56 => return self.render_viewer_m56(w, h, p, m, cx),
                57 => return self.render_viewer_m57(w, h, p, m, cx),
                58 => return self.render_viewer_m58(w, h, p, m, cx),
                59 => return self.render_viewer_m59(w, h, p, m, cx),
                60 => return self.render_viewer_m60(w, h, p, m, cx),
                61 => return self.render_viewer_m61(w, h, p, m, cx),
                62 => return self.render_viewer_m62(w, h, p, m, cx),
                63 => return self.render_viewer_m63(w, h, p, m, cx),
                64 => return self.render_viewer_m64(w, h, p, m, cx),
                65 => return self.render_viewer_m65(w, h, p, m, cx),
                66 => return self.render_viewer_m66(w, h, p, m, cx),
                67 => return self.render_viewer_m67(w, h, p, m, cx),
                68 => return self.render_viewer_m68(w, h, p, m, cx),
                69 => return self.render_viewer_m69(w, h, p, m, cx),
                70 => return self.render_viewer_m70(w, h, p, m, cx),
                71 => return self.render_viewer_m71(w, h, p, m, cx),
                72 => return self.render_viewer_m72(w, h, p, m, cx),
                73 => return self.render_viewer_m73(w, h, p, m, cx),
                74 => return self.render_viewer_m74(w, h, p, m, cx),
                75 => return self.render_viewer_m75(w, h, p, m, cx),
                76 => return self.render_viewer_m76(w, h, p, m, cx),
                77 => return self.render_viewer_m77(w, h, p, m, cx),
                78 => return self.render_viewer_m78(w, h, p, m, cx),
                79 => return self.render_viewer_m79(w, h, p, m, cx),
                80 => return self.render_viewer_m80(w, h, p, m, cx),
                81 => return self.render_viewer_m81(w, h, p, m, cx),
                82 => return self.render_viewer_m82(w, h, p, m, cx),
                83 => return self.render_viewer_m83(w, h, p, m, cx),
                84 => return self.render_viewer_m84(w, h, p, m, cx),
                85 => return self.render_viewer_m85(w, h, p, m, cx),
                86 => return self.render_viewer_m86(w, h, p, m, cx),
                87 => return self.render_viewer_m87(w, h, p, m, cx),
                _ => {}
            }
        }
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m48(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h + /* ~ changed by cargo-mutants ~ */ cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m49(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h / /* ~ changed by cargo-mutants ~ */ cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m50(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 + /* ~ changed by cargo-mutants ~ */ 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m51(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 / /* ~ changed by cargo-mutants ~ */ 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m52(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. + /* ~ changed by cargo-mutants ~ */ pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m53(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. / /* ~ changed by cargo-mutants ~ */ pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m54(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 + /* ~ changed by cargo-mutants ~ */ 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m55(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 / /* ~ changed by cargo-mutants ~ */ 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m56(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. + /* ~ changed by cargo-mutants ~ */ pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m57(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. / /* ~ changed by cargo-mutants ~ */ pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m58(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            /* ~ changed by cargo-mutants ~ */
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m59(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k < /* ~ changed by cargo-mutants ~ */ 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m60(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() || /* ~ changed by cargo-mutants ~ */ v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m61(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if true /* ~ changed by cargo-mutants ~ */ => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m62(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if false /* ~ changed by cargo-mutants ~ */ => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m63(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if  /* ~ changed by cargo-mutants ~ */at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m64(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) + /* ~ changed by cargo-mutants ~ */ pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m65(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) / /* ~ changed by cargo-mutants ~ */ pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m66(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) + /* ~ changed by cargo-mutants ~ */ pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m67(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) / /* ~ changed by cargo-mutants ~ */ pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m68(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) % /* ~ changed by cargo-mutants ~ */ 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m69(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) * /* ~ changed by cargo-mutants ~ */ 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m70(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 + /* ~ changed by cargo-mutants ~ */ iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m71(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 / /* ~ changed by cargo-mutants ~ */ iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m72(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) % /* ~ changed by cargo-mutants ~ */ 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m73(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) * /* ~ changed by cargo-mutants ~ */ 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m74(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 + /* ~ changed by cargo-mutants ~ */ ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m75(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 / /* ~ changed by cargo-mutants ~ */ ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m76(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_|  /* ~ changed by cargo-mutants ~ */v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m77(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 + /* ~ changed by cargo-mutants ~ */ r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m78(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 / /* ~ changed by cargo-mutants ~ */ r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m79(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 + /* ~ changed by cargo-mutants ~ */ r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m80(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 / /* ~ changed by cargo-mutants ~ */ r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m81(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if true /* ~ changed by cargo-mutants ~ */ => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m82(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if false /* ~ changed by cargo-mutants ~ */ => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m83(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling || /* ~ changed by cargo-mutants ~ */ Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m84(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if true /* ~ changed by cargo-mutants ~ */ => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m85(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if false /* ~ changed by cargo-mutants ~ */ => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m86(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_|  /* ~ changed by cargo-mutants ~ */line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if !line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn render_viewer_m87(&mut self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some((tab, t)) = self.model.tabs.visible().and_then(|x| Some((x.id, x.image.clone()?))) else {
            return div().into_any_element();
        };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let port = (w.max(1.), (h - cap_h).max(1.));
        let dims = t.dims.or_else(|| self.images.borrow().learned.get(&t.hash).copied());
        let inside = (port.0 - 2. * pad, port.1 - 2. * pad);
        let (iw, ih) = fit(dims.unwrap_or(UNKNOWN), inside.0, inside.1);
        let mut v = t.view;
        // Its size known: it zooms, from Fit's own scale (both ways', not
        // a rounded width's: Shady #174 P2-03).
        v.room = dims.map(|d| zoom::Room { img: (d.0 as f32, d.1 as f32), port, fit: fit_scale(d, inside.0, inside.1) });
        let rest = v.room.map(|r| r.place(v.zoom));
        let placed = match (v.room, v.from) {
            (Some(_), Some((from, since))) => {
                let k = self.fx.shot(
                    Some(since),
                    std::time::Duration::ZERO,
                    zoom::EASE,
                    &crate::motion::ease::OUT,
                    crate::motion::Kind::Spatial,
                );
                if k >= 1. {
                    v.from = None;
                    rest
                } else {
                    rest.map(|to| zoom::mix(from, to, k))
                }
            }
            _ => rest,
        };
        // At Fit at rest, as it always was: its size `fit`'s, centred.
        let at_fit = v.zoom.is_fit() && v.from.is_none();
        let (x, y, dw, dh) = match placed {
            Some(pl) if !at_fit => {
                v.drawn = pl;
                (
                    self.fx.snap(pl.origin.0),
                    self.fx.snap(pl.origin.1),
                    (v.room.map_or(iw, |r| r.img.0) * pl.scale),
                    (v.room.map_or(ih, |r| r.img.1) * pl.scale),
                )
            }
            _ => {
                if let Some(pl) = placed {
                    v.drawn = pl;
                }
                (self.fx.snap((port.0 - iw) / 2.), self.fx.snap((port.1 - ih) / 2.), iw, ih)
            }
        };
        // The box it is decoded for: its scale's at rest (Fit's: `fit`'s
        // size), held while a new scale settles, if its share still has
        // room for it (a viewer come on screen since: its share at once,
        // Shady #174 P2-04).
        let viewers = self.tabs_on_screen().filter(|x| x.visible().is_some_and(|v| v.image.is_some())).count();
        let cap = self.images.borrow().viewer_cap();
        let shown = match v.room.filter(|_| !v.zoom.is_fit()) {
            Some(r) => (r.img.0 * r.scale(v.zoom), r.img.1 * r.scale(v.zoom)),
            None => (iw, ih),
        };
        let want = Store::viewer_box_of(shown, dims, self.scale, viewers, cap);
        let target = match v.held {
            Some(b) if v.settling && Store::in_share(b, viewers, cap) => b,
            _ => want,
        };
        v.held = Some(target);
        let pannable = v.room.is_some_and(|r| r.pans(v.zoom));
        let (grabbing, words) = (v.grab.is_some(), v.room.map(|r| r.words(v.zoom)));
        if let Some(i) = self.model.tabs.image_mut(tab) {
            i.view = v;
        }
        let (pic, want) = self.images.borrow_mut().full(t.hash, target);
        // Its source, sought only when it is needed: to decode, or to say
        // there is none.
        let source = (want || pic.is_none()).then(|| self.image_source(t.hash)).flatten();
        if want
            && let Some(data) = source.clone()
            && self.images.borrow_mut().start(t.hash, true)
        {
            self.decode_full(data, t.hash, target, dims.is_some(), cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let key = t.key.clone();
        // One line (it can't be drawn), centred; else the image (or its
        // placeholder) where its zoom puts it, in its viewport.
        let (body, line) = match (failed, pic) {
            (Some(e), _) => (mono(e.words(), m.meta, p.dim).into_any_element(), true),
            (None, Some(i)) => (
                img(i)
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .debug_selector(move || format!("viewer {key}"))
                    .into_any_element(),
                false,
            ),
            (None, None) if source.is_none() => (
                mono("image no longer kept by this desk: open it again from its row", m.meta, p.dim)
                    .debug_selector(move || format!("viewer-line {key}"))
                    .into_any_element(),
                true,
            ),
            (None, None) => (
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(dw))
                    .h(px(dh))
                    .bg(p.well)
                    .debug_selector(move || format!("viewer-wait {key}"))
                    .into_any_element(),
                false,
            ),
        };
        let key = t.key.clone();
        let readout = words.filter(|_| !line).map(|words| {
            let ink = p.ink;
            mono(words, m.meta, p.dim)
                .id(("viewer-zoom", tab))
                .flex_none()
                .cursor_pointer()
                .hover(move |d| d.text_color(ink))
                .debug_selector(move || format!("viewer-zoom {key}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.zoom_by(tab, true, |r, v| Some(v.toggle(r, r.middle())), cx);
                }))
        });
        let caption = h_flex()
            .w_full()
            .h(px(cap_h))
            .px(px(pad))
            .pt(px(8.))
            .gap(px(12.))
            .child(mono(t.caption.clone(), m.meta, p.dim).flex_1().min_w_0().overflow_hidden().text_ellipsis())
            .children(readout)
            .debug_selector(|| "viewer-caption".into());
        let well = if
        /* ~ changed by cargo-mutants ~ */
        line {
            div()
                .id(("viewer-port", tab))
                .flex_1()
                .min_h_0()
                .w_full()
                .relative()
                .overflow_hidden()
                .debug_selector(|| "viewer-port".into())
                .child(body)
                .child(self.viewer_input(tab, pannable, grabbing, cx))
                .into_any_element()
        } else {
            div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body).into_any_element()
        };
        v_flex().size_full().bg(p.canvas).child(caption).child(well).into_any_element()
    }

    /// The viewer's pointer over its viewport (`tab`'s, drawn last over
    /// its image): a wheel, a pinch, a press, a drag, each to
    /// [`AppView::zoom_by`] in the viewport's own px. A grab's cursor while
    /// it pans; the pointer held by the viewport while it drags.
    #[allow(clippy::all)]
    fn viewer_input(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        if let Some(k) = crate::mutant::active() {
            match k {
                88 => return self.viewer_input_m88(tab, pannable, grabbing, cx),
                89 => return self.viewer_input_m89(tab, pannable, grabbing, cx),
                90 => return self.viewer_input_m90(tab, pannable, grabbing, cx),
                91 => return self.viewer_input_m91(tab, pannable, grabbing, cx),
                92 => return self.viewer_input_m92(tab, pannable, grabbing, cx),
                93 => return self.viewer_input_m93(tab, pannable, grabbing, cx),
                94 => return self.viewer_input_m94(tab, pannable, grabbing, cx),
                95 => return self.viewer_input_m95(tab, pannable, grabbing, cx),
                96 => return self.viewer_input_m96(tab, pannable, grabbing, cx),
                97 => return self.viewer_input_m97(tab, pannable, grabbing, cx),
                98 => return self.viewer_input_m98(tab, pannable, grabbing, cx),
                99 => return self.viewer_input_m99(tab, pannable, grabbing, cx),
                100 => return self.viewer_input_m100(tab, pannable, grabbing, cx),
                101 => return self.viewer_input_m101(tab, pannable, grabbing, cx),
                102 => return self.viewer_input_m102(tab, pannable, grabbing, cx),
                103 => return self.viewer_input_m103(tab, pannable, grabbing, cx),
                104 => return self.viewer_input_m104(tab, pannable, grabbing, cx),
                105 => return self.viewer_input_m105(tab, pannable, grabbing, cx),
                106 => return self.viewer_input_m106(tab, pannable, grabbing, cx),
                _ => {}
            }
        }
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m88(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) + /* ~ changed by cargo-mutants ~ */ o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m89(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) / /* ~ changed by cargo-mutants ~ */ o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m90(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) + /* ~ changed by cargo-mutants ~ */ o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m91(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) / /* ~ changed by cargo-mutants ~ */ o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m92(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        || /* ~ changed by cargo-mutants ~ */ v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m93(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        || /* ~ changed by cargo-mutants ~ */ hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m94(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase != /* ~ changed by cargo-mutants ~ */ DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m95(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble || /* ~ changed by cargo-mutants ~ */ hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m96(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase != /* ~ changed by cargo-mutants ~ */ DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m97(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        || /* ~ changed by cargo-mutants ~ */ v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m98(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        || /* ~ changed by cargo-mutants ~ */ hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m99(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        || /* ~ changed by cargo-mutants ~ */ ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m100(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase != /* ~ changed by cargo-mutants ~ */ DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m101(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button != /* ~ changed by cargo-mutants ~ */ MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m102(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != /* ~ changed by cargo-mutants ~ */ DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m103(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = v.update(cx, |this, cx| {
                            this.viewer_drag(
                                tab,
                                ev.pressed_button != /* ~ changed by cargo-mutants ~ */ Some(MouseButton::Left),
                                ev.position,
                                cx,
                            )
                        });
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m104(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble || /* ~ changed by cargo-mutants ~ */ ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m105(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase != /* ~ changed by cargo-mutants ~ */ DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    fn viewer_input_m106(&self, tab: u64, pannable: bool, grabbing: bool, cx: &Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let o = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let q = move |p: Point<Pixels>| (f32::from(p.x) - o.0, f32::from(p.y) - o.1);
                if grabbing {
                    window.set_cursor_style(CursorStyle::ClosedHand, &hitbox);
                } else if pannable {
                    window.set_cursor_style(CursorStyle::OpenHand, &hitbox);
                }
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && hb.should_handle_scroll(window)
                        && v.update(cx, |this, cx| this.viewer_wheel(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                // A pinch is the wheel's kind: over the viewport whatever
                // the last input was (a key's leaves `is_hovered` false
                // until the pointer moves).
                window.on_mouse_event(move |ev: &PinchEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hb.should_handle_scroll(window) {
                        let _ = v.update(cx, |this, cx| this.viewer_pinch(tab, ev, q(ev.position), cx));
                        cx.stop_propagation();
                    }
                });
                let (v, hb) = (view.clone(), hitbox.clone());
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && ev.button == MouseButton::Left
                        && hb.is_hovered(window)
                        && v.update(cx, |this, cx| this.viewer_press(tab, ev, q(ev.position), cx)).unwrap_or(false)
                    {
                        window.capture_pointer(hb.id);
                    }
                });
                // A grab's moves and its release, wherever the pointer is
                // (the viewport holds it: `capture_pointer`).
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ =
                            v.update(cx, |this, cx| this.viewer_drag(tab, ev.pressed_button == Some(MouseButton::Left), ev.position, cx));
                    }
                });
                let v = view.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button != /* ~ changed by cargo-mutants ~ */ MouseButton::Left {
                        let _ = v.update(cx, |this, cx| this.viewer_drag(tab, false, ev.position, cx));
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    /// Image tab `tab`'s viewer, in whichever pane its tab is.
    #[allow(clippy::all)]
    pub(crate) fn viewer_mut(&mut self, tab: u64) -> Option<&mut zoom::View> {
        if let Some(k) = crate::mutant::active() {
            match k {
                107 => return self.viewer_mut_m107(tab),
                108 => return self.viewer_mut_m108(tab),
                _ => {}
            }
        }
        if let Some(i) = self.model.tabs.image_mut(tab) {
            return Some(&mut i.view);
        }
        self.panes.rest.iter_mut().find_map(|p| p.parked.tabs.image_mut(tab)).map(|i| &mut i.view)
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_mut_m107(&mut self, tab: u64) -> Option<&mut zoom::View> {
        None /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_mut_m108(&mut self, tab: u64) -> Option<&mut zoom::View> {
        Some(Box::leak(Box::new(Default::default()))) /* ~ changed by cargo-mutants ~ */
    }

    /// Image tab `tab`'s zoom moved to what `to` makes of its room and
    /// view (`None`: nothing): eased from where it is drawn (a step), or
    /// there at once (a gesture: the hand's). A new scale holds its decode
    /// box until it settles ([`AppView::zoom_settled`]). Whether it moved.
    #[allow(clippy::all)]
    pub(crate) fn zoom_by(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(k) = crate::mutant::active() {
            match k {
                109 => return self.zoom_by_m109(tab, eased, to, cx),
                110 => return self.zoom_by_m110(tab, eased, to, cx),
                111 => return self.zoom_by_m111(tab, eased, to, cx),
                112 => return self.zoom_by_m112(tab, eased, to, cx),
                113 => return self.zoom_by_m113(tab, eased, to, cx),
                114 => return self.zoom_by_m114(tab, eased, to, cx),
                _ => {}
            }
        }
        let now = self.fx.clock();
        let Some(v) = self.viewer_mut(tab) else { return false };
        let Some(room) = v.room else { return false };
        let Some(z) = to(&room, v).filter(|z| *z != v.zoom) else { return false };
        let scaled = z.is_fit() != v.zoom.is_fit() || room.scale(z) != room.scale(v.zoom);
        v.from = eased.then_some((v.drawn, now));
        v.zoom = z;
        if scaled {
            v.settling = true;
            self.zoom_settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(zoom::SETTLE).await;
                let _ = this.update(cx, |v, cx| {
                    v.zoom_settled();
                    cx.notify();
                });
            }));
        }
        cx.notify();
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_by_m109(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        true /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_by_m110(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        false /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_by_m111(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = self.fx.clock();
        let Some(v) = self.viewer_mut(tab) else { return false };
        let Some(room) = v.room else { return false };
        let Some(z) = to(&room, v).filter(|z| *z == /* ~ changed by cargo-mutants ~ */ v.zoom) else { return false };
        let scaled = z.is_fit() != v.zoom.is_fit() || room.scale(z) != room.scale(v.zoom);
        v.from = eased.then_some((v.drawn, now));
        v.zoom = z;
        if scaled {
            v.settling = true;
            self.zoom_settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(zoom::SETTLE).await;
                let _ = this.update(cx, |v, cx| {
                    v.zoom_settled();
                    cx.notify();
                });
            }));
        }
        cx.notify();
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_by_m112(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = self.fx.clock();
        let Some(v) = self.viewer_mut(tab) else { return false };
        let Some(room) = v.room else { return false };
        let Some(z) = to(&room, v).filter(|z| *z != v.zoom) else { return false };
        let scaled = z.is_fit() != v.zoom.is_fit() && /* ~ changed by cargo-mutants ~ */ room.scale(z) != room.scale(v.zoom);
        v.from = eased.then_some((v.drawn, now));
        v.zoom = z;
        if scaled {
            v.settling = true;
            self.zoom_settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(zoom::SETTLE).await;
                let _ = this.update(cx, |v, cx| {
                    v.zoom_settled();
                    cx.notify();
                });
            }));
        }
        cx.notify();
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_by_m113(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = self.fx.clock();
        let Some(v) = self.viewer_mut(tab) else { return false };
        let Some(room) = v.room else { return false };
        let Some(z) = to(&room, v).filter(|z| *z != v.zoom) else { return false };
        let scaled = z.is_fit() == /* ~ changed by cargo-mutants ~ */ v.zoom.is_fit() || room.scale(z) != room.scale(v.zoom);
        v.from = eased.then_some((v.drawn, now));
        v.zoom = z;
        if scaled {
            v.settling = true;
            self.zoom_settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(zoom::SETTLE).await;
                let _ = this.update(cx, |v, cx| {
                    v.zoom_settled();
                    cx.notify();
                });
            }));
        }
        cx.notify();
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_by_m114(
        &mut self,
        tab: u64,
        eased: bool,
        to: impl FnOnce(&zoom::Room, &zoom::View) -> Option<zoom::Zoom>,
        cx: &mut Context<Self>,
    ) -> bool {
        let now = self.fx.clock();
        let Some(v) = self.viewer_mut(tab) else { return false };
        let Some(room) = v.room else { return false };
        let Some(z) = to(&room, v).filter(|z| *z != v.zoom) else { return false };
        let scaled = z.is_fit() != v.zoom.is_fit() || room.scale(z) == /* ~ changed by cargo-mutants ~ */ room.scale(v.zoom);
        v.from = eased.then_some((v.drawn, now));
        v.zoom = z;
        if scaled {
            v.settling = true;
            self.zoom_settle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(zoom::SETTLE).await;
                let _ = this.update(cx, |v, cx| {
                    v.zoom_settled();
                    cx.notify();
                });
            }));
        }
        cx.notify();
        true
    }

    /// Every viewer's zoom has settled (none moved its scale for
    /// [`zoom::SETTLE`]): each asks the box its scale is drawn at.
    #[allow(clippy::all)]
    pub(crate) fn zoom_settled(&mut self) {
        if let Some(k) = crate::mutant::active() {
            match k {
                115 => return self.zoom_settled_m115(),
                _ => {}
            }
        }
        self.zoom_settle = None;
        let parked = self.panes.rest.iter_mut().map(|p| &mut p.parked.tabs);
        for tabs in std::iter::once(&mut self.model.tabs).chain(parked) {
            for i in tabs.images_mut() {
                i.view.settling = false;
            }
        }
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn zoom_settled_m115(&mut self) {
        () /* ~ changed by cargo-mutants ~ */
    }

    /// A wheel over `tab`'s viewer at `q` (its viewport's px): with Ctrl or
    /// Cmd it zooms about `q` (a wheel's notch a step, eased; a pad's
    /// scroll at once, [`zoom::NOTCH_PX`] a step); else it pans an image
    /// bigger than its pane (Shift: across), a notch eased, a pad's at once.
    /// At Fit a plain wheel does nothing. Whether the viewer took it.
    #[allow(clippy::all)]
    pub(crate) fn viewer_wheel(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        if let Some(k) = crate::mutant::active() {
            match k {
                116 => return self.viewer_wheel_m116(tab, ev, q, cx),
                117 => return self.viewer_wheel_m117(tab, ev, q, cx),
                118 => return self.viewer_wheel_m118(tab, ev, q, cx),
                119 => return self.viewer_wheel_m119(tab, ev, q, cx),
                120 => return self.viewer_wheel_m120(tab, ev, q, cx),
                121 => return self.viewer_wheel_m121(tab, ev, q, cx),
                122 => return self.viewer_wheel_m122(tab, ev, q, cx),
                123 => return self.viewer_wheel_m123(tab, ev, q, cx),
                124 => return self.viewer_wheel_m124(tab, ev, q, cx),
                125 => return self.viewer_wheel_m125(tab, ev, q, cx),
                _ => {}
            }
        }
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m116(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        true /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m117(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        false /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m118(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control && /* ~ changed by cargo-mutants ~ */ m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m119(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => {
                    self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y % /* ~ changed by cargo-mutants ~ */ zoom::NOTCH_LINES, q)), cx)
                }
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m120(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => {
                    self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y * /* ~ changed by cargo-mutants ~ */ zoom::NOTCH_LINES, q)), cx)
                }
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m121(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) % /* ~ changed by cargo-mutants ~ */ zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m122(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) * /* ~ changed by cargo-mutants ~ */ zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m123(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if
        /* ~ changed by cargo-mutants ~ */
        v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m124(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift || /* ~ changed by cargo-mutants ~ */ dx == 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_wheel_m125(&mut self, tab: u64, ev: &ScrollEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        let m = &ev.modifiers;
        let notches = match ev.delta {
            ScrollDelta::Lines(l) => Some(l),
            ScrollDelta::Pixels(_) => None,
        };
        if m.control || m.platform {
            match (notches, ev.delta) {
                (Some(l), _) => self.zoom_by(tab, true, |r, v| Some(v.step(r, l.y / zoom::NOTCH_LINES, q)), cx),
                (None, d) => {
                    let k = zoom::STEP.powf(f32::from(d.pixel_delta(px(1.)).y) / zoom::NOTCH_PX);
                    self.zoom_by(tab, false, |r, v| Some(r.scaled(v.now(r), k, q)), cx)
                }
            };
            return true;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        let d = ev.delta.pixel_delta(px(crate::scroll::LINE_PX));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let d = if m.shift && dx != /* ~ changed by cargo-mutants ~ */ 0. { (dy, 0.) } else { (dx, dy) };
        let eased = notches.is_some();
        self.zoom_by(tab, eased, |r, v| Some(r.pan(if eased { v.zoom } else { v.now(r) }, d)), cx);
        true
    }

    /// A pinch over `tab`'s viewer at `q`: it begins a gesture, moves it
    /// (the gesture's own scale, as this platform's events carry it:
    /// [`zoom::Pinch::NATIVE`]) or ends it. The image follows the hand, no
    /// ease.
    #[allow(clippy::all)]
    pub(crate) fn viewer_pinch(&mut self, tab: u64, ev: &PinchEvent, q: (f32, f32), cx: &mut Context<Self>) {
        if let Some(k) = crate::mutant::active() {
            match k {
                126 => return self.viewer_pinch_m126(tab, ev, q, cx),
                127 => return self.viewer_pinch_m127(tab, ev, q, cx),
                129 => return self.viewer_pinch_m129(tab, ev, q, cx),
                131 => return self.viewer_pinch_m131(tab, ev, q, cx),
                _ => {}
            }
        }
        let Some(v) = self.viewer_mut(tab) else { return };
        if ev.phase == TouchPhase::Started {
            v.pinch = None;
        }
        if ev.delta != 0.
            && let Some(room) = v.room
        {
            let to = v.pinched(&room, zoom::Pinch::NATIVE, ev.delta, q);
            self.zoom_by(tab, false, |_, _| Some(to), cx);
        }
        if ev.phase == TouchPhase::Ended
            && let Some(v) = self.viewer_mut(tab)
        {
            v.pinch = None;
        }
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_pinch_m126(&mut self, tab: u64, ev: &PinchEvent, q: (f32, f32), cx: &mut Context<Self>) {
        () /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_pinch_m127(&mut self, tab: u64, ev: &PinchEvent, q: (f32, f32), cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        if ev.phase != /* ~ changed by cargo-mutants ~ */ TouchPhase::Started {
            v.pinch = None;
        }
        if ev.delta != 0.
            && let Some(room) = v.room
        {
            let to = v.pinched(&room, zoom::Pinch::NATIVE, ev.delta, q);
            self.zoom_by(tab, false, |_, _| Some(to), cx);
        }
        if ev.phase == TouchPhase::Ended
            && let Some(v) = self.viewer_mut(tab)
        {
            v.pinch = None;
        }
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_pinch_m129(&mut self, tab: u64, ev: &PinchEvent, q: (f32, f32), cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        if ev.phase == TouchPhase::Started {
            v.pinch = None;
        }
        if ev.delta == /* ~ changed by cargo-mutants ~ */ 0.
            && let Some(room) = v.room
        {
            let to = v.pinched(&room, zoom::Pinch::NATIVE, ev.delta, q);
            self.zoom_by(tab, false, |_, _| Some(to), cx);
        }
        if ev.phase == TouchPhase::Ended
            && let Some(v) = self.viewer_mut(tab)
        {
            v.pinch = None;
        }
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_pinch_m131(&mut self, tab: u64, ev: &PinchEvent, q: (f32, f32), cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        if ev.phase == TouchPhase::Started {
            v.pinch = None;
        }
        if ev.delta != 0.
            && let Some(room) = v.room
        {
            let to = v.pinched(&room, zoom::Pinch::NATIVE, ev.delta, q);
            self.zoom_by(tab, false, |_, _| Some(to), cx);
        }
        if ev.phase != /* ~ changed by cargo-mutants ~ */ TouchPhase::Ended
            && let Some(v) = self.viewer_mut(tab)
        {
            v.pinch = None;
        }
    }

    /// A left press on `tab`'s viewer at `q`: a double-click flips Fit ↔
    /// 100% about it; a press on an image bigger than its pane grabs it.
    /// Whether it grabbed (the viewport holds the pointer then).
    #[allow(clippy::all)]
    pub(crate) fn viewer_press(&mut self, tab: u64, ev: &MouseDownEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        if let Some(k) = crate::mutant::active() {
            match k {
                132 => return self.viewer_press_m132(tab, ev, q, cx),
                133 => return self.viewer_press_m133(tab, ev, q, cx),
                134 => return self.viewer_press_m134(tab, ev, q, cx),
                135 => return self.viewer_press_m135(tab, ev, q, cx),
                _ => {}
            }
        }
        if ev.click_count >= 2 {
            if let Some(v) = self.viewer_mut(tab) {
                v.grab = None;
            }
            self.zoom_by(tab, true, |r, v| Some(v.toggle(r, q)), cx);
            return false;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        v.grab = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
        cx.notify();
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_press_m132(&mut self, tab: u64, ev: &MouseDownEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        true /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_press_m133(&mut self, tab: u64, ev: &MouseDownEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        false /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_press_m134(&mut self, tab: u64, ev: &MouseDownEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        if ev.click_count < /* ~ changed by cargo-mutants ~ */ 2 {
            if let Some(v) = self.viewer_mut(tab) {
                v.grab = None;
            }
            self.zoom_by(tab, true, |r, v| Some(v.toggle(r, q)), cx);
            return false;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if !v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        v.grab = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
        cx.notify();
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_press_m135(&mut self, tab: u64, ev: &MouseDownEvent, q: (f32, f32), cx: &mut Context<Self>) -> bool {
        if ev.click_count >= 2 {
            if let Some(v) = self.viewer_mut(tab) {
                v.grab = None;
            }
            self.zoom_by(tab, true, |r, v| Some(v.toggle(r, q)), cx);
            return false;
        }
        let Some(v) = self.viewer_mut(tab) else { return false };
        if
        /* ~ changed by cargo-mutants ~ */
        v.room.is_some_and(|r| r.pans(v.zoom)) {
            return false;
        }
        v.grab = Some((f32::from(ev.position.x), f32::from(ev.position.y)));
        cx.notify();
        true
    }

    /// The pointer at `at` (window px) during `tab`'s grab: the image
    /// follows it, 1:1, while the button is `held`; let go, the grab ends.
    #[allow(clippy::all)]
    pub(crate) fn viewer_drag(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(k) = crate::mutant::active() {
            match k {
                136 => return self.viewer_drag_m136(tab, held, at, cx),
                137 => return self.viewer_drag_m137(tab, held, at, cx),
                138 => return self.viewer_drag_m138(tab, held, at, cx),
                139 => return self.viewer_drag_m139(tab, held, at, cx),
                140 => return self.viewer_drag_m140(tab, held, at, cx),
                141 => return self.viewer_drag_m141(tab, held, at, cx),
                _ => {}
            }
        }
        let Some(v) = self.viewer_mut(tab) else { return };
        let Some(was) = v.grab else { return };
        if !held {
            v.grab = None;
            cx.notify();
            return;
        }
        let at = (f32::from(at.x), f32::from(at.y));
        v.grab = Some(at);
        let d = (at.0 - was.0, at.1 - was.1);
        self.zoom_by(tab, false, |r, v| Some(r.pan(v.now(r), d)), cx);
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_drag_m136(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        () /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_drag_m137(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        let Some(was) = v.grab else { return };
        if
        /* ~ changed by cargo-mutants ~ */
        held {
            v.grab = None;
            cx.notify();
            return;
        }
        let at = (f32::from(at.x), f32::from(at.y));
        v.grab = Some(at);
        let d = (at.0 - was.0, at.1 - was.1);
        self.zoom_by(tab, false, |r, v| Some(r.pan(v.now(r), d)), cx);
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_drag_m138(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        let Some(was) = v.grab else { return };
        if !held {
            v.grab = None;
            cx.notify();
            return;
        }
        let at = (f32::from(at.x), f32::from(at.y));
        v.grab = Some(at);
        let d = (at.0 + /* ~ changed by cargo-mutants ~ */ was.0, at.1 - was.1);
        self.zoom_by(tab, false, |r, v| Some(r.pan(v.now(r), d)), cx);
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_drag_m139(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        let Some(was) = v.grab else { return };
        if !held {
            v.grab = None;
            cx.notify();
            return;
        }
        let at = (f32::from(at.x), f32::from(at.y));
        v.grab = Some(at);
        let d = (at.0 / /* ~ changed by cargo-mutants ~ */ was.0, at.1 - was.1);
        self.zoom_by(tab, false, |r, v| Some(r.pan(v.now(r), d)), cx);
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_drag_m140(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        let Some(was) = v.grab else { return };
        if !held {
            v.grab = None;
            cx.notify();
            return;
        }
        let at = (f32::from(at.x), f32::from(at.y));
        v.grab = Some(at);
        let d = (at.0 - was.0, at.1 + /* ~ changed by cargo-mutants ~ */ was.1);
        self.zoom_by(tab, false, |r, v| Some(r.pan(v.now(r), d)), cx);
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_drag_m141(&mut self, tab: u64, held: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(v) = self.viewer_mut(tab) else { return };
        let Some(was) = v.grab else { return };
        if !held {
            v.grab = None;
            cx.notify();
            return;
        }
        let at = (f32::from(at.x), f32::from(at.y));
        v.grab = Some(at);
        let d = (at.0 - was.0, at.1 / /* ~ changed by cargo-mutants ~ */ was.1);
        self.zoom_by(tab, false, |r, v| Some(r.pan(v.now(r), d)), cx);
    }

    /// A key for the focused pane's image viewer (the window's surface
    /// has the keys): `+` or `=` in, `-` out, `0` Fit, `1` 100%, each a
    /// step about its middle, eased; the arrows pan an image bigger than
    /// its pane. Bare keys only: Ctrl/Cmd with `=`, `-`, `0` are the text
    /// size's, with a digit a tab's. Whether it was the viewer's.
    #[allow(clippy::all)]
    pub(crate) fn viewer_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(k) = crate::mutant::active() {
            match k {
                142 => return self.viewer_key_m142(ks, cx),
                143 => return self.viewer_key_m143(ks, cx),
                144 => return self.viewer_key_m144(ks, cx),
                145 => return self.viewer_key_m145(ks, cx),
                146 => return self.viewer_key_m146(ks, cx),
                147 => return self.viewer_key_m147(ks, cx),
                148 => return self.viewer_key_m148(ks, cx),
                149 => return self.viewer_key_m149(ks, cx),
                150 => return self.viewer_key_m150(ks, cx),
                151 => return self.viewer_key_m151(ks, cx),
                152 => return self.viewer_key_m152(ks, cx),
                153 => return self.viewer_key_m153(ks, cx),
                154 => return self.viewer_key_m154(ks, cx),
                155 => return self.viewer_key_m155(ks, cx),
                156 => return self.viewer_key_m156(ks, cx),
                157 => return self.viewer_key_m157(ks, cx),
                158 => return self.viewer_key_m158(ks, cx),
                159 => return self.viewer_key_m159(ks, cx),
                160 => return self.viewer_key_m160(ks, cx),
                161 => return self.viewer_key_m161(ks, cx),
                162 => return self.viewer_key_m162(ks, cx),
                163 => return self.viewer_key_m163(ks, cx),
                164 => return self.viewer_key_m164(ks, cx),
                165 => return self.viewer_key_m165(ks, cx),
                _ => {}
            }
        }
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m142(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        true /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m143(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        false /* ~ changed by cargo-mutants ~ */
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m144(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform && /* ~ changed by cargo-mutants ~ */ m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m145(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt && /* ~ changed by cargo-mutants ~ */ m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m146(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control && /* ~ changed by cargo-mutants ~ */ m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m147(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 + /* ~ changed by cargo-mutants ~ */ zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m148(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 / /* ~ changed by cargo-mutants ~ */ zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m149(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 + /* ~ changed by cargo-mutants ~ */ zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m150(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 / /* ~ changed by cargo-mutants ~ */ zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m151(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            /* ~ changed by cargo-mutants ~ */
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m152(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            /* ~ changed by cargo-mutants ~ */
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m153(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            /* ~ changed by cargo-mutants ~ */
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m154(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            /* ~ changed by cargo-mutants ~ */
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m155(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if true /* ~ changed by cargo-mutants ~ */ => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m156(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if false /* ~ changed by cargo-mutants ~ */ => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m157(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if true /* ~ changed by cargo-mutants ~ */ => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m158(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if false /* ~ changed by cargo-mutants ~ */ => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m159(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if true /* ~ changed by cargo-mutants ~ */ => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m160(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if false /* ~ changed by cargo-mutants ~ */ => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m161(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if true /* ~ changed by cargo-mutants ~ */ => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m162(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if false /* ~ changed by cargo-mutants ~ */ => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m163(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, /* ~ changed by cargo-mutants ~ */ 1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m164(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (/* ~ changed by cargo-mutants ~ */ across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., -down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    #[allow(clippy::all, unused_variables, unused_mut, unreachable_code, dead_code, unused_imports)]
    pub(crate) fn viewer_key_m165(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(tab) = self.model.tabs.visible().filter(|t| t.image.is_some()).map(|t| t.id) else { return false };
        let Some((room, v)) = self.viewer_mut(tab).and_then(|v| Some((v.room?, *v))) else { return false };
        let z = v.zoom;
        let mid = room.middle();
        let (across, down) = (room.port.0 * zoom::KEY_PAN, room.port.1 * zoom::KEY_PAN);
        let to = match (ks.key.as_str(), m.shift) {
            ("+" | "=", _) => v.step(&room, 1., mid),
            ("-", false) => v.step(&room, -1., mid),
            ("0", false) => zoom::Zoom::FIT,
            ("1", false) => room.zoom_to(v.now(&room), Some(1.), mid),
            // An arrow: the image moves the other way, if it pans.
            ("left", false) if room.pans(z) => room.pan(z, (across, 0.)),
            ("right", false) if room.pans(z) => room.pan(z, (-across, 0.)),
            ("up", false) if room.pans(z) => room.pan(z, (0., down)),
            ("down", false) if room.pans(z) => room.pan(z, (0., /* ~ changed by cargo-mutants ~ */ down)),
            _ => return false,
        };
        self.zoom_by(tab, true, |_, _| Some(to), cx);
        true
    }

    /// Image `hash`'s source while this desk has it: kept, else in the
    /// history (a row's) of a transcript that owns it: a session's in a
    /// store, or one a tab left, in the tab cache until it goes from there
    /// (Shady #155 R3-01). A worker's view owns no image: it is fed its
    /// events, whose results are text previews, never a history.
    pub(crate) fn image_source(&self, hash: u64) -> Option<Arc<str>> {
        self.images.borrow().source(hash).or_else(|| {
            let live = self.model.lives.iter().map(|l| &l.transcript);
            let cached = self.tab_cache.values().map(|c| &c.transcript);
            live.chain(cached).flat_map(|t| t.items()).flat_map(|i| i.images.as_deref().unwrap_or_default()).find_map(|b| match &b.source {
                synaps_client::transcript::ImageSource::Base64 { data, hash: h, .. } if *h == hash => Some(data.clone()),
                _ => None,
            })
        })
    }

    /// Decode the viewer's image for `target`, off the UI thread.
    fn decode_full(&self, data: Arc<str>, hash: u64, target: (u32, u32), sized: bool, cx: &Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { decode(&data, target) }).await;
            let _ = this.update(cx, |v, cx| {
                if v.images.borrow_mut().landed_full(hash, target, sized, r) {
                    v.remeasure_images(hash);
                }
                v.decode_ended(cx);
                v.drop_gone(None, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A decode ended: [`TRIM_IDLE`] later, if it was the last and none is
    /// in flight, the heap is trimmed on a background thread, once the
    /// window too has been quiet for [`TRIM_IDLE`] (asked again a wait
    /// after its last activity: one timer outstanding per wait while it is
    /// active, none once trimmed or superseded).
    pub(crate) fn decode_ended(&self, cx: &Context<Self>) {
        let n = self.images.borrow_mut().trim.ended();
        cx.spawn(async move |this, cx| {
            let mut wait = TRIM_IDLE;
            loop {
                cx.background_executor().timer(wait).await;
                let due = this.update(cx, |v, _| {
                    let mut s = v.images.borrow_mut();
                    let flying = !s.flight.is_empty();
                    (s.trim.due(n, flying, v.fx.quiet()), s.trim.op.clone())
                });
                match due {
                    Ok((Due::Later(d), _)) => wait = d,
                    Ok((Due::Now, op)) => return cx.background_spawn(async move { op() }).await,
                    _ => return,
                }
            }
        })
        .detach();
    }

    /// Tests: the images the image tabs on screen show (by hash).
    #[cfg(test)]
    pub(crate) fn image_tabs_shown(&self) -> HashSet<u64> {
        self.tabs_on_screen().filter_map(|t| t.visible()?.image.as_ref().map(|i| i.hash)).collect()
    }

    /// The viewers' images no viewer on screen drew in the last frame go
    /// (after a frame that changed what is on screen: [`AppView::view_shown`]).
    pub(crate) fn release_viewer(&self, window: Option<&mut Window>, cx: &mut App) {
        self.images.borrow_mut().retain_full();
        self.drop_gone(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::io::Cursor;
    use std::sync::Arc;
    use std::time::Duration;

    use gpui_kit::RenderImage;

    use synaps_client::transcript::Gone;

    use super::{
        Decoded, Due, FULL_EDGE, Format, GAP, KEEP_BYTES, MAX_H, Refusal, STRIP_MIN_H, Slot, Store, THUMB_BYTES, TRIM_IDLE, Trim,
        VIEWER_BYTES, What, b64, b64_encode, decode, fit, head, head_b64, inside, size_words, slots, strip, summary, webp_frames,
    };

    fn png(w: u32, h: u32) -> Vec<u8> {
        crate::demo::picture(w, h, 1)
    }

    /// A PNG's first bytes saying `w` × `h` (its signature and IHDR), and no more.
    fn png_head(w: u32, h: u32) -> Vec<u8> {
        let mut d = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        d.extend(w.to_be_bytes());
        d.extend(h.to_be_bytes());
        d.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        d
    }

    fn fake(w: u32, h: u32) -> Decoded {
        fake_of(w, h, (w, h))
    }

    /// A decode `w` × `h` of a source `source` big.
    fn fake_of(w: u32, h: u32, source: (u32, u32)) -> Decoded {
        let rgba = image::RgbaImage::new(w, h);
        Decoded { image: Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])), size: (w, h), source, bytes: (w * h * 4) as usize }
    }

    /// A slot of source `data` (its hash `hash`), keyed `key`.
    fn data_slot(key: &str, hash: u64, data: Arc<str>, dims: Option<(u32, u32)>) -> Slot {
        let bytes = Some(data.len() as u64);
        Slot { key: key.into(), what: What::Data { data, hash }, dims, bytes, name: "x".into(), caption: "".into() }.captioned()
    }

    fn gone_slot(key: &str, why: Gone, was: Option<u64>) -> Slot {
        Slot { key: key.into(), what: What::Gone { why, was }, dims: None, bytes: None, name: "x".into(), caption: "".into() }
    }

    // ── WebP's chunks, as the tests build them ──

    fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn le24(v: u32) -> [u8; 3] {
        let b = v.to_le_bytes();
        [b[0], b[1], b[2]]
    }

    fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = chunks.concat();
        let mut out = b"RIFF".to_vec();
        out.extend((4 + body.len() as u32).to_le_bytes());
        out.extend(b"WEBP");
        out.extend(body);
        out
    }

    /// An extended header: `flags` (0x02 animated, 0x10 alpha), its canvas.
    fn vp8x(flags: u8, w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![flags, 0, 0, 0];
        b.extend(le24(w - 1));
        b.extend(le24(h - 1));
        chunk(b"VP8X", &b)
    }

    fn anim() -> Vec<u8> {
        chunk(b"ANIM", &[0, 0, 0, 0, 0, 0])
    }

    fn anmf(x: u32, y: u32, w: u32, h: u32, inner: &[Vec<u8>]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(le24(x / 2));
        b.extend(le24(y / 2));
        b.extend(le24(w - 1));
        b.extend(le24(h - 1));
        b.extend(le24(100));
        b.push(0);
        b.extend(inner.concat());
        chunk(b"ANMF", &b)
    }

    /// A lossy keyframe's first bytes saying `w` × `h` (as `tag`), and no more.
    fn lossy_as(tag: &[u8; 4], w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0x10, 0x02, 0x00, 0x9d, 0x01, 0x2a];
        b.extend((w as u16).to_le_bytes());
        b.extend((h as u16).to_le_bytes());
        chunk(tag, &b)
    }

    fn lossy(w: u32, h: u32) -> Vec<u8> {
        lossy_as(b"VP8 ", w, h)
    }

    /// A real lossless bitstream of a `w` × `h` picture (its `VP8L` chunk).
    fn lossless(w: u32, h: u32) -> Vec<u8> {
        let rgba = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 40) as u8, (y * 40) as u8, 90, 255]));
        let mut out = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut out).encode(rgba.as_raw(), w, h, image::ExtendedColorType::Rgba8).unwrap();
        let at = out.windows(4).position(|c| c == b"VP8L").expect("a lossless chunk");
        let len = u32::from_le_bytes(out[at + 4..at + 8].try_into().unwrap()) as usize;
        out[at..at + 8 + len + (len & 1)].to_vec()
    }

    #[test]
    fn base64_is_strict() {
        assert_eq!(b64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(b64("aGVsbG8"), Some(b"hello".to_vec()), "padding may be left off");
        assert_eq!(b64("aGVs\nbG8="), Some(b"hello".to_vec()), "whitespace is skipped");
        assert_eq!(b64("aGVsbG8-_w=="), b64("aGVsbG8+/w=="), "URL-safe too");
        assert_eq!(b64("aGV*bG8="), None, "a character of no alphabet");
        assert_eq!(b64("aG=VsbG8="), None, "padding in the middle");
        assert_eq!(b64("aGVsb"), None, "a lone character is no byte");
        assert_eq!(b64("aGVsbG8==="), None, "three pads");
        for n in 0..12 {
            let bytes: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(b64(&b64_encode(&bytes)), Some(bytes), "{n} bytes round trip");
        }
        assert_eq!(b64_encode(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn the_header_says_what_the_bytes_are() {
        assert_eq!(head(&png(40, 30)), Ok((Format::Png, Some((40, 30)))));
        assert_eq!(head(b"GIF89a\x10\x00\x08\x00rest"), Ok((Format::Gif, Some((16, 8)))));
        assert_eq!(head(b"BM\x36\x00\x00\x00"), Err(Refusal::Unknown), "a BMP: not one of the four");
        assert_eq!(head(b"hello, world"), Err(Refusal::Unknown));
        assert_eq!(head(&png_head(0, 10)), Err(Refusal::Corrupt), "zero-sized");
        assert_eq!(head(&png_head(9000, 10)), Err(Refusal::Huge(9000, 10)), "a side over the cap");
        assert_eq!(head(&png_head(8000, 8000)), Err(Refusal::Huge(8000, 8000)), "more pixels than the cap");
        assert_eq!(head(&png_head(6000, 6000)), Ok((Format::Png, Some((6000, 6000)))));
        // What `media_type` says is never asked: the bytes are a PNG.
        let (f, d, bytes) = head_b64(&b64_encode(&png(40, 30))).unwrap();
        assert_eq!((f, d), (Format::Png, Some((40, 30))));
        assert_eq!(bytes, png(40, 30).len() as u64, "its file's size");
        assert_eq!(head_b64("@@@@"), Err(Refusal::Corrupt));
    }

    #[test]
    fn a_decode_fits_its_box_in_bgra() {
        let mut red = image::RgbaImage::new(300, 200);
        for p in red.pixels_mut() {
            *p = image::Rgba([255, 0, 0, 255]);
        }
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(red).write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        let d = decode(&b64_encode(&bytes), (150, 150)).unwrap();
        assert_eq!(d.size, (150, 100), "scaled down to its box, its aspect kept");
        assert_eq!(d.bytes, 150 * 100 * 4);
        assert_eq!(&d.image.as_bytes(0).unwrap()[..4], &[0, 0, 255, 255], "BGRA, as GPUI draws it");
        let s = d.image.size(0);
        assert_eq!((s.width.0, s.height.0), (150, 100));
        // Never up.
        assert_eq!(decode(&b64_encode(&bytes), (4096, 4096)).unwrap().size, (300, 200));
    }

    #[test]
    fn bad_input_is_refused() {
        assert_eq!(decode("not base64!", (100, 100)).unwrap_err(), Refusal::Corrupt);
        assert_eq!(decode(&b64_encode(b"plain text, no image"), (100, 100)).unwrap_err(), Refusal::Unknown);
        assert_eq!(decode(&b64_encode(&png_head(20000, 20000)), (100, 100)).unwrap_err(), Refusal::Huge(20000, 20000));
        // A PNG's header, then garbage: corrupt, found as it decodes.
        let mut broken = png_head(64, 64);
        broken.extend(std::iter::repeat_n(0x5a, 200));
        assert_eq!(decode(&b64_encode(&broken), (100, 100)).unwrap_err(), Refusal::Corrupt);
        // Cut short.
        let whole = png(64, 48);
        assert_eq!(decode(&b64_encode(&whole[..whole.len() / 2]), (100, 100)).unwrap_err(), Refusal::Corrupt);
        // Under the pixel cap, but 16 bits a channel: its buffer over the
        // decoder's allocation cap, refused before it is allocated.
        crate::heap::mine();
        let deep = b64_encode(&png16_head(7000, 5000));
        let (r, rise) = crate::heap::rise(|| decode(&deep, (100, 100)));
        assert_eq!(r.unwrap_err(), Refusal::Huge(7000, 5000));
        assert!(rise < (1 << 20) as isize, "{rise} bytes at once");
    }

    /// A PNG's chunk: its length, type, data, CRC.
    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut body = kind.to_vec();
        body.extend(data);
        let mut c = !0u32;
        for &x in &body {
            c ^= u32::from(x);
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        out.extend((!c).to_be_bytes());
        out
    }

    /// A 16-bit RGBA PNG's header, `w` × `h`, and the start of its data.
    fn png16_head(w: u32, h: u32) -> Vec<u8> {
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([16, 6, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend(png_chunk(b"IHDR", &ihdr));
        out.extend(png_chunk(b"IDAT", &[0x78, 0x9c]));
        out
    }

    #[test]
    fn an_image_fits_the_column_and_320_px() {
        assert_eq!(fit((1280, 720), 700., MAX_H), (569., 320.), "capped by its height");
        assert_eq!(fit((2000, 400), 700., MAX_H), (700., 140.), "by the column");
        assert_eq!(fit((64, 32), 700., MAX_H), (64., 32.), "never scaled up");
        assert_eq!(fit((1, 100_000), 700., MAX_H), (1., 320.), "at least a pixel");
    }

    #[test]
    fn more_than_one_is_a_strip_of_one_height() {
        let s = strip(&[(760, 900), (1280, 800)], 700., MAX_H);
        assert_eq!(s[0].1, s[1].1, "one height");
        assert!(s[0].0 + GAP + s[1].0 <= 700., "in one row: {s:?}");
        assert!(s[0].1 <= MAX_H);
        assert!((s[0].0 / s[0].1 - 760. / 900.).abs() < 0.01 && (s[1].0 / s[1].1 - 1.6).abs() < 0.01, "each at its aspect");
        assert_eq!(strip(&[(40, 30), (40, 30)], 700., MAX_H), [(40., 30.), (40., 30.)], "never scaled up");
        let many = strip(&[(1000, 1000); 12], 700., MAX_H);
        assert!(many.iter().all(|x| *x == (STRIP_MIN_H, STRIP_MIN_H)), "too many for a row: at the least height, wrapping");
        assert_eq!(strip(&[(1280, 720)], 700., MAX_H), [fit((1280, 720), 700., MAX_H)], "one alone: fit");
    }

    #[test]
    fn a_reads_summary_says_its_size() {
        assert_eq!(summary("Image: /w/a b.png (1280x720, image/png, 312 KB)"), Some(("/w/a b.png", (1280, 720), 312 * 1024)));
        assert_eq!(
            summary("Image: /w/x.jpg (4000x3000, image/jpeg, 900 KB)\nNote: long edge exceeds 1568 px"),
            Some(("/w/x.jpg", (4000, 3000), 900 * 1024))
        );
        assert_eq!(summary("Image '/w/x.png' is 9000 KB; the read tool accepts"), None);
        assert_eq!(summary("1\tImage: not this"), None);
    }

    #[test]
    fn the_box_steps_with_the_column() {
        assert_eq!(Store::box_for((569., 320.), 1.), (640, 320));
        assert_eq!(Store::box_for((569., 320.), 2.), (1152, 640));
        assert_eq!(Store::box_for((600., 320.), 1.), (640, 320), "within a step: the same box");
        assert_eq!(Store::box_for((641., 320.), 1.), (768, 320));
    }

    #[test]
    fn decoded_images_are_kept_under_their_cap_least_recent_first() {
        let mut s = Store::default();
        // Each 4 MiB: sixteen fill the cap.
        let each = fake(1024, 1024);
        assert_eq!(each.bytes, 4 << 20);
        for h in 0..16u64 {
            assert!(s.start(h, false));
            s.landed(h, true, Ok(fake_of(1024, 1024, (4096, 4096))));
        }
        assert_eq!(s.thumbs(), 16);
        assert!(s.take_gone().is_empty());
        // The next frame draws 0 again: it is the most recent.
        s.frame();
        let (have, want) = s.thumb(0, (1024, 1024));
        assert!(have.is_some() && !want, "kept at its box: nothing to decode");
        s.landed(16, true, Ok(fake(1024, 1024)));
        assert_eq!(s.thumbs(), 16);
        assert!(s.thumb(1, (1024, 1024)).0.is_none(), "the least recent went");
        assert!(s.thumb(0, (1024, 1024)).0.is_some(), "the one drawn again stayed");
        assert_eq!(s.take_gone().len(), 1, "its atlas tile goes");
        assert!(s.sizes().0 <= THUMB_BYTES);
        assert_eq!(s.held().0, s.sizes().0, "its count is what it holds");
        // A smaller place: the one kept serves it, and nothing decodes.
        let (have, want) = s.thumb(0, (512, 512));
        assert!(have.is_some() && !want);
        // A bigger one: drawn meanwhile, decoded again; the old size's tile goes.
        let (have, want) = s.thumb(0, (2048, 2048));
        assert!(have.is_some() && want);
        s.landed(0, true, Ok(fake_of(2048, 2048, (4096, 4096))));
        assert_eq!(s.take_gone().len(), 1 + 3, "the old size's tile, and three least recent to make room");
        assert!(s.sizes().0 <= THUMB_BYTES);
    }

    /// Shady #155 P2-01: one image in two places at two sizes is decoded
    /// for the larger, which serves both; a smaller place never makes it
    /// smaller, so drawing both again asks nothing.
    #[test]
    fn one_image_in_two_places_is_decoded_once_for_the_larger() {
        let mut s = Store::default();
        let (small, big) = ((256, 144), (640, 360));
        let src = (1280, 720);
        assert!(s.thumb(5, small).1);
        assert!(s.start(5, false));
        s.landed(5, true, Ok(fake_of(256, 144, src)));
        assert!(!s.thumb(5, small).1, "the small place is served");
        assert!(s.thumb(5, big).1, "the big one is not");
        assert!(s.start(5, false));
        s.landed(5, true, Ok(fake_of(640, 360, src)));
        for _ in 0..3 {
            s.frame();
            assert!(!s.thumb(5, small).1 && !s.thumb(5, big).1, "both served by the larger: nothing more to decode");
        }
        // A smaller decode landing late leaves the larger.
        s.landed(5, true, Ok(fake_of(256, 144, src)));
        assert!(!s.thumb(5, big).1);
        assert_eq!(s.sizes().0, 640 * 360 * 4);
        // A source smaller than both places: decoded whole, it serves any.
        s.landed(6, true, Ok(fake_of(40, 30, (40, 30))));
        assert!(!s.thumb(6, (128, 30)).1 && !s.thumb(6, (4096, 4096)).1);
        assert_eq!(inside((1280, 720), (640, 320)), (569, 320));
        assert_eq!(inside((40, 30), (640, 320)), (40, 30), "never up");
    }

    /// What the last frame drew is never let go to make room for another
    /// (it would be asked again next frame), nor is the cap gone over.
    #[test]
    fn what_the_last_frame_drew_stays() {
        let mut s = Store::default();
        s.frame();
        for h in 0..16u64 {
            s.landed(h, true, Ok(fake(1024, 1024)));
            assert!(s.thumb(h, (1024, 1024)).0.is_some());
        }
        // All sixteen drawn this frame: a seventeenth is not taken in.
        s.landed(16, true, Ok(fake(1024, 1024)));
        assert_eq!(s.thumbs(), 16);
        assert_eq!(s.take_gone().len(), 1, "its own tile goes");
        // The next frame draws only 16 and 17: the least recent of the rest go.
        s.frame();
        assert!(s.thumb(16, (1024, 1024)).1 && s.thumb(17, (1024, 1024)).1);
        s.landed(16, true, Ok(fake(1024, 1024)));
        s.landed(17, true, Ok(fake(1024, 1024)));
        assert!(s.sizes().0 <= THUMB_BYTES);
        assert_eq!(s.take_gone().len(), 2);
        assert!(s.thumb(16, (1024, 1024)).0.is_some() && s.thumb(17, (1024, 1024)).0.is_some());
    }

    #[test]
    fn two_decodes_at_once_and_a_failure_is_not_asked_again() {
        let mut s = Store::default();
        assert!(s.start(1, false) && s.start(2, false));
        assert!(!s.start(3, false), "two under way");
        assert!(!s.thumb(1, (64, 64)).1, "under way: not asked again");
        s.landed(1, true, Err(Refusal::Corrupt));
        assert_eq!(s.failed(1), Some(Refusal::Corrupt));
        assert!(!s.thumb(1, (64, 64)).1, "failed: never asked again");
        assert!(s.start(3, false), "a place freed");
        assert_eq!(s.asked, 3);
    }

    /// Shady #155 P2-02: sources are kept by their hash under their cap,
    /// strictly: one over it is never kept, and an image tab's go last.
    #[test]
    fn sources_are_kept_under_their_cap() {
        let mut s = Store::default();
        let src = |n: u32, len: usize| data_slot(&format!("t{n}#0"), u64::from(n), Arc::from("A".repeat(len)), Some((10, 10)));
        let none = HashSet::new;
        for n in 0..4 {
            s.keep(&src(n, 10 << 20), none);
        }
        assert!(s.sizes().2 <= KEEP_BYTES);
        assert_eq!(s.held().2, s.sizes().2);
        assert!(s.source(0).is_none(), "the least recent went");
        let r = s.resolve(&gone_slot("t3#0", Gone::Retired, Some(3))).expect("kept");
        assert_eq!((r.data().map(|d| d.1), r.dims, r.bytes), (Some(3), Some((10, 10)), Some(10 << 20)), "as its row said");
        assert_eq!(r.caption.as_ref(), "10×10 · 10.0 MB · x", "its caption, made as it is resolved");
        assert!(r.line(true).is_none());
        // Kept again: nothing moves.
        let before = s.sizes().2;
        s.keep(&src(3, 10 << 20), none);
        assert_eq!(s.sizes().2, before);
        // One over the cap: never kept, and nothing goes for it.
        let huge = src(9, KEEP_BYTES + 1);
        s.keep(&huge, none);
        assert!(s.source(9).is_none());
        assert_eq!(s.sizes().2, before);
        // A tab's source goes last: the others first, then it, but never
        // past the cap.
        let mut s = Store::default();
        s.keep(&src(1, 12 << 20), none);
        s.keep(&src(2, 12 << 20), none);
        s.keep(&src(3, 12 << 20), || HashSet::from([1]));
        assert!(s.source(1).is_some() && s.source(2).is_none(), "the tab's stayed though older");
        s.keep(&src(4, KEEP_BYTES - (12 << 20) + 1), || HashSet::from([1]));
        assert!(s.source(1).is_none(), "made room for at last");
        assert!(s.sizes().2 <= KEEP_BYTES);
        assert_eq!(s.held().2, s.sizes().2);
    }

    /// Shady #155 P2-03: an image gone resolves to the image that was in
    /// its place (its hash), only: never another kept under its key.
    #[test]
    fn an_image_gone_is_only_the_one_that_was_there() {
        let mut s = Store::default();
        s.keep(&data_slot("t#0", 1, Arc::from("AAAA"), Some((4, 3))), HashSet::new);
        assert_eq!(s.resolve(&gone_slot("t#0", Gone::Retired, Some(1))).and_then(|r| r.data().map(|d| d.1)), Some(1));
        assert!(s.resolve(&gone_slot("t#0", Gone::Retired, Some(2))).is_none(), "another image was there: not kept");
        assert!(s.resolve(&gone_slot("t#0", Gone::Retired, None)).is_none(), "none known: not kept");
        assert!(s.resolve(&gone_slot("t#0", Gone::Unsupported("file".into()), None)).is_none());
        assert_eq!(
            gone_slot("t#0", Gone::Retired, Some(2)).line(false).as_deref(),
            Some("image omitted by history retention · x"),
            "the daemon's reason, its words"
        );
    }

    /// Shady #155 P2-05: a size a decode found (its header did not say it)
    /// is the slot's from then on, its caption with it.
    #[test]
    fn a_size_past_the_header_is_learned() {
        let mut s = Store::default();
        let slot = data_slot("t#0", 4, Arc::from("AAAA"), None);
        assert_eq!(s.resolve(&slot).unwrap().dims, None);
        assert!(s.start(4, false));
        assert!(s.landed(4, false, Ok(fake_of(100, 33, (300, 100)))), "news: its row did not know");
        let r = s.resolve(&slot).unwrap();
        assert_eq!(r.dims, Some((300, 100)));
        assert_eq!(r.caption.as_ref(), "300×100 · 4 B · x");
        assert!(!s.landed(4, false, Ok(fake_of(100, 33, (300, 100)))), "known: no news");
        assert!(!s.landed(5, true, Ok(fake(8, 8))), "its row knew: nothing learned");
        assert_eq!(s.resolve(&data_slot("u#0", 5, Arc::from("BBBB"), None)).unwrap().dims, None);
        // One gone, its kept source's size unknown: learned, its caption made again with it.
        let mut s = Store::default();
        s.keep(&data_slot("g#0", 7, Arc::from("CCCC"), None), HashSet::new);
        let gone = gone_slot("g#0", Gone::Retired, Some(7));
        assert_eq!(s.resolve(&gone).unwrap().caption.as_ref(), "4 B · x");
        s.landed(7, false, Ok(fake_of(30, 10, (300, 100))));
        let r = s.resolve(&gone).unwrap();
        assert_eq!((r.dims, r.caption.as_ref()), (Some((300, 100)), "300×100 · 4 B · x"));
    }

    /// Shady #155 P2-02: each viewer decodes at most its share of the
    /// viewers' cap, at the size it shows its image, a step up.
    #[test]
    fn viewers_share_their_cap() {
        let cap = VIEWER_BYTES;
        assert_eq!(Store::viewer_box((1280., 720.), 1., 1, cap), (1280, 768), "a step up each way");
        assert_eq!(Store::viewer_box((1300., 700.), 1., 1, cap), (1536, 768), "within a step: one box");
        assert_eq!(Store::viewer_box((5000., 5000.), 2., 1, cap), (FULL_EDGE, FULL_EDGE), "at most an edge");
        assert_eq!(Store::viewer_box((10000., 300.), 1., 1, cap), (FULL_EDGE, 512), "at most an edge, either way");
        for n in 1..=9 {
            let (w, h) = Store::viewer_box((4000., 2200.), 2., n, cap);
            assert!(w as usize * h as usize * 4 <= VIEWER_BYTES / n, "{n} viewers: {w}×{h}");
        }
        // The store keeps only what viewers on screen asked for last frame.
        let mut s = Store::default();
        s.frame();
        let (a, b) = ((512, 512), (1024, 1024));
        assert!(s.full(7, a).1);
        assert!(s.start(7, true));
        assert!(!s.full(7, a).1, "under way");
        s.landed_full(7, a, true, Ok(fake(512, 512)));
        assert!(s.full(7, a).0.is_some());
        // Another size for it (its pane grew): its old one stands in until the new lands, then goes.
        s.frame();
        let (stand_in, want) = s.full(7, b);
        assert!(stand_in.is_some() && want);
        assert!(s.start(7, true));
        s.landed_full(7, b, true, Ok(fake(1024, 1024)));
        assert_eq!(s.fulls(), vec![(7, b, (1024, 1024))]);
        assert_eq!(s.sizes().1, 1024 * 1024 * 4);
        assert_eq!(s.held().1, s.sizes().1);
        // The same box landing again (a late second decode): one, counted once.
        s.landed_full(7, b, true, Ok(fake(1024, 1024)));
        assert_eq!(s.fulls().len(), 1);
        assert_eq!((s.sizes().1, s.held().1), (1024 * 1024 * 4, 1024 * 1024 * 4));
        assert_eq!(s.take_gone().len(), 2, "the stand-in's tile and the first's go");
        s.frame();
        s.retain_full();
        assert!(s.fulls().is_empty(), "no viewer drew it: it goes");
        assert_eq!(s.sizes().1, 0);
        assert_eq!(s.take_gone().len(), 1, "its tile goes");
        // Landed after its viewer went: let go at once.
        assert!(s.start(8, true));
        s.landed_full(8, a, true, Ok(fake(8, 8)));
        assert!(s.fulls().is_empty());
        assert_eq!(s.take_gone().len(), 1);
    }

    /// Shady #155 P1-01: a WebP whose frame says more than its canvas is
    /// refused before any decoder sees it: nothing big is allocated.
    #[test]
    fn a_webp_frame_bigger_than_its_canvas_is_refused_before_its_decoder() {
        crate::heap::mine();
        let refused = |name: &str, file: Vec<u8>| {
            // Refused by the check itself, whatever the decoder would do.
            assert_eq!(webp_frames(&file), Err(Refusal::Corrupt), "{name}");
            let data = b64_encode(&file);
            let (r, rise) = crate::heap::rise(|| decode(&data, (64, 64)));
            assert_eq!(r.unwrap_err(), Refusal::Corrupt, "{name}");
            assert!(rise < (1 << 20) as isize, "{name}: {rise} bytes at once");
        };
        // A 1×1 canvas round a 16,383 px lossy frame: static, animated, and
        // as the chunk after an alpha chunk (read as lossy whatever it says).
        refused("static", riff(&[vp8x(0, 1, 1), lossy(16383, 16383)]));
        refused("animated", riff(&[vp8x(0x02, 1, 1), anim(), anmf(0, 0, 1, 1, &[lossy(16383, 16383)])]));
        let alpha = chunk(b"ALPH", &[0, 255]);
        refused("after alpha", riff(&[vp8x(0x12, 1, 1), anim(), anmf(0, 0, 1, 1, &[alpha, lossy_as(b"XYZW", 16383, 16383)])]));
        // Small, but not the canvas or the frame: malformed.
        refused("static lossless", riff(&[vp8x(0x10, 4, 4), lossless(8, 8)]));
        refused("frame lossless", riff(&[vp8x(0x12, 4, 4), anim(), anmf(0, 0, 4, 4, &[lossless(8, 8)])]));
        refused("frame outside", riff(&[vp8x(0x12, 4, 4), anim(), anmf(2, 0, 4, 4, &[lossless(4, 4)])]));
        let mut cut = riff(&[vp8x(0x10, 4, 4), lossless(4, 4)]);
        cut.truncate(cut.len() - 3);
        refused("a chunk past the end", cut);
        // Well formed: drawn, an animation's first frame.
        let ok = |file: Vec<u8>| {
            assert_eq!(webp_frames(&file).map(|_| ()), Ok(()));
            decode(&b64_encode(&file), (64, 64)).map(|d| (d.size, d.source))
        };
        assert_eq!(ok(riff(&[lossless(4, 4)])), Ok(((4, 4), (4, 4))), "simple");
        assert_eq!(ok(riff(&[vp8x(0x10, 4, 4), lossless(4, 4)])), Ok(((4, 4), (4, 4))), "extended");
        assert_eq!(ok(riff(&[vp8x(0x12, 4, 4), anim(), anmf(0, 0, 4, 4, &[lossless(4, 4)])])), Ok(((4, 4), (4, 4))), "animated");
    }

    /// Shady #155 R2-01: the decoder is handed only the bytes checked. His
    /// 48 bytes (a RIFF that ends after a 1×1 VP8X, and past its end a VP8
    /// header of 16,383 × 16,383, which the locked decoder reads, allocating
    /// ~384 MiB first) are refused by the check alone: never decoded here.
    /// An extended WebP with no image is refused; one with a chunk past its
    /// RIFF's end decodes as its RIFF says.
    #[test]
    fn a_webp_is_read_only_as_far_as_it_was_checked() {
        let hex = "524946461600000057454250565038580a00000000000000000000000000565038200a0000001002009d012aff3fff3f";
        let shady: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        assert_eq!(shady.len(), 48);
        assert_eq!(webp_frames(&shady).err(), Some(Refusal::Corrupt), "his 48 bytes");
        assert_eq!(webp_frames(&riff(&[vp8x(0x10, 4, 4)])).err(), Some(Refusal::Corrupt), "no image");
        // Past its end, a second bitstream: the decoder would read it and refuse the file.
        let mut file = riff(&[vp8x(0x10, 4, 4), lossless(4, 4)]);
        let end = file.len();
        file.extend(lossy(4, 4));
        assert_eq!(webp_frames(&file).map(<[u8]>::len), Ok(end), "the bytes checked: its RIFF's");
        assert_eq!(decode(&b64_encode(&file), (64, 64)).map(|d| (d.size, d.source)), Ok(((4, 4), (4, 4))));
    }

    /// Draws `places` (hash, box) in a frame of `s`, as the window does: the
    /// decodes it asks (two at once) land at once, of a `src` source.
    fn draw(s: &mut Store, places: &[(u64, (u32, u32))], src: (u32, u32)) {
        s.frame();
        let mut asked = Vec::new();
        for &(h, b) in places {
            if s.thumb(h, b).1 && s.start(h, false) {
                asked.push((h, s.decode_box(b)));
            }
        }
        for (h, b) in asked {
            let d = inside(src, b);
            s.landed(h, true, Ok(fake_of(d.0, d.1, src)));
        }
    }

    /// `places` drawn frame after frame: never over the cap, and settled
    /// (each drawn, nothing more to decode).
    fn settles(s: &mut Store, places: &[(u64, (u32, u32))], src: (u32, u32)) {
        for n in 0..60 {
            draw(s, places, src);
            assert!(s.sizes().0 <= THUMB_BYTES, "frame {n}: {} B over the cap", s.sizes().0 - THUMB_BYTES);
        }
        let asked = s.asked;
        for _ in 0..3 {
            s.frame();
            for &(h, b) in places {
                let (have, want) = s.thumb(h, b);
                assert!(have.is_some() && !want, "{h} drawn, nothing to decode");
            }
        }
        assert_eq!(s.asked, asked, "settled");
        assert_eq!(s.held().0, s.sizes().0, "its count is what it holds");
    }

    /// Shady #155 R2-04: the decoded images' cap holds with more drawn at
    /// once than it fits: each drawn smaller, all of them, settling with
    /// nothing more to decode; what the last frame drew is never over it,
    /// and frames that draw none, with no decode landing, leave it under.
    #[test]
    fn the_cap_holds_with_more_drawn_than_fit() {
        let (src, full) = ((4096, 4096), (1024, 1024));
        // 24 at 4 MiB: 96 MiB asked of 64.
        let mut s = Store::default();
        let many: Vec<(u64, (u32, u32))> = (0..24).map(|h| (h, full)).collect();
        settles(&mut s, &many, src);
        // Drawn smaller now, and others at full size: the smaller ones' big
        // decodes make the room, never a new one dropped for good.
        let mut s = Store::default();
        let first: Vec<(u64, (u32, u32))> = (0..12).map(|h| (h, full)).collect();
        settles(&mut s, &first, src);
        assert_eq!(s.sizes().0, 48 << 20, "twelve at full size");
        let mixed: Vec<(u64, (u32, u32))> = (0..12).map(|h| (h, (512, 512))).chain((12..20).map(|h| (h, full))).collect();
        settles(&mut s, &mixed, src);
        // The level falls once fewer are drawn, but not while what is drawn
        // stays near the cap's edge; a frame that draws none keeps it.
        let mut s = Store::default();
        settles(&mut s, &many, src);
        assert_eq!(s.decode_box(full), (512, 512), "24 at 4 MiB: halved");
        let asked = s.asked;
        draw(&mut s, &[], src);
        draw(&mut s, &many, src);
        assert_eq!((s.decode_box(full), s.asked), ((512, 512), asked), "a frame of none: the same level, nothing decoded again");
        let fourteen: Vec<(u64, (u32, u32))> = (0..14).map(|h| (h, full)).collect();
        settles(&mut s, &fourteen, src);
        assert_eq!(s.decode_box(full), (512, 512), "14 at 4 MiB fit, but not in half: the level stays");
        let four: Vec<(u64, (u32, u32))> = (0..4).map(|h| (h, full)).collect();
        settles(&mut s, &four, src);
        assert_eq!(s.decode_box(full), full, "four: whole again");
        for h in 0..4 {
            assert_eq!(s.thumbs.get(&h).map(|t| t.size), Some(full), "{h} decoded whole again");
        }
        // Small sources in big places: they take their own size, not their places'.
        let mut s = Store::default();
        let small: Vec<(u64, (u32, u32))> = (100..140).map(|h| (h, full)).collect();
        settles(&mut s, &small, (64, 64));
        assert_eq!(s.decode_box(full), full, "40 of 64 × 64: nowhere near the cap");
        // Drawn at full size, then more: the level rises, and the room is made
        // from those decoded bigger than it now asks.
        let mut s = Store::default();
        let fifteen: Vec<(u64, (u32, u32))> = (0..15).map(|h| (h, full)).collect();
        settles(&mut s, &fifteen, src);
        assert_eq!(s.sizes().0, 60 << 20);
        let more: Vec<(u64, (u32, u32))> = (0..24).map(|h| (h, full)).collect();
        settles(&mut s, &more, src);
        // One image in two places of a frame, the smaller drawn last: its
        // largest counts, as what it needs and what it must be.
        let mut s = Store::default();
        let two: Vec<(u64, (u32, u32))> =
            [(0, full), (0, (512, 512))].into_iter().chain((1..16).map(|h| (h, full))).chain([(16, (128, 128))]).collect();
        settles(&mut s, &two, src);
        // Of those bigger than asked, the biggest goes first.
        let mut s = Store::default();
        s.frame();
        s.thumb(1, (2048, 2048));
        s.landed(1, true, Ok(fake_of(2048, 2048, src)));
        for h in 2..14u64 {
            s.thumb(h, full);
            s.landed(h, true, Ok(fake_of(1024, 1024, src)));
        }
        assert_eq!(s.sizes().0, 64 << 20);
        s.frame();
        for h in 1..14u64 {
            s.thumb(h, (512, 512));
        }
        s.thumb(14, full);
        s.landed(14, true, Ok(fake_of(1024, 1024, src)));
        assert!(!s.thumbs.contains_key(&1) && s.thumbs.len() == 13, "the 16 MiB one made the room");
        // Seventeen at full size landing in the frame that drew them all: never over.
        let mut s = Store::default();
        s.frame();
        for h in 0..17u64 {
            s.thumb(h, full);
            s.landed(h, true, Ok(fake(1024, 1024)));
            assert!(s.sizes().0 <= THUMB_BYTES, "{h}: {} B", s.sizes().0);
        }
        // Frames that draw none: under it still, with no landing.
        s.frame();
        s.frame();
        assert!(s.sizes().0 <= THUMB_BYTES);
        assert_eq!(s.held().0, s.sizes().0);
    }

    /// Shady #155 P3-01: a panorama in a strip keeps its aspect.
    #[test]
    fn a_panorama_in_a_strip_keeps_its_aspect() {
        let s = strip(&[(8192, 128), (8192, 128)], 700., MAX_H);
        for (w, h) in &s {
            assert!(*w <= 700., "{s:?}");
            assert!((w / h - 64.).abs() < 64. * 0.1, "its aspect: {s:?}");
        }
        assert_eq!(s[0], (700., 11.));
        let mixed = strip(&[(8192, 128), (400, 300)], 700., MAX_H);
        assert!((mixed[0].0 / mixed[0].1 - 64.).abs() < 6.4 && (mixed[1].0 / mixed[1].1 - 4. / 3.).abs() < 0.05, "{mixed:?}");
    }

    #[test]
    fn an_image_is_named_by_its_path_else_its_tool() {
        use serde_json::json;
        let shot = png(4, 3);
        let img = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64_encode(&shot)}});
        let mut t = synaps_client::transcript::Transcript::new();
        t.apply_history(&[
            json!({"role": "user", "content": [img.clone(), {"type": "text", "text": "this"}]}),
            json!({"role": "assistant", "content": [{"type": "tool_use", "id": "s", "name": "screenshot", "input": {"url": "http://x"}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": "s", "content": [img]}]}),
        ]);
        let names: Vec<String> = t.items().iter().filter_map(|i| slots(i, "")).map(|s| s[0].name.to_string()).collect();
        assert_eq!(names, ["attached", "screenshot"], "no path: its tool, never its arguments");
        let tool = t.items().iter().find(|i| i.tool.is_some()).unwrap();
        let named = slots(tool, "~/w/a.png").unwrap();
        assert_eq!(named[0].caption.to_string(), format!("4×3 · {} · ~/w/a.png", size_words(shot.len() as u64)));
    }

    #[test]
    fn captions_and_lines() {
        let s = Slot {
            key: "t#0".into(),
            what: What::Coming,
            dims: Some((1280, 720)),
            bytes: Some(312 * 1024),
            name: "~/shots/a.png".into(),
            caption: "".into(),
        }
        .captioned();
        assert_eq!(s.caption.as_ref(), "1280×720 · 312 KB · ~/shots/a.png");
        assert_eq!(size_words(1_500_000), "1.4 MB");
        assert_eq!(size_words(900), "900 B");
        let url = Slot { what: What::Url("https://x/y.png".into()), ..s.clone() };
        assert_eq!(url.line(false).as_deref(), Some("image at https://x/y.png · not fetched"));
        let huge = Slot { what: What::Refused(Refusal::Huge(9000, 10)), ..s.clone() };
        assert_eq!(huge.line(false).as_deref(), Some("image too large to show: 9000×10 · ~/shots/a.png"));
        assert!(s.line(false).is_none(), "coming: its placeholder, no line");
        // Shady #155 P2-06: an image gone says why, never more.
        let gone = |why: Gone| Slot { what: What::Gone { why, was: None }, ..s.clone() }.line(false).map(|l| l.to_string());
        assert_eq!(gone(Gone::Retired).as_deref(), Some("image omitted by history retention · ~/shots/a.png"));
        assert_eq!(gone(Gone::Unsendable).as_deref(), Some("image omitted: over the image limits · ~/shots/a.png"));
        assert_eq!(gone(Gone::Missing).as_deref(), Some("image not in the history · ~/shots/a.png"));
        assert_eq!(gone(Gone::NoData).as_deref(), Some("image unavailable: its source has no data · ~/shots/a.png"));
        assert_eq!(gone(Gone::Unsupported("file".into())).as_deref(), Some("image unavailable: unsupported source “file” · ~/shots/a.png"));
        assert!(gone(Gone::Retired).is_some_and(|l| !l.contains("context")), "never a claim on the model's context");
    }

    // ── the heap trimmed after the decodes ────────────────────────────

    /// The window quiet for the whole wait.
    const QUIET: Duration = TRIM_IDLE;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_heap_is_trimmed_once_after_the_decodes_go_idle() {
        let mut t = Trim::default();
        assert_eq!(t.due(0, false, QUIET), Due::No, "no decode yet: nothing to hand back");
        let n = t.ended();
        assert_eq!(t.due(n, false, QUIET), Due::Now, "its wait over, none ended since or in flight: trimmed");
    }

    #[test]
    fn no_trim_while_decodes_keep_coming() {
        let mut t = Trim::default();
        let mut last = t.ended();
        for _ in 0..5 {
            let next = t.ended();
            assert_eq!(t.due(last, false, QUIET), Due::No, "another ended in {last}'s wait");
            last = next;
        }
        assert_eq!(t.due(last, true, QUIET), Due::No, "one in flight: its own end decides");
        let end = t.ended();
        assert_eq!(t.due(last, false, QUIET), Due::No);
        assert_eq!(t.due(end, false, QUIET), Due::Now, "the last one's wait: trimmed");
        assert_eq!(t.due(end, false, QUIET), Due::No, "once for the whole run of them");
    }

    #[test]
    fn no_second_trim_without_another_decode() {
        let mut t = Trim::default();
        let n = t.ended();
        assert_eq!(t.due(n, false, QUIET), Due::Now);
        for _ in 0..3 {
            assert_eq!(t.due(n, false, QUIET), Due::No, "nothing decoded since: nothing to hand back");
        }
        let m = t.ended();
        assert_eq!(t.due(m, false, QUIET), Due::Now, "another decode: its wait trims again");
        assert_eq!(t.due(m, false, QUIET), Due::No);
    }

    #[test]
    fn a_decode_during_the_wait_starts_it_again() {
        let mut t = Trim::default();
        let a = t.ended();
        let b = t.ended();
        assert_eq!(t.due(a, false, QUIET), Due::No, "b ended in a's wait");
        assert_eq!(t.due(b, false, QUIET), Due::Now, "b's own wait over: trimmed");
    }

    // The window active (input, a stream, motion asking for frames): the
    // UI thread allocating, whose arena glibc locks as it trims it.

    #[test]
    fn no_trim_while_the_window_is_active() {
        let mut t = Trim::default();
        let n = t.ended();
        assert_eq!(t.due(n, false, ms(0)), Due::Later(TRIM_IDLE), "the decodes idle, the window active: a wait after it");
        assert_eq!(t.due(n, false, ms(600)), Due::Later(TRIM_IDLE - ms(600)), "quiet a while: the rest of a wait");
        assert_eq!(t.due(n, false, TRIM_IDLE - ms(1)), Due::Later(ms(1)));
        assert_eq!(t.due(n, false, QUIET), Due::Now, "deferred, not spent: quiet for a wait, trimmed");
    }

    #[test]
    fn decodes_stop_the_window_scrolls_on_then_stops_one_trim() {
        let mut t = Trim::default();
        let n = t.ended();
        for k in 0..10 {
            assert_eq!(t.due(n, false, ms(7 * k)), Due::Later(TRIM_IDLE - ms(7 * k)), "still scrolling: never now");
        }
        assert_eq!(t.due(n, false, QUIET), Due::Now, "the scroll stopped a wait ago: trimmed");
        assert_eq!(t.due(n, false, QUIET), Due::No, "exactly once");
        assert_eq!(t.due(n, false, ms(0)), Due::No, "nor later, scrolling again: nothing decoded since");
    }

    #[test]
    fn a_decode_while_deferred_takes_over_the_wait() {
        let mut t = Trim::default();
        let a = t.ended();
        assert_eq!(t.due(a, false, ms(10)), Due::Later(TRIM_IDLE - ms(10)));
        let b = t.ended();
        assert_eq!(t.due(a, false, QUIET), Due::No, "b ended since: b's wait decides");
        assert_eq!(t.due(b, true, QUIET), Due::No, "one in flight: its end decides");
        assert_eq!(t.due(b, false, ms(0)), Due::Later(TRIM_IDLE));
        assert_eq!(t.due(b, false, QUIET), Due::Now);
    }

    // What makes the window active (Shady #162 R2-P2-01, -02): input as it
    // is heard, a stream landing, motion asking for its next frame or 30 Hz
    // tick; never a frame's spacing. A frame only timers asked for (a
    // clock's second, a countdown's, a beat, a caret's blink), however close
    // to the last, is not activity, and a slow frame of a scroll is.

    /// What a trace's instant is, as the window meets it.
    #[derive(Clone, Copy, Debug)]
    enum At {
        /// A frame only passive changes asked for: an elapsed clock's second,
        /// a countdown's, a fuse's step, the connection words' beat (each
        /// asks for its next); a caret's blink (the kit's, a frame alone).
        Passive,
        /// A wheel's notch (a key, a drag, a press): input, heard before any
        /// frame draws it (`Motion::active`, as the window's listener calls it).
        Wheel,
        /// A frame of a glide or spring (it asks for the next frame).
        Glide,
        /// A frame of a 30 Hz decay (it asks for the next tick).
        Decay,
    }

    /// The decode's waiter (`AppView::decode_ended`) over `trace` (instants
    /// from a start, in order), its decode ended at `end`: each check at its
    /// due, a trace's instant at the same time met before it or after
    /// (`frames_first`). When it trims, if before `until`.
    fn trims_at(trace: &[(u64, At)], end: u64, until: u64, frames_first: bool) -> Option<u64> {
        use crate::motion::{Level, Motion};
        let t0 = std::time::Instant::now();
        let m = Motion::new(t0);
        m.pin_clock();
        let meet = |x: u64, what: At| {
            let at = t0 + ms(x);
            m.set_clock(at);
            if let At::Wheel = what {
                return m.active(m.clock());
            }
            m.begin_frame(Level::Full, false, at);
            match what {
                At::Passive => {
                    m.tick_clock(at + ms(1000));
                    m.tick_at(at + ms(1000));
                    m.want_at(at + ms(1000));
                    m.words_beat(2);
                }
                At::Glide => m.want_frame(),
                _ => {
                    m.decay(Some(at - ms(100)), Duration::ZERO, ms(1000));
                }
            }
        };
        let mut t = Trim::default();
        let n = t.ended();
        let (mut check, mut i) = (ms(end) + TRIM_IDLE, 0);
        while check <= ms(until) {
            while let Some(&(x, what)) = trace.get(i).filter(|(x, _)| ms(*x) < check || (frames_first && ms(*x) == check)) {
                meet(x, what);
                i += 1;
            }
            m.set_clock(t0 + check);
            match t.due(n, false, m.quiet()) {
                Due::Now => return Some(check.as_millis() as u64),
                Due::Later(d) => check += d,
                Due::No => return None,
            }
        }
        None
    }

    /// R2-P2-01: a scroll under load, a frame every 125 ms from 10 s to
    /// 13 s, a decode ended at 10 s: active all through whatever its frame
    /// rate (its wheel's notches alone, heard; or its glide's frames, or a
    /// decay's, no input). The trim a wait after the last, whichever the
    /// check meets first.
    #[test]
    fn a_slow_scroll_holds_the_trim_whatever_its_frame_rate() {
        for what in [At::Wheel, At::Glide, At::Decay] {
            let trace: Vec<_> = (0..=24).map(|k| (10_000 + 125 * k, what)).collect();
            for first in [true, false] {
                assert_eq!(trims_at(&trace, 10_000, 60_000, first), Some(14_000), "{what:?} every 125 ms to 13 s (frames first: {first})");
            }
        }
    }

    /// R2-P2-01: the first input after a quiet spell (a wheel 10 ms before
    /// the wait is over, no frame drawn for it yet): the trim waits a wait
    /// from it. Two frames 5 ms apart that only timers asked for: nothing.
    #[test]
    fn the_first_input_after_quiet_holds_the_trim() {
        for first in [true, false] {
            assert_eq!(trims_at(&[(10_990, At::Wheel)], 10_000, 60_000, first), Some(11_990), "a wheel at 10.99 s");
            let two = [(10_990, At::Passive), (10_995, At::Passive)];
            assert_eq!(trims_at(&two, 10_000, 60_000, first), Some(11_000), "two passive frames, 5 ms apart");
        }
    }

    /// R2-P2-02: an elapsed clock and the right panel's keep-warm and expiry
    /// countdowns, each its own phase (0, 40 and 80 ms into each second),
    /// and a focused composer's caret (250 and 750 ms): two minutes of
    /// frames only passive changes asked for. The trim at the end of its
    /// wait, whichever the check meets first; and a key at 37.3 s puts a
    /// later decode's off to a wait after it, the clocks running on.
    #[test]
    fn passive_clocks_never_hold_the_trim() {
        let mut trace: Vec<_> = (0..120).flat_map(|s| [0, 40, 80, 250, 750].map(|o| (1000 * s + o, At::Passive))).collect();
        for first in [true, false] {
            assert_eq!(trims_at(&trace, 10_000, 120_000, first), Some(11_000), "the clocks alone (frames first: {first})");
        }
        trace.push((37_300, At::Wheel));
        trace.sort_by_key(|e| e.0);
        for first in [true, false] {
            assert_eq!(trims_at(&trace, 36_500, 120_000, first), Some(38_300), "a key at 37.3 s (frames first: {first})");
        }
    }

    /// A storm: 16 passive countdowns, each its own period (a second, half
    /// one, a beat) and phase, for two minutes; a scroll's notches every
    /// 100 ms from 5.2 s to 9.7 s. A decode ended at 5 s: its trim a wait
    /// after the last notch, whatever the countdowns do.
    #[test]
    fn a_storm_of_passive_countdowns_never_holds_the_trim() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut trace = Vec::new();
        for _ in 0..16 {
            let period = [1000, 500, 125][(next() % 3) as usize];
            let phase = next() % period;
            trace.extend((0..).map(|k| phase + k * period).take_while(|&t| t < 120_000).map(|t| (t, At::Passive)));
        }
        trace.sort_by_key(|e| e.0);
        let close = trace.windows(2).filter(|w| w[1].0 - w[0].0 < 20).count();
        assert!(close > 1000, "countdowns land close together: {close}");
        trace.extend((0..=45).map(|k| (5_200 + 100 * k, At::Wheel)));
        trace.sort_by_key(|e| e.0);
        for first in [true, false] {
            assert_eq!(trims_at(&trace, 5_000, 120_000, first), Some(10_700), "frames first: {first}");
        }
    }

    /// What marks the window active ([`crate::motion::Motion::busy_at`]): a
    /// frame's ask for its next (a glide, a spring), a 30 Hz decay's for its
    /// tick, a view pane's ask, input ([`crate::motion::Motion::active`],
    /// never back in time). Never a frame that only asked for a timer (a
    /// clock's second, a fuse's step, a countdown, a beat), however close
    /// to the last.
    #[test]
    fn what_marks_the_window_active() {
        use crate::motion::{Level, Motion};
        let t0 = std::time::Instant::now();
        let m = Motion::new(t0);
        m.pin_clock();
        let frame = |at| {
            m.set_clock(at);
            m.begin_frame(Level::Full, false, at);
        };
        let t1 = t0 + ms(10_000);
        for k in 0..10 {
            frame(t1 + ms(k));
            m.tick_clock(t1 + ms(1000));
            m.tick_at(t1 + ms(1000));
            m.want_at(t1 + ms(500));
            m.words_beat(2);
        }
        assert_eq!(m.busy_at(), None, "frames 1 ms apart, only timers asked for: not active");
        let t2 = t1 + ms(500);
        frame(t2);
        m.want_frame();
        m.want_frame();
        assert_eq!(m.busy_at(), Some(t2), "a glide's frame");
        let t3 = t2 + ms(5000);
        frame(t3);
        m.decay(Some(t3 - ms(100)), Duration::ZERO, ms(1000));
        assert_eq!(m.busy_at(), Some(t3), "a decay's frame (its 30 Hz tick)");
        let t4 = t3 + ms(5000);
        m.set_clock(t4);
        m.active(t4);
        assert_eq!(m.busy_at(), Some(t4), "input");
        m.active(t4 - ms(5));
        assert_eq!(m.busy_at(), Some(t4), "never back in time");
        // A view pane (Settings, Usage) drawn apart from the app's frame,
        // moving: its ask for its next frame.
        let t5 = t4 + ms(9000);
        m.set_clock(t5);
        m.in_pane(Some(0));
        m.want_frame();
        m.in_pane(None);
        assert!(m.pane_frame(0), "it asked");
        assert_eq!(m.busy_at(), Some(t5), "a pane moving");
        frame(t5 + ms(10_000));
        assert_eq!(m.busy_at(), Some(t5), "a frame alone: not");
    }
}
