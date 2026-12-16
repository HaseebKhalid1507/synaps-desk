//! The bounded diff (DESIGN §7.6, §8, §9): the one engine every diff path
//! uses (a Changes entry's body, a write against the version before it, a
//! file tab's last-change marks). No GPUI.
//!
//! - **Trim** the common head and tail by streaming ([`trim`]): no line
//!   vectors, whatever the sizes.
//! - **The middle's line diff** by `similar`'s Myers, only if each side's
//!   middle is at most [`DIFF_LINES_MAX`] lines, and only within
//!   [`DIFF_DEADLINE`]. Past either: one block (`lines 120–4,880
//!   replaced`), never a guess.
//! - **Its work** is reserved before it starts ([`scratch`], from
//!   `FILE_WORK_BYTES`); what it makes ([`Diff`], at most [`MARKS_MAX`]
//!   ranges) is view state, charged by [`Diff::bytes`].
//! - **An edit's region** is known from the edit ([`region`]): no diff
//!   runs for it.

use std::ops::Range;
use std::time::{Duration, Instant};

use similar::algorithms::{DiffHook, myers};

/// Every diff path: the middle's line diff stops this long after it
/// starts; past it, one block.
pub(crate) const DIFF_DEADLINE: Duration = Duration::from_millis(50);
/// Every diff path: a middle with more lines than this on either side is
/// one block, never diffed.
pub(crate) const DIFF_LINES_MAX: usize = 100_000;
/// The most ranges a diff gives (a tab's last-change marks): past it, the
/// last one runs to the end of the changes.
pub(crate) const MARKS_MAX: usize = 1_000;
/// Work a diff reserves for each line of its sides (each side counted up
/// to [`DIFF_LINES_MAX`]): the middle's lines (a `&str` each), Myers' two
/// arrays (a `usize` each per line of both), with room. Measured in
/// `diff_tests.rs` `a_diffs_reservation_covers_what_it_takes`.
pub(crate) const DIFF_LINE_BYTES: usize = 48;
/// Work a diff reserves beside its lines (its result's first ranges, the
/// recursion's frames).
pub(crate) const DIFF_FIXED: usize = 16 << 10;

/// One side of a diff: a text's lines, whole (each with its newline, so a
/// final newline or a CR is a difference), or a read's numbered lines (the
/// text after each number's tab; a read's line endings aren't known).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side<'a> {
    text: &'a str,
    numbered: bool,
}

impl<'a> Side<'a> {
    /// A whole text (a write's content, a projection, an edit's string).
    pub(crate) fn whole(text: &'a str) -> Self {
        Side { text, numbered: false }
    }

    /// A read's lines as its result spells them (`     1\tline`).
    pub(crate) fn numbered(text: &'a str) -> Self {
        Side { text, numbered: true }
    }

    pub(crate) fn text(self) -> &'a str {
        self.text
    }

    fn pieces(self) -> std::str::SplitInclusive<'a, char> {
        self.text.split_inclusive('\n')
    }

    /// What a piece is compared by: all of it (whole sides), else its
    /// line as drawn (`lines`: either side is a read's).
    fn key(self, piece: &'a str, lines: bool) -> &'a str {
        if lines { self.line(piece) } else { piece }
    }

    /// A piece's line as drawn: no newline, no number.
    pub(crate) fn line(self, piece: &'a str) -> &'a str {
        let line = piece.strip_suffix('\n').unwrap_or(piece);
        if self.numbered { line.split_once('\t').map_or("", |(_, l)| l) } else { line }
    }

    /// Its lines (a final newline ends the last; it starts none).
    pub(crate) fn lines(self) -> usize {
        self.pieces().count()
    }
}

/// Lines `old` of the old side became lines `new` of the new (from 0,
/// half-open): one of them may be empty (an insertion, a deletion).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Hunk {
    pub(crate) old: Range<u32>,
    pub(crate) new: Range<u32>,
}

/// A diff's changes, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Diff {
    pub(crate) hunks: Vec<Hunk>,
    /// One block: a side over [`DIFF_LINES_MAX`], or past the deadline.
    pub(crate) block: bool,
}

