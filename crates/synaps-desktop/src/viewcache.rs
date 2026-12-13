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
//! - **Grammars:** views of at most [`LANGUAGES_HELD`] languages are kept
//!   highlighted off screen ([`ViewCache::ready`]): a language's grammar
//!   (megabytes, compiled as it parses) goes with its last view.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::filetext::{Layout, Prepared, Tone};
use crate::wirefiles::SourceId;

/// Per window: all open files' view state.
pub(crate) const FILE_VIEW_STATE_BYTES: usize = 32 << 20;

/// Languages whose views are kept highlighted off screen: past them, the
/// least recently used off screen of another language is drawn plain, so
/// its grammar can go ([`crate::filetext::Grammar`]).
pub(crate) const LANGUAGES_HELD: usize = 3;

/// Red shim (R178-02).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const WINDOW_SLOT: usize = 128;

/// A background job of a view's (one at a time, [`crate::work::Work`]):
/// its preparation, or the tones of the rows around those on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FileJob {
    Prepare(ViewKey),
    Tones(ViewKey),
}

impl FileJob {
    pub(crate) fn view(&self) -> ViewKey {
        match self {
            FileJob::Prepare(k) | FileJob::Tones(k) => *k,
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
    /// The rows highlighted last, and their tones.
    window: Option<(Range<usize>, Tones)>,
    /// Reserved for its preparation while it's pending (its estimate).
    reserved: usize,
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
    /// Views refused for room (tests, measurements).
    pub(crate) refused: u64,
}

impl Default for ViewCache {
    fn default() -> Self {
        Self::with_cap(FILE_VIEW_STATE_BYTES)
    }
}

/// What a window's tones hold (their capacities: a `Vec`'s, not a slice's).
#[allow(clippy::ptr_arg)]
fn tones_bytes(t: &Vec<Vec<(Range<usize>, Tone)>>) -> usize {
    std::mem::size_of::<Vec<Vec<(Range<usize>, Tone)>>>()
        + t.capacity() * std::mem::size_of::<Vec<(Range<usize>, Tone)>>()
        + t.iter().map(|r| r.capacity() * std::mem::size_of::<(Range<usize>, Tone)>()).sum::<usize>()
}

impl ViewCache {
    pub(crate) fn with_cap(cap: usize) -> Self {
        ViewCache { cap, held: 0, peak: 0, entries: HashMap::new(), shown: HashSet::new(), clock: 0, refused: 0 }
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
                .filter(|(_, e)| matches!(e.hl, Hl::Ready(_)) || e.window.is_some())
                .min_by_key(|(k, e)| (**k == keep, e.used))
                .map(|(k, _)| *k);
            let Some(k) = light else { return false };
            self.plain(k);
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
        e.window = None;
        e.reserved = 0;
        e.bytes = std::mem::size_of::<Entry>() + e.layout.bytes();
        self.held -= before - e.bytes;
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
        self.entries.insert(key, Entry { layout: layout.clone(), hl: Hl::Unasked, window: None, reserved: 0, bytes, used: self.clock });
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
            self.plain(key);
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
            return true;
        }
        let bytes = p.bytes();
        if !self.make_room(bytes, key) {
            self.refused += 1;
            self.plain(key);
            return true;
        }
        self.charge(bytes);
        let e = self.entries.get_mut(&key).expect("present");
        e.hl = Hl::Ready(Arc::new(p));
        e.bytes += bytes;
        self.languages(key);
        true
    }

    /// Views highlighted in more than [`LANGUAGES_HELD`] languages: the
    /// least recently used off screen of a language not `keep`'s drawn
    /// plain, until they aren't (or all of them are on screen).
    fn languages(&mut self, keep: ViewKey) {
        let lang = |e: &Entry| match &e.hl {
            Hl::Ready(p) => p.language().map(str::to_string),
            _ => None,
        };
        let mine = self.entries.get(&keep).and_then(lang);
        loop {
            let held: HashSet<String> = self.entries.values().filter_map(lang).collect();
            if held.len() <= LANGUAGES_HELD {
                return;
            }
            let other = self
                .entries
                .iter()
                .filter(|(k, e)| !self.shown.contains(k) && lang(e).is_some_and(|l| Some(&l) != mine.as_ref()))
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| *k);
            let Some(k) = other else { return };
            self.plain(k);
        }
    }

    /// `key`'s tones: the rows of its window and theirs.
    pub(crate) fn window(&self, key: ViewKey, _tab: u64) -> Option<(Range<usize>, Tones)> {
        self.entries.get(&key)?.window.clone()
    }

    /// `key`'s preparation, if it's highlighted (what a tones job makes
    /// its tones from).
    pub(crate) fn prepared(&self, key: ViewKey) -> Option<Arc<Prepared>> {
        match &self.entries.get(&key)?.hl {
            Hl::Ready(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// The tones of rows `want` made from `p` (a job's) landed: `key`'s
    /// window from now on, if `key` is still highlighted from `p` and
    /// there's room (its old window's first; then room made, this view
    /// downgraded last). `false`: dropped (a late job's), or refused, the
    /// view plain from now on (so no job asks again).
    /// Red shim (R178-01).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn no_room(&self, _key: ViewKey) -> bool {
        todo!()
    }

    /// Red shim (R178-02): no tab's own.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn keep_tabs(&mut self, _keep: impl Fn(u64) -> bool) {}

    pub(crate) fn store_tones(
        &mut self,
        key: ViewKey,
        _tab: u64,
        p: &Arc<Prepared>,
        want: Range<usize>,
        tones: Vec<Vec<(Range<usize>, Tone)>>,
    ) -> bool {
        let Some(e) = self.entries.get_mut(&key) else { return false };
        if !matches!(&e.hl, Hl::Ready(q) if Arc::ptr_eq(q, p)) {
            return false;
        }
        let old = e.window.take().map_or(0, |(_, t)| tones_bytes(&t));
        e.bytes -= old;
        self.held -= old;
        let bytes = tones_bytes(&tones);
        if !self.make_room(bytes, key) || !matches!(self.entries.get(&key).map(|e| &e.hl), Some(Hl::Ready(_))) {
            self.refused += 1;
            self.plain(key);
            return false;
        }
        self.charge(bytes);
        let e = self.entries.get_mut(&key).expect("present");
        e.window = Some((want, Arc::new(tones)));
        e.bytes += bytes;
        true
    }

    /// Views whose source is gone (`keep` says no) let go.
    pub(crate) fn retain(&mut self, keep: impl Fn(&ViewKey) -> bool) {
        let gone: Vec<ViewKey> = self.entries.keys().filter(|k| !keep(k)).copied().collect();
        for k in gone {
            let e = self.entries.remove(&k).expect("present");
            self.held -= e.bytes;
        }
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
