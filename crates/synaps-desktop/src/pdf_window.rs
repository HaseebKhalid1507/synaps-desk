//! A window's PDF viewers (`p3b-source.md` §5–§6; P3b-1c): each file tab
//! showing a valid wire PDF has a view of its source, and every view's
//! demand goes through the window's one table ([`Jobs`]) to its one
//! [`Service`], started with the first. A source's control is its
//! ledger's: its one `Reach`, made with its first job
//! ([`SourceStore::pdf_job`]), its Close posted when its last view
//! closes, its Gone as the ledger lets it go. A view opens its document,
//! and (P3b-1c-2) its pages are drawn from its rasters.
//!
//! - **Drawn**: its tab's view is made (only then), and while its tab is
//!   on screen its Open is sent, as the table has room; one at a time,
//!   never again once answered.
//! - **Hidden** isn't closed: its view is bumped, so what it asked for and
//!   hasn't had is superseded (answered unrun), and asked again when it's
//!   shown.
//! - **Closed** (its tab gone, or showing another source): its view goes,
//!   and with a source's last view, its Close.
//! - **Answers** wake the window ([`Service::answered`]): each view's is
//!   taken, or discarded if it moved on, its slot back. A wake also draws
//!   it again when a slot came back with no answer kept (its view hidden
//!   or closed) while a view on screen waits for room (R222-01).
//! - **Pages** (P3b-1c-2): an answered document's sizes are its page
//!   column, made off the UI thread ([`land`]); where it rests is its
//!   [`Place`]. Each frame that draws it says which rasters it wants
//!   ([`Pdfs::want`]: [`Column::rasters`]' plan, within its share of
//!   [`crate::images::VIEWER_BYTES`]); while its zoom settles it asks for
//!   none (R228-03). Each is sent through the same table once, and made
//!   BGRA off the UI thread as it lands. A page the plan asks for at
//!   another scale keeps its old raster, drawn stretched, till the new one
//!   lands, as far as its share lets it: what a view has paid for (held,
//!   landing, sent, superseded till answered) never passes it, and each
//!   raster is paid in the window's viewers' budget from its send till it
//!   leaves the atlas (R228-01). A render in flight that the plan doesn't
//!   ask for as sent is superseded, alone (R228-02), and a render that
//!   failed isn't asked for again as such. Hidden or closed, a view's
//!   rasters go ([`Pdfs::take_gone`]: out of the atlas); only viewers on
//!   screen have a share.
//! - **States** (P3b-1c-3): a document that draws no pages has its card's
//!   state ([`Pdfs::card`]: opening, failed, its renderer not started, its
//!   pages refused); a page broken says why ([`Pdfs::broke`]), whether or
//!   not it still holds an older raster. What it can't show (§4.4): its
//!   document's own flags ([`Pdfs::notes`]); a page's, its raster's, with
//!   the document-wide ones any raster of it has said ([`Pdfs::page_notes`]:
//!   bits 0–5 stay set for the document once seen, the others are the
//!   page's raster's and go with it). **Retry** ([`Pdfs::retry`]) is an explicit
//!   action, never a repaint (DESIGN §7.5 9): its live source's failure
//!   records dropped by its `Reach`, its document's failure and broken
//!   pages forgotten, a renderer that couldn't start tried again.

use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::RenderImage;

use crate::pdf_host::{self, Budget, Charge, DocInfo, PdfError, Raster, Reaper, Service};
use crate::pdf_jobs::{Answer, Got, Jobs, PDF_JOBS_MAX, View};
use crate::pdf_proto as proto;
use crate::pdf_view::{Ask, Column, Spot};
use crate::viewcache::FileJob;
use crate::wirefiles::{SourceId, SourceStore};
use crate::work::{Reserve, Work};

/// A helper idle this long is retired, even with a PDF on screen.
pub(crate) const PDF_IDLE: Duration = Duration::from_secs(20);

/// How a window starts its service: the app's window the real helper
/// ([`own_service`], given by `main`), a test's its own; every other
/// window none ([`no_helper`]).
type Start = Box<dyn Fn(Reserve) -> io::Result<Service>>;

