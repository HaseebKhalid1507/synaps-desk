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
//! - **Versions** ([`Wire::view`]): a path's sightings walked step by
//!   step, each outcome applied as §3.5 says, two changes in one step
//!   ordered only by what was heard live, another session's changes placed
//!   where their stamps allow (never a replay through one).
//! - **Honest lines** ([`caption`], [`stale_line`], [`attempt_line`]):
//!   none says "current" or "on disk". A hook can rewrite an input or a
//!   result; what the CLI wrote is not proof of what ran.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use chrono::DateTime;
use serde_json::Value;
use synaps_client::history::PrefixProof;
use synaps_client::protocol::{Attached, DaemonLife, LlmEvent, SessionEvent, StreamEvent};
use synaps_client::retained::Outcome as Ended;
use synaps_client::retained::receipts::{self, At, Decision, Form, LineageId, Pos, tool_results};
use synaps_client::retained::text::ResultText;
use synaps_client::retained::{CALL_ID_MAX, ENTRY_COST, OUTPUT_BYTES, OUTPUTS_MAX};
use synaps_client::transcript::PREVIEW_MAX;
use synaps_client::transcript::ToolOutcome;
use synaps_client::transcript::capture::{
    self, Admission, Admit, DocCapture, FileEvent, FileFold, FileOp, Input, Payload, Provenance as Prov, Refused,
};
use synaps_client::transcript::docs::{self, DocChip, DocKey, DocKind, Read};
use synaps_client::transcript::framing::{Framing, Lane};
use synaps_client::transcript::reads::{ReadLines, ReadView};

use crate::diff::{self, Hunk};
use crate::shell;
use crate::viewcache::FileJob;
use crate::work::{Guard, Job, Work};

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
/// Documents one lineage's index holds at most (P2b: attachments, tool
/// results' documents; what each is, a text document's text in the
/// ledger). Past it, the oldest goes (its chip then opens to [`EVICTED`]).
pub(crate) const DOCS_MAX: usize = 1024;
/// Documents' inputs (their sources, taken from their events) queued or
/// running at once in a window, across its sessions (R187-06): one
/// lineage's [`DOCS_MAX`]. Their bytes are the work budget's
/// ([`crate::work::FILE_WORK_BYTES`]); past either, a document isn't
/// taken and says no room.
pub(crate) const DOC_JOBS_MAX: usize = DOCS_MAX;
/// Every wire PDF's base64 a window holds (`p3b-source.md` §2), its pinned
/// ones included, inside [`FILE_SOURCE_BYTES`]: a ceiling, not a
/// reservation. A PDF's admission evicts only PDFs.
pub(crate) const PDF_SOURCE_BYTES: usize = 16 << 20;
/// Charged beside a PDF's capacity: its `Arc`'s header, its record, its keys.
pub(crate) const PDF_ENTRY_COST: usize = 1 << 10;
/// The most a wire PDF may be, decoded (DESIGN §9.2 `PDF_DOC_MAX` on the
/// wire): checked on its chip's length before anything of it is taken.
pub(crate) const PDF_WIRE_MAX: usize = 10 << 20;
/// Messages' texts one lineage keeps for tabs ([`Wire::keep_text`]: a
/// plain-text row's Open in viewer) at most: past it, the one kept
/// longest goes (its tab then says it's no longer kept). Their bytes are
/// the ledger's, as a document's text's.
pub(crate) const TEXTS_MAX: usize = 64;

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

// A retained output's tab, its words (`retained-output.md` §6): only what's
// known, never "complete" or "full output".
/// Refused by the ledger: no room.
pub(crate) const OUTPUT_REFUSED: &str = "not kept: no room among retained outputs";
/// Evicted (never "open it again from its row": that captures nothing).
pub(crate) const OUTPUT_EVICTED: &str = "no longer kept by this desk";
/// First seen in a rebasing replace (T11).
pub(crate) const OUTPUT_REBASED: &str = "not kept: it came with a rewritten history";
/// A read's result that isn't a snapshot (§2: a read's Open is the file's).
pub(crate) const OUTPUT_READ: &str = "not available here: a read's result opens as a file, and this one couldn't be read as one";
/// No receipt says more: behind the frontier or a fence, declined, or
/// never seen eligible. Nothing more is claimed.
pub(crate) const OUTPUT_NOT_KEPT: &str = "not kept by this desk";
/// History chosen, Live refused (T4).
pub(crate) const OUTPUT_UPGRADE_REFUSED: &str = "the live representation wasn't kept: no room";
/// Two different results for one call (T2).
pub(crate) const OUTPUT_CONFLICT: &str = "the daemon sent two different results for this call; showing the first";
/// A Live output's source, its tooltip: what "as the daemon reported it"
/// can't show.
pub(crate) const LIVE_TIP: &str = "after any hook; a cut a tool or a hook made without saying so wouldn't show";
/// History shown, its call heard start live and no live result came
/// (T8): never "lost to a lag".
pub(crate) const LIVE_UNAVAILABLE: &str = "live result unavailable; showing the model's copy";
/// T8, its call open when the daemon dropped events ([`Heard::Gap`]).
pub(crate) const LIVE_GAP: &str = "a connection gap was observed";
/// History shown after a Live short enough for its row (T3, T6).
pub(crate) const LIVE_SHORT: &str = "the live result was short enough for its row";
/// A cancel's, with the output it had until then.
pub(crate) const CANCELLED_OUTPUT: &str = "cancelled · its output until then";
/// The card's Outcome when its text's ends held none of the markers it's
/// read for: `ToolOutcome::Ok`, the bounded classifier's default for an
/// unrecognized marker. Not proof of a successful exit: a marker it can't
/// read (a notice longer than its tail, a tool's or a hook's own words)
/// reads the same, so it says only what wasn't found.
pub(crate) const OUTCOME_UNRECOGNIZED: &str = "no failure, denial, cancel or output-limit stop recognized";

