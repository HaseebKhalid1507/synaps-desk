//! A file's Changes (DESIGN §7.6): each call on its path as the desk saw
//! it ([`crate::wirefiles::Entry`]: its time, tool, outcome, where it was
//! heard, its order note), and the body of each entry on screen, made off
//! the UI thread from the ledger's text. No GPUI.
//!
//! - **edit:** `old_string` → `new_string`, both from the ledger.
//! - **multi_edit:** its ops naming the path, as written (patterns and
//!   placeholders as the rail shows them).
//! - **write:** `wrote N lines`, and its diff from the version it followed
//!   while both are kept.
//! - **bash, powershell:** the command, and `its effect isn't on the wire`.
//!
//! What the agent asked for, never checked against the file. A body is
//! view state: at most [`BODY_ROWS_MAX`] rows, its last saying what isn't
//! shown; each row at most [`LINE_DRAW_MAX`] characters, the count of
//! those past them kept and drawn (`…+N`). A multi_edit's ops are read as
//! its body needs them, never parsed into a tree (Shady #180 R180-01).

use std::borrow::Cow;
use std::fmt;
use std::time::Instant;

use serde::Deserializer as _;
use serde::de::{self, DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

use synaps_client::transcript::capture::Refused;
use synaps_client::transcript::reads::ReadView;

use crate::diff::{self, Diff, Side};
use crate::filetext::{self, Drawn, LINE_DRAW_MAX, Tone, grouped};
use crate::viewcache::Extra;
use crate::wirefiles::{self, Clock, Entry, Held, Order, Outcome, PathKey, SourceId};

/// Changes' heading (§7.6).
pub(crate) const HEADING: &str = "What the agent asked for, in the order the desk saw it. Not checked against the file.";
/// An entry whose text the ledger let go of (or never kept).
pub(crate) const NOT_KEPT: &str = "its text is no longer kept";
/// A shell call's line.
pub(crate) const SHELL_EFFECT: &str = "its effect isn't on the wire";
/// A write with the lines of the version it followed.
pub(crate) const SAME_LINES: &str = "the same lines as the version before it";
/// A whole file whose last line has no newline.
pub(crate) const NO_NEWLINE: &str = "no newline at the end";
/// The most rows a body has, its last saying what's past them.
pub(crate) const BODY_ROWS_MAX: usize = 400;
/// Work a multi_edit's body reserves per byte of its ops' JSON, to read
/// them: the reader's scratch (up to twice an escaped string's text, a
/// realloc's old block and its new at once: three times) and one op's own
/// strings (its bytes at most). Nothing else is built: an op's other
/// fields are skipped unread. Measured in `changes_tests.rs`
/// `a_multi_edits_body_takes_no_more_than_it_reserves`.
pub(crate) const OPS_READ_BYTES: usize = 4;
/// Lines alike shown around a change.
pub(crate) const CONTEXT: u32 = 3;

/// How a body's row is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mark {
    /// Alike in both (context).
    Same,
    /// The old side's.
    Gone,
    /// The new side's.
    Added,
    /// The desk's words.
    Note,
}

/// One row of a body: how it's drawn, its text (one line, cut at
/// [`LINE_DRAW_MAX`] characters) and the characters cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BodyRow {
    pub(crate) mark: Mark,
    pub(crate) text: Box<str>,
    pub(crate) cut: usize,
}

impl BodyRow {
    /// As drawn: the source view's way (controls, bidi marks and tabs
    /// visible), then `…+N` for the characters cut (§7.1).
    pub(crate) fn drawn(&self) -> Drawn {
        let mut d = filetext::styled(&self.text, &[]);
        if self.cut > 0 {
            let at = d.text.len();
            d.text.push_str(&format!("…+{}", grouped(self.cut as u64)));
            d.runs.push((at..d.text.len(), Tone::Control));
            d.more = self.cut;
        }
        d
    }
}

/// An entry's body, as made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Body {
    pub(crate) rows: Vec<BodyRow>,
}