/// A tab's viewer: its view of one source, its document's answer, and
/// its pages.
struct Viewer {
    source: SourceId,
    view: View,
    shown: bool,
    open: Option<Answer<DocInfo>>,
    doc: Option<Result<DocInfo, PdfError>>,
    /// Its page column, once made (off the UI thread).
    column: Option<Arc<Column>>,
    /// Where it rests, from the first frame that drew its column.
    place: Option<Place>,
    /// The last frame's rasters wanted, and the share they kept to.
    plan: Vec<Ask>,
    share: u64,
    /// Renders sent, by page, as asked for: each its own view, so one the
    /// plan no longer asks for is superseded alone (R228-02).
    renders: HashMap<usize, (Ask, View, Answer<Raster>)>,
    /// Renders superseded, till they're answered (unrun, or run if they
    /// were running): what paid for them is let go of only then.
    superseded: Vec<(Ask, Answer<Raster>)>,
    /// Rasters answered and being made BGRA ([`land`]).
    landing: Vec<Ask>,
    /// Rasters held, by page.
    rasters: HashMap<usize, Held>,
    /// Pages whose render failed as asked: not asked for so again
    /// (till a Retry), and why.
    broken: HashMap<usize, (Ask, Broke)>,
    /// The document-wide flags (§4.4 bits 0–5: a font is resolved once
    /// per document) any raster of it has said: kept for the document.
    fonts: u32,
    /// Its document's sizes made no column.
    refused: bool,
}

/// The page flags that stay set for the document once seen (§4.4: bits
/// 0–5, its fonts'); the others are the page's.
const DOC_WIDE: u32 =
    proto::P_CJK_JAPAN1 | proto::P_CJK_GB1 | proto::P_CJK_CNS1 | proto::P_CJK_KOREA1 | proto::P_CID_UNRESOLVED | proto::P_FONT_FAILED;

/// Why a page is broken: its render failed, or rendering is paused after
/// repeated failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Broke {
    Failed,
    Paused,
}

/// Why a PDF's tab draws no pages ([`Pdfs::card`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Card {
    /// Its document asked for, not yet answered and laid out.
    Opening,
    /// Its Open failed.
    Failed(PdfError),
    /// The window's renderer couldn't start.
    NoStart,
    /// Its document's sizes made no column.
    Refused,
}

/// What's let go of: an image, to leave the atlas, and what paid for it,
/// let go of with it (R228-01).
pub(crate) type Gone = (Arc<RenderImage>, Option<Charge>);

impl Viewer {
    fn new(source: SourceId, view: View) -> Self {
        Viewer {
            source,
            view,
            shown: false,
            open: None,
            doc: None,
            column: None,
            place: None,
            plan: Vec::new(),
            share: 0,
            renders: HashMap::new(),
            superseded: Vec::new(),
            landing: Vec::new(),
            rasters: HashMap::new(),
            broken: HashMap::new(),
            fonts: 0,
            refused: false,
        }
    }

    /// `ask` is neither held, sent, landing nor broken as asked.
    fn lacks(&self, ask: &Ask) -> bool {
        let p = ask.page;
        self.rasters.get(&p).map(|h| &h.ask) != Some(ask)
            && self.renders.get(&p).map(|r| &r.0) != Some(ask)
            && !self.landing.contains(ask)
            && self.broken.get(&p).map(|b| &b.0) != Some(ask)
    }

    /// What it has paid for, as asked: its rasters held, landing, sent
    /// and superseded till answered (R228-01: old and new together, from
    /// the send until let go of).
    fn spent(&self) -> u64 {
        let held = self.rasters.values().map(|h| h.ask.bytes());
        let sent = self.renders.values().map(|r| r.0.bytes());
        let superseded = self.superseded.iter().map(|r| r.0.bytes());
        held.chain(sent).chain(superseded).chain(self.landing.iter().map(Ask::bytes)).sum()
    }

