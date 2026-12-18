//! Documents on the wire (synaps-desk open files, DESIGN §3.1, §3.2, §5;
//! P2b): a user message's attachments and a tool result's `document`
//! blocks. SynapsCLI sends two forms (agent-engine `attachments.rs`): a
//! PDF in base64 (`application/pdf`) and a text document as text
//! (`text/plain`), each titled with a file name, never a path.
//!
//! - **Chips** ([`chips`]): each document of a message, in order: its
//!   title, its kind and its size, in time that doesn't grow with it (Shady
//!   #187 R187-01): its size by its source's length (base64's decoded
//!   length from its length and padding), its kind sniffed from its first
//!   bytes (`%PDF-` is a PDF whatever `media_type` says, never text), its
//!   key's hash from its ends ([`fingerprint`]). Nothing is decoded.
//! - **Read once, off the UI thread** ([`read`]): a text document's one
//!   pass, in its job (the desk's work queue): base64 decoded strictly,
//!   UTF-8 checked, its whole source hashed and its text kept as far as
//!   admitted, together. Admission comes first, on the UI thread, by its
//!   decoded length (`Provenance::Document`): what it allows is reserved
//!   before the job copies a byte.
//! - **Base64 is bounded before it's read** ([`decode`]): its encoded
//!   length against [`DOC_ENCODED_MAX`] before a byte is decoded, its
//!   decoded length counted as it's decoded, and no more than asked for
//!   handed on. A PDF's bytes aren't read: nothing reads them before the
//!   opener's bytes and PDF support (P3).
//! - **Identity** ([`DocKey`]): its message's place in the history, its
//!   place among that message's documents, and its [`fingerprint`]. Never
//!   a path: a title is a name. Its whole source's hash ([`Read::sum`])
//!   tells a document folded again from another in its place.

use std::sync::Arc;

use serde_json::Value;

use super::capture::excerpt_end;
use super::image_hash;

/// The most base64 a document's source may hold to be read (20 MiB): the
/// CLI's ceiling for one message's attachments (15 MiB) in base64. Past
/// it, nothing of it is decoded.
pub const DOC_ENCODED_MAX: usize = 20 << 20;
/// The most of a title kept (characters), controls and bidi marks dropped.
pub const DOC_TITLE_MAX: usize = 255;
/// The most of a `media_type` kept (characters), controls dropped.
pub const DOC_MEDIA_MAX: usize = 64;
/// A PDF's first bytes.
pub const PDF_MAGIC: &[u8] = b"%PDF-";
/// The hashes' multiplier.
const K: u64 = 0x9e37_79b9_7f4a_7c15;
/// The bytes a kind is sniffed from.
const HEAD: usize = 8;
/// The source bytes a [`fingerprint`] reads at each end.
pub const DOC_PRINT_ENDS: usize = 4 << 10;

/// A document's identity in its lineage's history (DESIGN §3.1 `DocId`,
/// less the lineage, which is the desk's): its message's place, its place
/// among that message's documents, its [`fingerprint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocKey {
    pub message: u64,
    pub block: u32,
    pub hash: u64,
}

/// What a document is, by its bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocKind {
    /// `text/plain`, UTF-8, and not a PDF.
    Text,
    /// Its bytes start `%PDF-`.
    Pdf,
    /// Anything else, or not read.
    Other,
}

impl DocKind {
    /// How a chip says it.
    pub fn word(self) -> &'static str {
        match self {
            DocKind::Text => "text",
            DocKind::Pdf => "PDF",
            DocKind::Other => "document",
        }
    }
}

/// Why a document's bytes weren't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unread {
    /// Its base64 is over [`DOC_ENCODED_MAX`] (its length).
    OverMax(usize),
    /// Not standard padded base64.
    BadBase64,
    /// No data, or a source of another kind (a URL, a file id).
    NoData,
}

