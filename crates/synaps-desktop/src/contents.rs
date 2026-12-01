//! What the context holds, for the LIVE section's breakdown
//! ([`crate::rail_stats`]): the conversation's messages by kind, kept as
//! the history arrives (a message at a time, never per streamed delta),
//! and the breakdown made from them when it is drawn ([`breakdown`]).
//!
//! **Estimates, scaled to the real total.** The daemon says the context's
//! size (the last model call's prompt: `Usage` input + cache read + cache
//! write, [`crate::stats::Stats::context`]) and the system prompt's text
//! (`RuntimeView.system_prompt`, its `prompt_inspection.token_estimate`),
//! never the tool definitions or a per-part count. So each part is its
//! bytes over [`BYTES`] (the daemon's own estimate), an image its pixels
//! (the provider's `w × h / 750`, after its resize), and the parts are
//! scaled down to the real total if they overshoot it; what they don't
//! cover is one row (`Tools + other`: the tool definitions the daemon
//! doesn't send, and the estimates' error). Every part is drawn `≈`.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use synaps_client::transcript::{COMPACTION_ACKS, is_compaction_summary};

/// Bytes to a token (the daemon's `token_estimate`: its prompt's bytes / 4).
pub(crate) const BYTES: u64 = 4;
/// The biggest tool results listed under their row.
pub(crate) const TOP: usize = 3;
/// An image whose size can't be read: the provider's largest (a 1568 px
/// long edge at about 1.15 megapixels).
pub(crate) const IMAGE_MAX: u64 = 1600;

/// A part of the context, in the order the breakdown draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    System,
    /// What the estimates don't cover: the tool definitions, and their error.
    Rest,
    Compaction,
    User,
    Assistant,
    Thinking,
    ToolCalls,
    ToolResults,
    Images,
}

/// The parts kept per message, in [`Part`]'s order from `Compaction`.
const KEPT: [Part; 7] = [Part::Compaction, Part::User, Part::Assistant, Part::Thinking, Part::ToolCalls, Part::ToolResults, Part::Images];

impl Part {
    pub(crate) fn name(self, system_known: bool) -> &'static str {
        match self {
            Part::System => "System prompt",
            // Short enough for the panel's name column at its narrowest.
            Part::Rest if system_known => "Tools + other",
            Part::Rest => "System + tools",
            Part::Compaction => "Compaction summary",
            Part::User => "User messages",
            Part::Assistant => "Assistant text",
            Part::Thinking => "Thinking",
            Part::ToolCalls => "Tool calls",
            Part::ToolResults => "Tool results",
            Part::Images => "Images + attachments",
        }
    }

    fn ix(self) -> usize {
        KEPT.iter().position(|p| *p == self).expect("a kept part")
    }
}

/// A big tool result: what made it (the tool and its target) and its size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Big {
    pub(crate) label: Arc<str>,
    pub(crate) tokens: u64,
}

/// The conversation's messages by kind, kept as its history arrives.
#[derive(Clone, Debug, Default)]
pub struct Contents {
    /// Estimated tokens per kept part ([`KEPT`]).
    tokens: [u64; 7],
    /// The biggest tool results (estimated tokens), at most [`TOP`].
    top: Vec<Big>,
    /// Calls whose result hasn't come yet: their labels.
    calls: HashMap<String, Arc<str>>,
    /// The last message was a compaction's summary: an acknowledgement
    /// after it is the compaction's too.
    after_summary: bool,
    /// Assistant messages: one per model call that wrote to the history.
    pub requests: u64,
    /// Tool calls.
    pub tool_calls: u64,
    /// Moves on every change.
    pub rev: u64,
}

impl Contents {
    pub fn reset(&mut self, messages: &[Value]) {
        let rev = self.rev + 1;
        *self = Contents { rev, ..Contents::default() };
        self.append(messages);
    }

    pub fn append(&mut self, messages: &[Value]) {
        for m in messages {
            self.message(m);
        }
        self.rev += 1;
    }

    fn put(&mut self, part: Part, tokens: u64) {
        self.tokens[part.ix()] += tokens;
    }

