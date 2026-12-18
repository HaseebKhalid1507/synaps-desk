//! A file version's text as a file tab draws it (DESIGN §7.1, view B).
//! No GPUI: what is drawn is decided here, and drawn by
//! [`crate::fileview`].
//!
//! - **Rows** ([`Layout`]): each line with its true number in the file,
//!   and a gap row where lines weren't sent or read (a read's head and
//!   tail, a range). Separate reads are never merged: a layout is one
//!   version's text. A read's line is drawn without its `N\t`.
//! - **No copy:** a row is found in the version's own text (the ledger's)
//!   through a sparse index, one `u32` offset every [`INDEX_STRIDE`] lines
//!   (8 MiB of bare newlines: 512 KiB), and only the rows on screen are
//!   shaped.
//! - **Hostile text** ([`styled`]): controls and bidi marks are drawn
//!   visibly (`␛`, `⟮RLO⟯`: a Trojan Source defence), a line longer than
//!   [`LINE_DRAW_MAX`] chars is drawn that far, then `…+N`. A NUL byte is
//!   binary: not drawn as text ([`Layout::binary`]).
//! - **Parts** ([`Layout::parted`], a message's text in a tab: what a
//!   plain-text row left out, Shady #192 R192-01): there, such a line is
//!   drawn whole, in parts of at most [`LINE_DRAW_MAX`] chars, one a row,
//!   each ending where a grapheme cluster starts; where each part starts
//!   is found once, so a row is still found without reading its line.
//! - **Highlighting** (syntect, the two-face set the kit brings): the
//!   language from the extension, then the first line. A version up to
//!   [`HL_MAX`] is prepared off the UI thread ([`prepare`]): its parse
//!   states at most every max(256, lines ÷ [`HL_CHECKPOINTS`]) lines; the
//!   rows on screen ± [`HL_MARGIN`] are then highlighted from the nearest
//!   ([`highlight`]), off the UI thread too. Above [`HL_MAX`], plain.
//! - **Grammars** ([`grammar`]): parsing deserializes a language's
//!   contexts and compiles its regexes (Oniguruma) into the set it parses
//!   with, and they stay there. So each job parses with a set of its own,
//!   made when it starts and gone when it ends: a grammar is work, reserved
//!   with its job ([`grammar_bytes`], measured per language), and nothing of
//!   one is held between jobs (Shady #178 R178-01). What stays is the
//!   language index ([`INDEX_BYTES`]) and parse states ([`Prepared`]).

use std::ops::Range;
use std::sync::LazyLock;

use synaps_client::transcript::reads::ReadLines;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// The sparse line index: one offset every this many lines.
pub(crate) const INDEX_STRIDE: usize = 64;
/// The most of one line that is shaped and drawn (chars).
pub(crate) const LINE_DRAW_MAX: usize = 2000;
/// Above this, a version is drawn plain.
pub(crate) const HL_MAX: usize = 1 << 20;
/// Parse states kept per version (at least every 256 lines).
pub(crate) const HL_CHECKPOINTS: usize = 256;
/// Rows highlighted around the ones on screen.
pub(crate) const HL_MARGIN: usize = 200;
/// The least distance between two parse states (lines).
const HL_EVERY_MIN: usize = 256;
/// A line longer than this anywhere: the version isn't highlighted (plain,
/// [`Prepared::declined`]), found before any line is parsed. A parse state
/// can keep a copy of a line (a context that refers back to its match
/// keeps the line it matched in), so this bounds each such copy, and what
/// one line's parse holds (R178-10).
pub(crate) const HL_LINE_MAX: usize = 4 << 10;
/// The most a parse state may be charged ([`Prepared::bytes`]); one
/// metered above it, kept or not, and the version isn't highlighted.
pub(crate) const STATE_CAP: usize = 64 << 10;

/// What a version with a NUL byte says instead of its text.
pub(crate) const BINARY: &str = "this text has a NUL byte: binary, not drawn as text";

// ── rows ──────────────────────────────────────────────────────────────

/// Why lines aren't in a version's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // each a way a line isn't here: "not …"
pub(crate) enum GapWhy {
    /// The read's virtualised middle: it sent its head and tail.
    NotSent,
    /// Outside the range the read asked for, or past where it stopped.
    NotRead,
    /// Past where its result was cut (by the history, or the desk kept an
    /// excerpt): read or not, it isn't known (R178-09).
    NotKept,
}

/// Lines not in the text: `first..=last` (`last` unknown: to the end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gap {
    pub(crate) first: u64,
    pub(crate) last: Option<u64>,
    pub(crate) why: GapWhy,
}

impl Gap {
    /// Its row's words: `lines 121–480 weren't sent`.
    pub(crate) fn words(&self) -> String {
        let what = match self.why {
            GapWhy::NotSent => "sent",
            GapWhy::NotRead => "read",
            GapWhy::NotKept => "kept",
        };
        match self.last {
            Some(l) if l == self.first => format!("line {} wasn't {what}", grouped(self.first)),
            Some(l) => format!("lines {}–{} weren't {what}", grouped(self.first), grouped(l)),
            None => format!("lines from {} weren't {what}", grouped(self.first)),
        }
    }
}

/// `1,204`.
pub(crate) fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `count` lines of the text from line `first`, in `bytes`; `numbered`:
/// each starts `N\t` (a read's), not drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Run {
    first: u64,
    count: u64,
    bytes: Range<usize>,
    numbered: bool,
    /// The offset (from `bytes.start`) of every [`INDEX_STRIDE`]th line.
    index: Vec<u32>,
    /// Its widest row as drawn (at least its columns, [`drawn_cols`]):
    /// `(columns, row)`, its row from its first.
    widest: (usize, u64),
    /// Its lines drawn in parts ([`Layout::parted`]), in order.
    long: Vec<Long>,
}

/// A line drawn in parts, a row each: its index in its run, the rows its
/// run's earlier such lines add before it, where it starts (bytes from its
/// run's), and where each part starts and the last ends (bytes from its
/// start: 0 first, its length last).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Long {
    k: u64,
    added: usize,
    at: u32,
    bounds: Vec<u32>,
}

