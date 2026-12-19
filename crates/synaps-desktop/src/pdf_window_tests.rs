//! A window's PDF viewers across its ledger's real lifecycle
//! (`p3b-source.md` §5–§6; Shady #215's P3b-1c gate): a source's tabs,
//! its one `Reach`, its Close with its last view, its Gone as the ledger
//! lets it go on each path, the window's one table, and the mailbox's
//! 16,432 / 32,864 bound with no resurrection, against fake helpers.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use synaps_client::history::HistoryUpdate;
use synaps_client::transcript::docs::{self, DocKey};

use super::*;
use crate::openfiles::OpenFiles;
use crate::pdf_host::{Budget, Job, Raster, Retire, Status};
use crate::pdf_test_roles::config;
use crate::pdf_view::{Ask, Column, Spot};
use crate::tabs::{FileMode, FileTab, Target};
use crate::wirefiles::{FILE_PAYLOAD_MAX, FILE_SOURCE_BYTES, PDF_ENTRY_COST, PDF_SOURCE_BYTES, PdfState};

/// The bound's terms (§6): sources alive at most, and jobs outstanding.
const L: usize = PDF_SOURCE_BYTES / PDF_ENTRY_COST;
const J: usize = PDF_JOBS_MAX;

/// A window's service, a fake helper (`role`'s), as the app's: its
/// rasters paid from the window's viewers' budget, its own none.
fn start(role: &'static str) -> Pdfs {
    Pdfs::with_start(move |work| {
        Service::start_with(
            config(role),
            Duration::from_secs(60),
            Reaper::new(Duration::from_secs(2)),
            Budget::new(1 << 40),
            Budget::new(0),
            work,
        )
    })
}

/// A PDF's base64: `n` bytes (at least its magic), `seed` its filler.
fn pdf(n: usize, seed: u32) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b = b"%PDF-1.7\n".to_vec();
    let mut x = seed.wrapping_mul(0x9e37_79b9) | 1;
    while b.len() < n {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        b.push(x as u8);
    }
    let mut out = String::new();
    for c in b.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
        }
    }
    out.shrink_to_fit();
    out
}

/// The least PDF: `%PDF-1`, its base64 held by exactly its length.
fn tiny() -> String {
    let mut s = String::with_capacity(8);
    s.push_str("JVBERi0x");
    s
}

/// A PDF of `cap` bytes' base64 (a multiple of 4), held by exactly that.
fn sized(cap: usize) -> String {
    let mut s = String::with_capacity(cap);
    s.push_str("JVBERi0x");
    s.extend(std::iter::repeat_n('A', cap - 8));
    s
}

fn message(data: Vec<String>) -> Value {
    let content: Vec<Value> = data
        .into_iter()
        .enumerate()
        .map(|(i, d)| json!({"type": "document", "title": format!("d{i}.pdf"), "source": {"type": "base64", "media_type": "application/pdf", "data": d}}))
        .collect();
    json!({"role": "user", "content": content})
}

fn hold(svc: &Service) -> mpsc::Sender<()> {
    let (go, wait) = mpsc::channel();
    let (held, there) = mpsc::channel();
    svc.send(Job::Hold { held, go: wait });
    there.recv_timeout(Duration::from_secs(10)).expect("held");
    go
}

fn status(svc: &Service) -> Status {
    let (tx, rx) = mpsc::channel();
    svc.send(Job::Status(tx));
    rx.recv_timeout(Duration::from_secs(30)).unwrap()
}

/// A window: its open files, its viewers, its file tabs (each's file and
/// whether it's on screen), its viewers' budget, and their share each.
struct W {
    o: OpenFiles,
    p: Pdfs,
    tabs: HashMap<u64, (FileTab, bool)>,
    paid: Arc<Budget>,
    paid_cap: u64,
    share: u64,
}

impl W {
    fn new(p: Pdfs) -> W {
        W { o: OpenFiles::default(), p, tabs: HashMap::new(), paid: Budget::new(SHARE), paid_cap: SHARE, share: SHARE }
    }

    fn svc(&self) -> &Service {
        self.p.service().expect("started")
    }

    /// Session `s`'s history is these PDFs, folded and checked: their keys.
    fn session(&mut self, s: &str, data: Vec<String>) -> Vec<DocKey> {
        let m = message(data);
        let ks = docs::chips(m["content"].as_array().unwrap(), 0).into_iter().map(|c| c.key).collect();
        self.o.history(s, &mut HistoryUpdate::Replace { messages: vec![m] }, None);
        self.o.wire.run_doc_jobs();
        ks
    }

    fn source(&self, s: &str, k: DocKey) -> SourceId {
        let l = self.o.lineage(s).expect("folded");
        match self.o.wire.doc(&l, &k).and_then(|d| d.pdf) {
            Some(PdfState::Valid(id)) => id,
            other => panic!("not valid: {other:?}"),
        }
    }

    /// Its token, as its `Reach` and mail know it.
    fn token(&self, id: SourceId) -> (u32, u32) {
        (self.o.wire.store.token(id).expect("a token").0, 1)
    }

    /// Tab `tab` of `s`'s document `k`, looked at (on screen or not), and
    /// drawn if on screen.
    fn open(&mut self, tab: u64, s: &str, k: DocKey, shown: bool) {
        let f = FileTab {
            lineage: self.o.lineage(s).expect("folded"),
            target: Target::Doc(k),
            raw: "d.pdf".into(),
            mode: FileMode::Source,
            own: true,
            anchor: None,
            col: None,
            sel: None,
        };
        self.o.look(tab, &f, shown);
        self.tabs.insert(tab, (f, shown));
        if shown {
            self.drawn(tab);
        }
    }

    /// Tab `tab` drawn: its viewer's ([`Pdfs::show`]), as the window's
    /// drawing of it does.
    fn drawn(&mut self, tab: u64) {
        if let Some(id) = self.o.pdf_source(tab) {
            self.p.show(tab, id, &mut self.o.wire.store, &self.o.wire.work);
        }
    }

    fn show(&mut self, tab: u64, shown: bool) {
        let f = self.tabs[&tab].0.clone();
        self.o.look(tab, &f, shown);
        self.tabs.insert(tab, (f, shown));
        if shown {
            self.drawn(tab);
        }
        self.frame();
    }

    fn close(&mut self, tab: u64) {
        self.tabs.remove(&tab);
        self.frame();
    }

    /// A frame: what its tabs hold, then their viewers.
    fn frame(&mut self) {
        let tabs: Vec<(u64, bool)> = self.tabs.iter().map(|(t, (_, s))| (*t, *s)).collect();
        self.o.frame(&tabs, &HashSet::new());
        let pdfs = self.o.pdf_tabs();
        self.p.frame(&pdfs, self.share, &mut self.o.wire.store, &self.o.wire.work);
    }

