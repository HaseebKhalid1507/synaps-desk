//! The helper's own parts, in this process: framing, the font descriptors,
//! the flags it reports, and a whole session through [`serve`] with no
//! lockdown asked for (a lockdown would be this test process's).

use std::io::{self, Read};
use std::os::fd::IntoRawFd;
use std::sync::Mutex;

use hayro::hayro_interpret::font::StandardFont;

use super::*;
use crate::pdf_proto::{FontEntry, HEADER, RenderReq};
use crate::pdf_test_roles::{self as roles, build, stream};

/// `WARN` is the process's: one render at a time here.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- framing ---------------------------------------------------------------------------

/// Reads from `steps` in turn: bytes, or an error of that kind.
struct Steps(Vec<Result<Vec<u8>, io::ErrorKind>>);

impl Read for Steps {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.0.is_empty() {
            return Ok(0);
        }
        match self.0.remove(0) {
            Err(k) => Err(k.into()),
            Ok(mut b) => {
                let n = b.len().min(buf.len());
                buf[..n].copy_from_slice(&b[..n]);
                if n < b.len() {
                    self.0.insert(0, Ok(b.split_off(n)));
                }
                Ok(n)
            }
        }
    }
}

fn any(_: u8) -> Option<usize> {
    Some(100)
}

#[test]
fn a_frame_is_read_whole_or_refused() {
    let f = proto::quit_req();
    assert_eq!(read_frame(&mut Steps(vec![]), any), Ok(None), "EOF before a header: the parent has gone");
    assert_eq!(read_frame(&mut Steps(vec![Ok(f[..3].to_vec())]), any), Err(proto::EXIT_PROTOCOL), "EOF inside one");
    let mut interrupted = Steps(vec![Ok(f[..2].to_vec()), Err(io::ErrorKind::Interrupted), Ok(f[2..].to_vec())]);
    assert_eq!(read_frame(&mut interrupted, any), Ok(Some((proto::K_QUIT, vec![]))), "an interrupted read is retried");
    let mut failed = Steps(vec![Ok(f[..2].to_vec()), Err(io::ErrorKind::Other), Ok(f[2..].to_vec())]);
    assert_eq!(read_frame(&mut failed, any), Err(proto::EXIT_PROTOCOL), "any other error ends it");

    let frame = |len: usize| [proto::header(b'C', len).to_vec(), vec![7; len]].concat();
    let upto = |m: usize| move |k: u8| (k == b'C').then_some(m);
    assert_eq!(read_frame(&mut &frame(10)[..], upto(10)), Ok(Some((b'C', vec![7; 10]))));
    assert_eq!(read_frame(&mut &frame(11)[..], upto(10)), Err(proto::EXIT_PROTOCOL), "past its maximum");
    assert_eq!(read_frame(&mut &frame(1)[..], |_| None), Err(proto::EXIT_PROTOCOL), "a kind not expected");
}

// ---- fonts -----------------------------------------------------------------------------

fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("synaps-pdf-helper-{}-{name}", std::process::id()));
    std::fs::write(&p, bytes).unwrap();
    p
}

fn fd(p: &std::path::Path) -> i32 {
    std::fs::File::open(p).unwrap().into_raw_fd()
}

#[test]
fn a_font_descriptor_is_mapped_only_as_a_regular_file_of_its_size() {
    let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
    let p = temp("font", &bytes);
    let m = map_fd(fd(&p), 1000).expect("mapped");
    assert_eq!(m.as_ref(), &bytes[..]);
    assert!(map_fd(fd(&p), 999).is_none(), "another size");
    assert!(map_fd(fd(&p), 1001).is_none(), "another size");
    assert!(map_fd(fd(&std::env::temp_dir()), 1000).is_none(), "a directory");
    assert!(map_fd(-1, 1000).is_none(), "no descriptor");
    let empty = temp("empty", b"");
    assert!(map_fd(fd(&empty), 0).is_none(), "nothing to map");
    // The largest a font may be, and one byte past it (sparse files).
    let big = temp("big", b"");
    let f = std::fs::OpenOptions::new().write(true).open(&big).unwrap();
    f.set_len(FONT_BYTES_MAX).unwrap();
    assert_eq!(FONT_BYTES_MAX, 96 << 20);
    assert!(map_fd(fd(&big), FONT_BYTES_MAX).is_some(), "96 MiB");
    f.set_len(FONT_BYTES_MAX + 1).unwrap();
    assert!(map_fd(fd(&big), FONT_BYTES_MAX + 1).is_none(), "past 96 MiB");
    for p in [p, empty, big] {
        let _ = std::fs::remove_file(p);
    }
}