impl Long {
    /// Its rows: its parts.
    fn parts(&self) -> usize {
        self.bounds.len() - 1
    }

    /// Its first row in its run.
    fn row(&self) -> usize {
        self.k as usize + self.added
    }
}

/// Where a line is parted (bytes from its start, its first 0 and its
/// length last): every [`LINE_DRAW_MAX`] chars, back to where a grapheme
/// cluster starts ([`crate::plain::grapheme_floor`]: a part always moves
/// on). Not longer: one part.
fn part_bounds(l: &str) -> Vec<u32> {
    let mut out = vec![0];
    let mut at = 0usize;
    while let Some((i, _)) = l[at..].char_indices().nth(LINE_DRAW_MAX) {
        at = crate::plain::grapheme_floor(l, at, at + i);
        out.push(at as u32);
    }
    out.push(l.len() as u32);
    out.shrink_to_fit();
    out
}

impl Run {
    /// `parted`: its lines longer than [`LINE_DRAW_MAX`] chars drawn in
    /// parts (a whole text's: never a numbered run).
    fn new(text: &str, first: u64, count: u64, bytes: Range<usize>, numbered: bool, parted: bool) -> Self {
        let mut index = Vec::with_capacity(count as usize / INDEX_STRIDE + 1);
        index.push(0);
        let body = text.get(bytes.clone()).unwrap_or("");
        let mut line = 0usize;
        let (mut from, mut widest) = (0usize, (0usize, 0u64));
        let (mut long, mut added) = (Vec::new(), 0usize);
        // As drawn: after a read's number; a parted line's widest part.
        let cols = |l: &str| drawn_cols(if numbered { l.split_once('\t').map_or("", |(_, l)| l) } else { l });
        let mut see = |at: usize, l: &str, k: usize| {
            let row = (k + added) as u64;
            if !parted || numbered || l.len() <= LINE_DRAW_MAX {
                let c = cols(l);
                if c > widest.0 {
                    widest = (c, row);
                }
                return;
            }
            let bounds = part_bounds(l);
            for (p, w) in bounds.windows(2).enumerate() {
                let c = drawn_cols(&l[w[0] as usize..w[1] as usize]);
                if c > widest.0 {
                    widest = (c, row + p as u64);
                }
            }
            if bounds.len() > 2 {
                let more = bounds.len() - 2;
                long.push(Long { k: k as u64, added, at: at as u32, bounds });
                added += more;
            }
        };
        for (i, _) in body.match_indices('\n') {
            see(from, &body[from..i], line);
            line += 1;
            from = i + 1;
            if line as u64 >= count {
                break;
            }
            if line.is_multiple_of(INDEX_STRIDE) {
                index.push((i + 1) as u32);
            }
        }
        // The last line, with no newline after it.
        if (line as u64) < count {
            see(from, &body[from..], line);
        }
        long.shrink_to_fit();
        Run { first, count, bytes, numbered, index, widest, long }
    }

    /// Rows it draws: a row a line, a part a row.
    fn rows(&self) -> usize {
        self.count as usize + self.long.last().map_or(0, |l| l.added + l.parts() - 1)
    }

    /// Its parted line `k`, if it is.
    fn long(&self, k: u64) -> Option<&Long> {
        self.long.binary_search_by_key(&k, |l| l.k).ok().map(|i| &self.long[i])
    }

    /// Row `r` of it (from 0): its line (from 0) and part.
    fn at(&self, r: usize) -> (u64, usize) {
        let i = self.long.partition_point(|l| l.row() <= r);
        match i.checked_sub(1).map(|i| &self.long[i]) {
            Some(l) if r < l.row() + l.parts() => (l.k, r - l.row()),
            Some(l) => ((r - l.added - (l.parts() - 1)) as u64, 0),
            None => (r as u64, 0),
        }
    }

    /// The row its line `k` (from 0) starts on, from its first.
    fn row_of(&self, k: u64) -> usize {
        let i = self.long.partition_point(|l| l.k < k);
        k as usize + i.checked_sub(1).map_or(0, |i| self.long[i].added + self.long[i].parts() - 1)
    }

    /// Row `r`'s text: a line's, or its part's (found without reading the
    /// line), and its line and part.
    fn row<'a>(&self, text: &'a str, r: usize) -> (u64, usize, &'a str) {
        let (k, p) = self.at(r);
        match self.long(k) {
            Some(l) => {
                let body = text.get(self.bytes.clone()).unwrap_or("");
                let at = l.at as usize;
                (k, p, body.get(at + l.bounds[p] as usize..at + l.bounds[p + 1] as usize).unwrap_or(""))
            }
            None => (k, 0, self.line(text, k)),
        }
    }

    /// Its line `k` (from 0): the bytes after its number, if numbered.
    fn line<'a>(&self, text: &'a str, k: u64) -> &'a str {
        let body = text.get(self.bytes.clone()).unwrap_or("");
        let k = k as usize;
        let mut at = self.index.get(k / INDEX_STRIDE).map_or(body.len(), |&o| o as usize);
        for _ in 0..k % INDEX_STRIDE {
            at = body[at..].find('\n').map_or(body.len(), |i| at + i + 1);
        }
        let rest = &body[at..];
        let line = rest.split('\n').next().unwrap_or("");
        if self.numbered { line.split_once('\t').map_or("", |(_, l)| l) } else { line }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seg {
    Lines(Run),
    Gap(Gap),
}

impl Seg {
    fn rows(&self) -> usize {
        match self {
            Seg::Lines(r) => r.rows(),
            Seg::Gap(_) => 1,
        }
    }
}

/// One row as drawn: a line (its number in the file and its text; a
/// parted line's first part), a parted line's next part (from 1), or a
/// gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row<'a> {
    Line { n: u64, text: &'a str },
    More { n: u64, part: usize, text: &'a str },
    Gap(Gap),
}

/// A version's rows: its runs of lines and the gaps around them, found in
/// its text through a sparse index (the text is never copied).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    segs: Vec<Seg>,
    /// The row each seg starts at.
    starts: Vec<usize>,
    rows: usize,
    /// A NUL byte: not drawn as text.
    pub(crate) binary: bool,
}