    /// Frames, each's answers all taken, until every view on screen is
    /// answered (its tabs as they are: what they hold, looked at once).
    fn settle(&mut self) {
        self.frame();
        let pdfs = self.o.pdf_tabs();
        // A frame sends at most the table's: every view on screen is asked
        // for once in at most this many.
        let rounds = 4 + pdfs.len().div_ceil(J);
        for _ in 0..rounds {
            self.p.frame(&pdfs, self.share, &mut self.o.wire.store, &self.o.wire.work);
            if self.p.unanswered() == 0 && self.p.outstanding() == 0 {
                return;
            }
            assert!(self.p.outstanding() > 0, "{} unanswered, nothing asked", self.p.unanswered());
            self.drain();
        }
        panic!("not settled in {rounds} frames: {} unanswered, {} outstanding", self.p.unanswered(), self.p.outstanding());
    }

    /// Its answers taken and landed, as the window's wake does (the work
    /// off the UI thread here at once). `true`: it would draw again.
    fn land(&mut self) -> bool {
        let mut any = self.p.answers();
        for l in self.p.take_landing() {
            any |= self.p.landed(land(l));
        }
        any
    }

    /// Answers taken and landed until no job is outstanding.
    fn land_all(&mut self) {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            self.land();
            if self.p.outstanding() == 0 {
                return;
            }
            assert!(Instant::now() < until, "{} outstanding", self.p.outstanding());
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Tab `tab` drawn in `port` (logical px, one device px each) with
    /// `share`, as the window's drawing does (`render_pdf`): its plan.
    fn draw(&mut self, tab: u64, port: (f32, f32), share: u64) -> Vec<Ask> {
        self.drawn(tab);
        let plan = self.plan(tab, port, share);
        self.p.want(tab, plan.clone(), share, &mut self.o.wire.store, &self.paid);
        plan
    }

    /// Tab `tab`'s plan in `port` with `share`, as its drawing makes it.
    fn plan(&mut self, tab: u64, port: (f32, f32), share: u64) -> Vec<Ask> {
        let pl = self.p.place(tab, port).expect("its column");
        let (c, at) = (&pl.column, pl.spot);
        c.rasters(c.visible(c.frame(port, at), port), c.scale(port, at), 1., share)
    }

    /// Its viewers' budget's charges, measured: exactly what tab `tab`'s
    /// view has paid for and what it let go of that hasn't left the atlas,
    /// and `others` (another viewer's). What its view has paid for.
    fn measured(&self, tab: u64, others: u64) -> u64 {
        let (spent, _) = self.p.spent(tab);
        assert_eq!(self.paid.used(), spent + self.p.gone_bytes() + others, "its charges are what it has paid for");
        assert!(spent <= self.p.share(tab) && self.paid.used() <= self.paid_cap, "within its share and the budget");
        spent
    }

    /// Tab `tab`'s place moved by `to`.
    fn moved(&mut self, tab: u64, to: impl FnOnce(&Place) -> Spot) {
        let pl = self.p.place_mut(tab).expect("its place");
        pl.spot = to(pl);
    }

    /// Answers taken until no job is outstanding (no new demand sent).
    fn drain(&mut self) {
        let until = Instant::now() + Duration::from_secs(60);
        while self.p.outstanding() > 0 {
            self.p.answers();
            assert!(Instant::now() < until, "{} outstanding", self.p.outstanding());
            std::thread::sleep(Duration::from_micros(200));
        }
    }
}

/// §6: a source's views share its one `Reach`, made with its first job
/// and kept on its ledger source; its Close is posted when its last view
/// closes; reopened, the same `Reach` re-streams it.
#[test]
fn one_reach_a_live_pdf_its_close_with_its_last_view() {
    let mut w = W::new(start("fake:ok"));
    let ks = w.session("s", vec![pdf(3000, 1), pdf(3000, 2)]);
    let (a, b) = (w.source("s", ks[0]), w.source("s", ks[1]));
    let (ta, tb) = (w.token(a), w.token(b));
    w.open(1, "s", ks[0], true);
    w.open(2, "s", ks[0], true);
    w.open(3, "s", ks[1], true);
    w.settle();
    for t in 1..=3 {
        assert_eq!(w.p.doc(t).expect("answered").as_ref().expect("opened").sizes, [(612.0, 792.0)]);
    }
    assert_eq!((w.svc().reaches(ta), w.svc().reaches(tb)), (1, 1), "two views of one source, one Reach");
    assert_eq!((w.p.views(), w.p.viewed()), (3, 2));
    let go = hold(w.svc());
    w.close(1);
    assert_eq!(w.svc().posted(ta), None, "its other view still open");
    w.close(2);
    assert_eq!(w.svc().posted(ta), Some(Retire { close: true, ..Retire::default() }), "its last view: its Close");
    assert_eq!(w.svc().posted(tb), None);
    assert_eq!(w.p.viewed(), 1, "a's count gone with its last view");
    assert!(w.o.wire.store.contains(a), "kept: its row");
    go.send(()).unwrap();
    status(w.svc());
    assert_eq!(w.svc().mail_len(), 0);
    // Reopened: its Reach, never another; its Open sent again.
    w.open(4, "s", ks[0], true);
    w.settle();
    assert!(w.p.doc(4).unwrap().is_ok());
    assert_eq!(w.svc().reaches(ta), 1);
    let go = hold(w.svc());
    w.close(4);
    assert_eq!(w.svc().posted(ta), Some(Retire { close: true, ..Retire::default() }), "a job reached it since: Close");
    go.send(()).unwrap();
    assert_eq!(status(w.svc()).failed, 0);
}

/// §5, §6: a reached source's Gone is posted as the ledger lets it go, on
/// each path (an orphan trimmed, a PDF's admission, a release's sweep),
/// consuming its `Reach`; one never reached posts nothing. After its
/// Gone, nothing is posted or taken for it, and it can't be asked for.
#[test]
fn a_reached_pdf_posts_its_gone_as_it_dies_on_each_path() {
    let mut w = W::new(start("fake:ok"));
    // Orphans aren't kept: a source whose row and tabs go, goes.
    w.o.wire.store = crate::wirefiles::SourceStore::with_caps(FILE_SOURCE_BYTES, 0, FILE_PAYLOAD_MAX);
    let k1 = w.session("s1", vec![pdf(3000, 1), pdf(3000, 2)]);
    let k2 = w.session("s2", vec![pdf(3000, 3)]);
    let k3 = w.session("s3", vec![pdf(3000, 4)]);
    let (a, never, b, d) = (w.source("s1", k1[0]), w.source("s1", k1[1]), w.source("s2", k2[0]), w.source("s3", k3[0]));
    let (ta, tn, tb, td) = (w.token(a), w.token(never), w.token(b), w.token(d));
    w.open(1, "s1", k1[0], true);
    w.open(2, "s2", k2[0], true);
    w.settle();
    w.close(1);
    w.close(2);
    status(w.svc());
    let gone = Some(Retire { gone: true, ..Retire::default() });
    // An orphan trimmed: its session closed, its row gone.
    let go = hold(w.svc());
    w.o.listed(&HashSet::from(["s2", "s3"]), &HashSet::new());
    assert!(!w.o.wire.store.contains(a) && !w.o.wire.store.contains(never));
    assert_eq!(w.svc().posted(ta), gone, "a's Gone, its Close's place taken");
    assert_eq!(w.svc().posted(tn), None, "never reached: nothing");
    assert_eq!(w.svc().reaches(tn), 0);
    // A PDF's admission: two that fill the PDFs' cap but b's place.
    let cap = (PDF_SOURCE_BYTES - 2 * PDF_ENTRY_COST - (4000 + PDF_ENTRY_COST)) / 2 / 4 * 4;
    w.session("s4", vec![sized(cap), sized(cap)]);
    assert!(!w.o.wire.store.contains(b), "evicted for them, the oldest");
    assert!(w.o.wire.store.contains(d));
    assert_eq!(w.svc().posted(tb), gone);
    // Its document says so: no view, nothing asked.
    w.open(5, "s2", k2[0], true);
    w.frame();
    assert_eq!((w.p.views(), w.p.outstanding()), (0, 0));
    w.close(5);
    go.send(()).unwrap();
    status(w.svc());
    // A release's sweep: d's Open queued, lent, as its tab and its row go.
    let go = hold(w.svc());
    w.open(3, "s3", k3[0], true);
    w.frame();
    assert_eq!(w.p.outstanding(), 1);
    w.close(3);
    w.o.listed(&HashSet::from(["s4"]), &HashSet::new());
    assert!(w.o.wire.store.contains(d), "lent: kept");
    assert_eq!(w.svc().posted(td), Some(Retire { close: true, ..Retire::default() }));
    go.send(()).unwrap();
    w.drain();
    status(w.svc());
    let go = hold(w.svc());
    assert!(w.o.wire.released(), "its release swept it");
    assert!(!w.o.wire.store.contains(d));
    assert_eq!(w.svc().posted(td), gone);
    go.send(()).unwrap();
    let s = status(w.svc());
    // Nothing after: no entry taken for a token after its Gone, none can
    // be posted (its source and its Reach are gone), and its document
    // can't be shown again.
    assert_eq!((w.svc().resurrected(), w.svc().mail_len(), s.docs), (0, 0, 0));
    for (t, n) in [(ta, 1), (tb, 1), (td, 1), (tn, 0)] {
        assert_eq!(w.svc().reaches(t), n);
    }
    for id in [a, b, d] {
        assert!(w.o.wire.store.reach(id).is_none());
    }
}

/// §5: the window's one table: at most 48 jobs outstanding across its
/// views; the rest wait, sent as slots come back.
#[test]
fn the_windows_table_holds_48_and_the_rest_wait() {
    let mut w = W::new(start("fake:ok"));
    let ks = w.session("s", (0..60).map(|i| pdf(300, i)).collect());
    w.open(0, "s", ks[0], true);
    w.settle();
    let go = hold(w.svc());
    for (t, k) in ks.iter().enumerate().skip(1) {
        w.open(t as u64, "s", *k, true);
    }
    w.frame();
    assert_eq!((w.p.outstanding(), w.p.views(), w.p.unanswered()), (J, 60, 59));
    let waiting: Vec<u64> =
        (1..60).filter(|&t| w.p.view(t).is_some() && w.svc().reaches(w.token(w.source("s", ks[t as usize]))) == 0).collect();
    assert_eq!(waiting.len(), 59 - J, "not sent: not reached");
    go.send(()).unwrap();
    w.settle();
    assert_eq!((w.p.outstanding(), w.p.unanswered()), (0, 0));
    for (t, k) in ks.iter().enumerate() {
        assert!(w.p.doc(t as u64).unwrap().is_ok());
        assert_eq!(w.svc().reaches(w.token(w.source("s", *k))), 1);
    }
}

/// §6: hidden isn't closed: its view is bumped, so its queued Open is
/// answered unrun and discarded; shown again, it asks again.
#[test]
fn a_hidden_views_open_is_superseded_and_asked_again_when_shown() {
    let mut w = W::new(start("fake:ok"));
    let ks = w.session("s", vec![pdf(3000, 1), pdf(3000, 2)]);
    w.open(1, "s", ks[0], true);
    w.settle();
    let go = hold(w.svc());
    w.open(2, "s", ks[1], true);
    w.frame();
    let (id, seq) = w.p.view(2).unwrap();
    assert_eq!(w.p.outstanding(), 1);
    w.show(2, false);
    assert_eq!(w.p.view(2), Some((id, seq + 1)), "the same view, bumped");
    w.frame();
    assert_eq!(w.p.outstanding(), 1, "hidden: nothing more sent");
    // Shown again while its old Open waits: asked again at once, never
    // behind what it no longer wants.
    w.show(2, true);
    assert_eq!(w.p.outstanding(), 2);
    assert_eq!(w.p.view(2), Some((id, seq + 1)));
    go.send(()).unwrap();
    w.settle();
    assert!(w.p.doc(2).unwrap().is_ok());
    // Hidden with nothing asked: nothing sent; its answer kept.
    w.show(2, false);
    w.show(2, true);
    assert_eq!(w.p.outstanding(), 0);
    assert!(w.p.doc(2).unwrap().is_ok());
    let s = status(w.svc());
    assert_eq!(s.failed, 0);
    assert_eq!(w.svc().reaches(w.token(w.source("s", ks[1]))), 1);
}

/// R222-01: jobs whose views went (hidden, or closed) keep their slots
/// till they end, and no view keeps their answers. When they end, the
/// service's wake must still draw the window again if a view on screen
/// waits for room: [`Pdfs::answers`] says so, with no answer to take.
/// Never while the table is full, and never for views that wait unasked
/// (hidden) or ask for nothing (answered).
#[test]
fn slots_back_from_hidden_and_closed_work_draw_the_waiting_view() {
    let mut w = W::new(start("fake:ok"));
    let ks = w.session("s", (0..J + 2).map(|i| pdf(3000, i as u32 + 1)).collect());
    w.open(0, "s", ks[0], true);
    let woken = w.p.take_answered().expect("started");
    // Its Open ended before the hold ran: its answer taken, its wake read.
    let go = hold(w.svc());
    assert!(w.p.answers(), "its answer taken");
    while woken.try_recv().is_ok() {}
    let last = J as u64 + 1;
    for t in 1..=last {
        w.open(t, "s", ks[t as usize], true);
    }
    w.frame();
    assert_eq!((w.p.outstanding(), w.p.unanswered()), (J, J + 1), "the table full, held; the last waits");
    // Half hidden, half closed: their answers kept by no view, their jobs
    // still holding every slot.
    for t in 1..=J as u64 / 2 {
        w.show(t, false);
    }
    for t in J as u64 / 2 + 1..=J as u64 {
        w.close(t);
    }
    assert_eq!((w.p.outstanding(), w.p.unanswered(), w.p.view(last).is_some()), (J, 1, true));
    assert!(!w.p.answers(), "full: no frame would send it");
    assert!(woken.try_recv().is_err(), "nothing ended yet");
    go.send(()).unwrap();
    // Their jobs end unrun, every slot back, then the window's woken.
    let until = Instant::now() + Duration::from_secs(30);
    while w.p.outstanding() > 0 || woken.try_recv().is_err() {
        assert!(Instant::now() < until, "{} outstanding, or not woken", w.p.outstanding());
        std::thread::sleep(Duration::from_micros(200));
    }
    assert!(w.p.answers(), "no answer to take, but a view on screen waits and the table has room: draw again");
    w.frame();
    assert_eq!(w.p.outstanding(), 1, "drawn again: its Open sent");
    w.settle();
    assert!(w.p.doc(last).unwrap().is_ok());
    // On screen, every view answered; the hidden ones wait unasked.
    assert_eq!((w.p.unanswered(), w.p.views()), (0, J / 2 + 2));
    assert!(!w.p.answers(), "nothing on screen waits: no frame");
}

/// A tall viewport: at Fit, a letter page's 965 px and more.
const PORT: (f32, f32) = (800., 2400.);
/// The viewers' bytes, one viewer on screen.
const SHARE: u64 = crate::images::VIEWER_BYTES as u64;

/// Tab 1, shown, of a fake's document (its pages `role`'s), opened, its
/// column landed.
fn paged(role: &'static str) -> W {
    let mut w = W::new(start(role));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    w.settle();
    assert!(w.p.place(1, PORT).is_none(), "no column till its sizes land");
    w.land_all();
    w
}

/// P3b-1c-2: an answered document's sizes are its column, landed off the
/// UI thread; it opens at Fit, its top at the viewport's top. A frame's
/// plan is sent once each, its rasters held as asked, and asked for no
/// more once held.
#[test]
fn a_documents_column_lands_and_its_plans_rasters_are_held() {
    let mut w = paged("fake:pages_3");
    let pl = w.p.place(1, PORT).expect("its column");
    assert_eq!(pl.column.pages(), 3);
    assert_eq!((pl.spot, pl.port, pl.pinch), (pl.column.opened(PORT), PORT, None));
    let plan = w.draw(1, PORT, SHARE);
    assert_eq!(plan.iter().map(|a| a.page).collect::<Vec<_>>(), [0, 1, 2], "every page in view");
    assert_eq!((w.p.outstanding(), w.p.sent(1)), (3, 3));
    assert_eq!(w.draw(1, PORT, SHARE), plan);
    assert_eq!(w.p.outstanding(), 3, "in flight: not asked again");
    w.land_all();
    assert_eq!(w.p.held(1), plan, "each held as asked");
    assert!(w.p.raster(1, 0).is_some() && w.p.raster(1, 3).is_none());
    assert_eq!(w.draw(1, PORT, SHARE), plan);
    assert_eq!(w.p.outstanding(), 0, "held: not asked again");
    assert!(!w.land(), "nothing to draw again for");
    assert_eq!(w.p.share(1), SHARE);
    assert_eq!(w.p.gone_len(), 0);
    // Moved, at another port: the place where input put it, its port the
    // frame's.
    w.moved(1, |pl| pl.column.pan(pl.port, pl.spot, (0., -500.)));
    let moved = w.p.place(1, PORT).unwrap().spot;
    assert_ne!(moved, pl.spot);
    let other = w.p.place(1, (700., 900.)).unwrap();
    assert_eq!((other.spot, other.port), (moved, (700., 900.)));
}

/// P3b-1c-2: at a new scale a page keeps its old raster (drawn stretched)
/// till its new one lands; a page no longer in view lets its go. Renders
/// in flight that the plan asks for otherwise are superseded (each alone,
/// R228-02), they're answered unrun, and only the latest plan's are held.
#[test]
fn a_new_scale_keeps_old_rasters_till_its_own_land_and_supersedes_what_it_sent() {
    let mut w = paged("fake:pages_3");
    let fit = w.draw(1, PORT, SHARE);
    w.land_all();
    let (_, seq) = w.p.view(1).unwrap();
    let go = hold(w.svc());
    // 300% about the top's middle: page 0 alone in view.
    w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(3.), (400., 0.)));
    let two = w.draw(1, PORT, SHARE);
    assert_eq!(two.iter().map(|a| a.page).collect::<Vec<_>>(), [0]);
    assert_ne!(two[0], fit[0]);
    assert_eq!(w.p.held(1), [fit[0]], "page 0's old raster kept till its own lands; the rest let go of");
    assert_eq!((w.p.gone_len(), w.p.sent(1), w.p.view(1).unwrap().1), (2, 1, seq));
    // 400% before it lands: what it sent is superseded.
    w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(4.), (400., 0.)));
    let three = w.draw(1, PORT, SHARE);
    assert_eq!((w.p.view(1).unwrap().1, w.p.spent(1).1), (seq, 1), "the old render superseded alone, its view not bumped");
    w.land();
    assert_eq!(w.p.spent(1).1, 1, "not answered yet: still counted");
    // Its share holds the old render's bytes till it's answered (R228-01):
    // the new one waits, the old raster drawn.
    assert_eq!((w.p.sent(1), w.p.outstanding()), (0, 1), "the old one's slot and bytes held till it ends");
    assert!(w.p.spent(1).0 + three[0].bytes() > SHARE);
    assert_eq!(w.p.held(1), [fit[0]]);
    go.send(()).unwrap();
    w.land_all();
    assert_eq!((w.p.held(1), w.p.spent(1)), (vec![fit[0]], (fit[0].bytes(), 0)), "answered unrun: its bytes back");
    assert!(w.p.waiting());
    w.draw(1, PORT, SHARE);
    assert_eq!(w.p.sent(1), 1);
    w.land_all();
    assert_eq!(w.p.held(1), three, "only the latest plan's");
    assert_eq!(w.p.gone_len(), 3, "the old one let go of as the new landed");
    assert_eq!(w.p.take_gone().len(), 3);
    assert_eq!(w.p.gone_len(), 0);
}