    /// Off screen: what it asked for and hasn't had, and every raster it
    /// holds, let go of (its column and place kept).
    fn let_go(&mut self, gone: &mut Vec<Gone>) {
        for (_, (_, sent, _)) in self.renders.drain() {
            sent.close();
        }
        self.superseded.clear();
        self.landing.clear();
        self.plan.clear();
        self.broken.clear();
        gone.extend(self.rasters.drain().map(|(_, h)| (h.image, Some(h.paid))));
    }

    /// What it holds past its plan goes; then, while what it has paid for
    /// and `need` more pass its share, the rasters held at a scale its plan
    /// no longer asks for, first pages first, if letting them go makes the
    /// room (else they're kept, drawn stretched, while it waits: the plan's
    /// own fit its share, [`Column::rasters`]). Whether `need` has room.
    fn room(&mut self, need: u64, gone: &mut Vec<Gone>) -> bool {
        let plan: HashMap<usize, Ask> = self.plan.iter().map(|a| (a.page, *a)).collect();
        let mut pages: Vec<usize> = self.rasters.keys().copied().collect();
        pages.sort_unstable();
        for &p in &pages {
            if !plan.contains_key(&p) {
                gone.extend(self.rasters.remove(&p).map(|h| (h.image, Some(h.paid))));
            }
        }
        let stale: u64 = self.rasters.iter().filter(|(p, h)| plan.get(p) != Some(&h.ask)).map(|(_, h)| h.ask.bytes()).sum();
        if self.spent() + need > self.share + stale {
            return false;
        }
        for p in pages {
            if self.spent() + need <= self.share {
                break;
            }
            let stale = self.rasters.get(&p).is_some_and(|h| plan.get(&p) != Some(&h.ask));
            if stale && let Some(h) = self.rasters.remove(&p) {
                gone.push((h.image, Some(h.paid)));
            }
        }
        self.spent() + need <= self.share
    }
}

/// A page's raster, held to be drawn: as it was asked for, its image
/// (BGRA, as GPUI draws it), and what paid for it on its window's viewers'
/// budget ([`crate::images::VIEWER_BYTES`]), reserved as it was sent, let
/// go of with its image (R228-01).
pub(crate) struct Held {
    pub(crate) ask: Ask,
    pub(crate) image: Arc<RenderImage>,
    paid: Charge,
    /// What it couldn't show, as its Pixels said (§4.4).
    flags: u32,
}

/// Where a viewer with a column rests, as its last frame drew it: its
/// column, its spot, its viewport (logical px), and a pinch under way (the
/// scale it began at, and the gesture's own since).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) column: Arc<Column>,
    pub(crate) spot: Spot,
    pub(crate) port: (f32, f32),
    pub(crate) pinch: Option<(f32, f32)>,
    /// Its scale moved and hasn't settled ([`crate::zoom::SETTLE`]): its
    /// rasters drawn as they are, stretched, nothing new asked for till it
    /// has (R228-03: one plan a zoom, not one a frame).
    pub(crate) settling: bool,
}

/// What a view's answers need done off the UI thread ([`land`]).
pub(crate) enum Landing {
    /// Its document's sizes: its column.
    Doc { tab: u64, view: u64, sizes: Vec<(f32, f32)> },
    /// A page's raster: its image.
    Page { tab: u64, view: u64, ask: Ask, raster: Raster },
}

/// A [`Landing`] done: a column (`None`: sizes it refuses), an image
/// (`None`: its pixels aren't its size).
pub(crate) enum Landed {
    Doc { tab: u64, view: u64, column: Option<Column> },
    Page { tab: u64, view: u64, ask: Ask, flags: u32, image: Option<(Arc<RenderImage>, Charge)> },
}

/// A landing's work, off the UI thread: a column made (O(pages)), or a
/// raster's RGBA made BGRA in place, as GPUI draws it (O(pixels)).
pub(crate) fn land(l: Landing) -> Landed {
    match l {
        Landing::Doc { tab, view, sizes } => Landed::Doc { tab, view, column: Column::new(&sizes) },
        Landing::Page { tab, view, ask, raster } => {
            let Raster { w, h, flags, mut rgba, charge } = raster;
            for px in rgba.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let image = image::RgbaImage::from_raw(u32::from(w), u32::from(h), rgba)
                .map(|b| (Arc::new(RenderImage::new(vec![image::Frame::new(b)])), charge));
            Landed::Page { tab, view, ask, flags, image }
        }
    }
}

