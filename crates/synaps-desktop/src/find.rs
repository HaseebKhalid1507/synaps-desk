//! Find in a pane (Ctrl+F; Cmd+F on macOS): the query, its search over
//! the transcript the pane shows, and where the matches are.
//!
//! The search reads the model, never the rendered rows (the list is
//! virtual: most rows are never laid out). A pane's transcript becomes a
//! corpus of [`Entry`]s, one an item, each the strings its row shows
//! ([`Slot`]): a message's or a note's text, a call's title, input and
//! output, a worker's name, task and result. They are the rows' own
//! `SharedString`s, so taking the corpus copies no text but a call's
//! input. The search runs off the UI thread over entries in chunks
//! ([`CHUNK_BYTES`]), cancellable between entries, and stops at
//! [`MAX_HITS`]. While text streams in, only the entries that changed are
//! searched again, and in one that grew by an append only its last line
//! on ([`search_again`]).

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::SharedString;

/// Past this many matches the search stops, and the count says so
/// (`9 of 10000+`): bounded however large the transcript.
pub(crate) const MAX_HITS: usize = 10_000;

/// The search hands its matches back after about this much text.
pub(crate) const CHUNK_BYTES: usize = 256 * 1024;

/// A query longer than this (bytes) is refused before it is read as a
/// pattern: the bar says so (`Query too long`). The regex crate's own
/// limits bound what it compiles, not what it parses first.
pub(crate) const MAX_QUERY: usize = 4096;

/// A search's time, from when its query is compiled (past what any
/// transcript takes: 5,000 messages take milliseconds). A regular
/// expression iterated over a long field can take time quadratic in it
/// (the regex crate's documented worst case, worse with whole word, which
/// rejects matches and goes on a character later). It is checked between
/// tries of the pattern (the clock read every 64th): past it, the search
/// stops at its next check, and the count says `N+`. Not a hard ceiling:
/// a try under way runs to its end.
pub(crate) const MAX_SEARCH: Duration = Duration::from_secs(5);

/// While text streams in, the entries that changed are searched again at
/// most this often.
pub(crate) const STREAM_WAIT: Duration = Duration::from_millis(150);

/// The query's toggles: match case, whole word, regular expression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Opts {
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// A toggle of [`Opts`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toggle {
    Case,
    Word,
    Regex,
}

impl Opts {
    pub(crate) fn flip(&mut self, t: Toggle) {
        match t {
            Toggle::Case => self.case = !self.case,
            Toggle::Word => self.word = !self.word,
            Toggle::Regex => self.regex = !self.regex,
        }
    }

    pub(crate) fn get(&self, t: Toggle) -> bool {
        match t {
            Toggle::Case => self.case,
            Toggle::Word => self.word,
            Toggle::Regex => self.regex,
        }
    }
}

/// A compiled query.
#[derive(Debug)]
pub(crate) struct Matcher {
    re: regex::Regex,
    word: bool,
    /// No match crosses a line end (a literal query: the field is one
    /// line), so an entry that grew is searched again from its last line.
    lines: bool,
}

/// How a search (or part of one) ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Every match found.
    Done,
    /// It filled its room ([`MAX_HITS`]).
    Filled,
    /// Its time ran out ([`MAX_SEARCH`]).
    Spent,
    /// Cancelled: given way to another, or closed.
    Cancelled,
}

/// What a search may still do: checked before every try of the pattern,
/// so a cancel stops it inside a long field, not after it.
pub(crate) struct Budget<'a> {
    pub cancel: &'a AtomicBool,
    /// When its time is up ([`MAX_SEARCH`]).
    pub until: Instant,
    /// Tries so far: the clock is read every 64th.
    tries: std::cell::Cell<u32>,
    /// Its time was up: it stays up.
    spent: std::cell::Cell<bool>,
}

impl<'a> Budget<'a> {
    /// A search's budget from now.
    pub(crate) fn new(cancel: &'a AtomicBool) -> Self {
        Self::until(cancel, Instant::now() + MAX_SEARCH)
    }

    pub(crate) fn until(cancel: &'a AtomicBool, until: Instant) -> Self {
        Budget { cancel, until, tries: std::cell::Cell::new(0), spent: std::cell::Cell::new(false) }
    }

