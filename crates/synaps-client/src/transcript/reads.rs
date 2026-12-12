//! A `read`'s result as the history holds it, parsed strictly (synaps-desk
//! open files, DESIGN §3.3). The whole framing is checked, every number
//! with checked arithmetic; anything else is [`ReadView::Unrecognized`]
//! ("not a recognized file-line result"), and the raw text stays the
//! caller's to show. A strict rejection beats an invented line number.
//!
//! What a text `read` sends (agent-engine `tools/read.rs`): one
//! `N\t<line>\n` per line, numbered from `offset + 1`, then
//! `\n... (K more lines)` if it stopped short. Lines come from
//! `str::lines()`: a CRLF's CR and the final newline are lost, so a read
//! is lines, never bytes. The history may then hold it shaped:
//! - **virtualised** (`runtime/tool_spill.rs`, a read with no `limit` over
//!   the spill threshold): its head, a gap marker ([`FILE_GAP`] or
//!   [`LINE_GAP`]), its tail, then a note ([`VIRTUALISED`]). The head and
//!   the tail are cut on character boundaries, each moved to a line
//!   boundary only when that keeps half its budget, so the line at either
//!   cut may be a piece; a piece is dropped, never shown as a line;
//! - **cut** (`runtime/helpers.rs`, spill off or a `limit` given): its first
//!   `M` bytes, then [`TRUNCATED`];
//! - **deduped** (`runtime/read_dedupe.rs`): the whole result is a stub
//!   naming an earlier call ([`UNCHANGED`]), or [`DROPPED_STUB`] after a
//!   rollover.
//!
//! Markers count only where the framing puts them: text that looks like
//! one inside a numbered line is the file's. No size is assumed: the
//! spill threshold, head, tail and `max_tool_output` are configuration,
//! so the parser never relies on 12 KiB or 500 lines. It reads the text
//! in one pass and allocates nothing per line. Each form is a const,
//! pinned by a test against the CLI's own words (as
//! [`super::IMAGE_RETIRED`] is).
//!
//! A hook can return text that parses: recognizing the framing is not
//! proof of what is on disk, and nothing here says it is.
#![allow(unused_variables, unused_imports, unused_mut, dead_code, reason = "red: P1a's stubs")]

use std::ops::Range;
use std::sync::Arc;

use serde_json::Value;

/// The trailer a read that stopped short ends with: `\n... (K more lines)`
/// (`tools/read.rs`), in its two parts around `K`.
pub const MORE_LINES: (&str, &str) = ("\n... (", " more lines)");
/// The spill's gap marker in file lines: `[... file lines A-B omitted ...]`.
pub const FILE_GAP: (&str, &str) = ("[... file lines ", " omitted ...]");
/// The spill's gap marker in output lines: `[... lines A-B omitted ...]`.
pub const LINE_GAP: (&str, &str) = ("[... lines ", " omitted ...]");
/// The note that ends a virtualised result (`tool_spill.rs`): one of its
/// two forms follows ([`FILE_NOTE`], [`LINE_NOTE`]).
pub const VIRTUALISED: &str = "[Output virtualised: ";
/// The note's file-line form, between its numbers and path: `[Output
/// virtualised: N bytes; file lines A-B are omitted above. Read <path>
/// with offset=A-1 limit=B-A+1 to see them.]`.
pub const FILE_NOTE: [&str; 5] = [" bytes; file lines ", " are omitted above. Read ", " with offset=", " limit=", " to see them.]"];
/// The note's output-line form: `[Output virtualised: N bytes, T lines;
/// lines A-B of this output are omitted above. Read <path> with
/// offset/limit to see the rest.]`.
pub const LINE_NOTE: [&str; 4] =
    [" bytes, ", " lines; lines ", " of this output are omitted above. Read ", " with offset/limit to see the rest.]"];
/// The legacy cut (`helpers.rs` `truncate_tool_result`), around its
/// numbers: `\n\n[truncated — N total bytes, showing first M]`.
pub const TRUNCATED: (&str, &str, &str) = ("\n\n[truncated — ", " total bytes, showing first ", "]");
/// The UI lane's cut of a live `ToolResult` (`tools/output.rs`
/// `bounded_preview`): `\n\n[preview truncated — M of N bytes shown]`.
/// Never a history form: a live result decides an outcome, never content,
/// so a text that ends with it is not recognized.
pub const PREVIEW_TRUNCATED: (&str, &str, &str) = ("\n\n[preview truncated — ", " of ", " bytes shown]");
/// A deduped read's stub (`read_dedupe.rs` `unchanged_stub`), around the
/// earlier call's id; the whole result must be exactly it.
pub const UNCHANGED: (&str, &str) = (
    "[File unchanged since your earlier read (",
    "). That result is current; use it instead of re-reading. If it's no longer in your context, read the file again.]",
);
/// What a stub becomes when a rollover dropped the read it names
/// (`read_dedupe.rs` `DROPPED_STUB`), exactly.
pub const DROPPED_STUB: &str = "[Earlier file content was dropped at a context rollover; read the file again if you need it.]";

