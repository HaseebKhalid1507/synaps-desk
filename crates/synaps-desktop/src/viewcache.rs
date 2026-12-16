//! Open files' view state (DESIGN §9.1): every file tab's line index,
//! parse states and highlighted rows in one budget per window,
//! [`FILE_VIEW_STATE_BYTES`], shared per version across panes (nine panes
//! of one version hold it once). No GPUI.
//!
//! - **Reserved before it is built**, from an estimate that is never below
//!   what it holds ([`Layout::estimate`], [`Prepared::estimate`]), settled
//!   to what it holds after.
//! - **Room** ([`ViewCache::make_room`]): views off screen go first, least
//!   recently used; then views on screen are downgraded, highlighted to
//!   plain (being on screen is no exemption). Past that, refused: the tab
//!   says so.
//! - **Late jobs:** a version's preparation landing after it is no longer
//!   held is dropped ([`ViewCache::ready`]), never brought back; so are
//!   tones made from a preparation it no longer has
//!   ([`ViewCache::store_tones`]).
//! - **Rendered by tab:** a Markdown file's view in each tab that renders
//!   it ([`ViewCache::render`], [`crate::filemd`]) is charged to its
//!   version's entry, by tab, as its tones are; room is made for it as for
//!   any view, and a view on screen gives up its rendered views first
//!   (Rendered → Source), then its highlighting. One whose view is yet to
//!   be made or parsed is pinned from its plan's landing: charged apart,
//!   never evicted nor let go with its tab, until its parse lands
//!   ([`ViewCache::pin`], [`ViewCache::unpin_into`]).
//! - **Tones by tab:** each file tab showing a view has a window of its
//!   own ([`ViewCache::store_tones`]), so panes far apart in one version
//!   each keep theirs and settle (Shady #178 R178-02); a closed tab's goes
//!   ([`ViewCache::keep_tabs`]). A grammar is no view's: it is a job's
//!   ([`crate::filetext::grammar_bytes`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::filetext::{self, Layout, Prepared, Tone};
use crate::wirefiles::SourceId;

/// Per window: all open files' view state.
pub(crate) const FILE_VIEW_STATE_BYTES: usize = 32 << 20;

/// A background job of a view's (one at a time, [`crate::work::Work`]):
/// its preparation, or the tones of the rows around those on screen in a
/// tab (by its id).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FileJob {
    Prepare(ViewKey),
    Tones(ViewKey, u64),
}

impl FileJob {
    pub(crate) fn view(&self) -> ViewKey {
        match self {
            FileJob::Prepare(k) | FileJob::Tones(k, _) => *k,
        }
    }
}

/// Row `ix`'s tones in a window, if it holds them (else none: plain).
pub(crate) fn row_tones(window: Option<&(Range<usize>, Tones)>, ix: usize) -> &[(Range<usize>, Tone)] {
    window.filter(|(r, _)| r.contains(&ix)).and_then(|(r, t)| t.get(ix - r.start)).map_or(&[], Vec::as_slice)
}

/// Whether a window of rows holds every row on screen.
pub(crate) fn covers(window: &Range<usize>, shown: &Range<usize>) -> bool {
    window.start <= shown.start && shown.end <= window.end
}

/// A version as a tab draws it: its source, as lines or (`raw`) as the
/// text the wire carried.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ViewKey {
    pub(crate) source: SourceId,
    pub(crate) raw: bool,
}

/// Rows' tones, by row from a window's start.
pub(crate) type Tones = Arc<Vec<Vec<(Range<usize>, Tone)>>>;

/// A view's highlighting.
#[derive(Clone, Debug)]
pub(crate) enum Hl {
    /// Not asked for yet.
    Unasked,
    /// Its preparation is queued or running.
    Pending,
    Ready(Arc<Prepared>),
    /// Plain: over the cap, no language, refused or downgraded for room.
    Plain,
}