/// R228-01, at the budget's edge, with rasters of their boxes' bytes:
/// what a view has paid for (its rasters held, landing, sent, and
/// superseded till answered) stays within its share, and its window's
/// viewers' budget holds exactly that and what it let go of till it's out
/// of the atlas, measured at every step. A new scale's rasters are sent as
/// old ones are let go of (first pages first, only as many as it takes);
/// one the budget can't pay for yet waits, the budget refusing it, and is
/// sent once the old ones are out of the atlas. A smaller share lets old
/// ones go before the new land.
#[test]
fn what_a_view_has_paid_for_stays_within_its_share_at_the_budgets_edge() {
    let mut w = paged("fake:full_pages_3");
    let bytes = |a: &[Ask]| a.iter().map(Ask::bytes).sum::<u64>();
    let big = w.plan(1, PORT, SHARE);
    let all = bytes(&big);
    (w.paid, w.paid_cap, w.share) = (Budget::new(all), all, all);
    assert_eq!(w.draw(1, PORT, all), big);
    w.land_all();
    assert_eq!((w.p.held(1), w.measured(1, 0)), (big.clone(), all), "the budget full, to the byte");
    let go = hold(w.svc());
    w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(pl.column.scale(pl.port, pl.spot) * 0.5), (400., 0.)));
    let smaller = w.draw(1, PORT, all);
    assert!(smaller.len() == 3 && smaller.iter().zip(&big).all(|(s, b)| s.bytes() < b.bytes()));
    // Its first old raster let go of to make room in its share; still in
    // the atlas, so the budget can't pay yet: nothing sent, it waits.
    assert_eq!((w.p.held(1), w.p.sent(1)), (big[1..].to_vec(), 0));
    assert_eq!(w.p.gone_bytes(), big[0].bytes());
    w.measured(1, 0);
    assert!(w.p.waiting(), "a raster it asks for waits, the table has room");
    // Out of the atlas a frame at a time: sent as the budget can pay, old
    // ones let go of as it takes.
    for _ in 0..4 {
        w.p.take_gone();
        w.draw(1, PORT, all);
        w.measured(1, 0);
        if w.p.sent(1) == 3 {
            break;
        }
    }
    assert_eq!(w.p.sent(1), 3, "all three paid for");
    let kept = w.p.held(1);
    assert!(!kept.is_empty() && big.ends_with(&kept), "the last pages' old rasters kept, stretched: {kept:?}");
    w.measured(1, 0);
    // Half: old ones let go of till it's within, before the new land.
    let half = all / 2;
    w.share = half;
    assert_eq!(w.draw(1, PORT, half), smaller, "its plan fits half");
    assert!(w.p.held(1).is_empty(), "every old one let go of");
    assert!(w.measured(1, 0) <= half);
    w.p.take_gone();
    go.send(()).unwrap();
    w.land_all();
    assert_eq!(w.p.held(1), smaller);
    assert_eq!((w.measured(1, 0), w.p.share(1)), (bytes(&smaller), half));
}

