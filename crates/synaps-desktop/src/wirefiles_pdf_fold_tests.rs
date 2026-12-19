//! A wire PDF's fold and its first check (`p3b-source.md` §4, §7's floor;
//! P3b-1b slice 2): taken from its message as that allocation and admitted
//! before anything else of it, nothing decoded on the UI thread; checked
//! once off it, landing only as its document's current check on the
//! source it was queued for; forgotten at or below its lineage's floor,
//! whatever its print; let go of on any path, said, and nothing listed
//! past the next look.

use std::collections::HashSet;

use serde_json::{Value, json};
use synaps_client::transcript::capture::Refused;
use synaps_client::transcript::docs::{self, DocKey};

use super::*;

const CWD: &str = "/w";

fn lineage(session: &str, history_gen: u64) -> Lineage {
    Lineage { endpoint: "unix:/run/synaps/daemon.sock".into(), session: session.into(), history_gen }
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() { A[((v >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A PDF's base64: `n` bytes (at least its magic), `seed` its filler.
fn pdf(n: usize, seed: u32) -> String {
    let mut b = b"%PDF-1.7\n".to_vec();
    let mut x = seed.wrapping_mul(0x9e37_79b9) | 1;
    while b.len() < n {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        b.push(x as u8);
    }
    // Held by its capacity: no more than its length.
    let mut s = b64(&b);
    s.shrink_to_fit();
    s
}

/// A user message with one PDF per `data`.
fn msg(data: &[&str]) -> Value {
    let content: Vec<Value> = data
        .iter()
        .enumerate()
        .map(|(i, d)| json!({"type": "document", "title": format!("d{i}.pdf"), "source": {"type": "base64", "media_type": "application/pdf", "data": d}}))
        .collect();
    json!({"role": "user", "content": content})
}

/// Message `m`'s documents' keys, at its place `at`.
fn keys(m: &Value, at: u64) -> Vec<DocKey> {
    docs::chips(m["content"].as_array().expect("blocks"), at).into_iter().map(|c| c.key).collect()
}

/// Its document's state as recorded (not as [`Wire::doc`] reads it).
fn state(w: &Wire, l: &Lineage, k: &DocKey) -> Option<PdfState> {
    w.files.get(&l.session_key()).filter(|f| f.lineage == *l)?.docs.get(k)?.pdf
}

fn pending(w: &Wire, l: &Lineage, k: &DocKey) -> SourceId {
    match state(w, l, k) {
        Some(PdfState::Pending(id)) => id,
        other => panic!("not pending: {other:?}"),
    }
}

fn floor(w: &Wire, l: &Lineage) -> Option<(u64, u32)> {
    w.files[&l.session_key()].pdf_floor
}

/// The PDFs the ledger holds.
fn held(w: &Wire) -> HashSet<SourceId> {
    w.store.sources.iter().filter(|(_, s)| s.is_pdf()).map(|(id, _)| *id).collect()
}

/// After a fold or a check: nothing the ledger let go of waits to be said,
/// and no check is queued for a source it doesn't hold.
fn settled(w: &Wire) {
    assert!(w.store.dead_pdfs.is_empty(), "{} PDFs let go of, unsaid", w.store.dead_pdfs.len());
    assert!(w.doc_jobs.pdfs.keys().chain(w.doc_jobs.pdf_runs.keys()).all(|&id| w.store.contains(id)), "a check for a source let go of");
    assert!(w.doc_jobs.busy() <= DOC_JOBS_MAX);
    assert!(w.work.queued() <= w.doc_jobs.pdfs.len() + w.doc_jobs.inputs.len() + w.doc_jobs.copies.len());
}

/// §4 step 2: the `String` is moved out of its message and held as that
/// allocation, charged by its capacity; the UI thread decodes no more than
/// its chip's first bytes. Its check reads it whole, once, off it.
#[test]
fn a_pdf_is_taken_from_its_message_as_that_allocation_and_read_only_by_its_check() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let mut h = vec![msg(&[&pdf(30_000, 1)])];
    let at = h[0]["content"][0]["source"]["data"].as_str().unwrap().as_ptr();
    let k = keys(&h[0], 0)[0];
    let before = docs::decoded_here();
    w.fold(&l, CWD, &mut h, None);
    let here = docs::decoded_here() - before;
    assert!(here <= 64, "the UI thread decoded {here} bytes: its chip's first bytes only, never its 30,000");
    assert_eq!(h[0]["content"][0]["source"]["data"], "", "taken from its message");
    let id = pending(&w, &l, &k);
    let Body::Pdf(src) = &w.store.sources[&id].body else { panic!("a PDF") };
    assert_eq!(src.as_ptr(), at, "that allocation: nothing copied");
    assert_eq!(w.store.pdfs(), src.capacity() + PDF_ENTRY_COST);
    assert!(!w.store.sources[&id].pinned(), "pending: nothing pins it");
    assert_eq!(w.work.queued(), 1);
    settled(&w);
    assert_eq!(w.run_doc_jobs(), 1);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Valid(id)));
    let d = w.doc(&l, &k).unwrap();
    assert_eq!(d.pdf, Some(PdfState::Valid(id)), "read as held");
    assert!(d.sum.is_some());
    assert!(w.store.contains(id) && w.doc_jobs.pdfs.is_empty());
    assert!(w.doc_jobs.pdf_runs.is_empty() && w.doc_jobs.pdf_running == 0, "its slot back as its worker ended");
    settled(&w);
}

/// §3, §4 step 3: pending checks pin nothing, so with more PDF bytes than
/// fit, folded one message at a time with no check run between, the newest
/// survive; every one let go of ends `Evicted`, never `Pending`, its check
/// dropped unrun; what was let go of is said by each fold.
#[test]
fn more_pdf_bytes_than_fit_folded_with_no_check_between_keep_the_newest() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h: Vec<Value> = (0..6).map(|i| msg(&[&pdf(3000, i)])).collect();
    let len = h[0]["content"][0]["source"]["data"].as_str().unwrap().len();
    w.store.set_pdf_max(3 * (len + PDF_ENTRY_COST) + len / 2);
    let ks: Vec<DocKey> = h.iter().enumerate().map(|(i, m)| keys(m, i as u64)[0]).collect();
    for m in &h {
        w.fold(&l, CWD, &mut [m.clone()], None);
        settled(&w);
        assert!(w.doc_jobs.pdfs.len() <= 3 && w.work.queued() <= 3);
    }
    let states: Vec<Option<PdfState>> = ks.iter().map(|k| state(&w, &l, k)).collect();
    assert!(states[..3].iter().all(|s| *s == Some(PdfState::Evicted)), "{states:?}");
    let ids: Vec<SourceId> = ks[3..].iter().map(|k| pending(&w, &l, k)).collect();
    assert_eq!(held(&w), ids.iter().copied().collect());
    assert_eq!(w.run_doc_jobs(), 3, "the evicted ones' checks never run");
    for (k, id) in ks[3..].iter().zip(&ids) {
        assert_eq!(state(&w, &l, k), Some(PdfState::Valid(*id)));
    }
    assert!(ks[..3].iter().all(|k| state(&w, &l, k) == Some(PdfState::Evicted)));
    settled(&w);
}

/// §4 step 5: invalid base64 past the chip's first bytes is found by the
/// check, and its source let go of; over [`PDF_WIRE_MAX`] it's refused at
/// its chip, never admitted; a check the work budget refuses lets its
/// source go and says so.
#[test]
fn a_pdf_checked_is_valid_or_invalid_and_one_over_its_max_is_never_admitted() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let mut bad = pdf(3000, 2).into_bytes();
    bad[1000] = b'!';
    let bad = String::from_utf8(bad).unwrap();
    // Decoded, one byte over its max: the magic, then zeros.
    let quads = PDF_WIRE_MAX / 3 + 1;
    let mut over = String::from("JVBERi0x");
    over.extend(std::iter::repeat_n('A', 4 * quads - over.len()));
    let mut h = vec![msg(&[&pdf(3000, 1), &bad, &over, &pdf(3000, 3)])];
    let ks = keys(&h[0], 0);
    assert_eq!(docs::chips(h[0]["content"].as_array().unwrap(), 0)[2].len, 3 * quads);
    w.fold(&l, CWD, &mut h, None);
    assert_eq!(state(&w, &l, &ks[2]), Some(PdfState::Refused(PdfRefused::OverMax)));
    // Moved out of its message with the others (no copy), then dropped:
    // never admitted.
    assert!(w.store.pdfs() < 4 * (4100 + PDF_ENTRY_COST), "{} PDF bytes held", w.store.pdfs());
    let (good, invalid, refused) = (pending(&w, &l, &ks[0]), pending(&w, &l, &ks[1]), pending(&w, &l, &ks[3]));
    w.pdf_refused(refused);
    assert_eq!(state(&w, &l, &ks[3]), Some(PdfState::Refused(PdfRefused::NoRoom)));
    assert!(!w.store.contains(refused), "its source let go of");
    assert_eq!(w.run_doc_jobs(), 2);
    assert_eq!(state(&w, &l, &ks[0]), Some(PdfState::Valid(good)));
    assert_eq!(state(&w, &l, &ks[1]), Some(PdfState::Invalid));
    assert!(!w.store.contains(invalid), "its source let go of");
    assert_eq!(held(&w), HashSet::from([good]));
    settled(&w);
    // A refusal for a check no longer pending changes nothing.
    w.pdf_refused(good);
    assert_eq!(state(&w, &l, &ks[0]), Some(PdfState::Valid(good)));
    assert!(w.store.contains(good));
}