impl Body {
    /// What it holds (view state).
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.rows.capacity() * std::mem::size_of::<BodyRow>()
            + self.rows.iter().map(|r| r.text.len()).sum::<usize>()
    }

    /// Room for `n` more rows, the last row kept for what's past them.
    fn room(&self, n: usize) -> bool {
        self.rows.len() + n < BODY_ROWS_MAX
    }

    /// A row, unless the body is full.
    fn push(&mut self, mark: Mark, text: &str) -> bool {
        if !self.room(1) {
            return false;
        }
        self.row(mark, text);
        true
    }

    fn row(&mut self, mark: Mark, text: &str) {
        let at = text.char_indices().nth(LINE_DRAW_MAX).map_or(text.len(), |(i, _)| i);
        self.rows.push(BodyRow { mark, text: text[..at].into(), cut: text[at..].chars().count() });
    }

    /// Its last row, once full: what isn't shown, `lines` of the change it
    /// stopped in and `ops` after it (only lines alike: `⋯`).
    fn rest(&mut self, Rest { lines, ops }: Rest) {
        let n = |k: usize, one: &str, many: &str| format!("{} more {}", grouped(k as u64), if k == 1 { one } else { many });
        let words = match (lines, ops) {
            (0, 0) => "⋯".to_string(),
            (l, 0) => format!("… {}", n(l, "line", "lines")),
            (0, o) => format!("… {}", n(o, "op", "ops")),
            (l, o) => format!("… {}, and {}", n(l, "line", "lines"), n(o, "op", "ops")),
        };
        // Its slot, kept by every row before it.
        debug_assert!(self.rows.len() < BODY_ROWS_MAX);
        self.row(Mark::Note, &words);
    }
}

/// What a full body doesn't show: lines of the change it stopped in, ops
/// after it.
#[derive(Clone, Copy, Debug, Default)]
struct Rest {
    lines: usize,
    ops: usize,
}

/// What a body is made from: the texts a job borrowed from the ledger.
pub(crate) enum Made<'a> {
    Edit {
        old: &'a str,
        new: &'a str,
    },
    /// A multi_edit's ops (its `edits`, as JSON): those naming `key` (as
    /// spelled in `cwd`).
    Ops {
        json: &'a str,
        cwd: &'a str,
        key: &'a PathKey,
    },
    /// A write's content (`len` its whole length: more if an excerpt), and
    /// the version it followed.
    Write {
        content: &'a str,
        len: usize,
        prev: Option<Side<'a>>,
    },
    /// A shell call's command (`len` its whole length).
    Shell {
        command: &'a str,
        len: usize,
    },
}

/// The most a body made from texts of `bytes` (all its texts) holds: its
/// rows (each with room for a note's words and its allocation), their
/// text at most what it's made of.
pub(crate) fn estimate(bytes: usize) -> usize {
    std::mem::size_of::<Body>() + BODY_ROWS_MAX * (std::mem::size_of::<BodyRow>() + 64) + bytes.min(BODY_ROWS_MAX * LINE_DRAW_MAX * 4)
}

/// Work a body made from texts of `old` and `new` bytes (and a
/// multi_edit's `json`) reserves: its diff's (a line a byte at most), the
/// ops parsed (their strings, values and maps), the rows it builds.
pub(crate) fn scratch(old: usize, new: usize, json: usize) -> usize {
    diff::scratch(old + 1, new + 1) + OPS_READ_BYTES * json + estimate(old + new + json)
}

/// A line cursor on a side, forward only.
struct Cursor<'a> {
    side: Side<'a>,
    it: std::str::SplitInclusive<'a, char>,
    at: u32,
}

impl<'a> Cursor<'a> {
    fn new(side: Side<'a>) -> Self {
        Cursor { side, it: side.text().split_inclusive('\n'), at: 0 }
    }

    fn to(&mut self, k: u32) {
        while self.at < k {
            self.it.next();
            self.at += 1;
        }
    }

