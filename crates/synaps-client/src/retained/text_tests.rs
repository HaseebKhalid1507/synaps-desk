use serde_json::{Value, json};

use super::*;
use crate::retained::receipts::FINGERPRINT_EDGE;

/// `text` as text parts: split at the LFs `cut` picks (the LF itself
/// is the join), so the parts joined are `text`.
fn parts(text: &str, cut: impl Fn(usize) -> bool) -> Value {
    let mut out = Vec::new();
    let mut part = String::new();
    for (i, piece) in text.split('\n').enumerate() {
        if i > 0 {
            if cut(i) {
                out.push(json!({"type": "text", "text": std::mem::take(&mut part)}));
            } else {
                part.push('\n');
            }
        }
        part.push_str(piece);
    }
    out.push(json!({"type": "text", "text": part}));
    Value::Array(out)
}

/// Every reading of `content` (parts) agrees with `joined`'s, and its
/// scratch is no more than what it reads: the larger of the prefix's and
/// the tail's, said before either is read (R203-05).
fn agrees(content: &Value, joined: &str) {
    let t = ResultText::of(content).expect("text");
    assert_eq!(t.len(), joined.len());
    assert_eq!(t.is_empty(), joined.is_empty());
    assert_eq!(t.fingerprint(), fingerprint(joined), "fingerprint");
    let kept = t.desk_cut();
    assert_eq!(kept, desk_cut(joined), "desk cut");
    let said = t.scratch(kept);
    let (copy, prefix) = t.prefix(kept);
    assert_eq!(&*copy, &joined[..kept]);
    assert!(prefix == 0 || prefix == kept);
    for lane in [Lane::Live, Lane::History, Lane::Journal] {
        let (f, tail) = t.framing(lane);
        assert_eq!(f, framing::parse(joined, lane), "{lane:?}");
        assert!(tail <= FRAMING_SCAN_MAX, "{tail}");
        assert_eq!(said, prefix.max(tail), "said before: {lane:?}");
    }
}

/// R203-01: text parts read as joined, never joined: length,
/// fingerprint, desk cut, prefix and framing, at every split of the
/// daemon's own fixtures.
#[test]
fn parts_read_as_their_join_at_every_split() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/retained");
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for k in [1, 2, 3, 7] {
            agrees(&parts(&text, |i| i % k == 0), &text);
        }
        agrees(&parts(&text, |_| false), &text);
        n += 1;
    }
    assert!(n >= 40, "{n} fixtures");
}

/// Its edges: an empty list, empty parts, a part with no text (skipped,
/// as before), and not text at all.
#[test]
fn its_edges_read_as_the_join() {
    for (content, joined) in [
        (json!([]), ""),
        (json!([{"type": "text", "text": ""}]), ""),
        (json!([{"type": "text", "text": ""}, {"type": "text", "text": ""}]), "\n"),
        (json!([{"type": "text", "text": "a"}, {"type": "text"}, {"type": "text", "text": "b"}]), "a\nb"),
        (json!("plain"), "plain"),
    ] {
        agrees(&content, joined);
    }
    assert!(ResultText::of(&json!([{"type": "text", "text": "a"}, {"type": "image"}])).is_none());
    assert!(ResultText::of(&json!(7)).is_none());
    assert_eq!(ResultText::default().len(), 0);
    assert_eq!(ResultText::str("abc").len(), 3);
}

/// Past `OUTPUT_PAYLOAD_MAX`: the cut at the last LF within it, a part's
/// or the join's, or at a char boundary when there's none; the ends
/// that a fingerprint reads straddling parts.
#[test]
fn the_desk_cut_and_the_ends_read_across_parts() {
    let max = OUTPUT_PAYLOAD_MAX;
    let wide = "日".repeat(max / 3 + 7);
    let cases: Vec<Vec<String>> = vec![
        // The join's LF is the last within the cap.
        vec!["x".repeat(max - 10), "y".repeat(100)],
        // A part's own LF, past the join's.
        vec!["x".repeat(max / 2), format!("{}\n{}", "y".repeat(max / 4), "z".repeat(max))],
        // A later part's LFs, one within the cap and one past it.
        vec!["x".repeat(max / 2), format!("{}\n{}\n{}", "y".repeat(max / 2 - 5), "z".repeat(100), "w".repeat(10))],
        // No LF within the cap: a char boundary.
        vec![format!("ab{wide}"), "tail".into()],
        vec![wide],
        // The cap exactly at a part's end, and at the join's LF.
        vec!["x".repeat(max), "y".into()],
        vec!["x".repeat(max - 1), "y".repeat(10)],
        // Small parts straddling both fingerprint edges.
        (0..3 * FINGERPRINT_EDGE / 5).map(|i| format!("{i:04}")).collect(),
    ];
    for c in cases {
        let content = Value::Array(c.iter().map(|t| json!({"type": "text", "text": t})).collect());
        agrees(&content, &c.join("\n"));
    }
}