// ---- documents and flags ---------------------------------------------------------------

fn page_doc(catalog: &str, page: &str, content: &[u8], more: &[Vec<u8>]) -> Vec<u8> {
    let mut objs = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R {page} >>").into_bytes(),
        stream(content, ""),
    ];
    objs.extend_from_slice(more);
    build(&objs)
}

#[test]
fn the_document_flags_are_read_from_the_catalog() {
    let flags = |catalog: &str| open(page_doc(catalog, "", b"", &[]), 1, 1).map(|d| d.flags).unwrap();
    assert_eq!(flags(""), 0);
    assert_eq!(flags("/AcroForm << /Fields [] >>"), 0);
    assert_eq!(flags("/AcroForm << /XFA [] >>"), proto::D_XFA);
    assert_eq!(flags("/AcroForm << /XFA [] >> /NeedsRendering true"), proto::D_XFA | proto::D_XFA_DYNAMIC);
    assert_eq!(flags("/AcroForm << /XFA [] >> /NeedsRendering false"), proto::D_XFA);
    assert_eq!(flags("/AcroForm << /Fields [] >> /NeedsRendering true"), 0, "dynamic only with XFA");
    assert_eq!(flags("/AcroForm << /NeedAppearances true >>"), proto::D_NEED_APPEARANCES);
    assert_eq!(flags("/AcroForm << /NeedAppearances false >>"), 0);
    assert_eq!(
        flags("/AcroForm << /XFA [] /NeedAppearances true >> /NeedsRendering true"),
        proto::D_XFA | proto::D_XFA_DYNAMIC | proto::D_NEED_APPEARANCES
    );
}

#[test]
fn an_annotation_without_an_appearance_is_reported() {
    let flags = |annots: &str| {
        let d = open(page_doc("", &format!("/Annots [{annots}]"), b"", &[]), 1, 1).unwrap();
        let pages = d.pdf.pages();
        annot_flags(pages.first().unwrap())
    };
    let none = open(page_doc("", "", b"", &[]), 1, 1).unwrap();
    assert_eq!(annot_flags(none.pdf.pages().first().unwrap()), 0, "no /Annots");
    let not_drawn = proto::P_ANNOT_NOT_DRAWN;
    assert_eq!(flags("<< /Subtype /Square /Rect [0 0 9 9] >>"), not_drawn);
    assert_eq!(flags("<< /Subtype /Square /Rect [0 0 9 9] /F 4 >>"), not_drawn, "printable is visible");
    assert_eq!(flags("<< /Subtype /Square /Rect [0 0 9 9] /F 2 >>"), 0, "hidden");
    assert_eq!(flags("<< /Subtype /Square /Rect [0 0 9 9] /F 32 >>"), 0, "no view");
    assert_eq!(flags("<< /Subtype /Square /Rect [0 0 9 9] /AP << /N << >> >> >>"), 0, "it has an appearance");
    assert_eq!(flags("<< /Subtype /Link /Rect [0 0 9 9] >>"), 0, "links draw nothing");
    assert_eq!(flags("<< /Subtype /Popup /Rect [0 0 9 9] >>"), 0, "nor popups");
    assert_eq!(flags("<< /Rect [0 0 9 9] >>"), not_drawn, "no subtype");
    assert_eq!(flags("<< /Subtype /Link >> << /Subtype /Square >>"), not_drawn, "any one of them");
    // A widget only draws its field's value.
    let widget = |v: &str| flags(&format!("<< /Subtype /Widget /Rect [0 0 9 9] {v} >>"));
    assert_eq!(widget(""), 0, "no value");
    assert_eq!(widget("/V (x)"), not_drawn);
    assert_eq!(widget("/V ()"), 0, "an empty string");
    assert_eq!(widget("/V /Yes"), not_drawn);
    assert_eq!(widget("/V /Off"), 0);
    assert_eq!(widget("/V [(a)]"), not_drawn);
    assert_eq!(widget("/V []"), 0, "an empty choice");
    assert_eq!(widget("/V 5"), not_drawn, "any other value");
    assert_eq!(widget("/Parent << /V (x) >>"), not_drawn, "the field's value, up the chain");
    assert_eq!(widget("/V () /Parent << /V (x) >>"), 0, "the nearest value wins");
    assert_eq!(widget("/V (x) /AP << /N << >> >>"), 0, "it has an appearance");
}