/// §4 step 1: [`PDF_WIRE_MAX`] is the most kept: a PDF of exactly that
/// many bytes is taken and admitted, one byte more is refused at its chip.
#[test]
fn a_pdf_at_its_max_is_kept_and_one_byte_more_is_not() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    // The magic, then zeros: `quads` groups, the last `AA==` (one byte).
    let b64_of = |bytes: usize| {
        let quads = bytes.div_ceil(3);
        let mut s = String::from("JVBERi0x");
        s.extend(std::iter::repeat_n('A', 4 * quads - s.len()));
        s.truncate(4 * quads - (3 * quads - bytes));
        s.extend(std::iter::repeat_n('=', 3 * quads - bytes));
        s
    };
    let (at, over) = (b64_of(PDF_WIRE_MAX), b64_of(PDF_WIRE_MAX + 1));
    let mut h = vec![msg(&[&at]), msg(&[&over])];
    let chips: Vec<usize> = h.iter().enumerate().map(|(i, m)| docs::chips(m["content"].as_array().unwrap(), i as u64)[0].len).collect();
    assert_eq!(chips, [PDF_WIRE_MAX, PDF_WIRE_MAX + 1]);
    let ks = [keys(&h[0], 0)[0], keys(&h[1], 1)[0]];
    w.fold(&l, CWD, &mut h, None);
    let id = pending(&w, &l, &ks[0]);
    assert_eq!(held(&w), HashSet::from([id]));
    assert_eq!(state(&w, &l, &ks[1]), Some(PdfState::Refused(PdfRefused::OverMax)));
    assert_eq!(h[1]["content"][0]["source"]["data"].as_str().map(str::len), Some(over.len()), "never taken");
}

/// §4 step 3: past [`DOC_JOBS_MAX`] documents being read, a PDF is
/// refused before its source is admitted.
#[test]
fn past_the_jobs_max_a_pdf_is_refused_before_it_is_admitted() {
    let mut w = Wire::default();
    let data: Vec<String> = (0..600).map(|i| pdf(12, i)).collect();
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    let (a, b) = (lineage("s1", 0), lineage("s2", 0));
    w.fold(&a, CWD, &mut [msg(&refs)], None);
    let before = held(&w);
    w.fold(&b, CWD, &mut [msg(&refs)], None);
    let ks = keys(&msg(&refs), 0);
    let states: Vec<Option<PdfState>> = ks.iter().map(|k| state(&w, &b, k)).collect();
    let first = DOC_JOBS_MAX - 600;
    assert!(states[..first].iter().all(|s| matches!(s, Some(PdfState::Pending(_)))));
    assert!(states[first..].iter().all(|s| *s == Some(PdfState::Refused(PdfRefused::TooMany))), "{:?}", &states[first..first + 2]);
    assert_eq!(held(&w).len(), before.len() + first, "the refused ones never admitted");
    assert_eq!(w.run_doc_jobs(), DOC_JOBS_MAX);
    settled(&w);
}

/// §4 step 5: the worker lets go of its lend before it answers, so its
/// source may be evicted before the answer lands: then its document is
/// `Evicted`, never `Valid`, and nothing comes of the answer.
#[test]
fn a_check_whose_source_went_before_it_landed_is_evicted_never_valid() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let mut h = vec![msg(&[&pdf(3000, 1)])];
    let len = h[0]["content"][0]["source"]["data"].as_str().unwrap().len();
    let k = keys(&h[0], 0)[0];
    w.store.set_pdf_max(len + PDF_ENTRY_COST + len / 2);
    w.fold(&l, CWD, &mut h, None);
    let id = pending(&w, &l, &k);
    let Some(Ok((job, budget))) = w.work.next() else { panic!("its check") };
    assert_eq!(job, FileJob::Pdf(id));
    let lend = w.pdf_lend(id).expect("lent");
    assert_eq!(state(&w, &l, &k), Some(PdfState::Running(id)));
    // Lent: pinned, so another PDF finds no room.
    assert!(w.store.admit_pdf(pdf(3000, 9), &l).is_err());
    let read = check_pdf(lend);
    assert!(read.unread.is_none(), "it read as valid");
    // Released: another PDF's admission evicts it before the answer lands.
    let other = w.store.admit_pdf(pdf(3000, 9), &l).expect("room once it's let go of");
    assert!(!w.store.contains(id));
    // Read before it lands: what's let go of is gone, whatever's recorded.
    assert_eq!(state(&w, &l, &k), Some(PdfState::Running(id)));
    assert_eq!(w.doc(&l, &k).unwrap().pdf, Some(PdfState::Evicted));
    w.pdf_checked(id, read);
    w.work.done(&job, budget);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Evicted));
    assert_eq!(w.doc(&l, &k).unwrap().sum, None, "nothing kept of its answer");
    assert_eq!(held(&w), HashSet::from([other]));
    assert!(w.doc_jobs.pdfs.is_empty());
}

