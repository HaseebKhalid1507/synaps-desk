//! Agent pages, R3 optimisation step B: a page's retained shaped text.
//!
//! A block's rows ([`crate::page::BlockLines`]) keep the line layouts they
//! were shaped into, so a fresh layout of the same rows (the kept page shown
//! again, `page:switch`; an update of another block) takes them from here
//! instead of shaping them again. Shady's B preconditions
//! (`review-pr-desk159-shady.md`, "Diagnostic and experiment C", §5) and
//! SPEC §8.4's retained-text row (Haseeb's approval, 2026-12-10, card
//! cdo0paz; `docs/pages-retained-text.md`):
//!
//! - **Page-owned.** A [`PageText`] is made with its page (one a page
//!   incarnation, [`crate::page::Page::make`]) and dies with it. It isn't a
//!   global cache: a page made again starts empty.
//! - **Lazy.** A row is shaped and kept in the draw that lays it out, and
//!   only there. A page never drawn keeps nothing.
//! - **What it keeps.** A plain row of one line (no underline, strikethrough
//!   or background, aligned left, in a one-layer surface): its text and
//!   GPUI's line layout for it (`Arc<LineLayout>`), the geometry only.
//!   Its colour, its line height and its place are read fresh in every
//!   layout. Any other row is shaped GPUI's way in every layout, as before.
//! - **The key.** A block's style half (font family, features, fallbacks,
//!   weight and style; the font size in pixels, after rem; the font
//!   database's generation, [`crate::fonts::generation`]; the window's
//!   scale) and each row's text. Wrap width, line clamp, truncation and
//!   forced width aren't inputs: the rows don't wrap and aren't truncated
//!   (GPUI's key has them as none). A colour or decoration change reshapes
//!   nothing and is painted at once; a change that makes a row not plain
//!   releases its block's rows.
//! - **The charge** ([`row_charge`]) is the row's whole graph: its glyph and
//!   run arrays at their capacity, the layout's `Arc`, GPUI's cache key and
//!   map slots that the layout pins while held (GPUI keeps a held layout,
//!   `line_layout.rs:478-487`), the text twice (ours and the cache key's),
//!   and the allocator's block overhead (glibc's: 8 bytes, 16-byte blocks,
//!   32 at least). Shared storage is charged to every page that holds it,
//!   so the sums are upper bounds. Each block's row container is charged
//!   too ([`PageText::containers`]).
//! - **The envelope**, enforced by refusal ([`PageText::admit`]): a page
//!   at most [`PAGE_STEADY`] kept, and [`PAGE_PEAK`] kept and retiring; a
//!   window at most [`WINDOW_STEADY`] kept and [`WINDOW_PEAK`] kept and
//!   retiring; and only one page a window over [`PAGE_STEADY`] at a time
//!   (the one replacement allowance, [`WindowText::token`]). A row refused
//!   is shaped GPUI's way for that layout and painted as ever: never
//!   truncated.
//! - **Release.** A row whose text or key changed, a block's rows beyond
//!   its count, a page closed (dropped), a hidden page evicted (more than
//!   [`HIDDEN`] hidden pages keeping text: the one shown longest ago) and
//!   every page on a font or scale change. Released rows stay charged as
//!   *retiring* until GPUI's cache has let them go: their layout freed, or
//!   [`TURNOVER`] draws on (a layout still alive then is held by something
//!   else: another page's kept row, which is charged there, or GPUI's own
//!   per-frame use).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::mem::size_of;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gpui_kit::{Font, LineLayout, Pixels, ShapedGlyph, ShapedRun, SharedString};

