//! Files on the wire (synaps-desk open files, DESIGN §3, §9): what file
//! tools sent, kept within one ledger per window, and what each version of
//! a file is. No GPUI, no file is read here: everything is what the wire
//! carried, captured by [`synaps_client::transcript::capture`] the way a
//! row's images are.
//!
//! - **The ledger** ([`SourceStore`]): every retained file source in
//!   [`FILE_SOURCE_BYTES`], orphans within [`FILE_KEEP_BYTES`] inside it,
//!   each payload at most [`FILE_PAYLOAD_MAX`]. A payload is admitted by its
//!   length before a byte of it is copied, and evicted in one order
//!   ([`SourceStore::victim`]); never what is on screen.
//! - **Identity**: a [`Lineage`] (endpoint, session, history generation), a
//!   [`PathKey`] (the raw spelling, with the session's cwd; when unsure,
//!   two keys stay apart), call keys from the fold.
//! - **Versions** ([`Files::view`]): a path's sightings walked step by
//!   step, each outcome applied as §3.5 says, two changes in one step
//!   ordered only by what was heard live.
//! - **Honest lines** ([`caption`], [`stale_line`], [`attempt_line`]):
//!   none says "current" or "on disk". A hook can rewrite an input or a
//!   result; what the CLI wrote is not proof of what ran.
#![allow(unused_variables, unused_imports, unused_mut, reason = "red: P1a's stubs")]
#![cfg_attr(test, allow(dead_code, reason = "red: P1a's stubs"))]

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use chrono::DateTime;
use serde_json::Value;
use synaps_client::protocol::{Attached, LlmEvent, SessionEvent, StreamEvent};
use synaps_client::transcript::ToolOutcome;
use synaps_client::transcript::capture::{
    self, Admission, Admit, FileEvent, FileFold, FileOp, Input, Payload, Provenance as Prov, Refused,
};
use synaps_client::transcript::reads::{ReadLines, ReadView};

use crate::shell;

// ── the ledger's contracts ────────────────────────────────────────────

/// Per window: every retained file source (rows' payloads, open tabs',
/// orphans, projections, what a job borrowed until it lets go). Measured
/// in P1a: see `wirefiles_tests.rs` `the_ledger_holds_its_caps`.
pub(crate) const FILE_SOURCE_BYTES: usize = 32 << 20;
/// Orphans (sources whose rows went, kept for files opened this run)
/// within [`FILE_SOURCE_BYTES`], not beside it. Mirrors `images::KEEP_BYTES`.
pub(crate) const FILE_KEEP_BYTES: usize = 16 << 20;
/// Per text payload, checked before copying: over it, an excerpt (a read's
/// text, a write's content) or nothing (edits, ops, projections).
pub(crate) const FILE_PAYLOAD_MAX: usize = 8 << 20;
/// Path keys one lineage's index holds; past it, it forgets them all and
/// learns again (`images::NOTES_MAX` style).
pub(crate) const PATHS_MAX: usize = 4096;

/// A read's text is lines (§3.4): a caption's tooltip says so.
pub(crate) const LINES_NOT_BYTES: &str = "A read sends lines, not bytes: CRLF line endings and a missing final newline don't show.";
/// A path named only by `ls`, `grep`, a command or prose.
pub(crate) const NOT_ON_WIRE: &str = "not on the wire: the agent hasn't read or written this file in this session";
/// A source this desk let go of (the image viewer's wording).
pub(crate) const EVICTED: &str = "no longer kept by this desk: open it again from its row";
/// A stub whose read is gone, a read a rollover dropped.
pub(crate) const NOT_KEPT_HISTORY: &str = "no longer in the session's history and not kept by this desk";
/// A read the strict parser didn't recognize (its raw text stays).
pub(crate) const UNRECOGNIZED: &str = "not a recognized file-line result";

// ── identity ──────────────────────────────────────────────────────────

/// A session's history as one generation: `history_gen` moves when the
/// history is replaced (clear, resume, compaction), never on an append.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Lineage {
    pub(crate) endpoint: Arc<str>,
    pub(crate) session: Arc<str>,
    pub(crate) history_gen: u64,
}

impl Lineage {
    fn session_key(&self) -> (Arc<str>, Arc<str>) {
        todo!("red: P1a")
    }
}

/// A path as the daemon spelled it, with the session's cwd: its match key.
/// Matching removes only `.` components and repeated separators; `..`
/// stays (a symlinked folder makes `a/../b` another file), `~` is opaque,
/// case is kept. The grammar is the cwd's: POSIX if it starts with `/`,
/// Windows if with a drive or `\\`. When unsure, keys stay apart.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct PathKey(Arc<str>);