    /// The next line, and whether it's a whole text's last with no newline.
    fn take(&mut self) -> (&'a str, bool) {
        self.at += 1;
        let p = self.it.next().unwrap_or("");
        (self.side.line(p), !p.ends_with('\n') && !p.is_empty())
    }
}

/// `d`'s rows (`old` → `new`): each change with up to [`CONTEXT`] lines
/// alike around it, `⋯` where lines alike are skipped; `eol`: say a whole
/// file's missing final newline (with its line, or neither). `Err`: the
/// body is full, these lines of it not shown.
fn rows(out: &mut Body, old: Side<'_>, new: Side<'_>, d: &Diff, eol: bool) -> Result<(), usize> {
    let lines = new.lines() as u32;
    // Hunk `i`'s lines alike before and after it (after `last`).
    let around = |i: usize, last: u32| {
        let h = &d.hunks[i];
        let next = d.hunks.get(i + 1).map_or(lines, |n| n.new.start);
        (h.new.start.saturating_sub(CONTEXT).max(last), (h.new.end + CONTEXT).min(next).min(lines))
    };
    let mut planned = 0usize;
    let mut last = 0u32;
    for (i, h) in d.hunks.iter().enumerate() {
        let (from, to) = around(i, last);
        planned += (h.new.start - from + to - h.new.end) as usize + h.old.len() + h.new.len();
        last = to;
    }
    let (mut a, mut b) = (Cursor::new(old), Cursor::new(new));
    let (mut done, mut last) = (0usize, 0u32);
    for (i, h) in d.hunks.iter().enumerate() {
        let (from, to) = around(i, last);
        if from > last && !out.push(Mark::Note, "⋯") {
            return Err(planned - done);
        }
        b.to(from);
        a.to(h.old.start);
        let steps =
            [(Mark::Same, from..h.new.start), (Mark::Gone, h.old.clone()), (Mark::Added, h.new.clone()), (Mark::Same, h.new.end..to)];
        for (mark, range) in steps {
            for _ in range {
                let (line, open) = if mark == Mark::Gone { a.take() } else { b.take() };
                let note = eol && open;
                if !out.room(1 + usize::from(note)) {
                    return Err(planned - done);
                }
                done += 1;
                out.row(mark, line);
                if note {
                    out.row(Mark::Note, NO_NEWLINE);
                }
            }
        }
        last = to;
    }
    if !d.hunks.is_empty() && last < lines && !out.push(Mark::Note, "⋯") {
        return Err(0);
    }
    Ok(())
}

/// An entry's body from what it was made of, its diffs within `deadline`.
/// `None`: `stop` said so.
pub(crate) fn body(made: Made<'_>, deadline: Instant, stop: &dyn Fn() -> bool) -> Option<Body> {
    let mut out = Body::default();
    let rest = match made {
        Made::Edit { old, new } => change(&mut out, old, new, deadline, stop)?.err().map(|lines| Rest { lines, ops: 0 }),
        Made::Ops { json, cwd, key } => ops(&mut out, json, cwd, key, deadline, stop)?,
        Made::Write { content, len, prev } => {
            let whole = Side::whole(content);
            let n = whole.lines();
            let excerpt =
                if len > content.len() { format!(" (the first {} kept)", crate::wirefiles::size(content.len())) } else { String::new() };
            out.push(Mark::Note, &format!("wrote {} {}{excerpt}", grouped(n as u64), if n == 1 { "line" } else { "lines" }));
            // Its diff from the version it followed, while both are kept.
            match prev.filter(|_| excerpt.is_empty()) {
                Some(prev) => {
                    let d = diff::diff(prev, whole, deadline, stop)?;
                    if d.block {
                        out.push(Mark::Note, &diff::block_words(&d.hunks[0]));
                    } else if d.hunks.is_empty() {
                        out.push(Mark::Note, SAME_LINES);
                    }
                    rows(&mut out, prev, whole, &d, true).err().map(|lines| Rest { lines, ops: 0 })
                }
                None => None,
            }
        }
        Made::Shell { command, len } => {
            // Its lines, room left for the lines after them.
            let room = BODY_ROWS_MAX - 4;
            for line in command.lines().take(room) {
                out.push(Mark::Same, line);
            }
            let more = command.lines().count().saturating_sub(room);
            if more > 0 {
                out.push(Mark::Note, &format!("… {} more {}", grouped(more as u64), if more == 1 { "line" } else { "lines" }));
            }
            if len > command.len() {
                out.push(
                    Mark::Note,
                    &format!("… (the first {} of {} kept)", crate::wirefiles::size(command.len()), crate::wirefiles::size(len)),
                );
            }
            out.push(Mark::Note, SHELL_EFFECT);
            None
        }
    };
    if let Some(rest) = rest {
        out.rest(rest);
    }
    out.rows.shrink_to_fit();
    Some(out)
}

