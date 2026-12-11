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
//!   only there. A page never drawn keeps no text.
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
//! - **The ledger** is every allocation B makes or holds alive, each at
//!   the allocator's block (glibc's model, [`block`]; requested bytes are
//!   witnessed allocator-independently by the tests):
//!   - the window's own [`WindowText`] ([`WINDOW_OWN`]), charged from its
//!     window's start, and its list of its pages at its capacity;
//!   - each page's own [`PageText`] ([`PAGE_OWN`]: its counts and its
//!     retiring counters are in it, so there is no other bookkeeping to
//!     grow), its block list and each block's row list at their capacity,
//!     and each block's style ([`style_charge`]: the font's family, its
//!     features' and fallbacks' lists at their capacity and their names);
//!   - each kept row ([`row_charge`]): its glyph and run arrays at their
//!     capacity, the layout's `Arc`, GPUI's cache key and map slots that
//!     the layout pins while held (GPUI keeps a held layout,
//!     `line_layout.rs:478-487`), the text twice (ours and the cache key's).
//!
//!   Storage shared with others (a style's lists, a row's text) is charged
//!   to every holder, so the sums are upper bounds.
//! - **Admitted before it is made.** Every allocation in the ledger but the
//!   window's own is admitted first ([`WindowText::admit`]), and refused
//!   when it doesn't fit: a page at most [`PAGE_STEADY`] kept, and
//!   [`PAGE_PEAK`] kept and retiring; a window at most [`WINDOW_STEADY`]
//!   kept and [`WINDOW_PEAK`] kept, retiring and in the making; and only
//!   one page a window over [`PAGE_STEADY`] at a time (the one replacement
//!   allowance, [`WindowText::token`]). A row refused is shaped GPUI's way
//!   for that layout and painted as ever: never truncated. A page whose own
//!   [`PageText`] isn't admitted keeps nothing. A list grows only from
//!   empty (a block's row list grown is released and made again), so
//!   nothing is copied beside its old self, but for the window's list of
//!   pages, whose old list is admitted with the new.
//! - **Release.** A row whose text or key changed, a block's rows beyond
//!   its count, a page closed (dropped), a hidden page evicted (more than
//!   [`HIDDEN`] hidden pages keeping text: the one shown longest ago) and
//!   every page on a font or scale change. Released rows stay charged as
//!   *retiring* for [`TURNOVER`] draws, freed or not (a layout still alive
//!   then is held by something else: another page's kept row, which is
//!   charged there, or GPUI's own per-frame use). An emptied block frees
//!   its row list and style; a page that lets all go frees its block list;
//!   the window's list of pages is freed when it has none.

use std::cell::{Cell, RefCell};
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
/// Draws after its release that a retired row stays charged. GPUI lets go
/// of a layout nobody holds at the end of the draw it wasn't used in
/// (`LineLayoutCache::finish_frame`); one more draw covers a release in a
/// draw that used it.
pub(crate) const TURNOVER: u64 = 2;

/// glibc's block for a request of `n` bytes: 8 bytes of header, rounded to
/// 16, 32 at least; none for nothing. A model of glibc's malloc on 64-bit
/// Linux, not of every allocator: the tests witness requested bytes, which
/// any allocator holds at least.
pub(crate) const fn block(n: usize) -> usize {
    if n == 0 {
        0
    } else {
        let b = (n + 8).next_multiple_of(16);
        if b < 32 { 32 } else { b }
    }
}

/// An `Arc`'s (or `Rc`'s) block: its two counts and `n` bytes.
const fn counted(n: usize) -> usize {
    block(16 + n)
}

/// The window's own [`WindowText`], in its `Rc`.
pub(crate) const WINDOW_OWN: usize = counted(size_of::<WindowText>());
/// A page's own [`PageText`], in its `Rc`.
pub(crate) const PAGE_OWN: usize = counted(size_of::<PageText>());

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

/// What a block's style pins while the block holds it: the font's family
/// (in an `Arc` when long), its features' and its fallbacks' lists in
/// their `Arc`s at their capacity, and each name in them at its capacity.
pub(crate) fn style_charge(font: &Font) -> usize {
    fn names<'a>(v: impl Iterator<Item = &'a String>) -> usize {
        v.map(|s| block(s.capacity())).sum()
    }
    let features = &font.features.0;
    let features = counted(size_of::<Vec<(String, u32)>>())
        + block(features.capacity() * size_of::<(String, u32)>())
        + names(features.iter().map(|(s, _)| s));
    let fallbacks = font
        .fallbacks
        .as_ref()
        .map_or(0, |f| counted(size_of::<Vec<String>>()) + block(f.0.capacity() * size_of::<String>()) + names(f.0.iter()));
    counted(font.family.len()) + features + fallbacks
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