impl Layout {
    fn of(segs: Vec<Seg>, binary: bool) -> Self {
        let mut starts = Vec::with_capacity(segs.len());
        let mut rows = 0;
        for s in &segs {
            starts.push(rows);
            rows += s.rows();
        }
        Layout { segs, starts, rows, binary }
    }

    /// A whole text (a write's payload, a projection, a Raw view): its
    /// lines from 1 (a final newline ends the last; it starts none).
    pub(crate) fn whole(text: &str) -> Self {
        Layout::whole_as(text, false)
    }

    /// A whole text, its lines longer than [`LINE_DRAW_MAX`] chars drawn in
    /// parts, a row each (a message's text: Shady #192 R192-01). Never
    /// highlighted ([`Layout::parted`]).
    pub(crate) fn whole_parted(text: &str) -> Self {
        Layout::whole_as(text, true)
    }

    fn whole_as(text: &str, parted: bool) -> Self {
        #[cfg(test)]
        if parted {
            parted_built();
        }
        if text.contains('\0') {
            return Layout { binary: true, ..Default::default() };
        }
        let count = text.match_indices('\n').count() as u64 + u64::from(!text.is_empty() && !text.ends_with('\n'));
        let segs = if count == 0 { Vec::new() } else { vec![Seg::Lines(Run::new(text, 1, count, 0..text.len(), false, parted))] };
        Layout::of(segs, false)
    }

    /// A read's spans of `text` (its result), and its gaps: the lines the
    /// parser says its result left out (`gap`), lines it didn't send,
    /// wherever they are; else before its first span, lines it didn't read
    /// (its range began later); between its head and tail, not sent; after
    /// its last, not read to the total if said (else, if it stopped, to the
    /// end), or, its result cut, not kept (read or not: not known). A hole
    /// is split where its reason changes (R178-09).
    pub(crate) fn read(text: &str, lines: &ReadLines) -> Self {
        let body = |s: &synaps_client::transcript::reads::Span| text.get(s.bytes.clone()).unwrap_or("");
        if lines.spans.iter().any(|s| body(s).contains('\0')) {
            return Layout { binary: true, ..Default::default() };
        }
        let mut segs: Vec<Seg> = Vec::new();
        // A gap after a gap of the same reason: one.
        let gap = |segs: &mut Vec<Seg>, g: Gap| match segs.last_mut() {
            Some(Seg::Gap(p)) if p.why == g.why && p.last.is_some_and(|l| l + 1 == g.first) => p.last = g.last,
            _ => segs.push(Seg::Gap(g)),
        };
        // Lines `first..=last` (`None`: on) missing, for `why` but those
        // the parser says were left out of what was sent.
        let hole = |segs: &mut Vec<Seg>, first: u64, last: Option<u64>, why: GapWhy| {
            let mut first = first;
            if let Some((a, b)) = lines.gap
                && a.max(first) <= last.map_or(b, |l| b.min(l))
            {
                let (a, b) = (a.max(first), last.map_or(b, |l| b.min(l)));
                if a > first {
                    gap(segs, Gap { first, last: Some(a - 1), why });
                }
                gap(segs, Gap { first: a, last: Some(b), why: GapWhy::NotSent });
                if last == Some(b) {
                    return;
                }
                first = b + 1;
            }
            gap(segs, Gap { first, last, why });
        };
        let mut next = 1u64;
        for s in lines.spans.iter().filter(|s| s.count > 0) {
            if s.first > next {
                // A read is one range: a hole after a span is its middle.
                let why = if segs.is_empty() { GapWhy::NotRead } else { GapWhy::NotSent };
                hole(&mut segs, next, Some(s.first - 1), why);
            }
            segs.push(Seg::Lines(Run::new(text, s.first, s.count, s.bytes.clone(), true, false)));
            next = s.last() + 1;
        }
        let why = if lines.cut { GapWhy::NotKept } else { GapWhy::NotRead };
        match lines.total {
            Some(t) if t >= next => hole(&mut segs, next, Some(t), why),
            None if (lines.stopped || lines.cut) && (next > 1 || lines.gap.is_some()) => hole(&mut segs, next, None, why),
            // Lines left out after the last shown, no more known.
            None => match lines.gap {
                Some((_, b)) if b >= next => hole(&mut segs, next, Some(b), why),
                _ => {}
            },
            _ => {}
        }
        Layout::of(segs, false)
    }