/// A multi_edit's ops naming `key`, each as written, until the body is
/// full: what it doesn't show, if anything. Read twice, as they're needed
/// (their count, then each op's strings in turn): nothing kept of an op
/// past its rows. `None`: `stop` said so.
fn ops(out: &mut Body, json: &str, cwd: &str, key: &PathKey, deadline: Instant, stop: &dyn Fn() -> bool) -> Option<Option<Rest>> {
    let mut n = 0usize;
    each_op(json, cwd, key, true, stop, &mut |_| {
        n += 1;
        true
    })?;
    if n == 0 {
        out.push(Mark::Note, "no op of it names this file as spelled here");
        return Some(None);
    }
    let (mut i, mut rest, mut stopped) = (0usize, None, false);
    each_op(json, cwd, key, false, stop, &mut |e| {
        let what = if n > 1 { format!("{}. {}", i + 1, e.op) } else { e.op.to_string() };
        let (op, mode) = (&*e.op, &*e.mode);
        let heading = match (op, mode) {
            ("replace", "" | "exact") | ("append_jsonl", _) => what,
            // Another op, or a replace by a pattern: where, as written (a
            // pattern, not the text it replaces).
            _ if e.anchor.is_empty() => what,
            _ => format!("{what}, {}: {}", if mode.is_empty() { "exact" } else { mode }, e.anchor),
        };
        if !out.push(Mark::Note, &heading) {
            rest = Some(Rest { lines: 0, ops: n - i });
            return false;
        }
        i += 1;
        let shown = match (op, mode) {
            ("replace", "" | "exact") => change(out, &e.anchor, &e.text, deadline, stop),
            ("append_jsonl", _) => Some(if out.push(Mark::Added, "{…}") { Ok(()) } else { Err(1) }),
            _ => change(out, "", &e.text, deadline, stop),
        };
        match shown {
            Some(Ok(())) => true,
            Some(Err(lines)) => {
                rest = Some(Rest { lines, ops: n - i });
                false
            }
            None => {
                stopped = true;
                false
            }
        }
    })?;
    (!stopped).then_some(rest)
}

/// `old` → `new` (an edit's strings): its changes with their context.
/// `Err`: the body is full, these lines not shown.
fn change(out: &mut Body, old: &str, new: &str, deadline: Instant, stop: &dyn Fn() -> bool) -> Option<Result<(), usize>> {
    let (a, b) = (Side::whole(old), Side::whole(new));
    let d = diff::diff(a, b, deadline, stop)?;
    if d.block {
        // Full: its lines, counted, say it.
        out.push(Mark::Note, &diff::block_words(&d.hunks[0]));
    }
    Some(rows(out, a, b, &d, false))
}

// ── a multi_edit's ops, read as they're needed ────────────────────────

