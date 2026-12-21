//! The find bar (Ctrl+F; Cmd+F on macOS): find in the focused pane, over
//! the transcript it shows ([`crate::find`] searches it).
//!
//! VS Code's, in the house look (square, the palette's colours): at the
//! pane's top right over the transcript, drawn over it (no row moves):
//! the query, `3 of 17` or `No results`, previous and next, and the case,
//! whole word and regex toggles (Alt+C, Alt+W, Alt+R; Cmd+Alt+ on
//! macOS, where Alt+C types a letter). Enter / F3 go to the next match,
//! Shift+Enter / Shift+F3 to the previous one, round the ends; Esc closes
//! it and gives the keys back to what had them; Ctrl+F again selects the
//! query. Opened with text selected in the transcript, that is the query.
//!
//! Each pane has its own ([`Pane::search`]): its query and toggles stay
//! through its tab switches, and are searched again over the transcript
//! each tab shows. Every match is lit (a background behind its glyphs:
//! no row changes height), the current one in the accent; going to one
//! scrolls the least that shows it. A match in a call's closed body, a
//! folded run or a command's folded answer opens it while it is the
//! current one, and folds it again once it isn't, unless the user opened
//! it. At rest, open, the bar asks for no frame.
//!
//! [`Pane::search`]: crate::pane::Pane::search

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use gpui_kit::base::TextViewState;
use gpui_kit::base::text::RangeHighlight;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use synaps_client::transcript::{Item, ItemKind};

use crate::app::{AppView, RowCache, mono};
use crate::find::{self, Entry, Found, Hit, Hits, Mark, Opts, Query, Slot, Toggle};
use crate::fonts::{self, TextPx as _};
use crate::pane::PaneId;
use crate::render_policy::Plan;
use crate::theme::{self, Metrics, Palette};
use crate::turns::Kind;

actions!(synaps_desktop, [FindInPane, FindNext, FindPrev, FindClose, FindCase, FindWord, FindRegex]);

/// The bar's key context: its keys act only while it has them.
pub(crate) const FIND_CTX: &str = "PaneFind";

/// A match in a markdown row whose parse has not landed waits this long
/// for it to be shown; then the reveal is dropped (the row itself shown).
const MD_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The bar's top, inside the pane's list.
const BAR_TOP: f32 = 6.;

/// The bar's height.
fn bar_h(m: &Metrics) -> f32 {
    (24. * m.r).round().max(22.)
}

/// How far the bar's right edge is from the pane's: clear of the rows'
/// times where they end the column (labels inline: a time at the column's
/// right end), else the scrollbar's room.
fn bar_right(lay: crate::turns::Layout, m: &Metrics) -> f32 {
    if lay.hang { 18. } else { (lay.right + crate::turns::text_w(5, 0.6 * m.meta) + 8.).max(18.) }
}

/// How far down the list the bar reaches, a little room under it: a match
/// shown is never under it.
fn bar_clear(m: &Metrics) -> f32 {
    BAR_TOP + bar_h(m) + 4. + 4.
}

/// Find: Ctrl+F, Cmd+F on macOS. On Linux and Windows it is the kit
/// input's Ctrl+F (its search) no more: find wins there, in the composer
/// too. On macOS the input keeps Ctrl+F (forward a character).
pub(crate) const fn find_key(mac: bool) -> &'static str {
    if mac { "cmd-f" } else { "ctrl-f" }
}

/// What a key in the bar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarKey {
    Next,
    Prev,
    Close,
    Flip(Toggle),
}

/// The bar's own keys (Enter and Shift+Enter are its field's): F3 and
/// Shift+F3, Esc, and the toggles, Alt+C / W / R (VS Code's; Cmd+Alt on
/// macOS, where Option+C types `ç`).
pub(crate) const fn bar_keys(mac: bool) -> [(&'static str, BarKey); 6] {
    use BarKey::*;
    if mac {
        [
            ("f3", Next),
            ("shift-f3", Prev),
            ("escape", Close),
            ("cmd-alt-c", Flip(Toggle::Case)),
            ("cmd-alt-w", Flip(Toggle::Word)),
            ("cmd-alt-r", Flip(Toggle::Regex)),
        ]
    } else {
        [
            ("f3", Next),
            ("shift-f3", Prev),
            ("escape", Close),
            ("alt-c", Flip(Toggle::Case)),
            ("alt-w", Flip(Toggle::Word)),
            ("alt-r", Flip(Toggle::Regex)),
        ]
    }
}

/// The toggles' keys as their tooltips spell them.
const fn toggle_key(t: Toggle) -> &'static str {
    match (cfg!(target_os = "macos"), t) {
        (true, Toggle::Case) => "⌘⌥C",
        (true, Toggle::Word) => "⌘⌥W",
        (true, Toggle::Regex) => "⌘⌥R",
        (false, Toggle::Case) => "Alt+C",
        (false, Toggle::Word) => "Alt+W",
        (false, Toggle::Regex) => "Alt+R",
    }
}

/// Find's bindings: its key with no context, which GPUI ranks as the
/// deepest context's, bound after the kit input's own (later wins at a
/// depth), so the composer and every field open find too; the bar's keys
/// in [`FIND_CTX`].
pub(crate) fn bind(keys: &mut Vec<KeyBinding>, mac: bool) {
    keys.push(KeyBinding::new(find_key(mac), FindInPane, None));
    for (k, what) in bar_keys(mac) {
        let ctx = Some(FIND_CTX);
        keys.push(match what {
            BarKey::Next => KeyBinding::new(k, FindNext, ctx),
            BarKey::Prev => KeyBinding::new(k, FindPrev, ctx),
            BarKey::Close => KeyBinding::new(k, FindClose, ctx),
            BarKey::Flip(Toggle::Case) => KeyBinding::new(k, FindCase, ctx),
            BarKey::Flip(Toggle::Word) => KeyBinding::new(k, FindWord, ctx),
            BarKey::Flip(Toggle::Regex) => KeyBinding::new(k, FindRegex, ctx),
        });
    }
}

/// What find opened for the current match, to fold again once it moves
/// on: a body (its toggle as it was), a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Forced {
    pub(crate) body: Option<(u64, (bool, Option<bool>))>,
    pub(crate) run: Option<u64>,
}

/// Where the current match's line was drawn (window y, top and bottom).
pub(crate) type Spot = Rc<Cell<Option<(f32, f32)>>>;

/// Each pane's find gets a number of its own, never handed out twice: a
/// search's callbacks know the pane they were for (a pane's id is handed
/// out again once it closes).
static TOKENS: AtomicU64 = AtomicU64::new(1);

/// A search in flight: dropped, it stops.
struct Job {
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// One entry to search: its place, itself, and what it was (its matches
/// then) when it changed.
pub(crate) type Work = (usize, Arc<Entry>, Option<(Arc<Entry>, Arc<[Hit]>)>);

/// A part of a search's answer: entries searched, each with its matches;
/// whether it filled [`find::MAX_HITS`], or ran out of [`find::MAX_SEARCH`];
/// whether it was the last part.
pub(crate) struct Batch {
    pub(crate) items: Vec<(usize, Arc<Entry>, Arc<[Hit]>)>,
    pub(crate) full: bool,
    pub(crate) spent: bool,
    pub(crate) done: bool,
}

/// What a search hands the UI thread: its query compiled, then its parts.
enum Part {
    Query(Query),
    Batch(Batch),
}

/// The next part of a search over `work` from `*at`: about
/// [`find::CHUNK_BYTES`] of text, at most `*room` matches (both moved on).
/// An entry is searched within one part; the budget's cancel is checked at
/// every try of the pattern, inside it.
pub(crate) fn chunk(
    m: &find::Matcher,
    work: &[Work],
    at: &mut usize,
    room: &mut usize,
    budget: &find::Budget,
    read: &AtomicUsize,
) -> Batch {
    let mut items = Vec::new();
    let mut bytes = 0;
    let stop = |items, full, spent| Batch { items, full, spent, done: true };
    while *at < work.len() && bytes < find::CHUNK_BYTES {
        if budget.cancel.load(Ordering::Relaxed) {
            return stop(items, false, false);
        }
        let (ix, e, was) = &work[*at];
        *at += 1;
        let mut out = Vec::new();
        let (ended, n) = match was {
            Some((old, hits)) => find::search_again(m, old, hits, e, &mut out, *room, budget),
            None => (find::search_entry(m, e, &mut out, *room, budget), e.bytes()),
        };
        if ended == find::Ended::Cancelled {
            return stop(items, false, false);
        }
        bytes += n.max(1);
        read.fetch_add(n, Ordering::Relaxed);
        // Filled only full: a search stopped short of its room would find
        // the same again, short, each time the bound's recovery tried.
        debug_assert!(ended != find::Ended::Filled || out.len() >= *room, "filled at {} of {}", out.len(), *room);
        *room = room.saturating_sub(out.len());
        items.push((*ix, e.clone(), Arc::from(out)));
        match ended {
            find::Ended::Filled => return stop(items, true, false),
            find::Ended::Spent => return stop(items, false, true),
            _ => {}
        }
    }
    Batch { items, full: false, spent: false, done: *at >= work.len() }
}

/// A markdown row's reveal, ready to hand its view: handed at the start of
/// the next frame ([`AppView::find_sync`]), so the view carries it out in
/// that same frame's layout and no obsolete one is ever left with it.
#[derive(Clone, Debug)]
pub(crate) struct MdReveal {
    id: u64,
    /// The entry it was asked for in (an entry taken again since is of
    /// other text: the reveal is asked for again, of it).
    entry: Arc<Entry>,
    /// The match, in the entry's text.
    source: Range<usize>,
    text: SharedString,
    /// The reveal it is of ([`PaneFind::reveal_seq`]).
    seq: u64,
}

/// `r`, a range of `text` (the entry's string), in the markdown view's
/// last parse (`rendered`): only where the text it parsed is the same up
/// to the range's end (a parse still to land is of other text).
/// `r`, a range of the searched `text`, in what a markdown view drew of it:
/// through its row's plan ([`crate::render_policy::Plan::map`]: the
/// allowlist may have rewritten its text), where its parse is of that text.
fn rendered_range(
    rendered: &gpui_kit::base::text::RenderedText,
    text: &str,
    r: Range<usize>,
    plan: Option<&Plan>,
    linked: Option<&crate::filelinks::Linked>,
) -> Option<Range<usize>> {
    // Through its links to files first ([`crate::filelinks`]): the text its
    // plan was made of.
    let (text, r) = linked.map_or((text, r.clone()), |l| (&*l.text, l.layer.map(r)));
    let (text, r) = plan.map_or((text, r.clone()), |p| (p.source(text), p.map(r)));
    let common = common_prefix(rendered.source(), text);
    (r.end <= common).then(|| rendered.range_for_source(r)).flatten()
}

/// How far the parsed `src` and the searched `text` are the same: all of
/// the shorter, when the other starts with it (an append still to parse);
/// else nothing.
fn common_prefix(src: &str, text: &str) -> usize {
    let (short, long) = if src.len() <= text.len() { (src, text) } else { (text, src) };
    if long.as_bytes().starts_with(short.as_bytes()) { short.len() } else { 0 }
}

/// Where a new query's first match is looked for from: the current
/// match's place, else the top row's item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    entry: usize,
    field: u8,
    start: u32,
}