    /// Rows drawn.
    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    /// Row `ix` of `text` (the version's own).
    pub(crate) fn row<'a>(&self, text: &'a str, ix: usize) -> Option<Row<'a>> {
        let s = self.starts.partition_point(|&st| st <= ix).checked_sub(1)?;
        let k = ix - self.starts[s];
        match &self.segs[s] {
            Seg::Lines(r) if k < r.rows() => {
                let (line, part, text) = r.row(text, k);
                let n = r.first + line;
                Some(if part == 0 { Row::Line { n, text } } else { Row::More { n, part, text } })
            }
            Seg::Gap(g) if k == 0 => Some(Row::Gap(*g)),
            _ => None,
        }
    }

    /// Line `n` of `text`, whole (all its parts; a read's without its
    /// number), if it has it.
    pub(crate) fn line<'a>(&self, text: &'a str, n: u64) -> Option<&'a str> {
        self.runs().find(|r| (r.first..r.first + r.count).contains(&n)).map(|r| r.line(text, n - r.first))
    }

    /// Whether line `n` is a whole text's last and a line end ends it (a
    /// read's lines don't say: never).
    pub(crate) fn terminated(&self, text: &str, n: u64) -> bool {
        match self.segs.as_slice() {
            [Seg::Lines(r)] => !r.numbered && n == r.first + r.count - 1 && text.get(r.bytes.clone()).is_some_and(|b| b.ends_with('\n')),
            _ => false,
        }
    }

    /// Whether it draws a line in parts ([`Layout::whole_parted`]): rows
    /// aren't lines, so it isn't highlighted.
    pub(crate) fn parted(&self) -> bool {
        self.runs().any(|r| !r.long.is_empty())
    }

    /// The row byte `col` of line `n` is drawn on (its part's), if it is;
    /// and its row's text before it, as far as its line has it.
    pub(crate) fn row_at<'a>(&self, text: &'a str, n: u64, col: usize) -> Option<(usize, &'a str)> {
        self.segs.iter().zip(&self.starts).find_map(|(s, &st)| match s {
            Seg::Lines(r) if (r.first..r.first + r.count).contains(&n) => {
                let k = n - r.first;
                let line = r.line(text, k);
                let (part, from) = match r.long(k) {
                    Some(l) => {
                        let p = l.bounds.partition_point(|&b| b as usize <= col).clamp(1, l.parts()) - 1;
                        (p, l.bounds[p] as usize)
                    }
                    None => (0, 0),
                };
                let to = line.floor_char_boundary(col.min(line.len())).max(from);
                Some((st + r.row_of(k) + part, &line[from..to]))
            }
            _ => None,
        })
    }

    /// Its widest row as drawn, a line's or a gap's words (at least its
    /// columns, [`drawn_cols`]), and that row (else 0): what sets the width
    /// a view scrolls across (R178-07).
    pub(crate) fn widest(&self) -> (usize, usize) {
        self.segs
            .iter()
            .zip(&self.starts)
            .map(|(s, &st)| match s {
                Seg::Lines(r) => (r.widest.0, st + r.widest.1 as usize),
                Seg::Gap(g) => (drawn_cols(&g.words()), st),
            })
            .max_by_key(|&(w, row)| (w, std::cmp::Reverse(row)))
            .unwrap_or_default()
    }

    /// The row line `n` is drawn on (its first part's), if it is.
    pub(crate) fn row_of_line(&self, n: u64) -> Option<usize> {
        self.segs.iter().zip(&self.starts).find_map(|(s, &st)| match s {
            Seg::Lines(r) if (r.first..r.first + r.count).contains(&n) => Some(st + r.row_of(n - r.first)),
            _ => None,
        })
    }

    /// Its first and last lines (not gaps), if it has any.
    pub(crate) fn span(&self) -> Option<(u64, u64)> {
        let first = self.runs().map(|r| r.first).min()?;
        let last = self.runs().map(|r| r.first + r.count - 1).max()?;
        Some((first, last))
    }

    /// Lines in its text (not gaps).
    pub(crate) fn lines(&self) -> u64 {
        self.runs().map(|r| r.count).sum()
    }

    /// The widest line number it draws (the gutter's width).
    pub(crate) fn last_number(&self) -> u64 {
        self.segs
            .iter()
            .map(|s| match s {
                Seg::Lines(r) => r.first + r.count - 1,
                Seg::Gap(g) => g.last.unwrap_or(g.first),
            })
            .max()
            .unwrap_or(0)
    }

    /// Its runs of lines (a preparation keeps states per run).
    pub(crate) fn run_count(&self) -> usize {
        self.runs().count()
    }

    fn runs(&self) -> impl Iterator<Item = &Run> {
        self.segs.iter().filter_map(|s| match s {
            Seg::Lines(r) => Some(r),
            Seg::Gap(_) => None,
        })
    }

    /// What it holds (view state, §9.1): its index, segs and starts, and
    /// its parted lines' bounds.
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.segs.capacity() * std::mem::size_of::<Seg>()
            + self.starts.capacity() * std::mem::size_of::<usize>()
            + self
                .runs()
                .map(|r| {
                    r.index.capacity() * 4
                        + r.long.capacity() * std::mem::size_of::<Long>()
                        + r.long.iter().map(|l| l.bounds.capacity() * 4).sum::<usize>()
                })
                .sum::<usize>()
    }

    /// At most what a layout of a `len`-byte text holds: an index offset
    /// per [`INDEX_STRIDE`] one-byte lines, and a few segs.
    pub(crate) fn estimate(len: usize) -> usize {
        std::mem::size_of::<Self>() + 8 * (std::mem::size_of::<Seg>() + std::mem::size_of::<usize>()) + (len / INDEX_STRIDE + 2) * 4
    }

    /// At most what [`Layout::whole_parted`] of a `len`-byte text holds:
    /// [`Layout::estimate`], and a 32nd of it for its parted lines. Each is
    /// more than [`LINE_DRAW_MAX`] bytes, its entry (48 bytes) and its first
    /// and last bounds (8): 56 per 2,001 bytes at most; a part after its
    /// first is at least [`LINE_DRAW_MAX`] chars less a cluster's
    /// [`crate::plain::GRAPHEME_BACK`] bytes and a char, a bound (4): 4 per
    /// 1,868. 0.0301 a byte, under 1/32 (0.0313); the most parted lines
    /// come within 5% of it (`a_parted_layout_holds_at_most_its_estimate`).
    pub(crate) fn estimate_parted(len: usize) -> usize {
        Layout::estimate(len) + len / 32
    }
}

/// The scratch [`Layout::whole_parted`] of a `len`-byte text takes beside
/// what it holds (a retained output's job, R205-01): its vectors' room
/// as they grow, before they're shrunk to what they hold, at most what it
/// holds again ([`Layout::estimate_parted`]).
pub(crate) fn parted_scratch(len: usize) -> usize {
    Layout::estimate_parted(len)
}

#[cfg(test)]
thread_local! {
    static PARTED_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn parted_built() {
    PARTED_HERE.set(PARTED_HERE.get() + 1);
}

/// Tests: the parted layouts built on this thread ([`Layout::whole_parted`]):
/// a UI thread that builds none never indexed a retained output.
#[cfg(test)]
pub(crate) fn parted_here() -> u64 {
    PARTED_HERE.get()
}

// ── a line as drawn ───────────────────────────────────────────────────

/// What a run of a drawn line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Tone {
    Plain,
    Keyword,
    Str,
    Number,
    Comment,
    /// A control or bidi mark, drawn visibly.
    Control,
}

