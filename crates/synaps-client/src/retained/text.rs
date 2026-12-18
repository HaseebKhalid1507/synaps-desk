//! A call's result text as the daemon sent it (`retained-output.md` §2):
//! a string, or text parts, read as joined by LF. Borrowed, never joined
//! (Shady, R203-01): its length, fingerprint, desk cut and framing are
//! read from its parts, so a result that's refused, seen again, fenced or
//! never a first fold's candidate costs no copy of its payload. Only an
//! admitted prefix is copied, once; what that and the framing's tail
//! assemble first when they span parts is scratch, said by each call and
//! never more than what it reads, and said before either
//! ([`ResultText::scratch`]), so it's reserved before it's allocated
//! (R203-05).

use std::sync::Arc;

use serde_json::Value;

use super::ledger::desk_cut;
use super::receipts::{FINGERPRINT_EDGE, fingerprint, fingerprint_edges};
use super::{OUTPUT_PAYLOAD_MAX, Outcome};
use crate::transcript::framing::{self, FRAMING_SCAN_MAX, Framing, Lane};
use crate::transcript::{OUTCOME_HEAD, ToolOutcome, cancel_alone, tool_outcome_ends};

/// What joins two text parts.
const LF: &str = "\n";

/// A result's text, borrowed from its message or its event.
#[derive(Clone, Copy, Debug)]
pub struct ResultText<'a> {
    parts: Parts<'a>,
    len: usize,
}

#[derive(Clone, Copy, Debug)]
enum Parts<'a> {
    One(&'a str),
    /// Text parts (each one's `text`), an LF between each two.
    Many(&'a [Value]),
}

impl Default for ResultText<'_> {
    fn default() -> Self {
        ResultText::str("")
    }
}

impl<'a> ResultText<'a> {
    /// A string's.
    pub fn str(s: &'a str) -> Self {
        ResultText { parts: Parts::One(s), len: s.len() }
    }

    /// A `tool_result`'s `content`, if it's text: a string, or text parts
    /// only. Its length is counted from its parts; nothing is copied.
    pub fn of(content: &'a Value) -> Option<Self> {
        match content {
            Value::String(s) => Some(ResultText::str(s)),
            Value::Array(parts) if parts.iter().all(|p| p["type"] == "text") => {
                let (n, bytes) = parts.iter().filter_map(|p| p["text"].as_str()).fold((0usize, 0usize), |(n, b), t| (n + 1, b + t.len()));
                Some(ResultText { parts: Parts::Many(parts), len: bytes + n.saturating_sub(1) })
            }
            _ => None,
        }
    }

    /// Its length, joined.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Its pieces in order: its parts, and the LFs between them.
    fn pieces(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        let (one, many) = match self.parts {
            Parts::One(s) => (Some(s), &[][..]),
            Parts::Many(parts) => (None, parts),
        };
        let texts = many.iter().filter_map(|p| p["text"].as_str());
        one.into_iter().chain(texts.enumerate().flat_map(|(i, t)| [(i > 0).then_some(LF), Some(t)].into_iter().flatten()))
    }