#[derive(Debug)]
struct Entry {
    layout: Arc<Layout>,
    hl: Hl,
    /// By tab: the rows highlighted last for it, and their tones.
    windows: HashMap<u64, (Range<usize>, Tones)>,
    /// Reserved for its preparation while it's pending (its estimate).
    reserved: usize,
    /// Plain for want of room (its caption says so), not by what it is.
    no_room: bool,
    /// Plain: its preparation declined it, too complex (its caption says
    /// so; never asked again: R178-10).
    too_complex: bool,
    /// By tab: what its rendered view holds (its estimate).
    rendered: HashMap<u64, usize>,
    bytes: usize,
    used: u64,
}

#[derive(Debug)]
pub(crate) struct ViewCache {
    cap: usize,
    held: usize,
    peak: usize,
    entries: HashMap<ViewKey, Entry>,
    /// The views on screen (the last frame's): evicted never, downgraded last.
    shown: HashSet<ViewKey>,
    clock: u64,
    /// Rendered views let go while their parse may run ([`ViewCache::pin`]).
    pinned: usize,
    /// Views refused for room (tests, measurements).
    pub(crate) refused: u64,
}

impl Default for ViewCache {
    /// The window's: [`FILE_VIEW_STATE_BYTES`] less the language index's
    /// (resident once a file is first looked at, for the process's life:
    /// [`filetext::INDEX_BYTES`]).
    fn default() -> Self {
        Self::with_cap(FILE_VIEW_STATE_BYTES - filetext::INDEX_BYTES)
    }
}

/// What a tab's window costs beside its tones: its slot in the view's map
/// of them (at most two a window, as a map grows) and its `Arc`'s counts.
pub(crate) const WINDOW_SLOT: usize = 128;

/// What a window's tones hold (their capacities: a `Vec`'s, not a slice's)
/// and its slot.
#[allow(clippy::ptr_arg)]
fn tones_bytes(t: &Vec<Vec<(Range<usize>, Tone)>>) -> usize {
    WINDOW_SLOT
        + std::mem::size_of::<Vec<Vec<(Range<usize>, Tone)>>>()
        + t.capacity() * std::mem::size_of::<Vec<(Range<usize>, Tone)>>()
        + t.iter().map(|r| r.capacity() * std::mem::size_of::<(Range<usize>, Tone)>()).sum::<usize>()
}

impl ViewCache {
    pub(crate) fn with_cap(cap: usize) -> Self {
        ViewCache { cap, held: 0, peak: 0, entries: HashMap::new(), shown: HashSet::new(), clock: 0, pinned: 0, refused: 0 }
    }

    /// The most view state it holds.
    pub(crate) fn cap(&self) -> usize {
        self.cap
    }