/// What a `read` asked for, as its input in the history says. A hook may
/// have run it otherwise: then its numbers rarely agree, and the result
/// is not recognized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ReadRequest {
    /// `offset` as the tool takes it: `as_u64`, else 0.
    pub offset: u64,
    /// `limit` as the tool takes it (`as_u64`); `None`: its default.
    pub limit: Option<u64>,
    /// A `limit` that isn't null, whatever it is: such a read is never
    /// virtualised (`SpillTarget::classify`).
    pub ranged: bool,
}

impl ReadRequest {
    /// From a `read`'s input.
    pub fn of(input: &Value) -> Self {
        todo!("red: P1a")
    }
}

/// A read's result, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadView {
    /// Numbered lines: what it shows, where.
    Lines(ReadLines),
    /// Empty, with offset 0 and no `limit`: an empty file.
    EmptyFile,
    /// Empty otherwise: no lines in that range.
    NoLines,
    /// The dedupe stub: the same as call `.0`'s result, as that one showed it.
    Unchanged(Arc<str>),
    /// [`DROPPED_STUB`]: what it read is no longer in the history.
    Dropped,
    /// An image: a rich result (the image viewer's), not lines.
    Image,
    /// Not a recognized file-line result: version drift or a hook (which,
    /// nothing here guesses). The raw text is what there is.
    Unrecognized,
}

/// A run of consecutive lines shown: its first line's number, how many,
/// and where they are in the result text (each `N\t<line>\n`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: u64,
    pub count: u64,
    pub bytes: Range<usize>,
}

impl Span {
    /// Its last line's number.
    pub fn last(&self) -> u64 {
        todo!("red: P1a")
    }
}

/// The lines a read shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadLines {
    /// Runs shown, in order: a head and a tail, or one, or none. Never
    /// joined across a gap, never another read's.
    pub spans: Vec<Span>,
    /// Lines in the file, when the result says: it reached the end (the
    /// last line shown), or its trailer counts the rest. `None`: it doesn't.
    pub total: Option<u64>,
    /// The lines its virtualised middle left out (file numbers, inclusive).
    pub gap: Option<(u64, u64)>,
    /// It stopped short: a trailer (`... (K more lines)`) was there.
    pub stopped: bool,
    /// The history cut its end (the legacy cut), or the desk kept only its
    /// start (an excerpt, [`ReadLines::clip`]).
    pub cut: bool,
}

impl ReadLines {
    /// Every line of the file, from line 1, nothing cut. Lines, not bytes:
    /// its line endings and its final newline are unknown.
    pub fn complete(&self) -> bool {
        todo!("red: P1a")
    }

    /// How many lines it shows.
    pub fn shown(&self) -> u64 {
        todo!("red: P1a")
    }