impl PathKey {
    pub(crate) fn new(cwd: &str, raw: &str) -> Self {
        todo!("red: P1a")
    }

    pub(crate) fn as_str(&self) -> &str {
        todo!("red: P1a")
    }
}

/// `C:` and the like at its start.
fn drive(s: &str) -> bool {
    todo!("red: P1a")
}

/// POSIX: absolute, or joined to an absolute cwd; `~…` its own.
fn posix_key(cwd: &str, raw: &str) -> Option<String> {
    todo!("red: P1a")
}

/// Windows: `\` and `/` both separate; a drive's absolute path or a UNC
/// one, or a relative path joined to such a cwd. A drive-relative `C:x`,
/// a rooted `\x` and a verbatim `\\?\` path are unsure.
fn win_key(cwd: &str, raw: &str) -> Option<String> {
    todo!("red: P1a")
}

// ── the ledger ────────────────────────────────────────────────────────

/// A retained source's handle: never reused, so a late holder of one the
/// ledger let go of gets nothing back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SourceId(u64);

/// A retained source: its text (an edit's two strings are two parts) and
/// who holds it, by class.
#[derive(Debug)]
struct Source {
    parts: Box<[Arc<str>]>,
    bytes: usize,
    owner: Lineage,
    /// A row holds it (a call's payload in a live or cached session).
    rows: bool,
    /// Open tabs, and those of them on screen.
    tabs: u32,
    shown: u32,
    /// Jobs that borrowed it: charged until they let go.
    jobs: u32,
    /// Opened this run: kept as an orphan when its rows go.
    opened: bool,
    /// When it was held (oldest first).
    age: u64,
}

impl Source {
    /// Its eviction class, lowest first; `None`: never evicted (on screen,
    /// borrowed, or a row's payload open in a tab).
    fn class(&self, shown_sessions: &HashSet<(Arc<str>, Arc<str>)>) -> Option<u8> {
        todo!("red: P1a")
    }
}

/// One window's retained file sources: admission before copying, one
/// eviction order, refusals said on the row (DESIGN §9.1).
#[derive(Debug)]
pub(crate) struct SourceStore {
    sources: HashMap<SourceId, Source>,
    /// Bytes held, and admitted but not yet held.
    held: usize,
    reserved: usize,
    next: u64,
    /// Sessions shown in a pane: their rows are live, others' cached.
    shown_sessions: HashSet<(Arc<str>, Arc<str>)>,
    /// The most ever held and reserved at once.
    peak: usize,
    budget: usize,
    keep: usize,
    payload_max: usize,
}

impl Default for SourceStore {
    fn default() -> Self {
        todo!("red: P1a")
    }
}

impl SourceStore {
    /// A ledger with these caps (the constants in a window; smaller in tests).
    pub(crate) fn with_caps(budget: usize, keep: usize, payload_max: usize) -> Self {
        todo!("red: P1a")
    }

    /// Bytes held (reservations included).
    pub(crate) fn used(&self) -> usize {
        todo!("red: P1a")
    }

    pub(crate) fn peak(&self) -> usize {
        todo!("red: P1a")
    }

    /// Bytes held by orphans (sources no row holds).
    pub(crate) fn orphans(&self) -> usize {
        todo!("red: P1a")
    }

    /// A source's text, while it is kept.
    pub(crate) fn get(&self, id: SourceId) -> Option<&[Arc<str>]> {
        todo!("red: P1a")
    }

    pub(crate) fn contains(&self, id: SourceId) -> bool {
        todo!("red: P1a")
    }

    /// A session is shown in a pane (its rows are live), or no longer.
    pub(crate) fn set_shown(&mut self, endpoint: &Arc<str>, session: &Arc<str>, on: bool) {
        todo!("red: P1a")
    }

    /// What may be kept of `len` bytes of `what`, decided before anything
    /// is copied; what it allows is reserved at once. Room is made by
    /// eviction only when eviction can make it all: a refusal evicts
    /// nothing.
    pub(crate) fn admit(&mut self, len: usize, what: Prov) -> Admission {
        todo!("red: P1a")
    }

    /// Room for `need` more bytes, evicting in order if that makes it.
    fn room(&mut self, need: usize) -> bool {
        todo!("red: P1a")
    }

