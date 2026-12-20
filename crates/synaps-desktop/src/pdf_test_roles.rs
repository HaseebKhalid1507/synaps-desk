//! Test roles for the PDF helper's tests: the test binary re-executed as
//! the real helper (`pdf_helper`'s code), as a misbehaving helper (the
//! protocol witnesses, p3-pdf-spike.md §4.5) or as a lockdown probe
//! (§5.1). The role is chosen by an `.init_array` entry, before libtest's
//! `main`, so nothing has written to stdout when the role starts.
//!
//! Also the PDFs the tests use, built here (no files in the tree).

use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::process::Command;
use std::time::Duration;

use crate::pdf_host::{Config, Faces};
use crate::pdf_proto::{self as proto, HelloReply};

pub(crate) const ROLE: &str = "SYNAPS_PDF_TEST_ROLE";

/// How long the fake `slow_hello` waits before its Hello.
pub(crate) const SLOW_HELLO: Duration = Duration::from_millis(150);

#[used]
#[unsafe(link_section = ".init_array")]
static ENTRY: extern "C" fn() = entry;

extern "C" fn entry() {
    let Some(role) = std::env::var_os(ROLE) else { return };
    let role = role.to_string_lossy().into_owned();
    let code = if role == "helper" {
        crate::pdf_helper::main()
    } else if let Some(c) = role.strip_prefix("fake:") {
        fake(c)
    } else if let Some(m) = role.strip_prefix("probe:") {
        probe(m)
    } else {
        99
    };
    std::process::exit(code);
}

/// The helper's settings for a role: this test binary, the role in its
/// environment, shorter deadlines, no faces (a test that wants some says
/// which). The fakes install nothing, so nothing is mandatory for them
/// unless a test says so.
pub(crate) fn config(role: &str) -> Config {
    let mut c = Config::linux();
    c.program = crate::test_exe::this_binary();
    c.args = Vec::new();
    c.env = vec![(ROLE.into(), role.into())];
    // The test binary is far larger than the desk's: its own backstop.
    c.as_backstop = 16 << 30;
    c.hello_time = Duration::from_secs(5);
    c.open_time = Duration::from_millis(1500);
    c.page_time = Duration::from_millis(1500);
    c.close_time = Duration::from_millis(1500);
    c.strand_after = Duration::from_millis(300);
    c.faces = Faces::None;
    if role != "helper" {
        c.ask = 0;
        c.mandatory = 0;
    }
    c
}

/// Runs a role directly (no parent protocol): its stdout.
pub(crate) fn run_role(role: &str, args: &[&str]) -> String {
    let out = Command::new(crate::test_exe::this_binary()).args(args).env_clear().env(ROLE, role).output().expect("the role ran");
    assert!(out.status.success(), "{role}: {:?} {}", out.status, String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).expect("utf-8")
}

// ---- PDFs -------------------------------------------------------------------------------

/// A PDF of `objs` (numbered from 1, the catalog first) with a correct xref.
pub(crate) fn build(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

pub(crate) fn stream(data: &[u8], extra: &str) -> Vec<u8> {
    let mut s = format!("<< /Length {} {extra} >>\nstream\n", data.len()).into_bytes();
    s.extend_from_slice(data);
    s.extend_from_slice(b"\nendstream");
    s
}

/// Pages of the given sizes, each with a blue square and a line of text.
pub(crate) fn pages(sizes: &[(f32, f32)]) -> Vec<u8> {
    let n = sizes.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i)).collect();
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).into_bytes(),
        stream(b"0 0 1 rg 20 20 100 100 re f BT /F1 24 Tf 30 150 Td (Hello) Tj ET", ""),
    ];
    for (w, h) in sizes {
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents 3 0 R \
                 /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>"
            )
            .into_bytes(),
        );
    }
    build(&objs)
}

pub(crate) fn letter() -> Vec<u8> {
    pages(&[(612.0, 792.0), (792.0, 612.0), (300.0, 300.0)])
}