/// A block's kept rows, by row, and the style they were kept under (none:
/// nothing kept, and its row list freed).
#[derive(Default)]
struct BlockRows {
    style: Option<Style>,
    rows: Vec<Option<Row>>,
}

/// Bytes released and still charged: one counter a draw of the last
/// [`TURNOVER`] (the draw it was released in, and its bytes).
#[derive(Default)]
struct Retiring([Cell<(u64, usize)>; TURNOVER as usize]);

impl Retiring {
    /// `n` bytes released in draw `frame`. A counter from [`TURNOVER`]
    /// draws before is over: started again.
    fn add(&self, frame: u64, n: usize) {
        let c = &self.0[(frame % TURNOVER) as usize];
        let (at, was) = c.get();
        c.set((frame, if at == frame { was + n } else { n }));
    }

    /// The bytes still charged in draw `frame`.
    fn at(&self, frame: u64) -> usize {
        self.0.iter().map(Cell::get).filter(|&(at, _)| frame - at < TURNOVER).map(|(_, n)| n).sum()
    }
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
pub(crate) struct WindowText {
    /// Its pages, made first first (each takes itself out as it closes).
    pages: RefCell<Vec<Weak<PageText>>>,
    /// Kept bytes: its own, its list of pages and every page's.
    live: Cell<usize>,
    /// Bytes released, every page's (a closed page's too).
    retiring: Retiring,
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
    /// A window's: its own block charged from now.
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(WindowText {
            pages: RefCell::default(),
            live: Cell::new(WINDOW_OWN),
            retiring: Retiring::default(),
            peak: Cell::new(WINDOW_OWN),
            token: Cell::new(None),
            frame: Cell::new(0),
            next: Cell::new(0),
            seen: Cell::new(None),
        })
    }

    #[cfg(test)]
    /// Kept bytes: its own, its list of pages, every page's.
    pub(crate) fn live(&self) -> usize {
        self.live.get()
    }

    /// Released bytes still charged.
    pub(crate) fn retiring(&self) -> usize {
        self.retiring.at(self.frame.get())
    }

    #[cfg(test)]
    /// The most kept, retiring and in the making at once.
    pub(crate) fn peak(&self) -> usize {
        self.peak.get()
    }

    #[cfg(test)]
    pub(crate) fn token(&self) -> Option<u64> {
        self.token.get()
    }

    #[cfg(test)]
    /// What it holds keeping no text: its own block, its list of pages,
    /// each page's own.
    pub(crate) fn fixed(&self) -> usize {
        WINDOW_OWN + self.list() + self.pages.borrow().len() * PAGE_OWN
    }

    #[cfg(test)]
    /// The window's live pages, oldest first.
    pub(crate) fn pages(&self) -> Vec<Rc<PageText>> {
        self.pages.borrow().iter().filter_map(Weak::upgrade).collect()
    }

    fn total(&self) -> usize {
        self.live.get() + self.retiring()
    }

    /// Its list of pages' charge.
    fn list(&self) -> usize {
        block(self.pages.borrow().capacity() * size_of::<Weak<PageText>>())
    }

    /// Its `i`th page, if it has one (no borrow held after).
    fn page(&self, i: usize) -> Option<Option<Rc<PageText>>> {
        self.pages.borrow().get(i).map(Weak::upgrade)
    }

    /// `n` more kept, and `making` more beside them a moment (an old list
    /// while the new is made): the window's peak.
    fn moved(&self, live: isize, making: usize) {
        self.live.set(self.live.get().checked_add_signed(live).expect("kept bytes"));
        self.peak.set(self.peak.get().max(self.total() + making));
    }

    fn retire(&self, bytes: usize) {
        self.retiring.add(self.frame.get(), bytes);
        self.moved(-(bytes as isize), 0);
    }