/// Calls heard live whose History hasn't come, tracked for what its card
/// says of its live result (§5, §6: T3, T8), window-wide. Each is its
/// lineage, its id (no longer than `CALL_ID_MAX`: a longer one is never
/// retained) and what was heard, so the table holds at most 64 × (32 B +
/// 128 B + an `Arc`'s 16) ≈ 11 KiB. Past it, the oldest goes: its History
/// says nothing of its live result: the cap drops a Live result line,
/// never adds one. Measured:
/// `the_heard_table_is_bounded`.
pub(crate) const HEARD_CALLS_MAX: usize = 64;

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
        (self.endpoint.clone(), self.session.clone())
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
        // Unsure: the raw spelling, apart from every normalized key.
        PathKey(spelled(cwd, raw).map_or_else(|| format!("?{raw}"), |s| s.key()).into())
    }

    /// Whether `raw` (in `cwd`) is this key, read in place: nothing
    /// allocated, however many its parts (a multi_edit's ops are matched
    /// in its body's job, on the work it reserved: Shady #180 R180-01b).
    pub(crate) fn is(&self, cwd: &str, raw: &str) -> bool {
        match spelled(cwd, raw) {
            Some(s) => s.is(&self.0),
            None => self.0.strip_prefix('?') == Some(raw),
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// `C:` and the like at its start.
fn drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// A path's key in pieces, borrowed from its spelling and the cwd: its
/// head, then a separator, then the parts of its texts in turn (split at
/// the grammar's separators, the empty and `.` ones gone), a separator
/// between each. `None`: unsure.
fn spelled<'a>(cwd: &'a str, raw: &'a str) -> Option<Spelled<'a>> {
    if cwd.starts_with(r"\\") || drive(cwd) {
        win_key(cwd, raw)
    } else if cwd.starts_with('/') || raw.starts_with('/') {
        posix_key(cwd, raw)
    } else {
        None
    }
}

/// A path's key, unbuilt ([`spelled`]).
struct Spelled<'a> {
    head: &'a str,
    windows: bool,
    /// The texts whose parts follow the head: the cwd's, then the path's.
    texts: [&'a str; 2],
}

impl<'a> Spelled<'a> {
    fn sep(&self) -> char {
        if self.windows { '\\' } else { '/' }
    }

    fn parts(&self) -> impl Iterator<Item = &'a str> {
        let windows = self.windows;
        self.texts
            .into_iter()
            .flat_map(move |t| t.split(move |c: char| c == '/' || (windows && c == '\\')))
            .filter(|c| !c.is_empty() && *c != ".")
    }

    /// Its key, built.
    fn key(&self) -> String {
        let sep = self.sep();
        let mut k = String::from(self.head);
        k.push(sep);
        for (i, p) in self.parts().enumerate() {
            if i > 0 {
                k.push(sep);
            }
            k.push_str(p);
        }
        k
    }

    /// Whether it's `key`, compared part by part.
    fn is(&self, key: &str) -> bool {
        let sep = self.sep();
        let Some(mut k) = key.strip_prefix(self.head).and_then(|k| k.strip_prefix(sep)) else { return false };
        for (i, p) in self.parts().enumerate() {
            let at = if i > 0 { k.strip_prefix(sep) } else { Some(k) };
            match at.and_then(|k| k.strip_prefix(p)) {
                Some(rest) => k = rest,
                None => return false,
            }
        }
        k.is_empty()
    }
}

/// POSIX: absolute, or joined to an absolute cwd; `~…` its own.
fn posix_key<'a>(cwd: &'a str, raw: &'a str) -> Option<Spelled<'a>> {
    let (head, texts) = if raw.starts_with('~') {
        let (head, rest) = raw.split_once('/').unwrap_or((raw, ""));
        (head, [rest, ""])
    } else if raw.starts_with('/') {
        ("", [raw, ""])
    } else if cwd.starts_with('/') {
        ("", [cwd, raw])
    } else {
        return None;
    };
    Some(Spelled { head, windows: false, texts })
}

/// Windows: `\` and `/` both separate; a drive's absolute path or a UNC
/// one, or a relative path joined to such a cwd. A drive-relative `C:x`,
/// a rooted `\x` and a verbatim `\\?\` path are unsure.
fn win_key<'a>(cwd: &'a str, raw: &'a str) -> Option<Spelled<'a>> {
    let sep = |c: char| c == '\\' || c == '/';
    let abs = |p: &str| (drive(p) && p[2..].starts_with(sep)) || (p.starts_with(sep) && p[1..].starts_with(sep));
    if raw.starts_with(r"\\?\") || cwd.starts_with(r"\\?\") {
        return None;
    }
    // The path: its own, or the cwd's then its own.
    let (path, more) = if abs(raw) {
        (raw, "")
    } else if drive(raw) || raw.starts_with(sep) || !abs(cwd) {
        return None;
    } else {
        (cwd, raw)
    };
    let (head, rest) = if drive(path) { path.split_at(2) } else { (r"\", &path[1..]) };
    Some(Spelled { head, windows: true, texts: [rest, more] })
}

// ── the ledger ────────────────────────────────────────────────────────

/// A retained source's handle: never reused, so a late holder of one the
/// ledger let go of gets nothing back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SourceId(u64);

#[cfg(test)]
impl SourceId {
    /// A handle of no source (tests of what keys by it).
    pub(crate) fn of(n: u64) -> Self {
        SourceId(n)
    }
}

/// What a source holds: text (an edit's two strings are two parts), or a
/// wire PDF's base64 as the wire sent it (`p3b-source.md` §1), opaque to
/// text and lent whole ([`SourceStore::lend_pdf`]).
#[derive(Debug)]
enum Body {
    Text(Box<[Arc<str>]>),
    Pdf(Arc<String>),
}

/// A retained source: its body and who holds it, by class.
#[derive(Debug)]
struct Source {
    body: Body,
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
    /// A retained output (`retained-output.md` §7): `bytes` are its kept
    /// text and its `ENTRY_COST`, charged under `OUTPUT_BYTES` too.
    output: bool,
    /// A wire PDF checked valid: its token's `doc` (`p3b-source.md` §6),
    /// never another's, and its length as checked.
    token: Option<(u32, u32)>,
    /// Its token's [`crate::pdf_host::Reach`], made with the first job
    /// sent of it and given up, as its Gone, as it's let go of (§6).
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    reach: Option<crate::pdf_host::Reach>,
}

/// A job's hold on a wire PDF's base64 (`p3b-source.md` §5): the source's
/// own allocation, shared, which pins it while the lend lives. Dropped on
/// any thread, it lets go of the bytes first and then wakes its window's
/// sweep ([`SourceStore::sweep`]): never blocking, a wake already pending
/// is enough, and a window gone has no one to wake. Only
/// [`SourceStore::lend_pdf`] makes one; it isn't cloned.
#[derive(Debug)]
pub(crate) struct Lend {
    src: Option<Arc<String>>,
    wake: async_channel::Sender<()>,
}

impl Lend {
    /// The PDF's base64.
    pub(crate) fn text(&self) -> &str {
        self.src.as_deref().map_or("", String::as_str)
    }
}

#[cfg(all(test, feature = "pdf", target_os = "linux"))]
impl Lend {
    /// Tests: a lend of `text` no ledger holds, with a handle on it that
    /// says when the last lend is gone; its wake goes nowhere.
    pub(crate) fn detached(text: String) -> (Lend, std::sync::Weak<String>) {
        let src = Arc::new(text);
        let weak = Arc::downgrade(&src);
        let (wake, _) = async_channel::bounded(1);
        (Lend { src: Some(src), wake }, weak)
    }
}

impl Drop for Lend {
    fn drop(&mut self) {
        drop(self.src.take());
        let _ = self.wake.try_send(());
    }
}

impl Source {
    /// Never let go of while it is: on screen, borrowed by a text job, or a
    /// PDF lent (a clone of its `Arc` alive anywhere). The one pin every
    /// removal path tests ([`SourceStore::evict`] itself).
    fn pinned(&self) -> bool {
        self.shown > 0 || self.jobs > 0 || matches!(&self.body, Body::Pdf(b) if Arc::strong_count(b) > 1)
    }

    fn is_pdf(&self) -> bool {
        matches!(self.body, Body::Pdf(_))
    }

    /// Its type's place in a file's admission (§3), lowest first: PDFs,
    /// then retained outputs, then files.
    fn rank(&self) -> u8 {
        match self.body {
            Body::Pdf(_) => 0,
            Body::Text(_) if self.output => 1,
            Body::Text(_) => 2,
        }
    }

    /// Its eviction class, lowest first; `None`: never evicted (pinned, or
    /// a row's payload open in a tab).
    fn class(&self, shown_sessions: &HashSet<(Arc<str>, Arc<str>)>) -> Option<u8> {
        if self.pinned() {
            return None;
        }
        match (self.rows, self.tabs > 0) {
            (false, false) => Some(0),
            (false, true) => Some(1),
            (true, false) if !shown_sessions.contains(&self.owner.session_key()) => Some(2),
            (true, false) => Some(3),
            (true, true) => None,
        }
    }
}

/// One window's retained file sources: admission before copying, one
/// eviction order, refusals said on the row (DESIGN §9.1).
///
/// The whole is a hard cap: admission refuses what eviction can't make
/// room for. The orphans' cap is enforced on what may be evicted: an
/// orphan on screen or borrowed is never evicted, so such orphans may hold
/// more than [`FILE_KEEP_BYTES`] (never more than the whole) while they
/// are; the trim runs whenever that protection ends (off screen, a tab
/// closed, a job's text given back, a row let go).
#[derive(Debug)]
pub(crate) struct SourceStore {
    sources: HashMap<SourceId, Source>,
    /// Bytes held, and admitted but not yet held.
    held: usize,
    reserved: usize,
    /// Admitted for documents' jobs (R187-01), held when each lands: a
    /// fold's settling doesn't let them go.
    waiting: usize,
    next: u64,
    /// Sessions shown in a pane: their rows are live, others' cached.
    shown_sessions: HashSet<(Arc<str>, Arc<str>)>,
    /// The most ever held and reserved at once.
    peak: usize,
    /// Bytes held by retained outputs (inside `held`): pinned, orphaned
    /// and borrowed ones included.
    outputs: usize,
    /// An output was evicted since `Wire` last reconciled its entries
    /// (R203-03): whatever evicted it (an output's admission, a file's, a
    /// text's, a tab closed).
    output_evicted: bool,
    /// Bytes held by PDFs (inside `held`), and their ceiling.
    pdfs: usize,
    pdf_budget: usize,
    /// PDFs let go of since the window last asked ([`SourceStore::take_dead_pdfs`]).
    dead_pdfs: Vec<SourceId>,
    /// The last PDF token's `doc` given (§6): never reused, never wrapped.
    tokens: u32,
    /// A lend's release wakes the window ([`Lend`]): one wake pending at most.
    wake: async_channel::Sender<()>,
    woken: async_channel::Receiver<()>,
    budget: usize,
    keep: usize,
    payload_max: usize,
}

impl Default for SourceStore {
    fn default() -> Self {
        Self::with_caps(FILE_SOURCE_BYTES, FILE_KEEP_BYTES, FILE_PAYLOAD_MAX)
    }
}

impl SourceStore {
    /// A ledger with these caps (the constants in a window; smaller in tests).
    pub(crate) fn with_caps(budget: usize, keep: usize, payload_max: usize) -> Self {
        let (wake, woken) = async_channel::bounded(1);
        SourceStore {
            sources: HashMap::new(),
            held: 0,
            reserved: 0,
            waiting: 0,
            next: 1,
            shown_sessions: HashSet::new(),
            peak: 0,
            outputs: 0,
            output_evicted: false,
            pdfs: 0,
            pdf_budget: PDF_SOURCE_BYTES,
            dead_pdfs: Vec::new(),
            tokens: 0,
            wake,
            woken,
            budget,
            keep,
            payload_max,
        }
    }

    /// Tests: its payload cap.
    #[cfg(test)]
    pub(crate) fn set_payload_max(&mut self, n: usize) {
        self.payload_max = n;
    }

    /// Tests: its PDFs' cap.
    #[cfg(test)]
    pub(crate) fn set_pdf_max(&mut self, n: usize) {
        self.pdf_budget = n;
    }

    /// Bytes held by PDFs (tests).
    #[cfg(test)]
    pub(crate) fn pdfs(&self) -> usize {
        self.pdfs
    }

    /// Bytes held (tests): what `used` is past a fold's reservations.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held
    }

    /// Each source's bytes, summed (tests: what `held` must be).
    #[cfg(test)]
    pub(crate) fn summed(&self) -> usize {
        self.sources.values().map(|s| s.bytes).sum()
    }

    /// Bytes held (reservations included).
    pub(crate) fn used(&self) -> usize {
        self.held + self.reserved + self.waiting
    }

    /// `need` bytes just admitted wait for a document's job, past this
    /// fold's settling ([`SourceStore::landed`] gives them back).
    pub(crate) fn wait(&mut self, need: usize) {
        self.reserved -= need;
        self.waiting += need;
    }

    /// A document's job landed (or won't): its `need` bytes given back, and
    /// its text, if any, held in their place.
    pub(crate) fn landed(&mut self, need: usize, text: Option<Arc<str>>, owner: &Lineage) -> Option<SourceId> {
        self.waiting -= need;
        let t = text?;
        self.reserved += t.len();
        Some(self.hold(vec![t], owner))
    }

    /// What's kept of a payload of `len` bytes it admits: all of it, or
    /// an excerpt of its max.
    pub(crate) fn kept_of(&self, len: usize) -> usize {
        len.min(self.payload_max)
    }

    /// Bytes waiting for documents' jobs (tests).
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.waiting
    }

    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }

    /// Jobs that borrowed source `id`, while it's kept (tests).
    #[cfg(test)]
    pub(crate) fn borrowed(&self, id: SourceId) -> Option<u32> {
        self.sources.get(&id).map(|s| s.jobs)
    }

    /// Bytes held by orphans (sources no row holds).
    pub(crate) fn orphans(&self) -> usize {
        self.sources.values().filter(|s| !s.rows).map(|s| s.bytes).sum()
    }

    /// A source's text, while it is kept (a PDF has none).
    pub(crate) fn get(&self, id: SourceId) -> Option<&[Arc<str>]> {
        match &self.sources.get(&id)?.body {
            Body::Text(parts) => Some(parts),
            Body::Pdf(_) => None,
        }
    }

    pub(crate) fn contains(&self, id: SourceId) -> bool {
        self.sources.contains_key(&id)
    }

    /// A session is shown in a pane (its rows are live), or no longer.
    pub(crate) fn set_shown(&mut self, endpoint: &Arc<str>, session: &Arc<str>, on: bool) {
        let key = (endpoint.clone(), session.clone());
        if on {
            self.shown_sessions.insert(key);
        } else {
            self.shown_sessions.remove(&key);
        }
    }

    /// What may be kept of `len` bytes of `what`, decided before anything
    /// is copied; what it allows is reserved at once. Room is made by
    /// eviction only when eviction can make it all: a refusal evicts
    /// nothing.
    pub(crate) fn admit(&mut self, len: usize, what: Prov) -> Admission {
        if len > self.payload_max && !what.excerpts() {
            return Admission::Refuse(Refused::OverMax);
        }
        let need = len.min(self.payload_max);
        if !self.room(need) {
            return Admission::Refuse(Refused::NoRoom);
        }
        self.reserved += need;
        self.peak = self.peak.max(self.used());
        if len > self.payload_max { Admission::Excerpt(self.payload_max) } else { Admission::Keep }
    }

    /// [`SourceStore::admit`] for a text shared, not copied (a message's
    /// text: its row's own string): no per-payload cap, which bounds what
    /// is copied (nothing is), only the window's room, all of it charged
    /// (what it keeps alive once its row goes). `false`: no room.
    pub(crate) fn admit_shared(&mut self, len: usize) -> bool {
        if !self.room(len) {
            return false;
        }
        self.reserved += len;
        self.peak = self.peak.max(self.used());
        true
    }

    /// Room for `need` more bytes, evicting in order if that makes it.
    fn room(&mut self, need: usize) -> bool {
        let over = (self.used() + need).saturating_sub(self.budget);
        if over == 0 {
            return true;
        }
        let evictable: usize = self.sources.values().filter(|s| s.class(&self.shown_sessions).is_some()).map(|s| s.bytes).sum();
        if evictable < over {
            return false;
        }
        // A turn a source at most, and one to see: each lets one go.
        for _ in 0..=self.sources.len() {
            if self.used() + need <= self.budget {
                return true;
            }
            let Some(id) = self.victim(|_| true) else { return false };
            self.evict(id);
        }
        false
    }

    /// The next source to let go of among those `among` allows: orphans
    /// not open; orphans open in background tabs; cached sessions' row
    /// payloads not open; the shown sessions' not open. Within each, PDFs,
    /// then retained outputs, then files, oldest first. Never what is
    /// pinned.
    fn victim(&self, among: impl Fn(&Source) -> bool) -> Option<SourceId> {
        // Within each class, PDFs and then retained outputs go first
        // (`p3b-source.md` §3, retained output §7): the class comes first,
        // so a file orphan goes before a shown session's unopened output.
        self.sources
            .iter()
            .filter(|(_, s)| among(s))
            .filter_map(|(id, s)| Some(((s.class(&self.shown_sessions)?, s.rank(), s.age), *id)))
            .min()
            .map(|(_, id)| id)
    }

    /// The one place a source leaves the ledger: never a pinned one.
    fn evict(&mut self, id: SourceId) {
        if self.sources.get(&id).is_none_or(Source::pinned) {
            return;
        }
        let Some(s) = self.sources.remove(&id) else { return };
        self.held -= s.bytes;
        if s.output {
            self.outputs -= s.bytes;
            self.output_evicted = true;
        }
        if s.is_pdf() {
            self.pdfs -= s.bytes;
            self.dead_pdfs.push(id);
        }
        // Its token's last control (§6): nothing can be posted for it after.
        #[cfg(all(feature = "pdf", target_os = "linux"))]
        if let Some(r) = s.reach {
            r.gone();
        }
    }

    /// A wire PDF's base64, taken from its message (`p3b-source.md` §4):
    /// admitted by its capacity and [`PDF_ENTRY_COST`], within
    /// [`PDF_SOURCE_BYTES`] and the whole ledger, making room by evicting
    /// only PDFs, ones nothing pins, oldest first, and only when that makes
    /// room in both; then held as that same allocation, nothing copied.
    /// Refused, nothing is evicted and `src` is dropped here.
    pub(crate) fn admit_pdf(&mut self, src: String, owner: &Lineage) -> Result<SourceId, Refused> {
        let need = src.capacity() + PDF_ENTRY_COST;
        let fits = |pdfs: usize, used: usize| pdfs + need <= self.pdf_budget && used + need <= self.budget;
        let (mut pdfs, mut used) = (self.pdfs, self.used());
        let mut plan = Vec::new();
        // What it could evict, looked for only when it doesn't fit (a
        // fold of many is linear, not quadratic).
        if !fits(pdfs, used) {
            let mut evictable: Vec<(u64, SourceId, usize)> = self
                .sources
                .iter()
                .filter(|(_, s)| s.is_pdf() && s.class(&self.shown_sessions).is_some())
                .map(|(id, s)| (s.age, *id, s.bytes))
                .collect();
            evictable.sort_unstable();
            for (_, id, bytes) in evictable {
                if fits(pdfs, used) {
                    break;
                }
                plan.push(id);
                (pdfs, used) = (pdfs - bytes, used - bytes);
            }
            if !fits(pdfs, used) {
                return Err(Refused::NoRoom);
            }
        }
        for id in plan {
            self.evict(id);
        }
        self.reserved += need;
        self.pdfs += need;
        self.peak = self.peak.max(self.used());
        Ok(self.hold_charged(Body::Pdf(Arc::new(src)), need, owner, false))
    }

    /// A job's lend of PDF `id`'s base64 ([`Lend`]): `None` if it isn't
    /// kept, or isn't a PDF.
    pub(crate) fn lend_pdf(&self, id: SourceId) -> Option<Lend> {
        match &self.sources.get(&id)?.body {
            Body::Pdf(src) => Some(Lend { src: Some(src.clone()), wake: self.wake.clone() }),
            Body::Text(_) => None,
        }
    }

    /// PDF `id` checked valid, `len` bytes decoded: its token taken
    /// (`p3b-source.md` §6), by checked add, so never reused; `false`:
    /// none left, or it isn't a kept PDF.
    pub(crate) fn give_token(&mut self, id: SourceId, len: usize) -> bool {
        let Some(s) = self.sources.get_mut(&id).filter(|s| s.is_pdf()) else { return false };
        let (Some(t), Ok(len)) = (self.tokens.checked_add(1), u32::try_from(len)) else { return false };
        (self.tokens, s.token) = (t, Some((t, len)));
        true
    }

    /// PDF `id`'s token's `doc` and its length, once checked valid.
    pub(crate) fn token(&self, id: SourceId) -> Option<(u32, u32)> {
        self.sources.get(&id)?.token
    }

    /// Tests: the tokens given so far.
    #[cfg(test)]
    pub(crate) fn set_tokens(&mut self, n: u32) {
        self.tokens = n;
    }

    /// Valid PDF `id`'s job: its source lent, its token's, and its
    /// token's one [`crate::pdf_host::Reach`] (made by `svc` with its
    /// first job). `None`: not a valid PDF the ledger keeps.
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    pub(crate) fn pdf_job(
        &mut self,
        id: SourceId,
        svc: &crate::pdf_host::Service,
    ) -> Option<(crate::pdf_host::DocBytes, &mut crate::pdf_host::Reach)> {
        let (doc, len) = self.sources.get(&id)?.token?;
        let lend = self.lend_pdf(id)?;
        let reach = self.sources.get_mut(&id)?.reach.get_or_insert_with(|| svc.reach((doc, 1)));
        let bytes = crate::pdf_host::DocSource::Wire { src: lend, len };
        Some((crate::pdf_host::DocBytes { doc, gen_: 1, bytes }, reach))
    }

    /// Valid PDF `id`'s `Reach`, if a job of it was ever sent.
    #[cfg(all(feature = "pdf", target_os = "linux"))]
    pub(crate) fn reach(&mut self, id: SourceId) -> Option<&mut crate::pdf_host::Reach> {
        self.sources.get_mut(&id)?.reach.as_mut()
    }

    /// What a lend's release wakes (the window waits on it).
    pub(crate) fn woken(&self) -> async_channel::Receiver<()> {
        self.woken.clone()
    }

    /// A release's sweep (`p3b-source.md` §5): every source nothing holds
    /// any more (no row, never opened, so no tab, and not pinned) goes,
    /// then the orphans are trimmed.
    pub(crate) fn sweep(&mut self) {
        let free: Vec<SourceId> = self.sources.iter().filter(|(_, s)| !s.rows && !s.opened && !s.pinned()).map(|(id, _)| *id).collect();
        for id in free {
            self.evict(id);
        }
        self.trim_orphans();
    }

    /// The PDFs let go of since the last call, on any path: each one's
    /// Gone is the window's to post (`p3b-source.md` §6).
    pub(crate) fn take_dead_pdfs(&mut self) -> Vec<SourceId> {
        std::mem::take(&mut self.dead_pdfs)
    }

    /// Bytes held by retained outputs, whatever holds them (tests).
    #[cfg(test)]
    pub(crate) fn outputs(&self) -> usize {
        self.outputs
    }

    /// What `OUTPUT_BYTES` could make room for: its free bytes and the
    /// outputs it may evict (pinned and borrowed ones aren't room).
    fn output_room(&self) -> usize {
        let held: usize = self.sources.values().filter(|s| s.output && s.class(&self.shown_sessions).is_none()).map(|s| s.bytes).sum();
        OUTPUT_BYTES.saturating_sub(held)
    }

    /// Whether source `id` may be evicted now.
    fn evictable(&self, id: SourceId) -> bool {
        self.sources.get(&id).is_some_and(|s| s.class(&self.shown_sessions).is_some())
    }

    /// Whether a retained output of `need` bytes (its kept text and
    /// `ENTRY_COST`) may be kept, decided before it's copied (§7): within
    /// `OUTPUT_BYTES` and the whole ledger, making room by evicting only
    /// outputs, ones nothing holds, oldest first, and only when that makes
    /// room in both. Refused, nothing is evicted. What it allows is
    /// reserved, for [`SourceStore::hold_output`]. (Tests; the desk admits
    /// through `admit_output_after`, its lineage's cap counted.)
    #[cfg(test)]
    pub(crate) fn admit_output(&mut self, need: usize) -> bool {
        self.admit_output_after(need, None, None)
    }

    /// [`SourceStore::admit_output`], `first` (an evictable output: its
    /// lineage's oldest entry, past `OUTPUTS_MAX`) evicted before any
    /// other; refused, not even it. `keep` (an upgrade's form it replaces,
    /// T4) is never a victim: it stays held and charged beside the new
    /// one (R203-02).
    fn admit_output_after(&mut self, need: usize, first: Option<SourceId>, keep: Option<SourceId>) -> bool {
        let mut evictable: Vec<(u64, SourceId, usize)> = self
            .sources
            .iter()
            .filter(|(id, s)| s.output && Some(**id) != keep && s.class(&self.shown_sessions).is_some())
            .map(|(id, s)| (if Some(*id) == first { 0 } else { s.age }, *id, s.bytes))
            .collect();
        evictable.sort_unstable();
        if let Some(f) = first
            && evictable.first().is_none_or(|e| e.1 != f)
        {
            return false;
        }
        let fits = |outputs: usize, used: usize| outputs + need <= OUTPUT_BYTES && used + need <= self.budget;
        let (mut outputs, mut used) = (self.outputs, self.used());
        let mut plan = Vec::new();
        for (_, id, bytes) in evictable {
            if fits(outputs, used) && (first.is_none() || !plan.is_empty()) {
                break;
            }
            plan.push(id);
            (outputs, used) = (outputs - bytes, used - bytes);
        }
        if !fits(outputs, used) {
            return false;
        }
        for id in plan {
            self.evict(id);
        }
        self.reserved += need;
        self.peak = self.peak.max(self.used());
        true
    }

    /// A row's payload, admitted: held from now on, its reservation spent.
    pub(crate) fn hold(&mut self, parts: Vec<Arc<str>>, owner: &Lineage) -> SourceId {
        let bytes = parts.iter().map(|p| p.len()).sum();
        self.hold_charged(Body::Text(parts.into()), bytes, owner, false)
    }

    /// A retained output admitted ([`SourceStore::admit_output`]): its
    /// kept text held, `charged` (its length and `ENTRY_COST`) its
    /// reservation spent.
    pub(crate) fn hold_output(&mut self, text: Arc<str>, charged: usize, owner: &Lineage) -> SourceId {
        self.outputs += charged;
        self.hold_charged(Body::Text(Box::new([text])), charged, owner, true)
    }

    fn hold_charged(&mut self, body: Body, bytes: usize, owner: &Lineage, output: bool) -> SourceId {
        let id = SourceId(self.next);
        self.next += 1;
        self.reserved = self.reserved.saturating_sub(bytes);
        self.held += bytes;
        self.peak = self.peak.max(self.used());
        let source = Source {
            body,
            bytes,
            owner: owner.clone(),
            rows: true,
            tabs: 0,
            shown: 0,
            jobs: 0,
            opened: false,
            age: id.0,
            output,
            token: None,
            #[cfg(all(feature = "pdf", target_os = "linux"))]
            reach: None,
        };
        self.sources.insert(id, source);
        id
    }

    /// A batch is folded: what was admitted and never held (an excerpt
    /// shorter than allowed, a payload dropped) is let go.
    pub(crate) fn settle(&mut self) {
        self.reserved = 0;
    }

    /// Its row let go of it: kept as an orphan if a tab has it or it was
    /// opened this run, within [`FILE_KEEP_BYTES`]; else gone.
    pub(crate) fn drop_row(&mut self, id: SourceId) {
        let Some(s) = self.sources.get_mut(&id) else { return };
        s.rows = false;
        if s.tabs == 0 && !s.opened && !s.pinned() {
            self.evict(id);
        }
        self.trim_orphans();
    }

    /// Every row of `owner`'s lineage let go (closed, replaced), but
    /// `keep`'s (documents carried to its next index, R187-02).
    pub(crate) fn drop_rows(&mut self, owner: &Lineage, keep: &HashSet<SourceId>) {
        let ids: Vec<SourceId> =
            self.sources.iter().filter(|(id, s)| &s.owner == owner && s.rows && !keep.contains(id)).map(|(id, _)| *id).collect();
        for id in ids {
            self.drop_row(id);
        }
    }

    /// Orphans within [`FILE_KEEP_BYTES`]: the evictable ones go, in order.
    fn trim_orphans(&mut self) {
        // A turn a source at most: each lets one go.
        for _ in 0..self.sources.len() {
            if self.orphans() <= self.keep {
                return;
            }
            let Some(id) = self.victim(|s| !s.rows) else { return };
            self.evict(id);
        }
    }

    /// Its tabs, and those of them on screen (tests).
    #[cfg(test)]
    pub(crate) fn tabs_of(&self, id: SourceId) -> Option<(u32, u32)> {
        self.sources.get(&id).map(|s| (s.tabs, s.shown))
    }

    /// A tab opened it (on screen or not).
    pub(crate) fn open(&mut self, id: SourceId, shown: bool) -> bool {
        let Some(s) = self.sources.get_mut(&id) else { return false };
        s.tabs += 1;
        s.shown += u32::from(shown);
        s.opened = true;
        true
    }

    /// A tab of it came on screen or went off (an orphan off screen may
    /// go: the orphans are trimmed).
    pub(crate) fn show(&mut self, id: SourceId, on: bool) {
        if let Some(s) = self.sources.get_mut(&id) {
            s.shown = if on { s.shown + 1 } else { s.shown.saturating_sub(1) };
        }
        if !on {
            self.trim_orphans();
        }
    }

    /// A tab of it closed (`shown`: it was on screen).
    pub(crate) fn close(&mut self, id: SourceId, shown: bool) {
        if let Some(s) = self.sources.get_mut(&id) {
            s.tabs = s.tabs.saturating_sub(1);
            if shown {
                s.shown = s.shown.saturating_sub(1);
            }
        }
        self.trim_orphans();
    }

    /// A job borrows its text: charged until [`SourceStore::give_back`].
    pub(crate) fn borrow(&mut self, id: SourceId) -> Option<Box<[Arc<str>]>> {
        let s = self.sources.get_mut(&id)?;
        let Body::Text(parts) = &s.body else { return None };
        let parts = parts.clone();
        s.jobs += 1;
        Some(parts)
    }

    /// `job` runs with the text of `ids`, each borrowed for it ([`borrow`]):
    /// charged and never evicted while it runs, given back once its clones
    /// are dropped. `None`: one of them isn't kept (nothing is borrowed).
    ///
    /// [`borrow`]: SourceStore::borrow
    pub(crate) fn lease<R>(&mut self, ids: &[SourceId], job: impl FnOnce(&mut Self, &[Box<[Arc<str>]>]) -> R) -> Option<R> {
        let parts = self.borrow_all(ids)?;
        let done = job(self, &parts);
        drop(parts);
        ids.iter().for_each(|&id| self.give_back(id));
        Some(done)
    }

    /// The text of `ids`, each borrowed ([`borrow`]): all, or (one of
    /// them not kept) none.
    ///
    /// [`borrow`]: SourceStore::borrow
    pub(crate) fn borrow_all(&mut self, ids: &[SourceId]) -> Option<Vec<Box<[Arc<str>]>>> {
        let mut parts = Vec::with_capacity(ids.len());
        for &id in ids {
            let Some(p) = self.borrow(id) else {
                let got = parts.len();
                drop(parts);
                ids[..got].iter().for_each(|&id| self.give_back(id));
                return None;
            };
            parts.push(p);
        }
        Some(parts)
    }

    /// A job let go of it. A late one changes nothing it can't find.
    pub(crate) fn give_back(&mut self, id: SourceId) {
        let Some(s) = self.sources.get_mut(&id) else { return };
        s.jobs = s.jobs.saturating_sub(1);
        if !s.rows && s.tabs == 0 && !s.opened && !s.pinned() {
            self.evict(id);
        }
        self.trim_orphans();
    }
}

/// A lineage's payloads admitted by the window's ledger.
struct Admitter<'a>(&'a mut SourceStore);

impl Admit for Admitter<'_> {
    fn admit(&mut self, len: usize, what: Prov) -> Admission {
        self.0.admit(len, what)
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
        match p {
            Payload::None => Held::None,
            Payload::Kept(t) => Held::Kept(store.hold(vec![t], owner)),
            Payload::Excerpt { text, len } => Held::Excerpt(store.hold(vec![text], owner), len),
            Payload::Refused { len, why } => Held::Refused(why, len),
        }
    }

    /// Its text's source, if it holds one.
    pub(crate) fn id(self) -> Option<SourceId> {
        match self {
            Held::Kept(id) | Held::Excerpt(id, _) => Some(id),
            Held::None | Held::Refused(..) => None,
        }
    }

    /// Its whole text's length: an excerpt's, else `kept` (what it holds).
    pub(crate) fn whole_len(self, kept: usize) -> usize {
        match self {
            Held::Excerpt(_, len) => len,
            _ => kept,
        }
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
    /// It ran no earlier than this ([`capture::FileCall::since`]).
    since: Option<Arc<str>>,
    res: Option<Res>,
    /// Its tool_use id (the stub names it), as the history spelled it.
    id: Arc<str>,
    /// Heard live (its tool_use event, or the replay of the turn in
    /// flight): while it has no result, the agent is at it.
    live: bool,
}

impl Call {
    /// A `read`: its result's Open is the file's tab, never a retained
    /// output (`retained-output.md` §2).
    fn is_read(&self) -> bool {
        matches!(self.op, Op::File(FileOp::Read(_)))
    }

    /// When it ran, as far as its stamps prove: after `since` (unless that
    /// is later than its own time: a history out of order), by its
    /// result's time.
    fn ran(&self) -> Ran {
        let from = secs(self.since.as_deref()).filter(|&s| secs(self.at.as_deref()).is_some_and(|at| s <= at));
        Ran { from, to: secs(self.res.as_ref().and_then(|r| r.at.as_deref())) }
    }
}

/// When something ran, in whole seconds (history stamps are whole seconds;
/// a live time is cut to them): no earlier than the second `from`, before
/// the end of the second `to`. `None`: unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Ran {
    from: Option<i64>,
    to: Option<i64>,
}

impl Ran {
    /// Proved all before `then`: it ended in an earlier second than the one
    /// `then` began in.
    fn before(self, then: Ran) -> bool {
        match (self.to, then.from) {
            (Some(end), Some(start)) => end < start,
            _ => false,
        }
    }

    /// Both, as one: from the earlier start to the later end, unknown if
    /// either's is.
    fn and(self, o: Ran) -> Ran {
        let both = |a: Option<i64>, b: Option<i64>, f: fn(i64, i64) -> i64| Some(f(a?, b?));
        Ran { from: both(self.from, o.from, i64::min), to: both(self.to, o.to, i64::max) }
    }
}

/// An RFC 3339 time's second (unreadable: unknown).
fn secs(at: Option<&str>) -> Option<i64> {
    DateTime::parse_from_rfc3339(at?).ok().map(|t| t.timestamp())
}

/// Another session's change of a path: when it ran, and its result's time
/// (its call's if none) for the line.
#[derive(Clone, Debug)]
struct Theirs {
    ran: Ran,
    at: Option<Arc<str>>,
}

impl Theirs {
    /// One change somewhere in both's spans: from the earlier start (an
    /// unknown start unknown) to the later end (an unknown end unknown).
    fn merge(&self, o: &Theirs) -> Theirs {
        let from = self.ran.from.zip(o.ran.from).map(|(a, b)| a.min(b));
        let to = self.ran.to.zip(o.ran.to).map(|(a, b)| a.max(b));
        let at = match (self.ran.to, o.ran.to) {
            (Some(a), Some(b)) if b > a => o.at.clone(),
            _ => self.at.clone().or_else(|| o.at.clone()),
        };
        Theirs { ran: Ran { from, to }, at }
    }
}

/// The most paths whose changes by sessions gone are kept apart (each a
/// session's changes of one path merged into one span): past it, an
/// endpoint's are all one span over every path ([`Gone`]).
pub(crate) const GONE_MAX: usize = PATHS_MAX;

/// What sessions no longer indexed (closed, or their history replaced)
/// changed: kept so a version they made stale stays stale and no replay
/// runs through their change (Shady #178 R178-03). Their content is not
/// kept, only when: each session's changes of a path one span
/// ([`Theirs::merge`]), at most [`GONE_MAX`] of them; past it, an
/// endpoint's are one span over all its paths (a wall: every version on it
/// it doesn't prove older is stale).
#[derive(Debug, Default)]
struct Gone {
    /// By endpoint and path: each session's span.
    paths: HashMap<(Arc<str>, PathKey), Spans>,
    spans: usize,
    walls: HashMap<Arc<str>, Theirs>,
}

