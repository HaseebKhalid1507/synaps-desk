//! The PDF helper's wire protocol (file-viewer `p3-pdf-spike.md` §4,
//! revision 3): byte-exact frames, both directions, and the parent's staged
//! reader. Pure: no I/O, no process. The helper (`pdf_helper`) and the
//! parent (`pdf_host`) both build on it, and the protocol fuzz target
//! (`fuzz/pdf_proto`) drives [`Decoder`] with arbitrary bytes.
//!
//! Every frame is `len: u32 | kind: u8 | payload`: `len` counts payload
//! bytes only; integers and `f32` are little-endian, fields packed in order.

pub(crate) const VERSION: u16 = 1;
/// The one engine (D2): hayro.
pub(crate) const ENGINE_HAYRO: u8 = 1;
/// The compatibility signature a helper reports (N199-02): the desk's
/// version, the engine's and the protocol's. Not a build identity: two
/// builds of one version share it. What pins the build on Linux is the
/// launch itself (`/proc/self/exe`, the running inode).
pub(crate) const COMPAT: u64 = fnv1a64(concat!("synaps-desktop ", env!("CARGO_PKG_VERSION"), "; hayro 0.10.0; pdf protocol 1").as_bytes());

pub(crate) const HEADER: usize = 5;
pub(crate) const CHUNK: usize = 1 << 20;
pub(crate) const DOC_MAX: u32 = 64 << 20;
pub(crate) const PAGES_MAX: u32 = 10_000;
pub(crate) const DOCS_OPEN: usize = 2;
pub(crate) const BOX_MAX: u16 = 4096;
pub(crate) const SCALE_MAX: f32 = 64.0;
pub(crate) const FONTS_MAX: usize = 4;
/// PDF's own page limit, a side, in points.
pub(crate) const PAGE_PT_MAX: f32 = 14_400.0;
/// The helper's cap on requested allocations, as Hello may set it.
pub(crate) const HELPER_BYTES_MIN: u64 = 16 << 20;
pub(crate) const HELPER_BYTES_MAX: u64 = 2 << 30;

// Parent → helper.
pub(crate) const K_HELLO: u8 = b'H';
pub(crate) const K_OPEN: u8 = b'O';
pub(crate) const K_CHUNK: u8 = b'C';
pub(crate) const K_RENDER: u8 = b'R';
pub(crate) const K_CLOSE: u8 = b'X';
pub(crate) const K_QUIT: u8 = b'Q';
// Helper → parent.
pub(crate) const K_HELLO_R: u8 = b'h';
pub(crate) const K_DOC: u8 = b'd';
pub(crate) const K_PIXELS: u8 = b'p';
pub(crate) const K_ERROR: u8 = b'e';
pub(crate) const K_CLOSED: u8 = b'x';

pub(crate) const HELLO_FIXED: usize = 13;
pub(crate) const FONT_ENTRY: usize = 12;
pub(crate) const OPEN_LEN: usize = 16;
pub(crate) const RENDER_LEN: usize = 24;
pub(crate) const CLOSE_LEN: usize = 12;
pub(crate) const HELLO_R_LEN: usize = 28;
pub(crate) const DOC_FIXED: usize = 20;
pub(crate) const PIXELS_FIXED: usize = 24;
pub(crate) const ERROR_LEN: usize = 15;
pub(crate) const CLOSED_LEN: usize = 4;
/// 80,020 bytes.
pub(crate) const DOC_LEN_MAX: usize = DOC_FIXED + 8 * PAGES_MAX as usize;

// Hello's `flags` (what the parent asks the helper to install).
pub(crate) const ASK_LANDLOCK: u16 = 1 << 0;
pub(crate) const ASK_SECCOMP: u16 = 1 << 1;
pub(crate) const ASK_NPROC: u16 = 1 << 2;
pub(crate) const ASK_KNOWN: u16 = ASK_LANDLOCK | ASK_SECCOMP | ASK_NPROC;

// Hello's reply `caps` (what the helper installed).
pub(crate) const CAP_LANDLOCK_FS: u32 = 1 << 0;
pub(crate) const CAP_LANDLOCK_TCP: u32 = 1 << 1;
pub(crate) const CAP_LANDLOCK_SCOPES: u32 = 1 << 2;
pub(crate) const CAP_NO_NEW_PRIVS: u32 = 1 << 3;
pub(crate) const CAP_SECCOMP: u32 = 1 << 4;
pub(crate) const CAP_NPROC: u32 = 1 << 5;
pub(crate) const CAPS_KNOWN: u32 = CAP_LANDLOCK_FS | CAP_LANDLOCK_TCP | CAP_LANDLOCK_SCOPES | CAP_NO_NEW_PRIVS | CAP_SECCOMP | CAP_NPROC;