/// §4 steps 4–5: a check that starts on a source already let go of never
/// runs (its document `Evicted`); an answer that isn't its document's
/// current check (its lineage replaced) is discarded, changing nothing.
#[test]
fn a_check_starts_and_lands_only_as_its_documents_current_one() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h = vec![msg(&[&pdf(3000, 1), &pdf(3000, 2)])];
    let ks = keys(&h[0], 0);
    w.fold(&l, CWD, &mut h.clone(), None);
    let (a, b) = (pending(&w, &l, &ks[0]), pending(&w, &l, &ks[1]));
    // Let go of before its check starts: no lend, never run.
    w.store.drop_row(a);
    assert!(w.pdf_lend(a).is_none());
    assert_eq!(state(&w, &l, &ks[0]), Some(PdfState::Evicted));
    assert!(!w.doc_jobs.pdfs.contains_key(&a));
    // Running, then its lineage replaced: the answer lands on nothing.
    let lend = w.pdf_lend(b).expect("lent");
    let read = check_pdf(lend);
    let m = lineage("s1", 1);
    w.fold(&m, CWD, &mut h.clone(), None);
    let fresh = pending(&w, &m, &ks[1]);
    assert_ne!(fresh, b);
    w.pdf_checked(b, read);
    assert_eq!(state(&w, &m, &ks[1]), Some(PdfState::Pending(fresh)), "the new lineage's own check");
    assert!(!w.store.contains(b), "the old row's source let go of");
    // A lend asked again for a check no longer pending: none.
    assert!(w.pdf_lend(b).is_none());
    w.run_doc_jobs();
    assert_eq!(state(&w, &m, &ks[1]), Some(PdfState::Valid(fresh)));
    settled(&w);
}

/// A changed PDF at `at` whose key's print is above (`true`) or below the
/// one there now.
fn changed(k: DocKey, at: u64, above: bool) -> Value {
    (100..)
        .map(|seed| msg(&[&pdf(12, seed)]))
        .find(|m| {
            let h = keys(m, at)[0].hash;
            if above { h > k.hash } else { h < k.hash }
        })
        .expect("a print")
}

/// §7: past [`DOCS_MAX`], a lineage's floor is the greatest place its map
/// let go of; a PDF not in the map at or below it is forgotten, whatever
/// its print (above or below the one let go of), nothing taken or kept;
/// an unchanged replay admits, copies and evicts nothing; past the floor a
/// suffix is admitted; a new lineage has no floor.
#[test]
fn the_floor_forgets_by_place_whatever_the_print() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h: Vec<Value> = (0..DOCS_MAX + 3).map(|i| msg(&[&pdf(12, i as u32)])).collect();
    for chunk in h.chunks(512) {
        w.fold(&l, CWD, &mut chunk.to_vec(), None);
        w.run_doc_jobs();
        settled(&w);
    }
    assert_eq!(floor(&w, &l), Some((2, 0)), "messages 0–2 let go of");
    let k0 = keys(&h[0], 0)[0];
    assert!(state(&w, &l, &k0).is_none());
    let was = held(&w);
    assert_eq!(was.len(), DOCS_MAX);
    // Appends prove no replace: the first replace's copies are checked,
    // the same bytes, kept (2b); its proof now the index's.
    let k3 = keys(&h[3], 3)[0];
    let s3 = state(&w, &l, &k3);
    let used = w.store.used();
    let proved = |w: &mut Wire, r: &mut Vec<Value>| {
        let p = proof(r);
        w.replace(&l, CWD, r, Some(&p));
        w.run_doc_jobs();
    };
    proved(&mut w, &mut h.clone());
    assert_eq!((held(&w), w.store.used(), w.work.held()), (was.clone(), used, 0));
    // Unchanged and proven: nothing taken, admitted, copied or evicted.
    let p = proof(&h);
    w.replace(&l, CWD, &mut h.clone(), Some(&p));
    settled(&w);
    assert_eq!((held(&w), w.store.used(), w.work.queued()), (was.clone(), used, 0));
    assert_eq!(state(&w, &l, &k3), s3);
    assert!(state(&w, &l, &k0).is_none(), "the forgotten one stays forgotten");
    // Changed at and below the floor, with prints above and below: forgotten.
    for (at, above) in [(2, true), (2, false), (1, true), (0, false)] {
        let mut r = h.clone();
        r[at] = changed(keys(&h[at], at as u64)[0], at as u64, above);
        let k = keys(&r[at], at as u64)[0];
        let data = r[at]["content"][0]["source"]["data"].clone();
        proved(&mut w, &mut r);
        settled(&w);
        assert!(state(&w, &l, &k).is_none(), "message {at}, print above: {above}");
        assert_eq!(r[at]["content"][0]["source"]["data"], data, "never taken");
        assert_eq!((held(&w), w.store.used()), (was.clone(), used));
        assert_eq!(floor(&w, &l), Some((2, 0)));
    }
    // Past the floor: a genuine suffix, admitted (the oldest kept goes),
    // its prefix proven (else 1,024 copies would fill DOC_JOBS_MAX).
    proved(&mut w, &mut h.clone());
    let mut r = h.clone();
    r.push(msg(&[&pdf(12, 7777)]));
    let k = keys(&r[DOCS_MAX + 3], (DOCS_MAX + 3) as u64)[0];
    let p = proof(&r);
    w.replace(&l, CWD, &mut r, Some(&p));
    let id = pending(&w, &l, &k);
    assert!(!was.contains(&id));
    assert_eq!(floor(&w, &l), Some((3, 0)), "raised, monotone");
    settled(&w);
    // A new lineage: no floor; message 0 is admitted again.
    let m = lineage("s1", 1);
    w.fold(&m, CWD, &mut h[..1].to_vec(), None);
    assert_eq!(floor(&w, &m), None);
    pending(&w, &m, &k0);
    settled(&w);
}

/// §5, Shady #206 ruling 3: a lend let go of after its source's row went
/// wakes the window, whose sweep lets it go; its document says so; and
/// what the ledger lists of what it let go of is emptied by that look.
#[test]
fn a_release_after_its_row_went_is_swept_and_said() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let mut h = vec![msg(&[&pdf(3000, 1)])];
    let k = keys(&h[0], 0)[0];
    w.fold(&l, CWD, &mut h, None);
    w.run_doc_jobs();
    let Some(PdfState::Valid(id)) = state(&w, &l, &k) else { panic!("valid") };
    let woken = w.store.woken();
    // Its check's own release, already looked at.
    while woken.try_recv().is_ok() {}
    let lend = w.store.lend_pdf(id).expect("lent");
    w.store.drop_row(id);
    assert!(w.store.contains(id), "lent: never let go of");
    w.released();
    assert!(w.store.contains(id), "a sweep while it's lent lets nothing go");
    assert!(woken.try_recv().is_err());
    drop(lend);
    assert!(woken.try_recv().is_ok(), "its release woke the window");
    w.released();
    assert!(!w.store.contains(id));
    assert_eq!(state(&w, &l, &k), Some(PdfState::Evicted), "said");
    settled(&w);
    // Every path lists what it let go of for one look, no more.
    for i in 0..50u32 {
        let id = w.store.admit_pdf(pdf(300, i), &l).expect("room");
        w.store.drop_row(id);
        if i % 10 == 9 {
            w.settle_pdfs();
            assert!(w.store.dead_pdfs.is_empty());
        }
        assert!(w.store.dead_pdfs.len() <= 10);
    }
}

/// A user message with one text document per `text`.
fn texts(text: &[&str]) -> Value {
    let content: Vec<Value> = text
        .iter()
        .enumerate()
        .map(|(i, t)| json!({"type": "document", "title": format!("t{i}.txt"), "source": {"type": "text", "media_type": "text/plain", "data": t}}))
        .collect();
    json!({"role": "user", "content": content})
}