/// R228-01, mixed: an image viewer's decode and a PDF viewer's rasters are
/// paid from the one budget, the window's viewers' bytes, a share each.
/// Under a zoom's replans the PDF's rasters never take it past its cap,
/// and its charges are exactly theirs and the decode's. The decode let go
/// of, its bytes are the budget's again.
#[test]
fn an_image_viewers_decode_and_a_pdfs_rasters_share_one_budget() {
    let mut store = crate::images::Store::default();
    let cap = 32 << 20;
    store.cap_viewers(cap as usize);
    let (paid, _) = store.viewers();
    let mut w = paged("fake:full_pages_3");
    (w.paid, w.paid_cap, w.share) = (paid.clone(), cap, cap / 2);
    // The image viewer's decode, under way: its box's bytes paid.
    let decode = store.start_full(7, (2048, 2048), &paid).expect("its share");
    let image = decode.bytes();
    assert_eq!((image, paid.used()), (cap / 2, cap / 2));
    w.draw(1, PORT, cap / 2);
    w.land_all();
    w.measured(1, image);
    for scale in [1., 2., 3., 0.75, 4.] {
        w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(scale), (400., 0.)));
        for _ in 0..8 {
            w.draw(1, PORT, cap / 2);
            w.measured(1, image);
            w.p.take_gone();
            w.land_all();
            w.measured(1, image);
            if !w.p.waiting() {
                break;
            }
        }
        assert!(!w.p.waiting(), "at {scale}: its plan held, within its share");
        assert_eq!(w.p.held(1), w.plan(1, PORT, cap / 2));
    }
    assert!(store.start_full(8, (2048, 2048), &paid).is_none(), "the PDF's share in use: no second decode of a share starts");
    w.p.take_gone();
    drop(decode);
    w.measured(1, 0);
    assert!(store.start_full(8, (2048, 2048), &paid).is_some(), "its bytes back");
}

