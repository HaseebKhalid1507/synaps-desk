//! The PDF helper (file-viewer `p3-pdf-spike.md`, revision 3): the desk's
//! own binary, re-executed with `--pdf-helper` by `pdf_host`. `main` runs it
//! before anything else (no thread, no runtime, no settings). It reads
//! Hello, maps the fonts it is handed, locks itself down, arms the
//! allocator's cap, answers Hello, and then serves one request at a time
//! with hayro (D2). Documents come as bytes, never a path; the parent
//! closes them (the helper never evicts). No engine text crosses the pipe.

use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use hayro::hayro_interpret::font::{FontData, FontQuery};
use hayro::hayro_interpret::hayro_cmap::CidFamily;
use hayro::hayro_interpret::{InterpreterSettings, InterpreterWarning};
use hayro::hayro_syntax::object::{Array, Dict, Name, String as PdfString};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

use crate::pdf_alloc;
use crate::pdf_fonts;
use crate::pdf_proto::{self as proto, Code, Request};
use crate::pdf_sandbox;

/// The largest font file the helper maps (§6.1): the most the parent passes.
const FONT_BYTES_MAX: u64 = pdf_fonts::FILE_MAX;

/// The helper's process: `--pdf-helper`, with no other argument.
pub(crate) fn main() -> i32 {
    pdf_alloc::GLOBAL.start();
    // A parent that has gone shows as EPIPE (exit 4), never a signal.
    // SAFETY: setting a disposition.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    // SAFETY: fds 0 and 1 are the parent's pipes for the life of the
    // process; ManuallyDrop never closes them.
    let mut r = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
    let mut w = ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
    serve(&mut *r, &mut *w)
}