impl Gone {
    /// Session `session`'s change `t` of `key` on `endpoint`.
    fn add(&mut self, endpoint: &Arc<str>, session: &Arc<str>, key: &PathKey, t: Theirs) {
        if let Some(w) = self.walls.get_mut(endpoint) {
            *w = w.merge(&t);
            return;
        }
        let spans = self.paths.entry((endpoint.clone(), key.clone())).or_default();
        match spans.iter_mut().find(|(s, _)| s == session) {
            Some((_, span)) => *span = span.merge(&t),
            None => {
                spans.push((session.clone(), t));
                self.spans += 1;
            }
        }
        if self.spans > GONE_MAX {
            // Past the cap: the endpoint's spans one wall, over every path.
            let mine: Vec<(Arc<str>, PathKey)> = self.paths.keys().filter(|(e, _)| e == endpoint).cloned().collect();
            let mut wall: Option<Theirs> = None;
            for k in mine {
                for (_, t) in self.paths.remove(&k).unwrap_or_default() {
                    self.spans -= 1;
                    wall = Some(wall.map_or(t.clone(), |w| w.merge(&t)));
                }
            }
            self.walls.extend(wall.map(|w| (endpoint.clone(), w)));
        }
    }

    /// What sessions gone (not `session`) changed of `key` on `endpoint`.
    fn of(&self, endpoint: &Arc<str>, session: &Arc<str>, key: &PathKey) -> impl Iterator<Item = &Theirs> {
        let spans = self.paths.get(&(endpoint.clone(), key.clone())).into_iter().flatten();
        spans.filter(move |(s, _)| s != session).map(|(_, t)| t).chain(self.walls.get(endpoint))
    }
}

/// Each session's span of a path ([`Gone`]).
type Spans = Vec<(Arc<str>, Theirs)>;

/// What was heard live of a call: when it started, when its result came
/// (the fold's arrival numbers).
#[derive(Clone, Copy, Debug, Default)]
struct Evidence {
    started: Option<u64>,
    result: Option<u64>,
}

/// A projection's key: its base, its edit's call and the edit's strings.
/// The strings' source is the input's identity: history correcting the
/// edit holds another (Shady #180 R180-02).
type Projected = (SourceId, Arc<str>, SourceId);

/// One lineage's file calls, indexed by path.
#[derive(Debug)]
pub(crate) struct Files {
    lineage: Lineage,
    cwd: Arc<str>,
    fold: FileFold,
    calls: HashMap<Arc<str>, Call>,
    paths: HashMap<PathKey, Vec<Arc<str>>>,
    heard: HashMap<Arc<str>, Evidence>,
    /// Projections made → each, and the lines its edit changed
    /// ([`diff::region`]).
    projections: HashMap<Projected, (Held, Option<Hunk>)>,
    /// Times the index forgot every path ([`PATHS_MAX`]).
    forgot: u32,
    /// Folding a live event (its calls are heard live).
    live_now: bool,
    /// Its history's documents (P2b), each once: never a path's.
    docs: HashMap<DocKey, Doc>,
    /// Messages' texts kept for tabs ([`Wire::keep_text`]), each with
    /// when it was kept (the oldest goes first, [`TEXTS_MAX`]).
    texts: HashMap<TextKey, Text>,
    kept_texts: u64,
    /// Documents of the message being folded waiting for their source.
    want: Vec<DocInput>,
    /// PDFs of the message being folded waiting for their source.
    want_pdf: Vec<DocKey>,
    /// Carried PDFs of the message being folded whose copy is checked
    /// against what they hold (§7, unproven).
    want_check: Vec<DocKey>,
    /// A replace's proven prefix (§7): messages before it are the ones
    /// folded, their PDFs the same documents. 0 when nothing is proven.
    proven: u64,
    /// The greatest place (message, block) its documents' map has let go
    /// of (`p3b-source.md` §7): a PDF at or below it the map doesn't hold
    /// is refused, whatever its print. Lives as long as its lineage's
    /// index, carried through a replace; a new lineage has none.
    pdf_floor: Option<(u64, u32)>,
}

/// A text document's job (R187-01): its source, taken from its message
/// (no copy), read once off the UI thread ([`docs::read`]).
pub(crate) struct DocInput {
    /// Its job's ([`DocJobs`]); its document's while it's the one asked.
    pub(crate) id: u64,
    pub(crate) lineage: Lineage,
    pub(crate) key: DocKey,
    /// Its chip as this fold made it.
    pub(crate) chip: DocChip,
    pub(crate) src: String,
    pub(crate) base64: bool,
    /// Bytes of its text to keep (0: only checked).
    pub(crate) keep: usize,
    /// Bytes the ledger holds for it while it reads ([`SourceStore::wait`]).
    pub(crate) need: usize,
    /// Its old text's hash, when a document folded again is checked
    /// before its old text is shown as its own (R187-02).
    pub(crate) expect: Option<u64>,
    /// The old text it's checked against, borrowed from the ledger till
    /// it lands: never evicted meanwhile (R187-05).
    pub(crate) lease: Option<SourceId>,
    /// Its source's bytes, charged to the work budget from the moment it
    /// was taken from its event till its job ends (R187-06).
    pub(crate) charge: Option<Job>,
    /// The job it replaced, still running as it was queued: that one's
    /// `need` is this one's when it lands (R187-04).
    pub(crate) after: Option<u64>,
}

impl DocInput {
    /// Its job ended (landed, refused, replaced, dropped): what it held
    /// given back, once.
    fn end(self, store: &mut SourceStore, work: &mut Work<FileJob>) {
        store.waiting -= self.need;
        if let Some(c) = self.charge {
            work.release(c);
        }
        if let Some(id) = self.lease {
            store.give_back(id);
        }
    }
}

impl std::fmt::Debug for DocInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DocInput({:?}, {} B)", self.key, self.src.len())
    }
}

/// Documents' jobs waiting to start, by id.
#[derive(Debug, Default)]
pub(crate) struct DocJobs {
    next: u64,
    inputs: HashMap<u64, DocInput>,
    /// Inputs taken by their jobs ([`Wire::doc_input`]) that haven't
    /// landed: [`DOC_JOBS_MAX`] counts them with the queued.
    running: usize,
    /// Queued since the work queue last heard: each with its scratch.
    fresh: Vec<(u64, usize)>,
    /// Wire PDFs' checks queued, by their source (a source-keyed job:
    /// [`FileJob::Pdf`]), with whose document each is.
    pdfs: HashMap<SourceId, (Lineage, DocKey)>,
    /// Checks running whose documents still wait for them (where each
    /// lands): an answer, not a count. One whose document went leaves.
    pdf_runs: HashMap<SourceId, (Lineage, DocKey)>,
    /// Checks started ([`Wire::pdf_lend`]) whose workers haven't ended
    /// ([`Wire::pdf_checked`]), whatever became of their documents:
    /// [`DOC_JOBS_MAX`] counts each till then (Shady R209-01).
    pdf_running: usize,
    /// PDFs' checks queued since the work queue last heard.
    pdf_fresh: Vec<SourceId>,
    /// Replaces' copies of PDFs (§7) waiting for their checks, by job.
    copies: HashMap<u64, PdfInput>,
    /// Copies taken by their checks ([`Wire::pdf_copy`]) that haven't
    /// landed.
    copies_running: usize,
    /// Copies queued since the work queue last heard.
    copy_fresh: Vec<u64>,
}

impl DocJobs {
    /// Documents being read, every kind, waiting or running till their
    /// workers end: what [`DOC_JOBS_MAX`] counts, for a text document's
    /// read, a PDF's check and a replace's copy alike.
    fn busy(&self) -> usize {
        self.inputs.len() + self.running + self.pdfs.len() + self.pdf_running + self.copies.len() + self.copies_running
    }

    fn push(&mut self, mut input: DocInput) -> u64 {
        self.next += 1;
        input.id = self.next;
        // Its scratch: the bytes it decodes before they're held.
        let scratch = if input.base64 { input.keep } else { 0 };
        self.fresh.push((self.next, scratch));
        self.inputs.insert(self.next, input);
        self.next
    }

    /// Inputs queued (tests).
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.inputs.len()
    }

    /// Inputs their jobs took that haven't landed (tests).
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.running
    }

    /// Bytes its queued inputs' sources own (tests).
    #[cfg(test)]
    pub(crate) fn input_bytes(&self) -> usize {
        self.inputs.values().map(|i| i.src.capacity()).sum()
    }
}

/// A message's text a tab shows (a plain-text row's Open in viewer): the
/// transcript it was in (the session's, or a worker's view's: its
/// generation, unique to the view, [`crate::watch::Worker::generation`]),
/// the row it was, its text's length and hash. The same row with the same
/// text is the same tab however often it's drawn or opened, whatever
/// history does to the row after; history correcting its text makes
/// another. A worker's row is never the session's row of the same id
/// (Shady #192 R192-02).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TextKey {
    pub(crate) worker: Option<u64>,
    pub(crate) row: u64,
    pub(crate) len: usize,
    pub(crate) hash: u64,
}

impl TextKey {
    /// Row `row`'s of the session (`worker`: of that worker's view), of
    /// `text` (read whole: once an open).
    pub(crate) fn of(worker: Option<u64>, row: u64, text: &str) -> Self {
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        TextKey { worker, row, len: text.len(), hash: h.finish() }
    }
}

/// A call's retained output, as its tab names it (`retained-output.md`
/// §9): its call's id, in the tab's lineage. Never a row id, never a path.
/// (A worker view's, with its generation, is O2's.)
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct OutputKey {
    pub(crate) call: Arc<str>,
}

/// A message's text kept for its tab: what the ledger holds of it, its
/// message's time, and when it was kept.
#[derive(Clone, Debug)]
struct Text {
    text: Held,
    at: Option<Arc<str>>,
    kept: u64,
}

/// A wire PDF's source, as far as it came (`p3b-source.md` §4): every way
/// out of `Pending` or `Running` ends in one of the other four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PdfState {
    /// Held, its check queued: nothing lent, as evictable as any PDF.
    Pending(SourceId),
    /// Its check running, its source lent to it.
    Running(SourceId),
    /// Checked: strict base64, its exact length, its sum.
    Valid(SourceId),
    /// A replace's copy, not proven the same (§7), being checked (its
    /// [`PdfInput`] `job`) against `old`, the source it held, kept for
    /// it meanwhile; `None` once the ledger let it go.
    Checking { job: u64, old: Option<SourceId> },
    /// Not valid base64: its source let go of.
    Invalid,
    /// Never taken, or let go of unchecked: why.
    Refused(PdfRefused),
    /// Let go of by the ledger before its check landed.
    Evicted,
}

impl PdfState {
    /// The source it holds.
    pub(crate) fn source(self) -> Option<SourceId> {
        match self {
            PdfState::Pending(id) | PdfState::Running(id) | PdfState::Valid(id) => Some(id),
            PdfState::Checking { old, .. } => old,
            PdfState::Invalid | PdfState::Refused(_) | PdfState::Evicted => None,
        }
    }
}

/// Why a wire PDF wasn't kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PdfRefused {
    /// Over [`PDF_WIRE_MAX`].
    OverMax,
    /// No room beside the other PDFs and files, or none to check it.
    NoRoom,
    /// [`DOC_JOBS_MAX`] documents already being read.
    TooMany,
    /// A replace's copy with no room in the work budget to be checked.
    NoCheckRoom,
    /// Checked valid with no token left for it (`p3b-source.md` §6).
    NoToken,
}

/// A replace's copy of a wire PDF (`p3b-source.md` §7), not proven the
/// same as the one its document holds: its `String` as it was taken from
/// its message, and the work budget's charge for it, which goes back when
/// it's dropped, on any thread (its `String` first: declared first).
/// Checked off the UI thread ([`check_pdf_input`]); it lands by §7's own
/// rule ([`Wire::pdf_replaced`]).
#[derive(Debug)]
pub(crate) struct PdfInput {
    src: String,
    charge: Guard,
    id: u64,
    lineage: Lineage,
    key: DocKey,
    /// The sum of the source its document held, if it was checked.
    sum: Option<u64>,
}

/// A document a lineage's history carried (§3.1 `DocId`, §3.4
/// `Document`): what it is, and its text if it is text and was kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Doc {
    pub(crate) chip: DocChip,
    pub(crate) text: Held,
    /// Its message's time.
    pub(crate) at: Option<Arc<str>>,
    /// Its job, while it's read (R187-01).
    pub(crate) job: Option<u64>,
    /// Its whole source's hash, once read ([`Read::sum`]).
    pub(crate) sum: Option<u64>,
    /// Folded (again, after its lineage's history was replaced): one
    /// carried and not folded again goes ([`Files::sweep`]).
    pub(crate) seen: bool,
    /// A wire PDF's source (its chip a PDF's); `None` for any other.
    pub(crate) pdf: Option<PdfState>,
}

impl Doc {
    /// The ledger's source it holds as its row: its text's, or its PDF's.
    pub(crate) fn source(&self) -> Option<SourceId> {
        self.text.id().or_else(|| self.pdf.and_then(PdfState::source))
    }

    /// Being read, nothing of it held yet: a row says `…`, its tab that
    /// it's being read.
    pub(crate) fn reading(&self) -> bool {
        self.job.is_some() && self.text.id().is_none()
    }
}

impl Files {
    pub(crate) fn new(lineage: Lineage, cwd: &str) -> Self {
        Files {
            lineage,
            cwd: cwd.into(),
            fold: FileFold::new(),
            calls: HashMap::new(),
            paths: HashMap::new(),
            heard: HashMap::new(),
            projections: HashMap::new(),
            forgot: 0,
            live_now: false,
            docs: HashMap::new(),
            texts: HashMap::new(),
            kept_texts: 0,
            want: Vec::new(),
            want_pdf: Vec::new(),
            want_check: Vec::new(),
            proven: 0,
            pdf_floor: None,
        }
    }

    /// History messages appended, one at a time: what one admitted is
    /// held (and so evictable) before the next is asked for. A text
    /// document admitted waits for its job: its source taken from its
    /// message, nothing of it read here (R187-01).
    pub(crate) fn history(&mut self, messages: &mut [Value], store: &mut SourceStore, jobs: &mut DocJobs, work: &mut Work<FileJob>) {
        for m in messages {
            let events = self.fold.history(std::slice::from_ref(&*m), &mut Admitter(store));
            for e in events {
                self.take(e, store);
            }
            if !self.want.is_empty() || !self.want_pdf.is_empty() || !self.want_check.is_empty() {
                let content = m.get_mut("content").and_then(Value::as_array_mut);
                let mut srcs = content.map(|b| docs::take_sources(b.as_mut_slice())).unwrap_or_default();
                for w in std::mem::take(&mut self.want) {
                    let src = srcs.get_mut(w.key.block as usize).map(std::mem::take).unwrap_or_default();
                    self.queue_doc(w, src, store, jobs, work);
                }
                for key in std::mem::take(&mut self.want_pdf) {
                    let src = srcs.get_mut(key.block as usize).map(std::mem::take).unwrap_or_default();
                    self.take_pdf(key, src, store, jobs);
                }
                for key in std::mem::take(&mut self.want_check) {
                    let src = srcs.get_mut(key.block as usize).map(std::mem::take).unwrap_or_default();
                    self.check_copy(key, src, store, jobs, work);
                }
            }
            store.settle();
        }
    }

    /// A document's input, its source `src` out of its event: its job
    /// queued, the only one that may land as its document's (R187-04). The
    /// one it replaces goes now if it waits (what it held for the text is
    /// this one's), or lands replaced if it runs. Its source is charged to
    /// the work budget till its job ends (R187-06): with no room, it isn't
    /// taken, and its document says so.
    fn queue_doc(&mut self, mut w: DocInput, src: String, store: &mut SourceStore, jobs: &mut DocJobs, work: &mut Work<FileJob>) {
        let Some(d) = self.docs.get_mut(&w.key) else {
            // Let go of as it was folded (past its max).
            w.end(store, work);
            return;
        };
        if let Some(j) = d.job.take() {
            match jobs.inputs.remove(&j) {
                Some(mut old) => {
                    w.need += std::mem::take(&mut old.need);
                    w.after = old.after;
                    old.end(store, work);
                }
                None => w.after = Some(j),
            }
        }
        let scratch = if w.base64 { w.keep } else { 0 };
        let charge = if jobs.busy() < DOC_JOBS_MAX { work.hold(src.capacity(), scratch) } else { None };
        let Some(charge) = charge else {
            // Its old text can't be checked against it: not its own.
            if w.expect.is_some()
                && let Some(id) = d.text.id()
            {
                store.drop_row(id);
            }
            (d.chip, d.sum) = (w.chip.clone(), None);
            d.text = Held::Refused(Refused::NoRoom, d.chip.len);
            w.end(store, work);
            return;
        };
        (w.src, w.charge) = (src, Some(charge));
        d.job = Some(jobs.push(w));
    }

    /// Its history replaced: documents carried from its last index and not
    /// folded again go.
    pub(crate) fn sweep(&mut self, store: &mut SourceStore) {
        self.docs.retain(|_, d| {
            if !d.seen
                && let Some(id) = d.source()
            {
                store.drop_row(id);
            }
            d.seen
        });
    }

    /// A live event (`ts`: its envelope's).
    pub(crate) fn event(&mut self, ev: &SessionEvent, ts: &str, store: &mut SourceStore) {
        let SessionEvent::Stream { event: StreamEvent::Llm(llm) } = ev else { return };
        self.llm(llm, ts, store);
    }

    fn llm(&mut self, ev: &LlmEvent, ts: &str, store: &mut SourceStore) {
        let events = self.fold.live(ev, ts, &mut Admitter(store));
        self.live_now = true;
        for e in events {
            self.take(e, store);
        }
        self.live_now = false;
        store.settle();
    }

    /// An attach: its history, then its replay of the turn in flight.
    pub(crate) fn attach(&mut self, a: &mut Attached, store: &mut SourceStore, jobs: &mut DocJobs, work: &mut Work<FileJob>) {
        self.history(&mut a.conversation.api_messages, store, jobs, work);
        self.sweep(store);
        self.fold.set_replaying(true);
        for env in &a.replay {
            if let Ok(SessionEvent::Stream { event: StreamEvent::Llm(ev) }) = env.decode() {
                self.llm(&ev, &env.ts, store);
            }
        }
        self.fold.set_replaying(false);
    }

    /// Path keys held.
    #[cfg(test)]
    pub(crate) fn path_count(&self) -> usize {
        self.paths.len()
    }

    /// Calls held (each consumed once).
    #[cfg(test)]
    pub(crate) fn call_count(&self) -> usize {
        self.calls.len()
    }

    /// Each path key's newest sighting ([`Sighting`]), onto `out`. A call
    /// with no time of its own is as new as the newest time before it in
    /// the session, so it is never older than the calls it came after.
    pub(crate) fn sightings(&self, store: &SourceStore, out: &mut Vec<Sighting>) {
        let stamp = |c: &Call| c.res.as_ref().and_then(|r| r.at.clone()).or_else(|| c.at.clone());
        let mut order: Vec<(u64, u32, Option<i64>, &Arc<str>)> =
            self.calls.iter().map(|(k, c)| (c.step, c.place, secs(stamp(c).as_deref()), k)).collect();
        order.sort_unstable();
        let mut time: HashMap<&Arc<str>, Option<i64>> = HashMap::with_capacity(order.len());
        let mut latest = None;
        for (_, _, own, k) in order {
            latest = latest.max(own);
            time.insert(k, latest);
        }
        for (key, calls) in &self.paths {
            let mut newest: Option<(Option<i64>, u64, u32)> = None;
            let mut at = None;
            let mut content: Option<((u64, u32), Carried)> = None;
            for (k, c) in calls.iter().filter_map(|k| self.calls.get(k).map(|c| (k, c))) {
                let when = (time.get(k).copied().flatten(), c.step, c.place);
                if newest.is_none_or(|n| when > n) {
                    (newest, at) = (Some(when), stamp(c));
                }
                if let Some(got) = carried(c, store)
                    && content.is_none_or(|(o, _)| (c.step, c.place) > o)
                {
                    content = Some(((c.step, c.place), got));
                }
            }
            let Some(when) = newest else { continue };
            out.push(Sighting {
                lineage: self.lineage.clone(),
                key: key.clone(),
                at,
                when,
                carried: content.map_or(Carried::Nothing, |c| c.1),
            });
        }
    }

    /// Whether `key` is a path of this index (a call of it is held).
    pub(crate) fn has(&self, key: &PathKey) -> bool {
        self.paths.get(key).is_some_and(|calls| !calls.is_empty())
    }

    /// A call's input as held (P1c's Changes shows it, or says it isn't kept).
    #[cfg(test)]
    pub(crate) fn input(&self, call: &str) -> Option<Held> {
        self.calls.get(call).map(|c| c.input)
    }