/// §4 step 3: [`DOC_JOBS_MAX`] counts every document being read, text
/// ones waiting and running too.
#[test]
fn the_jobs_max_counts_text_reads_waiting_and_running() {
    let mut w = Wire::default();
    w.fold(&lineage("s1", 0), CWD, &mut [texts(&["a"; 10])], None);
    let Some(Ok((job, budget))) = w.work.next() else { panic!("a read") };
    let FileJob::Doc(id) = job else { panic!("a text read") };
    let running = w.doc_input(id).expect("its input");
    assert_eq!((w.doc_jobs.inputs.len(), w.doc_jobs.running), (9, 1));
    let data: Vec<String> = (0..1020).map(|i| pdf(12, i)).collect();
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    let b = lineage("s2", 0);
    let m = msg(&refs);
    let ks = keys(&m, 0);
    w.fold(&b, CWD, &mut [m], None);
    let pending = ks.iter().filter(|k| matches!(state(&w, &b, k), Some(PdfState::Pending(_)))).count();
    assert_eq!(pending, DOC_JOBS_MAX - 9 - 1);
    drop(running);
    w.work.done(&job, budget);
}

/// A replace whose history no longer carries a PDF lets its record and its
/// source go.
#[test]
fn a_pdf_no_longer_in_a_replaced_history_goes() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h = vec![msg(&[&pdf(3000, 1)]), msg(&[&pdf(3000, 2)])];
    let ks = [keys(&h[0], 0)[0], keys(&h[1], 1)[0]];
    w.fold(&l, CWD, &mut h.clone(), None);
    w.run_doc_jobs();
    let Some(PdfState::Valid(gone)) = state(&w, &l, &ks[1]) else { panic!("valid") };
    w.replace(&l, CWD, &mut h[..1].to_vec(), None);
    // The other's copy, unproven, checked: the same (2b).
    w.run_doc_jobs();
    assert!(state(&w, &l, &ks[1]).is_none(), "its record gone");
    assert!(!w.store.contains(gone), "its source let go of");
    assert!(matches!(state(&w, &l, &ks[0]), Some(PdfState::Valid(_))), "the other carried");
    settled(&w);
}

/// A lineage replaced while its reads wait: their jobs leave the queue,
/// a check's too when its source outlives its record (held by a stray
/// lend here), so nothing queued is for a document no longer there.
#[test]
fn a_lineage_replaced_takes_its_waiting_reads_and_checks_off_the_queue() {
    let mut w = Wire::default();
    let mut m = texts(&["one\n"]);
    m["content"].as_array_mut().unwrap().push(msg(&[&pdf(3000, 1)])["content"][0].clone());
    let ks = keys(&m, 0);
    let l = lineage("s1", 0);
    w.fold(&l, CWD, &mut [m], None);
    let id = pending(&w, &l, &ks[1]);
    assert_eq!(w.work.queued(), 2, "its text's read and its PDF's check");
    let stray = w.store.lend_pdf(id).expect("held");
    w.fold(&lineage("s1", 1), CWD, &mut [], None);
    assert!(w.store.contains(id), "pinned by the stray lend");
    assert!(w.doc_jobs.pdfs.is_empty() && w.doc_jobs.inputs.is_empty());
    assert_eq!(w.work.queued(), 0, "neither waits any more");
    drop(stray);
    w.released();
    assert!(!w.store.contains(id));
    settled(&w);
}

// ── one cap, both admissions, a check's actual lifetime (Shady R209-01) ─

/// `n` PDFs of `session`, folded as one message, none checked.
fn many(w: &mut Wire, session: &str, n: usize, seed: u32) -> (Lineage, Vec<DocKey>) {
    let data: Vec<String> = (0..n as u32).map(|i| pdf(12, seed + i)).collect();
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    let l = lineage(session, 0);
    let m = msg(&refs);
    let ks = keys(&m, 0);
    w.fold(&l, CWD, &mut [m], None);
    (l, ks)
}

fn count(w: &Wire, l: &Lineage, ks: &[DocKey], want: fn(Option<PdfState>) -> bool) -> usize {
    ks.iter().filter(|k| want(state(w, l, k))).count()
}

fn is_pending(s: Option<PdfState>) -> bool {
    matches!(s, Some(PdfState::Pending(_)))
}

/// PDFs first, text after: a text document's read counts the PDFs' checks
/// waiting. Past [`DOC_JOBS_MAX`] it's refused, says so, and holds
/// nothing (its reservation given back); every waiting job is one counted.
#[test]
fn pdf_checks_waiting_count_against_a_text_documents_read() {
    let mut w = Wire::default();
    let (_, ks) = many(&mut w, "s1", DOC_JOBS_MAX, 0);
    let t = texts(&["one\n"]);
    let kt = keys(&t, 0)[0];
    let lt = lineage("s2", 0);
    w.fold(&lt, CWD, &mut [t], None);
    let d = w.doc(&lt, &kt).expect("its record");
    assert_eq!(d.text, Held::Refused(Refused::NoRoom, 4), "past the cap: refused, and said so");
    assert_eq!((w.doc_jobs.queued(), w.store.waiting()), (0, 0), "nothing held for it");
    assert_eq!(w.work.queued(), DOC_JOBS_MAX, "every job waiting is one counted");
    assert_eq!(w.run_doc_jobs(), DOC_JOBS_MAX);
    let _ = ks;
    // Their checks done, a read is admitted again.
    let t = texts(&["two\n"]);
    let kt = keys(&t, 0)[0];
    let lt = lineage("s3", 0);
    w.fold(&lt, CWD, &mut [t], None);
    assert_eq!(w.doc_jobs.queued(), 1);
    w.run_doc_jobs();
    assert!(w.doc(&lt, &kt).unwrap().text.id().is_some());
}

/// A running check whose document went (its lineage replaced) is no
/// longer its document's, but its worker still runs: it holds its slot
/// till it ends, then gives it back; its source goes once its lend does.
#[test]
fn a_running_check_counts_until_its_worker_ends_whatever_became_of_its_row() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h = vec![msg(&[&pdf(3000, 1)])];
    let k = keys(&h[0], 0)[0];
    w.fold(&l, CWD, &mut h.clone(), None);
    let id = pending(&w, &l, &k);
    let lend = w.pdf_lend(id).expect("lent: running");
    w.fold(&lineage("s1", 1), CWD, &mut [], None);
    assert!(state(&w, &l, &k).is_none(), "its row gone");
    // One slot is the stale check's.
    let (b, kb) = many(&mut w, "s2", DOC_JOBS_MAX, 100);
    assert_eq!(count(&w, &b, &kb, is_pending), DOC_JOBS_MAX - 1);
    assert_eq!(state(&w, &b, &kb[DOC_JOBS_MAX - 1]), Some(PdfState::Refused(PdfRefused::TooMany)));
    let t = texts(&["one\n"]);
    let kt = keys(&t, 0)[0];
    w.fold(&lineage("s3", 0), CWD, &mut [t], None);
    assert_eq!(w.doc(&lineage("s3", 0), &kt).unwrap().text, Held::Refused(Refused::NoRoom, 4), "nor a read");
    // Its worker ends: nothing lands, its slot and its source go.
    w.pdf_checked(id, check_pdf(lend));
    assert!(state(&w, &l, &k).is_none());
    w.released();
    assert!(!w.store.contains(id), "its source let go of once its lend went");
    let (c, kc) = many(&mut w, "s4", 1, 9000);
    assert_eq!(count(&w, &c, &kc, is_pending), 1, "its slot back");
    settled(&w);
}

