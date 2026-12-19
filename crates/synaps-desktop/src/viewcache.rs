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
//! - **Beside the views** ([`Extra`]): a Changes entry's body and a diff
//!   (a tab's last-change marks), each by what it's made of, in the same
//!   budget: asked for with a reservation ([`ViewCache::ask`]), settled
//!   when its job lands ([`ViewCache::got`]; a late one's dropped), let go
//!   of off screen first; one on screen there's no room for is said so,
//!   never asked again while it's held.
//! - **Built off the UI thread** ([`ViewCache::cold`]): a retained output's
//!   line index (Shady #205 R205-01) is never built on a frame. Its view
//!   is reserved when a tab first shows it, its job queued under the work
//!   budget, its source borrowed while it runs; it lands only on that very
//!   version while one is still asked for ([`ViewCache::built`]: a version
//!   is never reused, so a replaced or closed tab's lands on nothing).
//!   Meanwhile its tab says it's being indexed; refused for room, it says
//!   so, and it's asked for again only once no tab shows it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::changes::Body;
use crate::diff::Diff;
use crate::filetext::{self, Layout, Prepared, Tone};
use crate::wirefiles::{SourceId, Whole};

/// Per window: all open files' view state.
pub(crate) const FILE_VIEW_STATE_BYTES: usize = 32 << 20;

/// A background job of a view's (one at a time, [`crate::work::Work`]):
/// its preparation, or the tones of the rows around those on screen in a
/// tab (by its id); or what's made beside views ([`Extra`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FileJob {
    Prepare(ViewKey),
    Tones(ViewKey, u64),
    Make(Extra),
    /// A text document's one read ([`crate::wirefiles::DocInput`]).
    Doc(u64),
    /// A retained output's line index, built off the UI thread
    /// ([`ViewCache::cold`], R205-01).
    Layout(ViewKey),
    /// A wire PDF's one check (`p3b-source.md` §4), keyed by its source:
    /// it lands only while its document still asks for that source.
    Pdf(SourceId),
    /// A replace's copy of a wire PDF, checked against what its document
    /// holds (`p3b-source.md` §7), by its job.
    Copy(u64),
}

impl FileJob {
    /// The view it's for (none: an extra's, a document's).
    pub(crate) fn view(&self) -> Option<ViewKey> {
        match self {
            FileJob::Prepare(k) | FileJob::Tones(k, _) | FileJob::Layout(k) => Some(*k),
            FileJob::Make(_) | FileJob::Doc(_) | FileJob::Pdf(_) | FileJob::Copy(_) => None,
        }
    }
}

/// View state beside a version's view, by what it's made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Extra {
    /// A Changes entry's body: its call's input, the version it followed
    /// (a write's), the path (a multi_edit's ops: a hash of its key).
    Body { input: SourceId, prev: Option<Whole>, path: u64 },
    /// A diff from one whole text to another (a tab's last change).
    Diff(Whole, Whole),
}

impl Extra {
    /// The sources it's made from.
    pub(crate) fn sources(&self) -> impl Iterator<Item = SourceId> {
        let (a, b) = match *self {
            Extra::Body { input, prev, .. } => (Some(input), prev.map(|w| w.source)),
            Extra::Diff(a, b) => (Some(a.source), Some(b.source)),
        };
        a.into_iter().chain(b)
    }
}

/// What an [`Extra`] is now.
#[derive(Clone, Debug)]
pub(crate) enum Got {
    /// Its job is queued or running.
    Pending,
    Body(Arc<Body>),
    Diff(Arc<Diff>),
    /// No room for it (said; not asked again while this is held).
    NoRoom,
}

#[derive(Debug)]
struct Side {
    got: Got,
    /// Reserved for it while it's pending.
    reserved: usize,
    bytes: usize,
    used: u64,
}