/// A window's viewers, its table and its service.
pub(crate) struct Pdfs {
    svc: Option<Service>,
    /// Its service couldn't start: nothing is asked for in this window.
    failed: Option<String>,
    jobs: Jobs,
    viewers: HashMap<u64, Viewer>,
    /// Each source's views: its Close goes with its last.
    views: HashMap<SourceId, usize>,
    /// The service's answers' wake, until the window listens.
    answered: Option<async_channel::Receiver<()>>,
    start: Start,
    /// Answers taken that need work off the UI thread ([`land`]).
    landing: Vec<Landing>,
    /// Rasters let go of, to leave the atlas, and what paid for them.
    gone: Vec<Gone>,
    /// Tests: renders sent.
    #[cfg(test)]
    asked: u64,
}

/// A window that starts no helper: one `main` didn't give the real one
/// (the stills', the tests' unless they give their own).
impl Default for Pdfs {
    fn default() -> Self {
        Pdfs::with_start(no_helper)
    }
}

impl Pdfs {
    /// A window's, its service started by `start` with its first view's
    /// first Open.
    pub(crate) fn with_start(start: impl Fn(Reserve) -> io::Result<Service> + 'static) -> Self {
        Pdfs {
            svc: None,
            failed: None,
            jobs: Jobs::default(),
            viewers: HashMap::new(),
            views: HashMap::new(),
            answered: None,
            start: Box::new(start),
            landing: Vec::new(),
            gone: Vec::new(),
            #[cfg(test)]
            asked: 0,
        }
    }

    /// The window's file tabs holding a valid PDF
    /// ([`crate::openfiles::OpenFiles::pdf_tabs`]): views of tabs gone or
    /// now of another source close, a source's Close with its last; hidden
    /// ones are bumped; shown ones, each its `share` of the viewers' bytes
    /// now, let go of what it takes to be within it before any is drawn
    /// (R228-01), and ask for what they lack. A view is made only by its
    /// tab's drawing ([`Pdfs::show`]).
    pub(crate) fn frame(&mut self, tabs: &[(u64, SourceId, bool)], share: u64, store: &mut SourceStore, work: &Work<FileJob>) {
        let live: HashMap<u64, SourceId> = tabs.iter().map(|&(t, s, _)| (t, s)).collect();
        let mut closed = Vec::new();
        let gone = &mut self.gone;
        self.viewers.retain(|t, v| {
            let keep = live.get(t) == Some(&v.source);
            if !keep {
                closed.push(v.source);
                v.let_go(gone);
            }
            keep
        });
        for s in closed {
            self.closed(s, store);
        }
        for &(tab, _, shown) in tabs {
            let Some(v) = self.viewers.get_mut(&tab) else { continue };
            if shown {
                v.shown = true;
                v.share = share;
                v.room(0, &mut self.gone);
                self.ask(tab, store, work);
            } else if v.shown {
                v.shown = false;
                v.view.bump();
                v.open = None;
                v.let_go(&mut self.gone);
            }
        }
    }

    /// Tab `tab` drawn, showing `source`: its viewer, made if new (one of
    /// another source closed), asks for what it lacks.
    pub(crate) fn show(&mut self, tab: u64, source: SourceId, store: &mut SourceStore, work: &Work<FileJob>) {
        if self.viewers.get(&tab).is_some_and(|v| v.source != source)
            && let Some(mut v) = self.viewers.remove(&tab)
        {
            v.let_go(&mut self.gone);
            self.closed(v.source, store);
        }
        let Pdfs { jobs, viewers, views, .. } = self;
        let v = viewers.entry(tab).or_insert_with(|| {
            *views.entry(source).or_default() += 1;
            Viewer::new(source, jobs.view())
        });
        v.shown = true;
        self.ask(tab, store, work);
    }