/// A line as drawn: its text, its tones' runs (byte ranges of `text`),
/// and the chars past [`LINE_DRAW_MAX`] not drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Drawn {
    pub(crate) text: String,
    pub(crate) runs: Vec<(Range<usize>, Tone)>,
    pub(crate) more: usize,
}

impl Drawn {
    /// Its runs drawn in a tone of their own (not the text's colour).
    pub(crate) fn toned(&self) -> impl Iterator<Item = &(Range<usize>, Tone)> {
        self.runs.iter().filter(|(_, t)| *t != Tone::Plain)
    }
}

/// How a char is drawn visibly, if it isn't drawn as itself.
fn visible(c: char) -> Option<String> {
    let name = match c {
        '\u{202A}' => "LRE",
        '\u{202B}' => "RLE",
        '\u{202C}' => "PDF",
        '\u{202D}' => "LRO",
        '\u{202E}' => "RLO",
        '\u{2066}' => "LRI",
        '\u{2067}' => "RLI",
        '\u{2068}' => "FSI",
        '\u{2069}' => "PDI",
        '\u{200E}' => "LRM",
        '\u{200F}' => "RLM",
        '\u{061C}' => "ALM",
        '\u{200B}' => "ZWSP",
        '\u{FEFF}' => "BOM",
        '\u{7F}' => return Some("␡".into()),
        c if (c as u32) < 0x20 => return char::from_u32(0x2400 + c as u32).map(String::from),
        c if (0x80..0xA0).contains(&(c as u32)) => return Some(format!("⟮U+{:04X}⟯", c as u32)),
        _ => return None,
    };
    Some(format!("⟮{name}⟯"))
}

/// Columns a tab advances to.
const TAB: usize = 4;

/// At least the columns `line` is drawn in ([`styled`]): what it draws
/// (its tabs to their stops, controls as their labels, at most
/// [`LINE_DRAW_MAX`] chars, then `…+N`, N at most the bytes left), a column
/// an ASCII char and two any other (a wide char, a fallback font's
/// glyph). Never shaped: printable ASCII is a column a byte.
pub(crate) fn drawn_cols(line: &str) -> usize {
    let w = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>();
    let more = |rest: usize| w("…+") + grouped(rest as u64).len();
    if line.bytes().all(|b| (0x20..0x7F).contains(&b)) {
        return line.len().min(LINE_DRAW_MAX) + if line.len() > LINE_DRAW_MAX { more(line.len() - LINE_DRAW_MAX) } else { 0 };
    }
    let (mut col, mut cols) = (0, 0);
    for (n, (i, c)) in line.char_indices().enumerate() {
        if n == LINE_DRAW_MAX {
            return cols + more(line.len() - i);
        }
        if c == '\t' {
            let n = TAB - col % TAB;
            (col, cols) = (col + n, cols + n);
        } else if let Some(v) = visible(c) {
            (col, cols) = (col + v.chars().count(), cols + w(&v));
        } else {
            (col, cols) = (col + 1, cols + w(c.encode_utf8(&mut [0; 4])));
        }
    }
    cols
}

/// `line` as drawn, its `tones` (byte ranges of `line`, in order) carried
/// over: tabs to the next stop, controls and bidi marks visible, at most
/// [`LINE_DRAW_MAX`] chars of it, then the count of the rest.
pub(crate) fn styled(line: &str, tones: &[(Range<usize>, Tone)]) -> Drawn {
    let mut out = Drawn::default();
    let mut t = tones.iter().peekable();
    let mut col = 0usize;
    let push = |out: &mut Drawn, s: &str, tone: Tone| {
        let at = out.text.len();
        out.text.push_str(s);
        match out.runs.last_mut() {
            Some((r, last)) if *last == tone && r.end == at => r.end = out.text.len(),
            _ => out.runs.push((at..out.text.len(), tone)),
        }
    };
    let mut buf = [0u8; 4];
    for (n, (i, c)) in line.char_indices().enumerate() {
        if n == LINE_DRAW_MAX {
            out.more = line[i..].chars().count();
            break;
        }
        while t.peek().is_some_and(|(r, _)| r.end <= i) {
            t.next();
        }
        let tone = t.peek().filter(|(r, _)| r.start <= i).map_or(Tone::Plain, |(_, tone)| *tone);
        if c == '\t' {
            let n = TAB - col % TAB;
            push(&mut out, &" ".repeat(n), tone);
            col += n;
        } else if let Some(v) = visible(c) {
            col += v.chars().count();
            push(&mut out, &v, Tone::Control);
        } else {
            col += 1;
            push(&mut out, c.encode_utf8(&mut buf), tone);
        }
    }
    if out.more > 0 {
        let more = format!("…+{}", grouped(out.more as u64));
        push(&mut out, &more, Tone::Control);
    }
    out
}

// ── highlighting ──────────────────────────────────────────────────────

/// The two-face syntaxes (with newlines), to find a language by: loaded
/// once, never parsed with (only its first-line patterns compile).
static INDEX: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// What the language index holds, for the life of the process (measured:
/// 1.1 MiB loaded, 0.1 MiB its first-line patterns compiled,
/// `the_language_index_is_what_it_says`).
pub(crate) const INDEX_BYTES: usize = 3 << 19;

/// A job's grammar: a copy of the set of its own (1.1 MiB, then what
/// parsing deserializes and compiles into it), dropped when the job ends.
/// Its syntaxes are the index's, in the same order ([`Prepared`] keeps
/// one's position).
fn grammar() -> SyntaxSet {
    two_face::syntax::extra_newlines()
}

/// The most a job's grammar holds for a language not in [`GRAMMAR_MOST`]
/// (measured, `every_grammar_is_within_its_bound`).
pub(crate) const GRAMMAR_DEFAULT: usize = 4 << 20;