const KIB: usize = 1024;
/// A loaded page's kept text, steady (SPEC §8.4, approved 2026-12-10).
pub(crate) const PAGE_STEADY: usize = 256 * KIB;
/// A page's kept and retiring text while it replaces it.
pub(crate) const PAGE_PEAK: usize = 512 * KIB;
/// A window's kept text, all its pages (9 shown and 4 hidden at most).
pub(crate) const WINDOW_STEADY: usize = 3 * 1024 * KIB + 256 * KIB;
/// A window's kept and retiring text: one replacement allowance of
/// [`PAGE_STEADY`] over [`WINDOW_STEADY`].
pub(crate) const WINDOW_PEAK: usize = WINDOW_STEADY + PAGE_STEADY;
/// Hidden pages that keep their text (SPEC §8.4: four hidden loaded pages).
pub(crate) const HIDDEN: usize = 4;
/// Draws after its release that a retired row stays charged unless freed
/// first. GPUI lets go of a layout nobody holds at the end of the draw it
/// wasn't used in (`LineLayoutCache::finish_frame`); one more draw covers a
/// release in a draw that used it.
pub(crate) const TURNOVER: u64 = 2;

/// glibc's block for a request of `n` bytes: 8 bytes of header, rounded to
/// 16, 32 at least; none for nothing.
pub(crate) fn block(n: usize) -> usize {
    if n == 0 { 0 } else { (n + 8).next_multiple_of(16).max(32) }
}

/// An `Arc`'s (or `Rc`'s) block: its two counts and `n` bytes.
fn counted(n: usize) -> usize {
    block(16 + n)
}

/// GPUI's line-cache key (`line_layout.rs:816-824`, private): its text, size,
/// font runs (a `SmallVec` of one), wrap width, line clamp and forced width.
/// An upper bound of its size: 24 + 4 + 32 + 8 + 16 + 8, word-aligned.
const CACHE_KEY: usize = 96;
/// A GPUI font run (`FontRun`: its length and font id).
const FONT_RUN: usize = 16;
/// The key's two slots (key and layout pointers, and the control byte) in
/// the two frame maps, at the lowest load hashbrown keeps after it grows
/// (7/16): 2 × 17 × 16/7, rounded up.
const MAP_SLOTS: usize = 80;

/// A kept row's whole charge: its layout's graph and what it pins.
pub(crate) fn row_charge(text: &str, layout: &LineLayout) -> usize {
    let glyphs: usize = layout.runs.iter().map(|r| block(r.glyphs.capacity() * size_of::<ShapedGlyph>())).sum();
    let font_runs = if layout.runs.len() > 1 { block(layout.runs.len() * FONT_RUN) } else { 0 };
    counted(size_of::<LineLayout>())
        + block(layout.runs.capacity() * size_of::<ShapedRun>())
        + glyphs
        + counted(CACHE_KEY)
        + font_runs
        + MAP_SLOTS
        + 2 * counted(text.len())
}

/// A block's rows' shaping inputs but their text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Style {
    pub(crate) font: Font,
    pub(crate) size: Pixels,
    pub(crate) generation: usize,
    pub(crate) scale: f32,
}

/// A kept row (its charge is [`row_charge`] of it: its layout doesn't
/// change behind its `Arc`).
struct Row {
    text: SharedString,
    layout: Arc<LineLayout>,
}

impl Row {
    fn bytes(&self) -> usize {
        row_charge(&self.text, &self.layout)
    }
}

/// A block's kept rows, by row.
#[derive(Default)]
struct BlockRows {
    style: Option<Style>,
    rows: Vec<Option<Row>>,
}

/// A released row, charged until GPUI's cache lets it go.
struct Retired {
    page: u64,
    layout: std::sync::Weak<LineLayout>,
    bytes: usize,
    at: u64,
}

/// What a page's kept text did (always counted: they are the cache's own
/// state, a cell each).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Rows taken from here, not shaped.
    pub(crate) hits: u64,
    /// Rows this cache shaped (GPUI's line cache may still have had them).
    pub(crate) misses: u64,
    /// Rows shaped and not kept: over the envelope.
    pub(crate) refused: u64,
    /// Rows released (changed, gone, closed, evicted, purged).
    pub(crate) released: u64,
    /// Times this page's rows were evicted (hidden, or the window's room).
    pub(crate) evicted: u64,
    /// Times its rows were purged by a font or scale change.
    pub(crate) purged: u64,
}