/// Form XObjects nine deep, ten calls each: 10^9 fills (the spike's
/// `hang-render-xobject-laughs`). Opens at once, never finishes a page.
pub(crate) fn laughs() -> Vec<u8> {
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /X0 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream(b"/X0 Do", ""),
    ];
    for lv in 0..9 {
        let calls = ["/X Do"; 10].join(" ");
        objs.push(stream(
            calls.as_bytes(),
            &format!("/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /XObject << /X {} 0 R >> >>", 6 + lv),
        ));
    }
    objs.push(stream(b"0 0 1 rg 72 72 100 100 re f", "/Type /XObject /Subtype /Form /BBox [0 0 612 792]"));
    build(&objs)
}

/// One page, non-embedded Japanese text (Adobe-Japan1): no font is passed
/// in P3a, so the page warns.
pub(crate) fn japanese() -> Vec<u8> {
    let font = "<< /Type /Font /Subtype /Type0 /BaseFont /KozMinPr6N-Regular /Encoding /UniJIS-UTF16-H \
                /DescendantFonts [<< /Type /Font /Subtype /CIDFontType0 /BaseFont /KozMinPr6N-Regular \
                /CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >> \
                /FontDescriptor << /Type /FontDescriptor /FontName /KozMinPr6N-Regular /Flags 4 \
                /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 >> >>] >>";
    build(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 {font} >> >> /Contents 4 0 R >>")
            .into_bytes(),
        stream(b"BT /F1 36 Tf 72 700 Td <65E5672C8A9E> Tj ET", ""),
    ])
}

/// `n` bytes the `pattern` fake checks in order.
pub(crate) fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(pattern_byte).collect()
}

fn pattern_byte(i: usize) -> u8 {
    (i % 251) as u8
}

// ---- the misbehaving helper -----------------------------------------------------------------

fn rd(r: &mut File) -> Option<(u8, Vec<u8>)> {
    let mut h = [0u8; 5];
    r.read_exact(&mut h).ok()?;
    let mut p = vec![0; proto::u32_at(&h, 0) as usize];
    r.read_exact(&mut p).ok()?;
    Some((h[4], p))
}

/// [`rd`], one byte a read: the parent's writes come back short.
fn rd_slow(r: &mut File) -> Option<(u8, Vec<u8>)> {
    let mut one = |b: &mut [u8]| b.iter_mut().try_for_each(|x| r.read_exact(std::slice::from_mut(x)).ok());
    let mut h = [0u8; 5];
    one(&mut h)?;
    let mut p = vec![0; proto::u32_at(&h, 0) as usize];
    one(&mut p)?;
    Some((h[4], p))
}

fn wr(w: &mut File, b: &[u8]) {
    if w.write_all(b).is_err() {
        std::process::exit(4);
    }
}

fn sleep() -> ! {
    std::thread::sleep(Duration::from_secs(60));
    std::process::exit(0)
}

/// A fake's Doc reply's pages: `pages_N`, N of 612 × 792; `slivers_N`, N
/// of 612 × 1 (a viewport holds hundreds); `notes`, three;
/// `render_abort`, two; `marked_tall_`, two 612 × 792 (at Fit the first
/// fills the viewport); `marked_`, one 612 × 100 (a strip: zoomed in past
/// its sides, its rasters stay well within the viewers' bytes); else one
/// 612 × 792. `full_` first: its Pixels fill the box asked
/// (a real raster's bytes).
fn fake_pages(case: &str) -> Vec<(f32, f32)> {
    let case = case.strip_prefix("full_").unwrap_or(case);
    let n = |p: &str| case.strip_prefix(p).and_then(|n| n.parse::<usize>().ok());
    match (n("pages_"), n("slivers_")) {
        (Some(n), _) => vec![(612., 792.); n],
        (_, Some(n)) => vec![(612., 1.); n],
        _ if case == "notes" => vec![(612., 792.); 3],
        _ if case == "render_abort" => vec![(612., 792.); 2],
        _ if case.starts_with("marked_tall_") => vec![(612., 792.); 2],
        _ if case.starts_with("marked_") => vec![(612., 100.)],
        _ => vec![(612., 792.)],
    }
}

