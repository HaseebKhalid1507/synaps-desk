//! A row drawn as plain text, bounded (Shady #191's follow-up): a user
//! row or a reply whose Markdown is pending or refused, a row of the plain
//! rows mode, thinking. Text is laid out whole and every line of it
//! painted each frame (gpui-fast's `paint_lines` culls nothing), so an
//! 8 MiB row drew its first frame in 5.1 s and each after in 164 ms. Such
//! a row draws its head, at most [`HEAD_BYTES`] and [`HEAD_LINES`], then a
//! line saying what's left out, which opens all of it in the file viewer
//! ([`crate::fileview`]). Its text is never cut: find reads all of it, and
//! the viewer shows all of it.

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

/// Where a row's head ends, and what's left out after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cut {
    /// The head's end: a byte offset at a character boundary, at a line's
    /// end (its newline left out) unless `mid`.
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
    // of whole lines exactly that long).
    let b = text.as_bytes();
    let reach = &b[..len.min(bytes + 1)];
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
        Some(at) => {
            let after = &text[at + 1..];
            if after.is_empty() {
                return None;
            }
            Cut { at, mid: false, more: lines_in(after), rest: len - at }
        }
        None => {
            let at = (0..=bytes).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
            Cut { at, mid: true, more: lines_in(&text[at..]).saturating_sub(1), rest: len - at }
        }
    };
    Some(cut)
}

/// Lines in `s`, as [`str::lines`] counts them.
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