/// What an extra's slot costs beside what it holds.
pub(crate) const EXTRA_SLOT: usize = 96;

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
    /// What's made beside the views, and those on screen (the last
    /// frame's).
    extras: HashMap<Extra, Side>,
    shown_extras: HashSet<Extra>,
    /// Layouts asked for, to be built off the UI thread ([`Cold`]): what
    /// each reserved, or no room for it.
    building: HashMap<ViewKey, Building>,
}

/// A layout being built off the UI thread: what its view reserved, or
/// (`no_room`) none, refused.
#[derive(Debug)]
struct Building {
    reserved: usize,
    no_room: bool,
}

/// A layout built off the UI thread as a tab finds it ([`ViewCache::cold`]).
#[derive(Clone, Debug)]
pub(crate) enum Cold {
    /// Held: drawn.
    Held(Arc<Layout>),
    /// Asked for now, its view reserved: its job to be queued.
    Asked,
    /// Its job is queued or running.
    Pending,
    /// No room for it (its view, or its job's work): said.
    NoRoom,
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
        ViewCache {
            cap,
            held: 0,
            peak: 0,
            entries: HashMap::new(),
            shown: HashSet::new(),
            clock: 0,
            pinned: 0,
            refused: 0,
            extras: HashMap::new(),
            shown_extras: HashSet::new(),
            building: HashMap::new(),
        }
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
        self.room(need, Some(keep), None)
    }

    /// [`ViewCache::make_room`] for `need`, never taking `keep` (a view)
    /// or `keep_extra`: off-screen views and extras first (least recently
    /// used), then on-screen views' highlighting, then on-screen extras
    /// (said: no room). `false`: none could be made.
    fn room(&mut self, need: usize, keep: Option<ViewKey>, keep_extra: Option<Extra>) -> bool {
        let fits = |c: &Self| need <= c.cap.saturating_sub(c.held);
        while !fits(self) {
            let view = self
                .entries
                .iter()
                .filter(|(k, _)| !self.shown.contains(k) && Some(**k) != keep)
                .min_by_key(|(_, e)| e.used)
                .map(|(k, e)| (e.used, *k));
            let extra = self
                .extras
                .iter()
                .filter(|(k, x)| !self.shown_extras.contains(k) && Some(**k) != keep_extra && x.bytes > EXTRA_SLOT)
                .min_by_key(|(_, x)| x.used)
                .map(|(k, x)| (x.used, *k));
            match (view, extra) {
                (Some((a, k)), Some((b, _))) if a <= b => self.drop_view(k),
                (Some((_, k)), None) => self.drop_view(k),
                (_, Some((_, x))) => self.drop_extra(x),
                (None, None) => break,
            }
        }
        while !fits(self) {
            let light = self
                .entries
                .iter()
                .filter(|(_, e)| matches!(e.hl, Hl::Ready(_)) || !e.windows.is_empty() || !e.rendered.is_empty())
                .min_by_key(|(k, e)| (Some(**k) == keep, e.used))
                .map(|(k, _)| *k);
            // None left: on to the extras on screen (Shady #180: `break`).
            let Some(k) = light else { break };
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
        while !fits(self) {
            // On screen too: said, not asked again while it's held.
            let x = self
                .extras
                .iter()
                .filter(|(k, x)| Some(**k) != keep_extra && x.bytes > EXTRA_SLOT)
                .min_by_key(|(_, x)| x.used)
                .map(|(k, _)| *k);
            let Some(x) = x else { return false };
            self.no_room_for(x);
        }
        true
    }

    fn drop_view(&mut self, k: ViewKey) {
        let e = self.entries.remove(&k).expect("present");
        self.held -= e.bytes;
    }

    fn drop_extra(&mut self, k: Extra) {
        let x = self.extras.remove(&k).expect("present");
        self.held -= x.bytes;
    }

    /// `k` has no room: what it held let go, its slot says so.
    fn no_room_for(&mut self, k: Extra) {
        let x = self.extras.get_mut(&k).expect("present");
        self.held -= x.bytes - EXTRA_SLOT;
        (x.got, x.reserved, x.bytes) = (Got::NoRoom, 0, EXTRA_SLOT);
    }

    /// The extras on screen now (a frame's): let go of last.
    pub(crate) fn set_shown_extras(&mut self, shown: HashSet<Extra>) {
        self.shown_extras = shown;
    }

    /// `k`, if it's held (asked for, made, or refused).
    pub(crate) fn extra(&mut self, k: Extra) -> Option<Got> {
        self.clock += 1;
        let x = self.extras.get_mut(&k)?;
        x.used = self.clock;
        Some(x.got.clone())
    }

    /// `k`, if it's held, as it is (nothing touched: a layout's look).
    pub(crate) fn peek(&self, k: Extra) -> Option<Got> {
        self.extras.get(&k).map(|x| x.got.clone())
    }

    /// Whether `k`'s job is wanted (it's pending).
    pub(crate) fn pending(&self, k: Extra) -> bool {
        self.extras.get(&k).is_some_and(|x| matches!(x.got, Got::Pending))
    }

    /// `k`'s job was refused (no room in the work budget): said so.
    pub(crate) fn no_room_extra(&mut self, k: Extra) {
        if self.pending(k) {
            self.refused += 1;
            self.no_room_for(k);
        }
    }

    /// `k` is asked for (its job to be queued): `estimate` (at least what
    /// it holds) reserved now. `false`: held already, or no room (said).
    pub(crate) fn ask(&mut self, k: Extra, estimate: usize) -> bool {
        if self.extras.contains_key(&k) {
            return false;
        }
        self.clock += 1;
        let reserve = EXTRA_SLOT + estimate;
        // Over the whole budget: refused before anything is let go of.
        if reserve > self.cap || !self.room(reserve, None, None) {
            self.refused += 1;
            if self.room(EXTRA_SLOT, None, None) {
                self.charge(EXTRA_SLOT);
                self.extras.insert(k, Side { got: Got::NoRoom, reserved: 0, bytes: EXTRA_SLOT, used: self.clock });
            }
            return false;
        }
        self.charge(reserve);
        self.extras.insert(k, Side { got: Got::Pending, reserved: estimate, bytes: reserve, used: self.clock });
        true
    }

    /// `k` made now, without a job (a projection's change, known from its
    /// edit): kept if there's room.
    pub(crate) fn put(&mut self, k: Extra, got: Got, bytes: usize) -> bool {
        self.ask(k, bytes) && self.got(k, got, bytes)
    }

    /// `k`'s job landed with `got` (holding `bytes`): kept if `k` is still
    /// pending and there's room (else no room, said). `false`: dropped (a
    /// late job's: `k` let go of meanwhile) or refused.
    pub(crate) fn got(&mut self, k: Extra, got: Got, bytes: usize) -> bool {
        let Some(x) = self.extras.get_mut(&k).filter(|x| matches!(x.got, Got::Pending)) else { return false };
        let reserved = std::mem::take(&mut x.reserved);
        x.bytes -= reserved;
        self.held -= reserved;
        if !self.room(bytes, None, Some(k)) {
            self.refused += 1;
            let x = self.extras.get_mut(&k).expect("present");
            x.got = Got::NoRoom;
            return false;
        }
        self.charge(bytes);
        let x = self.extras.get_mut(&k).expect("present");
        (x.got, x.bytes) = (got, x.bytes + bytes);
        true
    }

    /// Extras `keep` says no to (no tab draws them now, or their sources
    /// are gone) let go: how many.
    pub(crate) fn retain_extras(&mut self, keep: impl Fn(&Extra) -> bool) -> usize {
        let gone: Vec<Extra> = self.extras.keys().filter(|k| !keep(k)).copied().collect();
        for k in &gone {
            self.drop_extra(*k);
        }
        gone.len()
    }

    /// `k` let go of, if it's held.
    pub(crate) fn forget(&mut self, k: Extra) {
        if self.extras.contains_key(&k) {
            self.drop_extra(k);
        }
    }

    /// Extras held (tests, measurements).
    #[cfg(test)]
    pub(crate) fn extras(&self) -> usize {
        self.extras.len()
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

    /// `key`'s layout if it's held; else asked for, built off the UI
    /// thread (R205-01), never here: `estimate` (at least what it will
    /// hold) reserved now, settled when it lands ([`ViewCache::built`]).
    /// Refused for room, it's said; asked again only once no tab shows it
    /// ([`ViewCache::retain_building`]).
    pub(crate) fn cold(&mut self, key: ViewKey, estimate: usize) -> Cold {
        self.clock += 1;
        if let Some(e) = self.entries.get_mut(&key) {
            e.used = self.clock;
            return Cold::Held(e.layout.clone());
        }
        if let Some(b) = self.building.get(&key) {
            return if b.no_room { Cold::NoRoom } else { Cold::Pending };
        }
        let reserve = std::mem::size_of::<Entry>() + estimate;
        if !self.make_room(reserve, key) {
            self.refused += 1;
            self.building.insert(key, Building { reserved: 0, no_room: true });
            return Cold::NoRoom;
        }
        self.charge(reserve);
        self.building.insert(key, Building { reserved: reserve, no_room: false });
        Cold::Asked
    }

    /// Whether `key`'s layout is asked for and not yet built (its job
    /// wanted).
    pub(crate) fn building(&self, key: ViewKey) -> bool {
        self.building.get(&key).is_some_and(|b| !b.no_room)
    }

    /// `key`'s layout, while it's asked for and not held: `Some(false)`
    /// being built, `Some(true)` no room for it.
    pub(crate) fn unbuilt(&self, key: ViewKey) -> Option<bool> {
        self.building.get(&key).map(|b| b.no_room)
    }

    /// `key`'s job refused (no room in the work budget): its reservation
    /// given back, and its tab says so.
    pub(crate) fn no_room_to_build(&mut self, key: ViewKey) {
        if let Some(b) = self.building.get_mut(&key).filter(|b| !b.no_room) {
            self.held -= std::mem::take(&mut b.reserved);
            b.no_room = true;
            self.refused += 1;
        }
    }

    /// `key`'s layout, built off the UI thread, landed: held if it's
    /// still asked for, its reservation settled to what it holds (never
    /// more). `false`: dropped, a late one's (its version let go of, its
    /// tab closed or showing another, while it was built).
    pub(crate) fn built(&mut self, key: ViewKey, layout: Layout) -> bool {
        if !self.building(key) {
            return false;
        }
        let b = self.building.remove(&key).expect("present");
        self.held -= b.reserved;
        let bytes = std::mem::size_of::<Entry>() + layout.bytes();
        self.charge(bytes);
        self.entries.insert(
            key,
            Entry {
                layout: Arc::new(layout),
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
        true
    }

    /// Layouts asked for that `keep` says no to (no tab holds their
    /// version) let go, their reservations with them; one refused for
    /// room that `shown` says no to (no tab shows it) is forgotten, to be
    /// asked for again when one does. How many went.
    pub(crate) fn retain_building(&mut self, keep: impl Fn(&ViewKey) -> bool, shown: impl Fn(&ViewKey) -> bool) -> usize {
        let gone: Vec<ViewKey> = self.building.iter().filter(|(k, b)| !keep(k) || (b.no_room && !shown(k))).map(|(k, _)| *k).collect();
        for k in &gone {
            let b = self.building.remove(k).expect("present");
            self.held -= b.reserved;
        }
        gone.len()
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

    /// Whether what's held is its entries', its extras' and its pins',
    /// exactly (tests).
    #[cfg(test)]
    pub(crate) fn balanced(&self) -> bool {
        self.held == self.entries.values().map(|e| e.bytes).sum::<usize>() + self.extra_bytes() + self.pinned
    }

    /// What its extras hold (tests).
    #[cfg(test)]
    pub(crate) fn extra_bytes(&self) -> usize {
        self.extras.values().map(|x| x.bytes).sum()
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
