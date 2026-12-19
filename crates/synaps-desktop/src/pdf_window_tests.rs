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
use crate::pdf_host::{Budget, Job, Retire, Status};
use crate::pdf_test_roles::config;
use crate::tabs::{FileMode, FileTab, Target};
use crate::wirefiles::{FILE_PAYLOAD_MAX, FILE_SOURCE_BYTES, PDF_ENTRY_COST, PDF_SOURCE_BYTES, PdfState};

/// The bound's terms (§6): sources alive at most, and jobs outstanding.
const L: usize = PDF_SOURCE_BYTES / PDF_ENTRY_COST;
const J: usize = PDF_JOBS_MAX;

fn start(role: &'static str) -> Pdfs {
    Pdfs::with_start(move |work| {
        Service::start_with(
            config(role),
            Duration::from_secs(60),
            Reaper::new(Duration::from_secs(2)),
            Budget::new(1 << 40),
            Budget::new(1 << 40),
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

/// A window: its open files, its viewers, and its file tabs (each's file
/// and whether it's on screen).
struct W {
    o: OpenFiles,
    p: Pdfs,
    tabs: HashMap<u64, (FileTab, bool)>,
}

impl W {
    fn new(p: Pdfs) -> W {
        W { o: OpenFiles::default(), p, tabs: HashMap::new() }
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
        self.p.frame(&pdfs, &mut self.o.wire.store, &self.o.wire.work);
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
            self.p.frame(&pdfs, &mut self.o.wire.store, &self.o.wire.work);
            if self.p.unanswered() == 0 && self.p.outstanding() == 0 {
                return;
            }
            assert!(self.p.outstanding() > 0, "{} unanswered, nothing asked", self.p.unanswered());
            self.drain();
        }
        panic!("not settled in {rounds} frames: {} unanswered, {} outstanding", self.p.unanswered(), self.p.outstanding());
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