/// The most a job's grammar holds, by language, where that's more than
/// [`GRAMMAR_DEFAULT`]: its set with every pattern of the language and of
/// the languages it embeds deserialized and compiled, a quarter over
/// (measured on Linux, `every_grammar_is_within_its_bound`).
pub(crate) const GRAMMAR_MOST: &[(&str, usize)] = &[
    ("ASP", 6 << 20),
    ("C#", 5 << 20),
    ("C++", 6 << 20),
    ("CFML", 15 << 20),
    ("CFML Script", 15 << 20),
    ("CFML Script (Tags)", 15 << 20),
    ("CMake C++ Header", 6 << 20),
    ("Crystal", 11 << 20),
    ("Email", 5 << 20),
    ("Graphviz (DOT)", 5 << 20),
    ("Groovy", 5 << 20),
    ("HTML", 5 << 20),
    ("HTML (ASP)", 6 << 20),
    ("HTML (EEx)", 5 << 20),
    ("HTML (Erlang)", 6 << 20),
    ("HTML (Jinja2)", 5 << 20),
    ("HTML (Rails)", 8 << 20),
    ("HTML (Tcl)", 5 << 20),
    ("HTML (Twig)", 9 << 20),
    ("HTTP Request and Response", 5 << 20),
    ("Java", 6 << 20),
    ("Java Server Page (JSP)", 6 << 20),
    ("Javadoc", 5 << 20),
    ("JavaScript", 7 << 20),
    ("JavaScript (Rails)", 8 << 20),
    ("LaTeX", 33 << 20),
    ("Less", 5 << 20),
    ("Literate Haskell", 33 << 20),
    ("Markdown", 35 << 20),
    ("MediaWiki", 50 << 20),
    ("MultiMarkdown", 35 << 20),
    ("Objective-C++", 11 << 20),
    ("orgmode", 33 << 20),
    ("Perl", 7 << 20),
    ("PHP", 12 << 20),
    ("PHP Source", 12 << 20),
    ("Rd (R Documentation)", 33 << 20),
    ("reStructuredText", 5 << 20),
    ("Ruby", 8 << 20),
    ("Ruby Haml", 8 << 20),
    ("Ruby on Rails", 8 << 20),
    ("Ruby Slim", 42 << 20),
    ("Sass", 5 << 20),
    ("Scala", 8 << 20),
    ("SCSS", 6 << 20),
    ("SQL (Rails)", 8 << 20),
    ("Svelte", 26 << 20),
    ("Textile", 5 << 20),
    ("TypeScript", 11 << 20),
    ("TypeScriptReact", 11 << 20),
    ("Vue Component", 22 << 20),
];

/// What a job's grammar for language `name` reserves ([`GRAMMAR_MOST`]).
pub(crate) fn grammar_bytes(name: &str) -> usize {
    GRAMMAR_MOST.iter().find(|(n, _)| *n == name).map_or(GRAMMAR_DEFAULT, |(_, b)| *b)
}

/// The parse's own scratch beside the states it keeps and its grammar
/// (measured: 350 KiB at most, Markdown's; `a_preparation_stays_within_its_scratch`).
pub(crate) const PREP_FIXED: usize = 1 << 20;

/// The syntax for `path` (its extension, else its name), else for its
/// first line (a shebang, `<?xml`); `None`: plain text.
pub(crate) fn syntax_for(path: &str, first_line: &str) -> Option<&'static SyntaxReference> {
    let set = &*INDEX;
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e).filter(|e| !e.is_empty());
    ext.and_then(|e| set.find_syntax_by_extension(e))
        .or_else(|| set.find_syntax_by_extension(name))
        .or_else(|| set.find_syntax_by_first_line(first_line))
        .filter(|s| s.name != "Plain Text")
}

/// A parse's state at the start of a line.
#[derive(Clone, Debug)]
struct State {
    parse: ParseState,
    scopes: ScopeStack,
}

// SAFETY: a `State`'s only part that isn't `Send` and `Sync` is the
// capture region syntect's `ParseState` keeps for a context that refers
// back to a match (Oniguruma's `onig::Region`: a C struct owning two
// malloc'd arrays, raw pointers so neither auto trait). It has no thread
// affinity and nothing shared or interior-mutable: a `State` kept is only
// cloned (`onig_region_copy` reads it) or dropped (frees its own arrays),
// never changed. So moving one to another thread, and reading one from
// several, is sound.
unsafe impl Send for State {}
// SAFETY: as for `Send` above: a kept `State` is read, never written.
unsafe impl Sync for State {}

/// A version prepared for highlighting: its syntax, and its parse states
/// every `every` lines of each run (a gap starts the parse over).
#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    /// Its syntax's position in the set (none: plain).
    syntax: Option<usize>,
    every: usize,
    states: Vec<Vec<State>>,
    /// What its states hold beyond themselves, metered ([`state_heap`]).
    held: usize,
    /// Plain though its language is known: a line too long, a state too
    /// large, or its states over what was reserved for them (R178-10).
    declined: bool,
}

/// What a version's states are reserved a state ([`Prepared::estimate`]):
/// at least what the states of ordinary code are charged on average (a
/// test pins it, `a_parse_state_is_measured`). More, and the version isn't
/// highlighted.
pub(crate) const STATE_BYTES: usize = 4096;

/// What a parse state holds on the heap beyond itself, or `None`: more than
/// `cap`. Metered by what its `Debug` says, never by a copy: every string
/// it holds is said whole (a line copied in, a scope's name), every level
/// and every list is said; a level's capture region is C's (Oniguruma's
/// arrays), charged [`REGION_BYTES`] each. So it costs what it is, at most
/// `cap` (the meter stops there). Tests compare it with what a clone of it
/// takes from the allocator and from malloc (`a_states_charge_covers_its_clone`).
fn state_heap(s: &State, cap: usize) -> Option<usize> {
    use std::fmt::Write;
    struct Meter {
        said: usize,
        lists: usize,
        regions: usize,
        cap: usize,
    }
    impl Meter {
        fn bytes(&self) -> usize {
            self.said * METER_BYTE + self.lists * METER_LIST + self.regions * REGION_BYTES
        }
    }
    impl Write for Meter {
        fn write_str(&mut self, piece: &str) -> std::fmt::Result {
            self.said += piece.len();
            self.lists += usize::from(piece == "[" || piece == "\"");
            self.regions += usize::from(piece == "Region");
            if self.bytes() > self.cap { Err(std::fmt::Error) } else { Ok(()) }
        }
    }
    let mut m = Meter { said: 0, lists: 0, regions: 0, cap };
    write!(m, "{:?}{:?}", s.parse, s.scopes).ok().map(|()| m.bytes())
}