    /// The hidden page keeping text that was shown longest ago, but page
    /// `not`; and how many hidden pages keep text.
    fn hidden(&self, not: u64) -> (Option<Rc<PageText>>, usize) {
        let (mut oldest, mut n): (Option<Rc<PageText>>, usize) = (None, 0);
        let mut i = 0;
        while let Some(p) = self.page(i) {
            i += 1;
            let Some(p) = p.filter(|p| p.id != not && !p.shown.get() && p.keeps()) else { continue };
            n += 1;
            if oldest.as_ref().is_none_or(|o| (p.last_shown.get(), p.id) < (o.last_shown.get(), o.id)) {
                oldest = Some(p);
            }
        }
        (oldest, n)
    }

    /// A draw begins (the window's root renders, [`crate::beat::Shell`]):
    /// on a font or scale change, every page's rows released; hidden pages
    /// past [`HIDDEN`] evicted, the one shown longest ago first; rows
    /// released [`TURNOVER`] draws ago let go of; the replacement allowance
    /// given back once its page is under [`PAGE_STEADY`] and the window
    /// under [`WINDOW_STEADY`].
    pub(crate) fn tick(&self, generation: usize, scale: f32) {
        self.frame.set(self.frame.get() + 1);
        let now = (generation, scale);
        if self.seen.replace(Some(now)).is_some_and(|was| was != now) {
            let mut i = 0;
            while let Some(p) = self.page(i) {
                i += 1;
                if let Some(p) = p
                    && p.release_all()
                {
                    p.counts.borrow_mut().purged += 1;
                }
            }
        }
        loop {
            let (oldest, n) = self.hidden(u64::MAX);
            match oldest {
                Some(p) if n > HIDDEN => p.evict(),
                _ => break,
            }
        }
        if let Some(t) = self.token.get() {
            let mut page_total = 0;
            let mut i = 0;
            while let Some(p) = self.page(i) {
                i += 1;
                if let Some(p) = p.filter(|p| p.id == t) {
                    page_total = p.live.get() + p.retiring();
                }
            }
            if page_total <= PAGE_STEADY && self.total() <= WINDOW_STEADY {
                self.token.set(None);
            }
        }
    }

    /// Room for `n` more kept bytes for page `id` (kept `live`, retiring
    /// `retiring`), and `making` more beside them while they are made: the
    /// page under [`PAGE_STEADY`] kept, and [`PAGE_STEADY`] kept and
    /// retiring unless it holds the window's replacement allowance (then
    /// [`PAGE_PEAK`]); the window under [`WINDOW_STEADY`] kept (hidden
    /// pages evicted for it, the one shown longest ago first), and
    /// [`WINDOW_STEADY`] kept, retiring and in the making unless the page
    /// holds the allowance (then [`WINDOW_PEAK`]). The allowance is taken
    /// here if it is free and needed.
    fn admit(&self, id: u64, live: usize, retiring: usize, n: usize, making: usize) -> bool {
        if live + n > PAGE_STEADY {
            return false;
        }
        while self.live.get() + n > WINDOW_STEADY {
            match self.hidden(id).0 {
                Some(p) => p.evict(),
                None => return false,
            }
        }
        let page_total = live + retiring + n + making;
        let window_total = self.total() + n + making;
        if page_total <= PAGE_STEADY && window_total <= WINDOW_STEADY {
            return true;
        }
        if page_total > PAGE_PEAK || window_total > WINDOW_PEAK {
            return false;
        }
        match self.token.get() {
            Some(t) if t != id => false,
            _ => {
                self.token.set(Some(id));
                true
            }
        }
    }
}

/// A page's kept text (one a page incarnation).
pub(crate) struct PageText {
    id: u64,
    window: Rc<WindowText>,
    /// Its page's blocks: its block list's length, made at once.
    n_blocks: usize,
    blocks: RefCell<Vec<BlockRows>>,
    /// Kept bytes: its own, its lists, its blocks' styles and its rows.
    live: Cell<usize>,
    /// Its lists' and styles' share of [`PageText::live`].
    containers: Cell<usize>,
    retiring: Retiring,
    peak: Cell<usize>,
    shown: Cell<bool>,
    last_shown: Cell<u64>,
    counts: RefCell<Counts>,
}