    /// The next source to let go of among those `among` allows: orphans
    /// not open; orphans open in background tabs; cached sessions' row
    /// payloads not open; the shown sessions' not open. Oldest first in
    /// each. Never what is on screen or borrowed.
    fn victim(&self, among: impl Fn(&Source) -> bool) -> Option<SourceId> {
        todo!("red: P1a")
    }

    fn evict(&mut self, id: SourceId) {
        todo!("red: P1a")
    }

    /// A row's payload, admitted: held from now on, its reservation spent.
    pub(crate) fn hold(&mut self, parts: Vec<Arc<str>>, owner: &Lineage) -> SourceId {
        todo!("red: P1a")
    }

    /// A batch is folded: what was admitted and never held (an excerpt
    /// shorter than allowed, a payload dropped) is let go.
    pub(crate) fn settle(&mut self) {
        todo!("red: P1a")
    }

    /// Its row let go of it: kept as an orphan if a tab has it or it was
    /// opened this run, within [`FILE_KEEP_BYTES`]; else gone.
    pub(crate) fn drop_row(&mut self, id: SourceId) {
        todo!("red: P1a")
    }

    /// Every row of `owner`'s lineage let go (closed, replaced).
    pub(crate) fn drop_rows(&mut self, owner: &Lineage) {
        todo!("red: P1a")
    }

    /// Orphans within [`FILE_KEEP_BYTES`]: the evictable ones go, in order.
    fn trim_orphans(&mut self) {
        todo!("red: P1a")
    }

    /// A tab opened it (on screen or not).
    pub(crate) fn open(&mut self, id: SourceId, shown: bool) -> bool {
        todo!("red: P1a")
    }

    /// A tab of it came on screen or went off.
    pub(crate) fn show(&mut self, id: SourceId, on: bool) {
        todo!("red: P1a")
    }

    /// A tab of it closed (`shown`: it was on screen).
    pub(crate) fn close(&mut self, id: SourceId, shown: bool) {
        todo!("red: P1a")
    }

    /// A job borrows its text: charged until [`SourceStore::give_back`].
    pub(crate) fn borrow(&mut self, id: SourceId) -> Option<Box<[Arc<str>]>> {
        todo!("red: P1a")
    }

    /// A job let go of it. A late one changes nothing it can't find.
    pub(crate) fn give_back(&mut self, id: SourceId) {
        todo!("red: P1a")
    }
}

/// A lineage's payloads admitted by the window's ledger.
struct Admitter<'a>(&'a mut SourceStore);

impl Admit for Admitter<'_> {
    fn admit(&mut self, len: usize, what: Prov) -> Admission {
        todo!("red: P1a")
    }
}

// ── one lineage's calls ───────────────────────────────────────────────

/// What a call holds of a payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    None,
    Kept(SourceId),
    /// Its first bytes, of `len`.
    Excerpt(SourceId, usize),
    /// Not kept: `len` bytes, and why.
    Refused(Refused, usize),
}

impl Held {
    fn of(p: Payload, store: &mut SourceStore, owner: &Lineage) -> Self {
        todo!("red: P1a")
    }

    fn id(self) -> Option<SourceId> {
        todo!("red: P1a")
    }
}

/// What a call does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    File(FileOp),
    /// `bash` or `powershell`.
    Shell(&'static str),
}

/// A call's result, as far as it came.
#[derive(Clone, Debug)]
struct Res {
    outcome: ToolOutcome,
    ran: bool,
    /// The live preview's: an outcome, no content.
    live: bool,
    /// A read's: what it shows, and its text.
    view: Option<ReadView>,
    text: Held,
    said: Option<Arc<str>>,
    binary: bool,
    at: Option<Arc<str>>,
}

/// One file or shell call.
#[derive(Clone, Debug)]
struct Call {
    op: Op,
    paths: Vec<PathKey>,
    /// Shell: the verb each path's touch had, by `paths`' index.
    verbs: Vec<&'static str>,
    input: Held,
    step: u64,
    place: u32,
    at: Option<Arc<str>>,
    res: Option<Res>,
    /// Its tool_use id (the stub names it), as the history spelled it.
    id: Arc<str>,
}

/// What was heard live of a call: when it started, when its result came
/// (the fold's arrival numbers).
#[derive(Clone, Copy, Debug, Default)]
struct Evidence {
    started: Option<u64>,
    result: Option<u64>,
}

