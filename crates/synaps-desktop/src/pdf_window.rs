//! A window's PDF viewers (`p3b-source.md` §5–§6; P3b-1c): each file tab
//! showing a valid wire PDF has a view of its source, and every view's
//! demand goes through the window's one table ([`Jobs`]) to its one
//! [`Service`], started with the first. A source's control is its
//! ledger's: its one `Reach`, made with its first job
//! ([`SourceStore::pdf_job`]), its Close posted when its last view
//! closes, its Gone as the ledger lets it go. No GPUI. Here a view opens
//! its document and keeps its answer; drawing its pages is the next
//! slice's.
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

use std::collections::HashMap;
use std::io;
use std::time::Duration;

use crate::pdf_host::{self, DocInfo, PdfError, Reaper, Service};
use crate::pdf_jobs::{Answer, Got, Jobs, PDF_JOBS_MAX, View};
use crate::viewcache::FileJob;
use crate::wirefiles::{SourceId, SourceStore};
use crate::work::{Reserve, Work};

/// A helper idle this long is retired, even with a PDF on screen.
pub(crate) const PDF_IDLE: Duration = Duration::from_secs(20);

/// How a window starts its service: the app's window the real helper
/// ([`own_service`], given by `main`), a test's its own; every other
/// window none ([`no_helper`]).
type Start = Box<dyn Fn(Reserve) -> io::Result<Service>>;

/// A tab's viewer: its view of one source, and its document's answer.
struct Viewer {
    source: SourceId,
    view: View,
    shown: bool,
    open: Option<Answer<DocInfo>>,
    doc: Option<Result<DocInfo, PdfError>>,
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
        }
    }

    /// The window's file tabs holding a valid PDF
    /// ([`crate::openfiles::OpenFiles::pdf_tabs`]): views of tabs gone or
    /// now of another source close, a source's Close with its last; hidden
    /// ones are bumped; shown ones ask for what they lack. A view is made
    /// only by its tab's drawing ([`Pdfs::show`]).
    pub(crate) fn frame(&mut self, tabs: &[(u64, SourceId, bool)], store: &mut SourceStore, work: &Work<FileJob>) {
        let live: HashMap<u64, SourceId> = tabs.iter().map(|&(t, s, _)| (t, s)).collect();
        let mut closed = Vec::new();
        self.viewers.retain(|t, v| {
            let keep = live.get(t) == Some(&v.source);
            if !keep {
                closed.push(v.source);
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
                self.ask(tab, store, work);
            } else if v.shown {
                v.shown = false;
                v.view.bump();
                v.open = None;
            }
        }
    }

    /// Tab `tab` drawn, showing `source`: its viewer, made if new (one of
    /// another source closed), asks for what it lacks.
    pub(crate) fn show(&mut self, tab: u64, source: SourceId, store: &mut SourceStore, work: &Work<FileJob>) {
        if let Some(old) = self.viewers.get(&tab).map(|v| v.source).filter(|&s| s != source) {
            self.viewers.remove(&tab);
            self.closed(old, store);
        }
        let Pdfs { jobs, viewers, views, .. } = self;
        let v = viewers.entry(tab).or_insert_with(|| {
            *views.entry(source).or_default() += 1;
            Viewer { source, view: jobs.view(), shown: false, open: None, doc: None }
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

    /// Takes every answer in: each view's, or discarded. `true`: the
    /// window draws again, as one was (a slot back, a document answered),
    /// or a view on screen waits and the table has room for it (a slot
    /// back from a job whose view went, R222-01).
    pub(crate) fn answers(&mut self) -> bool {
        let mut any = false;
        for v in self.viewers.values_mut() {
            let Some(a) = v.open.take() else { continue };
            match a.take() {
                Got::Ready(r) => {
                    v.doc = Some(r);
                    any = true;
                }
                Got::Discarded => any = true,
                Got::Waiting(a) => v.open = Some(a),
            }
        }
        any || self.waiting()
    }

    /// A view on screen lacks its document with nothing asked for (the
    /// table had no room), and the table has room now (its service not
    /// failed).
    fn waiting(&self) -> bool {
        self.failed.is_none()
            && self.jobs.outstanding() < PDF_JOBS_MAX
            && self.viewers.values().any(|v| v.shown && v.doc.is_none() && v.open.is_none())
    }

    /// Tab `tab`'s document, as answered (its pages: what the next slice
    /// draws).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn doc(&self, tab: u64) -> Option<&Result<DocInfo, PdfError>> {
        self.viewers.get(&tab)?.doc.as_ref()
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
    let (helpers, rasters) = pdf_host::budgets();
    Service::start_with(pdf_host::Config::linux(), PDF_IDLE, Reaper::global(), helpers, rasters, reserve)
}

#[cfg(test)]
#[path = "pdf_window_tests.rs"]
mod tests;