// Doc flags.
pub(crate) const D_XFA: u32 = 1 << 0;
pub(crate) const D_XFA_DYNAMIC: u32 = 1 << 1;
pub(crate) const D_NEED_APPEARANCES: u32 = 1 << 2;
pub(crate) const D_KNOWN: u32 = D_XFA | D_XFA_DYNAMIC | D_NEED_APPEARANCES;

// Pixels flags (§4.4).
pub(crate) const P_CJK_JAPAN1: u32 = 1 << 0;
pub(crate) const P_CJK_GB1: u32 = 1 << 1;
pub(crate) const P_CJK_CNS1: u32 = 1 << 2;
pub(crate) const P_CJK_KOREA1: u32 = 1 << 3;
pub(crate) const P_CID_UNRESOLVED: u32 = 1 << 4;
pub(crate) const P_FONT_FAILED: u32 = 1 << 5;
pub(crate) const P_IMAGE_FAILED: u32 = 1 << 6;
pub(crate) const P_ANNOT_NOT_DRAWN: u32 = 1 << 7;
pub(crate) const P_ANNOT_UNRESOLVED: u32 = 1 << 8;
pub(crate) const P_FONT_SUBSTITUTED: u32 = 1 << 9;
pub(crate) const P_KNOWN: u32 = (P_FONT_SUBSTITUTED << 1) - 1;

/// An Error's operation.
pub(crate) const OP_OPEN: u8 = 1;
pub(crate) const OP_RENDER: u8 = 2;

/// An Error's code; no engine text crosses the pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Code {
    Invalid = 1,
    Password = 2,
    Encryption = 3,
    EncryptionUnsupported = 4,
    NoPages = 5,
    TooManyPages = 6,
    NotOpen = 7,
    NoSuchPage = 8,
    EmptyRaster = 9,
    BadRequest = 10,
}

impl Code {
    /// A code this operation may answer with; anything else is a violation.
    pub(crate) fn for_op(op: u8, v: u16) -> Option<Code> {
        use Code::*;
        let c = match v {
            1 => Invalid,
            2 => Password,
            3 => Encryption,
            4 => EncryptionUnsupported,
            5 => NoPages,
            6 => TooManyPages,
            7 => NotOpen,
            8 => NoSuchPage,
            9 => EmptyRaster,
            10 => BadRequest,
            _ => return None,
        };
        let open = v <= 6;
        match op {
            OP_OPEN if open => Some(c),
            OP_RENDER if !open => Some(c),
            _ => None,
        }
    }
}

// Exit codes the helper uses; none is a reply.
pub(crate) const EXIT_NO_HELLO: i32 = 2;
pub(crate) const EXIT_PROTOCOL: i32 = 3;
pub(crate) const EXIT_WRITE: i32 = 4;
pub(crate) const EXIT_SETUP: i32 = 5;

/// The allocator's refusal marker on the helper's stderr (`pdf_alloc`): how
/// the parent tells its refusal from the kernel's.
pub(crate) const ALLOC_MARKER: &[u8] = b"pdf-helper: heap cap refused ";

pub(crate) const fn fnv1a64(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < b.len() {
        h ^= b[i] as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

pub(crate) fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}
pub(crate) fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}
pub(crate) fn u64_at(p: &[u8], i: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&p[i..i + 8]);
    u64::from_le_bytes(b)
}

/// A frame's 5-byte header.
pub(crate) fn header(kind: u8, len: usize) -> [u8; HEADER] {
    let mut h = [0u8; HEADER];
    h[..4].copy_from_slice(&(len as u32).to_le_bytes());
    h[4] = kind;
    h
}

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(HEADER + payload.len());
    f.extend_from_slice(&header(kind, payload.len()));
    f.extend_from_slice(payload);
    f
}

fn words(vs: &[u32]) -> Vec<u8> {
    vs.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A font the parent passes (§6.2): an inherited descriptor, the
/// collections it serves (bits: Japan1, GB1, CNS1, Korea1), the face index
/// and the size the parent saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FontEntry {
    pub handle: u32,
    pub colls: u8,
    pub face: u16,
    pub bytes: u32,
}

// ---- parent → helper -------------------------------------------------------------