/// One lineage's file calls, indexed by path.
#[derive(Debug)]
pub(crate) struct Files {
    lineage: Lineage,
    cwd: Arc<str>,
    fold: FileFold,
    calls: HashMap<Arc<str>, Call>,
    paths: HashMap<PathKey, Vec<Arc<str>>>,
    heard: HashMap<Arc<str>, Evidence>,
    /// Projections made: (base, edit call) → the projection.
    projections: HashMap<(SourceId, Arc<str>), Held>,
    /// Times the index forgot every path ([`PATHS_MAX`]).
    forgot: u32,
}

impl Files {
    pub(crate) fn new(lineage: Lineage, cwd: &str) -> Self {
        todo!("red: P1a")
    }

    /// History messages appended, one at a time: what one admitted is
    /// held (and so evictable) before the next is asked for.
    pub(crate) fn history(&mut self, messages: &[Value], store: &mut SourceStore) {
        todo!("red: P1a")
    }

    /// A live event (`ts`: its envelope's).
    pub(crate) fn event(&mut self, ev: &SessionEvent, ts: &str, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    fn llm(&mut self, ev: &LlmEvent, ts: &str, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    /// An attach: its history, then its replay of the turn in flight.
    pub(crate) fn attach(&mut self, a: &Attached, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    /// Path keys held.
    pub(crate) fn path_count(&self) -> usize {
        todo!("red: P1a")
    }

    /// Calls held (each consumed once).
    pub(crate) fn call_count(&self) -> usize {
        todo!("red: P1a")
    }

    /// A call's input as held (P1c's Changes shows it, or says it isn't kept).
    pub(crate) fn input(&self, call: &str) -> Option<Held> {
        todo!("red: P1a")
    }

    fn take(&mut self, e: FileEvent<'_>, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    fn insert(&mut self, key: Arc<str>, call: Call, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    /// Past [`PATHS_MAX`]: every path, and the calls' payloads, let go.
    fn forget(&mut self, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    fn remove(&mut self, key: &str, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    /// Its rows let go of everything (closed, replaced).
    pub(crate) fn close(self, store: &mut SourceStore) {
        todo!("red: P1a")
    }
}

fn release(c: &Call, store: &mut SourceStore) {
    todo!("red: P1a")
}

// ── versions ──────────────────────────────────────────────────────────

/// Where a version's text came from (§3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    ReadSnapshot,
    WritePayload,
    EditProjection,
}

/// How much of that source it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Completeness {
    /// Every line (a read) or byte (a write, a projection) of its source.
    Complete,
    /// Some lines: a range, a head and a tail, a cut.
    Partial,
    /// Cut by this desk's own cap ([`FILE_PAYLOAD_MAX`]).
    Excerpt,
}

/// What changed a path after a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Cause {
    Write,
    Edit,
    MultiEdit,
    /// A shell command's touch: the tool, and how ([`shell::Touch`]'s verb).
    Shell(&'static str, &'static str),
}

/// Why a version is no longer the latest.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Stale {
    /// Changed after it by `by` at `at`.
    Changed { by: Cause, at: Option<Arc<str>> },
    /// An edit whose `old_string` isn't once in the version shown.
    Mismatch { at: Option<Arc<str>> },
    /// `changes` changes in one step, their order unproved.
    Order { changes: usize },
    /// A `multi_edit` failed: it may have changed it first.
    Failed { at: Option<Arc<str>> },
    /// A cancelled or unclassified change: it may or may not have landed.
    Unsure { by: Cause, at: Option<Arc<str>> },
    /// Another session on the same endpoint changed the path.
    Elsewhere { at: Arc<str> },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Status {
    /// Nothing later on the wire touched this path in this lineage.
    Latest,
    Stale(Stale),
}

/// Where a version's text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    Kept(SourceId),
    /// An empty file: nothing to keep.
    Empty,
    /// A stub whose read is gone (not in this lineage, or not lines).
    Lost,
    /// Refused by the ledger (`len` bytes).
    NotKept(Refused, usize),
    /// Let go of by the ledger, or a stub whose read is gone.
    Gone,
}

/// One version of a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) kind: Kind,
    pub(crate) completeness: Completeness,
    pub(crate) status: Status,
    /// The calls it came from: a write's or a read's, then each edit.
    pub(crate) chain: Vec<Arc<str>>,
    pub(crate) at: Option<Arc<str>>,
    pub(crate) content: Content,
    /// A read's lines: spans, total, gap.
    pub(crate) lines: Option<ReadLines>,
    /// Its length, kept or not (bytes; a read's whole text).
    pub(crate) len: usize,
    /// A dedupe stub confirmed it at this time (as that read showed it).
    pub(crate) confirmed: Option<Arc<str>>,
    /// It can seed a replay (a complete write or projection, kept).
    pub(crate) seeds: bool,
}

impl Version {
    /// Its id: kind, chain, spans, completeness, status and content. Any
    /// change is another version, even with the same bytes.
    pub(crate) fn id(&self, store: &SourceStore) -> u64 {
        todo!("red: P1a")
    }

