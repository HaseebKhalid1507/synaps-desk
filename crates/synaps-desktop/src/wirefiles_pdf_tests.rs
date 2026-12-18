//! A wire PDF's byte source in the window's one ledger (`p3b-source.md`
//! §§1–3, §5; P3b-1b slice 1): admitted by its capacity and held as that
//! allocation, evicting only PDFs; ordered first among a file's victims;
//! pinned while lent, on every removal path; a lend's release waking the
//! window's sweep.

use std::collections::HashSet;
use std::sync::{Arc, Weak};

use synaps_client::retained::ENTRY_COST;
use synaps_client::transcript::capture::{Admission, Provenance as Prov, Refused};

use super::*;

fn lineage(session: &str) -> Lineage {
    Lineage { endpoint: "unix:/run/synaps/daemon.sock".into(), session: session.into(), history_gen: 0 }
}

/// Base64-ish text of `len` characters in an allocation of `cap`.
fn src(len: usize, cap: usize) -> String {
    let mut s = String::with_capacity(cap);
    s.extend(std::iter::repeat_n('A', len));
    s
}

/// A PDF of `len` characters held by a row of `owner`'s.
fn pdf(s: &mut SourceStore, owner: &Lineage, len: usize) -> SourceId {
    s.admit_pdf(src(len, len), owner).expect("room")
}

/// A text payload of `len` bytes held by a row of `owner`'s.
fn text(s: &mut SourceStore, owner: &Lineage, len: usize) -> SourceId {
    assert_eq!(s.admit(len, Prov::ReadResult), Admission::Keep);
    let id = s.hold(vec!["x".repeat(len).into()], owner);
    s.settle();
    id
}

/// What a PDF of `len` characters is charged.
fn charged(len: usize) -> usize {
    len + PDF_ENTRY_COST
}

/// Its sums hold: held is every source's bytes, PDFs within their cap and
/// the whole within its.
fn sums(s: &SourceStore) {
    assert_eq!(s.held(), s.summed());
    let pdfs: usize = s.sources.values().filter(|x| x.is_pdf()).map(|x| x.bytes).sum();
    assert_eq!(s.pdfs(), pdfs);
    assert!(s.pdfs() <= s.pdf_budget, "{} PDF bytes over {}", s.pdfs(), s.pdf_budget);
    assert!(s.used() <= s.budget);
}

/// A lend's bytes, watched without pinning them.
fn watch(l: &Lend) -> Weak<String> {
    Arc::downgrade(l.src.as_ref().expect("lent"))
}

#[test]
fn a_pdf_is_admitted_by_its_capacity_and_held_as_that_allocation() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 50_000, 1000);
    // A fold's text admitted and not yet held: its reservation stays its.
    assert_eq!(s.admit(10, Prov::ReadResult), Admission::Keep);
    let base64 = src(100, 3000);
    let (at, cap) = (base64.as_ptr(), base64.capacity());
    let id = s.admit_pdf(base64, &l).expect("room");
    // Its capacity, not its length, and its entry's cost.
    assert_eq!((s.used(), s.pdfs()), (10 + cap + PDF_ENTRY_COST, cap + PDF_ENTRY_COST));
    s.settle();
    assert_eq!(s.used(), cap + PDF_ENTRY_COST);
    sums(&s);
    // Lent, it's that allocation: nothing was copied.
    let lend = s.lend_pdf(id).expect("kept");
    assert_eq!((lend.text().as_ptr(), lend.text().len()), (at, 100));
    drop(lend);
    // Opaque to text: no text to get or borrow, nothing borrowed.
    assert!(s.get(id).is_none());
    assert!(s.borrow(id).is_none());
    assert!(s.borrow_all(&[id]).is_none());
    assert_eq!(s.borrowed(id), Some(0));
    // A text source isn't lent; a source let go of isn't either.
    let t = text(&mut s, &l, 10);
    assert!(s.lend_pdf(t).is_none());
    s.drop_row(id);
    assert!(!s.contains(id) && s.lend_pdf(id).is_none());
    assert_eq!(s.take_dead_pdfs(), vec![id]);
    assert_eq!(s.pdfs(), 0);
    sums(&s);
}