pub(crate) fn hello_req(flags: u16, helper_bytes: u64, fonts: &[FontEntry]) -> Vec<u8> {
    let mut p = Vec::with_capacity(HELLO_FIXED + FONT_ENTRY * fonts.len());
    p.extend_from_slice(&VERSION.to_le_bytes());
    p.extend_from_slice(&flags.to_le_bytes());
    p.extend_from_slice(&helper_bytes.to_le_bytes());
    p.push(fonts.len() as u8);
    for f in fonts {
        p.extend_from_slice(&f.handle.to_le_bytes());
        p.push(f.colls);
        p.push(0);
        p.extend_from_slice(&f.face.to_le_bytes());
        p.extend_from_slice(&f.bytes.to_le_bytes());
    }
    frame(K_HELLO, &p)
}

pub(crate) fn open_req(req: u32, doc: u32, gen_: u32, len: u32) -> Vec<u8> {
    frame(K_OPEN, &words(&[req, doc, gen_, len]))
}

pub(crate) fn render_req(r: &RenderReq) -> Vec<u8> {
    let mut p = words(&[r.req, r.doc, r.gen_, r.page]);
    p.extend_from_slice(&r.scale.to_le_bytes());
    p.extend_from_slice(&r.box_w.to_le_bytes());
    p.extend_from_slice(&r.box_h.to_le_bytes());
    frame(K_RENDER, &p)
}

pub(crate) fn close_req(req: u32, doc: u32, gen_: u32) -> Vec<u8> {
    frame(K_CLOSE, &words(&[req, doc, gen_]))
}

pub(crate) fn quit_req() -> Vec<u8> {
    frame(K_QUIT, &[])
}

/// The number of chunks an Open of `len` bytes is followed by, and the
/// size of chunk `k`.
pub(crate) fn chunks(len: u32) -> usize {
    (len as usize).div_ceil(CHUNK)
}
pub(crate) fn chunk_len(len: u32, k: usize) -> usize {
    (len as usize - k * CHUNK).min(CHUNK)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RenderReq {
    pub req: u32,
    pub doc: u32,
    pub gen_: u32,
    pub page: u32,
    pub scale: f32,
    pub box_w: u16,
    pub box_h: u16,
}

// ---- the helper's side: requests in, replies out ---------------------------------

#[derive(Debug, PartialEq)]
pub(crate) struct HelloReq {
    pub flags: u16,
    pub helper_bytes: u64,
    pub fonts: Vec<FontEntry>,
}

/// Hello's payload, as the helper accepts it. `Err` is a protocol violation.
pub(crate) fn parse_hello(p: &[u8]) -> Result<HelloReq, &'static str> {
    if p.len() < HELLO_FIXED {
        return Err("short Hello");
    }
    if u16_at(p, 0) != VERSION {
        return Err("version");
    }
    let flags = u16_at(p, 2);
    if flags & !ASK_KNOWN != 0 {
        return Err("unknown Hello flag");
    }
    let helper_bytes = u64_at(p, 4);
    if !(HELPER_BYTES_MIN..=HELPER_BYTES_MAX).contains(&helper_bytes) {
        return Err("helper bytes");
    }
    let n = p[12] as usize;
    if n > FONTS_MAX || p.len() != HELLO_FIXED + FONT_ENTRY * n {
        return Err("font entries");
    }
    let mut fonts = Vec::with_capacity(n);
    for k in 0..n {
        let e = &p[HELLO_FIXED + FONT_ENTRY * k..HELLO_FIXED + FONT_ENTRY * (k + 1)];
        let f = FontEntry { handle: u32_at(e, 0), colls: e[4], face: u16_at(e, 6), bytes: u32_at(e, 8) };
        if f.handle < 3 || f.handle > i32::MAX as u32 || e[5] != 0 || f.colls == 0 || f.colls > 0b1111 || f.bytes == 0 {
            return Err("font entry");
        }
        fonts.push(f);
    }
    Ok(HelloReq { flags, helper_bytes, fonts })
}

/// The largest payload the helper accepts for `kind` once Ready.
pub(crate) fn ready_len(kind: u8) -> Option<usize> {
    match kind {
        K_OPEN => Some(OPEN_LEN),
        K_RENDER => Some(RENDER_LEN),
        K_CLOSE => Some(CLOSE_LEN),
        K_QUIT => Some(0),
        _ => None,
    }
}

/// A request, once Ready. `Err` is a protocol violation.
#[derive(Debug, PartialEq)]
pub(crate) enum Request {
    Open { req: u32, doc: u32, gen_: u32, len: u32 },
    Render(RenderReq),
    Close { req: u32, doc: u32, gen_: u32 },
    Quit,
}