    /// Whether the next try may go.
    fn check(&self) -> Result<(), Ended> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Ended::Cancelled);
        }
        let n = self.tries.get();
        self.tries.set(n.wrapping_add(1));
        if n.is_multiple_of(64) && Instant::now() >= self.until {
            self.spent.set(true);
        }
        if self.spent.get() { Err(Ended::Spent) } else { Ok(()) }
    }
}

/// The query as the bar has it.
#[derive(Clone, Debug)]
pub(crate) enum Query {
    /// Nothing typed: no search, no count.
    Empty,
    /// Past [`MAX_QUERY`]: refused, said quietly.
    Long,
    /// Being compiled, off the UI thread, by the search that follows.
    Compiling,
    /// A regular expression that doesn't compile: the bar says so, quietly.
    Bad(SharedString),
    Ok(Arc<Matcher>),
}

impl Query {
    pub(crate) fn matcher(&self) -> Option<&Arc<Matcher>> {
        match self {
            Query::Ok(m) => Some(m),
            _ => None,
        }
    }
}

/// `text` with `opts`, compiled (off the UI thread: [`Query::Compiling`]
/// until it lands).
pub(crate) fn compile(text: &str, opts: Opts) -> Query {
    if text.is_empty() {
        return Query::Empty;
    }
    if text.len() > MAX_QUERY {
        return Query::Long;
    }
    let pattern = if opts.regex { text.to_string() } else { regex::escape(text) };
    let built = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case)
        .multi_line(true)
        .size_limit(1 << 22)
        .dfa_size_limit(1 << 22)
        .build();
    match built {
        Ok(re) => Query::Ok(Arc::new(Matcher { re, word: opts.word, lines: !opts.regex && !text.contains('\n') })),
        Err(e) => Query::Bad(why(&e).into()),
    }
}

/// A compile error in one short line: its last line (`error: unclosed
/// group`), not the caret picture over the pattern.
fn why(e: &regex::Error) -> String {
    let s = e.to_string();
    let line = s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("invalid").trim();
    line.strip_prefix("error: ").unwrap_or(line).to_string()
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The match `s..e` of `text` stands alone: no word character touches it.
fn whole(text: &str, s: usize, e: usize) -> bool {
    !text[..s].chars().next_back().is_some_and(word_char) && !text[e..].chars().next().is_some_and(word_char)
}

/// The next character boundary after `i` (past the end: `len + 1`).
fn next_char(text: &str, i: usize) -> usize {
    text[i..].chars().next().map_or(text.len() + 1, |c| i + c.len_utf8())
}

impl Matcher {
    /// Tests: [`Self::find_outside`], nothing passed over.
    #[cfg(test)]
    pub(crate) fn find_all(&self, text: &str, from: usize, out: &mut Vec<Range<u32>>, room: usize, budget: &Budget) -> Ended {
        self.find_outside(text, from, None, out, room, budget)
    }

    /// Every match in `text` from byte `from` on, pushed to `out` until it
    /// holds `room`. Empty matches are skipped; with whole word, a match a
    /// word character touches is skipped and the search goes on from its
    /// next character. A match inside `skip` is passed over: not counted,
    /// it takes no room (filled means `room` kept). `budget` is checked
    /// before each try.
    fn find_outside(
        &self,
        text: &str,
        from: usize,
        skip: Option<&Range<u32>>,
        out: &mut Vec<Range<u32>>,
        room: usize,
        budget: &Budget,
    ) -> Ended {
        let mut at = from;
        while at <= text.len() {
            if let Err(end) = budget.check() {
                return end;
            }
            let Some(m) = self.re.find_at(text, at) else { break };
            let (s, e) = (m.start(), m.end());
            if s == e {
                at = next_char(text, e);
                continue;
            }
            if self.word && !whole(text, s, e) {
                at = next_char(text, s);
                continue;
            }
            if skip.is_some_and(|k| k.start as usize <= s && e <= k.end as usize) {
                at = e;
                continue;
            }
            out.push(s as u32..e as u32);
            if out.len() >= room {
                return Ended::Filled;
            }
            at = e;
        }
        Ended::Done
    }
}

/// What a string of an entry is, as its row draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    /// A message's, thinking's or note's text (a command's answer: its
    /// command, then its lines).
    Body,
    /// A call's title, as its row shows it.
    Title,
    /// A call's input, whole: drawn at the top of its body while it holds
    /// the current match.
    Input,
    /// A call's output as its body shows it.
    Out,
    /// Line `n` of a call's body drawn line by line (a diff, a read's
    /// numbered lines).
    Line(u16),
    /// A worker's name, task and result on its spawn row.
    Name,
    Task,
    Result,
}

