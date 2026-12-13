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
//! - **Highlighting** (syntect, the two-face set the kit brings): the
//!   language from the extension, then the first line. A version up to
//!   [`HL_MAX`] is prepared off the UI thread ([`prepare`]): its parse
//!   states at most every max(256, lines ÷ [`HL_CHECKPOINTS`]) lines; the
//!   rows on screen ± [`HL_MARGIN`] are then highlighted from the nearest
//!   ([`highlight`]), off the UI thread too. Above [`HL_MAX`], plain.
//! - **Grammars** ([`Grammar`]): parsing compiles a language's regexes
//!   into the set it parses with, and they stay there (measured: 0.4 MiB
//!   for JSON, 16 MiB for Markdown, 42 MiB for TypeScript). Each language
//!   parses with its own copy of the set, held by its preparations and let
//!   go with the last, so what was compiled goes with the views it served.
#![allow(dead_code, unused_variables, unused_imports, unused_mut, reason = "red: P1b's stubs")]

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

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

/// What a version with a NUL byte says instead of its text.
pub(crate) const BINARY: &str = "this text has a NUL byte: binary, not drawn as text";

// ── rows ──────────────────────────────────────────────────────────────

/// Why lines aren't in a version's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GapWhy {
    /// The read's virtualised middle: it sent its head and tail.
    NotSent,
    /// Outside the range the read asked for, or past where it stopped.
    NotRead,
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
        todo!()
    }
}

/// `1,204`.
pub(crate) fn grouped(n: u64) -> String {
    todo!()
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
    /// Its longest line (bytes, its number `N\t` too): `(bytes, k)`.
    widest: (usize, u64),
}

impl Run {
    fn new(text: &str, first: u64, count: u64, bytes: Range<usize>, numbered: bool) -> Self {
        todo!()
    }

    /// Its line `k` (from 0): the bytes after its number, if numbered.
    fn line<'a>(&self, text: &'a str, k: u64) -> &'a str {
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seg {
    Lines(Run),
    Gap(Gap),
}

impl Seg {
    fn rows(&self) -> usize {
        todo!()
    }
}

/// One row as drawn: a line (its number in the file and its text) or a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row<'a> {
    Line { n: u64, text: &'a str },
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
        todo!()
    }

    /// A whole text (a write's payload, a projection, a Raw view): its
    /// lines from 1 (a final newline ends the last; it starts none).
    pub(crate) fn whole(text: &str) -> Self {
        todo!()
    }

    /// A read's spans of `text` (its result), and its gaps: between its
    /// head and tail, before a range, after it to the total if said (else,
    /// if it stopped or was cut, to the end).
    pub(crate) fn read(text: &str, lines: &ReadLines) -> Self {
        todo!()
    }

    /// Rows drawn.
    pub(crate) fn rows(&self) -> usize {
        todo!()
    }

    /// Row `ix` of `text` (the version's own).
    pub(crate) fn row<'a>(&self, text: &'a str, ix: usize) -> Option<Row<'a>> {
        todo!()
    }

    /// The row of its longest line (its bytes), else 0: what sets the
    /// width a view scrolls across.
    pub(crate) fn widest_row(&self) -> usize {
        todo!()
    }

    /// The row line `n` is drawn on, if it is.
    pub(crate) fn row_of_line(&self, n: u64) -> Option<usize> {
        todo!()
    }

    /// Lines in its text (not gaps).
    pub(crate) fn lines(&self) -> u64 {
        todo!()
    }

    /// The widest line number it draws (the gutter's width).
    pub(crate) fn last_number(&self) -> u64 {
        todo!()
    }

    /// Its runs of lines (a preparation keeps states per run).
    pub(crate) fn run_count(&self) -> usize {
        todo!()
    }

    fn runs(&self) -> impl Iterator<Item = &Run> {
        self.segs.iter().filter_map(|s| match s {
            Seg::Lines(r) => Some(r),
            Seg::Gap(_) => None,
        })
    }

    /// What it holds (view state, §9.1): its index, segs and starts.
    pub(crate) fn bytes(&self) -> usize {
        todo!()
    }

    /// At most what a layout of a `len`-byte text holds: an index offset
    /// per [`INDEX_STRIDE`] one-byte lines, and a few segs.
    pub(crate) fn estimate(len: usize) -> usize {
        todo!()
    }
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
    todo!()
}

/// Columns a tab advances to.
const TAB: usize = 4;

/// `line` as drawn, its `tones` (byte ranges of `line`, in order) carried
/// over: tabs to the next stop, controls and bidi marks visible, at most
/// [`LINE_DRAW_MAX`] chars of it, then the count of the rest.
pub(crate) fn styled(line: &str, tones: &[(Range<usize>, Tone)]) -> Drawn {
    todo!()
}

// ── highlighting ──────────────────────────────────────────────────────

/// The two-face syntaxes (with newlines), to find a language by: loaded
/// once (1 MiB), never parsed with (only its first-line patterns compile).
static INDEX: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Each language's set while a preparation holds it ([`Grammar`]).
static GRAMMARS: LazyLock<Mutex<HashMap<String, Weak<SyntaxSet>>>> = LazyLock::new(Default::default);

