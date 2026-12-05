//! Tests only, with `--features measure`: what each of a window's draws
//! did, draw by draw, for timing runs (main before and after a GPUI
//! upgrade; agent pages' gate). Off, the root draws as it ships.
//!
//! Two kinds of evidence, kept apart:
//! - **Who rendered.** Each view counts its renders per window
//!   ([`rendered`]); the root notes the counts as each draw begins, in its
//!   render, before any view under it renders ([`began`]). A view renders
//!   only in a draw, so a draw's renders are the counts at the next draw's
//!   beginning (or at the block's end) minus its own: exact, whatever path
//!   the render took (an uncached view pane renders in the app's layout; a
//!   cached one in its deferred prepaint).
//! - **When GPUI drew what.** Four marks among the window's deferred draws
//!   ([`marker`]) time what GPUI drew between them: A..B the app's own
//!   deferred draws (its view pane, drawn apart: replayed with the app's
//!   record, or drawn again), B..C Usage's Live now, C..D the beat layer;
//!   and the app's view's element is timed in place ([`watched`]). A band
//!   is a span in GPUI's order, not a subtree's timer: a render can fall
//!   outside its view's band (the uncached pane's, before A), and a later
//!   round or a higher priority's draw outside its parent's. So a band is
//!   never added to a render's time, and a population picks its frames by
//!   who rendered, not by a band's length.
//!
//! Every note carries its window and the moment it was taken, and [`join`]
//! files it under the draw of that window whose span holds it (GPUI's own
//! record of the draw, [`FrameTiming`]). A note of the window in no draw, a
//! draw without its beginning or with two, a draw's renders that its notes
//! don't account for, or marks out of order fail the join: nothing is
//! dropped quietly. Other windows' notes are counted and left out.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::*;

/// A view that counts its renders ([`rendered`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// The app's view.
    App,
    /// A view pane (Settings, Usage), however it is drawn.
    Pane,
    /// A view pane drawn uncached: a draw replayed the app's view since its
    /// last frame (`Motion::pane_cache_holds`). Its render counts as
    /// [`What::Pane`] too.
    Uncached,
    /// Usage's Live now.
    Live,
    /// A page's view (agent pages: [`crate::page`]).
    Page,
}

const WHATS: [What; 5] = [What::App, What::Pane, What::Uncached, What::Live, What::Page];

/// Each view's renders in a window so far (or in a draw), by [`What`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts([u64; 5]);

impl Counts {
    /// Counts in [`What`]'s order, the rest 0 (tests).
    pub(crate) fn from_slice(c: &[u64]) -> Counts {
        let mut out = Counts::default();
        out.0[..c.len()].copy_from_slice(c);
        out
    }

    pub(crate) fn of(&self, w: What) -> u64 {
        self.0[w as usize]
    }

    /// Whether `w` rendered (a draw's counts).
    pub(crate) fn did(&self, w: What) -> bool {
        self.of(w) > 0
    }

    /// The renders from `self` to `later`; `None` if a count went back.
    fn to(self, later: Counts) -> Option<Counts> {
        let mut out = [0; 5];
        for (i, o) in out.iter_mut().enumerate() {
            *o = later.0[i].checked_sub(self.0[i])?;
        }
        Some(Counts(out))
    }

    /// `app0/pane1/uncached1/live0/page0`: a draw's renders as a tag.
    pub(crate) fn tag(&self) -> String {
        let f = |w: What| u8::from(self.did(w));
        format!("app{}/pane{}/uncached{}/live{}/page{}", f(What::App), f(What::Pane), f(What::Uncached), f(What::Live), f(What::Page))
    }
}

/// What was noted, and when ([`Entry`]).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Note {
    /// A draw began: the root's render, the window's counts then.
    Began(Counts),
    /// Mark `n` (0 to 3: A to D) prepainted, or painted.
    Mark { n: u8, paint: bool },
    /// The app's view's element: its prepaint and its paint (ns).
    App { prepaint: u64, paint: u64 },
    /// A view rendered.
    Rendered(What),
    /// A page's port drew the page (agent pages): its whole work, its
    /// views' share, and whether a page view rendered in it.
    Port(PortDraw),
}

/// A page port's draw ([`Note::Port`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PortDraw {
    pub(crate) total_ns: u64,
    pub(crate) views_ns: u64,
    pub(crate) rendered: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) window: WindowId,
    pub(crate) at: Instant,
    pub(crate) note: Note,
}

thread_local! {
    /// The notes while a block is recorded (`None`: none kept).
    static NOTES: RefCell<Option<Vec<Entry>>> = const { RefCell::new(None) };
    /// Each window's renders so far.
    static COUNTS: RefCell<HashMap<WindowId, Counts>> = RefCell::default();
}

fn push(window: WindowId, note: Note) {
    let at = Instant::now();
    NOTES.with(|n| {
        if let Some(v) = n.borrow_mut().as_mut() {
            v.push(Entry { window, at, note });
        }
    });
}