    fn latest(&self) -> bool {
        todo!("red: P1a")
    }
}

/// A call on a path that made no version: what the row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Attempt {
    /// The read failed: its first line.
    ReadFailed(Arc<str>),
    /// A read of a file that isn't text.
    Binary,
    /// Not recognized: the raw text, if kept.
    Unrecognized(Held),
    /// A range with no lines.
    NoLines,
    /// A stub after a rollover dropped what it named.
    Dropped,
    /// Refused or failed before it ran: nothing changed.
    NotRun,
    /// A built-in write or edit failed: its target wasn't replaced.
    Unchanged,
}

/// A path's versions, oldest first, and the attempts that made none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileView {
    pub(crate) versions: Vec<Version>,
    pub(crate) attempts: Vec<(Arc<str>, Attempt)>,
}

impl FileView {
    /// The version a file opens at.
    pub(crate) fn newest(&self) -> Option<&Version> {
        todo!("red: P1a")
    }
}

/// One touch of a path in a step, classified.
#[derive(Clone, Debug)]
enum Touch {
    Read(Arc<str>),
    Change(Arc<str>, Effect),
    Attempt(Arc<str>, Attempt),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Write,
    Edit,
    MultiEdit,
    MultiEditFailed,
    Unsure(Cause),
    Shell(&'static str, &'static str),
}

impl Files {
    /// `key`'s versions in this lineage.
    pub(crate) fn view_key(&mut self, key: &PathKey, store: &mut SourceStore) -> FileView {
        todo!("red: P1a")
    }

    /// One call's touch of `key`; `None`: in flight, or not this viewer's.
    fn touch(&self, k: &Arc<str>, key: &PathKey) -> Option<Touch> {
        todo!("red: P1a")
    }

    /// One step's touches of a path.
    fn step(&mut self, touches: Vec<Touch>, out: &mut FileView, base: &mut Option<usize>, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    fn apply(&mut self, t: Touch, out: &mut FileView, base: &mut Option<usize>, store: &mut SourceStore) {
        todo!("red: P1a")
    }

    /// A read's version: its lines, or a stub's target's, confirmed.
    fn read_version(&self, k: &Arc<str>, out: &FileView, store: &SourceStore) -> Option<Version> {
        todo!("red: P1a")
    }

    /// A write's version: its content, complete unless excerpted.
    fn write_version(&self, k: &Arc<str>, store: &SourceStore) -> Version {
        todo!("red: P1a")
    }

    /// An edit on a seed (the walk's `base`: a latest, complete write or
    /// projection, kept; anything stale clears it): `Some(Ok)` its
    /// projection (kept or refused), `Some(Err)` its `old_string` isn't once
    /// in it, `None`: no replay (the seed or the edit's strings let go of).
    fn project(&mut self, seed: &Version, edit: &Arc<str>, store: &mut SourceStore) -> Option<Result<Version, ()>> {
        todo!("red: P1a")
    }
}

/// A kept source's bytes.
fn bytes(store: &SourceStore, id: SourceId) -> usize {
    todo!("red: P1a")
}

/// Every latest version stale for `why` (the first reason stays): none
/// seeds a replay again.
fn stale_all(out: &mut FileView, why: &Stale) {
    todo!("red: P1a")
}

/// The order of these touches, proved by what was heard: X before Y when
/// X's result came before Y started. A lane's leader gets no start, so it
/// can only come first; every consecutive pair must be proved.
fn proved(touches: &[(Arc<str>, Evidence)]) -> Option<Vec<usize>> {
    todo!("red: P1a")
}

// ── a window's files ──────────────────────────────────────────────────

/// One window's files: its ledger and each attached session's index.
#[derive(Debug, Default)]
pub(crate) struct Wire {
    pub(crate) store: SourceStore,
    files: HashMap<(Arc<str>, Arc<str>), Files>,
}

/// A tab's hold on a version: the lineage it came from, the path, the
/// calls it came from (its identity, whatever its status) and its source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pin {
    pub(crate) lineage: Lineage,
    pub(crate) key: PathKey,
    pub(crate) chain: Vec<Arc<str>>,
    pub(crate) source: Option<SourceId>,
    pub(crate) shown: bool,
}