/// A state's heap charged a byte its `Debug` says ([`state_heap`]).
const METER_BYTE: usize = 1;
/// And a list or a string it says (an allocation: the allocator's own).
const METER_LIST: usize = 32;
/// A capture region's C arrays (Oniguruma's `onig_region_copy`).
const REGION_BYTES: usize = 256;

impl Prepared {
    /// Its language's name, if it has one.
    pub(crate) fn language(&self) -> Option<&'static str> {
        self.syntax.map(|ix| INDEX.syntaxes()[ix].name.as_str())
    }

    /// Parse states kept.
    #[cfg(test)]
    pub(crate) fn states(&self) -> usize {
        self.states.iter().map(Vec::len).sum()
    }

    /// What it holds (view state, §9.1): itself, its lists of states, and
    /// what they hold, metered.
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.states.capacity() * std::mem::size_of::<Vec<State>>()
            + self.states.iter().map(|v| v.capacity() * std::mem::size_of::<State>()).sum::<usize>()
            + self.held
    }

    /// Plain though its language is known (R178-10): too complex for the
    /// states reserved for it, or a line too long.
    pub(crate) fn declined(&self) -> bool {
        self.declined
    }

    /// Plain: no syntax, no states.
    fn plain(every: usize, declined: bool) -> Self {
        Prepared { syntax: None, every, states: Vec::new(), held: 0, declined }
    }

    /// What preparing `lines` lines in `runs` runs holds at most: a state
    /// every [`every`] lines of each run, its first line's too (reached
    /// when each run is a state's distance and a line long).
    pub(crate) fn estimate(lines: u64, runs: usize) -> usize {
        std::mem::size_of::<Self>() + (lines as usize / every(lines) + runs) * STATE_BYTES
    }
}

/// The work a [`prepare`] of `lines` lines in `runs` runs in `language`
/// reserves: what it keeps, the parse's scratch beside it and its grammar.
pub(crate) fn prepare_scratch(lines: u64, runs: usize, language: &str) -> usize {
    PREP_FIXED + Prepared::estimate(lines, runs) + grammar_bytes(language)
}

/// The work a [`highlight`] of `rows` of `text` (laid out as `layout`) in
/// `language` reserves: its tones (a row's runs at most a run a char
/// drawn, up to [`LINE_DRAW_MAX`], in a `Vec` grown to them), the parse's
/// scratch and its grammar. From the rows themselves: the latest asked
/// for is what's reserved (R178-04).
pub(crate) fn tones_scratch(layout: &Layout, text: &str, rows: Range<usize>, language: &str) -> usize {
    let grown = |n: usize| if n == 0 { 0 } else { n.next_power_of_two().max(4) };
    let runs: usize = rows
        .clone()
        .map(|ix| match layout.row(text, ix) {
            Some(Row::Line { text, .. }) => grown(text.len().min(LINE_DRAW_MAX)),
            _ => 0,
        })
        .sum();
    PREP_FIXED
        + rows.len() * std::mem::size_of::<Vec<(Range<usize>, Tone)>>()
        + runs * std::mem::size_of::<(Range<usize>, Tone)>()
        + grammar_bytes(language)
}

/// The distance between two parse states for `lines` lines.
fn every(lines: u64) -> usize {
    HL_EVERY_MIN.max(lines as usize / HL_CHECKPOINTS)
}

/// The language `text` (laid out as `layout`, named `path`) is
/// highlighted in: by its path, else its first line; none above
/// [`HL_MAX`] or binary.
pub(crate) fn language(path: &str, text: &str, layout: &Layout) -> Option<&'static SyntaxReference> {
    let first = layout.runs().next().map_or("", |r| r.line(text, 0));
    (text.len() <= HL_MAX && !layout.binary).then(|| syntax_for(path, first)).flatten()
}

/// Prepare `text` (laid out as `layout`, named `path`) for highlighting:
/// its syntax and its parse states. Off the UI thread; `stop` is asked
/// between lines (a version no longer wanted). Above [`HL_MAX`], or a
/// language not known: no syntax, plain.
pub(crate) fn prepare(path: &str, text: &str, layout: &Layout, stop: &dyn Fn() -> bool) -> Prepared {
    match language(path, text, layout) {
        Some(_) if too_long(text, layout) => Prepared::plain(every(layout.lines()), true),
        Some(_) => prepare_in(&grammar(), path, text, layout, stop),
        None => Prepared::plain(every(layout.lines()), false),
    }
}

/// Whether a line of `text` (laid out as `layout`) is longer than
/// [`HL_LINE_MAX`].
fn too_long(text: &str, layout: &Layout) -> bool {
    layout.runs().any(|r| (0..r.count).any(|k| r.line(text, k).len() > HL_LINE_MAX))
}