/// A document as a row shows it: no bytes, only what they are, as far as
/// they're known without reading them ([`DocChip::checked`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocChip {
    pub key: DocKey,
    /// Its title, cleaned ([`DOC_TITLE_MAX`]); empty: none.
    pub title: Arc<str>,
    /// Its `media_type` as said, cleaned: never trusted.
    pub media: Arc<str>,
    pub kind: DocKind,
    /// Its bytes (base64's decoded); 0 when unread.
    pub len: usize,
    pub unread: Option<Unread>,
    /// The call whose result it's in; `None`: a user message's own.
    pub call: Option<Arc<str>>,
    /// Whether its kind is known: `false` for a base64 text document,
    /// text only once its job has read it ([`read`]); a row says `…`.
    pub checked: bool,
}

impl DocChip {
    /// What its tab and chip call it.
    pub fn name(&self) -> &str {
        if self.title.is_empty() { "attachment" } else { &self.title }
    }
}

/// `s` with controls and bidi marks dropped, at most `max` characters, read
/// no further than its first `4 * max` bytes.
fn clean(s: &str, max: usize) -> String {
    let bidi = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let end = (0..=s.len().min(4 * max)).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
    s[..end].chars().filter(|&c| !c.is_control() && !bidi(c)).take(max).collect()
}

/// A base64 character's six bits; `None`: not one.
fn sextet(c: u8) -> Option<u32> {
    let v = match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(u32::from(v))
}

/// Standard padded base64 `data`, decoded four characters at a time: the
/// first `max` bytes handed to `out` as they're decoded, the rest only
/// checked. Its encoded length is checked first, before a byte is
/// decoded. Its whole decoded length, counted as it's decoded, or why it
/// isn't read.
pub fn decode(data: &str, max: usize, mut out: impl FnMut(&[u8])) -> Result<usize, Unread> {
    let quads = quads(data)?;
    let last = quads.len() - 1;
    let mut n = 0usize;
    for (i, q) in quads.iter().enumerate() {
        let (group, len) = quad(q, i == last)?;
        let got = &group[..len];
        let room = max.saturating_sub(n);
        out(&got[..got.len().min(room)]);
        n += got.len();
    }
    DECODED.with(|c| c.set(c.get() + n as u64));
    Ok(n)
}

/// Standard padded base64 `data` as its groups of four, its encoded length
/// checked first: none, when it can't be read.
fn quads(data: &str) -> Result<&[[u8; 4]], Unread> {
    let b = data.as_bytes();
    if b.len() > DOC_ENCODED_MAX {
        return Err(Unread::OverMax(b.len()));
    }
    if b.is_empty() {
        return Err(Unread::NoData);
    }
    if !b.len().is_multiple_of(4) {
        return Err(Unread::BadBase64);
    }
    Ok(b.as_chunks::<4>().0)
}

/// One group of four decoded: its bytes, and how many of them are its
/// (padding only in the `last` group, at most two).
fn quad(q: &[u8; 4], last: bool) -> Result<([u8; 3], usize), Unread> {
    let pad = if last { q.iter().rev().take_while(|&&c| c == b'=').count() } else { 0 };
    if pad > 2 {
        return Err(Unread::BadBase64);
    }
    let mut v = 0u32;
    for &c in &q[..4 - pad] {
        v = (v << 6) + sextet(c).ok_or(Unread::BadBase64)?;
    }
    v <<= 6 * pad as u32;
    Ok(([(v >> 16) as u8, (v >> 8) as u8, v as u8], 3 - pad))
}

/// [`decode`], resumable (P3b-1b): standard padded base64 read as strictly,
/// handed on in pulls of any size, so a PDF's base64 streams to its helper
/// one chunk at a time and is never decoded whole. It keeps its place and
/// at most two bytes of a group a pull had no room for; nothing else.
#[derive(Debug)]
pub struct Decoder<'a> {
    quads: &'a [[u8; 4]],
    /// The next group to decode.
    next: usize,
    /// A group's bytes a pull had no room for, and how many.
    carry: [u8; 2],
    held: usize,
}