/// A text read replaced while it waits, at the cap: the old one's slot is
/// the new one's, never refused for it.
#[test]
fn a_waiting_read_replaced_at_the_cap_keeps_its_slot() {
    let mut w = Wire::default();
    many(&mut w, "s1", DOC_JOBS_MAX - 1, 0);
    let t = vec![texts(&["one\n"])];
    let kt = keys(&t[0], 0)[0];
    let lt = lineage("s2", 0);
    w.fold(&lt, CWD, &mut t.clone(), None);
    assert_eq!(w.doc_jobs.queued(), 1, "the last slot");
    w.replace(&lt, CWD, &mut t.clone(), None);
    assert_eq!(w.doc_jobs.queued(), 1, "replaced in its slot");
    assert!(!matches!(w.doc(&lt, &kt).unwrap().text, Held::Refused(..)));
    w.run_doc_jobs();
    assert!(w.doc(&lt, &kt).unwrap().text.id().is_some());
}

/// Another PDF let go of while a check runs: said, and the running one
/// still lands where it was going (its lend pins its own source).
#[test]
fn a_death_elsewhere_while_a_check_runs_leaves_it_landing() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h = vec![msg(&[&pdf(3000, 1), &pdf(3000, 2)])];
    let ks = keys(&h[0], 0);
    w.fold(&l, CWD, &mut h.clone(), None);
    let (a, b) = (pending(&w, &l, &ks[0]), pending(&w, &l, &ks[1]));
    let lend = w.pdf_lend(a).expect("lent: running");
    w.store.drop_row(b);
    assert!(!w.store.contains(b));
    w.settle_pdfs();
    assert_eq!(state(&w, &l, &ks[1]), Some(PdfState::Evicted));
    assert_eq!(state(&w, &l, &ks[0]), Some(PdfState::Running(a)));
    w.pdf_checked(a, check_pdf(lend));
    assert_eq!(state(&w, &l, &ks[0]), Some(PdfState::Valid(a)));
    assert_eq!(w.doc_jobs.pdf_running, 0);
    settled(&w);
}

// ── a replace's copy (`p3b-source.md` §7; P3b-1b slice 2b) ─────────────

/// `data` with its character at `at` changed to another of the alphabet
/// (or `to`): the same length and ends, so the same print and key.
fn changed_at(data: &str, at: usize, to: Option<u8>) -> String {
    let mut b = data.as_bytes().to_vec();
    b[at] = to.unwrap_or(if b[at] == b'A' { b'B' } else { b'A' });
    String::from_utf8(b).unwrap()
}

/// One message with one PDF of `data` (30,000 bytes' base64: its middle is
/// past its print's ends).
fn one(data: &str) -> Vec<Value> {
    vec![msg(&[data])]
}

fn proof(h: &[Value]) -> synaps_client::history::PrefixProof {
    synaps_client::history::Hashed::of(h).proof()
}

/// Its document checked: `Valid` on a source the ledger holds.
fn valid(w: &Wire, l: &Lineage, k: &DocKey) -> SourceId {
    match state(w, l, k) {
        Some(PdfState::Valid(id)) if w.store.contains(id) => id,
        other => panic!("not valid: {other:?}"),
    }
}

/// A PDF folded and checked; its key and source.
fn folded(w: &mut Wire, l: &Lineage, data: &str) -> (DocKey, SourceId) {
    let h = one(data);
    let k = keys(&h[0], 0)[0];
    w.replace(l, CWD, &mut h.clone(), Some(&proof(&h)));
    w.run_doc_jobs();
    (k, valid(w, l, &k))
}

/// Its copy being checked: its job, and the old source it keeps.
fn checking(w: &Wire, l: &Lineage, k: &DocKey) -> (u64, Option<SourceId>) {
    match state(w, l, k) {
        Some(PdfState::Checking { job, old }) => (job, old),
        other => panic!("not being checked: {other:?}"),
    }
}

/// A replace not proven: the copy, taken from its message, owns its
/// charge (its capacity in the work budget) and is checked against what
/// its document holds, which stays meanwhile; the same bytes keep the old
/// source (nothing admitted), and the charge goes back.
#[test]
fn an_unproven_replace_checks_its_copy_and_the_same_bytes_keep_the_source() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    let mut h = one(&data);
    let at = h[0]["content"][0]["source"]["data"].as_str().unwrap().len();
    w.replace(&l, CWD, &mut h, None);
    assert_eq!(h[0]["content"][0]["source"]["data"], "", "its copy taken");
    let (job, old) = checking(&w, &l, &k);
    assert_eq!(old, Some(id));
    assert_eq!(w.doc(&l, &k).unwrap().pdf, Some(PdfState::Checking { job, old }), "read as it is");
    assert!(w.store.contains(id), "the old source kept while it's checked");
    assert_eq!(w.work.held(), at, "the copy charged by its capacity");
    assert_eq!(w.doc_jobs.copies[&job].charge.bytes(), at);
    assert_eq!(w.work.queued(), 1);
    assert_eq!(held(&w), HashSet::from([id]), "nothing admitted for it");
    assert_eq!(w.run_doc_jobs(), 1);
    assert_eq!(valid(&w, &l, &k), id, "the same source");
    assert_eq!(held(&w), HashSet::from([id]));
    assert_eq!(w.work.held(), 0, "its charge back");
    assert!(w.doc_jobs.copies.is_empty() && w.doc_jobs.copies_running == 0);
    settled(&w);
}

/// §7: a replace whose prefix the retained index proves keeps its PDFs as
/// they are: nothing taken, charged, checked, admitted or evicted. A
/// suffix past the proof is folded as new.
#[test]
fn a_proven_replace_keeps_its_pdfs_and_takes_nothing() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let (k, id) = folded(&mut w, &l, &pdf(30_000, 1));
    let mut h = one(&pdf(30_000, 1));
    let used = w.store.used();
    w.replace(&l, CWD, &mut h, Some(&proof(&one(&pdf(30_000, 1)))));
    assert_ne!(h[0]["content"][0]["source"]["data"], "", "nothing taken");
    assert_eq!(valid(&w, &l, &k), id);
    assert_eq!((w.work.held(), w.work.queued(), w.store.used(), held(&w)), (0, 0, used, HashSet::from([id])));
    // Its history grown: the old prefix proven, the new message's PDF new.
    let mut h2 = one(&pdf(30_000, 1));
    h2.push(msg(&[&pdf(3000, 2)]));
    let k2 = keys(&h2[1], 1)[0];
    let p2 = proof(&h2);
    // Kept as the reader sent it: the fold below takes its suffix's data.
    let intact = h2.clone();
    w.replace(&l, CWD, &mut h2, Some(&p2));
    assert_ne!(h2[0]["content"][0]["source"]["data"], "", "the proven one not taken");
    assert_eq!(valid(&w, &l, &k), id);
    pending(&w, &l, &k2);
    assert_eq!(w.work.held(), 0, "no copy charged");
    settled(&w);
    // The index's own proof, intact, of a history one message shorter
    // than this one (Shady R211-02): its prefix would match, its length
    // doesn't, so it proves nothing; the copy is taken and checked.
    w.run_doc_jobs();
    let mut h3 = intact.clone();
    h3.push(msg(&[]));
    w.replace(&l, CWD, &mut h3, Some(&p2));
    assert_eq!(h3[0]["content"][0]["source"]["data"], "", "taken: not proven");
    checking(&w, &l, &k);
    w.run_doc_jobs();
    assert_eq!(valid(&w, &l, &k), id);
    settled(&w);
}

