//! Documents on the wire (synaps-desk open files, P2b; DESIGN §3.1, §3.2,
//! §5): a chip for every document block, a user message's and a tool
//! result's, made without reading its bytes (Shady #187 R187-01); a PDF
//! told by its bytes and never kept as text; base64 bounded before it's
//! decoded and counted as it is; a text document read once, by its job;
//! each document folded once.

mod heap;

use serde_json::{Value, json};
use synaps_client::HistoryUpdate;
use synaps_client::protocol::{SessionEvent, StreamEvent, decode_event};
use synaps_client::transcript::Transcript;
use synaps_client::transcript::capture::{Admission, Admit, FileEvent, FileFold, Provenance};
use synaps_client::transcript::docs::{self, DOC_ENCODED_MAX, DOC_TITLE_MAX, DocChip, DocKind, Read, Unread};

/// Admits as told, recording each ask.
#[derive(Default)]
struct Ledger {
    asked: Vec<(usize, Provenance)>,
    answer: Option<Admission>,
}

impl Admit for Ledger {
    fn admit(&mut self, len: usize, what: Provenance) -> Admission {
        self.asked.push((len, what));
        self.answer.unwrap_or(Admission::Keep)
    }
}

/// Standard padded base64 (the test's own encoder).
fn b64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let v = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= c.len() {
                out.push(A[((v >> (18 - 6 * k)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn pdf_bytes() -> Vec<u8> {
    let mut b = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n".to_vec();
    b.extend((0..=255u8).cycle().take(1000));
    b
}

fn pdf(title: &str) -> Value {
    json!({"type": "document", "title": title, "source": {"type": "base64", "media_type": "application/pdf", "data": b64(&pdf_bytes())}})
}

fn text_doc(title: &str, text: &str) -> Value {
    json!({"type": "document", "title": title, "source": {"type": "text", "media_type": "text/plain", "data": text}})
}

fn b64_doc(media: &str, bytes: &[u8]) -> Value {
    json!({"type": "document", "title": "x", "source": {"type": "base64", "media_type": media, "data": b64(bytes)}})
}

fn decoded(data: &str, max: usize) -> (Result<usize, Unread>, Vec<u8>) {
    let mut out = Vec::new();
    let n = docs::decode(data, max, |b| out.extend_from_slice(b));
    (n, out)
}

#[test]
fn base64_is_read_strictly_and_counted_as_its_decoded() {
    for len in 0..70 {
        let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
        let e = b64(&bytes);
        if len == 0 {
            assert_eq!(decoded(&e, usize::MAX).0, Err(Unread::NoData));
            continue;
        }
        assert_eq!(decoded(&e, usize::MAX), (Ok(len), bytes.clone()), "{len} bytes");
        // Handed on no further than asked; the rest only counted.
        for max in [0, 1, 2, 3, len / 2, len] {
            assert_eq!(decoded(&e, max), (Ok(len), bytes[..max.min(len)].to_vec()), "{len} bytes, {max} asked");
        }
    }
    for bad in ["aGVsbG8", "aGVs bG8=", "aGV=bG8=", "a===", "aGVsbG8===", "aGVsbG8-", "aGVs\nbG8="] {
        assert_eq!(decoded(bad, usize::MAX).0, Err(Unread::BadBase64), "{bad:?}");
    }
    assert_eq!(decoded("aGk=", usize::MAX), (Ok(2), b"hi".to_vec()));
    assert_eq!(decoded("aGVsbG8=", usize::MAX), (Ok(5), b"hello".to_vec()));
    // Its decoded length from its length and padding: what decoding counts.
    for len in 1..70 {
        let bytes: Vec<u8> = (0..len).map(|i| i as u8).collect();
        assert_eq!(docs::decoded_len(&b64(&bytes)), Ok(len), "{len} bytes");
    }
    for (bad, why) in [("", Unread::NoData), ("aGVsbG8", Unread::BadBase64), ("a===", Unread::BadBase64)] {
        assert_eq!(docs::decoded_len(bad), Err(why), "{bad:?}");
    }
    assert_eq!(docs::decoded_len(&"A".repeat(DOC_ENCODED_MAX + 4)), Err(Unread::OverMax(DOC_ENCODED_MAX + 4)));
}

/// `data` through a [`docs::Decoder`], `pull` bytes at a time: its bytes,
/// or its error, and whether it said it was done at its end.
fn pulled(data: &str, pull: usize) -> (Result<Vec<u8>, Unread>, bool) {
    let mut d = match docs::Decoder::new(data) {
        Ok(d) => d,
        Err(e) => return (Err(e), false),
    };
    let (mut out, mut buf) = (Vec::new(), vec![0u8; pull]);
    loop {
        match d.pull(&mut buf) {
            Err(e) => {
                // It stays.
                assert_eq!(d.pull(&mut buf), Err(e));
                return (Err(e), d.done());
            }
            Ok(0) => return (Ok(out), d.done()),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                // Fewer than it has room for only at its end.
                if n < pull {
                    assert_eq!(d.pull(&mut buf), Ok(0), "{pull} at a time: {n}, then more");
                    return (Ok(out), d.done());
                }
            }
        }
    }
}

/// `seed`'s stream of pseudo-random numbers (xorshift).
fn rng(mut seed: u64) -> impl FnMut() -> u64 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    }
}

/// The existing decoder's acceptance policy (Shady #206, ruling 1): a
/// tail whose unused pad bits aren't zero is accepted by both readers, as
/// these bytes, never refused; their canonical spellings read the same.
#[test]
fn a_tail_with_nonzero_pad_bits_reads_as_its_canonical_spelling() {
    for (data, canonical, want) in
        [("QR==", "QQ==", &b"A"[..]), ("QUJ=", "QUI=", b"AB"), ("QUJDRB==", "QUJDRA==", b"ABCD"), ("QUJDRP==", "QUJDRA==", b"ABCD")]
    {
        assert_eq!(decoded(data, usize::MAX), (Ok(want.len()), want.to_vec()), "{data}");
        assert_eq!(decoded(canonical, usize::MAX), (Ok(want.len()), want.to_vec()), "{canonical}");
        for pull in 1..=8 {
            assert_eq!(pulled(data, pull), (Ok(want.to_vec()), true), "{data}, {pull} at a time");
        }
    }
}

#[test]
fn a_decoder_reads_as_decode_does_at_every_pull_size() {
    let mut next = rng(0x5eed_1b1b);
    let mut inputs: Vec<String> = [0usize, 1, 2, 3, 4, 5, 1000, 3001, 4095, 4096, 4097]
        .iter()
        .map(|&len| b64(&(0..len).map(|_| next() as u8).collect::<Vec<_>>()))
        .collect();
    inputs.extend(
        ["aGVsbG8", "aGVs bG8=", "aGV=bG8=", "a===", "====", "aGVsbG8===", "aGVsbG8-", "aGVs\nbG8=", "QR==", "QUJ="].map(String::from),
    );
    // Damaged: a character anywhere made `=`, a space or a `-`, or the
    // padding of a valid one moved.
    for _ in 0..200 {
        let good = b64(&(0..(next() % 3000) as usize + 1).map(|_| next() as u8).collect::<Vec<_>>());
        let mut b = good.into_bytes();
        let at = next() as usize % b.len();
        b[at] = b"= -A"[next() as usize % 4];
        inputs.push(String::from_utf8(b).expect("ascii"));
    }
    for data in &inputs {
        let (want, _) = decoded(data, usize::MAX);
        let want = want.map(|_| decoded(data, usize::MAX).1);
        let sizes: Vec<usize> =
            if data.len() > 64 { (1..=64).chain([1000, 1023, 1024, 1025, 3000, 4096]).collect() } else { (1..=4096).collect() };
        for pull in sizes {
            let (got, done) = pulled(data, pull);
            assert_eq!(got, want, "{} chars, {pull} at a time", data.len());
            assert_eq!(done, want.is_ok(), "{} chars, {pull} at a time: done at its end, only", data.len());
        }
    }
    // Every pull size from 1 to 4 KiB, on input that crosses each.
    let big = b64(&(0..5000).map(|_| next() as u8).collect::<Vec<_>>());
    let want = decoded(&big, usize::MAX).1;
    for pull in 1..=4096 {
        assert_eq!(pulled(&big, pull), (Ok(want.clone()), true), "{pull} at a time");
    }
    // Its encoded length is checked first, as `decode`'s is.
    let over = "A".repeat(DOC_ENCODED_MAX + 4);
    assert_eq!(docs::Decoder::new(&over).err(), Some(Unread::OverMax(DOC_ENCODED_MAX + 4)));
    assert_eq!(docs::Decoder::new("").err(), Some(Unread::NoData));
}

#[test]
fn a_decoder_keeps_at_most_two_bytes_and_counts_what_it_decodes() {
    let bytes: Vec<u8> = (0..30u8).collect();
    let data = b64(&bytes);
    let mut d = docs::Decoder::new(&data).expect("valid");
    let before = docs::decoded_here();
    let mut one = [0u8; 1];
    let mut out = Vec::new();
    // A group of three into room for one: two carried, then handed on.
    for _ in 0..3 {
        assert_eq!(d.pull(&mut one), Ok(1));
        out.push(one[0]);
    }
    assert!(!d.done());
    let mut two = [0u8; 2];
    assert_eq!(d.pull(&mut two), Ok(2));
    out.extend_from_slice(&two);
    let mut rest = vec![0u8; 64];
    let n = d.pull(&mut rest).expect("valid");
    out.extend_from_slice(&rest[..n]);
    assert_eq!(out, bytes);
    assert!(d.done());
    assert_eq!(d.pull(&mut rest), Ok(0));
    assert_eq!(d.pull(&mut []), Ok(0));
    assert_eq!(docs::decoded_here() - before, 30, "counted on the thread that decodes");
}

#[test]
fn base64_over_its_max_is_never_decoded() {
    let over = "A".repeat(DOC_ENCODED_MAX + 4);
    let mut called = false;
    assert_eq!(docs::decode(&over, usize::MAX, |_| called = true), Err(Unread::OverMax(DOC_ENCODED_MAX + 4)));
    assert!(!called, "not a byte decoded");
    // At the max, read.
    let at = "A".repeat(DOC_ENCODED_MAX);
    assert_eq!(docs::decode(&at, 0, |_| {}), Ok(DOC_ENCODED_MAX / 4 * 3));
    // Its chip: not read, said so, no kind.
    let c =
        docs::chip(&json!({"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": over}}), 0, 0, None);
    assert_eq!((c.kind, c.len, c.unread), (DocKind::Other, 0, Some(Unread::OverMax(DOC_ENCODED_MAX + 4))));
}

#[test]
fn a_documents_kind_is_its_bytes_never_its_media_type() {
    let kind = |b: &Value| docs::chip(b, 0, 0, None).kind;
    assert_eq!(kind(&pdf("a.pdf")), DocKind::Pdf);
    // A PDF said to be text is a PDF; as text, too.
    assert_eq!(kind(&b64_doc("text/plain", &pdf_bytes())), DocKind::Pdf);
    assert_eq!(kind(&text_doc("a.txt", "%PDF-1.4 not really")), DocKind::Pdf);
    // Said to be a PDF, isn't one.
    assert_eq!(kind(&b64_doc("application/pdf", b"hello")), DocKind::Other);
    assert_eq!(kind(&text_doc("a.txt", "hello")), DocKind::Text);
    assert_eq!(kind(&b64_doc("text/plain", "héllo ✓\n".as_bytes())), DocKind::Text);
    // Base64 said to be text: text once its job has read it (unchecked
    // till then); not UTF-8, it isn't.
    let check = |bytes: &[u8]| {
        let b = b64_doc("text/plain", bytes);
        let c = docs::chip(&b, 0, 0, None);
        (c.kind, c.checked, docs::read(&b64(bytes), true, None).text)
    };
    assert_eq!(check("héllo ✓\n".as_bytes()), (DocKind::Text, false, true));
    assert_eq!(check(b"\xff\xfe"), (DocKind::Text, false, false), "not UTF-8");
    assert_eq!(check(b"ok \xc3"), (DocKind::Text, false, false), "a cut character");
    assert!(docs::chip(&text_doc("a.txt", "x"), 0, 0, None).checked, "a JSON string is UTF-8");
    assert!(docs::chip(&pdf("a.pdf"), 0, 0, None).checked, "a PDF by its first bytes");
    assert_eq!(kind(&b64_doc("text/markdown", b"# hi")), DocKind::Other);
    let url = json!({"type": "document", "source": {"type": "url", "url": "https://example.com/a.pdf"}});
    assert_eq!((kind(&url), docs::chip(&url, 0, 0, None).unread), (DocKind::Other, Some(Unread::NoData)));
    // Its size: the decoded bytes; a text's, its bytes.
    assert_eq!(docs::chip(&pdf("a.pdf"), 0, 0, None).len, pdf_bytes().len());
    assert_eq!(docs::chip(&text_doc("a.txt", "héllo"), 0, 0, None).len, 6);
}

#[test]
fn a_text_over_its_max_is_never_read() {
    let over = text_doc("big.txt", &"x".repeat(DOC_ENCODED_MAX + 1));
    let c = docs::chip(&over, 0, 0, None);
    assert_eq!((c.kind, c.len, c.unread), (DocKind::Other, 0, Some(Unread::OverMax(DOC_ENCODED_MAX + 1))));
    let at = text_doc("big.txt", &"x".repeat(DOC_ENCODED_MAX));
    let c = docs::chip(&at, 0, 0, None);
    assert_eq!((c.kind, c.len, c.unread), (DocKind::Text, DOC_ENCODED_MAX, None));
    // A chip's words for its kind.
    assert_eq!([DocKind::Text, DocKind::Pdf, DocKind::Other].map(DocKind::word), ["text", "PDF", "document"]);
}

#[test]
fn a_title_is_a_name_cleaned() {
    let c = docs::chip(&text_doc("re\u{202e}port\u{0007}.txt", "x"), 0, 0, None);
    assert_eq!(&*c.title, "report.txt");
    // Read as far as 4 × its max in bytes: past 300 controls, its name.
    let c = docs::chip(&text_doc(&format!("{}report.txt", "\u{7}".repeat(300)), "x"), 0, 0, None);
    assert_eq!(&*c.title, "report.txt");
    let long = docs::chip(&text_doc(&"n".repeat(1000), "x"), 0, 0, None);
    assert_eq!(long.title.chars().count(), DOC_TITLE_MAX);
    let none = docs::chip(&json!({"type": "document", "source": {"type": "text", "media_type": "text/plain", "data": "x"}}), 0, 0, None);
    assert_eq!((&*none.title, none.name()), ("", "attachment"));
}

#[test]
fn a_messages_documents_are_its_own_and_its_results_in_order() {
    let blocks = vec![
        json!({"type": "text", "text": "see these"}),
        pdf("a.pdf"),
        json!({"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "r"}, text_doc("b.txt", "b")]}),
        text_doc("c.txt", "c"),
        json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo="}}),
    ];
    let chips = docs::chips(&blocks, 7);
    let got: Vec<(u64, u32, &str, Option<&str>)> =
        chips.iter().map(|c| (c.key.message, c.key.block, c.name(), c.call.as_deref())).collect();
    assert_eq!(got, [(7, 0, "a.pdf", None), (7, 1, "b.txt", Some("t1")), (7, 2, "c.txt", None)]);
    // Its key's hash is its source's ends: another text is another document.
    assert_ne!(docs::chip(&text_doc("c.txt", "c"), 7, 2, None).key, docs::chip(&text_doc("c.txt", "d"), 7, 2, None).key);
    assert_ne!(docs::chip(&text_doc("c.txt", "c"), 7, 2, None).key, docs::chip(&text_doc("d.txt", "c"), 7, 2, None).key);
    // Past its ends, the same print; its whole source's hash tells them apart.
    let (a, b) = (format!("{}a{}", "x".repeat(9000), "y".repeat(9000)), format!("{}b{}", "x".repeat(9000), "y".repeat(9000)));
    assert_eq!(docs::fingerprint(&text_doc("c.txt", &a)), docs::fingerprint(&text_doc("c.txt", &b)));
    assert_ne!(docs::read(&a, false, None).sum, docs::read(&b, false, None).sum);
    let (a64, b64s) = (b64(a.as_bytes()), b64(b.as_bytes()));
    assert_eq!(docs::fingerprint(&b64_doc("text/plain", a.as_bytes())), docs::fingerprint(&b64_doc("text/plain", b.as_bytes())));
    assert_ne!(docs::read(&a64, true, None).sum, docs::read(&b64s, true, None).sum);
    assert_eq!(docs::read(&a64, true, None).sum, docs::read(&a64, true, Some(4)).sum, "kept or not, the same sum");
}

/// A key's print and a read's sum, exactly: each step of their mixing
/// counts. A title and a media type are printed as far as 4 × their max.
#[test]
fn a_print_and_a_sum_are_exactly_theirs() {
    assert_eq!(docs::fingerprint(&text_doc("notes.txt", "one\ntwo\nthree\n")), 0x2ea3_51ca_963f_d8e3);
    assert_eq!(docs::read(&b64(b"hello world"), true, None).sum, 0xda59_4d7b_0824_9713);
    let titled = |t: &str| json!({"type": "document", "title": t, "source": {"type": "text", "media_type": "text/plain", "data": "x"}});
    assert_ne!(docs::fingerprint(&titled(&format!("{}a", "n".repeat(280)))), docs::fingerprint(&titled(&format!("{}b", "n".repeat(280)))));
    let typed = |m: &str| json!({"type": "document", "title": "t", "source": {"type": "text", "media_type": m, "data": "x"}});
    assert_ne!(docs::fingerprint(&typed(&format!("{}a", "m".repeat(80)))), docs::fingerprint(&typed(&format!("{}b", "m".repeat(80)))));
    // At its max, base64 is read.
    assert_eq!(docs::decoded_len(&"A".repeat(DOC_ENCODED_MAX)), Ok(DOC_ENCODED_MAX / 4 * 3));
}

/// Each document's source taken from its message, in its chips' order,
/// left empty: handed to its job, never copied.
#[test]
fn a_messages_sources_are_taken_in_its_chips_order() {
    let mut blocks = vec![
        text_doc("a.txt", "aa"),
        json!({"type": "tool_result", "tool_use_id": "t1", "content": [text_doc("b.txt", "bb"), {"type": "text", "text": "r"}]}),
        json!({"type": "document", "source": {"type": "url", "url": "https://example.com"}}),
        pdf("c.pdf"),
    ];
    let names: Vec<String> = docs::chips(&blocks, 0).iter().map(|c| c.name().to_string()).collect();
    let got = docs::take_sources(&mut blocks);
    assert_eq!(names.len(), got.len());
    assert_eq!(&got[..2], ["aa", "bb"]);
    assert_eq!((got[2].as_str(), got[3].len()), ("", b64(&pdf_bytes()).len()));
    assert_eq!(blocks[0]["source"]["data"], "", "taken: left empty");
    assert_eq!(blocks[1]["content"][0]["source"]["data"], "");
}

/// A text document's one read: kept as far as asked (all of it, or its
/// lines up to a cut), or only checked.
#[test]
fn a_text_document_is_read_once_kept_as_far_as_asked() {
    heap::mine();
    let text = "line\n".repeat(800_000);
    let r = docs::read(&text, false, None);
    assert_eq!((r.len, r.text, r.kept.is_none()), (text.len(), true, true), "only checked");
    assert_eq!(docs::read(&text, false, Some(12)).kept.as_deref(), Some("line\nline\n"));
    assert_eq!(docs::read(&text, false, Some(text.len())).kept.as_deref(), Some(text.as_str()));
    let (r, rise): (Read, isize) = heap::rise(|| docs::read(&text, false, None));
    assert!(r.kept.is_none() && rise < 64 << 10, "checked, nothing copied: rose {rise} bytes");
    // Empty: kept, and empty.
    assert_eq!(docs::read("", false, Some(0)).kept.as_deref(), Some(""));
}

#[test]
fn base64_text_is_read_once_and_decoded_no_further_than_kept() {
    heap::mine();
    let text = "ab\ncd\nef";
    let e = b64(text.as_bytes());
    assert_eq!(docs::read(&e, true, Some(4)).kept.as_deref(), Some("ab\n"));
    let r = docs::read(&e, true, Some(8));
    assert_eq!((r.len, r.unread, r.text, r.kept.as_deref()), (8, None, true, Some(text)));
    // Cut mid-character: up to its last whole one, then its line.
    assert_eq!(docs::read(&b64("aé".as_bytes()), true, Some(2)).kept.as_deref(), Some("a"));
    // Not base64: unread, nothing kept.
    let r = docs::read("aGVs bG8=", true, Some(9));
    assert_eq!((r.len, r.unread, r.kept), (0, Some(Unread::BadBase64), None));
    // Not UTF-8: not text, nothing kept.
    let r = docs::read(&b64(b"ok \xff"), true, Some(4));
    assert_eq!((r.len, r.text, r.kept), (4, false, None));
    // An excerpt decodes no more than it keeps.
    let big = b64("x".repeat(3 << 20).as_bytes());
    let (r, rise): (Read, isize) = heap::rise(|| docs::read(&big, true, Some(1 << 20)));
    assert!(r.kept.as_ref().is_some_and(|t| t.len() == 1 << 20) && r.len == 3 << 20, "{}", r.len);
    assert!(rise < (2 << 20) + (64 << 10), "decoded at most what it kept: rose {rise} bytes");
    let (r, rise): (Read, isize) = heap::rise(|| docs::read(&big, true, None));
    assert!(r.kept.is_none() && r.text && rise < 64 << 10, "only checked: rose {rise} bytes");
}

/// A chip reads no more than its first bytes, whatever its size: on the
/// UI thread, nothing is decoded (R187-01).
#[test]
fn a_chip_reads_no_more_than_its_first_bytes() {
    heap::mine();
    let big: Vec<u8> = pdf_bytes().into_iter().cycle().take(8 << 20).collect();
    let b = b64_doc("application/pdf", &big);
    let before = docs::decoded_here();
    let (c, rise): (DocChip, isize) = heap::rise(|| docs::chip(&b, 0, 0, None));
    assert_eq!((c.kind, c.len, c.checked), (DocKind::Pdf, 8 << 20, true));
    assert!(rise < 64 << 10, "rose {rise} bytes");
    let text = b64_doc("text/plain", "x".repeat(8 << 20).as_bytes());
    let c = docs::chip(&text, 0, 0, None);
    assert_eq!((c.kind, c.len, c.checked), (DocKind::Text, 8 << 20, false));
    assert_eq!(docs::decoded_here() - before, 18, "two chips' first 12 characters, 9 bytes each");
    // The transcript's fold of four at their most: nothing decoded but
    // their first bytes.
    let content: Vec<Value> = (0..4).map(|i| b64_doc("text/plain", format!("{i}\n").repeat(4 << 20).as_bytes())).collect();
    let h = vec![msg("user", Value::Array(content))];
    let before = docs::decoded_here();
    let t = std::time::Instant::now();
    let mut tr = Transcript::new();
    tr.apply_history(&h);
    println!("MEASURE transcript fold of 4 x 8 MiB base64 text: {:?}", t.elapsed());
    assert_eq!(docs::decoded_here() - before, 4 * 9);
    // Its whole read decodes it all, once.
    let before = docs::decoded_here();
    let src = b64("x".repeat(8 << 20).as_bytes());
    assert_eq!(docs::read(&src, true, None).len, 8 << 20);
    assert_eq!(docs::decoded_here() - before, 8 << 20);
}

fn msg(role: &str, content: Value) -> Value {
    json!({"role": role, "content": content, "_synaps_at": "2026-12-12T14:00:00Z"})
}

fn history() -> Vec<Value> {
    vec![
        msg("user", json!([{"type": "text", "text": "read these"}, text_doc("notes.txt", "one\ntwo\n"), pdf("spec.pdf")])),
        msg("assistant", json!([{"type": "tool_use", "id": "t1", "name": "fetch", "input": {}}])),
        msg(
            "user",
            json!([{"type": "tool_result", "tool_use_id": "t1", "content": [{"type": "text", "text": "got it"}, text_doc("r.txt", "r")]}]),
        ),
    ]
}

fn doc_events(events: &[FileEvent<'_>]) -> Vec<(u64, u32, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            FileEvent::Doc(d) => Some((d.chip.key.message, d.chip.key.block, d.chip.name().to_string())),
            _ => None,
        })
        .collect()
}

#[test]
fn each_document_is_folded_once_from_the_history() {
    let h = history();
    let mut fold = FileFold::new();
    let mut ledger = Ledger::default();
    let events = fold.history(&h, &mut ledger);
    assert_eq!(doc_events(&events), [(0, 0, "notes.txt".into()), (0, 1, "spec.pdf".into()), (2, 0, "r.txt".into())]);
    let text = events.iter().find_map(|e| match e {
        FileEvent::Doc(d) if d.chip.name() == "notes.txt" => Some(d),
        _ => None,
    });
    let text = text.unwrap();
    assert_eq!((text.chip.len, text.at.as_deref()), (8, Some("2026-12-12T14:00:00Z")));
    // Nothing admitted here: a text document is the desk's to admit, and
    // its job's to read.
    assert!(ledger.asked.is_empty(), "{:?}", ledger.asked);
    // The next round folds only what's new.
    let more = vec![msg("user", json!("thanks"))];
    assert!(doc_events(&fold.history(&more, &mut ledger)).is_empty());
    // Live, a result is a preview: no document.
    let live = decode_event(&json!({"ev": "stream", "event": {"kind": "llm", "llm": "tool_result", "tool_id": "t1", "result": "got it"}}));
    let Ok(SessionEvent::Stream { event: StreamEvent::Llm(e) }) = live else { panic!("{live:?}") };
    assert!(doc_events(&fold.live(&e, "", &mut ledger)).is_empty());
}

fn chips_of(t: &Transcript) -> Vec<(String, Vec<String>)> {
    t.items()
        .iter()
        .filter_map(|i| {
            let d = i.docs.as_deref()?;
            Some((format!("{:?}", i.kind), d.iter().map(|c| format!("{}#{}:{}", c.key.message, c.key.block, c.name())).collect()))
        })
        .collect()
}

#[test]
fn a_chip_for_every_document_on_its_row_once() {
    let mut t = Transcript::new();
    t.apply_history(&history());
    let want = vec![
        ("User".to_string(), vec!["0#0:notes.txt".to_string(), "0#1:spec.pdf".to_string()]),
        ("Tool".to_string(), vec!["2#0:r.txt".to_string()]),
    ];
    assert_eq!(chips_of(&t), want);
    let tool = t.items().iter().find(|i| i.tool.as_ref().is_some_and(|c| c.tool_id == "t1")).unwrap();
    assert_eq!(tool.docs.as_deref().map(|d| d.len()), Some(1), "the result's on its call's row");
    // The next round appended: nothing again.
    t.apply_update(&HistoryUpdate::Append { base_len: 3, messages: vec![msg("user", json!("thanks"))] }).unwrap();
    assert_eq!(chips_of(&t), want);
    // The whole history again (a resync): the same chips, once.
    t.apply_update(&HistoryUpdate::Replace { messages: history() }).unwrap();
    assert_eq!(chips_of(&t), want);
    // A document alone: a row of its own.
    let mut t = Transcript::new();
    t.apply_history(&[msg("user", json!([text_doc("only.txt", "x")]))]);
    assert_eq!(chips_of(&t), [("User".to_string(), vec!["0#0:only.txt".to_string()])]);
}