    fn take(&mut self, e: FileEvent<'_>, store: &mut SourceStore) {
        match e {
            FileEvent::Call(c) => {
                if c.replaces {
                    self.remove(&c.call, store);
                }
                let input = match c.input {
                    Input::None => Held::None,
                    Input::Text(p) => Held::of(p, store, &self.lineage),
                    // Admitted together: kept both, or neither.
                    Input::Edit { old: Payload::Kept(o), new: Payload::Kept(n) } => Held::Kept(store.hold(vec![o, n], &self.lineage)),
                    Input::Edit { old, new } => match old {
                        Payload::Refused { why, .. } => Held::Refused(why, old.len() + new.len()),
                        _ => Held::None,
                    },
                };
                let paths: Vec<PathKey> = c.paths.iter().map(|p| PathKey::new(&self.cwd, p)).collect();
                let id = c.call.split('#').next().unwrap_or(&c.call).into();
                let call = Call {
                    op: Op::File(c.op),
                    paths,
                    verbs: Vec::new(),
                    input,
                    step: c.step,
                    place: c.place,
                    at: c.at,
                    since: c.since,
                    res: None,
                    id,
                    live: self.live_now,
                };
                self.insert(c.call, call, store);
            }
            FileEvent::Shell(s) => {
                let touches = shell::writes(s.command).unwrap_or_default();
                let mut paths = Vec::new();
                let mut verbs = Vec::new();
                for t in touches {
                    let key = PathKey::new(&self.cwd, &t.path);
                    if !paths.contains(&key) {
                        paths.push(key);
                        verbs.push(t.verb);
                    }
                }
                if s.replaces {
                    self.remove(&s.call, store);
                }
                // Its command, if it touched a file: what Changes shows of
                // it, admitted as any payload is.
                let input = if paths.is_empty() {
                    Held::None
                } else {
                    Held::of(capture::admitted(s.command, Prov::ShellCommand, &mut Admitter(store)), store, &self.lineage)
                };
                let id = s.call.split('#').next().unwrap_or(&s.call).into();
                let call = Call {
                    op: Op::Shell(s.tool),
                    paths,
                    verbs,
                    input,
                    step: s.step,
                    place: s.place,
                    at: s.at,
                    since: s.since,
                    res: None,
                    id,
                    live: self.live_now,
                };
                self.insert(s.call, call, store);
            }
            // The history's times replace the live ones, never kept: a live
            // event's time is its forwarding's.
            FileEvent::Again { call, step, place, at, since } => {
                if let Some(c) = self.calls.get_mut(&call) {
                    c.step = step;
                    c.place = place;
                    c.at = at;
                    c.since = since;
                }
            }
            FileEvent::Heard { call, what, n } => {
                let e = self.heard.entry(call).or_default();
                match what {
                    capture::Heard::Started => e.started = e.started.or(Some(n)),
                    capture::Heard::Result => e.result = e.result.or(Some(n)),
                    capture::Heard::Queued => {}
                }
            }
            FileEvent::Result(r) => {
                let Some(c) = self.calls.get_mut(&r.call) else {
                    // A forgotten call's payload: never held.
                    return;
                };
                // The history's result is the whole text: it replaces a
                // live one's outcome; a live one never replaces it.
                if r.live && c.res.as_ref().is_some_and(|old| !old.live) {
                    return;
                }
                let (view, text) = match r.read {
                    Some(rr) => (Some(rr.view), Held::of(rr.text, store, &self.lineage)),
                    None => (None, Held::None),
                };
                if let Some(old) = c.res.take().and_then(|o| o.text.id()) {
                    store.drop_row(old);
                }
                c.res = Some(Res { outcome: r.outcome, ran: r.ran, live: r.live, view, text, said: r.said, binary: r.binary, at: r.at });
            }
            FileEvent::Dropped { call } => self.remove(&call, store),
            FileEvent::Doc(d) => self.doc(d, store),
        }
    }

    /// A document the history carried: held once by its key, the oldest
    /// let go past [`DOCS_MAX`]. One carried from this lineage's last index
    /// (its history replaced) keeps what it holds, never admitted again
    /// beside itself (R187-02): its text is checked against this source
    /// ([`DocInput::expect`]) before it's taken for this one's. A text one
    /// is admitted by its length, here, and read by its job.
    fn doc(&mut self, d: DocCapture, store: &mut SourceStore) {
        let key = d.chip.key;
        if d.chip.kind == DocKind::Pdf {
            return self.pdf_doc(d, store);
        }
        let base64 = !d.chip.checked;
        if let Some(old) = self.docs.get_mut(&key).filter(|o| !o.seen) {
            // What the ledger still holds of it: an id it remembers may
            // have been let go of (R187-05).
            let check = old.sum.zip(old.text.id().filter(|&id| store.contains(id)));
            if old.job.is_some() || check.is_some() {
                old.seen = true;
                // Read: checked again, this input against its text, leased
                // till the check lands. Being read: this input read in its
                // place, never the older (R187-04).
                let (expect, lease, keep) = match check {
                    Some((sum, id)) => (Some(sum), store.borrow(id).map(|_| id), 0),
                    None => (None, None, store.kept_of(d.chip.len)),
                };
                let lineage = self.lineage.clone();
                self.want.push(DocInput {
                    id: 0,
                    lineage,
                    key,
                    chip: d.chip,
                    src: String::new(),
                    base64,
                    keep,
                    need: 0,
                    expect,
                    lease,
                    charge: None,
                    after: None,
                });
                return;
            }
        }
        let mut doc = Doc { chip: d.chip, text: Held::None, at: d.at, job: None, sum: None, seen: true, pdf: None };
        if doc.chip.kind == DocKind::Text && doc.chip.unread.is_none() {
            let len = doc.chip.len;
            match store.admit(len, Prov::Document) {
                Admission::Refuse(why) => doc.text = Held::Refused(why, len),
                ok => {
                    let keep = if let Admission::Excerpt(max) = ok { max.min(len) } else { len };
                    store.wait(keep);
                    let chip = doc.chip.clone();
                    self.want.push(DocInput {
                        id: 0,
                        lineage: self.lineage.clone(),
                        key,
                        chip,
                        src: String::new(),
                        base64,
                        keep,
                        need: keep,
                        expect: None,
                        lease: None,
                        charge: None,
                        after: None,
                    });
                }
            }
        }
        self.insert_doc(key, doc, store);
    }

    /// A document held by its key, the one it replaces let go of; the
    /// oldest let go past [`DOCS_MAX`], the floor raised to its place.
    fn insert_doc(&mut self, key: DocKey, doc: Doc, store: &mut SourceStore) {
        if let Some(old) = self.docs.insert(key, doc).and_then(|o| o.source()) {
            store.drop_row(old);
        }
        while self.docs.len() > DOCS_MAX {
            let Some(oldest) = self.docs.keys().min().copied() else { break };
            self.pdf_floor = self.pdf_floor.max(Some((oldest.message, oldest.block)));
            if let Some(id) = self.docs.remove(&oldest).and_then(|o| o.source()) {
                store.drop_row(id);
            }
        }
    }

    /// A wire PDF the history carried (`p3b-source.md` §4 step 1): its
    /// chip and key recorded, its source wanted from its message
    /// ([`Files::history`]) unless it's over [`PDF_WIRE_MAX`], refused
    /// before anything of it is taken. One carried from this lineage's
    /// last index keeps what it is, never taken again beside itself. One
    /// at or below the floor that the map doesn't hold (§7's fence) is
    /// forgotten: nothing of it is taken or kept, nothing per document
    /// (its chip finds no document: not kept by this desk), whatever its
    /// print.
    fn pdf_doc(&mut self, d: DocCapture, store: &mut SourceStore) {
        let key = d.chip.key;
        if let Some(old) = self.docs.get_mut(&key).filter(|o| !o.seen) {
            old.seen = true;
            // Proven (§7): the same document, nothing taken. One evicted,
            // refused or invalid stays so (ruling 2). Else its copy, the
            // replace's chip, is checked against what it holds: held to a
            // PDF's max by its own length, as a new one is (§4 step 1; a
            // key is a lookup, not its length, Shady R211-03). Past it:
            // terminal, never taken, its old row hold gone.
            let held = old.pdf.and_then(PdfState::source).is_some() || matches!(old.pdf, Some(PdfState::Checking { .. }));
            if key.message < self.proven || !held {
                return;
            }
            if d.chip.len > PDF_WIRE_MAX {
                if let Some(id) = old.pdf.and_then(PdfState::source) {
                    store.drop_row(id);
                }
                (old.pdf, old.sum) = (Some(PdfState::Refused(PdfRefused::OverMax)), None);
            } else {
                self.want_check.push(key);
            }
            old.chip = d.chip;
            return;
        }
        if self.pdf_floor.is_some_and(|f| (key.message, key.block) <= f) && !self.docs.contains_key(&key) {
            return;
        }
        let refused = if d.chip.len > PDF_WIRE_MAX {
            Some(PdfRefused::OverMax)
        } else {
            self.want_pdf.push(key);
            None
        };
        let pdf = Some(PdfState::Refused(refused.unwrap_or(PdfRefused::NoRoom)));
        let doc = Doc { chip: d.chip, text: Held::None, at: d.at, job: None, sum: None, seen: true, pdf };
        self.insert_doc(key, doc, store);
    }

    /// A wire PDF's source, taken from its message (§4 steps 2–3): held
    /// as that allocation if the ledger admits it, its check queued
    /// (`Pending`); else refused, and dropped here. A full queue refuses
    /// it before it's admitted.
    fn take_pdf(&mut self, key: DocKey, src: String, store: &mut SourceStore, jobs: &mut DocJobs) {
        let Some(d) = self.docs.get_mut(&key) else { return };
        if jobs.busy() >= DOC_JOBS_MAX {
            d.pdf = Some(PdfState::Refused(PdfRefused::TooMany));
            return;
        }
        d.pdf = Some(match store.admit_pdf(src, &self.lineage) {
            Ok(id) => {
                jobs.pdfs.insert(id, (self.lineage.clone(), key));
                jobs.pdf_fresh.push(id);
                PdfState::Pending(id)
            }
            Err(_) => PdfState::Refused(PdfRefused::NoRoom),
        });
    }

    /// A carried PDF's copy from a replace not proven the same (§7): it
    /// owns its charge from the moment it's taken (`Work::guard`, by its
    /// capacity) and is checked against what its document holds, which
    /// stays meanwhile; one being checked already is superseded (its copy
    /// dropped now if it waits, discarded when it lands if it runs).
    /// Refused before it's checked (no work room, [`DOC_JOBS_MAX`]): that's
    /// terminal, and its document's old source's row hold goes.
    fn check_copy(&mut self, key: DocKey, src: String, store: &mut SourceStore, jobs: &mut DocJobs, work: &mut Work<FileJob>) {
        let Some(d) = self.docs.get_mut(&key) else { return };
        // What it supersedes leaves the count first (Shady R211-01): a
        // waiting copy (its charge with it) and a waiting initial check
        // free their slots now; a running check keeps its slot till its
        // worker ends, only where it would land goes.
        let (old, sum) = match d.pdf {
            Some(PdfState::Checking { job, old }) => {
                jobs.copies.remove(&job);
                (old, d.sum)
            }
            Some(PdfState::Valid(id)) => (Some(id), d.sum),
            Some(PdfState::Pending(id)) => {
                jobs.pdfs.remove(&id);
                (Some(id), None)
            }
            Some(PdfState::Running(id)) => {
                jobs.pdf_runs.remove(&id);
                (Some(id), None)
            }
            _ => return,
        };
        let refused = if jobs.busy() >= DOC_JOBS_MAX { Some(PdfRefused::TooMany) } else { None };
        let charge = if refused.is_none() { work.guard(src.capacity()) } else { None };
        let Some(charge) = charge else {
            d.pdf = Some(PdfState::Refused(refused.unwrap_or(PdfRefused::NoCheckRoom)));
            d.sum = None;
            if let Some(id) = old {
                store.drop_row(id);
            }
            return;
        };
        jobs.next += 1;
        let job = jobs.next;
        jobs.copies.insert(job, PdfInput { src, charge, id: job, lineage: self.lineage.clone(), key, sum });
        jobs.copy_fresh.push(job);
        d.pdf = Some(PdfState::Checking { job, old });
    }

    /// Documents held (tests).
    #[cfg(test)]
    pub(crate) fn doc_count(&self) -> usize {
        self.docs.len()
    }

    fn insert(&mut self, key: Arc<str>, call: Call, store: &mut SourceStore) {
        for p in &call.paths {
            if !self.paths.contains_key(p) && self.paths.len() >= PATHS_MAX {
                self.forget(store);
            }
            self.paths.entry(p.clone()).or_default().push(key.clone());
        }
        self.calls.insert(key, call);
    }

    /// Past [`PATHS_MAX`]: every path, and the calls' payloads, let go.
    fn forget(&mut self, store: &mut SourceStore) {
        for (_, c) in self.calls.drain() {
            release(&c, store);
        }
        for (_, (p, _)) in self.projections.drain() {
            if let Some(id) = p.id() {
                store.drop_row(id);
            }
        }
        self.paths.clear();
        self.forgot += 1;
    }

    fn remove(&mut self, key: &str, store: &mut SourceStore) {
        let Some(c) = self.calls.remove(key) else { return };
        for p in &c.paths {
            if let Some(v) = self.paths.get_mut(p) {
                v.retain(|k| &**k != key);
            }
        }
        release(&c, store);
        let gone = [c.input.id(), c.res.as_ref().and_then(|r| r.text.id())].into_iter().flatten().collect();
        self.forget_projections(gone, store);
    }

    /// The projections made from sources `gone` (a base, an edit's
    /// strings), and those made from them in turn, let go: never found
    /// again under their keys.
    fn forget_projections(&mut self, mut gone: HashSet<SourceId>, store: &mut SourceStore) {
        while !gone.is_empty() {
            let mut next = HashSet::new();
            self.projections.retain(|(base, _, strings), (p, _)| {
                let keep = !gone.contains(base) && !gone.contains(strings);
                if let (false, Some(id)) = (keep, p.id()) {
                    store.drop_row(id);
                    next.insert(id);
                }
                keep
            });
            gone = next;
        }
    }

    /// Its rows let go of everything (closed, replaced), but `keep`'s.
    pub(crate) fn close(self, store: &mut SourceStore, keep: &HashSet<SourceId>) {
        store.drop_rows(&self.lineage, keep);
    }
}

fn release(c: &Call, store: &mut SourceStore) {
    for id in [c.input.id(), c.res.as_ref().and_then(|r| r.text.id())].into_iter().flatten() {
        store.drop_row(id);
    }
}

// ── versions ──────────────────────────────────────────────────────────

/// Where a version's text came from (§3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    ReadSnapshot,
    WritePayload,
    EditProjection,
    /// An attachment's or a tool result's text document (P2b): its bytes
    /// as received.
    Document,
    /// A message's text, as its row has it (a plain-text row's Open in
    /// viewer): never a file's.
    Message,
    /// A call's retained output (`retained-output.md`): a bounded copy of
    /// its final result as one lane delivered it. Never a file's.
    Output,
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
    /// Another session on the same endpoint changed the path (at its
    /// result's time, if stamped).
    Elsewhere { at: Option<Arc<str>> },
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
    /// A projection: the lines its edit changed (from the edit: no diff),
    /// and the text it changed them in (its seed's then: history may
    /// correct a seed's calls since, Shady #180 R180-04b).
    pub(crate) edit: Option<(Whole, Hunk)>,
}

impl Version {
    /// Its id: kind, chain, spans, completeness, status and content. Any
    /// change is another version, even with the same bytes.
    #[cfg_attr(not(test), expect(dead_code, reason = "P1c: a tab's last-seen version (DESIGN §6 `seen`) is this"))]
    pub(crate) fn id(&self, store: &SourceStore) -> u64 {
        let mut h = DefaultHasher::new();
        (self.kind, &self.chain, self.completeness, &self.status, &self.confirmed).hash(&mut h);
        if let Some(l) = &self.lines {
            for s in &l.spans {
                (s.first, s.count).hash(&mut h);
            }
            (l.total, l.gap).hash(&mut h);
        }
        match self.content {
            Content::Kept(id) => store.get(id).into_iter().flatten().for_each(|p| p.hash(&mut h)),
            Content::NotKept(why, len) => (1u8, why, len).hash(&mut h),
            Content::Gone => 2u8.hash(&mut h),
            Content::Empty => 3u8.hash(&mut h),
            Content::Lost => 4u8.hash(&mut h),
        }
        h.finish()
    }

    fn latest(&self) -> bool {
        self.status == Status::Latest
    }

    /// Its whole text, if it has one kept: a complete write or projection,
    /// or a complete read (its one span's numbered lines).
    pub(crate) fn whole(&self) -> Option<Whole> {
        let Content::Kept(source) = self.content else { return None };
        if self.completeness != Completeness::Complete {
            return None;
        }
        if self.kind != Kind::ReadSnapshot {
            return Some(Whole { source, bytes: (0, self.len), numbered: false });
        }
        match self.lines.as_ref().map(|l| l.spans.as_slice()) {
            Some([s]) => Some(Whole { source, bytes: (s.bytes.start, s.bytes.end), numbered: true }),
            _ => None,
        }
    }
}

/// A version's whole text in the ledger: its source, the bytes of its
/// lines in it, and whether they're a read's (numbered: [`diff::Side`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Whole {
    pub(crate) source: SourceId,
    pub(crate) bytes: (usize, usize),
    pub(crate) numbered: bool,
}

impl Whole {
    /// Its bytes' length.
    pub(crate) fn len(&self) -> usize {
        self.bytes.1 - self.bytes.0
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

/// What the newest call that carried a path's content carried, as Go To's
/// FILES glyph shows it (§5): its text kept whole, kept in part (some
/// lines, or cut by the desk's cap), or nothing kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Carried {
    Complete,
    Partial,
    Nothing,
}

/// A path key's newest sighting in a lineage (Go To's FILES, §5): when
/// (its newest call's time, if stamped, then its step and place), and
/// what the newest call that carried its content carried. Read from the
/// calls as they are: no version made, no projection, nothing admitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sighting {
    pub(crate) lineage: Lineage,
    pub(crate) key: PathKey,
    pub(crate) at: Option<Arc<str>>,
    pub(crate) when: (Option<i64>, u64, u32),
    pub(crate) carried: Carried,
}

/// What call `c` carried of its path's content: `None`, no content of its
/// own (an edit, a shell touch, a stub, a failure, no result yet).
fn carried(c: &Call, store: &SourceStore) -> Option<Carried> {
    let r = c.res.as_ref().filter(|r| r.ran)?;
    let kept = |h: Held| match h {
        Held::Kept(id) if store.contains(id) => Some(true),
        Held::Excerpt(id, _) if store.contains(id) => Some(false),
        _ => None,
    };
    let whole = match (c.op, r.outcome) {
        (Op::File(FileOp::Read(_)), ToolOutcome::Ok) => match r.view.as_ref()? {
            ReadView::EmptyFile => Some(true),
            ReadView::Lines(lines) => kept(r.text).map(|whole| whole && lines.complete()),
            _ => return None,
        },
        (Op::File(FileOp::Write), ToolOutcome::Ok) => kept(c.input),
        _ => return None,
    };
    Some(match whole {
        Some(true) => Carried::Complete,
        Some(false) => Carried::Partial,
        None => Carried::Nothing,
    })
}

/// A path's versions, oldest first, and the attempts that made none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileView {
    pub(crate) versions: Vec<Version>,
    pub(crate) attempts: Vec<(Arc<str>, Attempt)>,
    /// Every call on the path, in the order the desk saw them (§7.6).
    pub(crate) entries: Vec<Entry>,
    /// A change of it heard live and not yet answered (§8.1).
    pub(crate) changing: bool,
    /// The walk's notes, by call: a touch's order in its step, the version
    /// a write followed (made into [`FileView::entries`]).
    orders: HashMap<Arc<str>, Order>,
    prevs: HashMap<Arc<str>, Whole>,
}

/// A call on a path as Changes lists it (§7.6): metadata, kept while its
/// lineage is; its body's text is the ledger's ([`Entry::input`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) call: Arc<str>,
    /// `read`, `write`, `edit`, `multi_edit`, `bash`, `powershell`.
    pub(crate) tool: &'static str,
    /// A shell call's touch of the path ([`shell::Touch`]'s verb).
    pub(crate) verb: &'static str,
    /// Its result's time, else its call's.
    pub(crate) at: Option<Arc<str>>,
    pub(crate) outcome: Outcome,
    /// Only its live preview's result heard (the history's not yet).
    pub(crate) live: bool,
    /// Its step touched the path more than once: whether their order is
    /// proved.
    pub(crate) order: Option<Order>,
    /// What it carried: an edit's strings, a write's content, a
    /// multi_edit's ops, a shell call's command.
    pub(crate) input: Held,
    /// A write: the version it followed (latest and whole, kept then).
    pub(crate) prev: Option<Whole>,
    /// A read: what it showed.
    pub(crate) read: Option<ReadView>,
}

/// A call's outcome as Changes says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// No result yet.
    Running,
    Done,
    /// Failed: its first line.
    Failed(Arc<str>),
    /// Refused or failed before it ran: nothing changed.
    NotRun,
    /// Cancelled, interrupted, or not classified.
    Unsure,
}

/// A touch's order in a step that touched the path more than once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    /// Proved by what was heard live.
    Proved,
    /// Not proved: `changes` changes in the step.
    Unknown { changes: usize },
}

