//! Documents on the wire (synaps-desk open files, P2b; DESIGN §3.1, §3.2,
//! §5): a chip for every document block, a user message's and a tool
//! result's; a PDF told by its bytes and never kept as text; base64
//! bounded before it's decoded and counted as it is; a text document
//! admitted before it's copied; each document folded once.

mod heap;

use serde_json::{Value, json};
use synaps_client::HistoryUpdate;
use synaps_client::protocol::{SessionEvent, StreamEvent, decode_event};
use synaps_client::transcript::Transcript;
use synaps_client::transcript::capture::{Admission, Admit, FileEvent, FileFold, Payload, Provenance, Refused};
use synaps_client::transcript::docs::{self, DOC_ENCODED_MAX, DOC_TITLE_MAX, DocChip, DocKind, Unread};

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
    assert_eq!(kind(&b64_doc("text/plain", b"\xff\xfe")), DocKind::Other, "not UTF-8");
    assert_eq!(kind(&b64_doc("text/plain", b"ok \xc3")), DocKind::Other, "a cut character");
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
    // Its key's hash is its source's: another text is another document.
    assert_ne!(docs::chip(&text_doc("c.txt", "c"), 7, 2, None).key, docs::chip(&text_doc("c.txt", "d"), 7, 2, None).key);
}

#[test]
fn a_text_document_is_admitted_before_its_copied() {
    heap::mine();
    let text = "line\n".repeat(800_000);
    let b = text_doc("big.txt", &text);
    let chip = docs::chip(&b, 0, 0, None);
    let mut ledger = Ledger { answer: Some(Admission::Refuse(Refused::NoRoom)), ..Default::default() };
    let (p, rise) = heap::rise(|| docs::payload(&b, &chip, &mut ledger));
    assert_eq!(ledger.asked, [(text.len(), Provenance::Document)]);
    assert_eq!(p, Payload::Refused { len: text.len(), why: Refused::NoRoom });
    assert!(rise < 64 << 10, "refused, nothing copied: rose {rise} bytes");
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(12)), ..Default::default() };
    assert_eq!(docs::payload(&b, &chip, &mut ledger), Payload::Excerpt { text: "line\nline\n".into(), len: text.len() });
    let mut ledger = Ledger::default();
    assert_eq!(docs::payload(&b, &chip, &mut ledger), Payload::Kept(text.as_str().into()));
}

#[test]
fn base64_text_is_admitted_by_its_decoded_length_before_its_decoded() {
    heap::mine();
    let text = "ab\ncd\nef";
    let b = b64_doc("text/plain", text.as_bytes());
    let chip = docs::chip(&b, 0, 0, None);
    assert_eq!(chip.kind, DocKind::Text);
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(4)), ..Default::default() };
    assert_eq!(docs::payload(&b, &chip, &mut ledger), Payload::Excerpt { text: "ab\n".into(), len: 8 });
    assert_eq!(ledger.asked, [(8, Provenance::Document)]);
    let mut ledger = Ledger::default();
    assert_eq!(docs::payload(&b, &chip, &mut ledger), Payload::Kept(text.into()));
    // Refused: not a byte of it decoded.
    let big = "x".repeat(3 << 20);
    let b = b64_doc("text/plain", big.as_bytes());
    let chip = docs::chip(&b, 0, 0, None);
    let mut ledger = Ledger { answer: Some(Admission::Refuse(Refused::OverMax)), ..Default::default() };
    let (p, rise) = heap::rise(|| docs::payload(&b, &chip, &mut ledger));
    assert_eq!(p, Payload::Refused { len: big.len(), why: Refused::OverMax });
    assert!(rise < 64 << 10, "rose {rise} bytes");
    // An excerpt decodes no more than it was allowed.
    let mut ledger = Ledger { answer: Some(Admission::Excerpt(1 << 20)), ..Default::default() };
    let (p, rise) = heap::rise(|| docs::payload(&b, &chip, &mut ledger));
    assert!(matches!(&p, Payload::Excerpt { text, len } if text.len() == 1 << 20 && *len == big.len()), "{:?}", p.len());
    assert!(rise < (2 << 20) + (64 << 10), "decoded at most what it was allowed: rose {rise} bytes");
}

#[test]
fn a_pdfs_bytes_are_never_kept_nor_asked_for() {
    heap::mine();
    let b = pdf("a.pdf");
    let chip = docs::chip(&b, 0, 0, None);
    let mut ledger = Ledger::default();
    assert_eq!(docs::payload(&b, &chip, &mut ledger), Payload::None);
    assert!(ledger.asked.is_empty(), "nothing asked: nothing kept");
    // Its chip read it copying nothing but its head.
    let big: Vec<u8> = pdf_bytes().into_iter().cycle().take(8 << 20).collect();
    let b = b64_doc("application/pdf", &big);
    let (c, rise): (DocChip, isize) = heap::rise(|| docs::chip(&b, 0, 0, None));
    assert_eq!((c.kind, c.len), (DocKind::Pdf, 8 << 20));
    assert!(rise < 64 << 10, "rose {rise} bytes");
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
    assert_eq!((&text.payload, text.at.as_deref()), (&Payload::Kept("one\ntwo\n".into()), Some("2026-12-12T14:00:00Z")));
    // Only the text documents asked for room.
    assert_eq!(ledger.asked, [(8, Provenance::Document), (1, Provenance::Document)]);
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
