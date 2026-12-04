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
//!   asks for the next. The viewer decodes its image whole (at most
//!   [`FULL_EDGE`]) while it is on screen, and lets it go when it is not.
//! - **Kept.** Decoded images are kept by their content's hash under a
//!   byte cap ([`THUMB_BYTES`], least recently drawn first), and the
//!   sources of images drawn this run under another ([`KEEP_BYTES`]): the
//!   daemon retires old images to an `[Image omitted…]` text, and the row
//!   still shows the one this desk had. One it never had (a restart) is
//!   one line: `image no longer in context`, with its path.
//! - **Refused**, safely, as one line: base64 that does not decode, bytes
//!   that are no PNG, JPEG, GIF or WebP (whatever `media_type` says), an
//!   image over [`MAX_SIDE`] a side or [`MAX_PIXELS`], a `url` source (its
//!   URL as text, never fetched).
//!
//! At rest nothing runs: no timer, no frame. A frame draws a kept image as
//! is (a map lookup); it decodes nothing.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::transcript::{ImageSource, Item, ItemKind, READ_IMAGE};

use crate::app::{AppView, mono};
use crate::tabs::ImageTab;
use crate::theme::{Metrics, Palette};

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
/// The sources (base64) of images drawn this run, kept for when the
/// daemon retires them: while their row still has them they cost nothing
/// (the row's own). 32 MiB: at least six of the largest a `read` sends
/// (3.5 MB, 4.7 MB of base64), dozens of usual screenshots.
pub(crate) const KEEP_BYTES: usize = 32 << 20;
/// Decodes at once.
pub(crate) const FLIGHT: usize = 2;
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

/// An image decoded to be drawn.
pub(crate) struct Decoded {
    pub image: Arc<RenderImage>,
    /// Its size as decoded (device px), and its bytes.
    pub size: (u32, u32),
    pub bytes: usize,
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Decoded({}×{}, {} B)", self.size.0, self.size.1, self.bytes)
    }
}

/// Decode `data` (base64) to fit inside `max` (device px; never scaled
/// up), BGRA as GPUI draws it, its first frame (a GIF's, an animated
/// WebP's). Off the UI thread: it can take tens of ms.
pub(crate) fn decode(data: &str, max: (u32, u32)) -> Result<Decoded, Refusal> {
    let bytes = b64(data).ok_or(Refusal::Corrupt)?;
    let (f, _) = head(&bytes)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(&bytes[..]), f.image());
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| match e {
        image::ImageError::Limits(_) => Refusal::Huge(0, 0),
        _ => Refusal::Corrupt,
    })?;
    drop(bytes);
    let (w, h) = (img.width(), img.height());
    if huge(w, h) {
        return Err(Refusal::Huge(w, h));
    }
    let (mw, mh) = (max.0.max(1), max.1.max(1));
    let img = if w > mw || h > mh { img.thumbnail(mw, mh) } else { img };
    let mut rgba = img.into_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let size = rgba.dimensions();
    let bytes = rgba.as_raw().len();
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
    Ok(Decoded { image, size, bytes })
}

/// `(w, h)` drawn inside `max_w` × `max_h` (logical px): its aspect kept,
/// never scaled up, whole pixels (rounded), at least 1.
pub(crate) fn fit(dims: (u32, u32), max_w: f32, max_h: f32) -> (f32, f32) {
    let (w, h) = (dims.0.max(1) as f32, dims.1.max(1) as f32);
    let (mw, mh) = (max_w.max(1.).floor(), max_h.max(1.).floor());
    let k = (mw / w).min(mh / h).min(1.);
    ((w * k).round().clamp(1., mw), (h * k).round().clamp(1., mh))
}

/// A strip's images are at least this tall (logical px): more than fit
/// at it wrap.
pub(crate) const STRIP_MIN_H: f32 = 96.;