#[test]
fn a_document_is_refused_with_the_engine_s_reason() {
    let code = |b: Vec<u8>| open(b, 1, 1).err();
    assert_eq!(code(roles::pages(&[(10.0, 10.0); 10_000])), None, "10,000 pages");
    assert_eq!(code(roles::pages(&[(10.0, 10.0); 10_001])), Some(Code::TooManyPages));
    assert_eq!(code(roles::pages(&[(10.0, 10.0); 10_002])), Some(Code::TooManyPages));
    assert_eq!(code(roles::pages(&[])), Some(Code::NoPages));
    assert_eq!(code(b"not a pdf".to_vec()), Some(Code::Invalid));
    let encrypted = |dict: &str| {
        let mut b = roles::pages(&[(10.0, 10.0)]);
        let at = b.windows(9).rposition(|w| w == b"/Root 1 0").unwrap();
        let extra = format!("/Encrypt << {dict} >> /ID [<00112233445566778899aabbccddeeff> <00112233445566778899aabbccddeeff>] ");
        let trailer = b.split_off(at);
        b.extend_from_slice(extra.as_bytes());
        b.extend_from_slice(&trailer);
        code(b)
    };
    let o = format!("<{}>", "ab".repeat(32));
    let u = format!("<{}>", "cd".repeat(32));
    assert_eq!(encrypted(&format!("/Filter /Standard /V 1 /R 2 /O {o} /U {u} /P -4")), Some(Code::Password), "the empty password fails");
    assert_eq!(encrypted(&format!("/Filter /Other /V 1 /R 2 /O {o} /U {u} /P -4")), Some(Code::EncryptionUnsupported));
    assert_eq!(encrypted(&format!("/Filter /Standard /V 1 /R 2 /U {u} /P -4")), Some(Code::Encryption), "no /O");
}

/// One page of text in a non-embedded CID font of `ordering`, then a page
/// with none.
fn cid_doc(ordering: &str) -> Vec<u8> {
    // Identity-H: the collection is the descendant's CIDSystemInfo.
    let font = format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /KozMinPr6N-Regular /Encoding /Identity-H \
         /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /KozMinPr6N-Regular \
         /CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) /Supplement 0 >> \
         /FontDescriptor << /Type /FontDescriptor /FontName /KozMinPr6N-Regular /Flags 4 \
         /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 >> >>] >>"
    );
    build(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F1 {font} >> >> /Contents 4 0 R >>")
            .into_bytes(),
        stream(b"BT /F1 36 Tf 10 100 Td <65E5672C8A9E> Tj ET", ""),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 6 0 R \
           /Resources << /Font << /F2 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>"
            .to_vec(),
        stream(b"BT /F2 24 Tf 10 100 Td (Latin) Tj ET", ""),
    ])
}

const COLLECTIONS: [(&str, u32); 4] =
    [("Japan1", proto::P_CJK_JAPAN1), ("GB1", proto::P_CJK_GB1), ("CNS1", proto::P_CJK_CNS1), ("Korea1", proto::P_CJK_KOREA1)];

fn page_flags(d: &mut Doc, s: &InterpreterSettings, page: u32) -> u32 {
    d.render(s, page, 1.0, 100, 100).unwrap().2
}