/// One frame: the header, then the payload only if `max` allows its kind
/// and length. `Ok(None)`: EOF before a header, the parent has gone.
fn read_frame(r: &mut impl Read, max: impl Fn(u8) -> Option<usize>) -> Result<Option<(u8, Vec<u8>)>, i32> {
    let mut h = [0u8; proto::HEADER];
    let mut got = 0;
    while got < h.len() {
        match r.read(&mut h[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(proto::EXIT_PROTOCOL),
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(proto::EXIT_PROTOCOL),
        }
    }
    let len = proto::u32_at(&h, 0) as usize;
    match max(h[4]) {
        Some(m) if len <= m => {}
        _ => return Err(proto::EXIT_PROTOCOL),
    }
    let mut p = vec![0; len];
    r.read_exact(&mut p).map_err(|_| proto::EXIT_PROTOCOL)?;
    Ok(Some((h[4], p)))
}

fn send(w: &mut impl Write, parts: &[&[u8]]) -> Result<(), i32> {
    for p in parts {
        w.write_all(p).map_err(|_| proto::EXIT_WRITE)?;
    }
    Ok(())
}

/// The helper's loop; the process's exit code.
pub(crate) fn serve(r: &mut impl Read, w: &mut impl Write) -> i32 {
    match serve_inner(r, w) {
        Ok(()) => 0,
        Err(code) => code,
    }
}

fn serve_inner(r: &mut impl Read, w: &mut impl Write) -> Result<(), i32> {
    let max_hello = proto::HELLO_FIXED + proto::FONT_ENTRY * proto::FONTS_MAX;
    let (_, p) = read_frame(r, |k| (k == proto::K_HELLO).then_some(max_hello))?.ok_or(proto::EXIT_NO_HELLO)?;
    let hello = proto::parse_hello(&p).map_err(|_| proto::EXIT_PROTOCOL)?;

    // Fonts first: mapped and their descriptors closed before the lockdown.
    let mut fonts: [Option<(FontData, u32)>; 4] = Default::default();
    let mut mapped_mask = 0u8;
    let mut mapped: Vec<(u32, u32, FontData)> = Vec::new();
    for (k, e) in hello.fonts.iter().enumerate() {
        let have = mapped.iter().find(|m| m.0 == e.handle).map(|m| (m.1, m.2.clone()));
        let got = match have {
            Some((bytes, d)) => (bytes == e.bytes).then_some(d),
            None => map_fd(e.handle as i32, e.bytes as u64).map(|m| {
                let d: FontData = Arc::new(m);
                mapped.push((e.handle, e.bytes, d.clone()));
                d
            }),
        };
        if let Some(d) = got {
            mapped_mask |= 1 << k;
            // The parent's coverage check again, on what was mapped (§6.1):
            // a collection its face doesn't cover is served nothing, so it's
            // reported missing, never drawn blank.
            let bytes: &[u8] = (*d).as_ref();
            for (c, slot) in fonts.iter_mut().enumerate() {
                if e.colls & (1 << c) != 0 && pdf_fonts::covers(bytes, e.face.into(), pdf_fonts::COLLS[c].probe) {
                    *slot = Some((d.clone(), e.face as u32));
                }
            }
        }
    }

    let mut caps = 0;
    let mut filter = 0;
    let mut failed = false;
    if hello.flags & proto::ASK_LANDLOCK != 0 {
        // P3c. Asked for and not installed: refused below.
        failed = true;
    }
    if hello.flags & proto::ASK_NPROC != 0 {
        if pdf_sandbox::nproc_zero() {
            caps |= proto::CAP_NPROC;
        } else {
            failed = true;
        }
    }
    if hello.flags & proto::ASK_SECCOMP != 0 {
        if pdf_sandbox::seccomp() {
            caps |= proto::CAP_SECCOMP | proto::CAP_NO_NEW_PRIVS;
            filter = pdf_sandbox::program_hash(std::process::id());
        } else {
            failed = true;
        }
    }
    pdf_alloc::GLOBAL.set_cap(hello.helper_bytes as usize);
    let reply = proto::HelloReply {
        version: proto::VERSION,
        engine: proto::ENGINE_HAYRO,
        landlock_abi: 0,
        caps,
        fonts: mapped_mask,
        reserved: [0; 3],
        compat: proto::COMPAT,
        filter,
    };
    send(w, &[&proto::hello_reply(&reply)])?;
    if failed {
        // A requested control that didn't install: said so, then stop.
        return Err(proto::EXIT_SETUP);
    }

    let settings = settings(fonts);
    let mut docs: Vec<Doc> = Vec::with_capacity(proto::DOCS_OPEN);
    loop {
        let Some((kind, p)) = read_frame(r, proto::ready_len)? else { return Ok(()) };
        match proto::parse_request(kind, &p).map_err(|_| proto::EXIT_PROTOCOL)? {
            Request::Quit => return Ok(()),
            Request::Open { req, doc, gen_, len } => {
                let bytes = read_chunks(r, len)?;
                // A new generation of an open document replaces it; otherwise
                // the parent must have closed one first.
                docs.retain(|d| d.id != doc);
                if docs.len() >= proto::DOCS_OPEN {
                    return Err(proto::EXIT_PROTOCOL);
                }
                match open(bytes, doc, gen_) {
                    Ok(d) => {
                        send(w, &[&proto::doc_reply(req, doc, gen_, d.flags, &d.sizes)])?;
                        docs.push(d);
                    }
                    Err(code) => send(w, &[&proto::error_reply(req, doc, gen_, proto::OP_OPEN, code)])?,
                }
            }
            Request::Render(rq) => {
                let fail = |w: &mut _, code| send(w, &[&proto::error_reply(rq.req, rq.doc, rq.gen_, proto::OP_RENDER, code)]);
                if !proto::render_args_ok(&rq) {
                    fail(w, Code::BadRequest)?;
                    continue;
                }
                let Some(d) = docs.iter_mut().find(|d| d.id == rq.doc && d.gen_ == rq.gen_) else {
                    fail(w, Code::NotOpen)?;
                    continue;
                };
                match d.render(&settings, rq.page, rq.scale, rq.box_w, rq.box_h) {
                    Ok((pw, ph, flags, rgba)) => send(w, &[&proto::pixels_head(&rq, pw, ph, flags), &rgba])?,
                    Err(code) => fail(w, code)?,
                }
            }
            Request::Close { req, doc, gen_ } => {
                docs.retain(|d| !(d.id == doc && d.gen_ == gen_));
                send(w, &[&proto::closed_reply(req)])?;
            }
        }
    }
}

/// Exactly ⌈len / 1 MiB⌉ chunks, each 1 MiB but the last.
fn read_chunks(r: &mut impl Read, len: u32) -> Result<Vec<u8>, i32> {
    let mut bytes = Vec::with_capacity(len as usize);
    for k in 0..proto::chunks(len) {
        let want = proto::chunk_len(len, k);
        match read_frame(r, |kind| (kind == proto::K_CHUNK).then_some(want))? {
            Some((_, c)) if c.len() == want => bytes.extend_from_slice(&c),
            _ => return Err(proto::EXIT_PROTOCOL),
        }
    }
    Ok(bytes)
}

// ---- fonts ---------------------------------------------------------------------------

struct Map {
    ptr: *const u8,
    len: usize,
}

// SAFETY: a read-only private mapping, never unmapped while the helper
// runs (the mapping lasts as long as the process).
unsafe impl Send for Map {}
unsafe impl Sync for Map {}

impl AsRef<[u8]> for Map {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: `len` readable bytes at `ptr`, mapped for the process's life.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

/// Maps `fd` read-only if it is a regular file of exactly `want` bytes,
/// then closes it either way.
fn map_fd(fd: i32, want: u64) -> Option<Map> {
    // SAFETY: fstat into a zeroed stat; mmap of a size checked against it;
    // close of a descriptor the parent handed over for this.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        let ok = libc::fstat(fd, &mut st) == 0
            && (st.st_mode & libc::S_IFMT) == libc::S_IFREG
            && st.st_size as u64 == want
            && want > 0
            && want <= FONT_BYTES_MAX;
        let p =
            if ok { libc::mmap(std::ptr::null_mut(), want as usize, libc::PROT_READ, libc::MAP_PRIVATE, fd, 0) } else { libc::MAP_FAILED };
        libc::close(fd);
        (p != libc::MAP_FAILED).then_some(Map { ptr: p as *const u8, len: want as usize })
    }
}

// ---- warnings as flags (§4.4) -----------------------------------------------------------

/// Set by the font resolver and the warning sink during one render.
static WARN: AtomicU32 = AtomicU32::new(0);

/// hayro resolves a font once per document, so these stay set for it.
const FONT_STICKY: u32 = proto::P_CJK_JAPAN1
    | proto::P_CJK_GB1
    | proto::P_CJK_CNS1
    | proto::P_CJK_KOREA1
    | proto::P_CID_UNRESOLVED
    | proto::P_FONT_FAILED
    | proto::P_FONT_SUBSTITUTED;

fn settings(fonts: [Option<(FontData, u32)>; 4]) -> InterpreterSettings {
    let mut s = InterpreterSettings::default();
    s.font_resolver = Arc::new(move |q| match q {
        FontQuery::Standard(s) => Some(s.get_font_data()),
        FontQuery::Fallback(f) => {
            let fam = f.character_collection.as_ref().map(|c| &c.family);
            let slot = match fam {
                Some(CidFamily::AdobeJapan1) => Some(0),
                Some(CidFamily::AdobeGB1) => Some(1),
                Some(CidFamily::AdobeCNS1) => Some(2),
                Some(CidFamily::AdobeKorea1) => Some(3),
                _ => None,
            };
            match (fam, slot) {
                (_, Some(i)) => match &fonts[i] {
                    // A supplied face stands in: characters it lacks can't be
                    // detected per glyph, so the page always says so (§6.3).
                    Some((d, face)) => {
                        WARN.fetch_or(proto::P_FONT_SUBSTITUTED, Relaxed);
                        Some((d.clone(), *face))
                    }
                    None => {
                        WARN.fetch_or(1 << i, Relaxed);
                        Some(f.pick_standard_font().get_font_data())
                    }
                },
                (Some(_), None) => {
                    WARN.fetch_or(proto::P_CID_UNRESOLVED, Relaxed);
                    Some(f.pick_standard_font().get_font_data())
                }
                (None, None) => Some(f.pick_standard_font().get_font_data()),
            }
        }
    });
    s.warning_sink = Arc::new(|w| {
        let bit = match w {
            InterpreterWarning::UnsupportedFont => proto::P_FONT_FAILED,
            InterpreterWarning::ImageDecodeFailure => proto::P_IMAGE_FAILED,
            InterpreterWarning::UnresolvedAnnotationAppearance => proto::P_ANNOT_UNRESOLVED,
            _ => 0,
        };
        WARN.fetch_or(bit, Relaxed);
    });
    s
}

// ---- documents --------------------------------------------------------------------------

/// A document and its render cache. The cache borrows the document: it is
/// declared first so it is dropped first, and the document is boxed so it
/// never moves while the cache refers to it.
struct Doc {
    cache: RenderCache<'static>,
    pdf: Box<Pdf>,
    id: u32,
    gen_: u32,
    flags: u32,
    sizes: Vec<(f32, f32)>,
    sticky: u32,
}

fn open(bytes: Vec<u8>, id: u32, gen_: u32) -> Result<Doc, Code> {
    let pdf = Pdf::new(bytes).map_err(|e| match e {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Code::Password,
        LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm) => Code::EncryptionUnsupported,
        LoadPdfError::Decryption(_) => Code::Encryption,
        _ => Code::Invalid,
    })?;
    let pages = pdf.pages();
    if pages.is_empty() {
        return Err(Code::NoPages);
    }
    if pages.len() > proto::PAGES_MAX as usize {
        return Err(Code::TooManyPages);
    }
    let sizes = pages.iter().map(|p| p.render_dimensions()).collect();
    let flags = doc_flags(&pdf);
    Ok(Doc { cache: RenderCache::new(), pdf: Box::new(pdf), id, gen_, flags, sizes, sticky: 0 })
}