/// R228-02: renders sent for pages a plan no longer asks for (a jump to
/// another range) are superseded, each alone, answered unrun; those it
/// still asks for keep their places. Only the new range's are rendered.
#[test]
fn a_disjoint_plan_supersedes_the_renders_it_no_longer_asks_for() {
    let mut w = paged("fake:pages_40");
    let first = w.draw(1, PORT, SHARE);
    w.land_all();
    let before = status(w.svc()).rendered;
    let go = hold(w.svc());
    // Down a page: the page in both plans kept; the first's other gone.
    w.moved(1, |pl| pl.column.pan(pl.port, pl.spot, (0., -1100.)));
    w.p.take_gone();
    let next = w.draw(1, PORT, SHARE);
    let both: Vec<usize> = next.iter().map(|a| a.page).filter(|p| first.iter().any(|a| a.page == *p)).collect();
    assert!(!both.is_empty() && next.len() > both.len(), "{first:?} then {next:?}");
    let sent = w.p.sent(1);
    assert_eq!(sent, next.len() - both.len(), "its new pages sent");
    // Far off: every render sent before superseded, its own sent.
    w.moved(1, |pl| pl.column.pan(pl.port, pl.spot, (0., -30_000.)));
    let far = w.draw(1, PORT, SHARE);
    assert!(far.iter().all(|a| next.iter().all(|b| b.page != a.page)), "disjoint: {far:?}");
    assert_eq!((w.p.sent(1), w.p.spent(1).1), (far.len(), sent));
    assert_eq!(w.p.outstanding(), sent + far.len(), "their slots held till they're answered");
    go.send(()).unwrap();
    w.land_all();
    assert_eq!(w.p.held(1), far);
    assert_eq!(status(w.svc()).rendered - before, far.len() as u64, "only the far range's ran: the rest answered unrun");
    assert_eq!(w.p.spent(1).1, 0);
}

/// P3b-1c-2: a page whose render failed isn't asked for again as asked
/// (the service's failure cache would answer at once, every frame); asked
/// for otherwise (a new scale), it's sent.
#[test]
fn a_broken_page_is_not_asked_for_again_as_asked() {
    let mut w = paged("fake:pixels_wide");
    let plan = w.draw(1, PORT, SHARE);
    assert_eq!(plan.len(), 1);
    w.land_all();
    assert_eq!((w.p.held(1).len(), w.p.broken(1)), (0, 1));
    w.draw(1, PORT, SHARE);
    assert_eq!(w.p.outstanding(), 0, "not again as asked");
    assert!(!w.land(), "nothing waits: no frame");
    w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(2.), (400., 0.)));
    w.draw(1, PORT, SHARE);
    assert_eq!((w.p.outstanding(), w.p.broken(1)), (1, 0), "asked otherwise: sent, the old break forgotten");
    w.land_all();
    assert_eq!(w.p.broken(1), 1);
}

/// P3b-1c-2: hidden, a view lets go of its rasters (only viewers on
/// screen have a share) and what it sent; shown again, it asks again.
/// Closed, its rasters go too.
#[test]
fn a_hidden_or_closed_view_lets_its_rasters_go() {
    let mut w = paged("fake:pages_3");
    let plan = w.draw(1, PORT, SHARE);
    w.land_all();
    w.show(1, false);
    assert_eq!((w.p.held(1).len(), w.p.gone_len(), w.p.sent(1)), (0, 3, 0));
    assert!(!w.land(), "hidden: nothing to draw for");
    assert!(w.p.place(1, PORT).is_some(), "its column and place kept");
    w.show(1, true);
    assert_eq!(w.draw(1, PORT, SHARE), plan);
    assert_eq!(w.p.sent(1), 3, "asked again");
    // Hidden while they're in flight: superseded, nothing held.
    w.show(1, false);
    w.land_all();
    assert_eq!(w.p.held(1).len(), 0);
    w.show(1, true);
    w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!(w.p.take_gone().len(), 3);
    w.close(1);
    assert_eq!((w.p.views(), w.p.gone_len()), (0, 3));
}