/// What a pinned version is now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PinState {
    Latest,
    Stale(Stale),
    /// Its lineage was replaced (clear, resume, compaction).
    Replaced,
    /// Its session closed.
    Closed,
    /// Its text was let go of, or its version is no longer in the history.
    Gone,
}

impl Wire {
    /// A session's index, made for `lineage` (a new generation replaces it).
    pub(crate) fn files(&mut self, lineage: &Lineage, cwd: &str) -> &mut Files {
        todo!("red: P1a")
    }

    pub(crate) fn history(&mut self, lineage: &Lineage, cwd: &str, messages: &[Value]) {
        todo!("red: P1a")
    }

    pub(crate) fn event(&mut self, lineage: &Lineage, cwd: &str, ev: &SessionEvent, ts: &str) {
        todo!("red: P1a")
    }

    /// An attach: its snapshot is the whole history, so a re-attach (a
    /// reload) folds it anew, never on top of what was folded.
    pub(crate) fn attach(&mut self, lineage: &Lineage, a: &Attached) {
        todo!("red: P1a")
    }

    /// A session closed: its rows let go.
    pub(crate) fn closed(&mut self, endpoint: &Arc<str>, session: &Arc<str>) {
        todo!("red: P1a")
    }

    /// A path's versions in a session (`raw` as spelled there), other
    /// sessions' changes on the same endpoint marking its latest ones stale.
    pub(crate) fn view(&mut self, lineage: &Lineage, raw: &str) -> FileView {
        todo!("red: P1a")
    }

    fn view_key(&mut self, lineage: &Lineage, key: &PathKey) -> FileView {
        todo!("red: P1a")
    }

    /// Times other sessions on `lineage`'s endpoint changed `key`: what
    /// would make a version stale there (a change, as [`Files::touch`]).
    fn elsewhere(&self, lineage: &Lineage, key: &PathKey) -> Vec<Arc<str>> {
        todo!("red: P1a")
    }

    /// A tab opens a path at its newest version.
    pub(crate) fn open(&mut self, lineage: &Lineage, raw: &str, shown: bool) -> Option<Pin> {
        todo!("red: P1a")
    }

    pub(crate) fn close_tab(&mut self, pin: &Pin) {
        todo!("red: P1a")
    }

    /// What a tab's version is now: no current-state claim once its
    /// lineage is replaced or closed, or its text let go of.
    pub(crate) fn pin_state(&mut self, pin: &Pin) -> PinState {
        todo!("red: P1a")
    }
}

/// Whether RFC 3339 time `a` is after `b` (unreadable: no).
fn later(a: &str, b: &str) -> bool {
    todo!("red: P1a")
}

// ── honest lines ──────────────────────────────────────────────────────

/// A time as a line shows it (`14:02`): the caller's clock (local, in the desk).
pub(crate) type Clock<'a> = &'a dyn Fn(&str) -> Option<String>;

fn hhmm(at: Option<&Arc<str>>, clock: Clock<'_>) -> Option<String> {
    todo!("red: P1a")
}

/// `1,204`.
fn grouped(n: u64) -> String {
    todo!("red: P1a")
}

/// `8 MiB`, `812 KiB`, `512 B`.
pub(crate) fn size(n: usize) -> String {
    todo!("red: P1a")
}

/// The spans a read showed: `1–500`, `1–120, 481–1,204`.
fn spans(l: &ReadLines) -> String {
    todo!("red: P1a")
}

/// A version's caption (§3.4): what it is, never "current" or "on disk".
pub(crate) fn caption(v: &Version, clock: Clock<'_>) -> String {
    todo!("red: P1a")
}

/// A stale version's line (§3.6), `None` when it is the latest.
pub(crate) fn stale_line(v: &Version, clock: Clock<'_>) -> Option<String> {
    todo!("red: P1a")
}

fn cause_words(c: Cause) -> String {
    todo!("red: P1a")
}

/// What a version can't show (§3.6): its gap, its range, its text not kept.
pub(crate) fn content_line(v: &Version) -> Option<String> {
    todo!("red: P1a")
}

/// An attempt's line (§3.6); `path` for a PDF's added sentence.
pub(crate) fn attempt_line(a: &Attempt, path: &str) -> Option<String> {
    todo!("red: P1a")
}

#[cfg(test)]
#[path = "wirefiles_tests.rs"]
mod tests;