    /// Its lines in `text` (the result it was read from): number, line.
    pub fn lines<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (u64, &'a str)> + 'a {
        self.spans.iter().flat_map(move |s| {
            let lines = text.get(s.bytes.clone()).unwrap_or("").split_terminator('\n');
            lines.zip(s.first..).map(|(l, n)| (n, l.split_once('\t').map_or("", |(_, l)| l)))
        })
    }

    /// Kept only to byte `at` of `text` (the desk's excerpt): whole lines
    /// before it stay, the rest goes; its end is no longer known, and no
    /// gap is shown past what is kept.
    pub fn clip(&mut self, text: &str, at: usize) {
        todo!("red: P1a")
    }
}

/// Read a `read`'s history result (`text`, its whole content string) as
/// the call `req` asked it.
pub fn read_view(text: &str, req: &ReadRequest) -> ReadView {
    todo!("red: P1a")
}

/// The earlier call a stub names, if `text` is exactly the stub for it
/// (`read_dedupe.rs` `stub_target`: the id runs to the first `)`).
pub fn unchanged_target(text: &str) -> Option<&str> {
    todo!("red: P1a")
}

// ── lines ─────────────────────────────────────────────────────────────

/// `s` as the CLI writes a number (`{}`): digits, no sign, no leading
/// zero, no overflow.
fn number(s: &str) -> Option<u64> {
    todo!("red: P1a")
}

/// A numbered line's number (`N\t…`, without its `\n`).
fn numbered(line: &str) -> Option<u64> {
    todo!("red: P1a")
}

/// The trailer's line (`... (K more lines)`, without its leading `\n`): K.
fn trailer(line: &str) -> Option<u64> {
    todo!("red: P1a")
}

/// The numbered lines from `first` at the start of `text`, each with its
/// `\n` (a line with none after it is not whole): how many, and the byte
/// they end at.
fn run(text: &str, first: u64) -> Option<(u64, usize)> {
    todo!("red: P1a")
}

/// The first line a read shows: `offset + 1`.
fn first_line(req: &ReadRequest) -> Option<u64> {
    todo!("red: P1a")
}

/// What a limit allows of `n` lines shown: at most L, exactly L if it
/// stopped short; with no limit (the tool's default, at least one line
/// when there are any), never none before a trailer.
fn fits(req: &ReadRequest, n: u64, stopped: bool) -> bool {
    todo!("red: P1a")
}

/// The span of `count` lines from `first` in `bytes` (none if empty).
fn span(first: u64, count: u64, bytes: Range<usize>) -> Option<Span> {
    todo!("red: P1a")
}

/// A result shaped by nothing: lines, then the trailer or the end.
fn whole(text: &str, req: &ReadRequest) -> Option<ReadLines> {
    todo!("red: P1a")
}

/// The legacy cut's prefix, if `text` ends with [`TRUNCATED`], its `M` is
/// the prefix's length and its `N` more.
fn truncated(text: &str) -> Option<&str> {
    todo!("red: P1a")
}

/// Whether `piece` (no `\n`) is the start of numbered line `n`, cut.
fn starts_line(piece: &str, n: u64) -> bool {
    todo!("red: P1a")
}

/// Whether `piece` is the start of the trailer (`\n... (K more lines)`),
/// cut before its end.
fn starts_trailer(piece: &str) -> bool {
    todo!("red: P1a")
}

/// Whether `piece` (no `\n`) is the end of the trailer's line
/// (`... (K more lines)`), cut after its start.
fn ends_trailer(piece: &str) -> bool {
    todo!("red: P1a")
}

/// The legacy cut's prefix: whole lines, then a piece of the next line or
/// of the trailer.
fn cut(prefix: &str, req: &ReadRequest) -> Option<ReadLines> {
    todo!("red: P1a")
}

// ── virtualised ───────────────────────────────────────────────────────

/// The gap marker's line (its range, `\n` included) and where the note
/// starts: the marker is the first line that starts `[` (no line of a
/// read's output does), the note the first [`VIRTUALISED`] after it that
/// follows a blank line.
fn note_start(text: &str) -> Option<(Range<usize>, usize)> {
    todo!("red: P1a")
}

/// A gap marker's numbers in its form (`A-B`).
fn gap(line: &str, form: (&str, &str)) -> Option<(u64, u64)> {
    todo!("red: P1a")
}

/// The marker and its note in either form.
#[derive(Clone, Copy)]
enum Form {
    /// File lines `A-B` omitted.
    File(u64, u64),
    /// Output lines `A-B` omitted, of `T`.
    Output(u64, u64, u64),
}

/// The note (`text` from [`VIRTUALISED`] on): `N` and its form, if it
/// agrees with the marker's numbers. Its path may hold anything.
fn note(text: &str, marker: &str) -> Option<(u64, Form)> {
    todo!("red: P1a")
}

/// What a tail shows: its lines (first number, count, where), the file's
/// total if known, whether its trailer said the read stopped, and whether
/// its end is known at all.
struct Tail {
    lines: Option<Span>,
    total: Option<u64>,
    stopped: bool,
}

/// The tail's lines after its first: numbered from `from`, then the
/// trailer (a blank line, `... (K more lines)`) or nothing. `rest` is
/// what follows the first line, each line with its `\n` (the trailer's
/// added). How many lines, where they end, K.
fn rest_lines(rest: &str, from: u64) -> Option<(u64, usize, Option<u64>)> {
    todo!("red: P1a")
}

/// The tail of the file-line form, whose last omitted line is `b`: its
/// first line is line `b + 1` (the cut fell on a line boundary), or a
/// piece of line `b` (it fell inside it, and moving to the next boundary
/// would have kept less than half: what follows that piece is shorter
/// than it). `tail` is the tail as shown, every line with its `\n` (the
/// trailer's added); `at` is where it starts in the text.
fn tail_file(tail: &str, at: usize, b: u64) -> Option<Tail> {
    todo!("red: P1a")
}

/// The head of either form (`head`: as shown, every line with its `\n`,
/// the last's perhaps added), whose first omitted output line is `a`:
/// how many of its numbered lines are whole. `n`: the output's numbered
/// lines, when the form says (the output-line form: a blank line may end
/// the head).
///
/// The CLI moves a head's cut back to its line's start whenever that keeps
/// at least half of it (`Cut::new`), so a head ends at a line's start, or
/// inside a line longer than everything before it: a piece of a number is
/// only ever line 1's (any line before is longer than the next number),
/// and a cut in the trailer always moves back to the blank line.
fn head(head: &str, first: u64, offset: u64, a: u64, n: Option<u64>) -> Option<(u64, usize)> {
    todo!("red: P1a")
}

/// A virtualised result: the head, the marker at `marker`, the tail, the
/// note at `at`.
fn virtualised(text: &str, marker: Range<usize>, at: usize, req: &ReadRequest) -> Option<ReadLines> {
    todo!("red: P1a")
}

/// The tail of the output-line form (`B` of `T` output lines omitted):
/// always in the trailer (the form is only written when a cut is not in
/// a numbered line, and the tail comes after the head), so it shows no
/// lines. `last`: the file's last numbered line in the output.
fn output_tail(tail: &str, b: u64, t: u64, last: u64) -> Option<Tail> {
    todo!("red: P1a")
}