/// P3b-1c-2: a raster landing for what its view no longer asks for is
/// dropped, and leaves the mark of what it does ask for, landing too:
/// that one isn't sent again.
#[test]
fn a_raster_landing_after_its_view_moved_on_is_dropped() {
    let mut w = paged("fake:ok");
    let fit = w.draw(1, PORT, SHARE);
    w.drain();
    let old: Vec<Landing> = w.p.take_landing();
    assert_eq!(old.len(), 1, "taken, not landed yet");
    w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(2.), (400., 0.)));
    let two = w.draw(1, PORT, SHARE);
    assert_ne!(two, fit);
    assert_eq!(w.p.sent(1), 1, "landing as the old plan asked: the new sent");
    w.drain();
    let new = w.p.take_landing();
    for l in old {
        assert!(!w.p.landed(land(l)), "the old plan's: dropped");
    }
    assert_eq!(w.p.held(1).len(), 0);
    w.draw(1, PORT, SHARE);
    assert_eq!(w.p.outstanding(), 0, "the new one's landing: not sent again");
    for l in new {
        assert!(w.p.landed(land(l)));
    }
    assert_eq!(w.p.held(1), two);
    // A landing for a view of the tab that has gone is dropped.
    let (id, _) = w.p.view(1).unwrap();
    assert!(!w.p.landed(Landed::Doc { tab: 1, view: id + 1, column: Column::new(&[(1., 1.)]) }));
    assert!(!w.p.landed(Landed::Doc { tab: 2, view: id, column: Column::new(&[(1., 1.)]) }));
}

/// P3b-1c-2: off the UI thread, a raster's RGBA is made BGRA, as GPUI
/// draws it, its charge kept with it; pixels that aren't its size make
/// none, and its page is broken. Sizes the column refuses make none:
/// no column, its card stays.
#[test]
fn a_landing_makes_bgra_and_refuses_what_isnt_its_size() {
    let budget = Budget::new(1 << 20);
    let raster = |w: u16, rgba: Vec<u8>| Raster { w, h: 1, flags: 0, charge: budget.take(rgba.len() as u64).unwrap(), rgba };
    let ask = Ask { page: 0, scale: 1., box_w: 2, box_h: 1 };
    let Landed::Page { image: Some((image, _charge)), .. } =
        land(Landing::Page { tab: 1, view: 1, ask, raster: raster(2, vec![1, 2, 3, 4, 5, 6, 7, 8]) })
    else {
        panic!("made")
    };
    assert_eq!(image.as_bytes(0), Some(&[3, 2, 1, 4, 7, 6, 5, 8][..]));
    let Landed::Page { image: None, .. } = land(Landing::Page { tab: 1, view: 1, ask, raster: raster(2, vec![1, 2, 3, 4]) }) else {
        panic!("not its size: none")
    };
    let Landed::Doc { column: None, .. } = land(Landing::Doc { tab: 1, view: 1, sizes: vec![(f32::NAN, 1.)] }) else {
        panic!("refused: none")
    };
    // Through a view: its page broken; its column none.
    let mut w = paged("fake:ok");
    let plan = w.draw(1, PORT, SHARE);
    w.drain();
    w.p.take_landing();
    let (id, _) = w.p.view(1).unwrap();
    assert!(w.p.landed(Landed::Page { tab: 1, view: id, ask: plan[0], flags: 0, image: None }));
    assert_eq!((w.p.broken(1), w.p.held(1).len()), (1, 0));
    let mut w = W::new(start("fake:ok"));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    w.settle();
    w.p.answers();
    w.p.take_landing();
    let (id, _) = w.p.view(1).unwrap();
    assert_eq!(w.p.card(1), Some(Card::Opening), "answered, not laid out");
    assert!(w.p.landed(Landed::Doc { tab: 1, view: id, column: None }), "refused: drawn again, as its card");
    assert!(w.p.place(1, PORT).is_none());
    assert_eq!(w.p.card(1), Some(Card::Refused));
}

/// P3b-1c-2, R222-01's for rasters: a view on screen whose plan the table
/// had no room for is drawn again when a slot comes back, though no
/// answer is left to take; never while the table is full.
#[test]
fn a_plan_waiting_on_a_full_table_draws_again_when_a_slot_comes_back() {
    let mut w = W::new(start("fake:ok"));
    let ks = w.session("s", (0..=J).map(|i| pdf(3000, i as u32 + 1)).collect());
    w.open(0, "s", ks[0], true);
    w.settle();
    w.land_all();
    w.draw(0, PORT, SHARE);
    w.land_all();
    let woken = w.p.take_answered().expect("started");
    let go = hold(w.svc());
    while woken.try_recv().is_ok() {}
    for t in 1..=J as u64 {
        w.open(t, "s", ks[t as usize], true);
    }
    assert_eq!(w.p.outstanding(), J);
    for t in 1..=J as u64 {
        w.show(t, false);
    }
    w.moved(0, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(2.), (400., 0.)));
    w.draw(0, PORT, SHARE);
    assert_eq!((w.p.outstanding(), w.p.sent(0)), (J, 0), "full: its plan waits");
    assert!(!w.p.answers(), "full: no frame would send it");
    go.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    while w.p.outstanding() > 0 || woken.try_recv().is_err() {
        assert!(Instant::now() < until, "{} outstanding, or not woken", w.p.outstanding());
        std::thread::sleep(Duration::from_micros(200));
    }
    assert!(w.p.answers(), "no answer to take, but its plan waits and the table has room: draw again");
    w.draw(0, PORT, SHARE);
    assert_eq!(w.p.sent(0), 1);
}

/// A window whose service can't start asks for nothing, reaches nothing,
/// and doesn't try again each frame.
#[test]
fn a_service_that_cannot_start_asks_for_nothing() {
    let tries = Rc::new(Cell::new(0));
    let t = tries.clone();
    let mut w = W::new(Pdfs::with_start(move |_| {
        t.set(t.get() + 1);
        Err(std::io::Error::other("no"))
    }));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    let a = w.source("s", ks[0]);
    w.open(1, "s", ks[0], true);
    w.frame();
    w.frame();
    assert!(w.p.service().is_none());
    assert_eq!((tries.get(), w.p.outstanding(), w.p.views()), (1, 0, 1));
    assert!(w.p.doc(1).is_none());
    assert!(w.o.wire.store.reach(a).is_none(), "nothing sent: no Reach");
    assert!(!w.p.answers(), "failed: nothing waits for a frame");
}

/// A window given no helper (any but the app's, unless a test gives its
/// own): nothing started, nothing sent.
#[test]
fn a_window_given_no_helper_starts_none() {
    let mut w = W::new(Pdfs::default());
    let ks = w.session("s", vec![pdf(3000, 1)]);
    let a = w.source("s", ks[0]);
    w.open(1, "s", ks[0], true);
    w.frame();
    w.frame();
    assert!(w.p.service().is_none());
    assert_eq!((w.p.outstanding(), w.p.views()), (0, 1));
    assert!(w.p.doc(1).is_none());
    assert!(w.o.wire.store.reach(a).is_none(), "nothing sent: no Reach");
}