impl FileView {
    /// The version a file opens at.
    pub(crate) fn newest(&self) -> Option<&Version> {
        self.versions.last()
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
    /// Its changes of `key` (as [`Files::touch`]), as another lineage's walk
    /// places them.
    fn changes_of(&self, key: &PathKey) -> impl Iterator<Item = Theirs> {
        self.paths.get(key).into_iter().flatten().filter_map(move |k| {
            let c = &self.calls[k];
            let Some(Touch::Change(..)) = self.touch(k, key) else { return None };
            let at = c.res.as_ref().and_then(|r| r.at.clone()).or_else(|| c.at.clone());
            Some(Theirs { ran: c.ran(), at })
        })
    }

    /// All its changes, by path.
    fn changes(&self) -> impl Iterator<Item = (&PathKey, Theirs)> {
        self.paths.keys().flat_map(move |key| self.changes_of(key).map(move |t| (key, t)))
    }

    /// `key`'s versions in this lineage; `theirs`: other sessions' changes
    /// of it, each placed in the walk where its stamps allow. One not proved
    /// after a step comes before it (so it stops any replay through it),
    /// one not proved before it either comes after it too.
    fn view_key(&mut self, key: &PathKey, store: &mut SourceStore, work: &mut Work<FileJob>, theirs: &[Theirs]) -> FileView {
        let mut keys: Vec<Arc<str>> = self.paths.get(key).cloned().unwrap_or_default();
        keys.sort_by_key(|k| self.calls.get(k).map(|c| (c.step, c.place)));
        let mut out = FileView::default();
        let mut base: Option<usize> = None;
        let mut placed = vec![false; theirs.len()];
        let mut i = 0;
        while i < keys.len() {
            let step = self.calls[&keys[i]].step;
            let mut j = i;
            let mut touches = Vec::new();
            let mut ran: Option<Ran> = None;
            while j < keys.len() && self.calls[&keys[j]].step == step {
                if let Some(t) = self.touch(&keys[j], key) {
                    let r = self.calls[&keys[j]].ran();
                    ran = Some(ran.map_or(r, |a| a.and(r)));
                    touches.push(t);
                }
                j += 1;
            }
            i = j;
            let Some(ran) = ran else { continue };
            for (t, placed) in theirs.iter().zip(&mut placed) {
                if !*placed && !ran.before(t.ran) {
                    apply_theirs(&mut out, &mut base, t);
                    *placed = true;
                }
            }
            self.step(touches, &mut out, &mut base, store, work);
            for t in theirs.iter().filter(|t| !t.ran.before(ran) && !ran.before(t.ran)) {
                apply_theirs(&mut out, &mut base, t);
            }
        }
        for (t, _) in theirs.iter().zip(&placed).filter(|(_, placed)| !**placed) {
            apply_theirs(&mut out, &mut base, t);
        }
        // What the ledger let go of is gone, whatever made it.
        for v in &mut out.versions {
            if let Content::Kept(id) = v.content
                && !store.contains(id)
            {
                v.content = Content::Gone;
                v.seeds = false;
            }
        }
        out.changing = keys.iter().any(|k| {
            let c = &self.calls[k];
            c.live && c.res.is_none() && !matches!(c.op, Op::File(FileOp::Read(_)))
        });
        let (orders, prevs) = (std::mem::take(&mut out.orders), std::mem::take(&mut out.prevs));
        out.entries = keys.iter().map(|k| self.entry(k, key, &orders, &prevs)).collect();
        out
    }

    /// Call `k` on `key` as Changes lists it.
    fn entry(&self, k: &Arc<str>, key: &PathKey, orders: &HashMap<Arc<str>, Order>, prevs: &HashMap<Arc<str>, Whole>) -> Entry {
        let c = &self.calls[k];
        let (tool, verb) = match c.op {
            Op::Shell(tool) => (tool, c.paths.iter().position(|p| p == key).and_then(|i| c.verbs.get(i)).copied().unwrap_or("")),
            Op::File(FileOp::Read(_)) => ("read", ""),
            Op::File(FileOp::Write) => ("write", ""),
            Op::File(FileOp::Edit) => ("edit", ""),
            Op::File(FileOp::MultiEdit) => ("multi_edit", ""),
        };
        let outcome = match &c.res {
            None => Outcome::Running,
            Some(r) if !r.ran => Outcome::NotRun,
            Some(r) => match r.outcome {
                ToolOutcome::Ok => Outcome::Done,
                ToolOutcome::Failed => Outcome::Failed(r.said.clone().unwrap_or_default()),
                _ => Outcome::Unsure,
            },
        };
        Entry {
            call: k.clone(),
            tool,
            verb,
            at: c.res.as_ref().and_then(|r| r.at.clone()).or_else(|| c.at.clone()),
            outcome,
            live: c.res.as_ref().is_some_and(|r| r.live),
            order: orders.get(k).copied(),
            input: c.input,
            prev: prevs.get(k).copied(),
            read: c.res.as_ref().and_then(|r| r.view.clone()),
        }
    }

    /// One call's touch of `key`; `None`: in flight, or not this viewer's.
    fn touch(&self, k: &Arc<str>, key: &PathKey) -> Option<Touch> {
        let c = &self.calls[k];
        let r = c.res.as_ref()?;
        let k = k.clone();
        if !r.ran {
            return Some(Touch::Attempt(k, Attempt::NotRun));
        }
        let op = match c.op {
            // Whatever its outcome, once it ran.
            Op::Shell(tool) => {
                let verb = c.paths.iter().position(|p| p == key).and_then(|i| c.verbs.get(i)).copied().unwrap_or("");
                return Some(Touch::Change(k, Effect::Shell(tool, verb)));
            }
            Op::File(op) => op,
        };
        let cause = match op {
            FileOp::Read(_) => None,
            FileOp::Write => Some(Cause::Write),
            FileOp::Edit => Some(Cause::Edit),
            FileOp::MultiEdit => Some(Cause::MultiEdit),
        };
        Some(match (op, r.outcome) {
            (FileOp::Read(_), ToolOutcome::Ok) => match &r.view {
                Some(ReadView::Lines(_) | ReadView::EmptyFile | ReadView::Unchanged(_)) => Touch::Read(k),
                Some(ReadView::Unrecognized) => Touch::Attempt(k, Attempt::Unrecognized(r.text)),
                Some(ReadView::NoLines) => Touch::Attempt(k, Attempt::NoLines),
                Some(ReadView::Dropped) => Touch::Attempt(k, Attempt::Dropped),
                // An image is the image viewer's; a live result alone says
                // nothing of content.
                Some(ReadView::Image) | None => return None,
            },
            (FileOp::Read(_), ToolOutcome::Failed) if r.binary => Touch::Attempt(k, Attempt::Binary),
            (FileOp::Read(_), ToolOutcome::Failed) => Touch::Attempt(k, Attempt::ReadFailed(r.said.clone().unwrap_or_default())),
            (FileOp::Read(_), _) => return None,
            (FileOp::Write, ToolOutcome::Ok) => Touch::Change(k, Effect::Write),
            (FileOp::Edit, ToolOutcome::Ok) => Touch::Change(k, Effect::Edit),
            (FileOp::MultiEdit, ToolOutcome::Ok) => Touch::Change(k, Effect::MultiEdit),
            (FileOp::Write | FileOp::Edit, ToolOutcome::Failed) => Touch::Attempt(k, Attempt::Unchanged),
            (FileOp::MultiEdit, ToolOutcome::Failed) => Touch::Change(k, Effect::MultiEditFailed),
            // Cancelled, interrupted, unclassified.
            (_, _) => Touch::Change(k, Effect::Unsure(cause?)),
        })
    }

    /// One step's touches of a path.
    fn step(
        &mut self,
        touches: Vec<Touch>,
        out: &mut FileView,
        base: &mut Option<usize>,
        store: &mut SourceStore,
        work: &mut Work<FileJob>,
    ) {
        let changes = touches.iter().filter(|t| matches!(t, Touch::Change(..))).count();
        let reads = touches.iter().filter(|t| matches!(t, Touch::Read(..))).count();
        if changes + reads < 2 || changes == 0 {
            for t in touches {
                self.apply(t, out, base, store, work);
            }
            return;
        }
        let ordered: Vec<(Arc<str>, Evidence)> = touches
            .iter()
            .filter_map(|t| match t {
                Touch::Read(k) | Touch::Change(k, _) => Some((k.clone(), self.heard.get(k).copied().unwrap_or_default())),
                Touch::Attempt(..) => None,
            })
            .collect();
        let note = |o: Order| ordered.iter().map(move |(k, _)| (k.clone(), o));
        if let Some(order) = proved(&ordered) {
            out.orders.extend(note(Order::Proved));
            let mut touches = touches;
            let mut sorted: Vec<Touch> = Vec::new();
            for k in order.iter().map(|&i| &ordered[i].0) {
                if let Some(at) = touches.iter().position(|t| matches!(t, Touch::Read(x) | Touch::Change(x, _) if x == k)) {
                    sorted.push(touches.remove(at));
                }
            }
            for t in sorted.into_iter().chain(touches) {
                self.apply(t, out, base, store, work);
            }
            return;
        }
        // Unproved: stale after the step; its reads and writes are kept,
        // never latest.
        out.orders.extend(note(Order::Unknown { changes }));
        let why = Stale::Order { changes };
        stale_all(out, &why);
        *base = None;
        for t in touches {
            match t {
                Touch::Read(k) => {
                    if let Some(mut v) = self.read_version(&k, out, store) {
                        v.status = Status::Stale(why.clone());
                        out.versions.push(v);
                    }
                }
                Touch::Change(k, Effect::Write) => {
                    let mut v = self.write_version(&k, store);
                    v.status = Status::Stale(why.clone());
                    v.seeds = false;
                    out.versions.push(v);
                }
                Touch::Change(..) => {}
                Touch::Attempt(k, a) => out.attempts.push((k, a)),
            }
        }
    }

    fn apply(&mut self, t: Touch, out: &mut FileView, base: &mut Option<usize>, store: &mut SourceStore, work: &mut Work<FileJob>) {
        match t {
            Touch::Read(k) => {
                if let Some(v) = self.read_version(&k, out, store) {
                    // The newest version: an edit after it isn't replayed
                    // on what came before it (§3.5 3; Shady #180 R180-03).
                    *base = None;
                    out.versions.push(v);
                }
            }
            Touch::Attempt(k, a) => out.attempts.push((k, a)),
            Touch::Change(k, effect) => {
                // When it was reported: its result's time, else its call's.
                let c = &self.calls[&k];
                let at = c.res.as_ref().and_then(|r| r.at.clone()).or_else(|| c.at.clone());
                match effect {
                    Effect::Write => {
                        // What it followed: Changes compares it with that.
                        if let Some(w) = out.versions.iter().rev().find(|v| v.latest()).and_then(Version::whole) {
                            out.prevs.insert(k.clone(), w);
                        }
                        stale_all(out, &Stale::Changed { by: Cause::Write, at });
                        let v = self.write_version(&k, store);
                        *base = v.seeds.then_some(out.versions.len());
                        out.versions.push(v);
                    }
                    Effect::Edit => {
                        let projected = base.and_then(|b| self.project(&out.versions[b], &k, store, work));
                        match projected {
                            Some(Ok(v)) => {
                                stale_all(out, &Stale::Changed { by: Cause::Edit, at });
                                *base = v.seeds.then_some(out.versions.len());
                                out.versions.push(v);
                            }
                            Some(Err(())) => {
                                stale_all(out, &Stale::Mismatch { at });
                                *base = None;
                            }
                            None => {
                                stale_all(out, &Stale::Changed { by: Cause::Edit, at });
                                *base = None;
                            }
                        }
                    }
                    Effect::MultiEdit => {
                        stale_all(out, &Stale::Changed { by: Cause::MultiEdit, at });
                        *base = None;
                    }
                    Effect::MultiEditFailed => {
                        stale_all(out, &Stale::Failed { at });
                        *base = None;
                    }
                    Effect::Unsure(by) => {
                        stale_all(out, &Stale::Unsure { by, at });
                        *base = None;
                    }
                    Effect::Shell(tool, verb) => {
                        stale_all(out, &Stale::Changed { by: Cause::Shell(tool, verb), at });
                        *base = None;
                    }
                }
            }
        }
    }

    /// A read's version: its lines, or a stub's target's, confirmed.
    fn read_version(&self, k: &Arc<str>, out: &FileView, store: &SourceStore) -> Option<Version> {
        let c = &self.calls[k];
        let r = c.res.as_ref()?;
        let at = r.at.clone().or_else(|| c.at.clone());
        let mut v = Version {
            kind: Kind::ReadSnapshot,
            completeness: Completeness::Complete,
            status: Status::Latest,
            chain: vec![k.clone()],
            at,
            content: Content::Empty,
            lines: None,
            len: 0,
            confirmed: None,
            seeds: false,
            edit: None,
        };
        match r.view.as_ref()? {
            ReadView::Unchanged(id) => {
                // The newest earlier read with that id, in this lineage, as
                // it showed it; none: lost, never a guess by path.
                let named = |v: &&Version| {
                    v.kind == Kind::ReadSnapshot && v.chain.first().and_then(|t| self.calls.get(t)).is_some_and(|t| t.id == *id)
                };
                match out.versions.iter().rev().find(named) {
                    Some(t) => {
                        let confirmed = v.at.take();
                        v = Version {
                            chain: [t.chain.as_slice(), std::slice::from_ref(k)].concat(),
                            status: Status::Latest,
                            confirmed,
                            ..t.clone()
                        };
                    }
                    None => {
                        v.completeness = Completeness::Partial;
                        v.content = Content::Lost;
                    }
                }
            }
            ReadView::EmptyFile => {}
            ReadView::Lines(lines) => {
                let partial = if lines.complete() { Completeness::Complete } else { Completeness::Partial };
                (v.content, v.completeness, v.len) = match r.text {
                    Held::Kept(id) => (Content::Kept(id), partial, bytes(store, id)),
                    Held::Excerpt(id, len) => (Content::Kept(id), Completeness::Excerpt, len),
                    Held::Refused(why, len) => (Content::NotKept(why, len), partial, len),
                    Held::None => (Content::Gone, partial, 0),
                };
                v.lines = Some(lines.clone());
            }
            _ => return None,
        }
        Some(v)
    }

    /// A write's version: its content, complete unless excerpted.
    fn write_version(&self, k: &Arc<str>, store: &SourceStore) -> Version {
        let c = &self.calls[k];
        let at = c.res.as_ref().and_then(|r| r.at.clone()).or_else(|| c.at.clone());
        let (content, completeness, len) = match c.input {
            Held::Kept(id) => (Content::Kept(id), Completeness::Complete, bytes(store, id)),
            Held::Excerpt(id, len) => (Content::Kept(id), Completeness::Excerpt, len),
            Held::Refused(why, len) => (Content::NotKept(why, len), Completeness::Complete, len),
            Held::None => (Content::Gone, Completeness::Complete, 0),
        };
        let seeds = completeness == Completeness::Complete && matches!(content, Content::Kept(_));
        Version {
            kind: Kind::WritePayload,
            completeness,
            status: Status::Latest,
            chain: vec![k.clone()],
            at,
            content,
            lines: None,
            len,
            confirmed: None,
            seeds,
            edit: None,
        }
    }

    /// An edit on a seed (the walk's `base`: a latest, complete write or
    /// projection, kept; anything stale clears it): `Some(Ok)` its
    /// projection (kept or refused), `Some(Err)` its `old_string` isn't once
    /// in it, `None`: no replay (the seed or the edit's strings let go of).
    ///
    /// It reads them leased ([`SourceStore::lease`]): charged, and never
    /// evicted to make room for it.
    fn project(
        &mut self,
        seed: &Version,
        edit: &Arc<str>,
        store: &mut SourceStore,
        work: &mut Work<FileJob>,
    ) -> Option<Result<Version, ()>> {
        let Content::Kept(base) = seed.content else { return None };
        let c = &self.calls[edit];
        let strings = c.input.id()?;
        let at = c.res.as_ref().and_then(|r| r.at.clone()).or_else(|| c.at.clone());
        let mut chain = seed.chain.clone();
        chain.push(edit.clone());
        let mut v = Version {
            kind: Kind::EditProjection,
            completeness: Completeness::Complete,
            status: Status::Latest,
            chain,
            at,
            content: Content::Gone,
            lines: None,
            len: 0,
            confirmed: None,
            seeds: false,
            edit: None,
        };
        let (held, region) = match self.projections.get(&(base, edit.clone(), strings)).cloned() {
            // Made before and still kept, or over the cap: the same one.
            Some((h @ Held::Kept(id), r)) if store.contains(id) => (h, r),
            Some((h @ Held::Refused(Refused::OverMax, _), r)) => (h, r),
            _ => {
                let lineage = &self.lineage;
                let made = store.lease(&[base, strings], |store, parts| {
                    let ([text], [old, new]) = (&*parts[0], &*parts[1]) else { return None };
                    // As the tool: exactly once (`matches().count() == 1`; an
                    // empty one is everywhere, never once).
                    let once = text.find(&**old).filter(|&i| !text[i + old.len()..].contains(&**old));
                    let Some(i) = once else { return Some(Err(())) };
                    let len = text.len() - old.len() + new.len();
                    let h = match store.admit(len, Prov::Projection) {
                        // Its one build copy is work (§9.1, Shady #175 P3):
                        // reserved before it's made, refused for room.
                        Admission::Keep => match work.reserve(len) {
                            Some(job) => {
                                let made = replaced(text, i..i + old.len(), new, len);
                                work.release(job);
                                // The lines it changed, from the edit (§8:
                                // no diff runs for a projection).
                                let region = diff::region(text, i, old.len(), &made, new.len());
                                (Held::Kept(store.hold(vec![made], lineage)), region)
                            }
                            None => (Held::Refused(Refused::NoRoom, len), None),
                        },
                        Admission::Refuse(why) => (Held::Refused(why, len), None),
                        Admission::Excerpt(_) => (Held::Refused(Refused::OverMax, len), None),
                    };
                    store.settle();
                    Some(Ok(h))
                })??;
                let Ok((h, region)) = made else { return Some(Err(())) };
                // Refused for room: asked again next time.
                if !matches!(h, Held::Refused(Refused::NoRoom, _)) {
                    self.projections.insert((base, edit.clone(), strings), (h, region.clone()));
                }
                (h, region)
            }
        };
        v.edit = seed.whole().zip(region);
        match held {
            Held::Kept(id) => {
                (v.content, v.len, v.seeds) = (Content::Kept(id), bytes(store, id), true);
            }
            Held::Refused(why, len) => (v.content, v.len) = (Content::NotKept(why, len), len),
            Held::None | Held::Excerpt(..) => {}
        }
        Some(Ok(v))
    }
}

/// `text` with `range` replaced by `new`: built once, `len` long (a
/// projection's one copy besides what it keeps, §9's work).
fn replaced(text: &str, range: std::ops::Range<usize>, new: &str, len: usize) -> Arc<str> {
    let mut s = String::with_capacity(len);
    s.push_str(&text[..range.start]);
    s.push_str(new);
    s.push_str(&text[range.end..]);
    Arc::from(s)
}

/// A kept source's bytes.
fn bytes(store: &SourceStore, id: SourceId) -> usize {
    store.get(id).map_or(0, |p| p.iter().map(|t| t.len()).sum())
}

/// Another session's change: every latest version stale, no replay
/// through it.
fn apply_theirs(out: &mut FileView, base: &mut Option<usize>, t: &Theirs) {
    stale_all(out, &Stale::Elsewhere { at: t.at.clone() });
    *base = None;
}

/// Every latest version stale for `why` (the first reason stays): none
/// seeds a replay again.
fn stale_all(out: &mut FileView, why: &Stale) {
    for v in &mut out.versions {
        if v.latest() {
            v.status = Status::Stale(why.clone());
        }
        v.seeds = false;
    }
}

/// The order of these touches, proved by what was heard: X before Y when
/// X's result came before Y started. A lane's leader gets no start, so it
/// can only come first; every consecutive pair must be proved.
fn proved(touches: &[(Arc<str>, Evidence)]) -> Option<Vec<usize>> {
    let mut order: Vec<usize> = (0..touches.len()).collect();
    order.sort_by_key(|&i| touches[i].1.started);
    if order.iter().filter(|&&i| touches[i].1.started.is_none()).count() > 1 {
        return None;
    }
    let ok = order.windows(2).all(|w| matches!((touches[w[0]].1.result, touches[w[1]].1.started), (Some(r), Some(s)) if r < s));
    ok.then_some(order)
}

// ── a window's files ──────────────────────────────────────────────────

/// One window's files: its ledger and each attached session's index.
#[derive(Debug, Default)]
pub(crate) struct Wire {
    pub(crate) store: SourceStore,
    /// The window's work budget: a projection's build copy, a view's
    /// highlighting ([`crate::work`]).
    pub(crate) work: Work<FileJob>,
    files: HashMap<(Arc<str>, Arc<str>), Files>,
    /// What sessions no longer indexed changed ([`Gone`]).
    gone: Gone,
    /// Documents' jobs waiting to start (R187-01).
    pub(crate) doc_jobs: DocJobs,
    /// Retained output's receipts (`retained-output.md` §4): one index per
    /// lineage, its prefix proof taken from the client's reader with each
    /// update, never worked out here.
    pub(crate) retained: receipts::Window,
    /// Each lineage's retained outputs, by call (§4's entries), their
    /// copies sources of the window's ledger.
    pub(crate) outputs: HashMap<LineageId, HashMap<Arc<str>, Output>>,
    /// Retained outputs' admissions (each one copy), refusals and
    /// evictions: a cache that thrashes shows here first (§7).
    pub(crate) churn: Churn,
    /// The payload work capture did to get there (R203-01, R203-04).
    pub(crate) capture_work: CaptureWork,
    /// Calls heard live whose History hasn't come: what was heard of each
    /// (§5, §6: T3, T8).
    pub(crate) heard: HeardCalls,
}

/// What this desk heard live of a call it shows the History of (§5, §6),
/// so its card says only what was: a receipt is made for none of these
/// (an ineligible Live, a gap), so this is the only evidence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Heard {
    /// Nothing it can say: never heard live here, or too long ago.
    #[default]
    Unknown,
    /// Heard start, and no live result came before its History (T8).
    NoResult,
    /// The same, its connection dropping events while it was open (its
    /// "event stream lagged" notice: `ToolCall::gap`'s rule).
    Gap,
    /// Its live result came, short enough for its row (T3, T6).
    Short,
}

/// The calls heard live whose History hasn't come, oldest first, each
/// with what was heard of it. Its History takes it. At most
/// [`HEARD_CALLS_MAX`], window-wide: O(1) work per event.
#[derive(Debug, Default)]
pub(crate) struct HeardCalls(VecDeque<(LineageId, Arc<str>, Heard)>);