/// One op's strings, as its body needs them: borrowed from the JSON unless
/// escaped. Any other field (an `append_jsonl`'s `value`) is skipped
/// unread, never built; so is a string field's value that isn't a string.
#[derive(Default)]
struct OpText<'a> {
    path: Cow<'a, str>,
    op: Cow<'a, str>,
    anchor: Cow<'a, str>,
    mode: Cow<'a, str>,
    text: Cow<'a, str>,
}

/// Each op in `json` naming `key` (as spelled in `cwd`) to `f`, in order,
/// until it says no more (`path`: only its path read). Not ops at all:
/// none. `None`: `stop` said so.
fn each_op<'a>(
    json: &'a str,
    cwd: &str,
    key: &PathKey,
    path: bool,
    stop: &dyn Fn() -> bool,
    f: &mut dyn FnMut(OpText<'a>) -> bool,
) -> Option<()> {
    struct Ops<'s, 'a> {
        cwd: &'s str,
        key: &'s PathKey,
        path: bool,
        stop: &'s dyn Fn() -> bool,
        f: &'s mut dyn FnMut(OpText<'a>) -> bool,
        stopped: bool,
    }
    impl<'a> Visitor<'a> for &mut Ops<'_, 'a> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a multi_edit's ops")
        }
        fn visit_seq<A: SeqAccess<'a>>(self, mut seq: A) -> Result<(), A::Error> {
            let mut more = true;
            while more {
                let Some(op) = seq.next_element_seed(Op { path: self.path })? else { return Ok(()) };
                if (self.stop)() {
                    self.stopped = true;
                    return Err(de::Error::custom("stopped"));
                }
                if PathKey::new(self.cwd, &op.path) == *self.key {
                    more = (self.f)(op);
                }
            }
            // The rest skipped unread.
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(())
        }
    }
    let mut ops = Ops { cwd, key, path, stop, f, stopped: false };
    let mut de = serde_json::Deserializer::from_str(json);
    // Not ops (an object, a string, not JSON): none, as before; what an
    // op said before a fault in the text stays said.
    let _ = (&mut de).deserialize_seq(&mut ops);
    (!ops.stopped).then_some(())
}

/// One op read: its strings (`path`: only its path), the rest skipped.
#[derive(Clone, Copy)]
struct Op {
    path: bool,
}

impl<'a> DeserializeSeed<'a> for Op {
    type Value = OpText<'a>;
    fn deserialize<D: de::Deserializer<'a>>(self, d: D) -> Result<OpText<'a>, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'a> Visitor<'a> for Op {
    type Value = OpText<'a>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an op")
    }
    fn visit_map<A: MapAccess<'a>>(self, mut m: A) -> Result<OpText<'a>, A::Error> {
        let mut op = OpText::default();
        while let Some(field) = m.next_key::<Field>()? {
            let slot = match field {
                Field::Path => &mut op.path,
                Field::Op if !self.path => &mut op.op,
                Field::Anchor if !self.path => &mut op.anchor,
                Field::Mode if !self.path => &mut op.mode,
                Field::Text if !self.path => &mut op.text,
                _ => {
                    m.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            *slot = m.next_value::<Text<'a>>()?.0;
        }
        Ok(op)
    }
    fn visit_seq<A: SeqAccess<'a>>(self, seq: A) -> Result<OpText<'a>, A::Error> {
        skip_seq(seq).map(|()| OpText::default())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<OpText<'a>, E> {
        Ok(OpText::default())
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<OpText<'a>, E> {
        Ok(OpText::default())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<OpText<'a>, E> {
        Ok(OpText::default())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<OpText<'a>, E> {
        Ok(OpText::default())
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<OpText<'a>, E> {
        Ok(OpText::default())
    }
    fn visit_unit<E: de::Error>(self) -> Result<OpText<'a>, E> {
        Ok(OpText::default())
    }
}

/// An op's field: those its body reads, by name; any other.
enum Field {
    Path,
    Op,
    Anchor,
    Mode,
    Text,
    Other,
}

impl<'a> de::Deserialize<'a> for Field {
    fn deserialize<D: de::Deserializer<'a>>(d: D) -> Result<Field, D::Error> {
        struct Name;
        impl Visitor<'_> for Name {
            type Value = Field;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a field's name")
            }
            fn visit_str<E: de::Error>(self, name: &str) -> Result<Field, E> {
                Ok(match name {
                    "path" => Field::Path,
                    "op" => Field::Op,
                    "anchor" => Field::Anchor,
                    "anchor_mode" => Field::Mode,
                    "text" => Field::Text,
                    _ => Field::Other,
                })
            }
        }
        d.deserialize_identifier(Name)
    }
}