impl Counts {
    #[cfg(test)]
    pub(crate) fn since(&self, o: &Counts) -> Counts {
        Counts {
            hits: self.hits - o.hits,
            misses: self.misses - o.misses,
            refused: self.refused - o.refused,
            released: self.released - o.released,
            evicted: self.evicted - o.evicted,
            purged: self.purged - o.purged,
        }
    }
}

/// A window's pages' kept text: their sum, the retiring rows, the one
/// replacement allowance, the hidden pages' order.
#[derive(Default)]
pub(crate) struct WindowText {
    pages: RefCell<Vec<Weak<PageText>>>,
    retired: RefCell<Vec<Retired>>,
    retiring_by: RefCell<HashMap<u64, usize>>,
    live: Cell<usize>,
    retiring: Cell<usize>,
    peak: Cell<usize>,
    /// The page over [`PAGE_STEADY`] (kept and retiring), if one is.
    token: Cell<Option<u64>>,
    /// Draws ([`WindowText::tick`]).
    frame: Cell<u64>,
    next: Cell<u64>,
    /// The font generation and scale at the last draw.
    seen: Cell<Option<(usize, f32)>>,
}

impl WindowText {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    #[cfg(test)]
    /// Kept bytes, every page.
    pub(crate) fn live(&self) -> usize {
        self.live.get()
    }

    #[cfg(test)]
    /// Released bytes not yet let go of.
    pub(crate) fn retiring(&self) -> usize {
        self.retiring.get()
    }

    #[cfg(test)]
    /// The most kept and retiring bytes at once.
    pub(crate) fn peak(&self) -> usize {
        self.peak.get()
    }

    #[cfg(test)]
    pub(crate) fn token(&self) -> Option<u64> {
        self.token.get()
    }

    fn total(&self) -> usize {
        self.live.get() + self.retiring.get()
    }

    fn retiring_of(&self, page: u64) -> usize {
        self.retiring_by.borrow().get(&page).copied().unwrap_or(0)
    }

    /// The window's live pages, oldest first.
    pub(crate) fn pages(&self) -> Vec<Rc<PageText>> {
        self.pages.borrow().iter().filter_map(Weak::upgrade).collect()
    }

    fn moved(&self, live: isize, retiring: isize) {
        self.live.set(self.live.get().checked_add_signed(live).expect("kept bytes"));
        self.retiring.set(self.retiring.get().checked_add_signed(retiring).expect("retiring bytes"));
        self.peak.set(self.peak.get().max(self.total()));
    }

    fn retire(&self, page: u64, row: Row, bytes: usize) {
        *self.retiring_by.borrow_mut().entry(page).or_default() += bytes;
        self.retired.borrow_mut().push(Retired { page, layout: Arc::downgrade(&row.layout), bytes, at: self.frame.get() });
        self.moved(-(bytes as isize), bytes as isize);
    }

    /// A draw begins (the window's root renders, [`crate::beat::Shell`]):
    /// retiring rows let go of; on a font or scale change, every page's
    /// rows released; hidden pages past [`HIDDEN`] evicted, the one shown
    /// longest ago first; the replacement allowance given back once its
    /// page is under [`PAGE_STEADY`] and the window under
    /// [`WINDOW_STEADY`].
    pub(crate) fn tick(&self, generation: usize, scale: f32) {
        self.frame.set(self.frame.get() + 1);
        let now = (generation, scale);
        if self.seen.replace(Some(now)).is_some_and(|was| was != now) {
            for p in self.pages() {
                if p.release_all() {
                    p.counts.borrow_mut().purged += 1;
                }
            }
        }
        self.pages.borrow_mut().retain(|p| p.strong_count() > 0);
        let mut hidden: Vec<Rc<PageText>> = self.pages().into_iter().filter(|p| !p.shown.get() && p.live.get() > 0).collect();
        hidden.sort_by_key(|p| (p.last_shown.get(), p.id));
        let over = hidden.len().saturating_sub(HIDDEN);
        for p in &hidden[..over] {
            p.evict();
        }
        self.sweep();
    }