/// Each collection without a font says which; the flag stays for the
/// document (hayro resolves a font once), on a page with no CJK text too.
#[test]
fn a_missing_collection_is_named_and_stays_for_the_document() {
    let _one = one_at_a_time();
    let s = settings(Default::default());
    for (ordering, bit) in COLLECTIONS {
        let mut d = open(cid_doc(ordering), 1, 1).unwrap();
        assert_eq!(page_flags(&mut d, &s, 1), 0, "{ordering}: not yet seen");
        assert_eq!(page_flags(&mut d, &s, 0), bit, "{ordering}");
        assert_eq!(page_flags(&mut d, &s, 1), bit, "{ordering}: sticky");
    }
}

/// The engine's warnings, as flags for the page they happened on.
#[test]
fn the_engine_s_warnings_become_page_flags() {
    let _one = one_at_a_time();
    let s = settings(Default::default());
    let flags = |page: &str, content: &[u8], more: &[Vec<u8>]| {
        let mut d = open(page_doc("", page, content, more), 1, 1).unwrap();
        page_flags(&mut d, &s, 0)
    };
    assert_eq!(flags("", b"0 0 1 rg 10 10 50 50 re f", &[]), 0);
    assert_eq!(
        flags("/Resources << /Font << /F1 << /Type /Font /Subtype /Bogus >> >> >>", b"BT /F1 12 Tf 10 10 Td (a) Tj ET", &[]),
        proto::P_FONT_FAILED
    );
    // The spike's `crash-lzw-garbage`: an LZW image of noise.
    let noise: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    let image = stream(
        &noise,
        "/Type /XObject /Subtype /Image /Width 512 /Height 512 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /LZWDecode",
    );
    assert_eq!(flags("/Resources << /XObject << /Im 5 0 R >> >>", b"q 100 0 0 100 0 0 cm /Im Do Q", &[image]), proto::P_IMAGE_FAILED);
    // An appearance dictionary whose normal appearance isn't a stream.
    assert_eq!(
        flags("/Annots [<< /Type /Annot /Subtype /Square /Rect [0 0 10 10] /AP << /N 7 >> >>]", b"", &[]),
        proto::P_ANNOT_UNRESOLVED
    );
}

/// §4.4: the font flags stay set for the document, every one of them.
#[test]
fn the_sticky_flags_are_the_font_ones() {
    let font = [
        proto::P_CJK_JAPAN1,
        proto::P_CJK_GB1,
        proto::P_CJK_CNS1,
        proto::P_CJK_KOREA1,
        proto::P_CID_UNRESOLVED,
        proto::P_FONT_FAILED,
        proto::P_FONT_SUBSTITUTED,
    ];
    for bit in font {
        assert_ne!(FONT_STICKY & bit, 0, "{bit:#x}");
    }
    assert_eq!(FONT_STICKY.count_ones(), 7);
}

/// A Hello past its cap (four fonts) is refused from its header, before
/// any of its payload is read.
#[test]
fn a_hello_past_its_cap_is_refused_from_its_header() {
    let max = proto::HELLO_FIXED + proto::FONT_ENTRY * proto::FONTS_MAX;
    let mut input = proto::header(proto::K_HELLO, max + 1).to_vec();
    input.resize(HEADER + max + 1, 0);
    let mut r = io::Cursor::new(input);
    assert_eq!(serve_inner(&mut r, &mut Vec::<u8>::new()), Err(proto::EXIT_PROTOCOL));
    assert_eq!(r.position(), HEADER as u64, "nothing past the header read");
}

// ---- a whole session, in this process --------------------------------------------------

const HB: u64 = 384 << 20;

fn open_frames(req: u32, doc: u32, gen_: u32, bytes: &[u8]) -> Vec<u8> {
    let len = bytes.len() as u32;
    let mut f = proto::open_req(req, doc, gen_, len);
    for k in 0..proto::chunks(len) {
        let n = proto::chunk_len(len, k);
        f.extend_from_slice(&proto::header(proto::K_CHUNK, n));
        f.extend_from_slice(&bytes[k * proto::CHUNK..k * proto::CHUNK + n]);
    }
    f
}

fn render_frame(req: u32, doc: u32, gen_: u32) -> Vec<u8> {
    proto::render_req(&RenderReq { req, doc, gen_, page: 0, scale: 1.0, box_w: 64, box_h: 64 })
}