/// A pane's find.
pub(crate) struct PaneFind {
    /// This pane's own number ([`TOKENS`]): a callback for another pane
    /// that got this one's id finds a different number.
    token: u64,
    /// Bumped as each search starts and as find's searches are retired (a
    /// list left, the pane closed): a callback of an earlier one acts on
    /// nothing.
    job_gen: u64,
    pub(crate) open: bool,
    pub(crate) input: Option<Entity<InputState>>,
    subs: Vec<Subscription>,
    pub(crate) opts: Opts,
    pub(crate) query: Query,
    /// The query's text as compiled.
    text: String,
    /// The transcript's items as find reads them, one an item.
    pub(crate) corpus: Vec<Arc<Entry>>,
    ids: HashMap<u64, usize>,
    pub(crate) hits: Hits,
    /// The current match, by identity.
    pub(crate) cur: Option<Mark>,
    /// Bumped whenever a match or the current one changes: the markdown
    /// rows' lit ranges are of a generation ([`PaneFind::painted`]).
    pub(crate) epoch: u64,
    /// A markdown row's view and the generation (and text) its ranges were
    /// last set for, by item id: set again only when they differ.
    pub(crate) painted: RefCell<HashMap<u64, (EntityId, u64)>>,
    /// The list the corpus was taken from ([`crate::pane::Pane::list_gen`]).
    list_gen: u64,
    /// The transcript changed from this item on and the corpus is still to
    /// be taken again from there (it is, before the next frame draws).
    pub(crate) dirty: Option<usize>,
    /// Entries changed (taken again, their matches hidden but those they
    /// still have): a search of them is due, at most every
    /// [`find::STREAM_WAIT`].
    stale: bool,
    due: Option<Task<()>>,
    job: Option<Job>,
    /// Tests: the UI thread's time in the parts' landings.
    #[cfg(test)]
    pub(crate) landed: std::time::Duration,
    /// Tests: each part of this pane's searches waits for a message here
    /// (all of them once its sender goes): landings in the order a test
    /// sets.
    #[cfg(test)]
    pub(crate) gate: Option<async_channel::Receiver<()>>,
    /// Tests: no reveal carried out while set, as no frame comes between a
    /// change and the display's next refresh in the app (a test's change
    /// draws its frame there and then).
    #[cfg(test)]
    pub(crate) held: bool,
    /// A new query: its first match from here goes current, and is shown.
    want: Option<Anchor>,
    /// What had the keys when it opened.
    back: Option<FocusHandle>,
    pub(crate) forced: Forced,
    /// The call whose body draws its input (it holds the current match).
    pub(crate) input_shown: Option<u64>,
    /// Find itself is folding or unfolding (its own toggles are not the
    /// user's).
    pub(crate) toggling: bool,
    /// The current match is to be shown (the user went to it); the frames
    /// tried so far.
    pub(crate) reveal: Option<u8>,
    /// When it was asked for (a markdown row's parse waited for at most
    /// [`MD_WAIT`]).
    reveal_at: Option<std::time::Instant>,
    /// Bumped whenever the reveal is asked for or dropped: a markdown
    /// reveal of an earlier one is never handed over.
    reveal_seq: u64,
    /// A markdown row's reveal to hand its view at the next frame.
    md: Option<MdReveal>,
    /// A markdown reveal handed over this frame (its reveal, its item):
    /// after the frame's layout, its line shown, or its view let go.
    md_check: Option<(u64, u64)>,
    /// Where that reveal's line was laid out this frame (window
    /// coordinates), as its view asked the list to scroll to it
    /// ([`LineCatch`]).
    md_line: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Tests: the field's changes search nothing (the bench's baseline).
    #[cfg(test)]
    pub(crate) mute: bool,
    /// Tests: the time of the searches started while it is set (else
    /// [`find::MAX_SEARCH`]).
    #[cfg(test)]
    pub(crate) spend: Option<std::time::Duration>,
    /// Where the current match's line was drawn this frame (window y, top
    /// and bottom), when it is in a row drawn as plain text.
    pub(crate) spot: Spot,
    /// Bytes searched so far, every search (the tests' measure).
    pub(crate) read: Arc<AtomicUsize>,
    /// Searches started (the tests' measure).
    pub(crate) jobs: usize,
}

impl Default for PaneFind {
    fn default() -> Self {
        PaneFind {
            token: TOKENS.fetch_add(1, Ordering::Relaxed),
            job_gen: 0,
            open: false,
            input: None,
            subs: Vec::new(),
            opts: Opts::default(),
            query: Query::Empty,
            text: String::new(),
            corpus: Vec::new(),
            ids: HashMap::new(),
            hits: Hits::default(),
            cur: None,
            epoch: 0,
            painted: RefCell::default(),
            list_gen: u64::MAX,
            dirty: None,
            stale: false,
            due: None,
            job: None,
            #[cfg(test)]
            landed: std::time::Duration::ZERO,
            #[cfg(test)]
            gate: None,
            #[cfg(test)]
            held: false,
            want: None,
            back: None,
            forced: Forced::default(),
            input_shown: None,
            toggling: false,
            reveal: None,
            reveal_at: None,
            reveal_seq: 0,
            md: None,
            md_check: None,
            md_line: Rc::default(),
            #[cfg(test)]
            mute: false,
            #[cfg(test)]
            spend: None,
            spot: Rc::default(),
            read: Arc::default(),
            jobs: 0,
        }
    }
}

impl PaneFind {
    /// Its field has the keys.
    pub(crate) fn holds(&self, window: &Window, cx: &App) -> bool {
        self.open && self.input.as_ref().is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window))
    }

    /// A search is still going.
    pub(crate) fn searching(&self) -> bool {
        self.job.is_some()
    }

    /// Tests: the search in flight taken out, still running (as a path that
    /// forgot to retire it would leave it).
    #[cfg(test)]
    pub(crate) fn take_job(&mut self) -> Option<Box<dyn std::any::Any>> {
        self.job.take().map(|j| Box::new(j) as Box<dyn std::any::Any>)
    }

    /// Tests: a markdown reveal is queued for the next frame's start.
    #[cfg(test)]
    pub(crate) fn md_queued(&self) -> bool {
        self.md.is_some()
    }

    /// Tests: item `id`'s entry.
    #[cfg(test)]
    pub(crate) fn place(&self, id: u64) -> Option<usize> {
        self.ids.get(&id).copied()
    }

    /// Tests: the search in flight's cancel flag.
    #[cfg(test)]
    pub(crate) fn job_cancel(&self) -> Option<Arc<AtomicBool>> {
        self.job.as_ref().map(|j| j.cancel.clone())
    }

    /// Where the current match is: its entry and its hit there.
    pub(crate) fn current(&self) -> Option<(usize, usize)> {
        let m = self.cur?;
        let &e = self.ids.get(&m.id)?;
        self.hits.locate(e, m).ok()
    }

    /// The bar's count.
    pub(crate) fn status(&self) -> SharedString {
        let ordinal = self.current().map(|at| self.hits.ordinal(at));
        find::status(&self.query, self.hits.total, self.hits.capped || self.hits.spent, self.hits.spent, ordinal, self.searching())
    }

    /// The reveal dropped (and any markdown one with it).
    fn unreveal(&mut self) {
        self.reveal = None;
        self.reveal_at = None;
        self.md = None;
        self.md_check = None;
        self.reveal_seq += 1;
    }

    /// Whether the current match is still a match (its entry's text may
    /// have changed under it, or a search left it short). Not one, its
    /// reveal is dropped ([`PaneFind::unreveal`]); it stays the place
    /// steps go from.
    fn live_cur(&mut self) -> bool {
        let live = self.current().is_some();
        if !live && (self.reveal.is_some() || self.md.is_some() || self.md_check.is_some()) {
            self.unreveal();
        }
        live
    }

    /// Every callback of find's searches made to act on nothing: the job
    /// and the wait dropped, the generation moved on, no first match
    /// wanted, nothing to reveal.
    fn retire(&mut self) {
        self.job = None;
        self.due = None;
        self.job_gen += 1;
        self.want = None;
        self.unreveal();
    }

    /// A callback of search `job_gen` of this pane (`token`), on the list
    /// it was for: still the one find has.
    pub(crate) fn owns(&self, token: u64, job_gen: u64, list_gen: u64) -> bool {
        self.open && self.token == token && self.job_gen == job_gen && self.list_gen == list_gen
    }

    /// Tests: what a callback of the search in flight is fenced by.
    #[cfg(test)]
    pub(crate) fn fence(&self) -> (u64, u64, u64) {
        (self.token, self.job_gen, self.list_gen)
    }

    /// Row `item`'s matches (its entry's, if it is item `id`'s), lit as
    /// drawn: `None` with none, or find closed.
    pub(crate) fn marks(&self, item: usize, id: u64) -> Option<Marks<'_>> {
        if !self.open {
            return None;
        }
        let e = self.corpus.get(item).filter(|e| e.id == id)?;
        let hits = self.hits.per.get(item)?.hits();
        let cur = self.cur.filter(|c| c.id == id).map(|c| (c.field, c.start));
        (!hits.is_empty() || cur.is_some()).then_some(Marks { entry: e, hits, cur })
    }

    /// [`PaneFind::marks`] of item `id`, wherever it is.
    pub(crate) fn marks_id(&self, id: u64) -> Option<Marks<'_>> {
        let &ix = self.ids.get(&id)?;
        self.marks(ix, id)
    }

    /// The transcript changed from item `from` on (a splice, a row's
    /// strings): its entries are searched again, at most every
    /// [`find::STREAM_WAIT`].
    pub(crate) fn dirty_from(&mut self, from: usize) {
        if self.open {
            self.dirty = Some(self.dirty.map_or(from, |d| d.min(from)));
        }
    }

    fn clear_hits(&mut self) {
        self.hits.per = vec![Found::none(); self.corpus.len()];
        self.hits.total = 0;
        self.hits.capped = false;
        self.hits.spent = false;
    }
}