/// [`prepare`] with `set` (a job's grammar).
fn prepare_in(set: &SyntaxSet, path: &str, text: &str, layout: &Layout, stop: &dyn Fn() -> bool) -> Prepared {
    let every = every(layout.lines());
    let Some(ix) = language(path, text, layout).and_then(|l| INDEX.syntaxes().iter().position(|s| std::ptr::eq(s, l))) else {
        return Prepared::plain(every, false);
    };
    // What its states may hold: what was reserved for them. Each state
    // metered before it's kept, and the parse's own after every line: one
    // over [`STATE_CAP`], or the states over what's reserved, and it's
    // plain, at once (R178-10).
    let budget = Prepared::estimate(layout.lines(), layout.run_count());
    let mut p = Prepared { syntax: Some(ix), every, states: Vec::with_capacity(layout.run_count()), held: 0, declined: false };
    for r in layout.runs() {
        let mut s = State { parse: ParseState::new(&set.syntaxes()[ix]), scopes: ScopeStack::new() };
        p.states.push(Vec::with_capacity(r.count as usize / every + 1));
        let mut line = String::with_capacity(HL_LINE_MAX + 1);
        for k in 0..r.count {
            let Some(heap) = state_heap(&s, STATE_CAP) else { return Prepared::plain(every, true) };
            if (k as usize).is_multiple_of(every) {
                if stop() {
                    return Prepared::plain(every, false);
                }
                p.held += heap;
                if p.bytes() > budget {
                    return Prepared::plain(every, true);
                }
                p.states.last_mut().expect("pushed").push(s.clone());
            }
            line.clear();
            line.push_str(r.line(text, k));
            line.push('\n');
            step(&mut s, &line, set, |_, _| {});
        }
    }
    p
}

/// One line through the parse: each run of it, with the scopes over it.
fn step(s: &mut State, line: &str, set: &SyntaxSet, mut each: impl FnMut(Range<usize>, &ScopeStack)) {
    // A line syntect can't parse keeps the scopes it began with.
    let Ok(ops) = s.parse.parse_line(line, set) else { return };
    let mut at = 0;
    for (i, op) in ops {
        if i > at {
            each(at..i, &s.scopes);
        }
        let _ = s.scopes.apply(&op);
        at = i;
    }
    // The rest (at the newline, empty: nothing to say).
    each(at..line.len(), &s.scopes);
}

/// A scope's tone, or `None`: an enclosing scope decides.
fn tone_of(scope: Scope) -> Option<Tone> {
    static TONES: LazyLock<Vec<(Scope, Option<Tone>)>> = LazyLock::new(|| {
        [
            // What delimits belongs to what it delimits; containers have no tone.
            ("punctuation", None),
            ("meta", None),
            ("source", None),
            ("text", None),
            ("invalid", None),
            ("comment", Some(Tone::Comment)),
            ("string", Some(Tone::Str)),
            ("constant.character.escape", Some(Tone::Number)),
            ("constant", Some(Tone::Number)),
            ("support.constant", Some(Tone::Number)),
            ("keyword.operator", Some(Tone::Plain)),
            ("keyword", Some(Tone::Keyword)),
            ("storage", Some(Tone::Keyword)),
            ("entity.name.tag", Some(Tone::Keyword)),
            ("entity.name.section", Some(Tone::Keyword)),
            ("markup.heading", Some(Tone::Keyword)),
        ]
        .into_iter()
        .filter_map(|(s, t)| Some((Scope::new(s).ok()?, t)))
        .collect()
    });
    // The longest prefix decides (`keyword.operator` before `keyword`).
    TONES.iter().filter(|(p, _)| p.is_prefix_of(scope)).max_by_key(|(p, _)| p.len()).and_then(|(_, t)| *t)
}

/// The innermost scope's tone that says one.
fn tone(scopes: &ScopeStack) -> Tone {
    scopes.scopes.iter().rev().find_map(|s| tone_of(*s)).unwrap_or(Tone::Plain)
}

/// The tones of `rows` of `text` (laid out as `layout`), from `p`'s
/// nearest parse state: each row's runs (byte ranges of its line as
/// [`Layout::row`] gives it), empty for a gap or a plain version.
pub(crate) fn highlight(p: &Prepared, layout: &Layout, text: &str, rows: Range<usize>) -> Vec<Vec<(Range<usize>, Tone)>> {
    match p.syntax {
        Some(_) => highlight_in(&grammar(), p, layout, text, rows),
        None => vec![Vec::new(); rows.len()],
    }
}

/// [`highlight`] with `set` (a job's grammar).
fn highlight_in(set: &SyntaxSet, p: &Prepared, layout: &Layout, text: &str, rows: Range<usize>) -> Vec<Vec<(Range<usize>, Tone)>> {
    let mut out = vec![Vec::new(); rows.len()];
    let mut line = String::new();
    let mut ri = 0;
    for (seg, &start) in layout.segs.iter().zip(&layout.starts) {
        let Seg::Lines(r) = seg else { continue };
        let states = p.states.get(ri);
        ri += 1;
        let end = start + r.count as usize;
        let (a, b) = (rows.start.max(start), rows.end.min(end));
        let Some(states) = states.filter(|_| a < b) else { continue };
        let k0 = a - start;
        let c = (k0 / p.every).min(states.len().saturating_sub(1));
        let Some(mut s) = states.get(c).cloned() else { continue };
        for k in c * p.every..b - start {
            line.clear();
            line.push_str(r.line(text, k as u64));
            line.push('\n');
            let keep = k >= k0;
            let mut runs: Vec<(Range<usize>, Tone)> = Vec::new();
            // Up to what's drawn of it ([`LINE_DRAW_MAX`] chars; never
            // its newline).
            let n = line.char_indices().nth(LINE_DRAW_MAX).map_or(line.len() - 1, |(i, _)| i);
            step(&mut s, &line, set, |range, scopes| {
                let range = range.start..range.end.min(n);
                if !range.is_empty() {
                    let t = tone(scopes);
                    match runs.last_mut() {
                        Some((last, lt)) if *lt == t && last.end == range.start => last.end = range.end,
                        _ => runs.push((range, t)),
                    }
                }
            });
            if keep {
                out[start + k - rows.start] = runs.into_iter().filter(|(_, t)| *t != Tone::Plain).collect();
            }
        }
    }
    out
}

/// The rows to highlight around `shown` (the rows on screen) in `rows`.
pub(crate) fn margin(shown: Range<usize>, rows: usize) -> Range<usize> {
    shown.start.saturating_sub(HL_MARGIN)..(shown.end + HL_MARGIN).min(rows)
}

#[cfg(test)]
#[path = "filetext_tests.rs"]
mod tests;