/// `serve` over `input`: its exit code and the frames it wrote.
fn session(input: Vec<u8>) -> (i32, Vec<(u8, Vec<u8>)>) {
    let mut out = Vec::new();
    let code = {
        let _one = one_at_a_time();
        serve(&mut &input[..], &mut out)
    };
    let mut frames = Vec::new();
    let mut b = &out[..];
    while !b.is_empty() {
        let len = proto::u32_at(b, 0) as usize;
        frames.push((b[4], b[HEADER..HEADER + len].to_vec()));
        b = &b[HEADER + len..];
    }
    (code, frames)
}

/// What each reply was: its kind, and for an error its code, for pixels
/// their flags.
fn kinds(frames: &[(u8, Vec<u8>)]) -> Vec<(u8, u32)> {
    frames
        .iter()
        .map(|(k, p)| match *k {
            proto::K_ERROR => (*k, u32::from(u16::from_le_bytes([p[13], p[14]]))),
            proto::K_PIXELS => (*k, proto::u32_at(p, 20)),
            proto::K_HELLO_R => (*k, u32::from(p[8])),
            _ => (*k, 0),
        })
        .collect()
}

#[test]
fn a_session_opens_renders_and_closes_what_the_parent_says() {
    let letter = roles::letter();
    let input = [
        proto::hello_req(0, HB, &[]),
        open_frames(1, 1, 1, &letter),
        open_frames(2, 2, 2, &letter),
        // Opening 2 kept 1; a new generation of 1 replaces it.
        render_frame(3, 1, 1),
        open_frames(4, 1, 2, &letter),
        render_frame(5, 1, 1),
        render_frame(6, 1, 2),
        // Closing 1 (generation 2) keeps 2 (generation 2 too).
        proto::close_req(7, 1, 2),
        render_frame(8, 1, 2),
        render_frame(9, 2, 2),
        proto::quit_req(),
    ]
    .concat();
    let (code, frames) = session(input);
    assert_eq!(code, 0);
    let (e, p, d) = (proto::K_ERROR, proto::K_PIXELS, proto::K_DOC);
    let (not_open, x) = (Code::NotOpen as u32, proto::K_CLOSED);
    assert_eq!(
        kinds(&frames),
        [(proto::K_HELLO_R, 0), (d, 0), (d, 0), (p, 0), (d, 0), (e, not_open), (p, 0), (x, 0), (e, not_open), (p, 0)]
    );
    let hello = &frames[0].1;
    assert_eq!(proto::u32_at(hello, 4), 0, "nothing asked, nothing installed");

    // The helper never evicts: a third document is the parent's bug.
    let input = [proto::hello_req(0, HB, &[]), open_frames(1, 1, 1, &letter), open_frames(2, 2, 1, &letter), open_frames(3, 3, 1, &letter)]
        .concat();
    assert_eq!(session(input).0, proto::EXIT_PROTOCOL);
    // A chunk short of its length.
    let input =
        [proto::hello_req(0, HB, &[]), proto::open_req(1, 1, 1, 10), proto::header(proto::K_CHUNK, 9).to_vec(), vec![0; 9]].concat();
    assert_eq!(session(input).0, proto::EXIT_PROTOCOL);
    assert_eq!(session(Vec::new()).0, proto::EXIT_NO_HELLO);
}