    fn message(&mut self, m: &Value) {
        let after = std::mem::take(&mut self.after_summary);
        if is_compaction_summary(m) {
            self.put(Part::Compaction, text_tokens(m["content"].as_str().unwrap_or("")));
            self.after_summary = true;
            return;
        }
        let role = m["role"].as_str().unwrap_or("");
        if let Some(s) = m["content"].as_str() {
            if after && role == "assistant" && COMPACTION_ACKS.contains(&s) {
                self.put(Part::Compaction, text_tokens(s));
                return;
            }
            if role == "assistant" {
                self.requests += 1;
                self.put(Part::Assistant, text_tokens(s));
            } else {
                self.put(Part::User, text_tokens(s));
            }
            return;
        }
        if role == "assistant" {
            self.requests += 1;
        }
        for b in m["content"].as_array().into_iter().flatten() {
            match b["type"].as_str().unwrap_or("") {
                "text" if role == "assistant" => self.put(Part::Assistant, text_tokens(b["text"].as_str().unwrap_or(""))),
                "text" => self.put(Part::User, text_tokens(b["text"].as_str().unwrap_or(""))),
                "thinking" => self.put(Part::Thinking, text_tokens(b["thinking"].as_str().unwrap_or(""))),
                "tool_use" => {
                    let name = b["name"].as_str().unwrap_or("");
                    self.tool_calls += 1;
                    self.put(Part::ToolCalls, (name.len() as u64 + json_len(&b["input"])).div_ceil(BYTES));
                    if let Some(id) = b["id"].as_str() {
                        self.calls.insert(id.to_string(), label(name, &b["input"]));
                    }
                }
                "tool_result" => {
                    let (text, images) = result_tokens(&b["content"]);
                    self.put(Part::ToolResults, text);
                    self.put(Part::Images, images);
                    let label = b["tool_use_id"].as_str().and_then(|id| self.calls.remove(id)).unwrap_or_else(|| Arc::from("tool result"));
                    self.keep_big(label, text);
                }
                "image" | "document" => self.put(Part::Images, image_tokens(b)),
                _ => {}
            }
        }
    }

    fn keep_big(&mut self, label: Arc<str>, tokens: u64) {
        if tokens == 0 || (self.top.len() == TOP && self.top.last().is_some_and(|b| b.tokens >= tokens)) {
            return;
        }
        let at = self.top.partition_point(|b| b.tokens >= tokens);
        self.top.insert(at, Big { label, tokens });
        self.top.truncate(TOP);
    }

    /// Estimated tokens of `part` (a kept one).
    pub(crate) fn tokens(&self, part: Part) -> u64 {
        KEPT.iter().position(|p| *p == part).map_or(0, |i| self.tokens[i])
    }
}

/// A text's estimated tokens.
fn text_tokens(s: &str) -> u64 {
    (s.len() as u64).div_ceil(BYTES)
}

/// A JSON value's size as sent, without writing it: its strings, keys and
/// punctuation.
pub(crate) fn json_len(v: &Value) -> u64 {
    match v {
        Value::Null => 4,
        Value::Bool(b) => 4 + u64::from(!*b),
        Value::Number(n) => n.to_string().len() as u64,
        Value::String(s) => s.len() as u64 + 2,
        Value::Array(a) => 2 + a.iter().map(json_len).sum::<u64>() + (a.len() as u64).saturating_sub(1),
        Value::Object(o) => 2 + o.iter().map(|(k, v)| k.len() as u64 + 3 + json_len(v)).sum::<u64>() + (o.len() as u64).saturating_sub(1),
    }
}

/// A tool result's text and image tokens (its content a string, or blocks).
fn result_tokens(content: &Value) -> (u64, u64) {
    if let Some(s) = content.as_str() {
        return (text_tokens(s), 0);
    }
    let (mut text, mut images) = (0, 0);
    for b in content.as_array().into_iter().flatten() {
        match b["type"].as_str().unwrap_or("") {
            "text" => text += text_tokens(b["text"].as_str().unwrap_or("")),
            "image" | "document" => images += image_tokens(b),
            _ => {}
        }
    }
    (text, images)
}

/// A call's label: its tool and what it acted on (a path's file, a
/// command's first words, a pattern), cut to 48 characters.
pub(crate) fn label(name: &str, input: &Value) -> Arc<str> {
    let target = ["path", "file_path", "command", "pattern", "url", "query", "agent", "name"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))
        .map(|t| {
            let t = t.lines().next().unwrap_or("").trim();
            if t.contains('/') && !t.contains(' ') { t.rsplit('/').find(|s| !s.is_empty()).unwrap_or(t) } else { t }
        })
        .unwrap_or("");
    let mut s = if target.is_empty() { name.to_string() } else { format!("{name}  {target}") };
    if s.chars().count() > 48 {
        s = s.chars().take(47).collect::<String>() + "…";
    }
    Arc::from(s)
}