impl<'a> Decoder<'a> {
    /// A decoder of `data`, its encoded length checked as [`decode`] does.
    pub fn new(data: &'a str) -> Result<Self, Unread> {
        Ok(Decoder { quads: quads(data)?, next: 0, carry: [0; 2], held: 0 })
    }

    /// The next decoded bytes into `buf`, as many as fit: fewer only at
    /// its end (0 once it's there). An error is [`decode`]'s, and it stays.
    pub fn pull(&mut self, buf: &mut [u8]) -> Result<usize, Unread> {
        let mut n = self.held.min(buf.len());
        buf[..n].copy_from_slice(&self.carry[..n]);
        self.carry.copy_within(n.., 0);
        self.held -= n;
        while n < buf.len() && self.next < self.quads.len() {
            let (group, len) = quad(&self.quads[self.next], self.next + 1 == self.quads.len())?;
            self.next += 1;
            let take = len.min(buf.len() - n);
            buf[n..n + take].copy_from_slice(&group[..take]);
            n += take;
            self.held = len - take;
            self.carry[..self.held].copy_from_slice(&group[take..len]);
        }
        DECODED.with(|c| c.set(c.get() + n as u64));
        Ok(n)
    }

    /// Every group decoded and every byte handed on.
    pub fn done(&self) -> bool {
        self.next == self.quads.len() && self.held == 0
    }
}

/// Standard padded base64 `data`'s decoded length from its length and its
/// padding alone, nothing decoded: its alphabet is checked when it's read.
pub fn decoded_len(data: &str) -> Result<usize, Unread> {
    let b = data.as_bytes();
    if b.len() > DOC_ENCODED_MAX {
        return Err(Unread::OverMax(b.len()));
    }
    if b.is_empty() {
        return Err(Unread::NoData);
    }
    if !b.len().is_multiple_of(4) {
        return Err(Unread::BadBase64);
    }
    let pad = b.iter().rev().take(3).take_while(|&&c| c == b'=').count();
    if pad > 2 {
        return Err(Unread::BadBase64);
    }
    Ok(b.len() / 4 * 3 - pad)
}

/// UTF-8 checked a few bytes at a time, copying nothing but a cut
/// character's first bytes.
#[derive(Default)]
struct Utf8 {
    carry: [u8; 3],
    held: usize,
    bad: bool,
}

impl Utf8 {
    fn feed(&mut self, bytes: &[u8]) {
        for &x in bytes {
            if self.bad {
                return;
            }
            let mut buf = [0u8; 4];
            buf[..self.held].copy_from_slice(&self.carry[..self.held]);
            buf[self.held] = x;
            let s = &buf[..=self.held];
            match std::str::from_utf8(s) {
                Ok(_) => self.held = 0,
                // A cut character's first bytes: at most 3 (a 4-byte one
                // with its last byte is whole, or not UTF-8).
                Err(e) if e.error_len().is_none() => {
                    self.carry[..s.len()].copy_from_slice(s);
                    self.held = s.len();
                }
                Err(_) => self.bad = true,
            }
        }
    }

    fn ok(&self) -> bool {
        !self.bad && self.held == 0
    }
}

/// A message's documents, in order: its own `document` blocks and those in
/// its tool results' content, each with its result's call.
pub fn documents(blocks: &[Value]) -> Vec<(&Value, Option<&str>)> {
    let is_doc = |b: &Value| b.get("type").and_then(Value::as_str) == Some("document");
    let mut out = Vec::new();
    for b in blocks {
        if is_doc(b) {
            out.push((b, None));
        } else if b.get("type").and_then(Value::as_str) == Some("tool_result") {
            let call = b.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
            let parts = b.get("content").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            out.extend(parts.iter().filter(|&p| is_doc(p)).map(|p| (p, Some(call))));
        }
    }
    out
}