/// Fonts: each entry mapped once per descriptor, reported by entry, and
/// served to the collections it names; four entries, Hello's largest.
/// (The fixture collection's JP face for Japan1, its KR face for GB1 and
/// CNS1: each covers those.)
#[test]
fn fonts_are_mapped_once_reported_and_served_by_collection() {
    let p = crate::pdf_fonts::fixture("cjk-sans.ttc");
    let (a, other) = (fd(&p), fd(&p));
    let dir = fd(&std::env::temp_dir());
    let n = std::fs::metadata(&p).unwrap().len() as u32;
    let fonts = [
        FontEntry { handle: a as u32, colls: 0b0001, face: 0, bytes: n },
        // The same descriptor again, its other face: mapped once.
        FontEntry { handle: a as u32, colls: 0b0110, face: 1, bytes: n },
        FontEntry { handle: dir as u32, colls: 0b1000, face: 1, bytes: n },
        FontEntry { handle: other as u32, colls: 0b1000, face: 1, bytes: n + 1 },
    ];
    let mut input = proto::hello_req(0, HB, &fonts);
    let mut req = 0;
    for (k, (ordering, _)) in COLLECTIONS.iter().enumerate() {
        req += 1;
        input.extend(open_frames(req, k as u32 + 1, 1, &cid_doc(ordering)));
        req += 1;
        input.extend(render_frame(req, k as u32 + 1, 1));
        req += 1;
        input.extend(proto::close_req(req, k as u32 + 1, 1));
    }
    input.extend(proto::quit_req());
    let (code, frames) = session(input);
    assert_eq!(code, 0);
    assert_eq!(frames[0].0, proto::K_HELLO_R);
    assert_eq!(frames[0].1[8], 0b0011, "entries 0 and 1 mapped; a directory and a wrong size not");
    let subst = proto::P_FONT_SUBSTITUTED;
    // (Whether the engine could use the face is another bit.)
    let pixels: Vec<u32> = kinds(&frames).into_iter().filter(|k| k.0 == proto::K_PIXELS).map(|k| k.1 & (subst | 0b1111)).collect();
    assert_eq!(pixels, [subst, subst, subst, proto::P_CJK_KOREA1]);
}

/// The parent's coverage check again, on what was mapped (§6.1): a face
/// is served only to the collections whose probe it covers, the rest
/// reported missing, though it was mapped. Helvetica covers none; the JP
/// face, Japan1's alone.
#[test]
fn a_mapped_face_is_served_only_to_the_collections_it_covers() {
    let (face, _) = StandardFont::Helvetica.get_font_data();
    let bytes: &[u8] = (*face).as_ref();
    let p = temp("latin", bytes);
    let jp = crate::pdf_fonts::fixture("cjk-sans.ttc");
    let fonts = [
        FontEntry { handle: fd(&p) as u32, colls: 0b1111, face: 0, bytes: bytes.len() as u32 },
        FontEntry { handle: fd(&jp) as u32, colls: 0b1111, face: 0, bytes: std::fs::metadata(&jp).unwrap().len() as u32 },
    ];
    for (k, f) in fonts.iter().enumerate() {
        let mut input = proto::hello_req(0, HB, std::slice::from_ref(f));
        let mut req = 0;
        for (d, (ordering, _)) in COLLECTIONS.iter().enumerate() {
            req += 1;
            input.extend(open_frames(req, d as u32 + 1, 1, &cid_doc(ordering)));
            req += 1;
            input.extend(render_frame(req, d as u32 + 1, 1));
            req += 1;
            input.extend(proto::close_req(req, d as u32 + 1, 1));
        }
        input.extend(proto::quit_req());
        let (code, frames) = session(input);
        assert_eq!((code, frames[0].1[8]), (0, 1), "entry {k}: mapped");
        let subst = proto::P_FONT_SUBSTITUTED;
        let pixels: Vec<u32> = kinds(&frames).into_iter().filter(|k| k.0 == proto::K_PIXELS).map(|k| k.1 & (subst | 0b1111)).collect();
        let want = if k == 0 {
            vec![proto::P_CJK_JAPAN1, proto::P_CJK_GB1, proto::P_CJK_CNS1, proto::P_CJK_KOREA1]
        } else {
            vec![subst, proto::P_CJK_GB1, proto::P_CJK_CNS1, proto::P_CJK_KOREA1]
        };
        assert_eq!(pixels, want, "entry {k}");
    }
    let _ = std::fs::remove_file(p);
}

/// A page too thin for one pixel row at the box's scale (the spike's
/// `oversize-thin`) is an empty raster, never a zero-sized one.
#[test]
fn a_sliver_of_a_page_is_an_empty_raster() {
    let _one = one_at_a_time();
    let s = settings(Default::default());
    for size in [(14400.0, 1.0), (1.0, 14400.0)] {
        let mut d = open(roles::pages(&[size]), 1, 1).unwrap();
        assert_eq!(d.render(&s, 0, 1.0, 100, 100).err(), Some(Code::EmptyRaster), "{size:?}");
    }
}