impl Slot {
    /// A match here is only seen with the row's body open.
    pub(crate) fn in_body(self) -> bool {
        matches!(self, Slot::Input | Slot::Out | Slot::Line(_))
    }
}

/// One item's strings, in the order its row draws them.
#[derive(Debug, Default)]
pub(crate) struct Entry {
    pub id: u64,
    pub fields: Vec<(Slot, SharedString)>,
    /// Matches inside this range of this field are not counted: the input
    /// holds the title there, and the title's match is the one shown.
    pub skip: Option<(u8, Range<u32>)>,
}

impl Entry {
    pub(crate) fn bytes(&self) -> usize {
        self.fields.iter().map(|(_, s)| s.len()).sum()
    }

    /// The same strings as `other` (the same allocations): nothing to
    /// search again.
    pub(crate) fn same(&self, other: &Entry) -> bool {
        self.id == other.id
            && self.skip == other.skip
            && self.fields.len() == other.fields.len()
            && self.fields.iter().zip(&other.fields).all(|((a, x), (b, y))| a == b && same_str(x, y))
    }

    pub(crate) fn field(&self, slot: Slot) -> Option<(u8, &SharedString)> {
        self.fields.iter().position(|(s, _)| *s == slot).map(|k| (k as u8, &self.fields[k].1))
    }
}

/// Strings up to this long are kept inline (`SmolStr`): a clone is a copy.
const INLINE: usize = 23;

/// One string, by identity: the same allocation and length; a string kept
/// inline (a copy each clone) by its text, at most [`INLINE`] bytes.
pub(crate) fn same_str(a: &SharedString, b: &SharedString) -> bool {
    a.len() == b.len() && (a.as_ptr() == b.as_ptr() || (a.len() <= INLINE && a.as_str() == b.as_str()))
}

/// A match: field `field` of its entry, bytes `range` of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub field: u8,
    pub range: Range<u32>,
}

/// Where a match is, by identity: what stays put when entries around it
/// change (an item's index moves when the oldest are dropped).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub id: u64,
    pub field: u8,
    pub start: u32,
}

#[allow(clippy::too_many_arguments)]
fn field_hits(
    m: &Matcher,
    e: &Entry,
    k: usize,
    from: usize,
    out: &mut Vec<Hit>,
    room: usize,
    scratch: &mut Vec<Range<u32>>,
    budget: &Budget,
) -> Ended {
    scratch.clear();
    let text = e.fields[k].1.as_str();
    let skip = e.skip.as_ref().filter(|(f, _)| *f as usize == k).map(|(_, r)| r);
    let end = m.find_outside(text, from, skip, scratch, room, budget);
    out.extend(scratch.drain(..).map(|r| Hit { field: k as u8, range: r }));
    end
}

/// Every match in `e`, in its fields' order, at most `room`.
pub(crate) fn search_entry(m: &Matcher, e: &Entry, out: &mut Vec<Hit>, room: usize, budget: &Budget) -> Ended {
    let mut scratch = Vec::new();
    for k in 0..e.fields.len() {
        let left = room.saturating_sub(out.len());
        if left == 0 {
            return Ended::Filled;
        }
        match field_hits(m, e, k, 0, out, left, &mut scratch, budget) {
            Ended::Done => {}
            end => return end,
        }
    }
    Ended::Done
}

/// The line `text` (what `was` grew into, or `was` itself) may be searched
/// again from, its matches before it kept: all of them (the same string),
/// those before `was`'s last line (an append, when no match crosses a line
/// end), or none (`None`: searched whole).
fn kept_before(m: &Matcher, was: &SharedString, text: &SharedString) -> Option<u32> {
    if same_str(was, text) {
        return Some(u32::MAX);
    }
    if m.lines && text.len() >= was.len() && text.as_bytes().starts_with(was.as_bytes()) {
        // The line the old text ended in, from its start: a match that ran
        // to the old end may run on now.
        return Some(was.rfind('\n').map_or(0, |i| i + 1) as u32);
    }
    None
}