    /// Retired rows let go of: freed, or [`TURNOVER`] draws on.
    fn sweep(&self) {
        let frame = self.frame.get();
        let mut gone = 0;
        self.retired.borrow_mut().retain(|r| {
            let keep = r.layout.strong_count() > 0 && frame - r.at < TURNOVER;
            if !keep {
                gone += r.bytes;
                let mut by = self.retiring_by.borrow_mut();
                let left = by.get_mut(&r.page).expect("its page's retiring bytes");
                *left -= r.bytes;
                if *left == 0 {
                    by.remove(&r.page);
                }
            }
            keep
        });
        self.moved(0, -(gone as isize));
        if let Some(t) = self.token.get() {
            let page_total = self.pages().iter().find(|p| p.id == t).map_or(0, |p| p.live.get()) + self.retiring_of(t);
            if page_total <= PAGE_STEADY && self.total() <= WINDOW_STEADY {
                self.token.set(None);
            }
        }
    }
}

/// A page's kept text (one a page incarnation).
pub(crate) struct PageText {
    id: u64,
    window: Rc<WindowText>,
    /// Its page's blocks: the room its block list takes at once.
    n_blocks: usize,
    blocks: RefCell<Vec<BlockRows>>,
    /// Kept bytes: rows and containers.
    live: Cell<usize>,
    /// The containers' share of [`PageText::live`].
    containers: Cell<usize>,
    peak: Cell<usize>,
    shown: Cell<bool>,
    last_shown: Cell<u64>,
    counts: RefCell<Counts>,
}

impl PageText {
    /// A page of `n_blocks` blocks' kept text, in `window`'s sum; nothing
    /// kept (nor any room for it) until a row is.
    pub(crate) fn new(window: &Rc<WindowText>, n_blocks: usize) -> Rc<Self> {
        let id = window.next.get();
        window.next.set(id + 1);
        let p = Rc::new(PageText {
            id,
            window: window.clone(),
            n_blocks,
            blocks: RefCell::default(),
            live: Cell::new(0),
            containers: Cell::new(0),
            peak: Cell::new(0),
            shown: Cell::new(false),
            last_shown: Cell::new(window.frame.get()),
            counts: RefCell::default(),
        });
        window.pages.borrow_mut().push(Rc::downgrade(&p));
        p
    }

    #[cfg(test)]
    pub(crate) fn counts(&self) -> Counts {
        *self.counts.borrow()
    }

    #[cfg(test)]
    /// Kept bytes.
    pub(crate) fn live(&self) -> usize {
        self.live.get()
    }

    /// Released bytes not yet let go of.
    pub(crate) fn retiring(&self) -> usize {
        self.window.retiring_of(self.id)
    }

    #[cfg(test)]
    /// The most kept and retiring bytes at once.
    pub(crate) fn peak(&self) -> usize {
        self.peak.get()
    }

    /// Rows kept.
    #[cfg(test)]
    pub(crate) fn rows(&self) -> usize {
        self.blocks.borrow().iter().map(|b| b.rows.iter().flatten().count()).sum()
    }

    /// Tests: the layouts kept, to see them freed.
    #[cfg(test)]
    pub(crate) fn layouts(&self) -> Vec<std::sync::Weak<LineLayout>> {
        self.blocks.borrow().iter().flat_map(|b| b.rows.iter().flatten().map(|r| Arc::downgrade(&r.layout))).collect()
    }

    /// On screen this draw, or not ([`WindowText::tick`]'s hidden order).
    pub(crate) fn set_shown(&self, shown: bool) {
        self.shown.set(shown);
        if shown {
            self.last_shown.set(self.window.frame.get());
        }
    }

    #[cfg(test)]
    pub(crate) fn shown(&self) -> bool {
        self.shown.get()
    }

    fn moved(&self, n: isize) {
        self.live.set(self.live.get().checked_add_signed(n).expect("kept bytes"));
        self.window.moved(n, 0);
        self.peak.set(self.peak.get().max(self.live.get() + self.retiring()));
    }

