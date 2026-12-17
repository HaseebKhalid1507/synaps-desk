//! A row drawn as plain text, bounded (Shady #191's follow-up): a user
//! row or a reply whose Markdown is pending or refused, a row of the plain
//! rows mode, thinking. Text is laid out whole and every line of it
//! painted each frame (gpui-fast's `paint_lines` culls nothing), so an
//! 8 MiB row drew its first frame in 5.1 s and each after in 164 ms. Such
//! a row draws its head, at most [`HEAD_BYTES`] and [`HEAD_LINES`], then a
//! line saying what's left out, which opens all of it in the file viewer
//! ([`crate::fileview`]). Its text is never cut: find reads all of it, and
//! the viewer shows all of it.
//!
//! A head ends at a line's end (its LF, or its CRLF, left out), else where
//! a grapheme cluster starts ([`grapheme_floor`]: never between a letter
//! and its marks, inside an emoji's sequence or a flag), looked for in
//! [`GRAPHEME_BACK`] bytes; a cluster longer is cut at a character. A
//! final line end past the byte cap (one or two bytes) is drawn with the
//! rest: it hides nothing.

use synaps_client::transcript::Whole;
use unicode_segmentation::UnicodeSegmentation as _;

/// Bytes of a plain-text row drawn at most: its head ends at a line's end
/// in reach, else (one line longer) at a character boundary. Measured on
/// CI's release build with the real text system, an 8 MiB row of each
/// kind, its update and first draw (frames after: 2.1–2.6 ms, the window
/// with a short row 1.5 ms): 8 KiB 16–21 ms, 16 KiB 19–23 ms, **32 KiB
/// 25–28 ms** (distinct lines, wrapping lines, one line), 64 KiB 37–64
/// ms, 128 KiB 57–82 ms.
pub(crate) const HEAD_BYTES: usize = 32 << 10;
/// Lines of it drawn at most: each line is laid out and painted on its
/// own. With bytes unbound, 512 lines took 20 ms (newline-dense text,
/// distinct short lines), 2,048 lines 22–47 ms.
pub(crate) const HEAD_LINES: usize = 512;
/// How far back a cut looks for the start of the grapheme cluster it's in
/// (bytes): a letter with a few dozen marks, the longest emoji sequences.
/// Bounded, so a cut is never more work than this whatever the text.
pub(crate) const GRAPHEME_BACK: usize = 128;

/// Where a row's head ends, and what's left out after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cut {
    /// The head's end: a byte offset where a grapheme cluster starts, at a
    /// line's end (its LF or CRLF left out) unless `mid`.
    pub(crate) at: usize,
    /// The head ends inside a line: none ends in reach.
    pub(crate) mid: bool,
    /// Whole lines after the head's last.
    pub(crate) more: usize,
    /// Bytes after the head.
    pub(crate) rest: usize,
}

/// `text`'s head, if it's longer than [`HEAD_BYTES`] or [`HEAD_LINES`]
/// (`None`: it's drawn whole).
pub(crate) fn cut(text: &str) -> Option<Cut> {
    cut_at(text, HEAD_BYTES, HEAD_LINES)
}