impl Doc {
    fn render(
        &mut self,
        settings: &InterpreterSettings,
        page: u32,
        scale: f32,
        bw: u16,
        bh: u16,
    ) -> Result<(u16, u16, u32, Vec<u8>), Code> {
        // SAFETY: the box is never moved or dropped while `cache` (dropped
        // first) may hold references into it.
        let pdf: &'static Pdf = unsafe { &*(self.pdf.as_ref() as *const Pdf) };
        let pages = pdf.pages();
        let pg = pages.get(page as usize).ok_or(Code::NoSuchPage)?;
        let s = fit(scale, self.sizes[page as usize], bw, bh);
        WARN.store(0, Relaxed);
        let px = render(pg, &self.cache, settings, &RenderSettings::default(), &PixmapSettings { x_scale: s, y_scale: s, bg_color: WHITE });
        let seen = WARN.swap(0, Relaxed);
        self.sticky |= seen & FONT_STICKY;
        let flags = seen | self.sticky | annot_flags(pg);
        let (w, h) = (px.width(), px.height());
        if w == 0 || h == 0 || w > bw || h > bh {
            return Err(Code::EmptyRaster);
        }
        Ok((w, h, flags, px.data_as_u8_slice().to_vec()))
    }
}

/// The scale that fits the page in the box, at most the one asked for.
fn fit(scale: f32, (pw, ph): (f32, f32), bw: u16, bh: u16) -> f32 {
    let mut s = scale;
    if pw > 0.0 {
        s = s.min(bw as f32 / pw);
    }
    if ph > 0.0 {
        s = s.min(bh as f32 / ph);
    }
    s
}