    /// Tab `tab`'s view, on screen, sends its Open if it has none answered
    /// or asked for and the table has room (the service started with the
    /// first); else its demand waits.
    fn ask(&mut self, tab: u64, store: &mut SourceStore, work: &Work<FileJob>) {
        let Pdfs { svc, failed, jobs, viewers, answered, start, .. } = self;
        let Some(v) = viewers.get_mut(&tab) else { return };
        if v.doc.is_some() || v.open.is_some() || jobs.outstanding() >= PDF_JOBS_MAX || failed.is_some() {
            return;
        }
        if svc.is_none() {
            match start(work.handle()) {
                Ok(s) => {
                    *answered = Some(s.answered());
                    *svc = Some(s);
                }
                Err(e) => {
                    *failed = Some(e.to_string());
                    return;
                }
            }
        }
        let svc = svc.as_ref().expect("started");
        let Some((d, reach)) = store.pdf_job(v.source, svc) else { return };
        v.open = jobs.open(svc, &v.view, reach, d).ok();
    }

    /// A view of source `s` closed: its Close, if that was its last.
    fn closed(&mut self, s: SourceId, store: &mut SourceStore) {
        let Some(n) = self.views.get_mut(&s) else { return };
        *n -= 1;
        if *n > 0 {
            return;
        }
        self.views.remove(&s);
        if let Some(r) = store.reach(s) {
            r.close();
        }
    }

    /// The service's answers' wake, once: the window listens to it.
    pub(crate) fn take_answered(&mut self) -> Option<async_channel::Receiver<()>> {
        self.answered.take()
    }

    /// Takes every answer in: each view's, or discarded; a document's
    /// sizes and a page's raster to land ([`Pdfs::take_landing`]), a
    /// failed render's page broken as asked. `true`: the window draws
    /// again, as one was (a slot back, a document answered), or a view on
    /// screen waits and the table has room for it (a slot back from a job
    /// whose view went, R222-01).
    pub(crate) fn answers(&mut self) -> bool {
        let mut any = false;
        let Pdfs { viewers, landing, .. } = self;
        for (&tab, v) in viewers.iter_mut() {
            if let Some(a) = v.open.take() {
                match a.take() {
                    Got::Ready(r) => {
                        if let Ok(d) = &r {
                            landing.push(Landing::Doc { tab, view: v.view.id(), sizes: d.sizes.clone() });
                        }
                        v.doc = Some(r);
                        any = true;
                    }
                    Got::Discarded => any = true,
                    Got::Waiting(a) => v.open = Some(a),
                }
            }
            // The superseded, answered (unrun, or run and discarded): what
            // paid for them is let go of.
            for (ask, a) in std::mem::take(&mut v.superseded) {
                match a.take() {
                    Got::Waiting(a) => v.superseded.push((ask, a)),
                    _ => any = true,
                }
            }
            for (page, (ask, sent, a)) in std::mem::take(&mut v.renders) {
                match a.take() {
                    Got::Ready(Ok(raster)) => {
                        v.landing.push(ask);
                        landing.push(Landing::Page { tab, view: v.view.id(), ask, raster });
                        any = true;
                    }
                    Got::Ready(Err(e)) => {
                        v.broken.insert(page, (ask, if e == PdfError::Paused { Broke::Paused } else { Broke::Failed }));
                        any = true;
                    }
                    Got::Discarded => any = true,
                    Got::Waiting(a) => {
                        v.renders.insert(page, (ask, sent, a));
                    }
                }
            }
        }
        any || self.waiting()
    }

    /// A view on screen lacks its document with nothing asked for, or a
    /// raster its last frame wanted (the table had no room), and the table
    /// has room now (its service not failed).
    pub(crate) fn waiting(&self) -> bool {
        self.failed.is_none()
            && self.jobs.outstanding() < PDF_JOBS_MAX
            && self.viewers.values().any(|v| v.shown && ((v.doc.is_none() && v.open.is_none()) || v.plan.iter().any(|a| v.lacks(a))))
    }