/// The matches of `old` (`old_hits`) that are still matches in `new`, its
/// text since: those [`kept_before`] keeps. What a changed entry shows
/// until it is searched again: nothing that may have gone.
pub(crate) fn still_valid(m: &Matcher, old: &Entry, old_hits: &[Hit], new: &Entry) -> Vec<Hit> {
    let mut out = Vec::new();
    if old.skip != new.skip {
        return out;
    }
    for (k, (slot, text)) in new.fields.iter().enumerate() {
        let Some(was) = old.fields.get(k).filter(|(s, _)| s == slot).map(|(_, t)| t) else { continue };
        if let Some(before) = kept_before(m, was, text) {
            out.extend(old_hits.iter().filter(|h| h.field as usize == k && h.range.start < before).cloned());
        }
    }
    out
}

/// [`search_entry`] for `new`, which was `old` with `old_hits`: a field
/// that is the same string keeps its matches; one that grew by an append
/// (a reply streaming in) keeps those before its old last line and is
/// searched from there on, when no match can cross a line end
/// ([`kept_before`]). Returns how it ended, and the bytes it read (the
/// test's measure).
#[allow(clippy::too_many_arguments)]
pub(crate) fn search_again(
    m: &Matcher,
    old: &Entry,
    old_hits: &[Hit],
    new: &Entry,
    out: &mut Vec<Hit>,
    room: usize,
    budget: &Budget,
) -> (Ended, usize) {
    let mut scratch = Vec::new();
    let mut read = 0;
    let same_skip = old.skip == new.skip;
    for (k, (slot, text)) in new.fields.iter().enumerate() {
        let left = room.saturating_sub(out.len());
        if left == 0 {
            return (Ended::Filled, read);
        }
        let was = old.fields.get(k).filter(|(s, _)| s == slot && same_skip).map(|(_, t)| t);
        let from = match was.and_then(|w| kept_before(m, w, text)) {
            Some(before) => {
                let mut kept = old_hits.iter().filter(|h| h.field as usize == k && h.range.start < before);
                out.extend(kept.by_ref().take(left).cloned());
                // Cut by the room: not all of them.
                if kept.next().is_some() {
                    return (Ended::Filled, read);
                }
                if before == u32::MAX {
                    continue;
                }
                before as usize
            }
            None => 0,
        };
        read += text.len() - from;
        let left = room.saturating_sub(out.len());
        if left == 0 {
            return (Ended::Filled, read);
        }
        match field_hits(m, new, k, from, out, left, &mut scratch, budget) {
            Ended::Done => {}
            end => return (end, read),
        }
    }
    (Ended::Done, read)
}

/// An entry's matches: searched; waiting for the search; searched part
/// way, or not searched, the search having stopped there or before (its
/// bound or its time).
#[derive(Clone, Debug)]
pub(crate) enum Found {
    Done(Arc<[Hit]>),
    /// Waiting: `was`, what it was when last searched (its matches then),
    /// the search's baseline; `valid`, those of them it still has
    /// ([`still_valid`]), all it shows and counts meanwhile.
    Pending {
        was: Option<(Arc<Entry>, Arc<[Hit]>)>,
        valid: Arc<[Hit]>,
    },
    /// Searched part way: the search stopped in it, these its matches up
    /// to there. Counted and shown, never taken for all it has (nor for a
    /// baseline to search it again from): searched again, whole, once
    /// there is room.
    Partial(Arc<[Hit]>),
    /// Not searched: the search stopped before it. Never counted as
    /// searched and empty: searched once there is room again.
    Skipped,
}

impl Found {
    pub(crate) fn none() -> Self {
        Found::Done(Arc::from([]))
    }

    /// Waiting, with nothing to show.
    pub(crate) fn waiting() -> Self {
        Found::Pending { was: None, valid: Arc::from([]) }
    }

    /// The matches drawn and counted now.
    pub(crate) fn hits(&self) -> &[Hit] {
        match self {
            Found::Done(h) | Found::Partial(h) => h,
            Found::Pending { valid, .. } => valid,
            Found::Skipped => &[],
        }
    }

    pub(crate) fn pending(&self) -> bool {
        matches!(self, Found::Pending { .. })
    }

    /// Not all of it searched: the search stopped in it, or before it.
    pub(crate) fn short(&self) -> bool {
        matches!(self, Found::Partial(_) | Found::Skipped)
    }
}