pub(crate) fn parse_request(kind: u8, p: &[u8]) -> Result<Request, &'static str> {
    match (kind, p.len()) {
        (K_OPEN, OPEN_LEN) => {
            let len = u32_at(p, 12);
            if len == 0 || len > DOC_MAX {
                return Err("Open length");
            }
            Ok(Request::Open { req: u32_at(p, 0), doc: u32_at(p, 4), gen_: u32_at(p, 8), len })
        }
        (K_RENDER, RENDER_LEN) => Ok(Request::Render(RenderReq {
            req: u32_at(p, 0),
            doc: u32_at(p, 4),
            gen_: u32_at(p, 8),
            page: u32_at(p, 12),
            scale: f32::from_bits(u32_at(p, 16)),
            box_w: u16_at(p, 20),
            box_h: u16_at(p, 22),
        })),
        (K_CLOSE, CLOSE_LEN) => Ok(Request::Close { req: u32_at(p, 0), doc: u32_at(p, 4), gen_: u32_at(p, 8) }),
        (K_QUIT, 0) => Ok(Request::Quit),
        _ => Err("request kind or length"),
    }
}

/// Render arguments the helper answers `bad_request` to.
/// A page side the parent takes from a Doc reply (points): finite,
/// positive, at most [`PAGE_PT_MAX`]. Positive is all: a sub-point page is
/// a page.
pub(crate) fn side_ok(v: f32) -> bool {
    v.is_finite() && v > 0.0 && v <= PAGE_PT_MAX
}

pub(crate) fn render_args_ok(r: &RenderReq) -> bool {
    r.scale.is_finite() && r.scale > 0.0 && r.scale <= SCALE_MAX && (1..=BOX_MAX).contains(&r.box_w) && (1..=BOX_MAX).contains(&r.box_h)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HelloReply {
    pub version: u16,
    pub engine: u8,
    pub landlock_abi: u8,
    pub caps: u32,
    pub fonts: u8,
    pub reserved: [u8; 3],
    pub compat: u64,
    pub filter: u64,
}

pub(crate) fn hello_reply(h: &HelloReply) -> Vec<u8> {
    let mut p = Vec::with_capacity(HELLO_R_LEN);
    p.extend_from_slice(&h.version.to_le_bytes());
    p.push(h.engine);
    p.push(h.landlock_abi);
    p.extend_from_slice(&h.caps.to_le_bytes());
    p.push(h.fonts);
    p.extend_from_slice(&h.reserved);
    p.extend_from_slice(&h.compat.to_le_bytes());
    p.extend_from_slice(&h.filter.to_le_bytes());
    frame(K_HELLO_R, &p)
}

fn parse_hello_reply(p: &[u8]) -> HelloReply {
    HelloReply {
        version: u16_at(p, 0),
        engine: p[2],
        landlock_abi: p[3],
        caps: u32_at(p, 4),
        fonts: p[8],
        reserved: [p[9], p[10], p[11]],
        compat: u64_at(p, 12),
        filter: u64_at(p, 20),
    }
}

pub(crate) fn doc_reply(req: u32, doc: u32, gen_: u32, flags: u32, sizes: &[(f32, f32)]) -> Vec<u8> {
    let mut p = words(&[req, doc, gen_, sizes.len() as u32, flags]);
    p.reserve(8 * sizes.len());
    for (w, h) in sizes {
        p.extend_from_slice(&w.to_le_bytes());
        p.extend_from_slice(&h.to_le_bytes());
    }
    frame(K_DOC, &p)
}

/// The Pixels header and fixed part; `w × h × 4` bytes of RGBA follow.
pub(crate) fn pixels_head(r: &RenderReq, w: u16, h: u16, flags: u32) -> Vec<u8> {
    let mut p = words(&[r.req, r.doc, r.gen_, r.page]);
    p.extend_from_slice(&w.to_le_bytes());
    p.extend_from_slice(&h.to_le_bytes());
    p.extend_from_slice(&flags.to_le_bytes());
    let mut f = Vec::with_capacity(HEADER + PIXELS_FIXED);
    f.extend_from_slice(&header(K_PIXELS, PIXELS_FIXED + 4 * w as usize * h as usize));
    f.extend_from_slice(&p);
    f
}

pub(crate) fn error_reply(req: u32, doc: u32, gen_: u32, op: u8, code: Code) -> Vec<u8> {
    let mut p = words(&[req, doc, gen_]);
    p.push(op);
    p.extend_from_slice(&(code as u16).to_le_bytes());
    frame(K_ERROR, &p)
}

pub(crate) fn closed_reply(req: u32) -> Vec<u8> {
    frame(K_CLOSED, &req.to_le_bytes())
}

// ---- the parent's side: a reply, read in stages ------------------------------------

/// The reply the parent is waiting for: the request it sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Expect {
    Hello,
    Open { req: u32, doc: u32, gen_: u32 },
    Render(RenderReq),
    Close { req: u32 },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Hello(HelloReply),
    /// `refused`: the first page whose size failed validation. The helper
    /// reported faithfully; the parent refuses the document, keeps the helper.
    Doc {
        flags: u32,
        sizes: Vec<(f32, f32)>,
        refused: Option<u32>,
    },
    Pixels {
        w: u16,
        h: u16,
        flags: u32,
        rgba: Vec<u8>,
    },
    Error(Code),
    Closed,
}