impl PageText {
    /// A page of `n_blocks` blocks' kept text, in `window`'s sum; no text
    /// kept until a row is. None: no room in the window for it (its page
    /// keeps nothing).
    pub(crate) fn new(window: &Rc<WindowText>, n_blocks: usize) -> Option<Rc<Self>> {
        let id = window.next.get();
        window.next.set(id + 1);
        let (len, cap) = {
            let p = window.pages.borrow();
            (p.len(), p.capacity())
        };
        // The list grows as `Vec` would, its old list beside the new a
        // moment.
        let (more, old) = if len == cap {
            let item = size_of::<Weak<PageText>>();
            (block((2 * cap).max(4) * item) - block(cap * item), block(cap * item))
        } else {
            (0, 0)
        };
        if !window.admit(id, 0, 0, PAGE_OWN + more, old) {
            return None;
        }
        let p = Rc::new(PageText {
            id,
            window: window.clone(),
            n_blocks,
            blocks: RefCell::default(),
            live: Cell::new(PAGE_OWN),
            containers: Cell::new(0),
            retiring: Retiring::default(),
            peak: Cell::new(PAGE_OWN),
            shown: Cell::new(false),
            last_shown: Cell::new(window.frame.get()),
            counts: RefCell::default(),
        });
        {
            let mut pages = window.pages.borrow_mut();
            if len == cap {
                pages.reserve_exact((2 * cap).max(4) - len);
            }
            pages.push(Rc::downgrade(&p));
        }
        window.moved((PAGE_OWN + more) as isize, old);
        Some(p)
    }

    #[cfg(test)]
    pub(crate) fn counts(&self) -> Counts {
        *self.counts.borrow()
    }

    #[cfg(test)]
    /// Kept bytes: its own, its lists, its styles, its rows.
    pub(crate) fn live(&self) -> usize {
        self.live.get()
    }