/// [`cut`] at `bytes` and `lines` (at least one of each).
pub(crate) fn cut_at(text: &str, bytes: usize, lines: usize) -> Option<Cut> {
    let len = text.len();
    if len <= bytes && lines_in(text) <= lines {
        return None;
    }
    // The line ends in reach: up to the byte cap (one there ends a head
    // of whole lines exactly that long, a CRLF's LF too).
    let b = text.as_bytes();
    let crlf = usize::from(b.get(bytes) == Some(&b'\r'));
    let reach = &b[..len.min(bytes + 1 + crlf)];
    let mut ends = reach.iter().enumerate().filter(|(_, c)| **c == b'\n').map(|(i, _)| i);
    let (mut n, mut last) = (0, None);
    let by_lines = loop {
        let Some(i) = ends.next() else { break None };
        n += 1;
        last = Some(i);
        if n == lines {
            break Some(i);
        }
    };
    // Its first `lines` lines; else as many whole lines as fill at least
    // half the cap; else cut in a line, at a character.
    let at = by_lines.or(last.filter(|&i| 2 * i >= bytes));
    let cut = match at {
        Some(lf) => {
            let after = &text[lf + 1..];
            if after.is_empty() {
                return None;
            }
            // A CRLF left out whole.
            let at = lf - usize::from(lf > 0 && b[lf - 1] == b'\r');
            Cut { at, mid: false, more: lines_in(after), rest: len - at }
        }
        None => {
            let at = grapheme_floor(text, 0, text.floor_char_boundary(bytes));
            Cut { at, mid: true, more: lines_in(&text[at..]).saturating_sub(1), rest: len - at }
        }
    };
    Some(cut)
}

/// Where a cut of `s` at `at` (a character boundary, at or past `after`)
/// lands: the start of the grapheme cluster `at` is in, if that's past
/// `after` and within [`GRAPHEME_BACK`] bytes before it; else `at` itself
/// (a cluster from `after` on, or longer: cut at a character, so a cut
/// always moves on; the text's end is one). What decides a cluster's start
/// is the few characters around it: the text looked at is those bytes
/// before and the character after.
pub(crate) fn grapheme_floor(s: &str, after: usize, at: usize) -> usize {
    let Some(next) = s[at..].chars().next() else { return at };
    let from = s.floor_char_boundary(at.saturating_sub(GRAPHEME_BACK).max(after));
    let to = at + next.len_utf8();
    let rel = at - from;
    let start = s[from..to].grapheme_indices(true).map(|(i, _)| i).take_while(|&i| i <= rel).last().unwrap_or(0);
    if start == 0 { at } else { from + start }
}

/// Lines in `s`, as [`str::lines`] counts them.
/// A tool's well: the first `lines` lines of its output as its row holds
/// it (`result`), joined by LF (a line's CR left out, as `str::lines`
/// does), and what the output has after them (`None`: nothing). The client
/// keeps a result's first 4 KiB, then `…`, with the whole's size
/// (`whole`): what's left out is the whole's, never the kept part's alone,
/// and a line cut where the kept part ends goes on (its `…` left out of
/// the line: the well's last line says so).
pub(crate) fn well(result: &str, whole: Option<Whole>, lines: usize) -> (String, Option<Cut>) {
    let text = if whole.is_some() { result.strip_suffix('…').unwrap_or(result) } else { result };
    let (mut shown, mut n, mut at, mut next) = (String::new(), 0, 0, 0);
    for l in text.split_inclusive('\n').take(lines) {
        let body = l.strip_suffix('\n').map_or(l, |b| b.strip_suffix('\r').unwrap_or(b));
        if n > 0 {
            shown.push('\n');
        }
        shown.push_str(body);
        (n, at, next) = (n + 1, next + body.len(), next + l.len());
    }
    let ended = next < text.len() || text.ends_with('\n');
    let (bytes, total) = match whole {
        Some(w) => (w.bytes, w.lines),
        None if next < text.len() => (text.len(), lines_in(text)),
        None => return (shown, None),
    };
    // Cut inside a line (where the kept part ends): a CR there, its LF
    // perhaps next, isn't drawn.
    if !ended && shown.ends_with('\r') {
        shown.pop();
        at -= 1;
    }
    (shown, Some(Cut { at, mid: !ended, more: total.saturating_sub(n), rest: bytes.saturating_sub(at) }))
}

fn lines_in(s: &str) -> usize {
    let ends = s.bytes().filter(|&c| c == b'\n').count();
    ends + usize::from(!s.is_empty() && !s.ends_with('\n'))
}