    /// Bytes `start..end` (char boundaries), if one piece holds them all.
    fn within(&self, start: usize, end: usize) -> Option<&'a str> {
        let mut at = 0;
        for p in self.pieces() {
            if start >= at && end <= at + p.len() {
                return Some(&p[start - at..end - at]);
            }
            at += p.len();
            if at > start {
                return None;
            }
        }
        None
    }

    /// Bytes `start..end` (char boundaries) copied, across pieces.
    fn assemble(&self, start: usize, end: usize) -> String {
        let mut out = String::with_capacity(end - start);
        let mut at = 0;
        for p in self.pieces() {
            let (a, b) = (start.max(at), end.min(at + p.len()));
            if a < b {
                out.push_str(&p[a - at..b - at]);
            }
            at += p.len();
            if at >= end {
                break;
            }
        }
        out
    }

    /// Bytes from `start` copied into all of `out`.
    fn copy_into(&self, start: usize, out: &mut [u8]) {
        let (mut at, mut put) = (0, 0);
        for p in self.pieces() {
            if put == out.len() {
                break;
            }
            let end = at + p.len();
            if start + put < end {
                let from = start + put - at;
                let n = (p.len() - from).min(out.len() - put);
                out[put..put + n].copy_from_slice(&p.as_bytes()[from..from + n]);
                put += n;
            }
            at = end;
        }
    }

    /// The first char boundary at or after `i`, joined.
    fn ceil_char_boundary(&self, i: usize) -> usize {
        let mut at = 0;
        for p in self.pieces() {
            if i < at + p.len() {
                return at + p.ceil_char_boundary(i - at);
            }
            at += p.len();
        }
        self.len
    }

    /// Its [`fingerprint`], joined, from its two ends: at most
    /// `2 × FINGERPRINT_EDGE` bytes read, on the stack.
    pub fn fingerprint(&self) -> u64 {
        match self.parts {
            Parts::One(s) => fingerprint(s),
            Parts::Many(_) => {
                let n = self.len.min(FINGERPRINT_EDGE);
                let (mut head, mut tail) = ([0u8; FINGERPRINT_EDGE], [0u8; FINGERPRINT_EDGE]);
                self.copy_into(0, &mut head[..n]);
                self.copy_into(self.len - n, &mut tail[..n]);
                fingerprint_edges(self.len, &head[..n], &tail[..n])
            }
        }
    }

    /// How much of it an output keeps: [`desk_cut`] of it joined, read
    /// from its first [`OUTPUT_PAYLOAD_MAX`] bytes.
    pub fn desk_cut(&self) -> usize {
        match self.parts {
            Parts::One(s) => desk_cut(s),
            Parts::Many(_) if self.len <= OUTPUT_PAYLOAD_MAX => self.len,
            Parts::Many(_) => {
                let (mut at, mut lf, mut floor) = (0, None, OUTPUT_PAYLOAD_MAX);
                for p in self.pieces() {
                    if at >= OUTPUT_PAYLOAD_MAX {
                        break;
                    }
                    let room = OUTPUT_PAYLOAD_MAX - at;
                    if let Some(i) = p.as_bytes()[..p.len().min(room)].iter().rposition(|&b| b == b'\n') {
                        lf = Some(at + i);
                    }
                    if p.len() > room {
                        floor = at + p.floor_char_boundary(room);
                    }
                    at += p.len();
                }
                lf.map_or(floor, |i| i + 1)
            }
        }
    }

    /// The most scratch [`ResultText::prefix`] of `kept` and
    /// [`ResultText::framing`] take, read before either (nothing is
    /// assembled): each's is gone when it returns, so the larger, never
    /// both at once. None when one piece holds each.
    pub fn scratch(&self, kept: usize) -> usize {
        let across = |start: usize, end: usize| if self.within(start, end).is_some() { 0 } else { end - start };
        across(0, kept).max(across(self.tail_from(), self.len))
    }

    /// Where its framing's tail starts: the first char boundary of its
    /// last [`FRAMING_SCAN_MAX`] bytes.
    fn tail_from(&self) -> usize {
        self.ceil_char_boundary(self.len.saturating_sub(FRAMING_SCAN_MAX))
    }

    /// Its first `kept` bytes (a char boundary: its desk cut), copied once
    /// into what's retained, and the scratch that took: none when one piece
    /// holds them, else `kept` bytes assembled first.
    pub fn prefix(&self, kept: usize) -> (Arc<str>, usize) {
        match self.within(0, kept) {
            Some(p) => (p.into(), 0),
            None => (self.assemble(0, kept).into(), kept),
        }
    }

    /// Its framing, read as `lane`'s from its last [`FRAMING_SCAN_MAX`]
    /// bytes ([`framing::parse`], joined), and the scratch that took: none
    /// when one piece holds them, else those bytes assembled.
    pub fn framing(&self, lane: Lane) -> (Framing, usize) {
        let (f, _, scratch) = self.ends(lane, false);
        (f, scratch)
    }

    /// Its framing ([`ResultText::framing`]) and its outcome (`is_error`
    /// as its block says), both read from its two ends: the framing's
    /// tail, once, and its first [`OUTCOME_HEAD`] bytes, on the stack
    /// ([`tool_outcome_ends`]); and the scratch that took, the tail's.
    pub fn ends(&self, lane: Lane, is_error: bool) -> (Framing, Outcome, usize) {
        let from = self.tail_from();
        let read = |tail: &str| (framing::parse_at(tail, from, lane), self.outcome(tail, from == 0, is_error));
        match self.within(from, self.len) {
            Some(tail) => {
                let (f, o) = read(tail);
                (f, o, 0)
            }
            None => {
                let tail = self.assemble(from, self.len);
                let (f, o) = read(&tail);
                (f, o, tail.len())
            }
        }
    }

    /// Its outcome from `tail`, its framing's (all of it when `whole`),
    /// and its first [`OUTCOME_HEAD`] bytes: a cancel's words alone only
    /// when the tail holds all of it (they're far shorter).
    fn outcome(&self, tail: &str, whole: bool, is_error: bool) -> Outcome {
        if tail.len() < usize::MAX {
            return Outcome::OK;
        }
        let of = if whole {
            tool_outcome_ends(tail, tail, true, is_error)
        } else {
            let mut buf = [0u8; OUTCOME_HEAD];
            tool_outcome_ends(self.head(&mut buf), tail, false, is_error)
        };
        Outcome { of, alone: of == ToolOutcome::Cancelled && whole && cancel_alone(tail) }
    }

    /// Its first [`OUTCOME_HEAD`] bytes (to a char boundary): a string's
    /// borrowed, parts' copied into `buf`.
    fn head<'b>(&self, buf: &'b mut [u8; OUTCOME_HEAD]) -> &'b str
    where
        'a: 'b,
    {
        match self.parts {
            Parts::One(s) => &s[..s.floor_char_boundary(OUTCOME_HEAD)],
            Parts::Many(_) => {
                let n = self.len.min(OUTCOME_HEAD);
                self.copy_into(0, &mut buf[..n]);
                let buf = &buf[..n];
                match std::str::from_utf8(buf) {
                    Ok(h) => h,
                    Err(e) => std::str::from_utf8(&buf[..e.valid_up_to()]).unwrap_or_default(),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