/// A broken helper: the parent kills it. Never a late answer: with one
/// request in flight, a wrong identity can't be one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Violation(pub String);

fn bad<T>(what: impl Into<String>) -> Result<T, Violation> {
    Err(Violation(what.into()))
}

#[derive(Debug, PartialEq)]
enum Stage {
    Header,
    Fixed,
    Tail,
    Done,
}

/// A reply read in three stages (§4.2): the header, then the fixed part,
/// then the tail. Each stage is validated before the next is read, and no
/// buffer is larger than the length already accepted for that stage.
#[derive(Debug)]
pub(crate) struct Decoder {
    expect: Expect,
    stage: Stage,
    buf: Vec<u8>,
    have: usize,
    kind: u8,
    len: usize,
    fixed: Vec<u8>,
}

impl Decoder {
    pub(crate) fn new(expect: Expect) -> Self {
        Decoder { expect, stage: Stage::Header, buf: vec![0; HEADER], have: 0, kind: 0, len: 0, fixed: Vec::new() }
    }

    /// Where the next bytes go: exactly what the current stage still needs,
    /// never more, so nothing past this reply is read. Empty once done.
    pub(crate) fn want(&mut self) -> &mut [u8] {
        if self.stage == Stage::Done {
            return &mut [];
        }
        let have = self.have;
        &mut self.buf[have..]
    }

    /// `n` bytes were read into [`Self::want`]. `Ok(Some)` once the reply is
    /// complete and valid.
    pub(crate) fn filled(&mut self, n: usize) -> Result<Option<Reply>, Violation> {
        if self.stage == Stage::Done {
            return bad("read past a complete reply");
        }
        self.have += n;
        if self.have < self.buf.len() {
            return Ok(None);
        }
        match self.stage {
            Stage::Header => self.header_done(),
            Stage::Fixed => self.fixed_done(),
            Stage::Tail => self.tail_done().map(Some),
            Stage::Done => unreachable!(),
        }
    }

    fn next_stage(&mut self, stage: Stage, size: usize) {
        self.stage = stage;
        self.buf = vec![0; size];
        self.have = 0;
    }

    fn header_done(&mut self) -> Result<Option<Reply>, Violation> {
        let len = u32_at(&self.buf, 0) as usize;
        let kind = self.buf[4];
        let range = match (self.expect, kind) {
            (Expect::Hello, K_HELLO_R) => HELLO_R_LEN..=HELLO_R_LEN,
            (Expect::Open { .. }, K_DOC) => DOC_FIXED + 8..=DOC_LEN_MAX,
            (Expect::Render(r), K_PIXELS) => PIXELS_FIXED + 4..=PIXELS_FIXED + 4 * r.box_w as usize * r.box_h as usize,
            (Expect::Open { .. } | Expect::Render(_), K_ERROR) => ERROR_LEN..=ERROR_LEN,
            (Expect::Close { .. }, K_CLOSED) => CLOSED_LEN..=CLOSED_LEN,
            _ => return bad(format!("kind {:?} not allowed here", kind as char)),
        };
        if !range.contains(&len) {
            return bad(format!("{:?} of {len} B outside {}..{}", kind as char, range.start(), range.end()));
        }
        self.kind = kind;
        self.len = len;
        let fixed = match kind {
            K_DOC => DOC_FIXED,
            K_PIXELS => PIXELS_FIXED,
            _ => len,
        };
        self.next_stage(Stage::Fixed, fixed);
        Ok(None)
    }