/// A `marked_` fake's marker file (R230-01): absent till [`Mark::set`],
/// gone again with it.
pub(crate) struct Mark(std::path::PathBuf);

impl Mark {
    pub(crate) fn new(name: &str) -> Mark {
        let m = Mark(std::env::temp_dir().join(format!("synaps-pdf-mark-{}-{name}", std::process::id())));
        m.clear();
        m
    }

    /// The fake `case`'s role, this marker its path.
    pub(crate) fn role(&self, case: &str) -> &'static str {
        Box::leak(format!("fake:{case}:{}", self.0.display()).into_boxed_str())
    }

    pub(crate) fn set(&self) {
        File::create(&self.0).expect("the marker");
    }

    pub(crate) fn clear(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.clear();
    }
}

/// `notes`' flags (P3b-1c-3): its Doc's.
pub(crate) const NOTES_DOC: u32 = proto::D_XFA;

/// `notes`' Pixels' flags for page `page`, its `nth` render by one helper
/// (R230-02): page 0 a document-wide one (§4.4 bit 0), page 1 a page's own
/// that its later renders replace, page 2 none.
pub(crate) fn notes_page(page: u32, nth: u32) -> u32 {
    match (page, nth) {
        (0, _) => proto::P_CJK_JAPAN1,
        (1, 1) => proto::P_IMAGE_FAILED,
        (1, _) => proto::P_ANNOT_NOT_DRAWN,
        _ => 0,
    }
}