/// Its source's `type` and `data`.
fn source(b: &Value) -> (&str, &str) {
    let src = b.get("source").unwrap_or(&Value::Null);
    let field = |k: &str| src.get(k).and_then(Value::as_str).unwrap_or("");
    (field("type"), field("data"))
}

/// A hash of document `b`'s title, `media_type`, source kind and length,
/// and its source's first and last [`DOC_PRINT_ENDS`] bytes: read in time
/// that doesn't grow with it. Its whole source's is [`Read::sum`].
pub fn fingerprint(b: &Value) -> u64 {
    let (kind, data) = source(b);
    let title = b.get("title").and_then(Value::as_str).unwrap_or("");
    let media = b.get("source").and_then(|s| s.get("media_type")).and_then(Value::as_str).unwrap_or("");
    let d = data.as_bytes();
    let ends = DOC_PRINT_ENDS.min(d.len());
    let parts = [
        &title.as_bytes()[..title.len().min(4 * DOC_TITLE_MAX)],
        &media.as_bytes()[..media.len().min(4 * DOC_MEDIA_MAX)],
        kind.as_bytes(),
        &d[..ends],
        &d[d.len() - ends..],
    ];
    let mut h = 0u64;
    for part in parts {
        // Each part's length is in its hash: no two splits hash alike.
        h = (h ^ bytes_hash(part)).rotate_left(17).wrapping_mul(K);
    }
    h ^ d.len() as u64
}

/// [`image_hash`] of bytes (8 a step, then its length).
fn bytes_hash(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let (chunks, rest) = b.as_chunks::<8>();
    for c in chunks {
        h = (h ^ u64::from_le_bytes(*c)).wrapping_mul(K).rotate_left(29);
    }
    for &x in rest {
        h = (h ^ u64::from(x)).wrapping_mul(K);
    }
    (h ^ b.len() as u64).wrapping_mul(K) ^ (h >> 31)
}

/// Document `b`, the `block`th of message `message` (in `call`'s result,
/// if any), as a chip: in time that doesn't grow with it, nothing decoded
/// but its first [`HEAD`] bytes.
pub fn chip(b: &Value, message: u64, block: u32, call: Option<&str>) -> DocChip {
    let media: Arc<str> =
        clean(b.get("source").and_then(|s| s.get("media_type")).and_then(Value::as_str).unwrap_or(""), DOC_MEDIA_MAX).into();
    let title: Arc<str> = clean(b.get("title").and_then(Value::as_str).unwrap_or(""), DOC_TITLE_MAX).into();
    let (kind, data) = source(b);
    let mut head: Vec<u8> = Vec::with_capacity(HEAD);
    let read = match kind {
        "text" if data.len() > DOC_ENCODED_MAX => Err(Unread::OverMax(data.len())),
        "text" => {
            head.extend(data.as_bytes().iter().take(HEAD));
            Ok(data.len())
        }
        // Its first 12 characters (whole groups: its length is a multiple
        // of 4) are its first 8 bytes.
        "base64" => decoded_len(data).and_then(|n| {
            let first = data.get(..data.len().min(12)).ok_or(Unread::BadBase64)?;
            decode(first, HEAD, |got| head.extend_from_slice(got)).map(|_| n)
        }),
        _ => Err(Unread::NoData),
    };
    let (len, unread) = match read {
        Ok(n) => (n, None),
        Err(why) => (0, Some(why)),
    };
    let kind = match unread {
        Some(_) => DocKind::Other,
        None if head.starts_with(PDF_MAGIC) => DocKind::Pdf,
        None if &*media == "text/plain" => DocKind::Text,
        None => DocKind::Other,
    };
    // Text in a JSON string is UTF-8; base64's is once it's read.
    let checked = kind != DocKind::Text || source(b).0 == "text";
    DocChip { key: DocKey { message, block, hash: fingerprint(b) }, title, media, kind, len, unread, call: call.map(Arc::from), checked }
}