    /// Released bytes still charged.
    pub(crate) fn retiring(&self) -> usize {
        self.retiring.at(self.window.frame.get())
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

    /// Whether it keeps any text (more than its own block).
    fn keeps(&self) -> bool {
        self.live.get() > PAGE_OWN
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

    /// Its lists' and styles' charge, again.
    fn recount(&self) {
        let now = {
            let b = self.blocks.borrow();
            block(b.capacity() * size_of::<BlockRows>())
                + b.iter()
                    .map(|r| block(r.rows.capacity() * size_of::<Option<Row>>()) + r.style.as_ref().map_or(0, |s| style_charge(&s.font)))
                    .sum::<usize>()
        };
        let was = self.containers.replace(now);
        self.moved(now as isize - was as isize);
    }

    /// `row` released: charged as retiring for [`TURNOVER`] draws.
    fn retire(&self, row: Row) {
        let bytes = row.bytes();
        drop(row);
        self.counts.borrow_mut().released += 1;
        self.live.set(self.live.get() - bytes);
        self.retiring.add(self.window.frame.get(), bytes);
        self.window.retire(bytes);
    }

    /// A block's rows released, its style and its row list let go of.
    fn release_rows(&self, rows: &mut BlockRows) {
        rows.style = None;
        for row in std::mem::take(&mut rows.rows).into_iter().flatten() {
            self.retire(row);
        }
    }

    /// Block `b`'s row `r`, kept under `style` with this text: a hit. Its
    /// block kept under another style: its rows released (the new style
    /// isn't kept until a row under it is).
    pub(crate) fn get(&self, b: usize, r: usize, style: &Style, text: &str) -> Option<Arc<LineLayout>> {
        {
            let mut blocks = self.blocks.borrow_mut();
            let rows = blocks.get_mut(b)?;
            if rows.style.as_ref().is_some_and(|s| s != style) {
                self.release_rows(rows);
            } else {
                let hit = rows.rows.get(r)?.as_ref().filter(|row| row.text == text).map(|row| row.layout.clone());
                if hit.is_some() {
                    self.counts.borrow_mut().hits += 1;
                }
                return hit;
            }
        }
        self.recount();
        None
    }

    /// Block `b`'s row `r` of `n` shaped (a miss): kept, if the envelope
    /// has room for it, its lists and its block's style
    /// ([`WindowText::admit`]); what it replaces released first. A block's
    /// row list too short is released and made again at `n` (never grown
    /// beside its old self); its block list is made at once at its page's
    /// count, and a block past it is refused. Whether it was kept.
    pub(crate) fn put(&self, b: usize, r: usize, n: usize, style: &Style, text: SharedString, layout: Arc<LineLayout>) -> bool {
        self.counts.borrow_mut().misses += 1;
        let row = Row { text, layout };
        let want = n.max(r + 1);
        let need = {
            let mut blocks = self.blocks.borrow_mut();
            if let Some(rows) = blocks.get_mut(b) {
                if rows.style.as_ref().is_some_and(|s| s != style) {
                    self.release_rows(rows);
                } else if let Some(old) = rows.rows.get_mut(r).and_then(Option::take) {
                    self.retire(old);
                }
            }
            let list = if blocks.capacity() == 0 { block(self.n_blocks * size_of::<BlockRows>()) } else { 0 };
            let (cap, styled) = blocks.get(b).map_or((0, false), |x| (x.rows.capacity(), x.style.is_some()));
            let rows = if cap < want { block(want * size_of::<Option<Row>>()) - block(cap * size_of::<Option<Row>>()) } else { 0 };
            let style = if styled { 0 } else { style_charge(&style.font) };
            (b < self.n_blocks).then_some(row.bytes() + list + rows + style)
        };
        self.recount();
        let Some(need) = need.filter(|&need| self.window.admit(self.id, self.live.get(), self.retiring(), need, 0)) else {
            self.counts.borrow_mut().refused += 1;
            return false;
        };
        let bytes = row.bytes();
        {
            let mut blocks = self.blocks.borrow_mut();
            if blocks.capacity() == 0 {
                blocks.reserve_exact(self.n_blocks);
            }
            if blocks.len() <= b {
                blocks.resize_with(b + 1, BlockRows::default);
            }
            let rows = &mut blocks[b];
            if rows.rows.capacity() < want {
                for old in std::mem::take(&mut rows.rows).into_iter().flatten() {
                    self.retire(old);
                }
                rows.rows = Vec::with_capacity(want);
            }
            if rows.style.is_none() {
                rows.style = Some(style.clone());
            }
            if rows.rows.len() < want {
                rows.rows.resize_with(want, || None);
            }
            rows.rows[r] = Some(row);
        }
        self.moved(bytes as isize);
        self.recount();
        debug_assert!(self.live.get() <= PAGE_STEADY, "admitted {need}, kept {}", self.live.get());
        true
    }

    /// Block `b`'s row `r` released (it isn't kept now: two lines).
    pub(crate) fn forget(&self, b: usize, r: usize) {
        let old = self.blocks.borrow_mut().get_mut(b).and_then(|rows| rows.rows.get_mut(r)).and_then(Option::take);
        if let Some(old) = old {
            self.retire(old);
        }
    }

    /// Block `b`'s rows from `n` on released (it has `n` now): its row list
    /// keeps its room (charged), or is let go of at none.
    pub(crate) fn trim(&self, b: usize, n: usize) {
        {
            let mut blocks = self.blocks.borrow_mut();
            let Some(rows) = blocks.get_mut(b) else { return };
            if n == 0 {
                self.release_rows(rows);
            } else if rows.rows.len() > n {
                for row in rows.rows.drain(n..).flatten() {
                    self.retire(row);
                }
            }
        }
        self.recount();
    }

    /// Block `b`'s rows released (its rows aren't kept now: not plain).
    pub(crate) fn release_block(&self, b: usize) {
        {
            let mut blocks = self.blocks.borrow_mut();
            let Some(rows) = blocks.get_mut(b) else { return };
            self.release_rows(rows);
        }
        self.recount();
    }

    /// Every row released and its lists and styles let go of. Whether any
    /// row was kept.
    pub(crate) fn release_all(&self) -> bool {
        let blocks = std::mem::take(&mut *self.blocks.borrow_mut());
        let mut any = false;
        for mut rows in blocks {
            any |= rows.rows.iter().any(Option::is_some);
            self.release_rows(&mut rows);
        }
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
}

impl Drop for PageText {
    /// Closed (the page and its blocks gone): its rows released, charged
    /// as retiring for the turnover; it takes itself out of its window's
    /// list (so its own block is freed now), the list freed with none left.
    fn drop(&mut self) {
        self.release_all();
        let w = &self.window;
        let was = w.list();
        {
            let mut pages = w.pages.borrow_mut();
            let me: *const PageText = self;
            pages.retain(|p| !std::ptr::eq(p.as_ptr(), me));
            if pages.is_empty() {
                *pages = Vec::new();
            }
        }
        w.moved(w.list() as isize - was as isize - self.live.get() as isize, 0);
        if w.token.get() == Some(self.id) && w.total() <= WINDOW_STEADY {
            w.token.set(None);
        }
    }
}