/// An image block's tokens: its pixels after the provider's resize (long
/// edge at most 1568 px, about 1.15 megapixels), `w × h / 750`; one whose
/// size can't be read (a URL, a format not read here, a document), the
/// most an image takes ([`IMAGE_MAX`]). A document: its bytes.
pub(crate) fn image_tokens(b: &Value) -> u64 {
    let src = &b["source"];
    let data = src["data"].as_str().unwrap_or("");
    if b["type"] == "document" {
        let bytes = if src["type"] == "base64" { data.len() as u64 * 3 / 4 } else { data.len() as u64 };
        return bytes.div_ceil(BYTES).max(1);
    }
    let Some((w, h)) = (src["type"] == "base64").then(|| dims(&b64(data, 96 * 1024))).flatten() else { return IMAGE_MAX };
    let (mut w, mut h) = (f64::from(w), f64::from(h));
    let long = w.max(h);
    if long > 1568. {
        let k = 1568. / long;
        (w, h) = (w * k, h * k);
    }
    let area = w * h;
    if area > 1_150_000. {
        let k = (1_150_000. / area).sqrt();
        (w, h) = (w * k, h * k);
    }
    ((w * h / 750.).ceil() as u64).clamp(1, IMAGE_MAX)
}

/// The first `max` characters of base64 `s`, decoded (what decodes).
fn b64(s: &str, max: usize) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(max * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for c in s.bytes().take(max).filter_map(val) {
        acc = (acc << 6) | u32::from(c);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    out
}

/// An image's width and height from its header: PNG, GIF, WebP, JPEG.
pub(crate) fn dims(d: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| Some(u32::from(u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?])));
    let le16 = |i: usize| Some(u32::from(u16::from_le_bytes([*d.get(i)?, *d.get(i + 1)?])));
    let be32 = |i: usize| Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?));
    if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((be32(16)?, be32(20)?));
    }
    if d.starts_with(b"GIF8") {
        return Some((le16(6)?, le16(8)?));
    }
    if d.starts_with(b"RIFF") && d.get(8..12) == Some(b"WEBP") {
        let le24 = |i: usize| Some(u32::from_le_bytes([*d.get(i)?, *d.get(i + 1)?, *d.get(i + 2)?, 0]));
        return match d.get(12..16)? {
            b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
            b"VP8 " => Some((le16(26)? & 0x3fff, le16(28)? & 0x3fff)),
            b"VP8L" => {
                let b = u32::from_le_bytes(d.get(21..25)?.try_into().ok()?);
                Some(((b & 0x3fff) + 1, ((b >> 14) & 0x3fff) + 1))
            }
            _ => None,
        };
    }
    if d.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < d.len() {
            if d[i] != 0xff {
                i += 1;
                continue;
            }
            let m = d[i + 1];
            if matches!(m, 0xc0..=0xcf) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                return Some((be16(i + 7)?, be16(i + 5)?));
            }
            if m == 0xd8 || m == 0x01 || (0xd0..=0xd7).contains(&m) || m == 0xff {
                i += if m == 0xff { 1 } else { 2 };
                continue;
            }
            i += 2 + be16(i + 2)? as usize;
        }
    }
    None
}

/// One row of the breakdown.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub(crate) part: Part,
    pub(crate) tokens: u64,
    /// Of the total, 0..=1.
    pub(crate) share: f64,
}

/// The breakdown as drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Breakdown {
    /// The real total (the last call's prompt), when one has been seen.
    pub(crate) total: Option<u64>,
    /// What the rows add up to: the real total, else their own sum.
    pub(crate) sum: u64,
    /// The parts with tokens, in [`Part`]'s order.
    pub(crate) rows: Vec<Row>,
    /// The biggest tool results, scaled as the rows are.
    pub(crate) top: Vec<Big>,
    /// The system prompt's size came from the daemon.
    pub(crate) system_known: bool,
    /// The estimates were scaled down by this (1: they fit under the total).
    pub(crate) scale: f64,
    /// Not scaled: the last call's prompt, measured before this desk had
    /// the history it held (an attach's replay said it).
    pub(crate) unpaired: Option<u64>,
}