/// The sizes a result's images are drawn at: one alone, [`fit`]; more, a
/// strip: one height for all, as tall as the row lets them all be (never
/// over `max_h` or any one's own height), but at least [`STRIP_MIN_H`]
/// (then the strip wraps).
pub(crate) fn strip(dims: &[(u32, u32)], max_w: f32, max_h: f32) -> Vec<(f32, f32)> {
    if dims.len() <= 1 {
        return dims.iter().map(|d| fit(*d, max_w, max_h)).collect();
    }
    let aspects: Vec<f32> = dims.iter().map(|(w, h)| (*w).max(1) as f32 / (*h).max(1) as f32).collect();
    let room = max_w - GAP * (dims.len() - 1) as f32;
    let own = dims.iter().map(|d| d.1.max(1) as f32).fold(f32::INFINITY, f32::min);
    let h = (room / aspects.iter().sum::<f32>()).floor().min(max_h.floor()).min(own);
    let h = if h < STRIP_MIN_H { STRIP_MIN_H.min(max_h.floor()).min(own) } else { h }.max(1.);
    aspects.iter().map(|a| ((a * h).floor().clamp(1., max_w.max(1.).floor()), h)).collect()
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
    /// Retired by the daemon: drawn from what this desk kept, if it did.
    Omitted,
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
    /// (`kept`: this desk has its source).
    pub(crate) fn line(&self, kept: bool) -> Option<SharedString> {
        match &self.what {
            What::Omitted if !kept => Some(format!("image no longer in context · {}", self.name).into()),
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
                    what: What::Omitted,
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
                    ImageSource::Omitted => {}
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
struct Thumb {
    image: Arc<RenderImage>,
    /// The box it was decoded for (device px).
    target: (u32, u32),
    bytes: usize,
    used: u64,
}

/// A source kept, with what its row said of it.
struct Kept {
    data: Arc<str>,
    hash: u64,
    dims: Option<(u32, u32)>,
    bytes: Option<u64>,
    used: u64,
}

/// What this desk keeps of the images it drew (one per window: [`crate::app::AppView`]).
#[derive(Default)]
pub(crate) struct Store {
    /// Decoded inline images, by content hash.
    thumbs: HashMap<u64, Thumb>,
    thumb_bytes: usize,
    /// Sources of images drawn, by key.
    kept: HashMap<Arc<str>, Kept>,
    kept_bytes: usize,
    /// The viewer's whole images, by content hash: only while one is on
    /// screen.
    full: HashMap<u64, Arc<RenderImage>>,
    /// Those that would not decode.
    failed: HashMap<u64, Refusal>,
    /// Decodes under way (hash, viewer's).
    flight: HashSet<(u64, bool)>,
    tick: u64,
    /// Let go of: their atlas tiles go next ([`Store::take_gone`]).
    gone: Vec<Arc<RenderImage>>,
    /// Tests: decodes asked.
    pub(crate) asked: u64,
}

impl Store {
    /// The box an inline image is decoded for: what it is drawn at
    /// (`shown`, logical px) at `scale`, its width a step up.
    pub(crate) fn box_for(shown: (f32, f32), scale: f32) -> (u32, u32) {
        let w = (shown.0 * scale).ceil() as u32;
        let h = (shown.1 * scale).ceil() as u32;
        (w.div_ceil(STEP) * STEP, h.max(1))
    }

    /// Slot `s`'s source kept for when the daemon retires it.
    pub(crate) fn keep(&mut self, s: &Slot) {
        let Some((data, hash)) = s.data() else { return };
        let key = &s.key;
        self.tick += 1;
        if let Some(k) = self.kept.get_mut(key) {
            k.used = self.tick;
            if k.hash == hash {
                return;
            }
            self.kept_bytes -= k.data.len();
            (k.data, k.hash, k.dims, k.bytes) = (data.clone(), hash, s.dims, s.bytes);
            self.kept_bytes += data.len();
        } else {
            self.kept.insert(key.clone(), Kept { data: data.clone(), hash, dims: s.dims, bytes: s.bytes, used: self.tick });
            self.kept_bytes += data.len();
        }
        while self.kept_bytes > KEEP_BYTES && self.kept.len() > 1 {
            let Some(old) = self.kept.iter().filter(|(k, _)| *k != key).min_by_key(|(_, v)| v.used).map(|(k, _)| k.clone()) else { break };
            if let Some(v) = self.kept.remove(&old) {
                self.kept_bytes -= v.data.len();
            }
        }
    }

    /// Slot `s` as this desk has it: itself if its source is here; a
    /// retired one with the source kept for it (its size and bytes as its
    /// row said); `None`: retired and not kept.
    pub(crate) fn resolve(&self, s: &Slot) -> Option<Slot> {
        match &s.what {
            What::Omitted => self.kept.get(&s.key).map(|k| {
                Slot { what: What::Data { data: k.data.clone(), hash: k.hash }, dims: k.dims, bytes: k.bytes, ..s.clone() }.captioned()
            }),
            _ => Some(s.clone()),
        }
    }

    /// Image `hash` drawn in `target`: the one kept (at whatever size),
    /// and whether to decode it for `target` (none kept for it, none under
    /// way, it did not fail).
    pub(crate) fn thumb(&mut self, hash: u64, target: (u32, u32)) -> (Option<Arc<RenderImage>>, bool) {
        self.tick += 1;
        let tick = self.tick;
        let have = self.thumbs.get_mut(&hash).map(|t| {
            t.used = tick;
            (t.image.clone(), t.target == target)
        });
        let want = !have.as_ref().is_some_and(|h| h.1) && !self.failed.contains_key(&hash) && !self.flight.contains(&(hash, false));
        (have.map(|h| h.0), want)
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

    /// An inline decode landed.
    pub(crate) fn landed(&mut self, hash: u64, target: (u32, u32), r: Result<Decoded, Refusal>) {
        self.flight.remove(&(hash, false));
        self.tick += 1;
        match r {
            Ok(d) => {
                if let Some(old) = self.thumbs.remove(&hash) {
                    self.thumb_bytes -= old.bytes;
                    self.gone.push(old.image);
                }
                self.thumb_bytes += d.bytes;
                self.thumbs.insert(hash, Thumb { image: d.image, target, bytes: d.bytes, used: self.tick });
                while self.thumb_bytes > THUMB_BYTES && self.thumbs.len() > 1 {
                    let Some(old) = self.thumbs.iter().filter(|(h, _)| **h != hash).min_by_key(|(_, t)| t.used).map(|(h, _)| *h) else {
                        break;
                    };
                    if let Some(t) = self.thumbs.remove(&old) {
                        self.thumb_bytes -= t.bytes;
                        self.gone.push(t.image);
                    }
                }
            }
            Err(e) => {
                self.failed.insert(hash, e);
            }
        }
    }

    /// Image `hash` decoded for a row, at whatever size (the viewer's
    /// stand-in until its own lands).
    pub(crate) fn any_thumb(&self, hash: u64) -> Option<Arc<RenderImage>> {
        self.thumbs.get(&hash).map(|t| t.image.clone())
    }

    /// The viewer's whole image `hash`, and whether to decode it.
    pub(crate) fn full(&self, hash: u64) -> (Option<Arc<RenderImage>>, bool) {
        let have = self.full.get(&hash).cloned();
        let want = have.is_none() && !self.failed.contains_key(&hash) && !self.flight.contains(&(hash, true));
        (have, want)
    }

    /// The viewer's decode landed (kept only if a viewer still wants it).
    pub(crate) fn landed_full(&mut self, hash: u64, r: Result<Decoded, Refusal>, wanted: bool) {
        self.flight.remove(&(hash, true));
        match r {
            Ok(d) if wanted => {
                if let Some(old) = self.full.insert(hash, d.image) {
                    self.gone.push(old);
                }
            }
            Ok(d) => self.gone.push(d.image),
            Err(e) => {
                self.failed.insert(hash, e);
            }
        }
    }

    /// The viewer's images no viewer on screen shows go.
    pub(crate) fn retain_full(&mut self, shown: &HashSet<u64>) {
        let drop: Vec<u64> = self.full.keys().filter(|h| !shown.contains(h)).copied().collect();
        for h in drop {
            if let Some(i) = self.full.remove(&h) {
                self.gone.push(i);
            }
        }
    }

    /// The images let go of since the last call (their atlas tiles go).
    pub(crate) fn take_gone(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.gone)
    }

    /// Decoded inline images' bytes, viewer's bytes, sources kept's bytes, and how many decodes are under way.
    pub(crate) fn sizes(&self) -> (usize, usize, usize, usize) {
        let full = self.full.values().map(|i| i.as_bytes(0).map_or(0, <[u8]>::len)).sum();
        (self.thumb_bytes, full, self.kept_bytes, self.flight.len())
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
                    store.keep(s);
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
                    self.decode_thumb(data.clone(), hash, target, cx);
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

    /// Decode image `hash` for `target` off the UI thread; it lands, its
    /// row draws (and asks for the next).
    fn decode_thumb(&self, data: Arc<str>, hash: u64, target: (u32, u32), cx: &Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { decode(&data, target) }).await;
            let _ = this.update(cx, |v, cx| {
                v.images.borrow_mut().landed(hash, target, r);
                v.drop_gone(None, cx);
                cx.notify();
            });
        })
        .detach();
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
    pub(crate) fn open_image(&mut self, s: &Slot, own: bool, cx: &mut Context<Self>) {
        let Some(r) = self.images.borrow().resolve(s) else { return };
        let Some((data, hash)) = r.data() else { return };
        let label = r.name.rsplit(['/', '\\']).find(|l| !l.is_empty()).unwrap_or("Image").to_string();
        let tab = ImageTab { key: r.key.clone(), hash, data: data.clone(), dims: r.dims, caption: r.caption.to_string(), own };
        if self.model.tabs.open_image(tab, &label) {
            self.model.rail_gen += 1;
            self.reconcile(None);
        }
        cx.notify();
    }

    /// The image tab on screen in this pane (`w` × `h`, logical px): its
    /// caption over its image, the image whole (at most [`FULL_EDGE`]),
    /// a pixel a pixel, scaled down to fit and never up. Until it is
    /// decoded, its inline image stretched to that size, else a
    /// placeholder.
    pub(crate) fn render_viewer(&self, w: f32, h: f32, p: &Palette, m: &Metrics, cx: &Context<Self>) -> AnyElement {
        let Some(t) = self.model.tabs.visible().and_then(|t| t.image.clone()) else { return div().into_any_element() };
        let pad = 16.;
        let cap_h = m.mono_line + 8.;
        let (full, want) = self.images.borrow().full(t.hash);
        if want && self.images.borrow_mut().start(t.hash, true) {
            self.decode_full(t.data.clone(), t.hash, cx);
        }
        let failed = self.images.borrow().failed(t.hash);
        let pic = full.or_else(|| self.images.borrow().any_thumb(t.hash));
        let dims = t
            .dims
            .or_else(|| {
                pic.as_ref().map(|i| {
                    let s = i.size(0);
                    (s.width.0 as u32, s.height.0 as u32)
                })
            })
            .unwrap_or(UNKNOWN);
        let (iw, ih) = fit(dims, w - 2. * pad, h - cap_h - 2. * pad);
        let key = t.key.clone();
        let body = match (failed, pic) {
            (Some(e), _) => mono(e.words(), m.meta, p.dim).into_any_element(),
            (None, Some(i)) => {
                img(i).object_fit(ObjectFit::Fill).w(px(iw)).h(px(ih)).debug_selector(move || format!("viewer {key}")).into_any_element()
            }
            (None, None) => div().w(px(iw)).h(px(ih)).bg(p.well).debug_selector(move || format!("viewer-wait {key}")).into_any_element(),
        };
        v_flex()
            .size_full()
            .bg(p.canvas)
            .child(
                mono(t.caption.clone(), m.meta, p.dim)
                    .h(px(cap_h))
                    .px(px(pad))
                    .pt(px(8.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .debug_selector(|| "viewer-caption".into()),
            )
            .child(div().flex_1().min_h_0().flex().items_center().justify_center().p(px(pad)).child(body))
            .into_any_element()
    }

    /// Decode the viewer's image whole, off the UI thread.
    fn decode_full(&self, data: Arc<str>, hash: u64, cx: &Context<Self>) {
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { decode(&data, (FULL_EDGE, FULL_EDGE)) }).await;
            let _ = this.update(cx, |v, cx| {
                let wanted = v.image_tabs_shown().contains(&hash);
                v.images.borrow_mut().landed_full(hash, r, wanted);
                v.drop_gone(None, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The images the image tabs on screen show (by hash).
    pub(crate) fn image_tabs_shown(&self) -> HashSet<u64> {
        self.tabs_on_screen().filter_map(|t| t.visible()?.image.as_ref().map(|i| i.hash)).collect()
    }

    /// The viewer's images no image tab on screen shows go (after a frame
    /// that changed what is on screen: [`AppView::view_shown`]).
    pub(crate) fn release_viewer(&self, window: Option<&mut Window>, cx: &mut App) {
        let shown = self.image_tabs_shown();
        self.images.borrow_mut().retain_full(&shown);
        self.drop_gone(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::io::Cursor;
    use std::sync::Arc;

    use gpui_kit::RenderImage;

    use super::{
        Decoded, Format, GAP, KEEP_BYTES, MAX_H, Refusal, STRIP_MIN_H, Slot, Store, THUMB_BYTES, What, b64, b64_encode, decode, fit, head,
        head_b64, size_words, slots, strip, summary,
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
        let rgba = image::RgbaImage::new(w, h);
        Decoded { image: Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])), size: (w, h), bytes: (w * h * 4) as usize }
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
            s.landed(h, (1024, 1024), Ok(fake(1024, 1024)));
        }
        assert_eq!(s.thumbs(), 16);
        assert!(s.take_gone().is_empty());
        // Drawn again: 0 is the most recent.
        let (have, want) = s.thumb(0, (1024, 1024));
        assert!(have.is_some() && !want, "kept at its box: nothing to decode");
        s.landed(16, (1024, 1024), Ok(fake(1024, 1024)));
        assert_eq!(s.thumbs(), 16);
        assert!(s.thumb(1, (1024, 1024)).0.is_none(), "the least recent went");
        assert!(s.thumb(0, (1024, 1024)).0.is_some(), "the one drawn again stayed");
        assert_eq!(s.take_gone().len(), 1, "its atlas tile goes");
        assert!(s.sizes().0 <= THUMB_BYTES);
        // Another box: what it has is drawn meanwhile, and it decodes again.
        let (have, want) = s.thumb(0, (512, 512));
        assert!(have.is_some() && want);
        s.landed(0, (512, 512), Ok(fake(512, 512)));
        assert_eq!(s.take_gone().len(), 1, "the old size's tile goes");
    }

    #[test]
    fn two_decodes_at_once_and_a_failure_is_not_asked_again() {
        let mut s = Store::default();
        assert!(s.start(1, false) && s.start(2, false));
        assert!(!s.start(3, false), "two under way");
        assert!(!s.thumb(1, (64, 64)).1, "under way: not asked again");
        s.landed(1, (64, 64), Err(Refusal::Corrupt));
        assert_eq!(s.failed(1), Some(Refusal::Corrupt));
        assert!(!s.thumb(1, (64, 64)).1, "failed: never asked again");
        assert!(s.start(3, false), "a place freed");
        assert_eq!(s.asked, 3);
    }

    #[test]
    fn sources_are_kept_under_their_cap() {
        let mut s = Store::default();
        let slot = |n: u32, len: usize| {
            let data: Arc<str> = Arc::from("A".repeat(len));
            Slot {
                key: format!("t{n}#0").into(),
                what: What::Data { hash: u64::from(n), data },
                dims: Some((10, 10)),
                bytes: Some(len as u64),
                name: "x".into(),
                caption: "".into(),
            }
        };
        let omitted = |n: u32| Slot {
            key: format!("t{n}#0").into(),
            what: What::Omitted,
            dims: None,
            bytes: None,
            name: "x".into(),
            caption: "".into(),
        };
        for n in 0..4 {
            s.keep(&slot(n, 10 << 20));
        }
        assert!(s.sizes().2 <= KEEP_BYTES);
        assert!(s.resolve(&omitted(0)).is_none(), "the least recent went");
        let r = s.resolve(&omitted(3)).expect("kept");
        assert_eq!((r.data().map(|d| d.1), r.dims, r.bytes), (Some(3), Some((10, 10)), Some(10 << 20)), "as its row said");
        assert_eq!(r.caption.as_ref(), "10×10 · 10.0 MB · x", "its caption, made as it is resolved");
        assert!(r.line(true).is_none());
        assert_eq!(omitted(9).line(false).as_deref(), Some("image no longer in context · x"));
        // Kept again unchanged: nothing moves.
        let before = s.sizes().2;
        s.keep(&slot(3, 10 << 20));
        assert_eq!(s.sizes().2, before);
        // Its key with another source (a user's message rewritten in its
        // place): the new one is kept, never the old.
        let other = Slot { what: What::Data { hash: 77, data: Arc::from("B".repeat(1 << 20)) }, ..slot(3, 10 << 20) };
        s.keep(&other);
        assert_eq!(s.resolve(&omitted(3)).and_then(|r| r.data().map(|d| d.1)), Some(77));
        assert_eq!(s.sizes().2, before - (10 << 20) + (1 << 20), "its bytes, the new source's");
    }

    #[test]
    fn the_viewers_image_only_while_one_shows_it() {
        let mut s = Store::default();
        assert!(s.full(7).1);
        assert!(s.start(7, true));
        assert!(!s.full(7).1, "under way");
        s.landed_full(7, Ok(fake(64, 64)), true);
        assert!(s.full(7).0.is_some());
        s.retain_full(&HashSet::from([7]));
        assert!(s.full(7).0.is_some());
        s.retain_full(&HashSet::new());
        assert!(s.full(7).0.is_none());
        assert_eq!(s.take_gone().len(), 1, "its tile goes");
        // Landed after its viewer went: let go at once.
        assert!(s.start(8, true));
        s.landed_full(8, Ok(fake(8, 8)), false);
        assert!(s.full(8).0.is_none());
        assert_eq!(s.take_gone().len(), 1);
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
    }
}