/// What it copies: a prefix one part holds, straight into the retained
/// text; one across parts, assembled once (`kept` bytes of scratch). A
/// framing tail one part holds, borrowed.
#[test]
fn scratch_is_none_within_a_part_and_bounded_across() {
    let one = json!([{"type": "text", "text": "x".repeat(20_000)}, {"type": "text", "text": "tail"}]);
    let t = ResultText::of(&one).unwrap();
    assert_eq!(t.prefix(10_000).1, 0, "one part holds it");
    assert_eq!(t.prefix(t.len()).1, t.len(), "across parts: assembled once");
    let (_, scratch) = t.framing(Lane::History);
    assert_eq!(scratch, FRAMING_SCAN_MAX, "the tail spans the parts");
    // Said before (R203-05): the tail's alone, or the prefix's, the larger.
    assert_eq!(t.scratch(10_000), FRAMING_SCAN_MAX);
    assert_eq!(t.scratch(t.len()), t.len());
    let end = json!([{"type": "text", "text": "x"}, {"type": "text", "text": "y".repeat(20_000)}]);
    let t = ResultText::of(&end).unwrap();
    assert_eq!(t.framing(Lane::History).1, 0, "the last part holds its tail");
    assert_eq!((t.scratch(1), t.scratch(2), t.scratch(t.len())), (0, 2, t.len()), "the prefix's alone");
    // The tail exactly the last part, from its first byte: still its own.
    let exact = json!([{"type": "text", "text": "x".repeat(10)}, {"type": "text", "text": "y".repeat(FRAMING_SCAN_MAX)}]);
    let t = ResultText::of(&exact).unwrap();
    assert_eq!(t.framing(Lane::History).1, 0, "a part's first byte starts it");
    assert_eq!(t.prefix(10).1, 0);
    assert_eq!((t.scratch(10), t.scratch(11)), (0, 11));
    // A string: none, whatever it keeps.
    let s = "z\n".repeat(FRAMING_SCAN_MAX);
    assert_eq!(ResultText::str(&s).scratch(s.len()), 0);
    // A tail starting inside a middle part, mid-char: its first char
    // boundary there, then exactly the rest assembled.
    let mid = json!([{"type": "text", "text": "a".repeat(100)}, {"type": "text", "text": "é".repeat(5000)}, {"type": "text", "text": "c".repeat(100)}]);
    let t = ResultText::of(&mid).unwrap();
    assert_eq!(t.len(), 10_202);
    assert_eq!(t.framing(Lane::History).1, 10_202 - 2011, "from 2,010 up to the boundary at 2,011");
    assert_eq!(t.scratch(100), 10_202 - 2011);
    agrees(&mid, &format!("{}\n{}\n{}", "a".repeat(100), "é".repeat(5000), "c".repeat(100)));
}

/// Its outcome (`retained-output.md` §3), kept on its entry: read from its
/// two ends, a string's or parts' alike, as the whole text classifies
/// (`is_error` as its block says): a cancel with its output before it, or
/// its words alone; a failure's or a denial's opening across parts; the
/// command stopped at its limit. Its scratch is the framing's, no more.
#[test]
fn its_outcome_is_read_at_its_ends() {
    use crate::transcript::{ToolOutcome, tool_outcome};
    let body = "a line of its output\n".repeat(1000);
    let note = "[Canceled by user before the tool finished; the output above is partial.]";
    let cases: [(String, bool, Outcome); 9] = [
        (format!("{body}\n{note}"), false, Outcome { of: ToolOutcome::Cancelled, alone: false }),
        (format!("its output until then\n\n{note}"), false, Outcome { of: ToolOutcome::Cancelled, alone: false }),
        ("Canceled by user".into(), false, Outcome { of: ToolOutcome::Cancelled, alone: true }),
        (format!("Canceled by user before {body}"), false, Outcome::OK),
        (format!("Tool call denied: {body}"), false, Outcome { of: ToolOutcome::Denied, alone: false }),
        (format!("Tool execution failed: {body}"), false, Outcome { of: ToolOutcome::Failed, alone: false }),
        (body.clone(), true, Outcome { of: ToolOutcome::Failed, alone: false }),
        (
            format!("{body}[output truncated at 30000 bytes: the command was stopped]\n"),
            false,
            Outcome { of: ToolOutcome::Unknown, alone: false },
        ),
        (body.clone(), false, Outcome::OK),
    ];
    for (text, is_error, want) in cases {
        assert_eq!(tool_outcome(&text, is_error), want.of, "the whole text's");
        let one = ResultText::str(&text);
        let (f, o, scratch) = one.ends(Lane::History, is_error);
        assert_eq!((f, o, scratch), (framing::parse(&text, Lane::History), want, 0), "{:?}", &text[..text.len().min(40)]);
        // As parts, split at every 7th LF and at every LF: its opening
        // and its tail across parts.
        for c in [parts(&text, |i| i % 7 == 0), parts(&text, |_| true)] {
            let t = ResultText::of(&c).expect("text");
            let joined = t.prefix(t.len()).0;
            let (f, o, scratch) = t.ends(Lane::History, is_error);
            assert_eq!(joined.as_ref(), text.as_str());
            assert_eq!(o, want, "parts");
            assert_eq!((f, scratch), t.framing(Lane::History), "its framing's, its scratch");
            assert!(scratch <= FRAMING_SCAN_MAX);
        }
    }
}