/// The breakdown of `c`, the system prompt `system` (estimated tokens,
/// when the daemon sent it), against the real total `total` (when a model
/// call has said it). Under a total the rows add up to it exactly: the
/// estimates, scaled down if they overshoot it, and the rest.
pub(crate) fn breakdown(c: &Contents, system: Option<u64>, total: Option<u64>) -> Breakdown {
    let mut est: Vec<(Part, u64)> = Vec::with_capacity(9);
    if let Some(s) = system {
        est.push((Part::System, s));
    }
    est.extend(KEPT.iter().map(|p| (*p, c.tokens(*p))));
    let sum_est: u64 = est.iter().map(|(_, t)| t).sum();
    let scale = match total {
        Some(t) if sum_est > t && sum_est > 0 => t as f64 / sum_est as f64,
        _ => 1.,
    };
    let mut parts: Vec<(Part, u64)> = est.iter().map(|(p, t)| (*p, (*t as f64 * scale).round() as u64)).collect();
    let sum = match total {
        Some(t) => {
            let got: u64 = parts.iter().map(|(_, t)| t).sum();
            if scale < 1. {
                // Scaled down to it: the rounding's difference on the largest part.
                if let Some(big) = parts.iter_mut().max_by_key(|(_, t)| *t) {
                    big.1 = (big.1 + t).saturating_sub(got);
                }
            } else {
                parts.insert(usize::from(system.is_some()), (Part::Rest, t - got));
            }
            t
        }
        None => sum_est,
    };
    let rows = parts
        .into_iter()
        .filter(|(_, t)| *t > 0)
        .map(|(part, tokens)| Row { part, tokens, share: if sum > 0 { tokens as f64 / sum as f64 } else { 0. } })
        .collect();
    let top = c.top.iter().map(|b| Big { label: b.label.clone(), tokens: (b.tokens as f64 * scale).round() as u64 }).collect();
    Breakdown { total, sum, rows, top, system_known: system.is_some(), scale, unpaired: None }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn msgs() -> Vec<Value> {
        vec![
            json!({"role": "user", "content": "a".repeat(400)}),
            json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "t".repeat(800), "signature": "s"},
                {"type": "text", "text": "b".repeat(200)},
                {"type": "tool_use", "id": "t1", "name": "read", "input": {"path": "/w/src/app.rs"}},
                {"type": "tool_use", "id": "t2", "name": "bash", "input": {"command": "cargo test\n--all"}}]}),
            json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": "r".repeat(4000)},
                {"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "o".repeat(1200)}]}]}),
        ]
    }

    #[test]
    fn messages_are_kept_by_kind() {
        let mut c = Contents::default();
        c.reset(&msgs());
        assert_eq!(c.tokens(Part::User), 100);
        assert_eq!(c.tokens(Part::Thinking), 200);
        assert_eq!(c.tokens(Part::Assistant), 50);
        assert_eq!(c.tokens(Part::ToolResults), 1300);
        assert!(c.tokens(Part::ToolCalls) > 0);
        assert_eq!((c.requests, c.tool_calls), (1, 2));
        assert_eq!(c.top, vec![Big { label: "read  app.rs".into(), tokens: 1000 }, Big { label: "bash  cargo test".into(), tokens: 300 }]);
        assert!(c.calls.is_empty(), "each call's label goes with its result");
        // Appended a message at a time, the same.
        let mut d = Contents::default();
        for m in msgs() {
            d.append(&[m]);
        }
        assert_eq!((d.tokens, d.requests, d.tool_calls, d.top), (c.tokens, c.requests, c.tool_calls, c.top.clone()));
        assert!(d.rev > c.rev, "every change moves rev");
    }

    #[test]
    fn a_compaction_summary_and_its_ack_are_the_compactions() {
        let mut c = Contents::default();
        c.reset(&[
            json!({"role": "user", "content": format!("The conversation history before this point was compacted into the following summary:\n\n<context-summary>{}</context-summary>", "s".repeat(1000))}),
            json!({"role": "assistant", "content": COMPACTION_ACKS[0]}),
            json!({"role": "user", "content": "next"}),
        ]);
        assert!(c.tokens(Part::Compaction) > 250);
        assert_eq!(c.tokens(Part::Assistant), 0, "the ack is the compaction's");
        assert_eq!(c.requests, 0);
        assert_eq!(c.tokens(Part::User), 1);
    }

    /// Under the real total the rows add up to it exactly; the rest is
    /// one row; estimates that overshoot are scaled down to it.
    #[test]
    fn the_rows_add_up_to_the_real_total() {
        let mut c = Contents::default();
        c.reset(&msgs());
        let est: u64 = KEPT.iter().map(|p| c.tokens(*p)).sum();
        let b = breakdown(&c, Some(3000), Some(est + 3000 + 12_000));
        assert_eq!(b.rows.iter().map(|r| r.tokens).sum::<u64>(), b.sum);
        assert_eq!(b.sum, est + 15_000);
        assert_eq!(b.rows[0].part, Part::System);
        assert_eq!(b.rows[1], Row { part: Part::Rest, tokens: 12_000, share: 12_000. / b.sum as f64 });
        assert_eq!(b.scale, 1.);
        assert!((b.rows.iter().map(|r| r.share).sum::<f64>() - 1.).abs() < 1e-9);
        // Overshooting: scaled to it, no rest.
        let b = breakdown(&c, Some(3000), Some(1000));
        assert_eq!(b.rows.iter().map(|r| r.tokens).sum::<u64>(), 1000);
        assert!(b.rows.iter().all(|r| r.part != Part::Rest));
        assert!(b.scale < 1.);
        assert_eq!(b.top[0].tokens, (1000. * b.scale).round() as u64);
        // No system prompt from the daemon: the rest says it holds it.
        let b = breakdown(&c, None, Some(est + 500));
        assert_eq!(b.rows[0].part, Part::Rest);
        assert_eq!(Part::Rest.name(b.system_known), "System + tools");
        // No total yet: the estimates alone.
        let b = breakdown(&c, Some(10), None);
        assert_eq!((b.total, b.sum), (None, est + 10));
        assert!(b.rows.iter().all(|r| r.part != Part::Rest));
    }

    #[test]
    fn an_images_tokens_are_its_pixels() {
        let png = |w: u32, h: u32| {
            let mut d = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            d.extend(w.to_be_bytes());
            d.extend(h.to_be_bytes());
            d.extend([8, 6, 0, 0, 0]);
            d
        };
        assert_eq!(dims(&png(800, 600)), Some((800, 600)));
        let enc = |d: &[u8]| {
            const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut s = String::new();
            for ch in d.chunks(3) {
                let n = ch.iter().enumerate().fold(0u32, |a, (i, b)| a | u32::from(*b) << (16 - 8 * i));
                for i in 0..=ch.len() {
                    s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                }
            }
            s
        };
        let img = |d: &[u8]| json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": enc(d)}});
        assert_eq!(image_tokens(&img(&png(800, 600))), 640);
        // Past the long edge: resized, then capped by area.
        assert_eq!(image_tokens(&img(&png(4000, 3000))), 1534);
        assert_eq!(image_tokens(&json!({"type": "image", "source": {"type": "url", "url": "x"}})), IMAGE_MAX);
        let gif = b"GIF89a\x40\x01\xf0\x00";
        assert_eq!(dims(gif), Some((320, 240)));
        let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 17, 8, 0, 100, 0, 200, 3, 0, 0, 0];
        assert_eq!(dims(&jpeg), Some((200, 100)));
        let mut c = Contents::default();
        c.reset(&[json!({"role": "user", "content": [img(&png(800, 600)), {"type": "text", "text": "see"}]})]);
        assert_eq!((c.tokens(Part::Images), c.tokens(Part::User)), (640, 1));
    }

    #[test]
    fn labels_name_the_tool_and_its_target() {
        assert_eq!(&*label("edit", &json!({"path": "/a/b/c.rs"})), "edit  c.rs");
        assert_eq!(&*label("bash", &json!({"command": "ls -la /tmp\nrm x"})), "bash  ls -la /tmp");
        assert_eq!(&*label("todo", &json!({})), "todo");
        assert_eq!(label("bash", &json!({"command": "x".repeat(80)})).chars().count(), 48);
    }

    #[test]
    fn json_len_is_the_written_length() {
        for v in [json!({"a": [1, "two", null, true, false], "b": {"c": 1.5}}), json!("x"), json!([])] {
            assert_eq!(json_len(&v), serde_json::to_string(&v).unwrap().len() as u64, "{v}");
        }
    }
}