/// §7's table, the copy different and valid: the old source's row hold
/// goes first, then the copy is admitted, `Valid` at once with its own
/// sum; the charge goes back once the ledger holds it.
#[test]
fn a_changed_copy_is_admitted_and_the_old_source_goes() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    let sum = w.doc(&l, &k).unwrap().sum;
    let new = changed_at(&data, 20_000, None);
    let mut h = one(&new);
    assert_eq!(keys(&h[0], 0)[0], k, "the same key: its print's ends unchanged");
    let ptr = h[0]["content"][0]["source"]["data"].as_str().unwrap().as_ptr();
    w.replace(&l, CWD, &mut h, None);
    checking(&w, &l, &k);
    assert_eq!(w.run_doc_jobs(), 1);
    let now = valid(&w, &l, &k);
    assert_ne!(now, id);
    let Body::Pdf(src) = &w.store.sources[&now].body else { panic!("a PDF") };
    assert_eq!(src.as_ptr(), ptr, "the copy's own allocation: nothing copied");
    assert!(!w.store.contains(id), "the old one let go of (no tab holds it)");
    assert_ne!(w.doc(&l, &k).unwrap().sum, sum);
    assert_eq!(w.work.held(), 0);
    settled(&w);
}

/// §7's table, invalid: terminal, `not read`, the old source's row hold
/// gone, nothing admitted.
#[test]
fn an_invalid_copy_is_not_read_and_the_old_source_goes() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    w.replace(&l, CWD, &mut one(&changed_at(&data, 20_000, Some(b'!'))), None);
    checking(&w, &l, &k);
    assert_eq!(w.run_doc_jobs(), 1);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Invalid));
    assert_eq!(w.doc(&l, &k).unwrap().sum, None);
    assert!(!w.store.contains(id) && held(&w).is_empty(), "the old one let go of, nothing admitted");
    assert_eq!(w.work.held(), 0);
    settled(&w);
}

/// §7: the old source let go of between the copy's start and its landing.
/// Different and valid: admitted all the same. Invalid: `not read`. The
/// same bytes: `Evicted`, nothing refilled from the copy. None stays
/// being checked; the work budget goes back to zero.
#[test]
fn a_copy_landing_after_its_old_source_went_is_decided_by_its_verdict() {
    let data = pdf(30_000, 1);
    for (copy, want) in
        [(changed_at(&data, 20_000, None), "admitted"), (changed_at(&data, 20_000, Some(b'!')), "invalid"), (data.clone(), "evicted")]
    {
        let mut w = Wire::default();
        let l = lineage("s1", 0);
        let (k, id) = folded(&mut w, &l, &data);
        w.replace(&l, CWD, &mut one(&copy), None);
        let (job, _) = checking(&w, &l, &k);
        let Some(Ok((fj, budget))) = w.work.next() else { panic!("its check") };
        assert_eq!(fj, FileJob::Copy(job));
        let (i, r) = check_pdf_copy(w.pdf_copy(job).expect("its copy"));
        w.store.drop_row(id);
        assert!(!w.store.contains(id));
        assert_eq!(w.doc(&l, &k).unwrap().pdf, Some(PdfState::Checking { job, old: None }), "{want}: read before it's said");
        w.settle_pdfs();
        assert_eq!(checking(&w, &l, &k), (job, None), "{want}: still being checked, its old source gone");
        w.pdf_replaced(i, r);
        w.work.done(&fj, budget);
        match want {
            "admitted" => assert_ne!(valid(&w, &l, &k), id),
            "invalid" => assert_eq!(state(&w, &l, &k), Some(PdfState::Invalid)),
            _ => {
                assert_eq!(state(&w, &l, &k), Some(PdfState::Evicted));
                assert!(held(&w).is_empty(), "nothing refilled");
            }
        }
        assert_eq!(w.work.held(), 0, "{want}");
        assert_eq!(w.doc_jobs.copies_running, 0);
        settled(&w);
    }
}

/// §7's table, different and valid with no room: the old source pinned
/// (a stray lend), so the copy finds none; `not kept: no room`, the old
/// source's row hold gone (it goes once its lend does).
#[test]
fn a_changed_copy_with_no_room_is_not_kept() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    w.store.set_pdf_max(w.store.pdfs() * 3 / 2);
    let stray = w.store.lend_pdf(id).expect("held");
    w.replace(&l, CWD, &mut one(&changed_at(&data, 20_000, None)), None);
    assert_eq!(w.run_doc_jobs(), 1);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::NoRoom)));
    assert_eq!(held(&w), HashSet::from([id]), "only the pinned old one");
    assert_eq!(w.work.held(), 0);
    drop(stray);
    w.released();
    assert!(held(&w).is_empty(), "its row hold gone: swept once let go");
    settled(&w);
}

/// §7: refused before it's checked, with no room in the work budget or
/// past [`DOC_JOBS_MAX`]: terminal, the old source's row hold gone,
/// nothing charged.
#[test]
fn a_copy_refused_before_its_check_is_terminal() {
    let data = pdf(30_000, 1);
    // No work room.
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let (k, _) = folded(&mut w, &l, &data);
    w.work = Work::with_cap(1000);
    w.replace(&l, CWD, &mut one(&data), None);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::NoCheckRoom)));
    assert!(held(&w).is_empty() && w.work.queued() == 0 && w.work.held() == 0);
    settled(&w);
    // Too many being read: another session's 1,024 checks waiting.
    let mut w = Wire::default();
    let (k, _) = folded(&mut w, &l, &data);
    let many: Vec<String> = (0..DOC_JOBS_MAX as u32).map(|i| pdf(12, 100 + i)).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    w.fold(&lineage("s2", 0), CWD, &mut [msg(&refs)], None);
    assert_eq!(w.doc_jobs.busy(), DOC_JOBS_MAX);
    w.replace(&l, CWD, &mut one(&data), None);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::TooMany)));
    assert_eq!(w.work.held(), 0, "nothing charged");
    assert_eq!(held(&w).len(), DOC_JOBS_MAX, "the old one let go of");
}

/// §9: replaced three times while its first check runs: the first check
/// is discarded, the first copy (running) and the second (waiting) never
/// land, only the third does; every charge goes back.
#[test]
fn a_replace_three_times_while_its_first_check_runs_lands_only_the_third() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let h = one(&data);
    let k = keys(&h[0], 0)[0];
    w.fold(&l, CWD, &mut h.clone(), None);
    let a = pending(&w, &l, &k);
    let first = check_pdf(w.pdf_lend(a).expect("lent"));
    let (j1, _) = {
        w.replace(&l, CWD, &mut one(&changed_at(&data, 20_000, Some(b'B'))), None);
        checking(&w, &l, &k)
    };
    let c1 = check_pdf_copy(w.pdf_copy(j1).expect("the first copy, running"));
    w.replace(&l, CWD, &mut one(&changed_at(&data, 20_000, Some(b'C'))), None);
    let (j2, _) = checking(&w, &l, &k);
    let charged = w.work.held();
    w.replace(&l, CWD, &mut one(&changed_at(&data, 20_000, Some(b'D'))), None);
    let (j3, old) = checking(&w, &l, &k);
    assert_eq!(old, Some(a));
    assert!(!w.doc_jobs.copies.contains_key(&j2), "the second dropped unrun");
    assert_eq!(w.work.held(), charged, "the second's charge back, the third's taken");
    w.pdf_checked(a, first);
    assert_eq!(checking(&w, &l, &k).0, j3, "the first check discarded");
    let (c1, r1) = c1;
    w.pdf_replaced(c1, r1);
    assert_eq!(checking(&w, &l, &k).0, j3, "the first copy discarded");
    assert_eq!(w.work.queued(), 1, "only the third's check waits");
    assert_eq!(w.run_doc_jobs(), 1, "only the third");
    let now = valid(&w, &l, &k);
    assert_eq!(w.doc(&l, &k).unwrap().sum, Some(docs::read(&changed_at(&data, 20_000, Some(b'D')), true, None).sum));
    assert!(!w.store.contains(a) && now != a);
    assert!(w.doc_jobs.copies.is_empty() && w.doc_jobs.copies_running == 0);
    assert_eq!(w.work.held(), 0, "every charge back");
    settled(&w);
}