    /// What answers took that needs work off the UI thread ([`land`]).
    pub(crate) fn take_landing(&mut self) -> Vec<Landing> {
        std::mem::take(&mut self.landing)
    }

    /// A landing done: a view's column kept (`true`: drawn again), or a
    /// page's raster held, if its view still wants it as asked (else
    /// dropped), what it held for that page let go of, and the view
    /// trimmed to its share; one that couldn't be made is broken.
    pub(crate) fn landed(&mut self, l: Landed) -> bool {
        match l {
            Landed::Doc { tab, view, column } => {
                let Some(v) = self.viewers.get_mut(&tab).filter(|v| v.view.id() == view) else { return false };
                v.refused = column.is_none();
                v.column = column.map(Arc::new);
                true
            }
            Landed::Page { tab, view, ask, flags, image } => {
                let Some(v) = self.viewers.get_mut(&tab).filter(|v| v.view.id() == view) else { return false };
                if let Some(k) = v.landing.iter().position(|a| *a == ask) {
                    v.landing.swap_remove(k);
                }
                if !v.plan.contains(&ask) {
                    return false;
                }
                match image {
                    Some((image, charge)) => {
                        let old = v.rasters.insert(ask.page, Held { ask, image, paid: charge, flags });
                        self.gone.extend(old.map(|h| (h.image, Some(h.paid))));
                        v.fonts |= flags & DOC_WIDE;
                        v.room(0, &mut self.gone);
                    }
                    None => {
                        v.broken.insert(ask.page, (ask, Broke::Failed));
                    }
                }
                true
            }
        }
    }

    /// Tab `tab` drawn, wanting rasters `plan` (at most `share` bytes
    /// together; [`Column::rasters`]), each paid from `paid` (its window's
    /// viewers' budget, [`crate::images::VIEWER_BYTES`]): the plan kept;
    /// each render in flight that it doesn't ask for superseded, alone
    /// (R228-02: its view closed, so it's answered unrun if it hasn't
    /// run, and those it still asks for keep their places); what it holds
    /// past its plan let go of; pages broken as it no longer asks
    /// forgotten; then each raster it asks for that it lacks sent, in its
    /// order, while there's room: in its share, what it has paid for and
    /// this together, old rasters let go of as it takes (R228-01); in the
    /// budget; and in the table. The rest wait.
    pub(crate) fn want(&mut self, tab: u64, plan: Vec<Ask>, share: u64, store: &mut SourceStore, paid: &Arc<Budget>) {
        let Pdfs { svc, jobs, viewers, gone, .. } = self;
        let (Some(svc), Some(v)) = (svc.as_ref(), viewers.get_mut(&tab)) else { return };
        let (keep, gone_by): (HashMap<_, _>, HashMap<_, _>) =
            std::mem::take(&mut v.renders).into_iter().partition(|(_, r)| plan.contains(&r.0));
        v.renders = keep;
        v.superseded.extend(gone_by.into_values().map(|(ask, sent, a)| {
            sent.close();
            (ask, a)
        }));
        v.plan = plan;
        v.share = share;
        v.room(0, gone);
        v.broken.retain(|_, (a, _)| v.plan.contains(a));
        let lacking: Vec<Ask> = v.plan.iter().filter(|a| v.lacks(a)).copied().collect();
        for ask in &lacking {
            if !v.room(ask.bytes(), gone) {
                break;
            }
            let Some(charge) = paid.take(ask.bytes()) else { break };
            let Some((d, reach)) = store.pdf_job(v.source, svc) else { break };
            let sent = jobs.view();
            let Ok(a) = jobs.render(svc, &sent, reach, d, ask.page as u32, ask.scale, ask.box_w, ask.box_h, charge) else { break };
            v.renders.insert(ask.page, (*ask, sent, a));
            #[cfg(test)]
            {
                self.asked += 1;
            }
        }
    }