fn doc_flags(pdf: &Pdf) -> u32 {
    let x = pdf.xref();
    let Some(cat) = x.get::<Dict<'_>>(x.root_id()) else { return 0 };
    let mut f = 0;
    if let Some(af) = cat.get::<Dict<'_>>(b"AcroForm") {
        if af.contains_key(b"XFA") {
            f |= proto::D_XFA;
        }
        if af.get::<bool>(b"NeedAppearances").unwrap_or(false) {
            f |= proto::D_NEED_APPEARANCES;
        }
    }
    if f & proto::D_XFA != 0 && cat.get::<bool>(b"NeedsRendering").unwrap_or(false) {
        f |= proto::D_XFA_DYNAMIC;
    }
    f
}

/// A visible annotation, or a filled field, with no appearance stream:
/// hayro draws only appearance streams, so it isn't drawn.
fn annot_flags(page: &Page<'_>) -> u32 {
    let Some(arr) = page.raw().get::<Array<'_>>(b"Annots") else { return 0 };
    for a in arr.filter_iter::<Dict<'_>>() {
        let sub = a.get::<Name<'_>>(b"Subtype");
        let sub: &[u8] = sub.as_deref().unwrap_or(b"");
        // Hidden (bit 2) or NoView (bit 6).
        if sub == b"Link" || sub == b"Popup" || a.get::<u32>(b"F").unwrap_or(0) & 0b10_0010 != 0 {
            continue;
        }
        if a.get::<Dict<'_>>(b"AP").is_some() {
            continue;
        }
        if sub != b"Widget" {
            return proto::P_ANNOT_NOT_DRAWN;
        }
        // A widget draws only its field's value: the nearest /V up the chain.
        let mut d = Some(a.clone());
        for _ in 0..16 {
            let Some(cur) = d else { break };
            if let Some(v) = has_value(&cur) {
                if v {
                    return proto::P_ANNOT_NOT_DRAWN;
                }
                break;
            }
            d = cur.get::<Dict<'_>>(b"Parent");
        }
    }
    0
}

/// None: no /V here. Some(false): an empty string, /Off or an empty array.
fn has_value(d: &Dict<'_>) -> Option<bool> {
    if !d.contains_key(b"V") {
        return None;
    }
    if let Some(s) = d.get::<PdfString<'_>>(b"V") {
        return Some(!s.as_bytes().is_empty());
    }
    if let Some(n) = d.get::<Name<'_>>(b"V") {
        return Some(&*n != b"Off");
    }
    if let Some(a) = d.get::<Array<'_>>(b"V") {
        return Some(a.filter_iter::<PdfString<'_>>().next().is_some());
    }
    Some(true)
}

#[cfg(test)]
#[path = "pdf_helper_tests.rs"]
mod tests;
