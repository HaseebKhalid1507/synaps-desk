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
        let limit = input.get("limit").filter(|l| !l.is_null());
        ReadRequest {
            offset: input.get("offset").and_then(Value::as_u64).unwrap_or(0),
            limit: limit.and_then(Value::as_u64),
            ranged: limit.is_some(),
        }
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
        self.first + self.count - 1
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
        matches!(self.spans.as_slice(), [s] if s.first == 1 && self.total == Some(s.count))
            && self.gap.is_none()
            && !self.stopped
            && !self.cut
    }

    /// How many lines it shows.
    pub fn shown(&self) -> u64 {
        self.spans.iter().map(|s| s.count).sum()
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
        let mut spans = Vec::new();
        for s in self.spans.drain(..) {
            if s.bytes.end <= at {
                spans.push(s);
                continue;
            }
            let kept = text.get(s.bytes.start..at).and_then(|t| t.rfind('\n')).map(|i| s.bytes.start + i + 1);
            if let Some(end) = kept {
                let count = text[s.bytes.start..end].bytes().filter(|&b| b == b'\n').count() as u64;
                spans.push(Span { first: s.first, count, bytes: s.bytes.start..end });
            }
            break;
        }
        if spans.len() < 2 {
            self.gap = None;
        }
        self.spans = spans;
        self.total = None;
        self.cut = true;
    }
}

/// Read a `read`'s history result (`text`, its whole content string) as
/// the call `req` asked it.
pub fn read_view(text: &str, req: &ReadRequest) -> ReadView {
    if text == DROPPED_STUB {
        return ReadView::Dropped;
    }
    if let Some(id) = unchanged_target(text) {
        return ReadView::Unchanged(Arc::from(id));
    }
    if text.is_empty() {
        return if req.offset == 0 && !req.ranged { ReadView::EmptyFile } else { ReadView::NoLines };
    }
    let lines = if let Some((marker, at)) = note_start(text) {
        virtualised(text, marker, at, req)
    } else if let Some(prefix) = truncated(text) {
        cut(prefix, req)
    } else {
        whole(text, req)
    };
    lines.map_or(ReadView::Unrecognized, ReadView::Lines)
}

/// The earlier call a stub names, if `text` is exactly the stub for it
/// (`read_dedupe.rs` `stub_target`: the id runs to the first `)`).
pub fn unchanged_target(text: &str) -> Option<&str> {
    let id = text.strip_prefix(UNCHANGED.0)?.split(')').next()?;
    let exact = text.len() == UNCHANGED.0.len() + id.len() + UNCHANGED.1.len() && text.ends_with(UNCHANGED.1);
    (!id.is_empty() && exact).then_some(id)
}

// ── lines ─────────────────────────────────────────────────────────────