    /// Tab `tab`'s place in viewport `port` (logical px), its column made:
    /// where it rests (opened at Fit, its top at the viewport's top, the
    /// first time).
    pub(crate) fn place(&mut self, tab: u64, port: (f32, f32)) -> Option<Place> {
        let v = self.viewers.get_mut(&tab)?;
        let column = v.column.clone()?;
        let pl = v.place.get_or_insert_with(|| Place { spot: column.opened(port), column, port, pinch: None, settling: false });
        pl.port = port;
        Some(pl.clone())
    }

    /// Every view's zoom has settled ([`crate::app::AppView::zoom_settled`]):
    /// each asks for its scale's rasters as it's drawn.
    pub(crate) fn settled(&mut self) {
        for pl in self.viewers.values_mut().filter_map(|v| v.place.as_mut()) {
            pl.settling = false;
        }
    }

    /// Tab `tab`'s place, to move it (input).
    pub(crate) fn place_mut(&mut self, tab: u64) -> Option<&mut Place> {
        self.viewers.get_mut(&tab)?.place.as_mut()
    }

    /// Tab `tab`'s page `page`'s raster, held.
    pub(crate) fn raster(&self, tab: u64, page: usize) -> Option<&Held> {
        self.viewers.get(&tab)?.rasters.get(&page)
    }

    /// Rasters let go of since the last take: out of the atlas.
    pub(crate) fn take_gone(&mut self) -> Vec<Gone> {
        std::mem::take(&mut self.gone)
    }