impl HeardCalls {
    fn find(&self, id: LineageId, call: &str) -> Option<usize> {
        self.0.iter().position(|(l, c, _)| *l == id && **c == *call)
    }

    /// `call` of lineage `id` heard start (its use, queued or started).
    fn open(&mut self, id: LineageId, call: &str) {
        if call.len() > CALL_ID_MAX || self.find(id, call).is_some() {
            return;
        }
        if self.0.len() >= HEARD_CALLS_MAX {
            self.0.pop_front();
        }
        self.0.push_back((id, call.into(), Heard::NoResult));
    }

    /// Lineage `id`'s connection dropped events: each of its calls with no
    /// result yet may have lost it there.
    fn lagged(&mut self, id: LineageId) {
        for (l, _, heard) in &mut self.0 {
            if *l == id && *heard == Heard::NoResult {
                *heard = Heard::Gap;
            }
        }
    }

    /// `call`'s live result came: `short` for its row (kept, for its
    /// History's card), else let go (its receipt says the rest).
    fn live(&mut self, id: LineageId, call: &str, short: bool) {
        let Some(i) = self.find(id, call) else { return };
        if short {
            self.0[i].2 = Heard::Short;
        } else {
            self.0.remove(i);
        }
    }

    /// `call`'s History came: what was heard of it live, let go.
    fn history(&mut self, id: LineageId, call: &str) -> Heard {
        self.find(id, call).and_then(|i| self.0.remove(i)).map_or(Heard::Unknown, |(_, _, heard)| heard)
    }

    /// Lineage `id`'s index closed.
    fn close(&mut self, id: LineageId) {
        self.0.retain(|(l, ..)| *l != id);
    }

    /// Calls tracked (tests).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Their memory: the table's slots and each id's `Arc` (tests).
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<(LineageId, Arc<str>, Heard)>()
            + self.0.iter().map(|(_, c, _)| 2 * std::mem::size_of::<usize>() + c.len()).sum::<usize>()
    }
}

/// What capturing retained outputs copied of their payloads: the bytes
/// copied into retained outputs, the bytes assembled first as scratch
/// (and the most at once), and the candidates first folds read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CaptureWork {
    pub(crate) copied: u64,
    pub(crate) scratch: u64,
    pub(crate) scratch_max: u64,
    pub(crate) candidates: u64,
}

impl CaptureWork {
    /// `n` bytes assembled as scratch.
    fn scratch(&mut self, n: usize) {
        self.scratch += n as u64;
        self.scratch_max = self.scratch_max.max(n as u64);
    }
}

/// How many retained outputs were admitted (and copied), refused and
/// evicted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Churn {
    pub(crate) admitted: u64,
    pub(crate) refused: u64,
    pub(crate) evicted: u64,
}

/// A retained output (`retained-output.md` §3): its copy, a source of the
/// window's ledger (its id the version token: never reused, T7), the form
/// it shows, what its text said of itself and of how its call ended, the
/// bytes received and kept (the desk's cut), and, a History, what this
/// desk heard of its call live (T3, T8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Output {
    pub(crate) source: SourceId,
    pub(crate) form: Form,
    pub(crate) framing: Framing,
    pub(crate) received: usize,
    pub(crate) kept: usize,
    pub(crate) outcome: Ended,
    pub(crate) heard: Heard,
}

/// Whether a result of `len` bytes of call `call` (in the session `files`
/// index) may be retained automatically (§2): longer than its row keeps,
/// its id not too long, and not a read (its Open is the file's tab).
fn eligible(files: Option<&Files>, call: &str, len: usize) -> bool {
    let read = files.and_then(|f| f.calls.get(call)).is_some_and(|c| c.is_read());
    len > PREVIEW_MAX && call.len() <= CALL_ID_MAX && !read
}

/// A `tool_result` block's text, read where it lies (R203-01).
fn result_text(block: &Value) -> Option<ResultText<'_>> {
    ResultText::of(&block["content"])
}

impl Lineage {
    /// Its retained-output index's id: its generation, window-wide.
    pub(crate) fn retained_id(&self) -> LineageId {
        self.history_gen
    }
}

/// A daemon lifetime as one number: another lifetime ends the Live fences
/// (`retained-output.md` §4 rule 4).
fn life_of(d: &DaemonLife) -> u64 {
    let mut h = DefaultHasher::new();
    (&d.boot_id, d.generation, d.pid).hash(&mut h);
    h.finish()
}

/// A tab's hold on a version: the lineage it came from, the path, the
/// calls it came from (its identity, whatever its status) and its source.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pin {
    pub(crate) lineage: Lineage,
    pub(crate) key: PathKey,
    pub(crate) chain: Vec<Arc<str>>,
    pub(crate) source: Option<SourceId>,
    pub(crate) shown: bool,
}