/// A string field's value: its text (borrowed unless escaped); anything
/// else, none (skipped unread).
struct Text<'a>(Cow<'a, str>);

impl<'a> de::Deserialize<'a> for Text<'a> {
    fn deserialize<D: de::Deserializer<'a>>(d: D) -> Result<Text<'a>, D::Error> {
        struct Value;
        impl<'a> Visitor<'a> for Value {
            type Value = Text<'a>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a value")
            }
            fn visit_borrowed_str<E: de::Error>(self, s: &'a str) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Borrowed(s)))
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Owned(s.to_owned())))
            }
            fn visit_seq<A: SeqAccess<'a>>(self, seq: A) -> Result<Text<'a>, A::Error> {
                skip_seq(seq).map(|()| Text(Cow::Borrowed("")))
            }
            fn visit_map<A: MapAccess<'a>>(self, mut m: A) -> Result<Text<'a>, A::Error> {
                while m.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Text(Cow::Borrowed("")))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Borrowed("")))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Borrowed("")))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Borrowed("")))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Borrowed("")))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Text<'a>, E> {
                Ok(Text(Cow::Borrowed("")))
            }
        }
        d.deserialize_any(Value)
    }
}

/// A sequence's elements, skipped unread.
fn skip_seq<'a, A: SeqAccess<'a>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<IgnoredAny>()?.is_some() {}
    Ok(())
}

/// An entry's line (§7.6): its time, its tool (a shell's touch), its
/// outcome, what a read showed, where it was heard, its order note. Never a
/// claim about the file.
pub(crate) fn header(e: &Entry, clock: Clock<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(e.at.as_deref().and_then(clock));
    parts.push(if e.verb.is_empty() { e.tool.to_string() } else { format!("{}: {}", e.tool, e.verb) });
    parts.push(match (&e.outcome, e.tool) {
        (Outcome::Running, _) => "running…".into(),
        (Outcome::Done, _) => "reported successful".into(),
        (Outcome::Failed(said), "multi_edit") => format!("failed: {said} (it may have changed the file before it failed)"),
        (Outcome::Failed(said), _) if said.is_empty() => "failed".into(),
        (Outcome::Failed(said), _) => format!("failed: {said}"),
        (Outcome::NotRun, _) => "didn't run: nothing changed".into(),
        (Outcome::Unsure, _) => "cancelled or not known: it may or may not have landed".into(),
    });
    match &e.read {
        Some(ReadView::Lines(l)) if l.complete() => {
            parts.push(format!("{} {}", grouped(l.shown()), if l.shown() == 1 { "line" } else { "lines" }))
        }
        Some(ReadView::Lines(l)) => {
            let of = l.total.map(|t| format!(" of {}", grouped(t))).unwrap_or_default();
            parts.push(format!("lines {}{of}", wirefiles::spans(l)));
        }
        Some(ReadView::EmptyFile) => parts.push("an empty file".into()),
        Some(ReadView::Unchanged(_)) => parts.push("unchanged since an earlier read".into()),
        Some(ReadView::NoLines) => parts.push("no lines in that range".into()),
        Some(ReadView::Unrecognized) => parts.push(wirefiles::UNRECOGNIZED.into()),
        Some(ReadView::Dropped) => parts.push(wirefiles::NOT_KEPT_HISTORY.into()),
        Some(ReadView::Image) | None => {}
    }
    if e.live {
        parts.push("as heard live".into());
    }
    match e.order {
        Some(Order::Proved) => parts.push("in the order heard".into()),
        Some(Order::Unknown { changes }) => parts.push(format!("{changes} changes in one step; the order they ran in isn't known")),
        None => {}
    }
    parts.join(" · ")
}