/// Find's current match in a row cut at `c`, if it's past the head (ends
/// after it): the row's last line is where it is, and the tab opens at it.
/// One ending where the head does is the head's.
pub(crate) fn current_past<'a>(marks: &'a [(std::ops::Range<usize>, bool)], c: &Cut) -> Option<&'a std::ops::Range<usize>> {
    marks.iter().find(|(r, current)| *current && r.end > c.at).map(|(r, _)| r)
}

/// What's left out of a row cut at `c`, as its last line says it.
pub(crate) fn words(c: &Cut) -> String {
    let lines = |n: usize| match n {
        1 => "1 more line".to_string(),
        n => format!("{} more lines", crate::wirefiles::grouped(n as u64)),
    };
    let size = crate::wirefiles::size(c.rest);
    match (c.mid, c.more) {
        (false, n) => format!("… {} ({size})", lines(n)),
        (true, 0) => format!("… this line goes on ({size})"),
        (true, n) => format!("… this line goes on, then {} ({size})", lines(n)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the client keeps of a result: its first `n` bytes (at a
    /// character) and `…`, with the whole's size, if it's longer.
    fn kept(s: &str, n: usize) -> (String, Option<Whole>) {
        if s.len() <= n { (s.to_string(), None) } else { (format!("{}…", &s[..s.floor_char_boundary(n)]), Some(Whole::of(s))) }
    }

    fn shown(s: &str, n: usize, lines: usize) -> (String, Option<(bool, usize, usize)>) {
        let (r, w) = kept(s, n);
        let (t, c) = well(&r, w, lines);
        (t, c.map(|c| (c.mid, c.more, c.rest)))
    }

    /// A well: its first lines, joined by LF (CRLF's CR left out); what
    /// the whole output has after them, never what the client kept of it
    /// alone: cut in a line where the kept part ends, that line goes on
    /// (its `…`, or a CR before an LF perhaps, never drawn); cut at a line's
    /// end, the lines after. All of it shown, nothing (an output's own `…`
    /// kept).
    #[test]
    fn a_wells_first_lines_and_what_the_whole_output_has_after_them() {
        assert_eq!(shown("a\nb\n", 64, 12), ("a\nb".into(), None));
        assert_eq!(shown("", 64, 12), (String::new(), None));
        assert_eq!(shown("and so on…", 64, 12), ("and so on…".into(), None));
        // More lines than shown, all kept: the rest counted in it.
        let t = "1\r\n2\r\n3\r\n4\r\n";
        assert_eq!(shown(t, 64, 2), ("1\n2".into(), Some((false, 2, t.len() - 4))));
        // Kept in part, past the lines shown: the whole's lines and bytes.
        let t = "1\n2\n3\n".to_string() + &"x".repeat(100) + "\nlast\n";
        assert_eq!(shown(&t, 20, 2), ("1\n2".into(), Some((false, 3, t.len() - 3))));
        // Cut in a line, in the lines shown: it goes on, then the rest.
        let t = "a\n".to_string() + &"y".repeat(100) + "\nz\n";
        let (r, w) = kept(&t, 40);
        let (text, cut) = well(&r, w, 12);
        assert_eq!((text.as_str(), cut), (&t[..40], Some(Cut { at: 40, mid: true, more: 1, rest: t.len() - 40 })));
        // One line: it goes on.
        let t = "q".repeat(100);
        assert_eq!(shown(&t, 40, 12), ("q".repeat(40), Some((true, 0, 60))));
        // Cut at a line's end: the lines after.
        let t = "y".repeat(39) + "\nmore\nand more";
        assert_eq!(shown(&t, 40, 12), ("y".repeat(39), Some((false, 2, t.len() - 39))));
        // Cut between a CR and its LF: the CR isn't drawn.
        let t = "y".repeat(39) + "\r\nz\n";
        assert_eq!(shown(&t, 40, 12), ("y".repeat(39), Some((true, 1, t.len() - 39))));
        // At a character: its bytes counted from where the kept part ends.
        let t = "é".repeat(30);
        assert_eq!(shown(&t, 41, 12), ("é".repeat(20), Some((true, 0, 20))));
    }

    fn head(text: &str, bytes: usize, lines: usize) -> Option<(&str, bool, usize, usize)> {
        cut_at(text, bytes, lines).map(|c| (&text[..c.at], c.mid, c.more, c.rest))
    }

    #[test]
    fn finds_current_match_past_the_head_is_its_last_lines() {
        let c = Cut { at: 10, mid: false, more: 1, rest: 5 };
        assert_eq!(current_past(&[], &c), None);
        assert_eq!(current_past(&[(2..4, true), (12..14, false)], &c), None, "the current in the head; another past it");
        assert_eq!(current_past(&[(6..10, true)], &c), None, "ending where the head does");
        assert_eq!(current_past(&[(2..4, false), (8..11, true)], &c), Some(&(8..11)), "ending past it");
        assert_eq!(current_past(&[(12..14, false), (16..18, true)], &c), Some(&(16..18)), "the current, not the first");
    }

    #[test]
    fn a_short_text_is_drawn_whole() {
        for t in ["", "a", "a\nb", "a\nb\n", "abcd", "ab\ncd\n"] {
            assert_eq!(cut_at(t, 6, 2), None, "{t:?}");
        }
        // As many lines as allowed, the last ended or not; as many bytes.
        assert_eq!(cut_at("a\nb\n", 4, 2), None);
        assert_eq!(cut_at("abcdef", 6, 1), None);
        // A trailing newline past the byte cap hides nothing.
        assert_eq!(cut_at("abcdef\n", 6, 2), None);
    }

    #[test]
    fn too_many_lines_cut_after_the_last_allowed() {
        assert_eq!(head("a\nb\nc", 100, 2), Some(("a\nb", false, 1, 2)));
        assert_eq!(head("a\nb\nc\n", 100, 2), Some(("a\nb", false, 1, 3)));
        assert_eq!(head("a\nb\nc\nd\ne", 100, 1), Some(("a", false, 4, 8)));
        // Newline-dense: empty lines are lines.
        assert_eq!(head("\n\n\n\n", 100, 2), Some(("\n", false, 2, 3)));
    }

    #[test]
    fn too_many_bytes_cut_at_a_line_end_in_reach() {
        // The last line end in the cap's second half.
        assert_eq!(head("aaaa\nbbbb\ncccc\n", 12, 100), Some(("aaaa\nbbbb", false, 1, 6)));
        // A line ending at the cap exactly: all of it.
        assert_eq!(head("aaaa\nbbbb\ncccc", 9, 100), Some(("aaaa\nbbbb", false, 1, 5)));
        // The lines cap first.
        assert_eq!(head("aa\nbb\ncc\ndd\n", 9, 2), Some(("aa\nbb", false, 2, 7)));
    }

    #[test]
    fn one_enormous_line_is_cut_at_a_character() {
        let big = "x".repeat(100);
        assert_eq!(head(&big, 10, 4), Some(("xxxxxxxxxx", true, 0, 90)));
        // A line end too early (before the cap's half): cut in the line.
        let t = format!("ab\n{big}\nc");
        assert_eq!(head(&t, 10, 4), Some(("ab\nxxxxxxx", true, 1, t.len() - 10)));
        // Never inside a character: a 4-byte one straddling the cap.
        let t = format!("abcdefgh{}", "😀".repeat(10));
        assert_eq!(head(&t, 10, 4).map(|h| h.0), Some("abcdefgh"));
        assert_eq!(head(&t, 12, 4).map(|h| h.0), Some("abcdefgh😀"));
        let t = "é".repeat(20);
        assert_eq!(head(&t, 7, 4).map(|h| (h.0.len(), h.3)), Some((6, 34)));
    }

    /// Shady #192 R192-05: CRLF lines. A head never ends on a CR: its
    /// line end is left out whole, wherever the caps fall (the byte cap
    /// before the CR, on it, between it and its LF; the lines cap); what's
    /// left out counts it. A lone CR isn't a line end.
    #[test]
    fn a_crlf_line_end_is_left_out_whole() {
        let t = "aaaa\r\nbbbb\r\ncccc\r\n";
        assert_eq!(head(t, 12, 100), Some(("aaaa\r\nbbbb", false, 1, 8)), "the last line end in reach");
        let t = "aaaa\r\nbbbb\r\ncccc";
        assert_eq!(head(t, 11, 100), Some(("aaaa\r\nbbbb", false, 1, 6)), "the cap between a CR and its LF");
        assert_eq!(head(t, 10, 100), Some(("aaaa\r\nbbbb", false, 1, 6)), "the cap on a CR: a head exactly that long");
        assert_eq!(head(t, 9, 100), Some(("aaaa", false, 2, 12)), "the cap before it: the line before");
        assert_eq!(head("a\r\nb\r\nc", 100, 1), Some(("a", false, 2, 6)), "the lines cap");
        assert_eq!(head("a\r\nb\r\nc\r\n", 100, 2), Some(("a\r\nb", false, 1, 5)));
        assert_eq!(head("\r\n\r\n\r\n", 100, 1), Some(("", false, 2, 6)), "empty lines are lines");
        assert_eq!((head("\nabc", 100, 1), head("\r\nabc", 100, 1)), (Some(("", false, 1, 4)), Some(("", false, 1, 5))), "the first");
        // A final CRLF past the byte cap hides nothing.
        assert_eq!(cut_at("abcdef\r\n", 6, 2), None);
        assert_eq!(cut_at("abcdef\r\n", 7, 2), None);
        // A lone CR is in its line.
        assert_eq!(head("aaaa\rbbbb\rcccc", 7, 100), Some(("aaaa\rbb", true, 0, 7)));
    }

    /// Shady #192 R192-05: a head cut in a line ends where a grapheme
    /// cluster starts: never between a letter and its marks, inside an
    /// emoji's ZWJ sequence or its skin tone, or between a flag's two
    /// letters. A cluster longer than [`GRAPHEME_BACK`]: at a character.
    #[test]
    fn a_cut_in_a_line_never_splits_a_grapheme() {
        // `e` and two marks: 5 bytes a cluster, from byte 8.
        let t = format!("abcdefgh{}", "e\u{301}\u{302}".repeat(10));
        assert_eq!(head(&t, 10, 4).map(|h| h.0), Some("abcdefgh"), "in its marks");
        assert_eq!(head(&t, 12, 4).map(|h| h.0), Some("abcdefgh"), "between its marks");
        assert_eq!(head(&t, 13, 4).map(|h| h.0.len()), Some(13), "at the next");
        // 👩‍💻: 4 + 3 + 4 bytes.
        let t = format!("abcdefgh{}", "👩\u{200d}💻".repeat(5));
        assert_eq!(head(&t, 12, 4).map(|h| h.0), Some("abcdefgh"), "after its first");
        assert_eq!(head(&t, 15, 4).map(|h| h.0), Some("abcdefgh"), "after its joiner");
        assert_eq!(head(&t, 19, 4).map(|h| h.0.len()), Some(19));
        // 👍🏽 and 🇳🇴: 8 bytes each.
        for e in ["👍🏽", "🇳🇴"] {
            let t = format!("abcdefgh{}", e.repeat(5));
            assert_eq!(head(&t, 12, 4).map(|h| h.0), Some("abcdefgh"), "{e}");
            assert_eq!(head(&t, 23, 4).map(|h| h.0.len()), Some(16), "{e}");
        }
        // 200 marks on one letter: at a character, never empty.
        let t = format!("a{}", "\u{301}".repeat(200));
        assert_eq!(head(&t, 300, 4).map(|h| h.0.len()), Some(299));
    }

    #[test]
    fn a_grapheme_floor_is_its_clusters_start_in_reach() {
        let s = "ae\u{301}b";
        assert_eq!((grapheme_floor(s, 0, 2), grapheme_floor(s, 0, 4), grapheme_floor(s, 0, 1)), (1, 4, 1));
        assert_eq!((grapheme_floor(s, 0, 0), grapheme_floor(s, 0, s.len())), (0, s.len()), "its ends");
        assert_eq!(grapheme_floor("ab\r\ncd", 0, 3), 2, "a CRLF is one");
        // Past `after` only: a cluster from it on is cut at a character.
        assert_eq!((grapheme_floor(s, 1, 2), grapheme_floor(s, 2, 2), grapheme_floor(s, 3, 2)), (2, 2, 2));
        assert_eq!(grapheme_floor("e\u{301}", 0, 1), 1, "the text's first");
        // Within reach: the cluster's start `GRAPHEME_BACK` bytes back, not
        // one further.
        let marks = |n: usize| format!("ab{}c", "\u{301}".repeat(n));
        let near = marks(GRAPHEME_BACK / 2 - 1);
        assert_eq!(grapheme_floor(&near, 0, near.len() - 1 - 2), 1);
        let far = marks(GRAPHEME_BACK / 2 + 1);
        assert_eq!(grapheme_floor(&far, 0, far.len() - 1 - 2), far.len() - 3);
    }

    #[test]
    fn the_lines_left_out_are_counted_whole() {
        assert_eq!(lines_in(""), 0);
        assert_eq!(lines_in("a"), 1);
        assert_eq!(lines_in("a\n"), 1);
        assert_eq!(lines_in("a\nb"), 2);
        assert_eq!(lines_in("\n\n"), 2);
        // A head cut in a line: the rest of it isn't a line more.
        let t = format!("{}\nb\nc\n", "x".repeat(50));
        assert_eq!(head(&t, 10, 9).map(|h| (h.1, h.2)), Some((true, 2)));
    }

    #[test]
    fn its_last_line_says_what_is_left_out() {
        let c = |mid, more, rest| Cut { at: 1, mid, more, rest };
        assert_eq!(words(&c(false, 1, 5)), "… 1 more line (5 B)");
        assert_eq!(words(&c(false, 191_234, (8 << 20) + (1 << 19))), "… 191,234 more lines (8.5 MiB)");
        assert_eq!(words(&c(true, 0, 3 << 20)), "… this line goes on (3 MiB)");
        assert_eq!(words(&c(true, 1, 2048)), "… this line goes on, then 1 more line (2 KiB)");
        assert_eq!(words(&c(true, 2, 2048)), "… this line goes on, then 2 more lines (2 KiB)");
    }

    #[test]
    fn the_caps_hold_on_eight_mib() {
        let mut big = String::new();
        let mut i = 0u64;
        while big.len() < 8 << 20 {
            use std::fmt::Write as _;
            let _ = writeln!(big, "{i:08} lorem ipsum dolor");
            i += 1;
        }
        let c = cut(&big).expect("cut");
        assert!(c.at <= HEAD_BYTES && big[..c.at].lines().count() <= HEAD_LINES, "{c:?}");
        assert!(!c.mid && big.as_bytes()[c.at] == b'\n');
        assert_eq!(big[..c.at].lines().count() + c.more, big.lines().count());
        assert_eq!(c.at + c.rest, big.len());
        // Newline-dense, and one line.
        let dense = "\n".repeat(8 << 20);
        let c = cut(&dense).expect("cut");
        assert_eq!((c.at, c.more), (HEAD_LINES - 1, (8 << 20) - HEAD_LINES));
        let one = "y".repeat(8 << 20);
        let c = cut(&one).expect("cut");
        assert_eq!((c.at, c.mid, c.more), (HEAD_BYTES, true, 0));
    }
}