/// What a pinned version is now.
#[cfg(test)]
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
        let key = lineage.session_key();
        if self.files.get(&key).is_some_and(|f| f.lineage != *lineage) {
            let old = self.files.remove(&key).expect("present");
            self.close_retained(old.lineage.retained_id());
            old.close(&mut self.store, &HashSet::new());
            self.drop_doc_inputs();
        }
        self.files.entry(key).or_insert_with(|| Files::new(lineage.clone(), cwd))
    }

    /// Tests: [`Wire::fold`] of a copy.
    #[cfg(test)]
    pub(crate) fn history(&mut self, lineage: &Lineage, cwd: &str, messages: &[Value]) {
        self.fold(lineage, cwd, &mut messages.to_vec(), None);
    }

    /// History messages appended to `lineage`'s index; its text
    /// documents' sources taken for their jobs (R187-01). Its retained
    /// outputs' index takes `proof`, the reader's of the update these
    /// messages end (§4 rule 5): it fits only when they're all of it.
    pub(crate) fn fold(&mut self, lineage: &Lineage, cwd: &str, messages: &mut [Value], proof: Option<&PrefixProof>) {
        let key = lineage.session_key();
        self.files(lineage, cwd);
        let f = self.files.get_mut(&key).expect("made");
        let at = f.fold.folded() as usize;
        f.history(messages, &mut self.store, &mut self.doc_jobs, &mut self.work);
        self.retained.append(lineage.retained_id(), at, messages.len(), proof);
        self.capture_history(lineage, at, messages);
        self.sweep_outputs();
        self.drop_doc_inputs();
        self.queue_docs();
    }

    /// `lineage`'s history replaced (a resync, a reload): folded anew, its
    /// documents carried (R187-02), its retained outputs' index carried
    /// and proven against `proof` (§4 rules 5, 6).
    pub(crate) fn replace(&mut self, lineage: &Lineage, cwd: &str, messages: &mut [Value], proof: Option<&PrefixProof>) {
        self.reopen(lineage, cwd);
        // What the proof proves, first (`p3b-source.md` §7): its carried
        // PDFs before it are the same documents, nothing of them taken.
        let proven = self.retained.proven(lineage.retained_id(), messages.len(), proof).unwrap_or(0);
        let f = self.files.get_mut(&lineage.session_key()).expect("made");
        f.proven = proven as u64;
        f.history(messages, &mut self.store, &mut self.doc_jobs, &mut self.work);
        f.proven = 0;
        f.sweep(&mut self.store);
        self.retained_fold(lineage, messages, proof);
        self.sweep_outputs();
        self.drop_doc_inputs();
        self.queue_docs();
    }

    /// A whole history of `lineage`'s folded (a replace, an attach): its
    /// index, carried, proves its prefix or rebases (§4 rule 5); a new
    /// lineage's is a first fold (rule 2). Hashes nothing.
    fn retained_fold(&mut self, lineage: &Lineage, messages: &[Value], proof: Option<&PrefixProof>) {
        let id = lineage.retained_id();
        if self.retained.index(id).is_some() {
            // Proven, its suffix folds as an append's; a rebase admits
            // nothing (T11).
            if let receipts::Proof::Extension { from } = self.retained.replace(id, messages, proof) {
                self.capture_history(lineage, from, &messages[from..]);
            }
        } else {
            // A first fold (§4 rule 2): one scan from the history's end,
            // copying nothing, read only as far as the receipts' first
            // fold takes candidates (the newest `ATTACH_ELIGIBLE` eligible
            // at most, fewer once their kept sizes outgrow the room). The
            // frontier at the oldest kept, then forward from it.
            let room = self.store.output_room();
            let files = self.files.get(&lineage.session_key());
            let mut read = 0;
            let newest = tool_results(messages)
                .rev()
                .filter_map(|(p, call)| {
                    let t = result_text(&messages[p.msg as usize]["content"][p.block as usize])?;
                    eligible(files, call, t.len()).then(|| (p, t.desk_cut()))
                })
                .inspect(|_| read += 1);
            let frontier = self.retained.first_fold(id, messages, newest, room, proof);
            self.capture_work.candidates += read;
            let from = (frontier.msg as usize).min(messages.len());
            self.capture_history(lineage, from, &messages[from..]);
        }
    }

    /// Each `tool_result` of `messages` (the history's from index `base`
    /// on) seen as History at its place (§4).
    fn capture_history(&mut self, lineage: &Lineage, base: usize, messages: &[Value]) {
        for (p, call) in tool_results(messages) {
            let Some(msg) = u32::try_from(base).ok().and_then(|b| b.checked_add(p.msg)) else { continue };
            let block = &messages[p.msg as usize]["content"][p.block as usize];
            let text = result_text(block);
            let ok = text.is_some_and(|t| eligible(self.files.get(&lineage.session_key()), call, t.len()));
            let is_error = block["is_error"].as_bool().unwrap_or(false);
            self.capture(lineage, call, At::History(Pos { msg, block: p.block }), text.unwrap_or_default(), ok, is_error);
        }
    }

    /// A form of `call`'s result seen in `lineage`: its receipt decides
    /// (§4, §5) on its bounded fingerprint; an attempt is admitted against
    /// the output sub-budget and the whole ledger before one bounded copy
    /// is made (§2), else refused, evicting nothing. Nothing of `text` is
    /// copied before that (R203-01): its kept prefix after, its framing's
    /// tail only when it spans parts. What those assemble across parts is
    /// scratch, reserved in the window's work budget first, before any
    /// eviction, and given back once it's gone (R203-05): refused there,
    /// the attempt is refused, nothing copied or evicted.
    fn capture(&mut self, lineage: &Lineage, call: &str, at: At, text: ResultText<'_>, eligible: bool, is_error: bool) {
        let id = lineage.retained_id();
        // What the ledger evicted since (a file's, a text's admission, a
        // tab closed) leaves its entry and receipt first (R203-03).
        self.sweep_outputs();
        // What was heard of it live: a History takes it, a Live says it.
        let heard = match at {
            At::History(_) => self.heard.history(id, call),
            At::Live { .. } => {
                self.heard.live(id, call, text.len() <= PREVIEW_MAX);
                Heard::Unknown
            }
            At::Row => Heard::Unknown,
        };
        if self.retained.observe(id, call, at, text.fingerprint(), eligible) != Decision::Attempt {
            return;
        }
        let (form, lane) = match at {
            At::Live { .. } => (Form::Live, Lane::Live),
            At::History(_) => (Form::History, Lane::History),
            At::Row => (Form::Row, Lane::Live),
        };
        let kept = text.desk_cut();
        let need = kept + ENTRY_COST;
        // Its scratch (none when one part holds each read: a string's),
        // the larger of the two: the prefix's is gone before the tail's
        // is assembled. Reserved beside the background jobs' before the
        // ledger evicts anything; the work budget evicts nothing.
        let Some(reserved) = self.work.guard(text.scratch(kept)) else {
            return self.refuse(id, call, form);
        };
        // An upgrade (T4): the form it replaces stays held and charged
        // through the admission, never a victim that pays for it (R203-02).
        let old = self.outputs.get(&id).and_then(|e| e.get(call)).map(|o| o.source);
        let admitted = match self.cap_victim(id, call) {
            Ok(first) => self.store.admit_output_after(need, first, old),
            Err(()) => false,
        };
        if !admitted {
            drop(reserved);
            return self.refuse(id, call, form);
        }
        self.churn.admitted += 1;
        let (copy, scratch) = text.prefix(kept);
        let (framing, outcome, tail) = text.ends(lane, is_error);
        // Both assembled and gone: given back.
        drop(reserved);
        self.capture_work.copied += kept as u64;
        self.capture_work.scratch(scratch);
        self.capture_work.scratch(tail);
        let source = self.store.hold_output(copy, need, lineage);
        self.retained.settle(id, call, form, true);
        let entry = Output { source, form, framing, received: text.len(), kept, outcome, heard };
        // The form it replaces is let go once nothing holds it (a tab or
        // a job keeps it, charged); the new was admitted beside it.
        if let Some(old) = self.outputs.entry(id).or_default().insert(call.into(), entry) {
            self.store.drop_row(old.source);
        }
        self.sweep_outputs();
    }

    /// An attempt at `call`'s `form` refused (for the ledger's room, or
    /// its scratch's): settled so, never retried, nothing evicted.
    fn refuse(&mut self, id: LineageId, call: &str, form: Form) {
        self.churn.refused += 1;
        self.retained.settle(id, call, form, false);
        self.sweep_outputs();
    }

    /// What another entry in lineage `id` costs past `OUTPUTS_MAX`: its
    /// oldest evictable entry, evicted first if it's admitted; `Err`, none
    /// is evictable (refused). A call's own entry (an upgrade) costs none.
    fn cap_victim(&self, id: LineageId, call: &str) -> Result<Option<SourceId>, ()> {
        let Some(entries) = self.outputs.get(&id) else { return Ok(None) };
        if entries.len() < OUTPUTS_MAX || entries.contains_key(call) {
            return Ok(None);
        }
        entries.values().map(|o| o.source).filter(|&s| self.store.evictable(s)).min().map(Some).ok_or(())
    }

    /// Entries whose copies the ledger let go: evicted, never retried (T5).
    /// Only when one went since the last sweep: each capture first, each
    /// fold, event and text kept, and each frame's tabs after.
    pub(crate) fn sweep_outputs(&mut self) {
        if !std::mem::take(&mut self.store.output_evicted) {
            return;
        }
        for (&id, entries) in &mut self.outputs {
            let store = &self.store;
            let gone: Vec<Arc<str>> = entries.iter().filter(|(_, o)| !store.contains(o.source)).map(|(c, _)| c.clone()).collect();
            for c in gone {
                entries.remove(&c);
                self.retained.evicted(id, &c);
                self.churn.evicted += 1;
            }
        }
        self.outputs.retain(|_, e| !e.is_empty());
    }

    /// Lineage `id`'s index closed: its receipts end, its outputs' rows go
    /// (each kept as an orphan only by the ledger's rules: §4 rule 7).
    fn close_retained(&mut self, id: LineageId) {
        self.retained.close(id);
        self.heard.close(id);
        for (_, o) in self.outputs.remove(&id).unwrap_or_default() {
            self.store.drop_row(o.source);
        }
    }

    /// `call`'s retained output in `lineage`, if it's kept (its tab's).
    pub(crate) fn output(&self, lineage: &Lineage, call: &str) -> Option<&Output> {
        self.outputs.get(&lineage.retained_id())?.get(call).filter(|o| self.store.contains(o.source))
    }

    /// A retained output's tab's version (§9): its copy while it's kept,
    /// else none (its tab says why: [`Wire::output_words`]). No file's:
    /// no external open, no path.
    pub(crate) fn output_version(&self, lineage: &Lineage, key: &OutputKey) -> Option<Version> {
        let o = self.output(lineage, &key.call)?;
        Some(Version {
            kind: Kind::Output,
            completeness: Completeness::Complete,
            status: Status::Latest,
            chain: vec![key.call.clone()],
            at: None,
            content: Content::Kept(o.source),
            lines: None,
            len: o.kept,
            confirmed: None,
            seeds: false,
            edit: None,
        })
    }

    /// What `call`'s retained output's tab says (§6): its caption while
    /// it's kept, else why it isn't, from its receipt (O(1): no text read).
    pub(crate) fn output_words(&self, lineage: &Lineage, call: &str) -> (String, Option<&'static str>) {
        let r = self.retained.index(lineage.retained_id()).and_then(|ix| ix.receipt(call));
        if let Some(o) = self.output(lineage, call) {
            let upgrade = o.form == Form::History && r.is_some_and(|r| r.state(Form::Live) == receipts::State::Refused);
            return (output_caption(o, r.is_some_and(receipts::Receipt::conflict), upgrade), None);
        }
        let files = self.files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage);
        let read = files.and_then(|f| f.calls.get(call)).is_some_and(Call::is_read);
        (String::new(), Some(output_state(r, read)))
    }

    /// `call`'s retained output's info card (§8): its facts and its
    /// tooltip, while it's kept (else its tab says why). O(1): its entry
    /// and its receipt, no text read.
    pub(crate) fn output_card(&self, lineage: &Lineage, call: &str) -> Option<OutputCard> {
        let o = self.output(lineage, call)?;
        let r = self.retained.index(lineage.retained_id()).and_then(|ix| ix.receipt(call));
        Some(output_card(o, r.map(|r| r.state(Form::Live))))
    }

    /// `lineage`'s connection dropped events (its "event stream lagged"
    /// notice): each call open then may have lost its live result (T8).
    pub(crate) fn lagged(&mut self, lineage: &Lineage) {
        self.heard.lagged(lineage.retained_id());
    }

    /// A small final opened by a click (T9, §8): its row holds all of it
    /// (`result`), copied once as a `Row` form under output accounting,
    /// unless the call has a retained form already (its tab shows that).
    /// Refused, only another click tries again. `false`: no index of
    /// `lineage`. `failed`: its row says it failed (its block's
    /// `is_error`, which the row's text doesn't hold).
    pub(crate) fn open_row(&mut self, lineage: &Lineage, call: &str, result: &str, failed: bool) -> bool {
        let Some(f) = self.files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage) else { return false };
        let ok = call.len() <= CALL_ID_MAX && !f.calls.get(call).is_some_and(Call::is_read);
        if self.output(lineage, call).is_none() {
            self.capture(lineage, call, At::Row, ResultText::str(result), ok, failed);
        }
        true
    }

    /// Whether a job's result for `(lineage, call)` at version `source`
    /// lands (T7): only on that very version while it's `call`'s entry. A
    /// version is never reused, so one replaced, evicted or of a closed
    /// lineage lands on nothing. Tests only: no job writes into an entry.
    /// An output tab's jobs are its view's, keyed by that version's source
    /// ([`crate::viewcache::ViewKey`]): its line index lands only while a
    /// tab still asks for that very version (Shady #205's ruling).
    #[cfg(test)]
    pub(crate) fn lands(&self, lineage: &Lineage, call: &str, source: SourceId) -> bool {
        self.output(lineage, call).is_some_and(|o| o.source == source)
    }

    /// A new index for `lineage`'s session, its last one's documents and
    /// messages' texts kept for tabs carried when it's the same lineage
    /// (each kept, not admitted again beside itself: R187-02); another
    /// lineage's go with it.
    fn reopen(&mut self, lineage: &Lineage, cwd: &str) {
        let key = lineage.session_key();
        let (carried, texts, kept_texts, floor) = match self.files.get_mut(&key) {
            Some(f) if f.lineage == *lineage => (std::mem::take(&mut f.docs), std::mem::take(&mut f.texts), f.kept_texts, f.pdf_floor),
            Some(f) => {
                // Another lineage: its retained outputs' index goes with it.
                let old = f.lineage.retained_id();
                self.close_retained(old);
                Default::default()
            }
            None => Default::default(),
        };
        // Its retained outputs are carried with their index (§4 rule 6).
        let outputs = self.outputs.get(&lineage.retained_id()).into_iter().flat_map(|e| e.values().map(|o| o.source));
        let keep: HashSet<SourceId> =
            carried.values().filter_map(Doc::source).chain(texts.values().filter_map(|t| t.text.id())).chain(outputs).collect();
        // Its jobs' inputs stay: their documents are carried.
        self.close_keeping(&lineage.endpoint, &lineage.session, &keep);
        let f = self.files(lineage, cwd);
        f.docs = carried;
        f.docs.values_mut().for_each(|d| d.seen = false);
        (f.texts, f.kept_texts, f.pdf_floor) = (texts, kept_texts, floor);
    }

    /// Documents' jobs queued since the work queue last heard (and still
    /// wanted): queued.
    fn queue_docs(&mut self) {
        for (id, scratch) in self.doc_jobs.fresh.drain(..) {
            if self.doc_jobs.inputs.contains_key(&id) {
                self.work.queue(FileJob::Doc(id), scratch);
            }
        }
        // A check needs no scratch: `docs::read` hashes a group at a time.
        for id in self.doc_jobs.pdf_fresh.drain(..) {
            if self.doc_jobs.pdfs.contains_key(&id) {
                self.work.queue(FileJob::Pdf(id), 0);
            }
        }
        // A copy's bytes are its own charge already.
        for id in self.doc_jobs.copy_fresh.drain(..) {
            if self.doc_jobs.copies.contains_key(&id) {
                self.work.queue(FileJob::Copy(id), 0);
            }
        }
    }

    /// Jobs not started whose documents went (their index closed or
    /// replaced, past [`DOCS_MAX`]) or were replaced: dropped, what each
    /// held given back, their turns in the queue with them.
    fn drop_doc_inputs(&mut self) {
        let files = &self.files;
        let gone: Vec<u64> = self
            .doc_jobs
            .inputs
            .iter()
            .filter(|(id, i)| {
                let f = files.get(&i.lineage.session_key()).filter(|f| f.lineage == i.lineage);
                !f.and_then(|f| f.docs.get(&i.key)).is_some_and(|d| d.job == Some(**id))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some(i) = self.doc_jobs.inputs.remove(&id) {
                i.end(&mut self.store, &mut self.work);
            }
        }
        // PDFs the ledger let go of: their documents `Evicted` (a pending
        // one's never `Pending`). Checks whose documents no longer hold
        // their source as it was queued: dropped.
        self.settle_pdfs();
        let files = &self.files;
        // (Where a running one would land goes; its count stays till its
        // worker ends.)
        let applies = |id: SourceId, lineage: &Lineage, key: &DocKey, running: bool| {
            let f = files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage);
            let want = if running { PdfState::Running(id) } else { PdfState::Pending(id) };
            f.and_then(|f| f.docs.get(key)).is_some_and(|d| d.pdf == Some(want))
        };
        self.doc_jobs.pdfs.retain(|&id, (lineage, key)| applies(id, lineage, key, false));
        self.doc_jobs.pdf_runs.retain(|&id, (lineage, key)| applies(id, lineage, key, true));
        // Copies whose documents no longer wait for them: dropped, their
        // charges with them.
        self.doc_jobs.copies.retain(|&job, i| {
            let f = files.get(&i.lineage.session_key()).filter(|f| f.lineage == i.lineage);
            f.and_then(|f| f.docs.get(&i.key)).is_some_and(|d| matches!(d.pdf, Some(PdfState::Checking { job: j, .. }) if j == job))
        });
        let (inputs, pdfs, copies) = (&self.doc_jobs.inputs, &self.doc_jobs.pdfs, &self.doc_jobs.copies);
        self.work.cancel(|k| match k {
            FileJob::Doc(id) => inputs.contains_key(id),
            FileJob::Pdf(id) => pdfs.contains_key(id),
            FileJob::Copy(id) => copies.contains_key(id),
            _ => true,
        });
    }

    /// The PDFs the ledger let go of since this was last asked, on any
    /// path (`p3b-source.md` §5): each one's document `Evicted`, its check
    /// dropped. Asked after every fold and check, on a release's wake and
    /// every frame, so what the ledger lists is bounded by what died
    /// between two looks. (Each one's Gone was posted as it died.)
    /// `true`: one had.
    pub(crate) fn settle_pdfs(&mut self) -> bool {
        let dead = self.store.take_dead_pdfs();
        if dead.is_empty() {
            return false;
        }
        let dead: HashSet<SourceId> = dead.into_iter().collect();
        for d in self.files.values_mut().flat_map(|f| f.docs.values_mut()) {
            match d.pdf {
                // Being checked: its copy's verdict decides (§7); the old
                // source is just gone.
                Some(PdfState::Checking { job, old: Some(id) }) if dead.contains(&id) => {
                    d.pdf = Some(PdfState::Checking { job, old: None });
                }
                Some(s) if s.source().is_some_and(|id| dead.contains(&id)) => d.pdf = Some(PdfState::Evicted),
                _ => {}
            }
        }
        self.doc_jobs.pdfs.retain(|id, _| !dead.contains(id));
        self.doc_jobs.pdf_runs.retain(|id, _| !dead.contains(id));
        let pdfs = &self.doc_jobs.pdfs;
        self.work.cancel(|k| !matches!(k, FileJob::Pdf(id) if !pdfs.contains_key(id)));
        true
    }

    /// A lend's release woke the window (§5): what nothing holds goes, the
    /// orphans are trimmed, and what died is said; `true`: a PDF died
    /// (its tab draws again).
    pub(crate) fn released(&mut self) -> bool {
        self.store.sweep();
        self.settle_pdfs()
    }

    /// The document whose PDF check `id` is, while its state is `state`
    /// (`Pending`: queued, `Running`: started).
    fn pdf_doc_mut(&mut self, id: SourceId, state: PdfState) -> Option<&mut Doc> {
        let jobs = if state == PdfState::Running(id) { &self.doc_jobs.pdf_runs } else { &self.doc_jobs.pdfs };
        let (lineage, key) = jobs.get(&id)?;
        let f = self.files.get_mut(&lineage.session_key()).filter(|f| f.lineage == *lineage)?;
        f.docs.get_mut(key).filter(|d| d.pdf == Some(state))
    }

    /// PDF check `id` as it starts (§4 step 4): its source lent to it,
    /// its document `Running`. `None`: no longer wanted, or its source let
    /// go of (its document `Evicted`, the check never run).
    pub(crate) fn pdf_lend(&mut self, id: SourceId) -> Option<Lend> {
        let pending = self.pdf_doc_mut(id, PdfState::Pending(id)).is_some();
        let lend = if pending { self.store.lend_pdf(id) } else { None };
        if let Some(d) = self.pdf_doc_mut(id, PdfState::Pending(id)) {
            d.pdf = Some(if lend.is_some() { PdfState::Running(id) } else { PdfState::Evicted });
        }
        let queued = self.doc_jobs.pdfs.remove(&id);
        if let (Some(at), true) = (queued, lend.is_some()) {
            self.doc_jobs.pdf_runs.insert(id, at);
            self.doc_jobs.pdf_running += 1;
        }
        lend
    }

    /// PDF check `id` refused by the work budget: never run, its source
    /// let go of, its document says so.
    pub(crate) fn pdf_refused(&mut self, id: SourceId) {
        if let Some(d) = self.pdf_doc_mut(id, PdfState::Pending(id)) {
            d.pdf = Some(PdfState::Refused(PdfRefused::NoRoom));
            self.store.drop_row(id);
        }
        self.doc_jobs.pdfs.remove(&id);
        self.settle_pdfs();
    }

    /// PDF check `id` landed (§4 step 5): only as its document's current
    /// check (still `Running` on this source), and only while the ledger
    /// still holds this source: let go of after the worker's release, it
    /// ends `Evicted`, never `Valid`, nothing admitted from `r` (it holds
    /// no bytes). Valid: its sum kept. Invalid: its source let go of.
    /// Its worker has ended, whatever it answers: its slot goes back here.
    pub(crate) fn pdf_checked(&mut self, id: SourceId, r: Read) {
        self.doc_jobs.pdf_running = self.doc_jobs.pdf_running.saturating_sub(1);
        let held = self.store.contains(id);
        if self.pdf_doc_mut(id, PdfState::Running(id)).is_none() {
            self.doc_jobs.pdf_runs.remove(&id);
            return;
        }
        // Valid, its token taken as it lands (§4 step 5, §6).
        let token = held && r.unread.is_none() && self.store.give_token(id, r.len);
        let d = self.pdf_doc_mut(id, PdfState::Running(id)).expect("its document's check");
        d.pdf = Some(match r.unread {
            _ if !held => PdfState::Evicted,
            None if token => {
                d.sum = Some(r.sum);
                PdfState::Valid(id)
            }
            None => PdfState::Refused(PdfRefused::NoToken),
            Some(_) => PdfState::Invalid,
        });
        self.doc_jobs.pdf_runs.remove(&id);
        if held && !token {
            self.store.drop_row(id);
        }
        self.settle_pdfs();
    }

    /// Copy `job` as its check starts (§7): its input, taken; `None`: no
    /// longer its document's copy being checked (superseded, or its
    /// document gone), dropped unrun, its charge with it.
    pub(crate) fn pdf_copy(&mut self, job: u64) -> Option<PdfInput> {
        let i = self.doc_jobs.copies.remove(&job)?;
        self.doc_jobs.copies_running += 1;
        Some(i)
    }

    /// Copy `job` refused by the work budget before its check: terminal,
    /// its document's old source's row hold gone.
    pub(crate) fn pdf_copy_refused(&mut self, job: u64) {
        let Some(i) = self.doc_jobs.copies.remove(&job) else { return };
        let f = self.files.get_mut(&i.lineage.session_key()).filter(|f| f.lineage == i.lineage);
        let Some(d) = f.and_then(|f| f.docs.get_mut(&i.key)) else { return };
        if let Some(PdfState::Checking { job: j, old }) = d.pdf
            && j == job
        {
            (d.pdf, d.sum) = (Some(PdfState::Refused(PdfRefused::NoCheckRoom)), None);
            if let Some(id) = old {
                self.store.drop_row(id);
            }
        }
        self.settle_pdfs();
    }

    /// A copy's check landed (§7's own rule, in its order): only as its
    /// document's copy being checked, else dropped. Invalid: terminal, its
    /// old source's row hold gone if it's still held. The same sum: the old
    /// source kept, if the ledger still holds it; else `Evicted`, nothing
    /// refilled from the copy. Different and valid: the old source's row
    /// hold goes first, then the copy is admitted as a fold's PDF is (its
    /// charge given back only after the ledger holds it), whether the old
    /// one is still held or not. Every outcome drops the copy unless it's
    /// admitted.
    pub(crate) fn pdf_replaced(&mut self, i: PdfInput, r: Read) {
        self.doc_jobs.copies_running = self.doc_jobs.copies_running.saturating_sub(1);
        let f = self.files.get_mut(&i.lineage.session_key()).filter(|f| f.lineage == i.lineage);
        let Some(d) = f.and_then(|f| f.docs.get_mut(&i.key)) else { return };
        let Some(PdfState::Checking { job, old }) = d.pdf else { return };
        if job != i.id {
            return;
        }
        let held = old.filter(|&id| self.store.contains(id));
        if r.unread.is_some() {
            (d.pdf, d.sum) = (Some(PdfState::Invalid), None);
            if let Some(id) = held {
                self.store.drop_row(id);
            }
        } else if i.sum == Some(r.sum) {
            d.pdf = Some(held.map_or(PdfState::Evicted, PdfState::Valid));
            d.sum = held.and(i.sum);
        } else {
            if let Some(id) = held {
                self.store.drop_row(id);
            }
            let PdfInput { src, charge, lineage, .. } = i;
            (d.pdf, d.sum) = match self.store.admit_pdf(src, &lineage) {
                Ok(id) if self.store.give_token(id, r.len) => (Some(PdfState::Valid(id)), Some(r.sum)),
                Ok(id) => {
                    self.store.drop_row(id);
                    (Some(PdfState::Refused(PdfRefused::NoToken)), None)
                }
                Err(_) => (Some(PdfState::Refused(PdfRefused::NoRoom)), None),
            };
            drop(charge);
        }
        self.settle_pdfs();
    }

    /// Document job `id`'s input, as it starts (running till it lands,
    /// [`Wire::doc_landed`]); `None`: no longer wanted.
    pub(crate) fn doc_input(&mut self, id: u64) -> Option<DocInput> {
        let i = self.doc_jobs.inputs.remove(&id)?;
        self.doc_jobs.running += 1;
        Some(i)
    }

    /// Document job `id` refused by the work budget: not read, said so.
    pub(crate) fn doc_refused(&mut self, id: u64) {
        let Some(i) = self.doc_jobs.inputs.remove(&id) else { return };
        let r = Read { len: i.chip.len, unread: None, text: true, sum: 0, kept: None };
        self.doc_ended(i, r, None, Some(Refused::NoRoom));
    }

    /// A document's job landed: its input, taken as it started
    /// ([`Wire::doc_input`]), no longer running ([`Wire::doc_ended`]).
    pub(crate) fn doc_landed(&mut self, i: DocInput, r: Read, back: Option<String>, refused: Option<Refused>) {
        self.doc_jobs.running -= 1;
        self.doc_ended(i, r, back, refused);
    }

    /// A document's job landed or refused (`back`: its source, when what
    /// was folded again isn't what was held): what it read is its document's, what it
    /// held given back. One replaced (R187-04) or no longer here changes
    /// nothing: what it held for its text is the newest input's, if that
    /// one replaced it running, else given back.
    fn doc_ended(&mut self, mut i: DocInput, r: Read, back: Option<String>, refused: Option<Refused>) {
        let found = self.files.get_mut(&i.lineage.session_key()).filter(|f| f.lineage == i.lineage).and_then(|f| f.docs.get_mut(&i.key));
        let Some(d) = found.filter(|d| d.job == Some(i.id)) else {
            let next = self.doc_jobs.inputs.values_mut().find(|n| n.after == Some(i.id));
            if let Some(n) = next {
                n.need += std::mem::take(&mut i.need);
            }
            i.end(&mut self.store, &mut self.work);
            return;
        };
        d.job = None;
        if let Some(id) = i.lease.take() {
            self.store.give_back(id);
        }
        if let Some(sum) = i.expect {
            if r.sum == sum && refused.is_none() {
                i.end(&mut self.store, &mut self.work);
                return;
            }
            // Another document in its place, or not checked: its old text
            // isn't this one's.
            if let Some(id) = d.text.id() {
                self.store.drop_row(id);
            }
            (d.text, d.chip, d.sum) = (Held::None, i.chip.clone(), None);
            let len = d.chip.len;
            let admitted = match (refused, back) {
                (Some(why), _) => Err(why),
                (None, Some(src)) => match self.store.admit(len, Prov::Document) {
                    Admission::Refuse(why) => Err(why),
                    ok => Ok((src, if let Admission::Excerpt(max) = ok { max.min(len) } else { len })),
                },
                (None, None) => Err(Refused::NoRoom),
            };
            match admitted {
                Err(why) => {
                    d.text = Held::Refused(why, len);
                    i.end(&mut self.store, &mut self.work);
                }
                // Read anew: its source (still charged) its own job's.
                Ok((src, keep)) => {
                    self.store.wait(keep);
                    let input = DocInput { src, keep, need: keep, expect: None, ..i };
                    d.job = Some(self.doc_jobs.push(input));
                    self.queue_docs();
                }
            }
            return;
        }
        if let Some(why) = refused {
            d.text = Held::Refused(why, d.chip.len);
            i.end(&mut self.store, &mut self.work);
            return;
        }
        let len = r.len;
        d.chip.checked = true;
        (d.chip.len, d.chip.unread, d.sum) = (len, r.unread, Some(r.sum));
        if !r.text {
            d.chip.kind = DocKind::Other;
        }
        let kept = r.kept.filter(|_| r.text);
        let short = kept.as_ref().is_some_and(|t| t.len() < len);
        d.text = match self.store.landed(std::mem::take(&mut i.need), kept, &i.lineage) {
            Some(id) if short => Held::Excerpt(id, len),
            Some(id) => Held::Kept(id),
            None => Held::None,
        };
        i.end(&mut self.store, &mut self.work);
    }

    /// Documents' jobs waiting or running (tests: run them).
    #[cfg(test)]
    pub(crate) fn run_doc_jobs(&mut self) -> usize {
        let mut n = 0;
        while let Some(next) = self.work.next() {
            let (job, budget) = match next {
                Ok(j) => j,
                Err(FileJob::Doc(id)) => {
                    self.doc_refused(id);
                    continue;
                }
                Err(FileJob::Pdf(id)) => {
                    self.pdf_refused(id);
                    continue;
                }
                Err(FileJob::Copy(id)) => {
                    self.pdf_copy_refused(id);
                    continue;
                }
                Err(_) => continue,
            };
            if let FileJob::Copy(id) = job {
                if let Some(i) = self.pdf_copy(id) {
                    let (i, r) = check_pdf_copy(i);
                    self.pdf_replaced(i, r);
                    n += 1;
                }
                self.work.done(&job, budget);
                continue;
            }
            if let FileJob::Pdf(id) = job {
                if let Some(lend) = self.pdf_lend(id) {
                    self.pdf_checked(id, check_pdf(lend));
                    n += 1;
                }
                self.work.done(&job, budget);
                continue;
            }
            let FileJob::Doc(id) = job else {
                self.work.done(&job, budget);
                continue;
            };
            if let Some(i) = self.doc_input(id) {
                let (i, r, back) = read_doc(i);
                self.doc_landed(i, r, back, None);
                n += 1;
            }
            self.work.done(&job, budget);
        }
        n
    }

    /// A live event of `lineage`'s, its envelope's `seq` with it: a final
    /// `ToolResult` is a Live form (§2), seen after the files took it.
    pub(crate) fn event(&mut self, lineage: &Lineage, cwd: &str, ev: &SessionEvent, ts: &str, seq: Option<u64>) {
        let key = lineage.session_key();
        self.files(lineage, cwd);
        let f = self.files.get_mut(&key).expect("made");
        f.event(ev, ts, &mut self.store);
        match ev {
            SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolResult { tool_id, result }) } => {
                self.live(lineage, tool_id, result, seq);
            }
            SessionEvent::Stream {
                event:
                    StreamEvent::Llm(LlmEvent::ToolUse { tool_id, .. } | LlmEvent::ToolQueued { tool_id } | LlmEvent::ToolStarted { tool_id }),
            } => self.heard.open(lineage.retained_id(), tool_id),
            _ => {}
        }
        self.sweep_outputs();
    }

    /// A live final `result` of `call`, with its envelope's `seq`.
    fn live(&mut self, lineage: &Lineage, call: &str, result: &str, seq: Option<u64>) {
        let ok = eligible(self.files.get(&lineage.session_key()), call, result.len());
        self.capture(lineage, call, At::Live { seq }, ResultText::str(result), ok, false);
    }

    /// An attach: its snapshot is the whole history, so a re-attach (a
    /// reload) folds it anew, never on top of what was folded.
    pub(crate) fn attach(&mut self, lineage: &Lineage, a: &mut Attached) {
        let key = lineage.session_key();
        let cwd = a.meta.cwd.clone().unwrap_or_default();
        // Its daemon's life first, before anything of its replay: another
        // one's Live fences mean nothing here (§4 rule 4).
        self.retained.set_life(life_of(&a.daemon));
        self.reopen(lineage, &cwd);
        let f = self.files.get_mut(&key).expect("made");
        f.attach(a, &mut self.store, &mut self.doc_jobs, &mut self.work);
        // The reader's proof of the snapshot's history, made before the
        // transcript took its text (`take_attached` borrows it).
        let proof = a.hashed.as_ref().map(synaps_client::history::Hashed::proof);
        self.retained_fold(lineage, &a.conversation.api_messages, proof.as_ref());
        // Then the ring's Live finals, each with its `seq` (T4: History
        // first, `wirefiles.rs`'s order).
        for env in &a.replay {
            if let Ok(SessionEvent::Stream { event: StreamEvent::Llm(LlmEvent::ToolResult { tool_id, result }) }) = env.decode() {
                self.live(lineage, &tool_id, &result, Some(env.seq));
            }
        }
        self.sweep_outputs();
        self.drop_doc_inputs();
        self.queue_docs();
    }

    /// Every index's path keys with their newest sightings ([`Sighting`]).
    pub(crate) fn sightings(&self) -> Vec<Sighting> {
        let mut out = Vec::new();
        for f in self.files.values() {
            f.sightings(&self.store, &mut out);
        }
        out
    }

    /// Whether `key` is a path of `lineage`'s index, if it's here.
    pub(crate) fn has(&self, lineage: &Lineage, key: &PathKey) -> bool {
        self.files.get(&lineage.session_key()).is_some_and(|f| f.lineage == *lineage && f.has(key))
    }

    /// Document `key` of `lineage`'s history, if it's here and held: never
    /// found by a path.
    pub(crate) fn doc(&self, lineage: &Lineage, key: &DocKey) -> Option<Doc> {
        let f = self.files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage)?;
        let mut d = f.docs.get(key)?.clone();
        // What the ledger let go of is gone.
        if d.text.id().is_some_and(|id| !self.store.contains(id)) {
            d.text = Held::None;
        }
        match d.pdf {
            // Being checked: its copy's verdict decides (§7).
            Some(PdfState::Checking { job, old: Some(id) }) if !self.store.contains(id) => {
                d.pdf = Some(PdfState::Checking { job, old: None });
            }
            Some(s) if s.source().is_some_and(|id| !self.store.contains(id)) => d.pdf = Some(PdfState::Evicted),
            _ => {}
        }
        Some(d)
    }

    /// Row `key.row`'s `text` kept for a tab (its message's time `at`):
    /// its row's own string, shared, whole whatever its length (nothing is
    /// copied: [`SourceStore::admit_shared`]), or, with no room for it in
    /// the window's ledger, not at all, the tab saying so. Kept once: its
    /// key's again is the same. `false`: no index of `lineage`.
    pub(crate) fn keep_text(&mut self, lineage: &Lineage, key: TextKey, text: Arc<str>, at: Option<Arc<str>>) -> bool {
        let Some(f) = self.files.get_mut(&lineage.session_key()).filter(|f| f.lineage == *lineage) else { return false };
        let store = &mut self.store;
        // Kept already, and still: nothing more (a refusal is asked again).
        if f.texts.get(&key).and_then(|t| t.text.id()).is_some_and(|id| store.contains(id)) {
            return true;
        }
        let len = text.len();
        let held = if store.admit_shared(len) { Held::Kept(store.hold(vec![text], lineage)) } else { Held::Refused(Refused::NoRoom, len) };
        f.kept_texts += 1;
        if let Some(old) = f.texts.insert(key, Text { text: held, at, kept: f.kept_texts })
            && let Some(id) = old.text.id()
        {
            store.drop_row(id);
        }
        // At most [`TEXTS_MAX`]: the one kept longest goes.
        while f.texts.len() > TEXTS_MAX {
            let Some(oldest) = f.texts.iter().min_by_key(|(_, t)| t.kept).map(|(k, _)| *k) else { break };
            if let Some(id) = f.texts.remove(&oldest).and_then(|t| t.text.id()) {
                store.drop_row(id);
            }
        }
        // An output its room evicted leaves its entry and receipt now
        // (R203-03).
        self.sweep_outputs();
        true
    }

    /// The version a message's text kept for a tab is ([`Wire::keep_text`]):
    /// all of it, not kept (no room), or let go of by the ledger.
    pub(crate) fn text_version(&self, lineage: &Lineage, key: &TextKey) -> Option<Version> {
        let f = self.files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage)?;
        let t = f.texts.get(key)?;
        let content = match t.text {
            Held::Kept(id) if self.store.contains(id) => Content::Kept(id),
            Held::Refused(why, len) => Content::NotKept(why, len),
            _ => Content::Gone,
        };
        Some(Version {
            kind: Kind::Message,
            completeness: Completeness::Complete,
            status: Status::Latest,
            chain: vec![Arc::from(match key.worker {
                Some(w) => format!("text@w{w}/{}:{}:{:016x}", key.row, key.len, key.hash),
                None => format!("text@{}:{}:{:016x}", key.row, key.len, key.hash),
            })],
            at: t.at.clone(),
            content,
            lines: None,
            len: key.len,
            confirmed: None,
            seeds: false,
            edit: None,
        })
    }

    /// Documents `lineage`'s index holds (tests).
    #[cfg(test)]
    pub(crate) fn doc_count(&self, lineage: &Lineage) -> usize {
        self.files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage).map_or(0, Files::doc_count)
    }

    /// History messages `lineage`'s index has folded, if it's here.
    pub(crate) fn folded(&self, lineage: &Lineage) -> Option<u64> {
        self.files.get(&lineage.session_key()).filter(|f| f.lineage == *lineage).map(|f| f.fold.folded())
    }

    /// A session closed (or its history about to be replaced): its rows
    /// let go, when it changed what kept ([`Gone`]).
    pub(crate) fn closed(&mut self, endpoint: &Arc<str>, session: &Arc<str>) {
        if let Some(id) = self.files.get(&(endpoint.clone(), session.clone())).map(|f| f.lineage.retained_id()) {
            // Its retained outputs' receipts end with its index (§4 rule 7).
            self.close_retained(id);
        }
        self.close_keeping(endpoint, session, &HashSet::new());
        self.drop_doc_inputs();
    }

    /// [`Wire::closed`], `keep`'s sources still held (carried documents').
    fn close_keeping(&mut self, endpoint: &Arc<str>, session: &Arc<str>, keep: &HashSet<SourceId>) {
        if let Some(f) = self.files.remove(&(endpoint.clone(), session.clone())) {
            for (key, t) in f.changes() {
                self.gone.add(endpoint, session, key, t);
            }
            f.close(&mut self.store, keep);
        }
    }

    /// A path's versions in a session (`raw` as spelled there), other
    /// sessions' changes on the same endpoint in its walk ([`Files::view_key`]).
    #[cfg(test)]
    pub(crate) fn view(&mut self, lineage: &Lineage, raw: &str) -> FileView {
        let Some(cwd) = self.files.get(&lineage.session_key()).map(|f| f.cwd.clone()) else { return FileView::default() };
        self.view_key(lineage, &PathKey::new(&cwd, raw))
    }

    /// A path's versions in a lineage, by its key ([`Wire::view`]).
    pub(crate) fn view_key(&mut self, lineage: &Lineage, key: &PathKey) -> FileView {
        let theirs = self.elsewhere(lineage, key);
        let Some(f) = self.files.get_mut(&lineage.session_key()).filter(|f| f.lineage == *lineage) else { return FileView::default() };
        f.view_key(key, &mut self.store, &mut self.work, &theirs)
    }

    /// Other sessions on `lineage`'s endpoint changing `key` (a change, as
    /// [`Files::touch`]), stamped or not, the earliest-ending first.
    fn elsewhere(&self, lineage: &Lineage, key: &PathKey) -> Vec<Theirs> {
        let mut out = Vec::new();
        for f in self.files.values().filter(|f| f.lineage.endpoint == lineage.endpoint && f.lineage.session != lineage.session) {
            // Their keys are their cwd's: the same file has the same key.
            out.extend(f.changes_of(key));
        }
        // Sessions gone: what they changed stays known.
        out.extend(self.gone.of(&lineage.endpoint, &lineage.session, key).cloned());
        out.sort_by_key(|t| (t.ran.to, t.ran.from));
        out
    }

    /// A tab opens a path at its newest version.
    #[cfg(test)]
    pub(crate) fn open(&mut self, lineage: &Lineage, raw: &str, shown: bool) -> Option<Pin> {
        let cwd = self.files.get(&lineage.session_key())?.cwd.clone();
        let key = PathKey::new(&cwd, raw);
        let view = self.view_key(lineage, &key);
        let v = view.newest()?;
        let source = match v.content {
            Content::Kept(id) => self.store.open(id, shown).then_some(id),
            _ => None,
        };
        Some(Pin { lineage: lineage.clone(), key, chain: v.chain.clone(), source, shown })
    }

    #[cfg(test)]
    pub(crate) fn close_tab(&mut self, pin: &Pin) {
        if let Some(id) = pin.source {
            self.store.close(id, pin.shown);
        }
    }

    /// What a tab's version is now: no current-state claim once its
    /// lineage is replaced or closed, or its text let go of.
    #[cfg(test)]
    pub(crate) fn pin_state(&mut self, pin: &Pin) -> PinState {
        match self.files.get(&pin.lineage.session_key()) {
            None => return PinState::Closed,
            Some(f) if f.lineage != pin.lineage => return PinState::Replaced,
            Some(_) => {}
        }
        let view = self.view_key(&pin.lineage, &pin.key);
        match view.versions.iter().find(|v| v.chain == pin.chain) {
            Some(Version { content: Content::Gone, .. }) | None => PinState::Gone,
            Some(Version { status: Status::Latest, .. }) => PinState::Latest,
            Some(Version { status: Status::Stale(s), .. }) => PinState::Stale(s.clone()),
        }
    }
}