/// The most a language's grammar compiles into its set as it parses
/// (measured: TypeScript's 42 MiB the most of the languages tried,
/// `a_grammar_is_compiled_once_and_goes_with_its_views`): what a
/// preparation reserves when its language isn't held.
pub(crate) const GRAMMAR_BYTES: usize = 48 << 20;

/// The parse's own scratch beside the states it keeps (measured: 350 KiB
/// at most, Markdown's; `a_preparation_stays_within_its_scratch`).
pub(crate) const PREP_FIXED: usize = 1 << 20;

/// A language to parse with: its own copy of the set (1 MiB, then what
/// parsing compiles into it), shared by every preparation of the language
/// and let go with the last.
#[derive(Clone, Debug)]
pub(crate) struct Grammar {
    set: Arc<SyntaxSet>,
    ix: usize,
}

impl Grammar {
    /// Language `name`'s grammar: the set its preparations hold, else a
    /// new one.
    fn of(name: &str) -> Option<Self> {
        todo!()
    }

    fn syntax(&self) -> &SyntaxReference {
        todo!()
    }
}

/// Whether language `name`'s grammar is held (a preparation of it is).
pub(crate) fn grammar_held(name: &str) -> bool {
    todo!()
}

/// The syntax for `path` (its extension, else its name), else for its
/// first line (a shebang, `<?xml`); `None`: plain text.
pub(crate) fn syntax_for(path: &str, first_line: &str) -> Option<&'static SyntaxReference> {
    todo!()
}

/// A parse's state at the start of a line.
#[derive(Clone, Debug)]
struct State {
    parse: ParseState,
    scopes: ScopeStack,
}

/// A version prepared for highlighting: its syntax, and its parse states
/// every `every` lines of each run (a gap starts the parse over).
#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    grammar: Option<Grammar>,
    every: usize,
    states: Vec<Vec<State>>,
}

/// The measured heap of one parse state (a test pins it,
/// `a_parse_state_is_measured`): what [`Prepared::bytes`] charges each.
pub(crate) const STATE_BYTES: usize = 2048;

impl Prepared {
    /// Its language's name, if it has one.
    pub(crate) fn language(&self) -> Option<&str> {
        todo!()
    }

    /// Parse states kept.
    pub(crate) fn states(&self) -> usize {
        todo!()
    }

    /// What it holds (view state, §9.1).
    pub(crate) fn bytes(&self) -> usize {
        todo!()
    }

    /// What preparing `lines` lines in `runs` runs holds at most: a state
    /// every [`every`] lines of each run, its first line's too (reached
    /// when each run is a state's distance and a line long).
    pub(crate) fn estimate(lines: u64, runs: usize) -> usize {
        todo!()
    }
}

/// The work a [`prepare`] of `lines` lines in `runs` runs reserves: what
/// it keeps and the parse's scratch beside it, and (`compile`) what its
/// language's grammar compiles if it isn't held.
pub(crate) fn prepare_scratch(lines: u64, runs: usize, compile: bool) -> usize {
    todo!()
}

/// The work a [`highlight`] of `rows` rows reserves: its tones (a run of
/// at most every char drawn, [`LINE_DRAW_MAX`] a row) and the parse's
/// scratch.
pub(crate) fn tones_scratch(rows: usize) -> usize {
    todo!()
}

/// The distance between two parse states for `lines` lines.
fn every(lines: u64) -> usize {
    todo!()
}

/// The language `text` (laid out as `layout`, named `path`) is
/// highlighted in: by its path, else its first line; none above
/// [`HL_MAX`] or binary.
pub(crate) fn language(path: &str, text: &str, layout: &Layout) -> Option<&'static SyntaxReference> {
    todo!()
}

/// Prepare `text` (laid out as `layout`, named `path`) for highlighting:
/// its syntax and its parse states. Off the UI thread; `stop` is asked
/// between lines (a version no longer wanted). Above [`HL_MAX`], or a
/// language not known: no syntax, plain.
pub(crate) fn prepare(path: &str, text: &str, layout: &Layout, stop: &dyn Fn() -> bool) -> Prepared {
    todo!()
}

/// One line through the parse: each run of it, with the scopes over it.
fn step(s: &mut State, line: &str, set: &SyntaxSet, mut each: impl FnMut(Range<usize>, &ScopeStack)) {
    todo!()
}

/// A scope's tone, or `None`: an enclosing scope decides.
fn tone_of(scope: Scope) -> Option<Tone> {
    todo!()
}

/// The innermost scope's tone that says one.
fn tone(scopes: &ScopeStack) -> Tone {
    todo!()
}

/// The tones of `rows` of `text` (laid out as `layout`), from `p`'s
/// nearest parse state: each row's runs (byte ranges of its line as
/// [`Layout::row`] gives it), empty for a gap or a plain version.
pub(crate) fn highlight(p: &Prepared, layout: &Layout, text: &str, rows: Range<usize>) -> Vec<Vec<(Range<usize>, Tone)>> {
    todo!()
}

/// The rows to highlight around `shown` (the rows on screen) in `rows`.
pub(crate) fn margin(shown: Range<usize>, rows: usize) -> Range<usize> {
    todo!()
}

#[cfg(test)]
#[path = "filetext_tests.rs"]
mod tests;
