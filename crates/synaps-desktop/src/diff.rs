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
#![allow(dead_code, unused_variables, unused_imports, unused_mut, reason = "red: P1c's stubs")]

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
        todo!()
    }

    /// A read's lines as its result spells them (`     1\tline`).
    pub(crate) fn numbered(text: &'a str) -> Self {
        todo!()
    }

    pub(crate) fn text(self) -> &'a str {
        todo!()
    }

    fn pieces(self) -> std::str::SplitInclusive<'a, char> {
        todo!()
    }

    /// What a piece is compared by: all of it (whole sides), else its
    /// line as drawn (`lines`: either side is a read's).
    fn key(self, piece: &'a str, lines: bool) -> &'a str {
        todo!()
    }

    /// A piece's line as drawn: no newline, no number.
    pub(crate) fn line(self, piece: &'a str) -> &'a str {
        todo!()
    }

    /// Its lines (a final newline ends the last; it starts none).
    pub(crate) fn lines(self) -> usize {
        todo!()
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
        todo!()
    }

    /// Old line `old` (from 0) in the new side: shifted by the changes
    /// before it; one changed, the unchanged line before its change (else
    /// the one after). Where a view holds its place.
    pub(crate) fn map_line(&self, old: u32) -> u32 {
        todo!()
    }

    /// New row `row`: in a change (marked), or lines were cut just before
    /// it (a deletion's bar).
    pub(crate) fn at(&self, row: u32) -> (bool, bool) {
        todo!()
    }

    /// The row of the next change below row `top` (the first again past
    /// the last).
    pub(crate) fn next(&self, top: usize) -> Option<usize> {
        todo!()
    }

    /// The caption's chip: `3 changes ↓`.
    pub(crate) fn says(&self) -> String {
        todo!()
    }
}

/// The most a diff holds: its ranges at [`MARKS_MAX`].
pub(crate) const DIFF_MOST: usize = std::mem::size_of::<Diff>() + MARKS_MAX * std::mem::size_of::<Hunk>();

/// What a diff of texts of `old` and `new` bytes asks for: its view state
/// (the most it holds) and its work (a line a byte at most, and the last).
pub(crate) fn asks(old: usize, new: usize) -> (usize, usize) {
    todo!()
}

/// `lines 120–4,880 replaced`: a block's words (lines from 1).
pub(crate) fn block_words(h: &Hunk) -> String {
    todo!()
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
    todo!()
}

/// Work a diff of sides of `old` and `new` lines reserves.
pub(crate) fn scratch(old: usize, new: usize) -> usize {
    todo!()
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
        todo!()
    }
}

// Lines alike (`equal`) need nothing: a middle starts and ends with a
// change, so a stop is seen at the next.
impl DiffHook for Hook<'_> {
    type Error = ();

    fn delete(&mut self, old: usize, len: usize, new: usize) -> Result<(), ()> {
        todo!()
    }

    fn insert(&mut self, old: usize, new: usize, len: usize) -> Result<(), ()> {
        todo!()
    }
}

/// `old` → `new`: their changes (at most [`MARKS_MAX`]), or one block if a
/// middle is over [`DIFF_LINES_MAX`] lines or the line diff runs past
/// `deadline`. `None`: `stop` said so.
pub(crate) fn diff(old: Side<'_>, new: Side<'_>, deadline: Instant, stop: &dyn Fn() -> bool) -> Option<Diff> {
    todo!()
}

/// An edit's change, known from it: `base` with `old_len` bytes at `at`
/// replaced makes `made` (`new_len` bytes there). The lines it touched in
/// each, less those alike at their ends: one hunk (none if alike).
pub(crate) fn region(base: &str, at: usize, old_len: usize, made: &str, new_len: usize) -> Option<Hunk> {
    todo!()
}

#[cfg(test)]
#[path = "diff_tests.rs"]
mod tests;