impl Diff {
    /// What it holds (view state).
    pub(crate) fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.hunks.capacity() * std::mem::size_of::<Hunk>()
    }

    /// Old line `old` (from 0) in the new side: shifted by the changes
    /// before it; one changed, the unchanged line before its change (else
    /// the one after). Where a view holds its place.
    pub(crate) fn map_line(&self, old: u32) -> u32 {
        let mut shift: i64 = 0;
        for h in &self.hunks {
            if old < h.old.start {
                break;
            }
            if old < h.old.end {
                return if h.new.start > 0 { h.new.start - 1 } else { h.new.end };
            }
            shift += i64::from(h.new.end - h.new.start) - i64::from(h.old.end - h.old.start);
        }
        (i64::from(old) + shift).max(0) as u32
    }

    /// New row `row`: in a change (marked), or lines were cut just before
    /// it (a deletion's bar).
    pub(crate) fn at(&self, row: u32) -> (bool, bool) {
        let cut_at = |h: &Hunk| h.new.is_empty() && h.new.start == row;
        let k = self.hunks.partition_point(|h| h.new.end <= row && !cut_at(h));
        match self.hunks.get(k) {
            Some(h) if h.new.contains(&row) => (true, false),
            Some(h) if cut_at(h) => (false, true),
            _ => (false, false),
        }
    }

    /// The row of the next change below row `top` (the first again past
    /// the last).
    pub(crate) fn next(&self, top: usize) -> Option<usize> {
        let starts = self.hunks.iter().map(|h| h.new.start as usize);
        starts.clone().find(|&s| s > top).or_else(|| starts.min())
    }

    /// The caption's chip: `3 changes ↓`.
    pub(crate) fn says(&self) -> String {
        match self.hunks.len() {
            1 => "1 change ↓".into(),
            n => format!("{} changes ↓", crate::filetext::grouped(n as u64)),
        }
    }
}

/// The most a diff holds: its ranges at [`MARKS_MAX`].
pub(crate) const DIFF_MOST: usize = std::mem::size_of::<Diff>() + MARKS_MAX * std::mem::size_of::<Hunk>();

/// What a diff of texts of `old` and `new` bytes asks for: its view state
/// (the most it holds) and its work (a line a byte at most, and the last).
pub(crate) fn asks(old: usize, new: usize) -> (usize, usize) {
    (DIFF_MOST, scratch(old + 1, new + 1))
}

/// `lines 120–4,880 replaced`: a block's words (lines from 1).
pub(crate) fn block_words(h: &Hunk) -> String {
    let g = crate::filetext::grouped;
    match (h.old.is_empty(), h.new.is_empty()) {
        (false, _) if h.old.len() == 1 => format!("line {} replaced", g(u64::from(h.old.start) + 1)),
        (false, _) => format!("lines {}–{} replaced", g(u64::from(h.old.start) + 1), g(u64::from(h.old.end))),
        (true, false) => format!("{} lines added at line {}", g(h.new.len() as u64), g(u64::from(h.new.start) + 1)),
        (true, true) => String::new(),
    }
}

/// The common head and tail of two sides, found by streaming: the lines
/// and bytes of each, and the middles between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Lines alike at the start, then at the end (never overlapping).
    pub(crate) head: u32,
    pub(crate) tail: u32,
    /// The middles' bytes in each side.
    pub(crate) old: (usize, usize),
    pub(crate) new: (usize, usize),
}

/// [`Trim`] of `old` and `new`.
pub(crate) fn trim(old: Side<'_>, new: Side<'_>) -> Trim {
    let lines = old.numbered || new.numbered;
    let (mut head, mut ob, mut nb) = (0u32, 0usize, 0usize);
    let (mut a, mut b) = (old.pieces(), new.pieces());
    while let (Some(x), Some(y)) = (a.next(), b.next()) {
        if old.key(x, lines) != new.key(y, lines) {
            break;
        }
        head += 1;
        ob += x.len();
        nb += y.len();
    }
    let (ot, nt) = (&old.text[ob..], &new.text[nb..]);
    let (mut tail, mut oe, mut ne) = (0u32, ot.len(), nt.len());
    let (mut a, mut b) = (ot.split_inclusive('\n').rev(), nt.split_inclusive('\n').rev());
    while let (Some(x), Some(y)) = (a.next(), b.next()) {
        if old.key(x, lines) != new.key(y, lines) {
            break;
        }
        tail += 1;
        oe -= x.len();
        ne -= y.len();
    }
    Trim { head, tail, old: (ob, ob + oe), new: (nb, nb + ne) }
}

/// Work a diff of sides of `old` and `new` lines reserves.
pub(crate) fn scratch(old: usize, new: usize) -> usize {
    DIFF_FIXED + (old.min(DIFF_LINES_MAX) + new.min(DIFF_LINES_MAX)) * DIFF_LINE_BYTES
}