    /// View state held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.held
    }

    /// The most held at once.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }

    /// Views held.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// The views on screen now (a frame's): kept before any other.
    pub(crate) fn set_shown(&mut self, shown: HashSet<ViewKey>) {
        self.shown = shown;
    }

    fn charge(&mut self, bytes: usize) {
        self.held += bytes;
        self.peak = self.peak.max(self.held);
    }

    /// Room for `need` more: off-screen views first (least recently used),
    /// then on-screen views' highlighting (least recently used, `keep`'s
    /// last). `false`: none could be made.
    fn make_room(&mut self, need: usize, keep: ViewKey) -> bool {
        let fits = |c: &Self| need <= c.cap.saturating_sub(c.held);
        while !fits(self) {
            let gone =
                self.entries.iter().filter(|(k, _)| !self.shown.contains(k) && **k != keep).min_by_key(|(_, e)| e.used).map(|(k, _)| *k);
            let Some(k) = gone else { break };
            let e = self.entries.remove(&k).expect("present");
            self.held -= e.bytes;
        }
        while !fits(self) {
            let light = self
                .entries
                .iter()
                .filter(|(_, e)| matches!(e.hl, Hl::Ready(_)) || !e.windows.is_empty() || !e.rendered.is_empty())
                .min_by_key(|(k, e)| (**k == keep, e.used))
                .map(|(k, _)| *k);
            let Some(k) = light else { return false };
            // Rendered → Source first, then highlighted → plain.
            let e = self.entries.get_mut(&k).expect("present");
            if e.rendered.is_empty() {
                self.short(k);
            } else {
                let freed: usize = e.rendered.drain().map(|(_, b)| b).sum();
                e.bytes -= freed;
                self.held -= freed;
            }
        }
        true
    }

    /// `key` drawn plain from now on (over the cap, no language, its job
    /// refused, room made): its highlighting, its tones and any
    /// reservation for them let go.
    pub(crate) fn plain(&mut self, key: ViewKey) {
        let Some(e) = self.entries.get_mut(&key) else { return };
        let before = e.bytes;
        e.hl = Hl::Plain;
        e.windows = HashMap::new();
        e.reserved = 0;
        e.bytes = std::mem::size_of::<Entry>() + e.layout.bytes() + e.rendered.values().sum::<usize>();
        self.held -= before - e.bytes;
    }

    /// `key` drawn plain for want of room (refused, or downgraded to make
    /// it): [`ViewCache::plain`], and its caption says why.
    pub(crate) fn short(&mut self, key: ViewKey) {
        self.plain(key);
        if let Some(e) = self.entries.get_mut(&key) {
            e.no_room = true;
        }
    }

    /// Whether `key` is plain for want of room ([`ViewCache::short`]).
    pub(crate) fn no_room(&self, key: ViewKey) -> bool {
        self.entries.get(&key).is_some_and(|e| e.no_room)
    }

    /// Whether `key` is plain, its preparation having declined it
    /// ([`Prepared::declined`]).
    pub(crate) fn too_complex(&self, key: ViewKey) -> bool {
        self.entries.get(&key).is_some_and(|e| e.too_complex)
    }

    /// `key`'s layout, built by `build` if it isn't held: `estimate` (at
    /// least what it will hold) is reserved first, what it holds charged
    /// after. `None`: refused, there's no room.
    pub(crate) fn layout(&mut self, key: ViewKey, estimate: usize, build: impl FnOnce() -> Layout) -> Option<Arc<Layout>> {
        self.clock += 1;
        if let Some(e) = self.entries.get_mut(&key) {
            e.used = self.clock;
            return Some(e.layout.clone());
        }
        let reserve = std::mem::size_of::<Entry>() + estimate;
        if !self.make_room(reserve, key) {
            self.refused += 1;
            return None;
        }
        self.charge(reserve);
        let layout = Arc::new(build());
        let bytes = std::mem::size_of::<Entry>() + layout.bytes();
        self.held -= reserve;
        self.charge(bytes);
        self.entries.insert(
            key,
            Entry {
                layout: layout.clone(),
                hl: Hl::Unasked,
                windows: HashMap::new(),
                reserved: 0,
                no_room: false,
                too_complex: false,
                rendered: HashMap::new(),
                bytes,
                used: self.clock,
            },
        );
        Some(layout)
    }

    /// `key`'s layout, if it's held (a job's: nothing is built).
    pub(crate) fn held_layout(&self, key: ViewKey) -> Option<Arc<Layout>> {
        self.entries.get(&key).map(|e| e.layout.clone())
    }

    /// `key`'s highlighting, if it's held.
    pub(crate) fn hl(&self, key: ViewKey) -> Option<&Hl> {
        self.entries.get(&key).map(|e| &e.hl)
    }

    /// `key`'s highlighting is asked for (its job queued): `estimate` (at
    /// least what its preparation holds) reserved now, settled when it
    /// lands. `false`: no room (it's plain), or not asked for now.
    pub(crate) fn pend(&mut self, key: ViewKey, estimate: usize) -> bool {
        if !matches!(self.entries.get(&key).map(|e| &e.hl), Some(Hl::Unasked)) {
            return false;
        }
        if !self.make_room(estimate, key) {
            self.refused += 1;
            self.short(key);
            return false;
        }
        self.charge(estimate);
        let e = self.entries.get_mut(&key).expect("present");
        e.hl = Hl::Pending;
        e.reserved = estimate;
        e.bytes += estimate;
        true
    }

    /// `key`'s preparation landed: kept if `key` still is and there's
    /// room (else it's plain). `false`: dropped, `key` isn't held (a
    /// version let go of, or replaced, while its job ran).
    pub(crate) fn ready(&mut self, key: ViewKey, p: Prepared) -> bool {
        if !matches!(self.entries.get(&key).map(|e| &e.hl), Some(Hl::Pending)) {
            return false;
        }
        // Its reservation settled: what it holds is charged instead.
        let e = self.entries.get_mut(&key).expect("present");
        let reserved = std::mem::take(&mut e.reserved);
        e.bytes -= reserved;
        self.held -= reserved;
        if p.language().is_none() {
            self.plain(key);
            let e = self.entries.get_mut(&key).expect("present");
            e.too_complex = p.declined();
            return true;
        }
        let bytes = p.bytes();
        if !self.make_room(bytes, key) {
            self.refused += 1;
            self.short(key);
            return true;
        }
        self.charge(bytes);
        let e = self.entries.get_mut(&key).expect("present");
        e.hl = Hl::Ready(Arc::new(p));
        e.bytes += bytes;
        true
    }

    /// `key`'s tones in tab `tab`: the rows of its window and theirs.
    pub(crate) fn window(&self, key: ViewKey, tab: u64) -> Option<(Range<usize>, Tones)> {
        self.entries.get(&key)?.windows.get(&tab).cloned()
    }

    /// Windows and rendered views of tabs `keep` says no to (closed) let
    /// go.
    pub(crate) fn keep_tabs(&mut self, keep: impl Fn(u64) -> bool) {
        let mut freed = 0;
        for e in self.entries.values_mut() {
            e.rendered.retain(|t, b| {
                let kept = keep(*t);
                if !kept {
                    e.bytes -= *b;
                    freed += *b;
                }
                kept
            });
            e.windows.retain(|t, (_, tones)| {
                let kept = keep(*t);
                if !kept {
                    let b = tones_bytes(tones);
                    e.bytes -= b;
                    freed += b;
                }
                kept
            });
        }
        self.held -= freed;
    }

    /// `key` rendered in tab `tab` ([`crate::filemd`]): `bytes` (at least
    /// what its view holds) charged, room made for it as for any view (its
    /// own last). `false`: no room, or `key` isn't held.
    pub(crate) fn render(&mut self, key: ViewKey, tab: u64, bytes: usize) -> bool {
        self.unrender(key, tab);
        if !self.entries.contains_key(&key) || !self.make_room(bytes, key) || !self.entries.contains_key(&key) {
            self.refused += 1;
            return false;
        }
        self.charge(bytes);
        let e = self.entries.get_mut(&key).expect("present");
        e.rendered.insert(tab, bytes);
        e.bytes += bytes;
        true
    }

    /// Whether `key` is rendered in tab `tab` (charged, not let go for
    /// room).
    pub(crate) fn rendered(&self, key: ViewKey, tab: u64) -> bool {
        self.entries.get(&key).is_some_and(|e| e.rendered.contains_key(&tab))
    }

    /// `key`'s rendered view in tab `tab` let go.
    pub(crate) fn unrender(&mut self, key: ViewKey, tab: u64) {
        let Some(e) = self.entries.get_mut(&key) else { return };
        if let Some(b) = e.rendered.remove(&tab) {
            e.bytes -= b;
            self.held -= b;
        }
    }

    /// `key`'s preparation, if it's highlighted (what a tones job makes
    /// its tones from).
    pub(crate) fn prepared(&self, key: ViewKey) -> Option<Arc<Prepared>> {
        match &self.entries.get(&key)?.hl {
            Hl::Ready(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// The tones of rows `want` made from `p` (a job's) landed for tab
    /// `tab`: its window of `key` from now on, if `key` is still
    /// highlighted from `p` and there's room (its old window's first; then
    /// room made, this view downgraded last). `false`: dropped (a late
    /// job's), or refused, the view plain from now on (so no job asks
    /// again).
    pub(crate) fn store_tones(
        &mut self,
        key: ViewKey,
        tab: u64,
        p: &Arc<Prepared>,
        want: Range<usize>,
        tones: Vec<Vec<(Range<usize>, Tone)>>,
    ) -> bool {
        let Some(e) = self.entries.get_mut(&key) else { return false };
        if !matches!(&e.hl, Hl::Ready(q) if Arc::ptr_eq(q, p)) {
            return false;
        }
        let old = e.windows.remove(&tab).map_or(0, |(_, t)| tones_bytes(&t));
        e.bytes -= old;
        self.held -= old;
        let bytes = tones_bytes(&tones);
        if !self.make_room(bytes, key) || !matches!(self.entries.get(&key).map(|e| &e.hl), Some(Hl::Ready(_))) {
            self.refused += 1;
            self.short(key);
            return false;
        }
        self.charge(bytes);
        let e = self.entries.get_mut(&key).expect("present");
        e.windows.insert(tab, (want, Arc::new(tones)));
        e.bytes += bytes;
        true
    }

    /// `key`'s rendered view in tab `tab`, planned and yet to be made or
    /// parsed ([`crate::filemd`]): its charge moved off its entry and held
    /// apart (never evicted, never let go with its tab) until
    /// [`ViewCache::unpin_into`] or [`ViewCache::unpin`]. The bytes pinned
    /// (none if it wasn't rendered).
    pub(crate) fn pin(&mut self, key: ViewKey, tab: u64) -> usize {
        let Some(e) = self.entries.get_mut(&key) else { return 0 };
        let Some(b) = e.rendered.remove(&tab) else { return 0 };
        e.bytes -= b;
        self.pinned += b;
        b
    }

    /// `bytes` pinned for `key`'s rendered view in tab `tab`
    /// ([`ViewCache::pin`]) charged to its entry again, evictable as any
    /// rendered view's: its parse landed. Its entry gone meanwhile, given
    /// back (`false`).
    pub(crate) fn unpin_into(&mut self, key: ViewKey, tab: u64, bytes: usize) -> bool {
        let Some(e) = self.entries.get_mut(&key) else {
            self.unpin(bytes);
            return false;
        };
        self.pinned -= bytes;
        e.bytes += bytes;
        // None other for its tab: rendered again only by its tab's next
        // job, which waits for this one.
        let old = e.rendered.insert(tab, bytes);
        debug_assert!(old.is_none());
        true
    }

    /// `bytes` pinned ([`ViewCache::pin`]) given back: its parse landed.
    pub(crate) fn unpin(&mut self, bytes: usize) {
        self.pinned -= bytes;
        self.held -= bytes;
    }

    /// The bytes pinned (tests).
    #[cfg(test)]
    pub(crate) fn pinned(&self) -> usize {
        self.pinned
    }

    /// What `key`'s rendered view in tab `tab` is charged, if it's in its
    /// entry (tests).
    #[cfg(test)]
    pub(crate) fn rendered_bytes(&self, key: ViewKey, tab: u64) -> Option<usize> {
        self.entries.get(&key)?.rendered.get(&tab).copied()
    }

    /// The cap made `cap` (tests: pressure on what's held).
    #[cfg(test)]
    pub(crate) fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
    }

    /// Whether what's held is its entries' and its pins', exactly (tests).
    #[cfg(test)]
    pub(crate) fn balanced(&self) -> bool {
        self.held == self.entries.values().map(|e| e.bytes).sum::<usize>() + self.pinned
    }

    /// Views whose source is gone (`keep` says no) let go: how many.
    pub(crate) fn retain(&mut self, keep: impl Fn(&ViewKey) -> bool) -> usize {
        let gone: Vec<ViewKey> = self.entries.keys().filter(|k| !keep(k)).copied().collect();
        for k in &gone {
            let e = self.entries.remove(k).expect("present");
            self.held -= e.bytes;
        }
        gone.len()
    }

    /// Every view held (tests).
    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<ViewKey> {
        let mut k: Vec<ViewKey> = self.entries.keys().copied().collect();
        k.sort();
        k
    }

    /// What `key` holds (tests, measurements).
    #[cfg(test)]
    pub(crate) fn bytes_of(&self, key: ViewKey) -> Option<usize> {
        self.entries.get(&key).map(|e| e.bytes)
    }
}

#[cfg(test)]
#[path = "viewcache_tests.rs"]
mod tests;
