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

use super::capture::{Admit, Payload};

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

/// Standard padded base64 `data` (red: not read).
pub fn decode(_data: &str, _max: usize, _out: impl FnMut(&[u8])) -> Result<usize, Unread> {
    Err(Unread::NoData)
}

/// A message's documents (red: none read).
pub fn documents(_blocks: &[Value]) -> Vec<(&Value, Option<&str>)> {
    Vec::new()
}

/// Document `b` as a chip (red: not read).
pub fn chip(_b: &Value, message: u64, block: u32, call: Option<&str>) -> DocChip {
    DocChip {
        key: DocKey { message, block, hash: 0 },
        title: "".into(),
        media: "".into(),
        kind: DocKind::Other,
        len: 0,
        unread: Some(Unread::NoData),
        call: call.map(Arc::from),
    }
}

/// Message `message`'s documents as chips (red: none).
pub fn chips(blocks: &[Value], message: u64) -> Vec<DocChip> {
    documents(blocks).into_iter().enumerate().map(|(n, (b, call))| chip(b, message, n as u32, call)).collect()
}

/// What is kept of document `b` (red: nothing).
pub fn payload(_b: &Value, _chip: &DocChip, _admit: &mut dyn Admit) -> Payload {
    Payload::None
}