/// The hunks Myers reports, joined where they touch; at most
/// [`MARKS_MAX`] (past it, the last runs on). `head`: the lines trimmed.
struct Hook<'s> {
    head: u32,
    hunks: Vec<Hunk>,
    stop: &'s dyn Fn() -> bool,
}

impl Hook<'_> {
    fn change(&mut self, old: Range<usize>, new: Range<usize>) -> Result<(), ()> {
        if (self.stop)() {
            return Err(());
        }
        let at = |r: Range<usize>, h: u32| (r.start as u32 + h)..(r.end as u32 + h);
        let (old, new) = (at(old, self.head), at(new, self.head));
        let full = self.hunks.len() >= MARKS_MAX;
        match self.hunks.last_mut() {
            // Touching the last (a deletion then its insertion, no line
            // alike between), or past the most: one with it.
            Some(h) if (h.old.end >= old.start && h.new.end >= new.start) || full => {
                h.old.end = h.old.end.max(old.end);
                h.new.end = h.new.end.max(new.end);
            }
            _ => self.hunks.push(Hunk { old, new }),
        }
        Ok(())
    }
}

// Lines alike (`equal`) need nothing: a middle starts and ends with a
// change, so a stop is seen at the next.
impl DiffHook for Hook<'_> {
    type Error = ();

    fn delete(&mut self, old: usize, len: usize, new: usize) -> Result<(), ()> {
        self.change(old..old + len, new..new)
    }

    fn insert(&mut self, old: usize, new: usize, len: usize) -> Result<(), ()> {
        self.change(old..old, new..new + len)
    }
}

/// `old` → `new`: their changes (at most [`MARKS_MAX`]), or one block if a
/// middle is over [`DIFF_LINES_MAX`] lines or the line diff runs past
/// `deadline`. `None`: `stop` said so.
pub(crate) fn diff(old: Side<'_>, new: Side<'_>, deadline: Instant, stop: &dyn Fn() -> bool) -> Option<Diff> {
    let t = trim(old, new);
    let om = Side { text: &old.text[t.old.0..t.old.1], ..old };
    let nm = Side { text: &new.text[t.new.0..t.new.1], ..new };
    let (ol, nl) = (om.lines(), nm.lines());
    let block = || {
        let h = Hunk { old: t.head..t.head + ol as u32, new: t.head..t.head + nl as u32 };
        Diff { hunks: vec![h], block: true }
    };
    if ol == 0 && nl == 0 {
        return Some(Diff::default());
    }
    if ol == 0 || nl == 0 {
        return Some(Diff { hunks: vec![Hunk { old: t.head..t.head + ol as u32, new: t.head..t.head + nl as u32 }], block: false });
    }
    if ol > DIFF_LINES_MAX || nl > DIFF_LINES_MAX || Instant::now() > deadline {
        return Some(block());
    }
    let lines = old.numbered || new.numbered;
    let mut a: Vec<&str> = Vec::with_capacity(ol);
    a.extend(om.pieces().map(|p| om.key(p, lines)));
    let mut b: Vec<&str> = Vec::with_capacity(nl);
    b.extend(nm.pieces().map(|p| nm.key(p, lines)));
    let mut hook = Hook { head: t.head, hunks: Vec::new(), stop };
    myers::diff_deadline(&mut hook, &a, 0..ol, &b, 0..nl, Some(deadline)).ok()?;
    if Instant::now() > deadline {
        return Some(block());
    }
    hook.hunks.shrink_to_fit();
    Some(Diff { hunks: hook.hunks, block: false })
}

/// An edit's change, known from it: `base` with `old_len` bytes at `at`
/// replaced makes `made` (`new_len` bytes there). The lines it touched in
/// each, less those alike at their ends: one hunk (none if alike).
pub(crate) fn region(base: &str, at: usize, old_len: usize, made: &str, new_len: usize) -> Option<Hunk> {
    let start = base[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = |s: &str, from: usize| s[from..].find('\n').map_or(s.len(), |i| from + i + 1);
    let (oe, ne) = (end(base, at + old_len), end(made, at + new_len));
    let first = base.as_bytes()[..start].iter().filter(|&&c| c == b'\n').count() as u32;
    let (o, n) = (Side::whole(&base[start..oe]), Side::whole(&made[start..ne]));
    let t = trim(o, n);
    let ol = Side::whole(&o.text[t.old.0..t.old.1]).lines() as u32;
    let nl = Side::whole(&n.text[t.new.0..t.new.1]).lines() as u32;
    let first = first + t.head;
    (ol > 0 || nl > 0).then(|| Hunk { old: first..first + ol, new: first..first + nl })
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