/// Notes kept from now on (a block begins).
pub(crate) fn record() {
    NOTES.with(|n| *n.borrow_mut() = Some(Vec::new()));
}

/// The notes since [`record`]; none kept from now on.
pub(crate) fn take() -> Vec<Entry> {
    NOTES.with(|n| n.borrow_mut().take().unwrap_or_default())
}

/// Window `w`'s renders so far.
pub(crate) fn counts(w: WindowId) -> Counts {
    COUNTS.with(|c| c.borrow().get(&w).copied().unwrap_or_default())
}

/// `what` rendered in `window`.
pub(crate) fn rendered(window: &Window, what: What) {
    rendered_in(window.window_handle().window_id(), what);
}

/// `what` rendered in window `id` (a view that keeps its window's id).
pub(crate) fn rendered_in(id: WindowId, what: What) {
    COUNTS.with(|c| c.borrow_mut().entry(id).or_default().0[what as usize] += 1);
    push(id, Note::Rendered(what));
}

/// A page's port drew the page in `window` ([`Note::Port`]).
pub(crate) fn port(window: &Window, draw: PortDraw) {
    push(window.window_handle().window_id(), Note::Port(draw));
}

/// The root's render: a draw of `window` begins.
pub(crate) fn began(window: &Window) {
    let id = window.window_handle().window_id();
    push(id, Note::Began(counts(id)));
}

/// Mark `n` (0 to 3: A to D): the root defers it among its deferred
/// draws, at the priority each band ends at (after the draws of that
/// priority deferred before it).
pub(crate) fn marker(n: u8) -> AnyElement {
    Marker { n }.into_any_element()
}

/// The app's view's element, timed in place: its prepaint (a render,
/// layout and prepaint, or its record's copy) and its paint.
pub(crate) fn watched(app: AnyElement) -> AnyElement {
    Watch { child: app }.into_any_element()
}

struct Marker {
    n: u8,
}

impl IntoElement for Marker {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Marker {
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
        (window.request_layout(Style { position: Position::Absolute, ..Style::default() }, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        push(window.window_handle().window_id(), Note::Mark { n: self.n, paint: false });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        push(window.window_handle().window_id(), Note::Mark { n: self.n, paint: true });
    }
}

struct Watch {
    child: AnyElement,
}

impl IntoElement for Watch {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Watch {
    type RequestLayoutState = ();
    type PrepaintState = u64;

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
    ) -> u64 {
        let t = Instant::now();
        self.child.prepaint(window, cx);
        t.elapsed().as_nanos() as u64
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut u64,
        window: &mut Window,
        cx: &mut App,
    ) {
        let t = Instant::now();
        self.child.paint(window, cx);
        let paint = t.elapsed().as_nanos() as u64;
        push(window.window_handle().window_id(), Note::App { prepaint: *prepaint, paint });
    }
}

/// One draw of the measured window, and what its notes say of it.
#[derive(Clone, Debug)]
pub(crate) struct Drawn {
    /// GPUI's record of it.
    pub(crate) timing: FrameTiming,
    /// Its renders, view by view (exact: [`Counts`] moved across it).
    pub(crate) did: Counts,
    /// The marks A to D: each one's prepaint and paint.
    pub(crate) marks: [(Instant, Instant); 4],
    /// The app's view's element: its prepaint and its paint (ns).
    pub(crate) app: (u64, u64),
    /// Each render in it, when.
    pub(crate) renders: Vec<(What, Instant)>,
    /// The page's port's draw, if the port drew the page.
    pub(crate) port: Option<PortDraw>,
}

fn ns(d: std::time::Duration) -> u64 {
    d.as_nanos() as u64
}

impl Drawn {
    /// Band `i` (0: A..B, 1: B..C, 2: C..D): its prepaint span and its
    /// paint span (ns).
    pub(crate) fn band(&self, i: usize) -> (u64, u64) {
        let (a, b) = (self.marks[i], self.marks[i + 1]);
        (ns(b.0 - a.0), ns(b.1 - a.1))
    }

    /// The band `at` falls in, prepaint or paint (`(i, paint)`); `None`
    /// before mark A's prepaint (the root's layout and prepaint), between
    /// the bands' prepaint and paint, or after D.
    pub(crate) fn band_of(&self, at: Instant) -> Option<(usize, bool)> {
        (0..3).find_map(|i| {
            let (a, b) = (self.marks[i], self.marks[i + 1]);
            if a.0 <= at && at < b.0 {
                Some((i, false))
            } else if a.1 <= at && at < b.1 {
                Some((i, true))
            } else {
                None
            }
        })
    }