/// The matches of a corpus, entry by entry, and the current one.
#[derive(Debug, Default)]
pub(crate) struct Hits {
    pub per: Vec<Found>,
    pub total: usize,
    /// [`MAX_HITS`] reached: the search stopped there (the entry it
    /// stopped in [`Found::Partial`], the rest [`Found::Skipped`]). Kept
    /// until a search of every entry left short ends under the bound: the
    /// count is exact only then.
    pub capped: bool,
    /// [`MAX_SEARCH`] spent: the search stopped there.
    pub spent: bool,
}

impl Hits {
    pub(crate) fn recount(&mut self) {
        self.total = self.per.iter().map(|f| f.hits().len()).sum();
    }

    /// The hit at `(entry, k)` as a mark.
    pub(crate) fn mark(&self, corpus: &[Arc<Entry>], at: (usize, usize)) -> Option<Mark> {
        let h = self.per.get(at.0)?.hits().get(at.1)?;
        Some(Mark { id: corpus.get(at.0)?.id, field: h.field, start: h.range.start })
    }

    /// Where `mark` is: its entry, and its hit there, or (`Err`) the place
    /// a hit at it would take (it went: the text changed under it).
    pub(crate) fn locate(&self, entry: usize, mark: Mark) -> Result<(usize, usize), (usize, usize)> {
        let hits = self.per.get(entry).map_or(&[][..], Found::hits);
        let key = |h: &Hit| (h.field, h.range.start);
        match hits.binary_search_by(|h| key(h).cmp(&(mark.field, mark.start))) {
            Ok(k) => Ok((entry, k)),
            Err(k) => Err((entry, k)),
        }
    }

    /// The first hit at or after `(entry, k)`, going round past the end.
    pub(crate) fn first_from(&self, entry: usize, k: usize) -> Option<(usize, usize)> {
        let n = self.per.len();
        if n == 0 {
            return None;
        }
        if k < self.per.get(entry).map_or(0, |f| f.hits().len()) {
            return Some((entry, k));
        }
        (1..=n).map(|d| (entry + d) % n).find(|&e| !self.per[e].hits().is_empty()).map(|e| (e, 0))
    }

    /// The hit after `at` (or, `back`, before it), going round. `exact`:
    /// `at` is a hit; else it is the place one would take.
    pub(crate) fn step(&self, at: (usize, usize), exact: bool, back: bool) -> Option<(usize, usize)> {
        let n = self.per.len();
        if self.total == 0 || n == 0 {
            return None;
        }
        let (e, k) = at;
        if !back {
            return self.first_from(e, if exact { k + 1 } else { k });
        }
        if k > 0 && k <= self.per.get(e).map_or(0, |f| f.hits().len()) {
            return Some((e, k - 1));
        }
        (1..=n).map(|d| (e + n - d) % n).find(|&e| !self.per[e].hits().is_empty()).map(|e| (e, self.per[e].hits().len() - 1))
    }

    /// The 0-based place of hit `(entry, k)` among all of them.
    pub(crate) fn ordinal(&self, at: (usize, usize)) -> usize {
        self.per[..at.0].iter().map(|f| f.hits().len()).sum::<usize>() + at.1
    }
}

/// The bar's count: `3 of 17`, `? of 17` (no current match), `No
/// results`; `10000+` past the bound (or its time: `37+`, and with none
/// found, `No results · stopped early`). `capped`: the count is a bound
/// (the hits' or the time's); `spent`: the time's.
pub(crate) fn status(query: &Query, total: usize, capped: bool, spent: bool, ordinal: Option<usize>, searching: bool) -> SharedString {
    match query {
        Query::Empty => SharedString::default(),
        Query::Long => "Query too long".into(),
        Query::Compiling => "Searching…".into(),
        Query::Bad(_) => "Invalid regex".into(),
        Query::Ok(_) if total == 0 && searching => "Searching…".into(),
        Query::Ok(_) if total == 0 && spent => "No results · stopped early".into(),
        Query::Ok(_) if total == 0 => "No results".into(),
        Query::Ok(_) => {
            let n = if capped { format!("{total}+") } else { total.to_string() };
            match ordinal {
                Some(i) => format!("{} of {n}", i + 1).into(),
                None => format!("? of {n}").into(),
            }
        }
    }
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