/// §6's bound across the ledger's real lifecycle (Shady #215, P3b-1c):
/// every PDF the ledger can hold at once (L = 16,384 at most) is opened
/// by a tab and reached; their tabs close (a Close each) and the
/// supervisor takes them, held detached; then every one of them is
/// evicted by new PDFs' admission (a Gone each) while J = 48 new ones are
/// reached and closed. The shared map never holds more than L + J =
/// 16,432 entries, nor it and the detached batch more than 32,864; each
/// token has one `Reach`, and none is taken after its Gone.
#[test]
fn the_mailbox_bound_holds_across_the_ledgers_lifecycle() {
    let mut w = W::new(start("fake:ok"));
    // As many PDFs as the cap holds: sessions of 1,016 (a lineage holds
    // 1,024 documents).
    let per = PDF_SOURCE_BYTES / (8 + PDF_ENTRY_COST);
    let mut docs: Vec<(String, DocKey)> = Vec::new();
    for s in 0..per.div_ceil(1016) {
        let n = 1016.min(per - docs.len());
        let name = format!("s{s}");
        let ks = w.session(&name, (0..n).map(|_| tiny()).collect());
        docs.extend(ks.into_iter().map(|k| (name.clone(), k)));
    }
    let old: Vec<SourceId> = docs.iter().map(|(s, k)| w.source(s, *k)).collect();
    let alive = old.len();
    assert_eq!(w.o.wire.store.pdfs(), alive * (8 + PDF_ENTRY_COST));
    assert!(alive > L - 200 && alive <= L, "{alive} alive: the cap's");
    // Each opened by a tab, and reached.
    for (t, (s, k)) in docs.iter().enumerate() {
        w.open(t as u64, s, *k, true);
    }
    w.settle();
    let tokens: Vec<(u32, u32)> = old.iter().map(|&id| w.token(id)).collect();
    // Their tabs close: a Close each, taken and held detached.
    let go = hold(w.svc());
    w.tabs.clear();
    w.frame();
    assert_eq!(w.svc().mail_len(), alive);
    let (taken, go2) = w.svc().pause_next_take();
    go.send(()).unwrap();
    taken.recv_timeout(Duration::from_secs(30)).expect("taken");
    assert_eq!(w.svc().mail_len(), 0, "taken, detached");
    // Then every one dies: two PDFs and J + 1 least ones fill the cap,
    // evicting them all, oldest first.
    let room = PDF_SOURCE_BYTES - (J + 1) * (8 + PDF_ENTRY_COST) - 2 * PDF_ENTRY_COST;
    w.session("big", vec![sized(room / 2 / 4 * 4), sized(room / 2 / 4 * 4)]);
    let ks = w.session("new", (0..=J).map(|_| tiny()).collect());
    assert!(old.iter().all(|&id| !w.o.wire.store.contains(id)), "every one evicted");
    assert_eq!(w.svc().mail_len(), alive, "a Gone each");
    // J new ones reached by jobs sent since the take, and closed; the
    // one more waits, never reached.
    for (t, k) in ks.iter().enumerate() {
        w.open(100_000 + t as u64, "new", *k, true);
    }
    w.frame();
    assert_eq!(w.p.outstanding(), J, "the table's");
    let new: Vec<(u32, u32)> = ks.iter().map(|k| w.token(w.source("new", *k))).collect();
    w.tabs.clear();
    w.frame();
    assert_eq!(w.svc().mail_len(), alive + J, "L + J at most");
    assert!(w.svc().map_peak() <= L + J);
    assert_eq!(w.svc().both_peak(), 2 * alive + J);
    assert!(w.svc().both_peak() <= 2 * (L + J), "with the detached batch, 32,864 at most");
    go2.send(()).unwrap();
    w.drain();
    let s = status(w.svc());
    assert_eq!((w.svc().mail_len(), w.svc().pokes(), s.failed), (0, 0, 0));
    assert_eq!(w.svc().batch_peak(), alive + J);
    assert_eq!(w.svc().resurrected(), 0, "nothing taken for a token after its Gone");
    assert!(tokens.iter().chain(&new[..J]).all(|&t| w.svc().reaches(t) == 1), "one Reach a token");
    assert_eq!(w.svc().reaches(new[J]), 0, "the one that waited: never reached");
    assert!(new.iter().all(|t| tokens.iter().all(|o| o.0 < t.0)), "never given again");
    assert_eq!((w.o.wire.work.held(), w.p.outstanding()), (0, 0));
}

/// A window whose service is started by `start` with `cfg`.
fn start_cfg(cfg: crate::pdf_host::Config) -> Pdfs {
    Pdfs::with_start(move |work| {
        Service::start_with(
            cfg.clone(),
            Duration::from_secs(60),
            Reaper::new(Duration::from_secs(2)),
            Budget::new(1 << 40),
            Budget::new(1 << 40),
            work,
        )
    })
}

/// P3b-1c-3: a document's state before its pages. Opening till it's
/// answered and laid out; a failed Open is its card, kept: a frame never
/// asks again (DESIGN §7.5 9). Retry drops its failure record in the
/// service (its live source's `Reach`), and its view asks again as it's
/// drawn: the same helper's second Open answers, and its pages are drawn.
#[test]
fn a_failed_open_is_its_card_till_a_retry_asks_again() {
    let mut w = W::new(start("fake:invalid_once"));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    assert_eq!(w.p.card(1), Some(Card::Opening), "asked, not answered");
    w.settle();
    assert_eq!(w.p.card(1), Some(Card::Failed(PdfError::Doc(crate::pdf_proto::Code::Invalid))));
    assert_eq!(status(w.svc()).failed, 1, "its failure record");
    for _ in 0..3 {
        w.frame();
        w.drawn(1);
    }
    assert_eq!(w.p.outstanding(), 0, "a frame never asks again");
    assert!(!w.land(), "nothing waits: no frame");
    w.p.retry(1, &mut w.o.wire.store);
    assert_eq!(w.p.card(1), Some(Card::Opening), "its failure forgotten");
    w.settle();
    assert_eq!(status(w.svc()).failed, 0, "its record dropped by its Reach");
    assert!(matches!(w.p.doc(1), Some(Ok(_))), "{:?}", w.p.doc(1));
    w.land_all();
    assert_eq!(w.p.card(1), None, "its column: its pages drawn");
}