/// §9: a copy's result whose receiver is gone (its window): its charge
/// goes back when the copy is dropped, on whatever thread drops it.
#[test]
fn a_copy_dropped_unlanded_gives_its_charge_back() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, _) = folded(&mut w, &l, &data);
    w.replace(&l, CWD, &mut one(&changed_at(&data, 20_000, None)), None);
    let (job, _) = checking(&w, &l, &k);
    let witness = w.work.witness();
    let i = w.pdf_copy(job).expect("its copy");
    assert!(witness.held() > 0);
    drop(w);
    std::thread::spawn(move || drop(check_pdf_copy(i))).join().unwrap();
    assert_eq!(witness.held(), 0, "given back with the copy");
}

/// §4 step 3, §7: [`DOC_JOBS_MAX`] counts copies being checked, waiting
/// and running, with the rest.
#[test]
fn the_jobs_max_counts_copies_waiting_and_running() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let h = vec![msg(&[&pdf(3000, 1), &pdf(3000, 2)])];
    w.replace(&l, CWD, &mut h.clone(), Some(&proof(&h)));
    w.run_doc_jobs();
    w.replace(&l, CWD, &mut h.clone(), None);
    let ks = keys(&h[0], 0);
    let (j, _) = checking(&w, &l, &ks[0]);
    let running = w.pdf_copy(j).expect("its copy");
    assert_eq!((w.doc_jobs.copies.len(), w.doc_jobs.copies_running), (1, 1));
    let data: Vec<String> = (0..DOC_JOBS_MAX as u32).map(|i| pdf(12, 500 + i)).collect();
    let refs: Vec<&str> = data.iter().map(String::as_str).collect();
    let b = lineage("s2", 0);
    let m = msg(&refs);
    let kb = keys(&m, 0);
    w.fold(&b, CWD, &mut [m], None);
    let pending = kb.iter().filter(|k| matches!(state(&w, &b, k), Some(PdfState::Pending(_)))).count();
    assert_eq!(pending, DOC_JOBS_MAX - 2);
    drop(running);
}

/// §7 with §4 step 1: a copy grown past 10 MiB in its middle, its ends
/// the same, gets another key here (its length is one of the print's
/// inputs), so it's a new document: refused at its chip (`OverMax`),
/// never taken or charged; the old one, no longer in the history, goes.
/// A key is a lookup, not a length: a carried one is held to the max by
/// its own length too (the next test).
#[test]
fn a_copy_grown_past_its_max_is_a_new_document_and_refused() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    // 30,000 bytes and 3,500,000 quads of zeros: 10,530,000 bytes.
    let mut big = data[..20_000].to_owned();
    big.extend(std::iter::repeat_n('A', 4 * 3_500_000));
    big.push_str(&data[20_000..]);
    let mut h = one(&big);
    let chip = docs::chips(h[0]["content"].as_array().unwrap(), 0)[0].clone();
    assert!(chip.len > PDF_WIRE_MAX);
    assert_ne!(chip.key, k, "its length is in its print");
    w.replace(&l, CWD, &mut h, None);
    assert_eq!(state(&w, &l, &chip.key), Some(PdfState::Refused(PdfRefused::OverMax)));
    assert!(state(&w, &l, &k).is_none(), "the old one no longer in its history");
    assert_eq!(h[0]["content"][0]["source"]["data"].as_str().map(str::len), Some(big.len()), "never taken");
    assert_eq!((w.work.held(), w.work.queued()), (0, 0), "nothing charged or queued");
    assert!(!w.store.contains(id) && held(&w).is_empty());
    settled(&w);
}

/// §7: a copy refused by the work budget as its check would start:
/// terminal, `Refused(NoCheckRoom)`, its old source's row hold gone, the
/// copy and its charge dropped.
#[test]
fn a_copy_refused_as_its_check_starts_is_terminal() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    w.replace(&l, CWD, &mut one(&data), None);
    let (job, _) = checking(&w, &l, &k);
    assert!(w.work.held() > 0);
    w.pdf_copy_refused(job);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::NoCheckRoom)));
    assert!(!w.store.contains(id), "the old one let go of");
    assert!(w.doc_jobs.copies.is_empty());
    assert_eq!(w.work.held(), 0, "its charge back");
    w.pdf_copy_refused(job);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::NoCheckRoom)), "again: nothing");
}

/// Shady R211-03: a carried PDF's copy is held to a PDF's max by the
/// replace's own chip length, whatever its key says. The carried record's
/// branch, its key equal and its length past 10 MiB (made here: no print
/// collision needed): terminal `OverMax`, never taken, nothing charged or
/// queued, its old source gone, the document the replace's chip. At its
/// max exactly, it's checked.
#[test]
fn a_carried_pdf_past_its_max_is_refused_by_its_own_length() {
    for (len, refused) in [(PDF_WIRE_MAX + 1, true), (PDF_WIRE_MAX, false)] {
        let mut w = Wire::default();
        let l = lineage("s1", 0);
        let (k, id) = folded(&mut w, &l, &pdf(30_000, 1));
        let mut chip = w.doc(&l, &k).unwrap().chip;
        chip.len = len;
        // As a replace sees it: carried, not yet folded again.
        w.reopen(&l, CWD);
        let f = w.files.get_mut(&l.session_key()).expect("its files");
        f.pdf_doc(DocCapture { chip, at: None }, &mut w.store);
        if !refused {
            assert_eq!(f.want_check, [k], "at its max: checked");
            continue;
        }
        assert!(f.want_check.is_empty(), "never taken");
        w.drop_doc_inputs();
        assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::OverMax)));
        assert_eq!(w.doc(&l, &k).unwrap().chip.len, len, "the replace's chip");
        assert!(!w.store.contains(id), "its old source gone");
        assert_eq!((w.work.held(), w.work.queued()), (0, 0));
        settled(&w);
    }
}