// ── honest lines ──────────────────────────────────────────────────────

/// A time as a line shows it (`14:02`): the caller's clock (local, in the desk).
pub(crate) type Clock<'a> = &'a dyn Fn(&str) -> Option<String>;

fn hhmm(at: Option<&Arc<str>>, clock: Clock<'_>) -> Option<String> {
    at.and_then(|a| clock(a))
}

/// `1,204`.
pub(crate) fn grouped(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `8 MiB`, `812 KiB`, `512 B`.
pub(crate) fn size(n: usize) -> String {
    match n {
        n if n >= 1 << 20 && n % (1 << 20) == 0 => format!("{} MiB", n >> 20),
        n if n >= 1 << 20 => format!("{:.1} MiB", n as f64 / f64::from(1 << 20)),
        n if n >= 1 << 10 => format!("{} KiB", n >> 10),
        n => format!("{n} B"),
    }
}

/// The spans a read showed: `1–500`, `1–120, 481–1,204`.
pub(crate) fn spans(l: &ReadLines) -> String {
    l.spans
        .iter()
        .map(|s| if s.count == 1 { grouped(s.first) } else { format!("{}–{}", grouped(s.first), grouped(s.last())) })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A wire PDF's check (`p3b-source.md` §4 step 4), off the UI thread: its
/// base64 decoded once, strictly, its exact length and its sum, nothing
/// kept; its lend let go of before it answers (waking its window's sweep).
pub(crate) fn check_pdf(lend: Lend) -> Read {
    let r = docs::read(lend.text(), true, None);
    drop(lend);
    r
}

/// A replace's copy's check (`p3b-source.md` §7), off the UI thread: read
/// once, as [`check_pdf`] reads; the copy handed back to land, its charge
/// with it (dropped wherever it's dropped).
pub(crate) fn check_pdf_copy(i: PdfInput) -> (PdfInput, Read) {
    let r = docs::read(&i.src, true, None);
    (i, r)
}

/// A document job's work, off the UI thread: its source read once
/// ([`docs::read`]); handed back when what was folded again isn't what
/// was held, to be read for its own.
pub(crate) fn read_doc(mut i: DocInput) -> (DocInput, Read, Option<String>) {
    let keep = i.expect.is_none().then_some(i.keep);
    let r = docs::read(&i.src, i.base64, keep);
    // Its source goes here, off the UI thread, unless it's read again.
    let src = std::mem::take(&mut i.src);
    let back = i.expect.filter(|&sum| sum != r.sum).map(|_| src);
    (i, r, back)
}

/// A text document's version (§3.4 `Document`): complete as received,
/// latest (nothing on the wire changes a document), its text if kept.
/// `None` for any other kind: a PDF never reaches a text view.
pub(crate) fn doc_version(d: &Doc) -> Option<Version> {
    if d.chip.kind != DocKind::Text || d.reading() {
        return None;
    }
    let (completeness, content) = match d.text {
        Held::Kept(id) => (Completeness::Complete, Content::Kept(id)),
        Held::Excerpt(id, _) => (Completeness::Excerpt, Content::Kept(id)),
        Held::Refused(why, len) => (Completeness::Complete, Content::NotKept(why, len)),
        // Let go of by the ledger.
        Held::None => (Completeness::Complete, Content::Gone),
    };
    let k = d.chip.key;
    Some(Version {
        kind: Kind::Document,
        completeness,
        status: Status::Latest,
        chain: vec![Arc::from(format!("doc@{}#{}:{:016x}", k.message, k.block, k.hash))],
        at: d.at.clone(),
        content,
        lines: None,
        len: d.chip.len,
        confirmed: None,
        seeds: false,
        edit: None,
    })
}

/// A version's caption (§3.4): what it is, never "current" or "on disk".
pub(crate) fn caption(v: &Version, clock: Clock<'_>) -> String {
    let mut parts: Vec<String> = Vec::new();
    match v.kind {
        Kind::ReadSnapshot => match (&v.lines, v.completeness) {
            (Some(l), Completeness::Complete) => {
                parts.push("read snapshot".into());
                parts.push(format!("{} lines", grouped(l.shown())));
            }
            (Some(l), _) if !l.spans.is_empty() => {
                let of = l.total.map(|t| format!(" of {}", grouped(t))).unwrap_or_default();
                parts.push(format!("lines {}{of}", spans(l)));
                parts.push("read snapshot".into());
            }
            // No lines and complete: an empty file.
            (None, Completeness::Complete) => {
                parts.push("read snapshot".into());
                parts.push("empty file".into());
            }
            _ => parts.push("read snapshot".into()),
        },
        Kind::WritePayload => {
            parts.push("write payload".into());
            parts.push("reported successful".into());
        }
        Kind::EditProjection => {
            parts.push("reconstructed from tool inputs".into());
            parts.push("disk state unverified".into());
        }
        // `attachment · sent 14:00`: its message's time.
        Kind::Document => {
            parts.push("attachment".into());
            if let Some(t) = hhmm(v.at.as_ref(), clock) {
                parts.push(format!("sent {t}"));
            }
        }
        // `message text · 14:00`.
        Kind::Message => parts.push("message text".into()),
        // Its tab says its own ([`output_caption`]).
        Kind::Output => parts.push("retained output".into()),
    }
    if v.completeness == Completeness::Excerpt {
        parts.push(format!("excerpt: the first {} of {}", size(FILE_PAYLOAD_MAX), size(v.len)));
    }
    if let Some(t) = hhmm(v.at.as_ref(), clock).filter(|_| v.kind != Kind::Document) {
        parts.push(t);
    }
    if let Some(t) = hhmm(v.confirmed.as_ref(), clock) {
        parts.push(format!("confirmed {t} (as that read showed it)"));
    }
    parts.join(" · ")
}

/// A retained output's caption (§6): its source, how its call ended (its
/// row's words; nothing when no marker was recognized), its extent as
/// its framing says it, the command's own stop, this desk's cut, and what
/// its receipt adds (the live representation refused beside History, T4;
/// two results, T2). Parts joined by ` · `; exact counts where a cut is
/// said.
pub(crate) fn output_caption(o: &Output, conflict: bool, upgrade_refused: bool) -> String {
    let mut parts: Vec<String> = vec![source_words(o.form).into()];
    parts.extend(outcome_words(o));
    parts.extend(extent_words(o));
    if o.kept < o.received {
        parts.push(format!("this desk kept the first {} bytes", grouped(o.kept as u64)));
    }
    if upgrade_refused {
        parts.push(OUTPUT_UPGRADE_REFUSED.into());
    }
    if conflict {
        parts.push(OUTPUT_CONFLICT.into());
    }
    parts.join(" · ")
}

/// Its source's words (§6): the lane that delivered it.
fn source_words(form: Form) -> &'static str {
    match form {
        Form::Live => "final result as the daemon reported it",
        Form::History => "the model's copy",
        Form::Row => "the call's whole result, as its row holds it",
    }
}

/// How its call ended, in its caption (§6): nothing when no marker was
/// recognized (the classifier's default, not a success: it claims none), nor
/// a stop at its limit its framing says already; else [`ended_words`].
fn outcome_words(o: &Output) -> Option<String> {
    match o.outcome.of {
        ToolOutcome::Ok => None,
        ToolOutcome::Unknown if o.framing.stopped.is_some() => None,
        _ => Some(ended_words(o)),
    }
}

/// How its call ended, as its row says it (`failed`, `denied`,
/// `cancelled`, `stopped at output limit`; with none of those recognized,
/// [`OUTCOME_UNRECOGNIZED`], never `ok`), a cancel's with its
/// output [`CANCELLED_OUTPUT`].
fn ended_words(o: &Output) -> String {
    match o.outcome.of {
        ToolOutcome::Cancelled if !o.outcome.alone => CANCELLED_OUTPUT.into(),
        of => crate::glyph::call(Some(of.status()), false, false).1.map_or_else(|| OUTCOME_UNRECOGNIZED.into(), str::to_lowercase),
    }
}

/// Its extent as its framing says it, and the command's own stop (§6).
fn extent_words(o: &Output) -> Vec<String> {
    use synaps_client::transcript::framing::{Extent, Scope};
    let g = |n: usize| grouped(n as u64);
    let mut parts = Vec::new();
    match &o.framing.extent {
        Extent::NoneRecognised => parts.push(size(o.received)),
        Extent::Unknown => parts.push(format!("{} bytes retained · original extent unknown", g(o.kept))),
        Extent::Cut(c) => parts.push(match c.scope {
            Scope::AfterHook => format!("first {} of {} bytes", g(c.kept), g(c.of)),
            Scope::HistoryCutInput => format!("first {} bytes · original extent unknown", g(c.kept)),
            Scope::Preview => {
                format!("first {} of {} bytes the daemon previewed · the output may have been longer", g(c.kept), g(c.of))
            }
            Scope::Journal => format!("first {} bytes of what the journal got", g(c.kept)),
        }),
        Extent::HeadTail(h) => {
            parts.push(format!(
                "head and tail · lines {}–{} of {} partly or wholly omitted · the daemon recorded a spill file; not read by this desk",
                g(*h.omitted.start()),
                g(*h.omitted.end()),
                g(h.lines)
            ));
            if let Some(c) = h.spill_cap {
                parts.push(format!("it recorded keeping the first {} bytes in it", g(c)));
            }
        }
    }
    if let Some(n) = o.framing.stopped {
        parts.push(format!("the command was stopped at its output limit ({} bytes)", g(n)));
    }
    parts
}

/// A retained output's info card (§8, DESIGN §7.8): its facts, a plain
/// line each, and the tooltip its source has (Live's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OutputCard {
    pub(crate) facts: Vec<(&'static str, String)>,
    pub(crate) tip: Option<&'static str>,
}

/// Its info card (§8): its source; History's, what became of its live
/// result, only as far as its receipt (`live`, its Live state) or what was
/// heard of it says (refused, T4; short for its row, T3; heard start and
/// none came, with a gap if one came while it was open, T8; else
/// nothing); how its call ended; its extent; the daemon's history note's
/// own numbers, scoped; and the bytes received and kept (this desk's
/// cut). From its entry and its receipt only: no text read.
pub(crate) fn output_card(o: &Output, live: Option<receipts::State>) -> OutputCard {
    use receipts::State;
    use synaps_client::transcript::framing::{Extent, Scope};
    let g = |n: usize| grouped(n as u64);
    let mut facts = vec![("Source", source_words(o.form).to_string())];
    if o.form == Form::History {
        let words = match (live, o.heard) {
            (Some(State::Refused), _) => Some(OUTPUT_UPGRADE_REFUSED.into()),
            (Some(State::Short), _) | (_, Heard::Short) => Some(LIVE_SHORT.into()),
            (_, Heard::Gap) => Some(format!("{LIVE_UNAVAILABLE} · {LIVE_GAP}")),
            (_, Heard::NoResult) => Some(LIVE_UNAVAILABLE.into()),
            _ => None,
        };
        facts.extend(words.map(|w| ("Live result", w)));
    }
    facts.push(("Outcome", ended_words(o)));
    facts.push(("Extent", extent_words(o).join(" · ")));
    if let Extent::Cut(c) = &o.framing.extent
        && matches!(c.scope, Scope::HistoryCutInput)
    {
        facts.push((
            "Note",
            format!(
                "the daemon's history note: kept {} of {} bytes of the text it was given, which may already have been cut",
                g(c.kept),
                g(c.of)
            ),
        ));
    }
    facts.push(("Received", format!("{} bytes", g(o.received))));
    let kept =
        if o.kept < o.received { format!("the first {} bytes: this desk's cut", g(o.kept)) } else { format!("all {} bytes", g(o.kept)) };
    facts.push(("Kept", kept));
    OutputCard { facts, tip: (o.form == Form::Live).then_some(LIVE_TIP) }
}

/// Why a call's retained output isn't kept (§6), as its receipt `r` says:
/// a read's never is one; evicted, refused, or first seen rebased; else
/// nothing more is known.
fn output_state(r: Option<&receipts::Receipt>, read: bool) -> &'static str {
    use receipts::State;
    if read {
        return OUTPUT_READ;
    }
    let states = r.map(|r| [Form::Live, Form::History, Form::Row].map(|f| r.state(f))).unwrap_or([State::Unseen; 3]);
    if states.contains(&State::Evicted) {
        OUTPUT_EVICTED
    } else if states.contains(&State::Refused) {
        OUTPUT_REFUSED
    } else if states.contains(&State::Rebased) {
        OUTPUT_REBASED
    } else {
        OUTPUT_NOT_KEPT
    }
}

/// A stale version's line (§3.6), `None` when it is the latest.
pub(crate) fn stale_line(v: &Version, clock: Clock<'_>) -> Option<String> {
    let Status::Stale(why) = &v.status else { return None };
    let when = hhmm(v.at.as_ref(), clock).map(|t| format!(" ({t})")).unwrap_or_default();
    let at = |a: &Option<Arc<str>>| hhmm(a.as_ref(), clock).map(|t| format!(" at {t}")).unwrap_or_default();
    let reason = match why {
        Stale::Changed { by: Cause::Edit, at: a } => format!("edited{}", at(a)),
        Stale::Changed { by, at: a } => format!("changed after it by {}{}", cause_words(*by), at(a)),
        Stale::Mismatch { .. } => "this edit doesn't match the version shown: the file changed in a way the desk didn't see".into(),
        Stale::Order { changes } => format!("{changes} changes in one step; the order they ran in isn't known"),
        Stale::Failed { at: a } => format!("multi_edit{} may have changed it before the operation failed", at(a)),
        Stale::Unsure { by, at: a } => format!("{}{} may or may not have landed", cause_words(*by), at(a)),
        Stale::Elsewhere { at: a } => format!("changed in another session{}", at(a)),
    };
    Some(format!("older snapshot{when} · {reason}"))
}

fn cause_words(c: Cause) -> String {
    match c {
        Cause::Write => "write".into(),
        Cause::Edit => "edit".into(),
        Cause::MultiEdit => "multi_edit".into(),
        Cause::Shell(tool, verb) => format!("{tool}: {verb} …"),
    }
}

/// What a version can't show (§3.6): its gap, its range, its text not kept.
pub(crate) fn content_line(v: &Version) -> Option<String> {
    match v.content {
        Content::NotKept(Refused::OverMax, _) => return Some(format!("not kept: over {}", size(FILE_PAYLOAD_MAX))),
        Content::NotKept(Refused::NoRoom, _) => return Some("not kept: too large with the other open files".into()),
        Content::Lost => return Some(NOT_KEPT_HISTORY.into()),
        Content::Gone => return Some(EVICTED.into()),
        Content::Kept(_) | Content::Empty => {}
    }
    let l = v.lines.as_ref()?;
    if let Some((a, b)) = l.gap {
        let gap = if a == b { format!("line {} wasn't", grouped(a)) } else { format!("lines {}–{} weren't", grouped(a), grouped(b)) };
        return Some(format!("{gap} sent: the read sent its head and tail"));
    }
    if v.completeness == Completeness::Partial {
        let of = l.total.map(|t| format!(" (of {})", grouped(t))).unwrap_or_default();
        return Some(match l.spans.as_slice() {
            [] => format!("no lines were read{of}"),
            [s] if s.count == 1 => format!("only line {} was read{of}", spans(l)),
            _ => format!("only lines {} were read{of}", spans(l)),
        });
    }
    None
}

/// An attempt's line (§3.6); `path` for a PDF's added sentence.
pub(crate) fn attempt_line(a: &Attempt, path: &str) -> Option<String> {
    Some(match a {
        Attempt::ReadFailed(said) => format!("the agent's read failed: {said}"),
        Attempt::Binary => {
            let pdf = std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            let more = if pdf { " It opens here when it's attached, or (when available) from this machine." } else { "" };
            format!("a read of this file sends no bytes: Synaps reads text and images.{more}")
        }
        Attempt::Unrecognized(_) => UNRECOGNIZED.into(),
        Attempt::NoLines => "no lines in that range".into(),
        Attempt::Dropped => NOT_KEPT_HISTORY.into(),
        Attempt::NotRun | Attempt::Unchanged => return None,
    })
}

#[cfg(test)]
#[path = "wirefiles_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "wirefiles_pdf_tests.rs"]
mod pdf_tests;

#[cfg(test)]
#[path = "wirefiles_pdf_fold_tests.rs"]
mod pdf_fold_tests;