#[test]
fn a_pdf_refused_evicts_nothing_and_holds_nothing() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 50_000, 1000);
    s.set_pdf_max(10_000);
    let (old, new) = (pdf(&mut s, &l, 3000), pdf(&mut s, &l, 3000));
    let pin = s.lend_pdf(new).expect("kept");
    let before = s.used();
    // Room only by evicting the lent one too: refused, nothing evicted.
    assert_eq!(s.admit_pdf(src(6000, 6000), &l), Err(Refused::NoRoom));
    assert!(s.contains(old) && s.contains(new));
    assert_eq!(s.used(), before);
    assert!(s.take_dead_pdfs().is_empty());
    // Exactly what evicting the unpinned one makes: admitted.
    assert!(s.admit_pdf(src(3000, 3000), &l).is_ok());
    assert!(!s.contains(old) && s.contains(new));
    assert_eq!(s.take_dead_pdfs(), vec![old]);
    sums(&s);
    // Over the cap by itself: refused, evicting nothing.
    let at = s.used();
    assert_eq!(s.admit_pdf(src(10_000 - PDF_ENTRY_COST + 1, 0), &l), Err(Refused::NoRoom));
    assert_eq!(s.used(), at);
    drop(pin);
}

#[test]
fn a_pdfs_admission_evicts_only_pdfs_and_an_outputs_never_does() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(12_000, 12_000, 4000);
    let file = text(&mut s, &l, 2000);
    let a = pdf(&mut s, &l, 1000);
    let b = pdf(&mut s, &l, 1000);
    // 6048 held: 6024 more is over by 72. A file is the general order's
    // victim but not a PDF's: the oldest PDF goes.
    let c = pdf(&mut s, &l, 5000);
    assert!(s.contains(file) && !s.contains(a) && s.contains(b) && s.contains(c));
    sums(&s);
    // More than evicting every PDF can make, inside the whole: refused,
    // the file never evicted for it.
    let at = s.used();
    assert_eq!(s.admit_pdf(src(10_000, 10_000), &l), Err(Refused::NoRoom));
    assert!(s.contains(file) && s.contains(b) && s.contains(c));
    assert_eq!(s.used(), at);
    // An output's admission evicts only outputs: with none, refused, the
    // PDFs kept.
    assert!(!s.admit_output(s.budget - s.used() + 1));
    assert!(s.contains(b) && s.contains(c));
    sums(&s);
}

#[test]
fn a_files_admission_takes_pdfs_then_outputs_then_files_within_each_class() {
    let cached = lineage("cached");
    let mut s = SourceStore::with_caps(100_000, 100_000, 10_000);
    // Rows of a cached session (one class), made file, output, PDF: age
    // alone would take the file first.
    let file = text(&mut s, &cached, 4000);
    assert!(s.admit_output(4000));
    let output = s.hold_output("y".repeat(4000 - ENTRY_COST).into(), 4000, &cached);
    s.settle();
    let pdf_row = pdf(&mut s, &cached, 4000 - PDF_ENTRY_COST);
    // A lower class goes before any of them, whatever its type.
    let orphan = text(&mut s, &cached, 4000);
    s.open(orphan, false);
    s.close(orphan, false);
    s.drop_row(orphan);
    s.budget = s.used();
    let mut gone = Vec::new();
    for _ in 0..4 {
        assert_eq!(s.admit(4000, Prov::ReadResult), Admission::Keep);
        let next = s.hold(vec!["z".repeat(4000).into()], &cached);
        s.settle();
        // What came in is a row with a tab now, so it isn't next.
        s.open(next, false);
        gone.push([orphan, pdf_row, output, file].into_iter().find(|id| !s.contains(*id) && !gone.contains(id)).expect("one went"));
        sums(&s);
    }
    assert_eq!(gone, vec![orphan, pdf_row, output, file]);
    assert_eq!(s.take_dead_pdfs(), vec![pdf_row]);
}

#[test]
fn lent_shown_and_tabbed_pdfs_are_never_evicted_and_count_against_the_cap() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 100_000, 1000);
    s.set_pdf_max(3 * charged(1000));
    let lent = pdf(&mut s, &l, 1000);
    let shown = pdf(&mut s, &l, 1000);
    let tabbed = pdf(&mut s, &l, 1000);
    let lend = s.lend_pdf(lent).expect("kept");
    assert!(s.open(shown, true));
    assert!(s.open(tabbed, false));
    // Their bytes are the cap's: the next PDF is refused, none evicted.
    assert_eq!(s.pdfs(), 3 * charged(1000));
    assert_eq!(s.admit_pdf(src(10, 10), &l), Err(Refused::NoRoom));
    // Nor does a file's admission take them.
    s.budget = s.used();
    assert_eq!(s.admit(10, Prov::ReadResult), Admission::Refuse(Refused::NoRoom));
    s.trim_orphans();
    assert!(s.contains(lent) && s.contains(shown) && s.contains(tabbed));
    assert!(s.take_dead_pdfs().is_empty());
    drop(lend);
}