/// Shady R211-01: a replace at the jobs max whose PDF's first check still
/// waits: the copy supersedes that check, so it takes its slot (the check
/// leaves the count before the copy is weighed), never `TooMany`. One job
/// queued for it, the copy's; its old source kept for it till it lands.
#[test]
fn a_replace_at_the_max_takes_its_waiting_checks_slot() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let h = one(&data);
    let k = keys(&h[0], 0)[0];
    w.fold(&l, CWD, &mut h.clone(), None);
    let a = pending(&w, &l, &k);
    let (b, kb) = many(&mut w, "s2", DOC_JOBS_MAX - 1, 100);
    assert_eq!(w.doc_jobs.busy(), DOC_JOBS_MAX, "full");
    w.replace(&l, CWD, &mut one(&data), None);
    let (_, old) = checking(&w, &l, &k);
    assert_eq!(old, Some(a));
    assert!(w.store.contains(a), "its source kept for the copy");
    assert!(!w.doc_jobs.pdfs.contains_key(&a), "its check superseded");
    assert_eq!(w.doc_jobs.busy(), DOC_JOBS_MAX, "the copy in the check's slot");
    assert_eq!(w.work.queued(), DOC_JOBS_MAX, "the other session's checks and the copy, not the check");
    assert_eq!(w.run_doc_jobs(), DOC_JOBS_MAX);
    // Never checked, its source has no sum to keep it by: the copy, checked,
    // is admitted for it, the old one's row hold gone first.
    assert_ne!(valid(&w, &l, &k), a, "the copy's own");
    assert!(!w.store.contains(a));
    assert_eq!(count(&w, &b, &kb, |s| matches!(s, Some(PdfState::Valid(_)))), DOC_JOBS_MAX - 1);
    assert_eq!((w.doc_jobs.busy(), w.work.held()), (0, 0));
    settled(&w);
}

/// Shady R211-01, the contrast: the first check running, at the max. Its
/// slot is its worker's till it ends, so the copy finds none: `TooMany`,
/// terminal. Where the check would land goes; its slot comes back only
/// as its worker ends, and its source with its lend.
#[test]
fn a_replace_at_the_max_with_its_check_running_is_too_many() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let h = one(&data);
    let k = keys(&h[0], 0)[0];
    w.fold(&l, CWD, &mut h.clone(), None);
    let a = pending(&w, &l, &k);
    let lend = w.pdf_lend(a).expect("running");
    many(&mut w, "s2", DOC_JOBS_MAX - 1, 100);
    assert_eq!(w.doc_jobs.busy(), DOC_JOBS_MAX, "full");
    w.replace(&l, CWD, &mut one(&data), None);
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::TooMany)));
    assert_eq!((w.doc_jobs.pdf_running, w.doc_jobs.busy()), (1, DOC_JOBS_MAX), "its worker's slot kept");
    assert!(w.doc_jobs.pdf_runs.is_empty(), "where it would land gone");
    assert_eq!(w.work.held(), 0, "no copy charged");
    assert!(w.store.contains(a), "pinned by its lend");
    w.pdf_checked(a, check_pdf(lend));
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::TooMany)), "it lands on nothing");
    assert_eq!(w.doc_jobs.busy(), DOC_JOBS_MAX - 1, "its slot back as its worker ends");
    w.released();
    assert!(!w.store.contains(a), "its source gone with its lend");
    w.run_doc_jobs();
    settled(&w);
}

/// Its document's token (`p3b-source.md` §6): its `doc` and its length.
fn token(w: &Wire, id: SourceId) -> (u32, u32) {
    w.store.token(id).expect("a token")
}

/// P3b-1c, §4 step 5 and §6: a PDF checked valid lands with a token of its
/// own, its `doc` taken by checked add as it lands, with the length its
/// check read; one not valid, or not yet checked, has none. A token is
/// never given again, whatever went.
#[test]
fn a_valid_pdf_lands_with_a_token_never_given_again() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let mut bad = pdf(3000, 3).into_bytes();
    bad[1000] = b'!';
    let bad = String::from_utf8(bad).unwrap();
    let h = vec![msg(&[&pdf(3000, 1), &pdf(5000, 2)])];
    let ks = keys(&h[0], 0);
    w.fold(&l, CWD, &mut h.clone(), None);
    let first = pending(&w, &l, &ks[0]);
    assert_eq!(w.store.token(first), None, "not checked: no token");
    w.run_doc_jobs();
    let (a, b) = (valid(&w, &l, &ks[0]), valid(&w, &l, &ks[1]));
    assert_eq!((token(&w, a), token(&w, b)), ((1, 3000), (2, 5000)), "in the order they land, each its length");
    // One not valid takes none.
    let l2 = lineage("s2", 0);
    let mut h2 = vec![msg(&[&bad])];
    let k2 = keys(&h2[0], 0)[0];
    w.fold(&l2, CWD, &mut h2, None);
    w.run_doc_jobs();
    assert_eq!(state(&w, &l2, &k2), Some(PdfState::Invalid));
    // Both let go of: the next is 3, never 1 or 2 again.
    w.closed(&l.endpoint, &l.session);
    assert!(!w.store.contains(a) && !w.store.contains(b));
    let l3 = lineage("s3", 0);
    let mut h3 = vec![msg(&[&pdf(3000, 1)])];
    let k3 = keys(&h3[0], 0)[0];
    w.fold(&l3, CWD, &mut h3, None);
    w.run_doc_jobs();
    assert_eq!(token(&w, valid(&w, &l3, &k3)), (3, 3000), "the same bytes: a token of its own");
    settled(&w);
}

/// §6: at the last token, a PDF checked valid is refused, never wrapped:
/// `not kept`, its source let go of, nothing held for it.
#[test]
fn a_valid_pdf_with_no_token_left_is_refused_and_let_go_of() {
    let mut w = Wire::default();
    w.store.set_tokens(u32::MAX - 1);
    let l = lineage("s1", 0);
    let h = vec![msg(&[&pdf(3000, 1), &pdf(3000, 2)])];
    let ks = keys(&h[0], 0);
    w.fold(&l, CWD, &mut h.clone(), None);
    let second = pending(&w, &l, &ks[1]);
    w.run_doc_jobs();
    assert_eq!(token(&w, valid(&w, &l, &ks[0])), (u32::MAX, 3000), "the last one");
    assert_eq!(state(&w, &l, &ks[1]), Some(PdfState::Refused(PdfRefused::NoToken)));
    assert!(!w.store.contains(second), "let go of");
    assert_eq!(held(&w).len(), 1);
    settled(&w);
}

/// §7 with §6: a replace's copy, the same bytes, keeps its source and its
/// token; different valid bytes are a new source with a token of their
/// own; with none left, the copy is refused and let go of.
#[test]
fn a_replaced_pdfs_token_is_its_sources() {
    let mut w = Wire::default();
    let l = lineage("s1", 0);
    let data = pdf(30_000, 1);
    let (k, id) = folded(&mut w, &l, &data);
    assert_eq!(token(&w, id), (1, 30_000));
    w.replace(&l, CWD, &mut one(&data), None);
    w.run_doc_jobs();
    assert_eq!(valid(&w, &l, &k), id);
    assert_eq!(token(&w, id), (1, 30_000), "the same source, the same token");
    let new = changed_at(&data, 20_000, None);
    w.replace(&l, CWD, &mut one(&new), None);
    w.run_doc_jobs();
    let now = valid(&w, &l, &k);
    assert_eq!(token(&w, now), (2, 30_000), "another source, another token");
    // None left: the next different copy is refused, its source let go of.
    w.store.set_tokens(u32::MAX);
    let before = held(&w);
    w.replace(&l, CWD, &mut one(&changed_at(&data, 20_001, None)), None);
    w.run_doc_jobs();
    assert_eq!(state(&w, &l, &k), Some(PdfState::Refused(PdfRefused::NoToken)));
    assert!(held(&w).is_disjoint(&before), "the old one's row gone, the copy never kept");
    assert!(held(&w).is_empty());
    assert_eq!(w.work.held(), 0, "its charge back");
    settled(&w);
}