    fn ids(&self, p: &[u8], req: u32, doc: u32, gen_: u32) -> Result<(), Violation> {
        if (u32_at(p, 0), u32_at(p, 4), u32_at(p, 8)) != (req, doc, gen_) {
            return bad(format!("{:?} for ({}, {}, {})", self.kind as char, u32_at(p, 0), u32_at(p, 4), u32_at(p, 8)));
        }
        Ok(())
    }

    fn fixed_done(&mut self) -> Result<Option<Reply>, Violation> {
        let p = std::mem::take(&mut self.buf);
        let done = |s: &mut Self, r: Reply| {
            s.stage = Stage::Done;
            Ok(Some(r))
        };
        match (self.expect, self.kind) {
            (Expect::Hello, _) => done(self, Reply::Hello(parse_hello_reply(&p))),
            (Expect::Close { req }, _) => {
                if u32_at(&p, 0) != req {
                    return bad(format!("closed for {}", u32_at(&p, 0)));
                }
                done(self, Reply::Closed)
            }
            (Expect::Open { req, doc, gen_ }, K_ERROR) => {
                self.ids(&p, req, doc, gen_)?;
                self.error(&p, OP_OPEN)
            }
            (Expect::Render(r), K_ERROR) => {
                self.ids(&p, r.req, r.doc, r.gen_)?;
                self.error(&p, OP_RENDER)
            }
            (Expect::Open { req, doc, gen_ }, _) => {
                self.ids(&p, req, doc, gen_)?;
                let pages = u32_at(&p, 12);
                let flags = u32_at(&p, 16);
                if !(1..=PAGES_MAX).contains(&pages) || self.len != DOC_FIXED + 8 * pages as usize {
                    return bad(format!("doc of {pages} pages in {} B", self.len));
                }
                if flags & !D_KNOWN != 0 {
                    return bad(format!("doc flags {flags:#x}"));
                }
                self.fixed = p;
                self.next_stage(Stage::Tail, 8 * pages as usize);
                Ok(None)
            }
            (Expect::Render(r), _) => {
                self.ids(&p, r.req, r.doc, r.gen_)?;
                if u32_at(&p, 12) != r.page {
                    return bad(format!("pixels for page {}", u32_at(&p, 12)));
                }
                let (w, h, flags) = (u16_at(&p, 16), u16_at(&p, 18), u32_at(&p, 20));
                if !(1..=r.box_w).contains(&w) || !(1..=r.box_h).contains(&h) {
                    return bad(format!("pixels {w}x{h} outside the {}x{} box", r.box_w, r.box_h));
                }
                let body = (w as usize).checked_mul(h as usize).and_then(|a| a.checked_mul(4));
                if body.and_then(|b| b.checked_add(PIXELS_FIXED)) != Some(self.len) {
                    return bad(format!("pixels {w}x{h} in {} B", self.len));
                }
                if flags & !P_KNOWN != 0 {
                    return bad(format!("pixel flags {flags:#x}"));
                }
                self.fixed = p;
                self.next_stage(Stage::Tail, self.len - PIXELS_FIXED);
                Ok(None)
            }
        }
    }

    fn error(&mut self, p: &[u8], op: u8) -> Result<Option<Reply>, Violation> {
        if p[12] != op {
            return bad(format!("error for op {}", p[12]));
        }
        let Some(code) = Code::for_op(op, u16_at(p, 13)) else {
            return bad(format!("error code {} for op {op}", u16_at(p, 13)));
        };
        self.stage = Stage::Done;
        Ok(Some(Reply::Error(code)))
    }

    fn tail_done(&mut self) -> Result<Reply, Violation> {
        self.stage = Stage::Done;
        let tail = std::mem::take(&mut self.buf);
        if self.kind == K_PIXELS {
            let (w, h, flags) = (u16_at(&self.fixed, 16), u16_at(&self.fixed, 18), u32_at(&self.fixed, 20));
            return Ok(Reply::Pixels { w, h, flags, rgba: tail });
        }
        let flags = u32_at(&self.fixed, 16);
        let sizes: Vec<(f32, f32)> =
            tail.as_chunks::<8>().0.iter().map(|c| (f32::from_bits(u32_at(c, 0)), f32::from_bits(u32_at(c, 4)))).collect();
        let refused = sizes.iter().position(|&(w, h)| !(side_ok(w) && side_ok(h))).map(|i| i as u32);
        Ok(Reply::Doc { flags, sizes, refused })
    }
}

#[cfg(test)]
#[path = "pdf_proto_tests.rs"]
mod tests;