#[test]
fn orphan_pdfs_are_trimmed_within_the_keep() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 2 * charged(1000), 1000);
    let ids: Vec<SourceId> = (0..4).map(|_| pdf(&mut s, &l, 1000)).collect();
    for &id in &ids {
        s.open(id, false);
        s.close(id, false);
    }
    s.drop_rows(&l, &HashSet::new());
    // Opened this run: orphans, the oldest let go past the keep.
    assert_eq!(ids.iter().map(|id| s.contains(*id)).collect::<Vec<_>>(), vec![false, false, true, true]);
    assert_eq!(s.orphans(), 2 * charged(1000));
    let mut dead = s.take_dead_pdfs();
    dead.sort();
    assert_eq!(dead, ids[..2].to_vec());
    sums(&s);
}

#[test]
fn a_lent_pdf_stays_on_every_removal_path() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 0, 100_000);
    s.set_pdf_max(2 * charged(1000));
    let id = pdf(&mut s, &l, 1000);
    let other = pdf(&mut s, &l, 1000);
    let lend = s.lend_pdf(id).expect("kept");
    let bytes = watch(&lend);
    // Its row let go (never opened, no tab): kept, an orphan, over a keep
    // of nothing.
    s.drop_row(id);
    s.drop_rows(&l, &HashSet::from([other]));
    s.sweep();
    s.trim_orphans();
    s.give_back(id);
    assert!(s.contains(id));
    // A PDF's admission and a file's can't make room with it.
    assert_eq!(s.admit_pdf(src(2000, 2000), &l), Err(Refused::NoRoom));
    assert!(s.contains(other));
    s.budget = s.used();
    assert_eq!(s.admit(charged(1000) + 1, Prov::ReadResult), Admission::Refuse(Refused::NoRoom));
    // Nor does evicting it by name.
    s.evict(id);
    assert!(s.contains(id));
    assert_eq!(s.orphans(), charged(1000));
    assert!(s.take_dead_pdfs().is_empty());
    sums(&s);
    // Released: its wake sweeps it.
    drop(lend);
    assert!(bytes.upgrade().is_some(), "the ledger's own hold");
    assert_eq!(s.woken().try_recv(), Ok(()));
    s.sweep();
    assert!(!s.contains(id) && bytes.upgrade().is_none());
    assert_eq!(s.take_dead_pdfs(), vec![id]);
    assert!(s.contains(other));
    sums(&s);
}

#[test]
fn the_last_release_alone_sweeps_and_trims_coalesced() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, charged(1000), 1000);
    let woken = s.woken();
    let ids: Vec<SourceId> = (0..4).map(|_| pdf(&mut s, &l, 1000)).collect();
    let lends: Vec<Lend> = ids.iter().map(|&id| s.lend_pdf(id).expect("kept")).collect();
    // Two opened this run, two not: their rows go while they're lent.
    for &id in &ids[2..] {
        s.open(id, false);
        s.close(id, false);
    }
    s.drop_rows(&l, &HashSet::new());
    assert!(ids.iter().all(|id| s.contains(*id)));
    assert_eq!(s.orphans(), 4 * charged(1000), "over the keep while pinned");
    // Released on a worker's thread: one wake, the rest coalesced, and
    // nothing blocked.
    let bytes: Vec<Weak<String>> = lends.iter().map(watch).collect();
    std::thread::spawn(move || drop(lends)).join().expect("released");
    assert_eq!(woken.len(), 1);
    assert_eq!(woken.try_recv(), Ok(()));
    // The wake alone: the never-opened ones go, the opened ones are
    // trimmed to the keep, oldest first.
    s.sweep();
    assert_eq!(ids.iter().map(|id| s.contains(*id)).collect::<Vec<_>>(), vec![false, false, false, true]);
    assert_eq!(s.orphans(), charged(1000));
    let mut dead = s.take_dead_pdfs();
    dead.sort();
    assert_eq!(dead, ids[..3].to_vec());
    assert_eq!(bytes.iter().map(|b| b.upgrade().is_some()).collect::<Vec<_>>(), vec![false, false, false, true]);
    sums(&s);
}