    /// The draw's whole time (ns).
    pub(crate) fn draw_ns(&self) -> u64 {
        ns(self.timing.draw_duration())
    }
}

/// A block's draws of one window ([`join`]), and how many notes were
/// other windows'.
#[derive(Debug)]
pub(crate) struct Joined {
    pub(crate) draws: Vec<Drawn>,
    pub(crate) others: usize,
}

/// Window `window`'s draws in a block (GPUI's records of them, `timings`,
/// in any order), each with its notes; `end`: the window's counts as the
/// block ended. Fails, saying why, if any note of the window falls in no
/// draw, a draw lacks its beginning or its app's element or has two, its
/// marks are not A to D prepainted then A to D painted, a count went back,
/// a draw's renders and its render notes disagree, or two page ports drew
/// in one draw.
pub(crate) fn join(window: WindowId, mut timings: Vec<FrameTiming>, notes: &[Entry], end: Counts) -> Result<Joined, String> {
    timings.sort_by_key(|t| t.draw_start);
    if let Some(t) = timings.iter().find(|t| t.window_id != window) {
        return Err(format!("a draw of window {:?} given as window {window:?}'s", t.window_id));
    }
    if timings.windows(2).any(|p| p[1].draw_start < p[0].draw_end) {
        return Err("two draws overlap".into());
    }
    let mut per: Vec<Vec<Entry>> = vec![Vec::new(); timings.len()];
    let mut others = 0;
    let t0 = timings.first().map(|t| t.draw_start);
    for e in notes {
        if e.window != window {
            others += 1;
            continue;
        }
        let i = timings.partition_point(|t| t.draw_start <= e.at);
        match i.checked_sub(1).filter(|&i| e.at <= timings[i].draw_end) {
            Some(i) => per[i].push(*e),
            None => {
                let rel = t0.map_or(0, |t0| if e.at >= t0 { ns(e.at - t0) as i64 } else { -(ns(t0 - e.at) as i64) });
                return Err(format!("{:?} at {rel} ns from the first draw is in no draw of the window ({} draws)", e.note, timings.len()));
            }
        }
    }
    let begins: Vec<Option<Counts>> = per
        .iter()
        .map(|es| {
            let mut b = es.iter().filter_map(|e| if let Note::Began(c) = e.note { Some(c) } else { None });
            match (b.next(), b.next()) {
                (Some(c), None) => Some(c),
                _ => None,
            }
        })
        .collect();
    if let Some(i) = begins.iter().position(Option::is_none) {
        let n = per[i].iter().filter(|e| matches!(e.note, Note::Began(_))).count();
        return Err(format!("draw {i} (of {}): {n} beginnings, not one", begins.len()));
    }
    let begins: Vec<Counts> = begins.into_iter().flatten().collect();
    let mut draws = Vec::with_capacity(timings.len());
    for (i, (timing, mut es)) in timings.into_iter().zip(per).enumerate() {
        let say = |what: String| format!("draw {i} (of {}): {what}", begins.len());
        let (from, to) = (begins[i], begins.get(i + 1).copied().unwrap_or(end));
        let did = from.to(to).ok_or_else(|| say(format!("a count went back: {from:?} to {to:?}")))?;
        es.sort_by_key(|e| e.at);
        let renders: Vec<(What, Instant)> =
            es.iter().filter_map(|e| if let Note::Rendered(w) = e.note { Some((w, e.at)) } else { None }).collect();
        for w in WHATS {
            let noted = renders.iter().filter(|r| r.0 == w).count() as u64;
            if noted != did.of(w) {
                return Err(say(format!("{w:?} rendered {} times by its count, {noted} by its notes", did.of(w))));
            }
        }
        let apps: Vec<(u64, u64)> =
            es.iter().filter_map(|e| if let Note::App { prepaint, paint } = e.note { Some((prepaint, paint)) } else { None }).collect();
        let [app] = apps[..] else { return Err(say(format!("{} app elements, not one", apps.len()))) };
        let marks: Vec<(u8, bool, Instant)> =
            es.iter().filter_map(|e| if let Note::Mark { n, paint } = e.note { Some((n, paint, e.at)) } else { None }).collect();
        let ok = marks.len() == 8 && marks.iter().enumerate().all(|(k, m)| m.0 as usize == k % 4 && m.1 == (k >= 4));
        if !ok {
            return Err(say(format!("marks {:?}, not A..D prepainted then painted", marks.iter().map(|m| (m.0, m.1)).collect::<Vec<_>>())));
        }
        let marks = [0, 1, 2, 3].map(|k| (marks[k].2, marks[k + 4].2));
        let ports: Vec<PortDraw> = es.iter().filter_map(|e| if let Note::Port(p) = e.note { Some(p) } else { None }).collect();
        if ports.len() > 1 {
            return Err(say(format!("{} page ports drew, not one at most", ports.len())));
        }
        draws.push(Drawn { timing, did, marks, app, renders, port: ports.first().copied() });
    }
    Ok(Joined { draws, others })
}