/// A scripted helper: a Hello (wrong in the `h_` cases), then the case's
/// behaviour. Doc replies are one 612 × 792 page unless the case says
/// ([`fake_pages`]); Pixels 2 × 2, or the box (`full_`). P3b-1c-3's
/// states: `password` answers every Open so; `invalid_once` its first
/// Open `Invalid`, `render_fails_once` its first Render `EmptyRaster` (a
/// helper's own count: a Retry asks the same helper again);
/// `render_abort` aborts on a Render; `notes` answers with [`NOTES_DOC`]
/// and [`notes_page`]. R230-01: `marked_fail:PATH` answers a Render
/// `EmptyRaster` while PATH exists, `marked_abort:PATH` aborts on one
/// (`marked_tall_fail`, `marked_tall_abort` the same, its pages tall): a
/// test says when a replacement fails, across respawns, and when it
/// recovers.
fn fake(case: &str) -> i32 {
    let (mut opens, mut renders) = (0u32, 0u32);
    let mut by_page = [0u32; 3];
    // SAFETY: the parent's pipes, for the life of the process.
    let mut r = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
    let mut w = ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
    let (r, w) = (&mut *r, &mut *w);
    if rd(r).is_none() {
        return 2;
    }
    if case == "no_hello" {
        sleep();
    }
    // `slow_hello`: Hello answered after this long, then served as `ok` (G7).
    if case == "slow_hello" {
        std::thread::sleep(SLOW_HELLO);
    }
    let pid = std::process::id();
    let mut h =
        HelloReply { version: 1, engine: 1, landlock_abi: 0, caps: 0, fonts: 0, reserved: [0; 3], compat: proto::COMPAT, filter: 0 };
    match case {
        "h_version" => h.version = 2,
        "h_engine" => h.engine = 2,
        "h_build" => h.compat ^= 1,
        "h_unknown_cap" => h.caps = 1 << 6,
        "h_landlock_abi" => h.landlock_abi = 3,
        "h_landlock_cap" => h.caps = proto::CAP_LANDLOCK_FS,
        "h_filter" => {
            h.caps = proto::CAP_SECCOMP;
            h.filter = crate::pdf_sandbox::program_hash(pid) ^ 1;
        }
        "h_filter_unclaimed" => h.filter = crate::pdf_sandbox::program_hash(pid),
        "h_fonts" => h.fonts = 1,
        "h_reserved" => h.reserved = [0, 1, 0],
        "h_claims_seccomp" => {
            h.caps = proto::CAP_SECCOMP | proto::CAP_NO_NEW_PRIVS;
            h.filter = crate::pdf_sandbox::program_hash(pid);
        }
        _ => {}
    }
    wr(w, &proto::hello_reply(&h));
    if case.starts_with("h_") {
        // Any request after a refused Hello is the parent's bug: say so by
        // exiting 42 (the reaper records it).
        return if rd(r).is_some() { 42 } else { 0 };
    }
    match case {
        "exit_after_hello" => return 0,
        "stop_reading" => sleep(),
        _ => {}
    }
    if case == "pattern_slow" {
        // A one-page pipe, read a byte at a time: every write is short.
        // SAFETY: fcntl on our own stdin.
        unsafe { libc::fcntl(0, libc::F_SETPIPE_SZ, 4096) };
    }
    let mut last_req = 0;
    loop {
        let Some((k, p)) = rd(r) else { return 0 };
        // Every request's `req` is past the last one's (§4.1): a reply
        // can only ever answer the request it names.
        if matches!(k, proto::K_OPEN | proto::K_RENDER | proto::K_CLOSE) {
            let req = proto::u32_at(&p, 0);
            if req <= last_req {
                return 42;
            }
            last_req = req;
        }
        if case == "stderr_flood" {
            let block = [b'x'; 64 << 10];
            for _ in 0..256 {
                // SAFETY: a stack buffer to stderr, blocking.
                unsafe { libc::write(2, block.as_ptr().cast(), block.len()) };
            }
        }
        match k {
            proto::K_QUIT => {
                if case == "ignore_quit" {
                    sleep();
                }
                return 0;
            }
            proto::K_OPEN => {
                let (req, doc, gen_, len) = (proto::u32_at(&p, 0), proto::u32_at(&p, 4), proto::u32_at(&p, 8), proto::u32_at(&p, 12));
                if case == "early_reply" {
                    wr(w, &proto::doc_reply(req, doc, gen_, 0, &[(612.0, 792.0)]));
                    sleep();
                }
                let mut got = 0;
                while got < len as usize {
                    let c = if case == "pattern_slow" { rd_slow(r) } else { rd(r) };
                    let Some((kind, c)) = c else { return 3 };
                    // `pattern`: the document is `pattern(len)`, in order,
                    // in chunk frames of at most `CHUNK`.
                    let patterned = matches!(case, "pattern" | "pattern_slow" | "pattern_drip");
                    if patterned && (kind != proto::K_CHUNK || c.len() > proto::CHUNK) {
                        return 44;
                    }
                    if patterned && c.iter().enumerate().any(|(i, &b)| b != pattern_byte(got + i)) {
                        return 43;
                    }
                    got += c.len();
                    if case == "pattern_drip" {
                        // A chunk every 300 ms: an Open longer than its
                        // deadline, its pulls between.
                        std::thread::sleep(Duration::from_millis(300));
                    }
                }
                if case == "grandchild" || case == "setsid" {
                    // SAFETY: fork in a single-threaded process; the child
                    // only sleeps and exits.
                    let child = unsafe { libc::fork() };
                    if child == 0 {
                        if case == "setsid" {
                            // SAFETY: plain syscall.
                            unsafe { libc::setsid() };
                        }
                        // SAFETY: plain syscalls.
                        unsafe {
                            libc::sleep(60);
                            libc::_exit(0)
                        };
                    }
                    if case == "setsid" {
                        // Reported once it has left: a group kill that
                        // lands before its setsid would reach it.
                        let until = std::time::Instant::now() + Duration::from_secs(5);
                        // SAFETY: plain syscall on our own child.
                        while unsafe { libc::getsid(child) } != child && std::time::Instant::now() < until {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                    let line = format!("grandchild {child}\n");
                    // SAFETY: a buffer of its length to stderr.
                    unsafe { libc::write(2, line.as_ptr().cast(), line.len()) };
                }
                if case == "alloc_marker" || case == "abort" {
                    if case == "alloc_marker" {
                        let m = [proto::ALLOC_MARKER, b"4096\n"].concat();
                        // SAFETY: a buffer of its length to stderr.
                        unsafe { libc::write(2, m.as_ptr().cast(), m.len()) };
                    }
                    std::process::abort();
                }
                opens += 1;
                let refuse = match case {
                    "password" => Some(proto::Code::Password),
                    "invalid_once" if opens == 1 => Some(proto::Code::Invalid),
                    _ => None,
                };
                if let Some(code) = refuse {
                    wr(w, &proto::error_reply(req, doc, gen_, proto::OP_OPEN, code));
                    continue;
                }
                let flags = if case == "notes" { NOTES_DOC } else { 0 };
                let ok = proto::doc_reply(req, doc, gen_, flags, &fake_pages(case));
                if case == "stderr_forever" || case == "reply_then_stderr_forever" {
                    if case == "reply_then_stderr_forever" {
                        wr(w, &ok);
                    }
                    // stderr that never runs dry: a 1 MiB pipe kept full by
                    // five writers, so a drain that reads until EAGAIN never
                    // gets one. The parent's must still yield to the deadline
                    // and to a cancel.
                    // SAFETY: fcntl on our own stderr.
                    unsafe { libc::fcntl(2, libc::F_SETPIPE_SZ, 1 << 20) };
                    fn flood() -> ! {
                        let block = [b'y'; 64 << 10];
                        loop {
                            // SAFETY: a stack buffer to stderr, blocking.
                            unsafe { libc::write(2, block.as_ptr().cast(), block.len()) };
                        }
                    }
                    for _ in 0..4 {
                        std::thread::spawn(|| {
                            flood();
                        });
                    }
                    flood();
                }
                match case {
                    "never_reply" => sleep(),
                    "hang_doc_1" if doc == 1 => sleep(),
                    "never_reply_quiet" => {
                        // stderr at EOF: the parent stops polling it.
                        // SAFETY: closing our own stderr.
                        unsafe { libc::close(2) };
                        sleep()
                    }
                    "unknown_kind" => wr(w, &proto::header(b'z', 0)),
                    "len_4gib" => {
                        wr(w, &[0xff, 0xff, 0xff, 0xff, proto::K_DOC]);
                        sleep();
                    }
                    "stale_req" => wr(w, &proto::doc_reply(req.wrapping_sub(1), doc, gen_, 0, &[(612.0, 792.0)])),
                    "doc_zero_pages" => wr(w, &proto::doc_reply(req, doc, gen_, 0, &[])),
                    "nan_size" => wr(w, &proto::doc_reply(req, doc, gen_, 0, &[(f32::NAN, 792.0)])),
                    "extra_doc" => wr(w, &[ok.clone(), ok].concat()),
                    "exit_after_open" => {
                        wr(w, &ok);
                        // Its exit only once the test says so, after the
                        // parent is done with this reply: one byte past the
                        // protocol (or the pipe's end).
                        let _ = r.read(&mut [0u8; 1]);
                        return 0;
                    }
                    _ => wr(w, &ok),
                }
            }
            proto::K_RENDER => {
                let rq = proto::parse_request(k, &p).ok();
                let Some(proto::Request::Render(rq)) = rq else { return 3 };
                renders += 1;
                let nth = by_page.get_mut(rq.page as usize).map_or(0, |n| {
                    *n += 1;
                    *n
                });
                if case == "render_abort" {
                    std::process::abort();
                }
                let marked = |kind: &str| {
                    let (k, path) = case.split_once(':').unwrap_or((case, ""));
                    let k = k.strip_prefix("marked_").map(|k| k.strip_prefix("tall_").unwrap_or(k));
                    k == Some(kind) && std::path::Path::new(path).exists()
                };
                if marked("abort") {
                    std::process::abort();
                }
                if marked("fail") {
                    wr(w, &proto::error_reply(rq.req, rq.doc, rq.gen_, proto::OP_RENDER, proto::Code::EmptyRaster));
                    continue;
                }
                if case == "render_fails_once" && renders == 1 {
                    wr(w, &proto::error_reply(rq.req, rq.doc, rq.gen_, proto::OP_RENDER, proto::Code::EmptyRaster));
                    continue;
                }
                let flags = if case == "notes" { notes_page(rq.page, nth) } else { 0 };
                let (pw, ph) = match case {
                    "pixels_zero_wide" => (0, 2),
                    "pixels_wide" => (rq.box_w + 1, 2),
                    _ if case.starts_with("full_") => (rq.box_w, rq.box_h),
                    _ => (2, 2),
                };
                let mut f = proto::pixels_head(&rq, pw, ph, flags);
                let body = vec![255u8; 4 * pw as usize * ph as usize];
                if case == "pixels_short" {
                    f.extend_from_slice(&body[..body.len() / 2]);
                    wr(w, &f);
                    sleep();
                }
                f.extend_from_slice(&body);
                wr(w, &f);
            }
            proto::K_CLOSE => {
                if case == "close_never" {
                    sleep();
                }
                wr(w, &proto::closed_reply(proto::u32_at(&p, 0)))
            }
            _ => return 3,
        }
    }
}

// ---- the lockdown probe ----------------------------------------------------------------------

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn outcome(ok: bool) -> String {
    if ok {
        return "ok".into();
    }
    match errno() {
        libc::EPERM => "EPERM".into(),
        libc::EAGAIN => "EAGAIN".into(),
        e => format!("errno {e}"),
    }
}

/// `full`: the helper's own lockdown (NPROC 0, then seccomp); `nproc`:
/// NPROC 0 alone. Then what the process can still do, one line each.
fn probe(mode: &str) -> i32 {
    let nproc = crate::pdf_sandbox::nproc_zero();
    let sec = mode == "full" && crate::pdf_sandbox::seccomp();
    println!("setup nproc={} seccomp={}", nproc as u8, sec as u8);
    // SAFETY (the block): probing syscalls with valid or deliberately
    // impossible arguments; a forked child exits at once.
    unsafe {
        let s = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        println!("socket_inet {}", outcome(s >= 0));
        let pid = libc::fork();
        if pid == 0 {
            libc::_exit(0);
        }
        if pid > 0 {
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        println!("fork {}", outcome(pid > 0));
        if mode != "full" {
            return 0;
        }
        println!("socket_unix {}", outcome(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) >= 0));
        let mut sv = [0; 2];
        println!("socketpair {}", outcome(libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()) == 0));
        println!("clone3 {}", outcome(libc::syscall(libc::SYS_clone3, std::ptr::null::<u8>(), 0usize) >= 0));
        // A path that doesn't exist: ENOENT unfiltered, EPERM filtered.
        let none = c"/nonexistent/synaps-pdf-probe";
        println!("execve {}", outcome(libc::syscall(libc::SYS_execve, none.as_ptr(), std::ptr::null::<u8>(), std::ptr::null::<u8>()) >= 0));
        println!("truncate {}", outcome(libc::truncate(none.as_ptr(), 0) == 0));
        println!("kill_parent {}", outcome(libc::kill(libc::getppid(), 0) == 0));
        println!("kill_group {}", outcome(libc::kill(0, 0) == 0));
        println!("kill_self {}", outcome(libc::kill(libc::getpid(), 0) == 0));
        println!("ptrace {}", outcome(libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) == 0));
        println!("io_uring {}", outcome(libc::syscall(libc::SYS_io_uring_setup, 1u32, std::ptr::null::<u8>()) >= 0));
        println!("unshare {}", outcome(libc::unshare(libc::CLONE_NEWUSER) == 0));
        // No Landlock until P3c: files can still be read.
        let f = libc::open(c"/proc/self/status".as_ptr(), libc::O_RDONLY);
        println!("read_file {}", outcome(f >= 0));
    }
    0
}