    /// The row containers' charge, again.
    fn recount(&self) {
        let b = self.blocks.borrow();
        let now = block(b.capacity() * size_of::<BlockRows>())
            + b.iter().map(|r| block(r.rows.capacity() * size_of::<Option<Row>>())).sum::<usize>();
        let was = self.containers.replace(now);
        drop(b);
        self.moved(now as isize - was as isize);
    }

    /// What the containers grow by to hold block `b`'s row `r` of `n`:
    /// the block list at the page's count at once, the block's rows at
    /// its count at once ([`PageText::put`] grows them exactly so).
    fn growth(&self, b: usize, r: usize, n: usize) -> usize {
        let blocks = self.blocks.borrow();
        let outer = if blocks.capacity() <= b {
            block(self.n_blocks.max(b + 1) * size_of::<BlockRows>()) - block(blocks.capacity() * size_of::<BlockRows>())
        } else {
            0
        };
        let cap = blocks.get(b).map_or(0, |x| x.rows.capacity());
        let want = n.max(r + 1);
        let inner = if cap < want { block(want * size_of::<Option<Row>>()) - block(cap * size_of::<Option<Row>>()) } else { 0 };
        outer + inner
    }

    /// Block `b`'s row `r`, kept under `style` with this text: a hit.
    /// Its block kept under another style: its rows released.
    pub(crate) fn get(&self, b: usize, r: usize, style: &Style, text: &str) -> Option<Arc<LineLayout>> {
        let mut blocks = self.blocks.borrow_mut();
        let rows = blocks.get_mut(b)?;
        if rows.style.as_ref() != Some(style) {
            let old: Vec<Row> = rows.rows.iter_mut().filter_map(Option::take).collect();
            rows.style = Some(style.clone());
            drop(blocks);
            self.retire_all(old);
            return None;
        }
        let hit = rows.rows.get(r)?.as_ref().filter(|row| row.text == text).map(|row| row.layout.clone());
        drop(blocks);
        if hit.is_some() {
            self.counts.borrow_mut().hits += 1;
        }
        hit
    }

    /// Block `b`'s row `r` of `n` shaped (a miss): kept, if the envelope
    /// has room for it and the room to hold it ([`PageText::admit`]); what
    /// it replaces released first. Whether it was kept.
    pub(crate) fn put(&self, b: usize, r: usize, n: usize, style: &Style, text: SharedString, layout: Arc<LineLayout>) -> bool {
        self.counts.borrow_mut().misses += 1;
        let old: Vec<Row> = {
            let mut blocks = self.blocks.borrow_mut();
            match blocks.get_mut(b) {
                Some(rows) if rows.style.as_ref() != Some(style) => rows.rows.iter_mut().filter_map(Option::take).collect(),
                Some(rows) => rows.rows.get_mut(r).and_then(Option::take).into_iter().collect(),
                None => Vec::new(),
            }
        };
        self.retire_all(old);
        let row = Row { text, layout };
        if !self.admit(row.bytes() + self.growth(b, r, n)) {
            self.counts.borrow_mut().refused += 1;
            return false;
        }
        let bytes = row.bytes();
        {
            let mut blocks = self.blocks.borrow_mut();
            if blocks.len() <= b {
                let more = self.n_blocks.max(b + 1) - blocks.len();
                blocks.reserve_exact(more);
                blocks.resize_with(b + 1, BlockRows::default);
            }
            let rows = &mut blocks[b];
            rows.style = Some(style.clone());
            let want = n.max(r + 1);
            if rows.rows.len() < want {
                let more = want - rows.rows.len();
                rows.rows.reserve_exact(more);
                rows.rows.resize_with(want, || None);
            }
            rows.rows[r] = Some(row);
        }
        self.moved(bytes as isize);
        self.recount();
        true
    }

    /// Block `b`'s row `r` released (it isn't kept now: two lines).
    pub(crate) fn forget(&self, b: usize, r: usize) {
        let old = self.blocks.borrow_mut().get_mut(b).and_then(|rows| rows.rows.get_mut(r)).and_then(Option::take);
        self.retire_all(old.into_iter().collect());
    }