/// One row's matches.
pub(crate) struct Marks<'a> {
    entry: &'a Entry,
    hits: &'a [Hit],
    cur: Option<(u8, u32)>,
}

impl Marks<'_> {
    /// Slot `slot`'s matches, each with whether it is the current one.
    pub(crate) fn of(&self, slot: Slot) -> Vec<(Range<usize>, bool)> {
        let Some((k, _)) = self.entry.field(slot) else { return Vec::new() };
        self.hits
            .iter()
            .filter(|h| h.field == k)
            .map(|h| (h.range.start as usize..h.range.end as usize, self.cur == Some((k, h.range.start))))
            .collect()
    }

    /// The current match is in slot `slot`.
    pub(crate) fn current_in(&self, slot: Slot) -> bool {
        self.entry.field(slot).is_some_and(|(k, _)| self.cur.is_some_and(|c| c.0 == k))
    }
}

/// A call's body's matches, as its well draws them: its input on top
/// while that holds the current match, its output's, each line's.
pub(crate) struct WellMarks<'a> {
    pub(crate) input: Option<AnyElement>,
    marks: Option<Marks<'a>>,
    spot: &'a Spot,
    p: Palette,
}

impl WellMarks<'_> {
    /// Its output (or `range` of it, one line), lit.
    pub(crate) fn out(&self, text: SharedString, range: Option<Range<usize>>) -> AnyElement {
        let marks = self.marks.as_ref().map(|k| k.of(Slot::Out)).unwrap_or_default();
        let marks = match range {
            Some(r) => slice(&marks, r),
            None => marks,
        };
        lit_at(text, &marks, &self.p, Some(self.spot))
    }

    /// Its line `k` (a diff's, a read's), lit.
    pub(crate) fn line(&self, k: usize, text: SharedString) -> AnyElement {
        let marks = self.marks.as_ref().map(|m| m.of(Slot::Line(k.min(u16::MAX as usize) as u16))).unwrap_or_default();
        lit_at(text, &marks, &self.p, Some(self.spot))
    }
}

/// Lit matches' colours: the current one the accent, the rest a wash of it.
fn washes(p: &Palette) -> (Hsla, Hsla) {
    (Hsla { a: 0.22, ..p.acc }, Hsla { a: 0.55, ..p.acc })
}