#[test]
fn a_release_sweeps_only_what_nothing_holds_within_the_keep() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 100_000, 1000);
    let ids: Vec<SourceId> = (0..4).map(|_| pdf(&mut s, &l, 1000)).collect();
    let mut lends: Vec<Lend> = ids.iter().map(|&id| s.lend_pdf(id).expect("kept")).collect();
    // Never opened; opened this run; in a background tab; never opened
    // and still lent. Their rows go while they're lent.
    s.open(ids[1], false);
    s.close(ids[1], false);
    s.open(ids[2], false);
    s.drop_rows(&l, &HashSet::new());
    let still = lends.pop().expect("four");
    drop(lends);
    assert_eq!(s.woken().try_recv(), Ok(()));
    // Well within the keep: only what nothing holds goes.
    s.sweep();
    assert_eq!(ids.iter().map(|id| s.contains(*id)).collect::<Vec<_>>(), vec![false, true, true, true]);
    assert_eq!(s.take_dead_pdfs(), vec![ids[0]]);
    drop(still);
    s.sweep();
    assert!(!s.contains(ids[3]));
    sums(&s);
}

#[test]
fn a_lend_outlives_its_window_and_wakes_no_one() {
    let l = lineage("s1");
    let mut s = SourceStore::with_caps(100_000, 50_000, 1000);
    let id = pdf(&mut s, &l, 1000);
    let lend = s.lend_pdf(id).expect("kept");
    let bytes = watch(&lend);
    drop(s);
    // The window is gone: its bytes live as long as the lend, no longer.
    assert_eq!(lend.text().len(), 1000);
    std::thread::spawn(move || drop(lend)).join().expect("released");
    assert!(bytes.upgrade().is_none());
}

#[test]
fn the_ledger_with_pdfs_keeps_its_sums() {
    let lines = [lineage("a"), lineage("b")];
    let mut next = {
        let mut x = 0x9e37_79b9_u64;
        move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        }
    };
    for round in 0..20 {
        let mut s = SourceStore::with_caps(40_000, 10_000, 4000);
        s.set_pdf_max(20_000);
        s.set_shown(&lines[0].endpoint, &lines[0].session, true);
        let mut ids: Vec<SourceId> = Vec::new();
        let mut lends: Vec<(SourceId, Lend)> = Vec::new();
        let mut shown: Vec<SourceId> = Vec::new();
        for step in 0..400 {
            let owner = &lines[(next() % 2) as usize];
            match next() % 10 {
                0 | 1 => {
                    let len = (next() % 6000) as usize;
                    let cap = len + (next() % 2000) as usize;
                    if let Ok(id) = s.admit_pdf(src(len, cap), owner) {
                        ids.push(id);
                    }
                }
                2 => {
                    let len = (next() % 3000) as usize + 1;
                    if s.admit(len, Prov::ReadResult) == Admission::Keep {
                        ids.push(s.hold(vec!["t".repeat(len).into()], owner));
                    }
                    s.settle();
                }
                3 if !ids.is_empty() => {
                    let id = ids[(next() as usize) % ids.len()];
                    if let Some(lend) = s.lend_pdf(id) {
                        lends.push((id, lend));
                    }
                }
                4 if !lends.is_empty() => {
                    let at = (next() as usize) % lends.len();
                    drop(lends.swap_remove(at));
                    if s.woken().try_recv().is_ok() {
                        s.sweep();
                    }
                }
                5 if !ids.is_empty() => {
                    let id = ids[(next() as usize) % ids.len()];
                    let on = next() % 2 == 0;
                    if s.open(id, on) && on {
                        shown.push(id);
                    }
                }
                6 if !shown.is_empty() => {
                    let id = shown.swap_remove((next() as usize) % shown.len());
                    s.close(id, true);
                }
                7 if !ids.is_empty() => s.drop_row(ids[(next() as usize) % ids.len()]),
                8 => s.drop_rows(owner, &HashSet::new()),
                _ => s.sweep(),
            }
            sums(&s);
            for (id, _) in &lends {
                assert!(s.contains(*id), "round {round} step {step}: a lent source evicted");
            }
            for id in &shown {
                assert!(s.contains(*id), "round {round} step {step}: a shown source evicted");
            }
            let dead = s.take_dead_pdfs();
            assert!(dead.iter().all(|id| !s.contains(*id)));
        }
        drop(lends);
        s.sweep();
        sums(&s);
    }
}