/// Entry `e`'s body's key, if it has one to make (`kept`: whether a
/// source is held): its input kept, not a read's; a write's version before
/// it while kept, its whole content kept; a multi_edit's, for path `key`.
pub(crate) fn body_key(e: &Entry, key: &PathKey, kept: impl Fn(SourceId) -> bool) -> Option<Extra> {
    let input = e.input.id()?;
    if e.tool == "read" || !kept(input) {
        return None;
    }
    let prev = e.prev.filter(|w| e.tool == "write" && kept(w.source) && matches!(e.input, Held::Kept(_)));
    let path = if e.tool == "multi_edit" { path_hash(key) } else { 0 };
    Some(Extra::Body { input, prev, path })
}

/// A path's key as a body's (a multi_edit's ops for it).
fn path_hash(key: &PathKey) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    h.finish()
}

/// What making a `tool` call's body asks for, from its input's `input`
/// bytes held and the version before it's `prev`: its view state and its
/// work.
pub(crate) fn asks(tool: &str, input: usize, prev: usize) -> (usize, usize) {
    match tool {
        "multi_edit" => (estimate(input), scratch(input, input, input)),
        "write" => (estimate(input + prev), scratch(prev, input, 0)),
        "edit" => (estimate(input), scratch(input, input, 0)),
        _ => (estimate(input), scratch(0, input, 0)),
    }
}

/// The rows a list `height` high shows (`row_h` each): a part row at its
/// foot counted.
pub(crate) fn rows_in(height: f32, row_h: f32) -> usize {
    (height / row_h).ceil() as usize + 1
}

/// Where each entry's rows start in Changes: its line, then its rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Starts {
    starts: Vec<usize>,
    rows: usize,
}

impl Starts {
    /// Entries with `sizes` rows each below their line.
    pub(crate) fn new(sizes: impl ExactSizeIterator<Item = usize>) -> Self {
        let mut starts = Vec::with_capacity(sizes.len());
        let mut rows = 0;
        for n in sizes {
            starts.push(rows);
            rows += 1 + n;
        }
        Starts { starts, rows }
    }

    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    /// Row `ix`: its entry, and its row in it (0: the entry's line).
    pub(crate) fn at(&self, ix: usize) -> Option<(usize, usize)> {
        let k = self.starts.partition_point(|&s| s <= ix).checked_sub(1)?;
        (ix < self.rows).then(|| (k, ix - self.starts[k]))
    }

    /// The entries with a row in `r`.
    pub(crate) fn on(&self, r: std::ops::Range<usize>) -> impl Iterator<Item = usize> + '_ {
        let s = &self.starts;
        (0..s.len()).filter(move |&k| s[k] < r.end && s.get(k + 1).copied().unwrap_or(self.rows) > r.start)
    }
}

/// What an entry's input holds, when it has no body to make: refused,
/// let go of. `None`: it has one (or none to show: a read).
pub(crate) fn input_line(e: &Entry, kept: impl Fn(SourceId) -> bool) -> Option<String> {
    match e.input {
        Held::Kept(id) | Held::Excerpt(id, _) if kept(id) => None,
        Held::Kept(_) | Held::Excerpt(..) => Some(NOT_KEPT.into()),
        Held::Refused(Refused::OverMax, _) => Some(format!("not kept: over {}", wirefiles::size(wirefiles::FILE_PAYLOAD_MAX))),
        Held::Refused(Refused::NoRoom, _) => Some("not kept: too large with the other open files".into()),
        Held::None if e.tool == "read" => None,
        Held::None => Some(NOT_KEPT.into()),
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