/// `s` as the CLI writes a number (`{}`): digits, no sign, no leading
/// zero, no overflow.
fn number(s: &str) -> Option<u64> {
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// A numbered line's number (`N\t…`, without its `\n`).
fn numbered(line: &str) -> Option<u64> {
    number(line.split_once('\t')?.0)
}

/// The trailer's line (`... (K more lines)`, without its leading `\n`): K.
fn trailer(line: &str) -> Option<u64> {
    let k = number(line.strip_prefix(&MORE_LINES.0[1..])?.strip_suffix(MORE_LINES.1)?)?;
    (k > 0).then_some(k)
}

/// The numbered lines from `first` at the start of `text`, each with its
/// `\n` (a line with none after it is not whole): how many, and the byte
/// they end at.
fn run(text: &str, first: u64) -> Option<(u64, usize)> {
    let (mut n, mut end) = (0u64, 0usize);
    while let Some(nl) = text[end..].find('\n') {
        if numbered(&text[end..end + nl]) != Some(first.checked_add(n)?) {
            break;
        }
        n += 1;
        end += nl + 1;
    }
    Some((n, end))
}

/// The first line a read shows: `offset + 1`.
fn first_line(req: &ReadRequest) -> Option<u64> {
    req.offset.checked_add(1)
}

/// What a limit allows of `n` lines shown: at most L, exactly L if it
/// stopped short; with no limit (the tool's default, at least one line
/// when there are any), never none before a trailer.
fn fits(req: &ReadRequest, n: u64, stopped: bool) -> bool {
    match req.limit {
        Some(l) => n <= l && (!stopped || n == l),
        None => !(stopped && n == 0),
    }
}

/// The span of `count` lines from `first` in `bytes` (none if empty).
fn span(first: u64, count: u64, bytes: Range<usize>) -> Option<Span> {
    (count > 0).then_some(Span { first, count, bytes })
}

/// A result shaped by nothing: lines, then the trailer or the end.
fn whole(text: &str, req: &ReadRequest) -> Option<ReadLines> {
    let first = first_line(req)?;
    let (n, end) = run(text, first)?;
    let last = req.offset.checked_add(n)?;
    let rest = &text[end..];
    let (total, stopped) = match rest {
        "" => (last, false),
        _ => (last.checked_add(trailer(rest.strip_prefix('\n')?)?)?, true),
    };
    if !fits(req, n, stopped) {
        return None;
    }
    Some(ReadLines { spans: span(first, n, 0..end).into_iter().collect(), total: Some(total), gap: None, stopped, cut: false })
}

/// The legacy cut's prefix, if `text` ends with [`TRUNCATED`], its `M` is
/// the prefix's length and its `N` more.
fn truncated(text: &str) -> Option<&str> {
    let at = text.rfind(TRUNCATED.0)?;
    let (prefix, note) = text.split_at(at);
    let (n, m) = note.strip_prefix(TRUNCATED.0)?.strip_suffix(TRUNCATED.2)?.split_once(TRUNCATED.1)?;
    let (n, m) = (number(n)?, number(m)?);
    (m == prefix.len() as u64 && n > m).then_some(prefix)
}

/// Whether `piece` (no `\n`) is the start of numbered line `n`, cut.
fn starts_line(piece: &str, n: u64) -> bool {
    let digits = n.to_string();
    digits.starts_with(piece) || piece.strip_prefix(digits.as_str()).is_some_and(|r| r.starts_with('\t'))
}

/// Whether `piece` is the start of the trailer (`\n... (K more lines)`),
/// cut before its end.
fn starts_trailer(piece: &str) -> bool {
    let (open, close) = MORE_LINES;
    if piece.len() <= open.len() {
        return open.starts_with(piece);
    }
    let Some(rest) = piece.strip_prefix(open) else { return false };
    let d = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (digits, after) = rest.split_at(d);
    !digits.is_empty() && !digits.starts_with('0') && after.len() < close.len() && close.starts_with(after)
}

/// Whether `piece` (no `\n`) is the end of the trailer's line
/// (`... (K more lines)`), cut after its start.
fn ends_trailer(piece: &str) -> bool {
    let (open, close) = (&MORE_LINES.0[1..], MORE_LINES.1);
    if piece.is_empty() {
        return false;
    }
    if close.ends_with(piece) {
        return true;
    }
    let Some(head) = piece.strip_suffix(close) else { return false };
    // K's digits are ASCII, a byte each: what precedes them ends at a
    // character boundary whatever it is (a hook's text may be anything).
    let before = head.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &head[before.len()..];
    // The digits' end alone, or all of K after part of `... (` (a proper
    // part: the whole line is the trailer, read before this is asked).
    !digits.is_empty() && (before.is_empty() || open[1..].ends_with(before) && !digits.starts_with('0'))
}

/// The legacy cut's prefix: whole lines, then a piece of the next line or
/// of the trailer.
fn cut(prefix: &str, req: &ReadRequest) -> Option<ReadLines> {
    let first = first_line(req)?;
    let (n, end) = run(prefix, first)?;
    let rest = &prefix[end..];
    let next = req.offset.checked_add(n)?.checked_add(1)?;
    let stopped = rest.starts_with('\n');
    let piece = if stopped { starts_trailer(rest) } else { !rest.contains('\n') && starts_line(rest, next) };
    if !piece || !fits(req, n, stopped) {
        return None;
    }
    Some(ReadLines { spans: span(first, n, 0..end).into_iter().collect(), total: None, gap: None, stopped, cut: true })
}

// ── virtualised ───────────────────────────────────────────────────────

/// The gap marker's line (its range, `\n` included) and where the note
/// starts: the marker is the first line that starts `[` (no line of a
/// read's output does), the note the first [`VIRTUALISED`] after it that
/// follows a blank line.
fn note_start(text: &str) -> Option<(Range<usize>, usize)> {
    let mut start = 0;
    let marker = loop {
        let nl = text[start..].find('\n')?;
        if text[start..].starts_with('[') {
            break start..start + nl + 1;
        }
        start += nl + 1;
    };
    let mut from = marker.end;
    while let Some(k) = text[from..].find(VIRTUALISED) {
        let at = from + k;
        // (Right after the marker: an empty tail, which no form reads.)
        if text[..at].ends_with("\n\n") {
            return Some((marker, at));
        }
        from = at + 1;
    }
    None
}

/// A gap marker's numbers in its form (`A-B`).
fn gap(line: &str, form: (&str, &str)) -> Option<(u64, u64)> {
    let (a, b) = line.strip_prefix(form.0)?.strip_suffix(form.1)?.split_once('-')?;
    let (a, b) = (number(a)?, number(b)?);
    (a >= 1 && a <= b).then_some((a, b))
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
    let body = text.strip_prefix(VIRTUALISED)?;
    if let Some((a, b)) = gap(marker, FILE_GAP) {
        let (n, rest) = body.split_once(FILE_NOTE[0])?;
        let (range, rest) = rest.split_once(FILE_NOTE[1])?;
        let (_path, rest) = rest.rsplit_once(FILE_NOTE[2])?;
        let (offset, rest) = rest.split_once(FILE_NOTE[3])?;
        let limit = number(rest.strip_suffix(FILE_NOTE[4])?)?;
        let ok = range == format!("{a}-{b}") && number(offset)? == a - 1 && Some(limit) == (b - a).checked_add(1);
        return ok.then_some((number(n)?, Form::File(a, b)));
    }
    let (a, b) = gap(marker, LINE_GAP)?;
    let (n, rest) = body.split_once(LINE_NOTE[0])?;
    let (t, rest) = rest.split_once(LINE_NOTE[1])?;
    let (range, rest) = rest.split_once(LINE_NOTE[2])?;
    rest.strip_suffix(LINE_NOTE[3])?;
    let t = number(t)?;
    (range == format!("{a}-{b}") && b <= t).then_some((number(n)?, Form::Output(a, b, t)))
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
    let (n, end) = run(rest, from)?;
    match &rest[end..] {
        "" => Some((n, end, None)),
        more => Some((n, end, Some(trailer(more.strip_prefix('\n')?.strip_suffix('\n')?)?))),
    }
}

/// The tail of the file-line form, whose last omitted line is `b`: its
/// first line is line `b + 1` (the cut fell on a line boundary), or a
/// piece of line `b` (it fell inside it, and moving to the next boundary
/// would have kept less than half: what follows that piece is shorter
/// than it). `tail` is the tail as shown, every line with its `\n` (the
/// trailer's added); `at` is where it starts in the text.
fn tail_file(tail: &str, at: usize, b: u64) -> Option<Tail> {
    let nl = tail.find('\n')?;
    let (t0, rest) = (&tail[..nl], &tail[nl + 1..]);
    let next = b.checked_add(1)?;
    let boundary = (numbered(t0) == Some(next)).then(|| rest_lines(rest, next.checked_add(1)?)).flatten();
    let blank = (t0.is_empty()).then(|| rest.strip_suffix('\n').and_then(trailer)).flatten();
    let piece = rest_lines(rest, next).filter(|&(_, _, k)| {
        // What followed the piece (the trailer had no `\n` of its own).
        let after = rest.len() - usize::from(k.is_some());
        after < t0.len() + 1
    });
    let total = |last: u64, k: Option<u64>| match k {
        Some(k) => last.checked_add(k),
        None => Some(last),
    };
    match (boundary, blank, piece) {
        (Some((n, end, k)), None, None) => {
            let count = n.checked_add(1)?;
            let lines = Span { first: next, count, bytes: at..at + nl + 1 + end };
            Some(Tail { total: total(lines.last(), k), lines: Some(lines), stopped: k.is_some() })
        }
        (None, Some(k), None) => Some(Tail { lines: None, total: total(b, Some(k)), stopped: true }),
        (None, None, Some((n, end, k))) => {
            let start = at + nl + 1;
            let lines = span(next, n, start..start + end);
            let last = lines.as_ref().map_or(b, Span::last);
            Some(Tail { total: total(last, k), lines, stopped: k.is_some() })
        }
        // A first line `b + 1` with nothing numbered after it, short
        // enough to be a piece of line `b`: which it is, nothing tells.
        // Neither it nor the end is shown.
        (Some((0, _, k)), None, Some((0, _, _))) => Some(Tail { lines: None, total: None, stopped: k.is_some() }),
        _ => None,
    }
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
    let (h, end) = run(head, first)?;
    let after = &head[end..];
    // Whole output lines in the head, if the last one is whole.
    let lines = h + after.bytes().filter(|&b| b == b'\n').count() as u64;
    let line1 = offset.checked_add(1)?;
    let kept = match (after, n) {
        // Whole up to `a - 1`, or its last line a piece of line `a`.
        ("", _) if lines.checked_add(1)? == a => h,
        ("", _) if lines == a && h > 0 => h - 1,
        // A piece of line 1's number.
        (piece, _)
            if h == 0
                && lines == a
                && piece.strip_suffix('\n').is_some_and(|p| !p.contains('\n') && !p.is_empty() && starts_line(p, line1)) =>
        {
            0
        }
        // The output-line form: every numbered line, then the blank.
        ("\n", Some(n)) if h == n && lines.checked_add(1)? == a => h,
        _ => return None,
    };
    let bytes = if kept == h { end } else { head[..end - 1].rfind('\n').map_or(0, |i| i + 1) };
    Some((kept, bytes))
}

/// A virtualised result: the head, the marker at `marker`, the tail, the
/// note at `at`.
fn virtualised(text: &str, marker: Range<usize>, at: usize, req: &ReadRequest) -> Option<ReadLines> {
    // A read with a limit is never virtualised: this one ran otherwise.
    if req.ranged {
        return None;
    }
    let first = first_line(req)?;
    let (n_bytes, form) = note(&text[at..], text[marker.clone()].strip_suffix('\n')?)?;
    let shown = &text[..marker.start];
    // The tail as shown: everything to the note's blank line.
    let tail = &text[marker.end..at - 1];
    // Something was left out: more than what is shown, less the two
    // `\n`s the spill may add.
    if n_bytes.checked_add(2)? <= (shown.len() + tail.len()) as u64 {
        return None;
    }
    let (kept, head_end, tail) = match form {
        Form::File(a, b) => {
            // Its gap is the marker's: a piece at either cut is in it.
            let (kept, end) = head(shown, first, req.offset, a.checked_sub(req.offset)?, None)?;
            (kept, end, tail_file(tail, marker.end, b)?)
        }
        Form::Output(a, b, t) => {
            // Output lines past the numbered ones are the blank and the
            // trailer, so a gap in them means the read stopped short: the
            // numbered lines are T - 2.
            let n = t.checked_sub(2)?;
            let (kept, end) = head(shown, first, req.offset, a, Some(n))?;
            let tv = output_tail(tail, b, t, req.offset.checked_add(n)?)?;
            (kept, end, tv)
        }
    };
    let mut spans: Vec<Span> = span(first, kept, 0..head_end).into_iter().collect();
    let gap_first = first.checked_add(kept)?;
    let gap_last = match &tail.lines {
        Some(s) => s.first - 1,
        None => match form {
            Form::File(_, b) => b,
            Form::Output(_, _, t) => req.offset.checked_add(t - 2)?,
        },
    };
    spans.extend(tail.lines);
    let gap = (gap_last >= gap_first).then_some((gap_first, gap_last));
    Some(ReadLines { spans, total: tail.total, gap, stopped: tail.stopped, cut: false })
}

/// The tail of the output-line form (`B` of `T` output lines omitted):
/// always in the trailer (the form is only written when a cut is not in
/// a numbered line, and the tail comes after the head), so it shows no
/// lines. `last`: the file's last numbered line in the output.
fn output_tail(tail: &str, b: u64, t: u64, last: u64) -> Option<Tail> {
    let line = tail.strip_suffix('\n')?;
    if line.contains('\n') {
        return None;
    }
    match trailer(line) {
        // The trailer's line whole: the blank line was the last omitted.
        Some(k) if b.checked_add(1)? == t => Some(Tail { lines: None, total: last.checked_add(k), stopped: true }),
        Some(_) => None,
        // A piece of it: the trailer's own line was cut, K with it.
        None if b == t && ends_trailer(line) => Some(Tail { lines: None, total: None, stopped: true }),
        None => None,
    }
}