    /// Tab `tab`'s document, as answered (its pages: what the next slice
    /// draws).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn doc(&self, tab: u64) -> Option<&Result<DocInfo, PdfError>> {
        self.viewers.get(&tab)?.doc.as_ref()
    }

    /// Why tab `tab`'s PDF draws no pages (`None`: it has its column, or
    /// no view).
    pub(crate) fn card(&self, tab: u64) -> Option<Card> {
        let v = self.viewers.get(&tab).filter(|v| v.column.is_none())?;
        Some(match &v.doc {
            Some(Err(e)) => Card::Failed(e.clone()),
            Some(Ok(_)) if v.refused => Card::Refused,
            None if self.failed.is_some() => Card::NoStart,
            _ => Card::Opening,
        })
    }

    /// Why page `page` of tab `tab`'s PDF is broken (`None`: it isn't).
    pub(crate) fn broke(&self, tab: u64, page: usize) -> Option<Broke> {
        Some(self.viewers.get(&tab)?.broken.get(&page)?.1)
    }

    /// Tab `tab`'s document's own flags (its Doc reply's: XFA,
    /// `NeedAppearances`), once it's answered: what to say it can't show.
    pub(crate) fn notes(&self, tab: u64) -> Option<u32> {
        Some(self.viewers.get(&tab)?.doc.as_ref()?.as_ref().ok()?.flags)
    }

    /// What page `page` of tab `tab`'s PDF can't show (§4.4): the flags of
    /// the raster it holds, with the document-wide ones (bits 0–5) any
    /// raster of it has said. A page's own go with its raster, replaced
    /// with it; 0 while it holds none.
    pub(crate) fn page_notes(&self, tab: u64, page: usize) -> u32 {
        if cfg!(test) {
            return 0; // RED
        }
        let Some(v) = self.viewers.get(&tab) else { return 0 };
        v.rasters.get(&page).map_or(0, |h| h.flags | v.fonts)
    }

    /// Tab `tab`'s Retry, an explicit action (never a repaint, DESIGN §7.5
    /// 9): its source's failure records dropped in the service, if it was
    /// reached ([`crate::pdf_host::Reach::retry`]: a live source's only);
    /// its document's failure and its broken pages forgotten; a renderer
    /// that couldn't start tried again. Each is asked for again as it's
    /// drawn, the Retry applied before.
    pub(crate) fn retry(&mut self, tab: u64, store: &mut SourceStore) {
        self.failed = None;
        let Some(v) = self.viewers.get_mut(&tab) else { return };
        if let Some(r) = store.reach(v.source) {
            r.retry();
        }
        if v.doc.as_ref().is_some_and(Result::is_err) {
            v.doc = None;
        }
        v.broken.clear();
    }

    /// Tests: its service, if started; the jobs outstanding; its views.
    #[cfg(test)]
    pub(crate) fn service(&self) -> Option<&Service> {
        self.svc.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn outstanding(&self) -> usize {
        self.jobs.outstanding()
    }

    #[cfg(test)]
    pub(crate) fn views(&self) -> usize {
        self.viewers.len()
    }

    /// Tests: the sources with a view.
    #[cfg(test)]
    pub(crate) fn viewed(&self) -> usize {
        self.views.len()
    }

    /// Tests: views on screen with no answer yet.
    #[cfg(test)]
    pub(crate) fn unanswered(&self) -> usize {
        self.viewers.values().filter(|v| v.shown && v.doc.is_none()).count()
    }

    /// Tests: the rasters a view holds (as asked, by page), its renders
    /// in flight, its pages broken, its share; rasters gone, not yet taken.
    #[cfg(test)]
    pub(crate) fn held(&self, tab: u64) -> Vec<Ask> {
        let mut h: Vec<Ask> = self.viewers.get(&tab).map_or(Vec::new(), |v| v.rasters.values().map(|h| h.ask).collect());
        h.sort_by_key(|a| a.page);
        h
    }

    #[cfg(test)]
    pub(crate) fn sent(&self, tab: u64) -> usize {
        self.viewers.get(&tab).map_or(0, |v| v.renders.len())
    }

    #[cfg(test)]
    pub(crate) fn landing(&self, tab: u64) -> usize {
        self.viewers.get(&tab).map_or(0, |v| v.landing.len())
    }

    #[cfg(test)]
    pub(crate) fn broken(&self, tab: u64) -> usize {
        self.viewers.get(&tab).map_or(0, |v| v.broken.len())
    }

    #[cfg(test)]
    pub(crate) fn share(&self, tab: u64) -> u64 {
        self.viewers.get(&tab).map_or(0, |v| v.share)
    }

    #[cfg(test)]
    pub(crate) fn gone_len(&self) -> usize {
        self.gone.len()
    }

    /// Tests: what tab `tab`'s view has paid for ([`Viewer::spent`]), and
    /// its renders superseded and not yet answered.
    #[cfg(test)]
    pub(crate) fn spent(&self, tab: u64) -> (u64, usize) {
        self.viewers.get(&tab).map_or((0, 0), |v| (v.spent(), v.superseded.len()))
    }

    /// Tests: renders sent, by every view.
    #[cfg(test)]
    pub(crate) fn asked(&self) -> u64 {
        self.asked
    }

    /// Tests: what its rasters let go of, not yet out of the atlas, still
    /// hold of the viewers' bytes.
    #[cfg(test)]
    pub(crate) fn gone_bytes(&self) -> u64 {
        self.gone.iter().filter_map(|g| g.1.as_ref()).map(Charge::bytes).sum()
    }

    /// Tests: a view's id and seq (`None`: none).
    #[cfg(test)]
    pub(crate) fn view(&self, tab: u64) -> Option<(u64, u64)> {
        self.viewers.get(&tab).map(|v| (v.view.id(), v.view.seq()))
    }
}

/// A window's service, given no helper: none (its PDFs read as failed).
fn no_helper(_: Reserve) -> io::Result<Service> {
    Err(io::Error::other("this window starts no PDF helper"))
}

/// A window's own service: the desk re-executed as its helper, under the
/// app's budgets. The app's window's (`main`).
pub(crate) fn own_service(reserve: Reserve) -> io::Result<Service> {
    // Every raster it renders is paid from its window's viewers' budget,
    // reserved as it's sent ([`Pdfs::want`]); the service's own has none
    // (R228-01: the P3a stand-in isn't the app's).
    let (helpers, _) = pdf_host::budgets();
    Service::start_with(pdf_host::Config::linux(), PDF_IDLE, Reaper::global(), helpers, Budget::new(0), reserve)
}

#[cfg(test)]
#[path = "pdf_window_tests.rs"]
mod tests;
