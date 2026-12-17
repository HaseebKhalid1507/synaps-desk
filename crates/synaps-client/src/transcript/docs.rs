//! Documents on the wire (synaps-desk open files, DESIGN §3.1, §3.2, §5;
//! P2b): a user message's attachments and a tool result's `document`
//! blocks. SynapsCLI sends two forms (agent-engine `attachments.rs`): a
//! PDF in base64 (`application/pdf`) and a text document as text
//! (`text/plain`), each titled with a file name, never a path.
//!
//! - **Chips** ([`chips`]): each document of a message, in order: its
//!   title, its kind and its size. The kind is sniffed: bytes that start
//!   `%PDF-` are a PDF whatever `media_type` says, and never text. Read
//!   once as the message is folded, copying nothing.
//! - **Base64 is bounded before it's read** ([`decode`]): its encoded
//!   length against [`DOC_ENCODED_MAX`] before a byte is decoded, its
//!   decoded length counted as it's decoded, and no more than asked for
//!   handed on.
//! - **Kept** ([`payload`]): a text document's text, admitted as any
//!   payload is ([`Provenance::Document`]) before a byte is copied. Base64
//!   text is admitted by its decoded length before it's decoded, and
//!   decoded no further than admitted. A PDF's bytes aren't kept: nothing
//!   reads them before the opener (P2d) and PDF support (P3).
//! - **Identity** ([`DocKey`]): its message's place in the history, its
//!   place among that message's documents, and a hash of its source as
//!   sent. Never a path: a title is a name.

use std::sync::Arc;

use serde_json::Value;

use super::capture::{Admission, Admit, Payload, Provenance, admitted, excerpt_end};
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
/// The bytes a kind is sniffed from.
const HEAD: usize = 8;

/// A document's identity in its lineage's history (DESIGN §3.1 `DocId`,
/// less the lineage, which is the desk's): its message's place, its place
/// among that message's documents, a hash of its source as sent.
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

/// A document as a row shows it: no bytes, only what they are.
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
}

impl DocChip {
    /// What its tab and chip call it.
    pub fn name(&self) -> &str {
        if self.title.is_empty() { "attachment" } else { &self.title }
    }
}

/// `s` with controls and bidi marks dropped, at most `max` characters.
fn clean(s: &str, max: usize) -> String {
    let bidi = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    s.chars().filter(|&c| !c.is_control() && !bidi(c)).take(max).collect()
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
    let last = b.len() / 4 - 1;
    let mut n = 0usize;
    for (i, q) in b.as_chunks::<4>().0.iter().enumerate() {
        let pad = if i == last { q.iter().rev().take_while(|&&c| c == b'=').count() } else { 0 };
        if pad > 2 {
            return Err(Unread::BadBase64);
        }
        let mut v = 0u32;
        for &c in &q[..4 - pad] {
            v = (v << 6) + sextet(c).ok_or(Unread::BadBase64)?;
        }
        v <<= 6 * pad as u32;
        let group = [(v >> 16) as u8, (v >> 8) as u8, v as u8];
        let got = &group[..3 - pad];
        let room = max.saturating_sub(n);
        out(&got[..got.len().min(room)]);
        n += got.len();
    }
    Ok(n)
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

/// Document `b`, the `block`th of message `message` (in `call`'s result,
/// if any), as a chip: read once, copying nothing.
pub fn chip(b: &Value, message: u64, block: u32, call: Option<&str>) -> DocChip {
    let media: Arc<str> =
        clean(b.get("source").and_then(|s| s.get("media_type")).and_then(Value::as_str).unwrap_or(""), DOC_MEDIA_MAX).into();
    let title: Arc<str> = clean(b.get("title").and_then(Value::as_str).unwrap_or(""), DOC_TITLE_MAX).into();
    let (kind, data) = source(b);
    let mut head: Vec<u8> = Vec::with_capacity(HEAD);
    let mut utf8 = Utf8::default();
    let read = match kind {
        "text" if data.len() > DOC_ENCODED_MAX => Err(Unread::OverMax(data.len())),
        "text" => {
            head.extend(data.as_bytes().iter().take(HEAD));
            Ok(data.len())
        }
        "base64" => decode(data, usize::MAX, |got| {
            let room = HEAD.saturating_sub(head.len());
            head.extend(got.iter().take(room));
            utf8.feed(got);
        }),
        _ => Err(Unread::NoData),
    };
    let text = kind == "text" || utf8.ok();
    let (len, unread) = match read {
        Ok(n) => (n, None),
        Err(why) => (0, Some(why)),
    };
    let kind = match unread {
        Some(_) => DocKind::Other,
        None if head.starts_with(PDF_MAGIC) => DocKind::Pdf,
        None if &*media == "text/plain" && text => DocKind::Text,
        None => DocKind::Other,
    };
    DocChip { key: DocKey { message, block, hash: image_hash(data) }, title, media, kind, len, unread, call: call.map(Arc::from) }
}

/// Message `message`'s documents ([`documents`]) as chips, in order.
pub fn chips(blocks: &[Value], message: u64) -> Vec<DocChip> {
    documents(blocks).into_iter().enumerate().map(|(n, (b, call))| chip(b, message, n as u32, call)).collect()
}

/// What is kept of document `b` (`chip`: its chip): a text document's
/// text, admitted before a byte is copied; nothing of any other.
pub fn payload(b: &Value, chip: &DocChip, admit: &mut dyn Admit) -> Payload {
    if chip.kind != DocKind::Text {
        return Payload::None;
    }
    let (kind, data) = source(b);
    match kind {
        "text" => admitted(data, Provenance::Document, admit),
        "base64" => {
            // Admitted by its decoded length before a byte is decoded.
            let len = chip.len;
            let max = match admit.admit(len, Provenance::Document) {
                Admission::Keep => len,
                Admission::Excerpt(max) => max.min(len),
                Admission::Refuse(why) => return Payload::Refused { len, why },
            };
            // Decoded no further than admitted.
            let mut bytes = Vec::with_capacity(max);
            if decode(data, max, |got| bytes.extend_from_slice(got)) != Ok(len) {
                return Payload::None;
            }
            let text = match String::from_utf8(bytes) {
                Ok(t) => t,
                // Cut mid-character at `max`: up to its last whole one.
                Err(e) => {
                    let ok = e.utf8_error().valid_up_to();
                    let mut b = e.into_bytes();
                    b.truncate(ok);
                    String::from_utf8(b).unwrap_or_default()
                }
            };
            if max >= len {
                Payload::Kept(text.into())
            } else {
                Payload::Excerpt { text: Arc::from(&text[..excerpt_end(&text, max)]), len }
            }
        }
        _ => Payload::None,
    }
}