/// `text` with `marks` lit (a background behind their glyphs: the layout
/// is the plain text's; with none, the text as it was drawn). The current
/// match's line, once laid out, is reported to `spot` (window y, top and
/// bottom), for the scroll that shows it.
pub(crate) fn lit_at(text: SharedString, marks: &[(Range<usize>, bool)], p: &Palette, spot: Option<&Spot>) -> AnyElement {
    if marks.is_empty() {
        return text.into_any_element();
    }
    let (other, cur) = washes(p);
    let len = text.len();
    let ok = |r: &Range<usize>| r.start < r.end && r.end <= len && text.is_char_boundary(r.start) && text.is_char_boundary(r.end);
    let runs: Vec<(Range<usize>, HighlightStyle)> = marks
        .iter()
        .filter(|(r, _)| ok(r))
        .map(|(r, c)| (r.clone(), HighlightStyle { background_color: Some(if *c { cur } else { other }), ..Default::default() }))
        .collect();
    let at = marks.iter().find(|(r, c)| *c && ok(r)).map(|(r, _)| r.start);
    let styled = StyledText::new(text).with_highlights(runs);
    match (at, spot) {
        (Some(at), Some(spot)) => {
            let (layout, spot) = (styled.layout().clone(), spot.clone());
            // After the text's own prepaint (a sibling after it): its lines
            // are laid out, and where the match is can be read.
            let probe = canvas(
                move |_, _, _| {
                    if let Some(pt) = layout.position_for_index(at) {
                        let top = f32::from(pt.y);
                        spot.set(Some((top, top + f32::from(layout.line_height()))));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0();
            div().child(styled).child(probe).into_any_element()
        }
        _ => styled.into_any_element(),
    }
}

/// What a row of item `item` shows, as find reads it.
fn entry_of(item: &Item, row: &RowCache, board: bool, subs: &crate::subagents::Subagents, old: Option<&Arc<Entry>>) -> Option<Entry> {
    let mut fields: Vec<(Slot, SharedString)> = Vec::new();
    let mut skip = None;
    match item.kind {
        ItemKind::User if crate::ask::answers(item) => return None,
        ItemKind::User if !item.is_note() && crate::handback::is_edit(&item.text) => return None,
        ItemKind::Event => return None,
        ItemKind::Tool => {
            let t = item.tool.as_ref()?;
            if crate::ask::asks(item) || crate::blocks::silent(item, board) {
                return None;
            }
            if crate::subagents::starts_worker(&t.name)
                && let Some(v) = subs.view(&t.tool_id)
            {
                // A worker's spawn row: its name, its task, its result.
                fields.push((Slot::Name, v.name.clone()));
                let task =
                    row.arg.split_once(" · ").map_or_else(|| row.arg.clone(), |(_, t)| SharedString::from(crate::turns::tilde(t, true)));
                fields.push((Slot::Task, task));
                if let Some((line, _)) = v.line.as_ref().filter(|_| v.status.is_some_and(crate::subagents::Status::terminal)) {
                    fields.push((Slot::Result, line.clone()));
                }
            } else {
                let title = if row.card.target.is_empty() { row.arg.clone() } else { row.card.target.clone() };
                // The input, whole: its own string kept while the item is
                // the same (a copy only when it changed).
                let input = old
                    .and_then(|o| o.field(Slot::Input).map(|(_, s)| s.clone()))
                    .filter(|s| s.as_str() == t.input)
                    .unwrap_or_else(|| SharedString::from(t.input.clone()));
                // The title shown in the input: its match there is the
                // title's.
                if !title.is_empty()
                    && let Some(at) = input.find(title.as_str())
                {
                    skip = Some((1, at as u32..(at + title.len()) as u32));
                }
                fields.push((Slot::Title, title));
                fields.push((Slot::Input, input));
                // The body as its well draws it.
                let failed =
                    matches!(t.status, Some(synaps_client::transcript::ToolStatus::Failed | synaps_client::transcript::ToolStatus::Denied));
                match (&row.preview, &row.card.numbered) {
                    (Some(pv), _) => {
                        for (k, l) in pv.lines.iter().enumerate().take(u16::MAX as usize) {
                            fields.push((Slot::Line(k as u16), SharedString::from(&l.text)));
                        }
                    }
                    (None, Some(lines)) if !failed => {
                        for (k, (_, _, text)) in lines.iter().enumerate().take(u16::MAX as usize) {
                            fields.push((Slot::Line(k as u16), text.clone()));
                        }
                    }
                    _ => fields.push((Slot::Out, row.result.clone())),
                }
            }
        }
        _ => fields.push((Slot::Body, row.text.clone())),
    }
    fields.retain(|(_, s)| !s.is_empty());
    // A string with the text it had keeps its allocation: the entry is
    // the same, and is not searched again.
    if let Some(o) = old {
        for (slot, s) in fields.iter_mut() {
            if let Some((_, was)) = o.field(*slot)
                && !find::same_str(was, s)
                && was.as_str() == s.as_str()
            {
                *s = was.clone();
            }
        }
    }
    let skip = skip.filter(|(_, _)| fields.get(1).is_some_and(|(s, _)| *s == Slot::Input));
    Some(Entry { id: item.id, fields, skip })
}

/// The empty entry an item no row of which find reads has.
fn blank(id: u64) -> Entry {
    Entry { id, fields: Vec::new(), skip: None }
}

impl AppView {
    /// Ctrl+F: find in the focused pane (a session's transcript: Settings
    /// and Usage are not searched). Open, it selects the query.
    pub(crate) fn find_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.panes.focused;
        self.in_pane(pane, |this| this.find_open_here(window, cx));
        cx.notify();
    }

    fn find_open_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.tabs.view().is_some() {
            return;
        }
        let pane = self.panes.cur.id;
        let selected = self.transcript_selection(cx);
        let input = match self.panes.cur.search.input.clone() {
            Some(i) => i,
            None => {
                let i = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
                let subs = vec![cx.subscribe_in(&i, window, move |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        this.in_pane(pane, |this| {
                            #[cfg(test)]
                            if this.panes.cur.search.mute {
                                return;
                            }
                            this.find_requery(cx)
                        });
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift, .. } => {
                        this.in_pane(pane, |this| this.find_step(*shift, window, cx));
                        cx.notify();
                    }
                    _ => {}
                })];
                self.panes.cur.search.subs = subs;
                self.panes.cur.search.input = Some(i.clone());
                i
            }
        };
        let field = input.read(cx).focus_handle(cx);
        let s = &mut self.panes.cur.search;
        if !s.open {
            s.open = true;
            s.back = window.focused(cx).filter(|f| *f != field);
            s.epoch += 1;
        }
        if let Some(text) = selected {
            input.update(cx, |i, cx| i.set_value(text, window, cx));
        }
        input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        // Taken fresh: what it held may be of another list.
        self.find_take_corpus();
        self.find_requery(cx);
    }

    /// The transcript's selected text, one line, to find (a selection
    /// within one row).
    fn transcript_selection(&self, cx: &App) -> Option<String> {
        let texts = self.panes.cur.texts.borrow();
        let text = texts.views().map(|(v, _)| v.read(cx).selected_text()).find(|t| !t.trim().is_empty())?;
        let line = text.lines().find(|l| !l.trim().is_empty())?.trim();
        (line.len() <= 512).then(|| line.to_string())
    }

    /// Esc: the bar closes, its matches go dark, and the keys go back to
    /// what had them.
    pub(crate) fn find_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = &mut self.panes.cur.search;
        if !s.open {
            return;
        }
        s.open = false;
        s.retire();
        s.epoch += 1;
        let back = s.back.take();
        self.find_unforce(None);
        match back {
            Some(f) => window.focus(&f, cx),
            None => {
                let c = self.panes.cur.composer.read(cx).focus_handle(cx);
                window.focus(&c, cx);
            }
        }
        cx.notify();
    }

    /// The bar's Esc (its `FindClose` binding): it closes, but for the Esc
    /// that ended an IME composition in its field (the kit's `Escape`
    /// committed it, then let the key on), which is the composition's, as
    /// the composer's is ([`crate::pane::Pane::esc_composing`]).
    fn find_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.panes.cur.esc_composing) {
            self.find_close(window, cx);
        }
    }

    /// A toggle flipped (a key or a click): searched again.
    pub(crate) fn find_flip(&mut self, t: Toggle, cx: &mut Context<Self>) {
        self.panes.cur.search.opts.flip(t);
        self.find_requery(cx);
        cx.notify();
    }

    /// The query or its toggles changed: searched again, all of it, from
    /// the current match's place (or the view's top) round; its first
    /// match there goes current and is shown.
    pub(crate) fn find_requery(&mut self, cx: &mut Context<Self>) {
        if !self.panes.cur.search.open {
            return;
        }
        if self.panes.cur.search.list_gen != self.panes.cur.list_gen {
            self.find_take_corpus();
        } else {
            self.find_fresh();
        }
        // Its length first: one past the bound is never copied, nor read
        // as a pattern.
        let text = self.panes.cur.search.input.as_ref().map(|i| i.read(cx).value()).unwrap_or_default();
        let long = text.len() > find::MAX_QUERY;
        let text = if long { String::new() } else { text.to_string() };
        let anchor = self.find_anchor();
        let s = &mut self.panes.cur.search;
        s.query = if long {
            Query::Long
        } else if text.is_empty() {
            Query::Empty
        } else {
            // Compiled by the search, off the UI thread.
            Query::Compiling
        };
        s.text = text;
        s.retire();
        s.stale = false;
        s.epoch += 1;
        s.cur = None;
        let ok = matches!(s.query, Query::Compiling);
        if ok {
            s.hits.per = vec![Found::waiting(); s.corpus.len()];
            s.hits.total = 0;
            s.hits.capped = false;
            s.hits.spent = false;
            s.want = Some(anchor);
        } else {
            s.clear_hits();
        }
        self.find_unforce(None);
        if ok {
            self.find_launch(anchor.entry, cx);
        }
    }

    /// Where a new query's first match is looked for from.
    fn find_anchor(&self) -> Anchor {
        let s = &self.panes.cur.search;
        if let Some(m) = s.cur
            && let Some(&entry) = s.ids.get(&m.id)
        {
            return Anchor { entry, field: m.field, start: m.start };
        }
        let top = self.panes.cur.list.logical_scroll_top().item_ix;
        let entry = self.panes.cur.disp.get(top).map_or(0, |d| d.item);
        Anchor { entry, field: 0, start: 0 }
    }

    /// Each frame, for the pane drawn: a list swapped (a tab, a worker's
    /// view) is searched again at once; a change to it, once the wait is
    /// over.
    pub(crate) fn find_sync(&mut self, cx: &mut Context<Self>) {
        let s = &self.panes.cur.search;
        if !s.open || self.model.tabs.view().is_some() {
            return;
        }
        if s.list_gen != self.panes.cur.list_gen {
            // Another list: nothing of the old one's stands.
            self.panes.cur.search.cur = None;
            self.panes.cur.search.forced = Forced::default();
            self.panes.cur.search.dirty = None;
            self.find_take_corpus();
            self.find_requery(cx);
            return;
        }
        // The corpus as the transcript is now (a reveal of a match that went
        // with its text dropped), then a markdown reveal asked for last
        // frame handed over, before this frame's layout carries it out.
        self.find_fresh();
        self.find_md_handoff(cx);
        let s = &self.panes.cur.search;
        if !s.stale || s.due.is_some() {
            return;
        }
        // Dropped with the search's other callbacks ([`PaneFind::retire`]);
        // fenced as they are, but for a search started meanwhile.
        let (pane, token, list_gen) = (self.panes.cur.id, s.token, s.list_gen);
        self.panes.cur.search.due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(find::STREAM_WAIT).await;
            let _ = this.update(cx, |v, cx| {
                v.in_drawn(pane, |v| {
                    let s = &v.panes.cur.search;
                    if s.open && s.token == token && s.list_gen == list_gen && v.panes.cur.list_gen == list_gen {
                        v.panes.cur.search.due = None;
                        v.find_refresh(cx);
                    }
                });
            });
        }));
    }

    /// The corpus as the transcript is now: taken again where it changed
    /// ([`PaneFind::dirty_from`]), before anything reads its matches (a
    /// frame, a landing, a step), so a changed entry shows only those it
    /// still has, and a part for its old text lands on nothing.
    fn find_fresh(&mut self) {
        let s = &self.panes.cur.search;
        if s.open
            && s.list_gen == self.panes.cur.list_gen
            && let Some(from) = s.dirty
        {
            self.find_retake(from);
        }
    }

    /// The entries that changed searched (only their new text, where they
    /// grew).
    fn find_refresh(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.panes.cur.search;
        if !s.open || !s.stale {
            return;
        }
        s.stale = false;
        if matches!(s.query, Query::Ok(_) | Query::Compiling) {
            let start = s.want.map_or(0, |a| a.entry);
            self.find_launch(start, cx);
        }
        cx.notify();
    }

    /// The corpus taken whole (a new list): every entry waits.
    fn find_take_corpus(&mut self) {
        let s = &mut self.panes.cur.search;
        s.corpus.clear();
        s.ids.clear();
        s.hits = Hits::default();
        s.retire();
        s.list_gen = self.panes.cur.list_gen;
        self.find_retake(0);
        let s = &mut self.panes.cur.search;
        s.stale = false;
        s.clear_hits();
    }

    /// The corpus from item `from` on taken again: whether an entry
    /// changed. A changed entry waits for the search, showing only the
    /// matches it still has ([`find::still_valid`]).
    fn find_retake(&mut self, from: usize) -> bool {
        let live = &self.model.lives[self.panes.cur.live];
        let shown = live.shown();
        let items = shown.items();
        let board = shown.has_blocks() && live.watch.focused().is_none();
        let subs = live.shown_subagents();
        let pane = &mut self.panes.cur;
        let s = &mut pane.search;
        s.dirty = None;
        let from = from.min(s.corpus.len()).min(items.len());
        // The entries from `from` on, by id, to reuse.
        let old: HashMap<u64, (Arc<Entry>, Found)> =
            s.corpus.drain(from..).zip(s.hits.per.drain(from.min(s.hits.per.len())..)).map(|(e, f)| (e.id, (e, f))).collect();
        s.ids.retain(|_, ix| *ix < from);
        let mut changed = false;
        for (i, item) in items.iter().enumerate().skip(from) {
            let row = pane.rows.get(i).filter(|r| r.id_is(item.id));
            let was = old.get(&item.id);
            let e = match row {
                Some(row) => entry_of(item, row, board, subs, was.map(|w| &w.0)).unwrap_or_else(|| blank(item.id)),
                None => blank(item.id),
            };
            let (entry, found) = match was {
                Some((o, f)) if o.same(&e) => (o.clone(), f.clone()),
                _ => {
                    changed = true;
                    // What it was when last searched: a search still to
                    // land keeps the entry its matches are of.
                    let prev = was.and_then(|(o, f)| match f {
                        Found::Done(h) => Some((o.clone(), h.clone())),
                        Found::Pending { was, .. } => was.clone(),
                        // Not all it had: searched again whole.
                        Found::Partial(_) | Found::Skipped => None,
                    });
                    let e = Arc::new(e);
                    let f = if e.fields.is_empty() {
                        Found::none()
                    } else {
                        // Shown meanwhile: only what it still has.
                        let valid = match (&prev, s.query.matcher()) {
                            (Some((o, h)), Some(m)) => Arc::from(find::still_valid(m, o, h, &e)),
                            _ => Arc::from([]),
                        };
                        Found::Pending { was: prev, valid }
                    };
                    (e, f)
                }
            };
            s.ids.insert(item.id, i);
            s.corpus.push(entry);
            s.hits.per.push(found);
        }
        changed |= old.len() + from != s.corpus.len() || old.keys().any(|id| !s.ids.contains_key(id));
        s.hits.recount();
        if changed {
            s.epoch += 1;
            s.stale = true;
            // The current match gone with its text: nothing reveals it.
            s.live_cur();
        }
        changed
    }

    /// Every waiting entry searched, off the UI thread, from entry
    /// `start` round, the query compiled there first if it is to be: a
    /// running search gives way (what it found stays). Its callbacks act
    /// only while it is this pane's search on this list ([`PaneFind::owns`]).
    fn find_launch(&mut self, start: usize, cx: &mut Context<Self>) {
        let s = &mut self.panes.cur.search;
        // What to search with: the query compiled, or to be compiled.
        let (known, compile) = match &s.query {
            Query::Ok(m) => (Some(m.clone()), None),
            Query::Compiling => (None, Some((s.text.clone(), s.opts))),
            _ => return,
        };
        s.job = None;
        s.job_gen += 1;
        let n = s.corpus.len();
        let work: Vec<Work> = (0..n)
            .map(|d| (start + d) % n.max(1))
            .filter_map(|ix| match &s.hits.per[ix] {
                Found::Pending { was, .. } => Some((ix, s.corpus[ix].clone(), was.clone())),
                _ => None,
            })
            .collect();
        if work.is_empty() && compile.is_none() {
            self.find_settle();
            // Nothing changed is left to search (an entry gone): what the
            // bound left short may be searched now.
            self.find_recover(cx);
            return;
        }
        let elsewhere: usize = s.hits.per.iter().filter(|f| !f.pending()).map(|f| f.hits().len()).sum();
        let mut room = find::MAX_HITS.saturating_sub(elsewhere);
        s.jobs += 1;
        let (pane, token, job_gen, list_gen) = (self.panes.cur.id, s.token, s.job_gen, s.list_gen);
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop, read) = (cancel.clone(), s.read.clone());
        #[cfg(test)]
        let gate = s.gate.clone();
        #[cfg(test)]
        let spend = s.spend;
        let (tx, rx) = async_channel::unbounded::<Part>();
        let search = cx.background_spawn(async move {
            let m = match (known, compile) {
                (Some(m), _) => m,
                (None, Some((text, opts))) => {
                    let q = find::compile(&text, opts);
                    let m = q.matcher().cloned();
                    if tx.send(Part::Query(q)).await.is_err() {
                        return;
                    }
                    match m {
                        Some(m) => m,
                        None => return,
                    }
                }
                (None, None) => return,
            };
            #[cfg(test)]
            let budget = spend.map_or_else(|| find::Budget::new(&stop), |d| find::Budget::until(&stop, std::time::Instant::now() + d));
            #[cfg(not(test))]
            let budget = find::Budget::new(&stop);
            let mut at = 0;
            loop {
                #[cfg(test)]
                if let Some(g) = &gate {
                    let _ = g.recv().await;
                }
                let b = chunk(&m, &work, &mut at, &mut room, &budget, &read);
                let end = b.done || b.full || b.spent;
                if tx.send(Part::Batch(b)).await.is_err() || end {
                    break;
                }
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let _search = search;
            while let Ok(part) = rx.recv().await {
                let go = this.update(cx, |v, cx| {
                    let go = v.in_drawn(pane, |v| {
                        // Another pane's (one that had this id), an earlier
                        // search's, another list's: nothing of it lands.
                        if !v.panes.cur.search.owns(token, job_gen, list_gen) || v.panes.cur.list_gen != list_gen {
                            return false;
                        }
                        #[cfg(test)]
                        let t = std::time::Instant::now();
                        let go = match part {
                            Part::Query(q) => v.find_compiled(q),
                            Part::Batch(b) => v.find_take(b, cx),
                        };
                        #[cfg(test)]
                        {
                            v.panes.cur.search.landed += t.elapsed();
                        }
                        go
                    });
                    cx.notify();
                    go.unwrap_or(false)
                });
                if !go.unwrap_or(false) {
                    break;
                }
            }
        });
        self.panes.cur.search.job = Some(Job { cancel, _task: task });
    }

    /// The query compiled, off the UI thread: a bad one said, its search
    /// stopped. Whether the search goes on.
    fn find_compiled(&mut self, q: Query) -> bool {
        let s = &mut self.panes.cur.search;
        let ok = q.matcher().is_some();
        s.query = q;
        if !ok {
            s.retire();
            s.clear_hits();
        }
        s.epoch += 1;
        ok
    }

    /// A part of this search lands: each entry's matches, if it is still
    /// the entry searched (one taken again since is of other text). Whether
    /// the search goes on.
    fn find_take(&mut self, b: Batch, cx: &mut Context<Self>) -> bool {
        self.find_fresh();
        let s = &mut self.panes.cur.search;
        // The count moved by what changed, not counted again.
        let h = &mut s.hits;
        let n = b.items.len();
        for (k, (ix, e, hits)) in b.items.into_iter().enumerate() {
            if s.corpus.get(ix).is_some_and(|c| Arc::ptr_eq(c, &e)) {
                h.total = h.total + hits.len() - h.per[ix].hits().len();
                // The last of a part that stopped at the bound or its time
                // was stopped in: what it found so far.
                h.per[ix] = if (b.full || b.spent) && k + 1 == n { Found::Partial(hits) } else { Found::Done(hits) };
            }
        }
        if b.full || b.spent {
            h.capped |= b.full;
            h.spent |= b.spent;
            // Stopped: the rest not searched, and never taken for searched.
            for f in h.per.iter_mut().filter(|f| f.pending()) {
                h.total -= f.hits().len();
                *f = Found::Skipped;
            }
        }
        s.epoch += 1;
        let end = b.done || b.full || b.spent;
        if end {
            s.job = None;
        }
        self.find_settle();
        if end {
            self.find_recover(cx);
        }
        !end
    }

    /// Stopped at the bound, and under it now (matches gone since, their
    /// entries changed or gone): what it stopped in, and what it never
    /// reached, searched now, the matches found in them so far shown
    /// meanwhile. The count says it is a bound until a search of all of it
    /// ends under it.
    fn find_recover(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.panes.cur.search;
        let h = &mut s.hits;
        if !h.capped || h.spent || h.total >= find::MAX_HITS || h.per.iter().any(Found::pending) {
            return;
        }
        if !h.per.iter().any(Found::short) {
            h.capped = false;
            return;
        }
        for f in h.per.iter_mut() {
            match f {
                Found::Partial(hits) => *f = Found::Pending { was: None, valid: hits.clone() },
                Found::Skipped => *f = Found::waiting(),
                _ => {}
            }
        }
        let start = s.want.map_or(0, |a| a.entry);
        self.find_launch(start, cx);
    }

    /// After matches landed: a new query's first match goes current once
    /// it is known, and is shown; a search with work left over (entries
    /// that changed while it ran) goes on.
    fn find_settle(&mut self) {
        let s = &mut self.panes.cur.search;
        if let Some(a) = s.want {
            let n = s.hits.per.len();
            let mut pick = None;
            let mut known = true;
            for d in 0..=n {
                let e = (a.entry + d) % n.max(1);
                let Some(f) = s.hits.per.get(e) else { break };
                if f.pending() {
                    known = false;
                    break;
                }
                let hits = f.hits();
                // The anchor's entry from the anchor on; round the end,
                // every entry from its start (the anchor's too, last).
                let k = if d == 0 {
                    hits.iter().position(|h| (h.field, h.range.start) >= (a.field, a.start))
                } else {
                    (!hits.is_empty()).then_some(0)
                };
                if let Some(k) = k {
                    pick = Some((e, k));
                    break;
                }
            }
            if let Some(at) = pick {
                s.want = None;
                s.cur = s.hits.mark(&s.corpus, at);
                self.find_place(true);
            } else if known {
                s.want = None;
            }
        }
    }

    /// Enter / F3 (`back`: Shift): the next match (or the previous one),
    /// round the ends, current and shown.
    pub(crate) fn find_step(&mut self, back: bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.find_fresh();
        let s = &self.panes.cur.search;
        if !s.open || s.hits.total == 0 {
            return;
        }
        let at = match s.cur.and_then(|m| s.ids.get(&m.id).map(|&e| s.hits.locate(e, m))) {
            Some(Ok(at)) => s.hits.step(at, true, back),
            Some(Err(at)) => s.hits.step(at, false, back),
            None => {
                let a = self.find_anchor();
                let at = (a.entry, 0);
                if back { s.hits.step(at, false, true) } else { s.hits.first_from(at.0, 0) }
            }
        };
        let Some(at) = at else { return };
        let s = &mut self.panes.cur.search;
        s.want = None;
        s.cur = s.hits.mark(&s.corpus, at);
        s.epoch += 1;
        self.find_place(true);
        cx.notify();
    }

    /// The current match moved: what find opened for the last one folds
    /// again, what this one needs opens (a call's body, a run, a command's
    /// answer), and with `reveal`, it is shown.
    fn find_place(&mut self, reveal: bool) {
        let Some(m) = self.panes.cur.search.cur else {
            self.find_unforce(None);
            return;
        };
        let Some(&ix) = self.panes.cur.search.ids.get(&m.id) else { return };
        let slot = self.panes.cur.search.corpus.get(ix).and_then(|e| e.fields.get(m.field as usize)).map(|f| f.0);
        // A body to open: a call's (its input or output), a thinking's, a
        // command's answer past its fold; and whether it is open now.
        let (kind, body, open) = {
            let items = self.model.lives[self.panes.cur.live].shown().items();
            let (Some(item), Some(row)) = (items.get(ix), self.panes.cur.rows.get(ix)) else { return };
            let body = match (item.kind, slot) {
                (ItemKind::Tool, Some(sl)) if sl.in_body() => true,
                (ItemKind::Thinking, Some(Slot::Body)) => true,
                (ItemKind::Output, Some(Slot::Body)) => {
                    let lines = row.text.split_once('\n').map_or(0, |(_, rest)| rest.lines().count());
                    // Its line in the answer (the command's line is 0).
                    let line = row.text[..(m.start as usize).min(row.text.len())].matches('\n').count();
                    crate::turns::output_folds(lines) && line > crate::turns::OUTPUT_LINES
                }
                _ => false,
            };
            let open = match item.kind {
                ItemKind::Output => self.panes.cur.toggled.contains(&m.id),
                _ => self.is_open(item, row),
            };
            (item.kind, body, open)
        };
        self.find_unforce(Some(m.id));
        // Its run, folded: unfolded for it.
        let drawn = self.panes.cur.disp.iter().any(|d| d.item == ix && !matches!(d.kind, Kind::Summary { .. } | Kind::Day));
        let run = (!drawn)
            .then(|| {
                self.panes
                    .cur
                    .disp
                    .iter()
                    .find(|d| matches!(d.kind, Kind::Summary { end, open: false } if d.item <= ix && ix < end))
                    .map(|d| d.id)
            })
            .flatten();
        if let Some(run) = run {
            self.panes.cur.search.toggling = true;
            self.toggle_run(run);
            self.panes.cur.search.toggling = false;
            self.panes.cur.search.forced.run = Some(run);
        }
        if slot == Some(Slot::Input) && self.panes.cur.search.input_shown != Some(m.id) {
            self.panes.cur.search.input_shown = Some(m.id);
            self.find_remeasure(m.id);
        } else if slot != Some(Slot::Input) && self.panes.cur.search.input_shown.take().is_some() {
            self.find_remeasure(m.id);
        }
        if body {
            if !open && self.panes.cur.search.forced.body.is_none() {
                let was = self.panes.cur.toggled.entry(m.id);
                let to = if kind == ItemKind::Tool { (was.0, Some(true)) } else { (!was.0, None) };
                self.panes.cur.toggled.set_entry(m.id, to);
                self.panes.cur.search.forced.body = Some((m.id, was));
            }
            self.find_remeasure(m.id);
        }
        if reveal {
            self.panes.cur.scroller.cancel();
            let s = &mut self.panes.cur.search;
            s.unreveal();
            s.reveal = Some(0);
            s.reveal_at = Some(std::time::Instant::now());
            if let Some(dix) = self.find_row(m.id)
                && self.panes.cur.list.bounds_for_item(dix).is_none()
            {
                reveal_row(&self.panes.cur.list, dix);
            }
        }
    }

    /// What find opened folds again, but what the match at item `keep`
    /// still needs: a body the user hasn't touched since goes back as it
    /// was, a run folds.
    pub(crate) fn find_unforce(&mut self, keep: Option<u64>) {
        let f = self.panes.cur.search.forced;
        if let Some((id, was)) = f.body
            && keep != Some(id)
        {
            self.panes.cur.toggled.set_entry(id, was);
            self.panes.cur.search.forced.body = None;
            self.find_remeasure(id);
        }
        if let Some(run) = f.run {
            let ix = self.panes.cur.search.ids.get(&keep.unwrap_or(u64::MAX)).copied();
            let inside = ix.is_some_and(|ix| {
                let items = self.model.lives[self.panes.cur.live].shown().items();
                let first = items.iter().position(|i| i.id == run);
                first.is_some_and(|first| {
                    let end = items[first..]
                        .iter()
                        .position(|i| !matches!(i.kind, ItemKind::Thinking | ItemKind::Tool))
                        .map_or(items.len(), |k| first + k);
                    first <= ix && ix < end
                })
            });
            if !inside {
                self.panes.cur.search.forced.run = None;
                if self.panes.cur.open_runs.contains(&run) {
                    self.panes.cur.search.toggling = true;
                    self.toggle_run(run);
                    self.panes.cur.search.toggling = false;
                }
            }
        }
        // The input drawn in a body for the current match goes with it.
        if let Some(id) = self.panes.cur.search.input_shown.filter(|id| keep != Some(*id)) {
            self.panes.cur.search.input_shown = None;
            self.find_remeasure(id);
        }
    }

    /// The list's row of item `id` (not its run's summary, nor its day
    /// line).
    fn find_row(&self, id: u64) -> Option<usize> {
        self.panes.cur.disp.iter().position(|d| d.id == id && !matches!(d.kind, Kind::Summary { .. } | Kind::Day))
    }

    fn find_remeasure(&mut self, id: u64) {
        if let Some(ix) = self.find_row(id) {
            self.panes.cur.list.remeasure_items(ix..ix + 1);
        }
    }

    /// The user toggled row `id` themselves (a body, a run): what find
    /// opened there is theirs now, and stays.
    pub(crate) fn find_user_toggled(&mut self, id: u64) {
        let s = &mut self.panes.cur.search;
        if s.toggling {
            return;
        }
        if s.forced.body.is_some_and(|(b, _)| b == id) {
            s.forced.body = None;
        }
        if s.forced.run == Some(id) {
            s.forced.run = None;
        }
    }

    /// A list goes (a tab, a worker's view): what find opened in it folds
    /// again, there and then, and its search is retired with it: nothing
    /// of it reaches the next list (the query and toggles stay, searched
    /// over the next list as it is drawn).
    pub(crate) fn find_release(&mut self) {
        let f = std::mem::take(&mut self.panes.cur.search.forced);
        if let Some((id, was)) = f.body {
            self.panes.cur.toggled.set_entry(id, was);
        }
        if let Some(run) = f.run {
            self.panes.cur.open_runs.remove(&run);
        }
        let s = &mut self.panes.cur.search;
        s.retire();
        s.cur = None;
        s.input_shown = None;
        s.corpus.clear();
        s.ids.clear();
        s.hits = Hits::default();
        s.dirty = None;
        s.stale = false;
        s.list_gen = u64::MAX;
        s.epoch += 1;
        s.painted.borrow_mut().clear();
    }

    /// The pane closes: its searches retired there and then (it is drawn
    /// as it closes, its bar gone).
    pub(crate) fn find_closing(&mut self) {
        let s = &mut self.panes.cur.search;
        s.retire();
        s.open = false;
        s.epoch += 1;
    }

    /// After the list's layout: the current match the user went to, shown
    /// with the least scroll (a line's margin, clear of the bar): a plain
    /// row's by where its line was drawn, a markdown row's by its view.
    pub(crate) fn find_reveal_now(&mut self, window: &mut Window, cx: &mut App) {
        let s = &mut self.panes.cur.search;
        #[cfg(test)]
        if s.held {
            return;
        }
        // Only a match there still: one gone with its text (or left short
        // by a search) has its reveal dropped, its row never scrolled to.
        if !s.live_cur() {
            return;
        }
        // A markdown reveal handed over at this frame's start: its line,
        // laid out, is shown as a plain row's is. Not laid out (its row was
        // not), its view (holding the request) is let go, so the request
        // never outlives this frame; the reveal is tried again.
        if let Some((seq, id)) = s.md_check.take() {
            let line = s.md_line.take();
            if seq != s.reveal_seq {
                return;
            }
            match line {
                Some(line) => self.find_show(f32::from(line.top()), f32::from(line.bottom()), window, cx),
                None => {
                    self.panes.cur.texts.borrow_mut().forget(id);
                    let s = &mut self.panes.cur.search;
                    s.reveal = s.reveal.and_then(|t| (t < 4).then_some(t + 1));
                    window.request_animation_frame();
                }
            }
            return;
        }
        let (Some(tries), Some(m)) = (s.reveal, s.cur) else { return };
        let Some(ix) = self.find_row(m.id) else {
            self.panes.cur.search.reveal = (tries < 4).then_some(tries + 1);
            return;
        };
        let list = self.panes.cur.list.clone();
        let Some(row) = list.bounds_for_item(ix) else {
            // A markdown row whose parse is pending is measured once it
            // lands: its view's notify draws the frame that tries again (for
            // at most [`MD_WAIT`]); no try is spent meanwhile.
            let s = &self.panes.cur.search;
            if s.reveal_at.is_some_and(|at| at.elapsed() < MD_WAIT) && self.find_md_parsing(m, cx) {
                return;
            }
            reveal_row(&list, ix);
            self.panes.cur.search.reveal = (tries < 4).then_some(tries + 1);
            window.request_animation_frame();
            return;
        };
        let vb = list.viewport_bounds();
        let m_line = self.panes.cur.body_line.max(16.);
        let (lo, hi) = (f32::from(vb.top()), f32::from(vb.bottom()));
        let spot = self.panes.cur.search.spot.get();
        // A markdown row: its view scrolls the list to the line.
        let entry = self.panes.cur.search.corpus.get(self.panes.cur.search.ids.get(&m.id).copied().unwrap_or(usize::MAX)).cloned();
        let slot = entry.as_ref().and_then(|e| e.fields.get(m.field as usize)).map(|f| f.0);
        // A row drawn as markdown (its view made as it is drawn).
        let md_kind =
            crate::turns::found_in_view(self.panes.cur.disp[ix].kind, self.plain_rows, self.panes.cur.texts.borrow().plan_of(m.id));
        let markdown = slot == Some(Slot::Body) && md_kind && spot.is_none();
        let (top, bottom) = match spot {
            Some(s) => s,
            None => (f32::from(row.top()), f32::from(row.top()) + m_line),
        };
        if markdown && let Some(e) = entry {
            if f32::from(row.top()) > hi || f32::from(row.bottom()) < lo {
                // Its row off screen: brought in first.
                reveal_row(&list, ix);
                self.panes.cur.search.reveal = (tries < 4).then_some(tries + 1);
                window.request_animation_frame();
                return;
            }
            let Some(view) = self.markdown_row(m.id) else {
                // On screen, its view made as it is drawn: the next frame's
                // (for at most [`MD_WAIT`]).
                let s = &mut self.panes.cur.search;
                if s.reveal_at.is_some_and(|at| at.elapsed() < MD_WAIT) {
                    window.request_animation_frame();
                } else {
                    s.unreveal();
                }
                return;
            };
            let text = e.fields[m.field as usize].1.clone();
            let s = &mut self.panes.cur.search;
            let hit = s.hits.per.get(s.ids[&m.id]).and_then(|f| {
                f.hits()
                    .iter()
                    .find(|h| h.field == m.field && h.range.start == m.start)
                    .map(|h| h.range.start as usize..h.range.end as usize)
            });
            let plan = self.panes.cur.texts.borrow().plan_of(m.id).cloned();
            let linked = self.panes.cur.links.borrow().of(m.id, &text);
            let ready = hit
                .clone()
                .is_some_and(|r| rendered_range(&view.read(cx).rendered_text(), &text, r, plan.as_ref(), linked.as_ref()).is_some());
            match hit {
                // Its parse has the match: handed over at the next frame's
                // start ([`Self::find_md_handoff`]).
                Some(source) if ready => {
                    s.md = Some(MdReveal { id: m.id, entry: e, source, text, seq: s.reveal_seq });
                    window.request_animation_frame();
                }
                // Its parse to land: the view's notify draws the frame that
                // tries again, for at most [`MD_WAIT`].
                Some(_) if s.reveal_at.is_some_and(|at| at.elapsed() < MD_WAIT) => {}
                _ => s.unreveal(),
            }
            return;
        }
        self.find_show(top, bottom, window, cx);
    }

    /// Match `m`'s markdown row has its view, and the view's parse is not
    /// yet of the text searched (it has not the match).
    fn find_md_parsing(&self, m: Mark, cx: &App) -> bool {
        let s = &self.panes.cur.search;
        let Some(&e) = s.ids.get(&m.id) else { return false };
        let Some((Slot::Body, text)) = s.corpus.get(e).and_then(|e| e.fields.get(m.field as usize)) else { return false };
        let Some(view) = self.markdown_row(m.id) else { return false };
        let hit = s.hits.per.get(e).and_then(|f| f.hits().iter().find(|h| h.field == m.field && h.range.start == m.start).cloned());
        let plan = self.panes.cur.texts.borrow().plan_of(m.id).cloned();
        let linked = self.panes.cur.links.borrow().of(m.id, text);
        hit.is_some_and(|h| {
            let r = h.range.start as usize..h.range.end as usize;
            rendered_range(&view.read(cx).rendered_text(), text, r, plan.as_ref(), linked.as_ref()).is_none()
        })
    }

    /// The current match's line, drawn from `top` to `bottom` (window y),
    /// shown with the least scroll: a margin under the bar (and the sticky
    /// label) above, a little room below. The reveal is done.
    fn find_show(&mut self, top: f32, bottom: f32, window: &mut Window, cx: &mut App) {
        let list = self.panes.cur.list.clone();
        let vb = list.viewport_bounds();
        let clear = (self.sticky_inset(cx) + 4.).max(bar_clear(&theme::metrics(cx)));
        let (lo, hi) = (f32::from(vb.top()) + clear, f32::from(vb.bottom()) - 8.);
        let delta = if top < lo {
            top - lo
        } else if bottom > hi {
            (bottom - hi).min(top - lo)
        } else {
            0.
        };
        if delta != 0. {
            if delta < 0. || !list.is_following_tail() {
                list.pause_following_tail();
            }
            list.scroll_by(px(delta));
            window.request_animation_frame();
        }
        self.panes.cur.search.unreveal();
    }

    /// At a frame's start, before the list's layout: a markdown reveal
    /// asked for (of the current reveal, its parse still having the match)
    /// handed to its view, which carries it out in this frame's layout.
    fn find_md_handoff(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.panes.cur.search;
        let Some(md) = s.md.take() else { return };
        let same = s.ids.get(&md.id).and_then(|&e| s.corpus.get(e)).is_some_and(|e| Arc::ptr_eq(e, &md.entry));
        if !s.live_cur() || md.seq != s.reveal_seq || s.cur.map(|c| c.id) != Some(md.id) || !same {
            return;
        }
        let Some(view) = self.markdown_row(md.id) else { return };
        self.panes.cur.search.md_line.set(None);
        let plan = self.panes.cur.texts.borrow().plan_of(md.id).cloned();
        let linked = self.panes.cur.links.borrow().of(md.id, &md.text);
        let ok = view.update(cx, |v, cx| {
            let r = rendered_range(&v.rendered_text(), &md.text, md.source.clone(), plan.as_ref(), linked.as_ref())?;
            v.reveal_range(r, cx).ok()
        });
        if ok.is_some() {
            self.panes.cur.search.md_check = Some((md.seq, md.id));
        }
    }

    /// Markdown row `id`'s view as drawn, in a [`LineCatch`]: the line its
    /// view asks the list to scroll to is find's to show (this frame's
    /// reveal's), or nobody's (one find dropped).
    pub(crate) fn find_catch(&self, id: u64, el: impl IntoElement) -> AnyElement {
        let s = &self.panes.cur.search;
        let sink = s.md_check.filter(|&(_, at)| at == id).map(|_| s.md_line.clone());
        LineCatch { child: el.into_any_element(), sink }.into_any_element()
    }

    /// Item `id`'s matches in its slot `slot`, as drawn.
    pub(crate) fn find_marks(&self, id: u64, slot: Slot) -> Vec<(Range<usize>, bool)> {
        self.panes.cur.search.marks_id(id).map(|m| m.of(slot)).unwrap_or_default()
    }

    /// `text`, item `id`'s slot `slot`, lit ([`lit_at`]).
    pub(crate) fn find_lit(&self, id: u64, slot: Slot, text: SharedString, p: &Palette) -> AnyElement {
        let marks = self.find_marks(id, slot);
        lit_at(text, &marks, p, Some(&self.panes.cur.search.spot))
    }

    /// Call `id`'s body's matches ([`WellMarks`]).
    pub(crate) fn find_well(&self, id: u64, item: &Item, p: &Palette, m: &Metrics) -> WellMarks<'_> {
        let marks = self.panes.cur.search.marks_id(id);
        let spot = &self.panes.cur.search.spot;
        // Its input, while it holds the current match: at the body's top,
        // whole, as sent.
        let input = marks.as_ref().filter(|k| k.current_in(Slot::Input)).and_then(|k| {
            let (_, text) = k.entry.field(Slot::Input)?;
            let inset = (10. * m.r).round();
            let _ = item;
            Some(
                div()
                    .debug_selector(move || format!("find-input {id}"))
                    .px(px(inset))
                    .pt(px((6. * m.r).round()))
                    .pb(px(2.))
                    .border_b_1()
                    .border_color(p.hair_w)
                    .whitespace_normal()
                    .text_color(p.dim_o)
                    .child(lit_at(text.clone(), &k.of(Slot::Input), p, Some(spot)))
                    .into_any_element(),
            )
        });
        WellMarks { input, marks, spot, p: *p }
    }

    /// Item `id`'s kept markdown view, if its row has one.
    fn markdown_row(&self, id: u64) -> Option<Entity<TextViewState>> {
        self.panes.cur.texts.borrow().view_of(id)
    }

    /// The markdown row `id`'s view lit as its matches are (a background
    /// behind the text: no layout change), set again only when they or
    /// its text changed.
    pub(crate) fn find_paint_markdown(&self, ix: usize, id: u64, view: &Entity<TextViewState>, cx: &mut Context<Self>) {
        let s = &self.panes.cur.search;
        let painted = s.painted.borrow().get(&id).copied();
        let marks = s.marks(ix, id);
        if marks.is_none() && painted.is_none() {
            return;
        }
        let source_len = view.read(cx).rendered_text().source().len() as u64;
        let key = marks.as_ref().map_or(0, |_| s.epoch.wrapping_mul(0x9E37_79B9).wrapping_add(source_len) | 1);
        if painted == Some((view.entity_id(), key)) {
            return;
        }
        let p = theme::palette(cx);
        let (other, cur) = washes(&p);
        let text = marks.as_ref().and_then(|m| m.entry.field(Slot::Body)).map(|(_, t)| t.clone()).unwrap_or_default();
        let ranges: Vec<(Range<usize>, bool)> = marks.map(|m| m.of(Slot::Body)).unwrap_or_default();
        let plan = self.panes.cur.texts.borrow().plan_of(id).cloned();
        let linked = self.panes.cur.links.borrow().of(id, &text);
        view.update(cx, |v, cx| {
            let rendered = v.rendered_text();
            // Only where its parse is of the text searched: a parse still to
            // land is of other text.
            let lit: Vec<RangeHighlight> = ranges
                .iter()
                .filter_map(|(r, c)| {
                    let r = rendered_range(&rendered, &text, r.clone(), plan.as_ref(), linked.as_ref())?;
                    Some(RangeHighlight::new(r, if *c { cur } else { other }))
                })
                .collect();
            if lit.is_empty() {
                v.clear_range_highlights(cx);
            } else {
                let _ = v.set_range_highlights(lit, cx);
            }
        });
        let mut painted = s.painted.borrow_mut();
        if key == 0 {
            painted.remove(&id);
        } else {
            painted.insert(id, (view.entity_id(), key));
        }
    }

    /// The bar, at the pane's top right over its transcript.
    pub(crate) fn find_bar(&self, p: &Palette, m: &Metrics, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = &self.panes.cur.search;
        let input = s.input.as_ref().filter(|_| s.open)?;
        let pane: PaneId = self.panes.cur.id;
        let status = s.status();
        let bad = matches!(s.query, Query::Bad(_) | Query::Long);
        let none = matches!(s.query, Query::Ok(_)) && s.hits.total == 0 && !s.searching();
        let why = match &s.query {
            Query::Bad(w) => Some(w.clone()),
            _ => None,
        };
        let h = bar_h(m);
        let toggle = |t: Toggle, glyph: &'static str, tip: &'static str| {
            let on = s.opts.get(t);
            let id = match t {
                Toggle::Case => "find-case",
                Toggle::Word => "find-word",
                Toggle::Regex => "find-regex",
            };
            div()
                .id(id)
                .debug_selector(move || format!("{id}{}", if on { " on" } else { "" }))
                .flex_none()
                .h(px(h - 4.))
                .min_w(px(h - 2.))
                .px(px(3.))
                .flex()
                .items_center()
                .justify_center()
                .font_family(fonts::MONO)
                .text_px(m.meta)
                .text_color(if on { p.acc_ink } else { p.dim })
                .when(on, |d| d.bg(p.acc))
                .when(!on, |d| d.hover(|d| d.bg(p.hover)))
                .cursor_pointer()
                .child(glyph)
                .tooltip(move |window, cx| crate::overlay::tip(format!("{tip} ({})", toggle_key(t)), window, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.in_pane(pane, |this| this.find_flip(t, cx));
                }))
        };
        let button = |id: &'static str, glyph: &'static str, tip: &'static str, enabled: bool| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex_none()
                .size(px(h - 4.))
                .flex()
                .items_center()
                .justify_center()
                .font_family(fonts::MONO)
                .text_px(m.mono)
                .text_color(if enabled { p.ink } else { p.dim })
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(p.hover)))
                .child(glyph)
                .tooltip(move |window, cx| crate::overlay::tip(tip, window, cx))
        };
        let has = s.hits.total > 0;
        let field = div()
            .flex_1()
            .min_w(px(80.))
            .h(px(h - 4.))
            .px(px(6.))
            .flex()
            .items_center()
            .border_1()
            .border_color(if bad { p.err } else { p.focus_k })
            .bg(p.canvas)
            .font_family(fonts::MONO)
            .text_px(m.meta)
            .text_color(p.ink)
            .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false)))
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(1.))
                    .child(toggle(Toggle::Case, "Aa", "Match case"))
                    .child(toggle(Toggle::Word, "ab", "Whole word"))
                    .child(toggle(Toggle::Regex, ".*", "Regular expression")),
            );
        let count = div()
            .id("find-count")
            .debug_selector(|| "find-count".into())
            .flex_none()
            .min_w(px(64.))
            .px(px(6.))
            .font_family(fonts::MONO)
            .text_px(m.meta)
            .whitespace_nowrap()
            .text_color(if bad || none { p.err } else { p.dim })
            .child(status)
            .when_some(why, |d, why| d.tooltip(move |window, cx| crate::overlay::tip(why.clone(), window, cx)));
        let prev =
            button("find-prev", "↑", "Previous match (Shift+Enter)", has).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.in_pane(pane, |this| this.find_step(true, window, cx)).unwrap_or(())
            }));
        let next =
            button("find-next", "↓", "Next match (Enter)", has).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.in_pane(pane, |this| this.find_step(false, window, cx)).unwrap_or(())
            }));
        let close = button("find-close", "×", "Close (Esc)", true).on_click(
            cx.listener(move |this, _: &ClickEvent, window, cx| this.in_pane(pane, |this| this.find_close(window, cx)).unwrap_or(())),
        );
        let right = bar_right(self.panes.cur.layout, m);
        let w = (f32::from(self.panes.cur.list.viewport_bounds().size.width) - right - 6.).clamp(200., 420.);
        let bar = crate::overlay::frame(h_flex(), p)
            .id(("find-bar", pane.index()))
            .debug_selector(move || format!("find-bar {}", pane.index()))
            .key_context(FIND_CTX)
            .absolute()
            .top(px(BAR_TOP))
            .right(px(right))
            .w(px(w))
            .h(px(h + 4.))
            .px(px(3.))
            .gap(px(2.))
            .items_center()
            .occlude()
            .on_action(
                cx.listener(move |this, _: &FindNext, window, cx| {
                    this.in_pane(pane, |this| this.find_step(false, window, cx)).unwrap_or(())
                }),
            )
            .on_action(
                cx.listener(move |this, _: &FindPrev, window, cx| {
                    this.in_pane(pane, |this| this.find_step(true, window, cx)).unwrap_or(())
                }),
            )
            .on_action(
                cx.listener(move |this, _: &FindClose, window, cx| this.in_pane(pane, |this| this.find_escape(window, cx)).unwrap_or(())),
            )
            .on_action(
                cx.listener(move |this, _: &FindCase, _, cx| this.in_pane(pane, |this| this.find_flip(Toggle::Case, cx)).unwrap_or(())),
            )
            .on_action(
                cx.listener(move |this, _: &FindWord, _, cx| this.in_pane(pane, |this| this.find_flip(Toggle::Word, cx)).unwrap_or(())),
            )
            .on_action(
                cx.listener(move |this, _: &FindRegex, _, cx| this.in_pane(pane, |this| this.find_flip(Toggle::Regex, cx)).unwrap_or(())),
            )
            .child(field)
            .child(count)
            .child(prev)
            .child(next)
            .child(close);
        Some(bar.into_any_element())
    }

    /// After the list's layout, while a match is to be shown: shows it.
    pub(crate) fn find_reveal_el(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.panes.cur.search.reveal?;
        let (v, id) = (cx.weak_entity(), self.panes.cur.id);
        Some(
            canvas(
                move |_, window, cx| {
                    let _ = v.update(cx, |this, cx| this.in_drawn(id, |this| this.find_reveal_now(window, cx)));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}

/// A markdown row's view: the line its view asks the list to scroll to
/// ([`Window::request_autoscroll`], only ever for find's reveals) is taken
/// here, never the list's: kept in `sink` for find to show clear of its
/// bar (this frame's reveal's), or dropped (a reveal find gave up), so no
/// reveal of the view's own ever scrolls.
struct LineCatch {
    child: AnyElement,
    sink: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

impl Element for LineCatch {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
        if let (Some(line), Some(sink)) = (window.take_autoscroll(), &self.sink) {
            sink.set(Some(line));
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Row `ix`, off screen, scrolled to. Following the tail, every row off
/// screen is above it: the list stops following (else it would snap back
/// to the end); a row below means the user had scrolled away already.
fn reveal_row(list: &ListState, ix: usize) {
    list.pause_following_tail();
    list.scroll_to_reveal_item(ix);
}

/// `mono`-drawn text lit (a note's line).
pub(crate) fn mono_lit(
    text: SharedString,
    marks: &[(Range<usize>, bool)],
    size: f32,
    color: Hsla,
    p: &Palette,
    spot: Option<&Spot>,
) -> Div {
    if marks.is_empty() {
        return mono(text, size, color);
    }
    div().font_family(fonts::MONO).text_px(size).text_color(color).whitespace_nowrap().child(lit_at(text, marks, p, spot))
}

/// Marks within `range` of a string, rebased onto it (a line of a
/// string drawn line by line).
pub(crate) fn slice(marks: &[(Range<usize>, bool)], range: Range<usize>) -> Vec<(Range<usize>, bool)> {
    marks
        .iter()
        .filter(|(r, _)| r.start < range.end && r.end > range.start)
        .map(|(r, c)| (r.start.max(range.start) - range.start..r.end.min(range.end) - range.start, *c))
        .collect()
}