/// P3b-1c-3: a window whose renderer couldn't start says so, and doesn't
/// try again each frame; Retry starts it.
#[test]
fn a_renderer_that_couldnt_start_is_its_card_till_a_retry_starts_it() {
    let tries = Rc::new(Cell::new(0));
    let t = tries.clone();
    let mut w = W::new(Pdfs::with_start(move |work| {
        t.set(t.get() + 1);
        if t.get() == 1 {
            return Err(io::Error::other("no"));
        }
        Service::start_with(
            config("fake:ok"),
            Duration::from_secs(60),
            Reaper::new(Duration::from_secs(2)),
            Budget::new(1 << 40),
            Budget::new(1 << 40),
            work,
        )
    }));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    w.frame();
    assert_eq!((w.p.card(1), tries.get()), (Some(Card::NoStart), 1));
    w.p.retry(1, &mut w.o.wire.store);
    assert_eq!(w.p.card(1), Some(Card::Opening));
    w.settle();
    assert_eq!(tries.get(), 2);
    assert!(matches!(w.p.doc(1), Some(Ok(_))));
}

/// P3b-1c-3: a page whose render failed says so, and isn't asked for again
/// by a repaint; Retry drops its record in the service and forgets it, and
/// it's asked for again: the helper's second Render answers.
#[test]
fn a_broken_page_says_why_till_a_retry_asks_again() {
    let mut w = paged("fake:render_fails_once");
    let plan = w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!((w.p.broke(1, 0), w.p.broke(1, 1), w.p.broke(2, 0)), (Some(Broke::Failed), None, None));
    w.draw(1, PORT, SHARE);
    assert_eq!(w.p.outstanding(), 0, "not by a repaint");
    w.p.retry(1, &mut w.o.wire.store);
    assert_eq!(w.p.broke(1, 0), None, "forgotten");
    assert_eq!(w.p.card(1), None, "its document untouched");
    w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!(w.p.held(1), plan, "asked again, its record dropped: rendered");
}

/// P3b-1c-3: past the window's respawns, its pages say rendering is
/// paused (not that they couldn't be rendered).
#[test]
fn a_page_while_rendering_is_paused_says_so() {
    let mut cfg = config("fake:render_abort");
    cfg.respawns = 1;
    let mut w = W::new(start_cfg(cfg));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    w.settle();
    w.land_all();
    let plan = w.draw(1, PORT, SHARE);
    assert_eq!(plan.len(), 2);
    w.land_all();
    assert_eq!((w.p.broke(1, 0), w.p.broke(1, 1)), (Some(Broke::Failed), Some(Broke::Failed)), "its helper failed");
    w.moved(1, |pl| pl.column.zoom_to(pl.port, pl.spot, Some(2.), (400., 0.)));
    w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!(w.p.broke(1, 0), Some(Broke::Paused), "one failure a minute: paused");
}

/// R230-01: a page that holds a raster and whose replacement failed keeps
/// it, and its failure is the page's: its helper's abort, then, past the
/// window's respawns, its pause. Neither is asked for again by a repaint;
/// Retry asks again, and the replacement lands.
#[test]
fn a_failed_replacement_keeps_the_raster_it_had_and_says_why() {
    let mark = crate::pdf_test_roles::Mark::new("replace");
    let mut cfg = config(mark.role("marked_abort"));
    cfg.respawns = 1;
    let mut w = W::new(start_cfg(cfg));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    w.settle();
    w.land_all();
    let fit = w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!(w.p.held(1), fit);
    let had = |w: &W| w.p.raster(1, 0).map(|h| h.ask);
    mark.set();
    // Half its scale: its helper aborts on it.
    w.moved(1, |pl| pl.column.scaled(pl.port, pl.spot, 0.5, (400., 0.)));
    let half = w.draw(1, PORT, SHARE);
    assert_ne!(half, fit);
    w.land_all();
    assert_eq!((w.p.broke(1, 0), had(&w)), (Some(Broke::Failed), Some(fit[0])), "its helper failed; the raster it had, kept");
    w.draw(1, PORT, SHARE);
    assert_eq!(w.p.outstanding(), 0, "not asked again by a repaint");
    // Half again: past the window's respawns, paused.
    w.moved(1, |pl| pl.column.scaled(pl.port, pl.spot, 0.5, (400., 0.)));
    let quarter = w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!((w.p.broke(1, 0), had(&w)), (Some(Broke::Paused), Some(fit[0])), "paused; still the raster it had");
    mark.clear();
    w.p.retry(1, &mut w.o.wire.store);
    assert_eq!(w.p.broke(1, 0), None, "forgotten");
    w.draw(1, PORT, SHARE);
    w.land_all();
    assert_eq!(w.p.held(1), quarter, "asked again: replaced");
    assert_eq!(w.p.broke(1, 0), None);
}

/// P3b-1c-3, R230-02 (§4.4): a document's own notes are its Doc's flags;
/// a page's, its raster's with the document-wide ones (bits 0–5) any
/// raster of it has said. A page's own go with its raster: another page
/// doesn't say them, and its replacement's replace them. None before
/// it's answered, nor while a page holds no raster.
#[test]
fn a_pages_notes_are_its_rasters_with_the_documents_fonts() {
    use crate::pdf_proto::{P_ANNOT_NOT_DRAWN, P_CJK_JAPAN1, P_IMAGE_FAILED};
    use crate::pdf_test_roles::{NOTES_DOC, notes_page};
    let mut w = W::new(start("fake:notes"));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    assert_eq!(w.p.notes(1), None, "not answered");
    w.settle();
    w.land_all();
    let pages = |w: &W| (0..3).map(|i| w.p.page_notes(1, i)).collect::<Vec<u32>>();
    assert_eq!((w.p.notes(1), pages(&w)), (Some(NOTES_DOC), vec![0, 0, 0]), "its Doc's; no raster yet");
    assert_eq!(w.draw(1, PORT, SHARE).len(), 3);
    w.land_all();
    assert_eq!((notes_page(0, 1), notes_page(1, 1), notes_page(2, 1)), (P_CJK_JAPAN1, P_IMAGE_FAILED, 0));
    assert_eq!(
        pages(&w),
        [P_CJK_JAPAN1, P_IMAGE_FAILED | P_CJK_JAPAN1, P_CJK_JAPAN1],
        "page 1's own its own; page 0's font the document's"
    );
    // Drawn again at another scale: page 1's replacement says otherwise.
    w.moved(1, |pl| pl.column.scaled(pl.port, pl.spot, 1.5, (400., 0.)));
    assert!(w.draw(1, PORT, SHARE).iter().any(|a| a.page == 1));
    w.land_all();
    assert_eq!(notes_page(1, 2), P_ANNOT_NOT_DRAWN);
    assert_eq!(w.p.page_notes(1, 1), P_ANNOT_NOT_DRAWN | P_CJK_JAPAN1, "its replacement's, not its old raster's");
    assert_eq!(w.p.notes(1), Some(NOTES_DOC));
    assert_eq!((w.p.notes(2), w.p.page_notes(2, 0)), (None, 0));
}

/// P3b-1c-3: a failed document's notes are none.
#[test]
fn a_failed_documents_notes_are_none() {
    let mut w = W::new(start("fake:password"));
    let ks = w.session("s", vec![pdf(3000, 1)]);
    w.open(1, "s", ks[0], true);
    w.settle();
    assert_eq!(w.p.card(1), Some(Card::Failed(PdfError::Doc(crate::pdf_proto::Code::Password))));
    assert_eq!(w.p.notes(1), None);
}
