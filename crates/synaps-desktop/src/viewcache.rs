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
#![allow(dead_code, unused_variables, unused_imports, unused_mut, reason = "red: P1b's stubs")]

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

/// A background job of a view's (one at a time, [`crate::work::Work`]):
/// its preparation, or the tones of the rows around those on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FileJob {
    Prepare(ViewKey),
    Tones(ViewKey),
}

impl FileJob {
    pub(crate) fn view(&self) -> ViewKey {
        todo!()
    }
}

/// Row `ix`'s tones in a window, if it holds them (else none: plain).
pub(crate) fn row_tones(window: Option<&(Range<usize>, Tones)>, ix: usize) -> &[(Range<usize>, Tone)] {
    todo!()
}

/// Whether a window of rows holds every row on screen.
pub(crate) fn covers(window: &Range<usize>, shown: &Range<usize>) -> bool {
    todo!()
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
    todo!()
}

impl ViewCache {
    pub(crate) fn with_cap(cap: usize) -> Self {
        ViewCache { cap, held: 0, peak: 0, entries: HashMap::new(), shown: HashSet::new(), clock: 0, refused: 0 }
    }

    /// View state held now.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        todo!()
    }

    /// The most held at once.
    #[cfg(test)]
    pub(crate) fn peak(&self) -> usize {
        todo!()
    }

    /// Views held.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        todo!()
    }

    /// The views on screen now (a frame's): kept before any other.
    pub(crate) fn set_shown(&mut self, shown: HashSet<ViewKey>) {
        todo!()
    }

    fn charge(&mut self, bytes: usize) {
        todo!()
    }

    /// Room for `need` more: off-screen views first (least recently used),
    /// then on-screen views' highlighting (least recently used, `keep`'s
    /// last). `false`: none could be made.
    fn make_room(&mut self, need: usize, keep: ViewKey) -> bool {
        todo!()
    }

    /// `key` drawn plain from now on (over the cap, no language, its job
    /// refused, room made): its highlighting, its tones and any
    /// reservation for them let go.
    pub(crate) fn plain(&mut self, key: ViewKey) {
        todo!()
    }

    /// `key`'s layout, built by `build` if it isn't held: `estimate` (at
    /// least what it will hold) is reserved first, what it holds charged
    /// after. `None`: refused, there's no room.
    pub(crate) fn layout(&mut self, key: ViewKey, estimate: usize, build: impl FnOnce() -> Layout) -> Option<Arc<Layout>> {
        todo!()
    }

    /// `key`'s layout, if it's held (a job's: nothing is built).
    pub(crate) fn held_layout(&self, key: ViewKey) -> Option<Arc<Layout>> {
        todo!()
    }

    /// `key`'s highlighting, if it's held.
    pub(crate) fn hl(&self, key: ViewKey) -> Option<&Hl> {
        todo!()
    }

    /// `key`'s highlighting is asked for (its job queued): `estimate` (at
    /// least what its preparation holds) reserved now, settled when it
    /// lands. `false`: no room (it's plain), or not asked for now.
    pub(crate) fn pend(&mut self, key: ViewKey, estimate: usize) -> bool {
        todo!()
    }

    /// `key`'s preparation landed: kept if `key` still is and there's
    /// room (else it's plain). `false`: dropped, `key` isn't held (a
    /// version let go of, or replaced, while its job ran).
    pub(crate) fn ready(&mut self, key: ViewKey, p: Prepared) -> bool {
        todo!()
    }

    /// Views highlighted in more than [`LANGUAGES_HELD`] languages: the
    /// least recently used off screen of a language not `keep`'s drawn
    /// plain, until they aren't (or all of them are on screen).
    fn languages(&mut self, keep: ViewKey) {
        todo!()
    }

    /// `key`'s tones: the rows of its window and theirs.
    pub(crate) fn window(&self, key: ViewKey) -> Option<(Range<usize>, Tones)> {
        todo!()
    }

    /// `key`'s preparation, if it's highlighted (what a tones job makes
    /// its tones from).
    pub(crate) fn prepared(&self, key: ViewKey) -> Option<Arc<Prepared>> {
        todo!()
    }

    /// The tones of rows `want` made from `p` (a job's) landed: `key`'s
    /// window from now on, if `key` is still highlighted from `p` and
    /// there's room (its old window's first; then room made, this view
    /// downgraded last). `false`: dropped (a late job's), or refused, the
    /// view plain from now on (so no job asks again).
    pub(crate) fn store_tones(
        &mut self,
        key: ViewKey,
        p: &Arc<Prepared>,
        want: Range<usize>,
        tones: Vec<Vec<(Range<usize>, Tone)>>,
    ) -> bool {
        todo!()
    }

    /// Views whose source is gone (`keep` says no) let go.
    pub(crate) fn retain(&mut self, keep: impl Fn(&ViewKey) -> bool) {
        todo!()
    }

    /// Every view held (tests).
    #[cfg(test)]
    pub(crate) fn keys(&self) -> Vec<ViewKey> {
        todo!()
    }

    /// What `key` holds (tests, measurements).
    #[cfg(test)]
    pub(crate) fn bytes_of(&self, key: ViewKey) -> Option<usize> {
        todo!()
    }
}

#[cfg(test)]
#[path = "viewcache_tests.rs"]
mod tests;