    /// Block `b`'s rows from `n` on released (it has `n` now).
    pub(crate) fn trim(&self, b: usize, n: usize) {
        let old: Vec<Row> = {
            let mut blocks = self.blocks.borrow_mut();
            let Some(rows) = blocks.get_mut(b) else { return };
            if rows.rows.len() <= n {
                return;
            }
            let old = rows.rows.drain(n..).flatten().collect();
            rows.rows.shrink_to_fit();
            old
        };
        self.retire_all(old);
        self.recount();
    }

    /// Block `b`'s rows released (its rows aren't kept now: not plain).
    pub(crate) fn release_block(&self, b: usize) {
        let old: Vec<Row> = {
            let mut blocks = self.blocks.borrow_mut();
            let Some(rows) = blocks.get_mut(b) else { return };
            rows.style = None;
            std::mem::take(&mut rows.rows).into_iter().flatten().collect()
        };
        self.retire_all(old);
        self.recount();
    }

    /// Every row released and the containers freed. Whether any was kept.
    pub(crate) fn release_all(&self) -> bool {
        let old: Vec<Row> = std::mem::take(&mut *self.blocks.borrow_mut()).into_iter().flat_map(|b| b.rows.into_iter().flatten()).collect();
        let any = !old.is_empty();
        self.retire_all(old);
        self.recount();
        any
    }

    /// Evicted: its rows released (hidden past [`HIDDEN`], or for the
    /// window's room).
    fn evict(&self) {
        if self.release_all() {
            self.counts.borrow_mut().evicted += 1;
        }
    }

    fn retire_all(&self, rows: Vec<Row>) {
        if rows.is_empty() {
            return;
        }
        self.counts.borrow_mut().released += rows.len() as u64;
        for row in rows {
            let bytes = row.bytes();
            self.live.set(self.live.get() - bytes);
            self.window.retire(self.id, row, bytes);
        }
    }

    /// Room for `n` more kept bytes: this page under [`PAGE_STEADY`]
    /// kept, and [`PAGE_STEADY`] kept and retiring unless it holds the
    /// window's replacement allowance (then [`PAGE_PEAK`]); the window
    /// under [`WINDOW_STEADY`] kept (hidden pages evicted for it, the one
    /// shown longest ago first) and [`WINDOW_STEADY`] kept and retiring
    /// unless this page holds the allowance (then [`WINDOW_PEAK`]). The
    /// allowance is taken here if it is free and needed.
    fn admit(&self, n: usize) -> bool {
        // Red: B keeps nothing (every row refused).
        if n > 0 {
            return false;
        }
        let w = &self.window;
        if self.live.get() + n > PAGE_STEADY {
            return false;
        }
        if w.live.get() + n > WINDOW_STEADY {
            let mut hidden: Vec<Rc<PageText>> =
                w.pages().into_iter().filter(|p| p.id != self.id && !p.shown.get() && p.live.get() > 0).collect();
            hidden.sort_by_key(|p| (p.last_shown.get(), p.id));
            for p in hidden {
                if w.live.get() + n <= WINDOW_STEADY {
                    break;
                }
                p.evict();
            }
            if w.live.get() + n > WINDOW_STEADY {
                return false;
            }
        }
        let page_total = self.live.get() + self.retiring() + n;
        let window_total = w.total() + n;
        let over = page_total > PAGE_STEADY || window_total > WINDOW_STEADY;
        if !over {
            return true;
        }
        if page_total > PAGE_PEAK || window_total > WINDOW_PEAK {
            return false;
        }
        match w.token.get() {
            Some(t) if t != self.id => false,
            _ => {
                w.token.set(Some(self.id));
                true
            }
        }
    }
}

impl Drop for PageText {
    /// Closed (the page and its blocks gone): its rows released, charged
    /// as retiring until GPUI lets them go.
    fn drop(&mut self) {
        self.release_all();
    }
}