/// Message `message`'s documents ([`documents`]) as chips, in order.
pub fn chips(blocks: &[Value], message: u64) -> Vec<DocChip> {
    documents(blocks).into_iter().enumerate().map(|(n, (b, call))| chip(b, message, n as u32, call)).collect()
}

/// A message's documents, in [`documents`]' order, each's source's data
/// taken out of it (left empty): handed to its job without a copy.
pub fn take_sources(blocks: &mut [Value]) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = |b: &mut Value| {
        if let Some(Value::String(d)) = b.get_mut("source").and_then(|s| s.get_mut("data")) {
            out.push(std::mem::take(d));
        } else {
            out.push(String::new());
        }
    };
    let is_doc = |b: &Value| b.get("type").and_then(Value::as_str) == Some("document");
    for b in blocks {
        if is_doc(b) {
            take(b);
        } else if b.get("type").and_then(Value::as_str) == Some("tool_result")
            && let Some(parts) = b.get_mut("content").and_then(Value::as_array_mut)
        {
            parts.iter_mut().filter(|p| is_doc(p)).for_each(&mut take);
        }
    }
    out
}

/// What a text document's one read found ([`read`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    /// Its bytes (base64's decoded); 0 when unread.
    pub len: usize,
    /// Why it wasn't read, if it wasn't.
    pub unread: Option<Unread>,
    /// Whether it's UTF-8 (and so text).
    pub text: bool,
    /// Its whole source's hash: another document in its place differs.
    pub sum: u64,
    /// Its text as far as `keep` (all of it: its whole text), if text and
    /// asked for; cut at a line's end short of its whole.
    pub kept: Option<Arc<str>>,
}

/// Bytes [`decode`] decoded on this thread (tests: the UI thread decodes
/// no more than a chip's first bytes).
pub fn decoded_here() -> u64 {
    DECODED.with(std::cell::Cell::get)
}

thread_local! {
    static DECODED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A text document's source (`base64`: standard padded base64, else its
/// text) read once, off the UI thread: decoded, checked as UTF-8, hashed
/// whole and kept as far as `keep` (`None`: only checked), all in one pass.
pub fn read(src: &str, base64: bool, keep: Option<usize>) -> Read {
    if !base64 {
        let kept = keep.map(|k| Arc::from(&src[..if k >= src.len() { src.len() } else { excerpt_end(src, k) }]));
        return Read { len: src.len(), unread: None, text: true, sum: image_hash(src), kept };
    }
    let want = keep.is_some();
    let keep = keep.unwrap_or(0);
    let mut bytes = Vec::with_capacity(keep.min(src.len()));
    let mut utf8 = Utf8::default();
    let mut sum: u64 = 0xcbf2_9ce4_8422_2325;
    let got = decode(src, usize::MAX, |g| {
        let room = keep.saturating_sub(bytes.len());
        bytes.extend_from_slice(&g[..g.len().min(room)]);
        utf8.feed(g);
        let mut w = [0u8; 4];
        w[..g.len()].copy_from_slice(g);
        sum = (sum ^ u64::from(u32::from_le_bytes(w))).wrapping_mul(K).rotate_left(29);
    });
    let len = match got {
        Ok(n) => n,
        Err(why) => return Read { len: 0, unread: Some(why), text: false, sum: image_hash(src), kept: None },
    };
    let sum = (sum ^ len as u64).wrapping_mul(K);
    if !utf8.ok() {
        return Read { len, unread: None, text: false, sum, kept: None };
    }
    let kept = want.then(|| {
        let text = match String::from_utf8(bytes) {
            Ok(t) => t,
            // Cut mid-character at `keep`: up to its last whole one.
            Err(e) => {
                let ok = e.utf8_error().valid_up_to();
                let mut b = e.into_bytes();
                b.truncate(ok);
                String::from_utf8(b).unwrap_or_default()
            }
        };
        if keep >= len { Arc::from(text) } else { Arc::from(&text[..excerpt_end(&text, keep)]) }
    });
    Read { len, unread: None, text: true, sum, kept }
}
