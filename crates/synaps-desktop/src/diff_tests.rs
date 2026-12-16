//! The bounded diff ([`super`], DESIGN §7.6): trimmed by streaming, the
//! middle diffed only within its caps and its deadline (else one block),
//! at most [`MARKS_MAX`] ranges, stopped when asked, within its work, an
//! edit's region known without a diff.

use std::time::{Duration, Instant};

use super::*;

fn later() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn d(old: &str, new: &str) -> Diff {
    diff(Side::whole(old), Side::whole(new), later(), &|| false).expect("not stopped")
}

fn h(old: Range<u32>, new: Range<u32>) -> Hunk {
    Hunk { old, new }
}

/// The head and tail alike are found by streaming, never overlapping; a
/// whole text's line ends are part of its lines (a final newline, a CR).
#[test]
fn trim_streams_the_common_head_and_tail() {
    let t = trim(Side::whole("a\nb\nc\nd\n"), Side::whole("a\nb\nX\nd\n"));
    assert_eq!((t.head, t.tail, t.old, t.new), (2, 1, (4, 6), (4, 6)));
    // Alike: all head, nothing in the middle.
    let t = trim(Side::whole("a\nb\n"), Side::whole("a\nb\n"));
    assert_eq!((t.head, t.tail, t.old, t.new), (2, 0, (4, 4), (4, 4)));
    // A repeated line is the head's, never the tail's too.
    let t = trim(Side::whole("a\na\n"), Side::whole("a\na\na\n"));
    assert_eq!((t.head, t.tail, t.old, t.new), (2, 0, (4, 4), (4, 6)));
    // A final newline lost, a CR gained: each is a changed line.
    assert_eq!(d("x\ny\n", "x\ny").hunks, [h(1..2, 1..2)]);
    assert_eq!(d("x\ny\n", "x\r\ny\n").hunks, [h(0..1, 0..1)]);
}

/// Insertions, deletions, replacements, apart: each a hunk, in order.
#[test]
fn a_diff_finds_each_change() {
    let old = "1\n2\n3\n4\n5\n6\n7\n8\n";
    assert_eq!(d(old, "1\n2\nnew\n3\n4\n5\n6\n7\n8\n").hunks, [h(2..2, 2..3)]);
    assert_eq!(d(old, "1\n2\n3\n6\n7\n8\n").hunks, [h(3..5, 3..3)]);
    assert_eq!(d(old, "1\nB\n3\n4\n5\n6\nG\n8\n").hunks, [h(1..2, 1..2), h(6..7, 6..7)]);
    assert_eq!(d(old, "1\nB\nC\n4\n5\n6\n7\n8\nnine\n").hunks, [h(1..3, 1..3), h(8..8, 8..9)]);
    assert_eq!(d("", "a\nb\n").hunks, [h(0..0, 0..2)]);
    assert_eq!(d("a\nb\n", "").hunks, [h(0..2, 0..0)]);
    assert!(d(old, old).hunks.is_empty());
    assert!(!d(old, "1\nB\n").block);
}

/// A read's lines are compared by their text after the number: lines that
/// moved (another number) are alike.
#[test]
fn a_reads_lines_compare_by_their_text() {
    let old = "     1\ta\n     2\tb\n     3\tc";
    let new = "     1\ta\n     2\tnew\n     3\tb\n     4\tc";
    let x = diff(Side::numbered(old), Side::numbered(new), later(), &|| false).unwrap();
    assert_eq!(x.hunks, [h(1..1, 1..2)]);
    // A read against a whole text (a write's content): the same lines.
    let x = diff(Side::numbered(old), Side::whole("a\nb\nc"), later(), &|| false).unwrap();
    assert!(x.hunks.is_empty(), "{x:?}");
    assert_eq!(Side::numbered(new).lines(), 4);
    assert_eq!(new.split_inclusive('\n').skip(1).map(|p| Side::numbered(new).line(p)).collect::<Vec<_>>(), ["new", "b", "c"]);
}

/// A middle over [`DIFF_LINES_MAX`] lines on a side is one block (what's
/// alike at its ends outside it), never diffed; one at the cap is diffed.
#[test]
fn a_middle_over_the_line_cap_is_one_block() {
    let body = |n: usize, tag: &str| (0..n).map(|i| format!("{tag}{i}\n")).collect::<String>();
    let old = format!("head\n{}tail\n", body(DIFF_LINES_MAX + 1, "a"));
    let new = format!("head\n{}tail\n", body(DIFF_LINES_MAX + 1, "b"));
    let x = d(&old, &new);
    assert!(x.block);
    let n = DIFF_LINES_MAX as u32 + 1;
    assert_eq!(x.hunks, [h(1..1 + n, 1..1 + n)]);
    assert_eq!(block_words(&x.hunks[0]), format!("lines 2–{} replaced", crate::filetext::grouped(u64::from(n) + 1)));
    // At the cap: diffed (its first and last lines changed, the rest alike).
    let old = format!("head\n{}tail\n", body(DIFF_LINES_MAX, "a"));
    let inner: String = (1..DIFF_LINES_MAX - 1).map(|i| format!("a{i}\n")).collect();
    let new = format!("head\nX\n{inner}Y\ntail\n");
    let x = d(&old, &new);
    let n = DIFF_LINES_MAX as u32;
    assert_eq!((x.block, x.hunks), (false, vec![h(1..2, 1..2), h(n..n + 1, n..n + 1)]));
}

/// Past its deadline, one block of the trimmed middle.
#[test]
fn past_the_deadline_is_one_block() {
    let past = Instant::now().checked_sub(Duration::from_millis(1)).unwrap_or_else(Instant::now);
    let asked = std::cell::Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        false
    };
    let x = diff(Side::whole("a\nb\nc\nd\n"), Side::whole("a\nB\nc\nD\n"), past, &stop).unwrap();
    assert_eq!(asked.get(), 0, "no line diff started");
    assert_eq!((x.block, &x.hunks), (true, &vec![h(1..4, 1..4)]));
    assert_eq!(block_words(&x.hunks[0]), "lines 2–4 replaced");
    assert_eq!(block_words(&h(4..5, 4..9)), "line 5 replaced");
    assert_eq!(block_words(&h(4..4, 4..9)), "5 lines added at line 5");
}

/// Changes far apart, more than [`MARKS_MAX`]: [`MARKS_MAX`] ranges, the
/// last running to the end of the changes.
#[test]
fn its_ranges_stop_at_marks_max() {
    let n = 3 * MARKS_MAX;
    let old: String = (0..n).map(|i| format!("{i}\n{i}\n")).collect();
    let new: String = (0..n).map(|i| format!("{i}\nchanged {i}\n")).collect();
    let x = d(&old, &new);
    assert!(!x.block);
    assert_eq!(x.hunks.len(), MARKS_MAX);
    assert_eq!(x.hunks[0], h(1..2, 1..2));
    let last = x.hunks.last().unwrap();
    assert_eq!((last.old.start, last.old.end, last.new.end), (2 * (MARKS_MAX as u32 - 1) + 1, 2 * n as u32, 2 * n as u32));
    assert!(x.bytes() >= MARKS_MAX * std::mem::size_of::<Hunk>());
}

/// Asked to stop, it stops: nothing.
#[test]
fn a_stop_stops_it() {
    assert!(diff(Side::whole("a\nb\n"), Side::whole("a\nc\n"), later(), &|| true).is_none());
    // Nothing to diff in the middle: done before it asks.
    assert!(diff(Side::whole("a\n"), Side::whole("a\n"), later(), &|| true).is_some());
}

/// A line keeps its place across a change: before it, itself; after it,
/// shifted; in it, the unchanged line before it (else after).
#[test]
fn a_line_keeps_its_place() {
    let x = Diff { hunks: vec![h(2..4, 2..7), h(10..12, 13..13)], block: false };
    assert_eq!([0, 1, 2, 3, 4, 9, 10, 11, 12, 20].map(|l| x.map_line(l)), [0, 1, 1, 1, 7, 12, 12, 12, 13, 21]);
    let x = Diff { hunks: vec![h(0..2, 0..1)], block: false };
    assert_eq!([0, 1, 2].map(|l| x.map_line(l)), [1, 1, 1]);
}

/// An edit's region from the edit: the lines it touched, less those alike
/// at their ends, in each side's numbers; none if nothing changed.
#[test]
fn an_edits_region_is_its_lines() {
    let base = "a\nbcd\ne\nf\n";
    let edit = |old: &str, new: &str| {
        let at = base.find(old).unwrap();
        let made = format!("{}{new}{}", &base[..at], &base[at + old.len()..]);
        region(base, at, old.len(), &made, new.len())
    };
    // In a line: that line.
    assert_eq!(edit("c", "X"), Some(h(1..2, 1..2)));
    // Lines added after a whole line (its newline kept): those lines.
    assert_eq!(edit("bcd\n", "bcd\nnew\nnew2\n"), Some(h(2..2, 2..4)));
    // Whole lines gone.
    assert_eq!(edit("e\nf\n", ""), Some(h(2..4, 2..2)));
    // Two lines joined: both changed, one left.
    assert_eq!(edit("bcd\ne", "bcde"), Some(h(1..3, 1..2)));
    // The same text: nothing.
    assert_eq!(edit("bcd", "bcd"), None);
    // At the end, with no final newline.
    let base = "x\ny";
    assert_eq!(region(base, 2, 1, "x\nz", 1), Some(h(1..2, 1..2)));
    // After an empty first line.
    assert_eq!(region("\nab\n", 2, 1, "\naX\n", 1), Some(h(1..2, 1..2)));
    // Shady #180: a line's text removed, its newline kept: a changed line,
    // now empty, never a deletion.
    assert_eq!(region("a\n", 0, 1, "\n", 0), Some(h(0..1, 0..1)));
}

/// The heap malloc has in use (Linux, glibc).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_used() -> isize {
    // SAFETY: glibc's, no arguments; it only reads the allocator's counts.
    let m = unsafe { libc::mallinfo2() };
    (m.uordblks + m.hblkhd) as isize
}

/// A process of its own for `body` (its heap the only one).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn alone(name: &str, body: impl FnOnce()) {
    const ALONE: &str = "SYNAPS_TEST_ALONE";
    if std::env::var(ALONE).is_ok_and(|n| n == name) {
        return body();
    }
    let test = format!("diff::tests::{name}");
    let out = std::process::Command::new(crate::test_exe::this_binary())
        .args([test.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(ALONE, name)
        .output()
        .expect("the test binary again");
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{name}, alone: {said}");
}

/// A diff takes no more from malloc than its reservation ([`scratch`]):
/// its heap sampled at every step Myers reports (its arrays and the
/// middle's lines live throughout), for a few changes in long sides and
/// for changes everywhere.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_diffs_reservation_covers_what_it_takes() {
    alone("a_diffs_reservation_covers_what_it_takes", || {
        let lines = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<String>();
        let long = Duration::from_secs(30);
        let cases = [
            (
                "few changes, 100k lines",
                lines(DIFF_LINES_MAX, &|i| format!("{i}\n")),
                lines(DIFF_LINES_MAX, &|i| if i % 9_000 == 5 { "x\n".into() } else { format!("{i}\n") }),
                long,
            ),
            (
                "every other line, 6k",
                lines(6_000, &|i| format!("{i}\n")),
                lines(6_000, &|i| if i % 2 == 0 { format!("{i}\n") } else { format!("y{i}\n") }),
                long,
            ),
            // Past its deadline: one block, its arrays still held.
            ("all new, 50k", lines(50_000, &|i| format!("a{i}\n")), lines(50_000, &|i| format!("b{i}\n")), DIFF_DEADLINE),
        ];
        for (name, old, new, within) in cases {
            let (ol, nl) = (Side::whole(&old).lines(), Side::whole(&new).lines());
            let before = malloc_used();
            let most = std::cell::Cell::new(0isize);
            let sample = || {
                most.set(most.get().max(malloc_used() - before));
                false
            };
            let x = diff(Side::whole(&old), Side::whole(&new), Instant::now() + within, &sample).unwrap();
            let kept = x.bytes() as isize;
            let reserved = scratch(ol, nl);
            eprintln!(
                "DIFF-SCRATCH {name}: at most {} B taken (result {kept} B), {reserved} B reserved, {} hunks",
                most.get(),
                x.hunks.len()
            );
            assert!(most.get().max(0) as usize <= reserved, "{name}: {} B taken, {reserved} B reserved", most.get());
            drop(x);
        }
    });
}

/// What a diff reserves and holds, exactly: its fixed part (room for a
/// result at [`MARKS_MAX`] ranges), a line's bytes for each line of its
/// sides up to [`DIFF_LINES_MAX`] each; its result, its ranges.
#[test]
fn a_diffs_reservation_and_result_are_charged_exactly() {
    assert!(std::mem::size_of::<Diff>() + MARKS_MAX * std::mem::size_of::<Hunk>() <= DIFF_FIXED);
    assert_eq!(scratch(10, 20), DIFF_FIXED + 30 * DIFF_LINE_BYTES);
    assert_eq!(scratch(0, 0), DIFF_FIXED);
    assert_eq!(scratch(3 * DIFF_LINES_MAX, 7), DIFF_FIXED + (DIFF_LINES_MAX + 7) * DIFF_LINE_BYTES);
    assert_eq!(scratch(7, 3 * DIFF_LINES_MAX), DIFF_FIXED + (DIFF_LINES_MAX + 7) * DIFF_LINE_BYTES);
    let x = Diff { hunks: Vec::with_capacity(5), block: false };
    assert_eq!(x.bytes(), std::mem::size_of::<Diff>() + x.hunks.capacity() * std::mem::size_of::<Hunk>());
    assert!(x.bytes() > std::mem::size_of::<Diff>() + 4 * std::mem::size_of::<Hunk>());
}

/// A read against a whole text: lines alike by their text in the head,
/// the tail and the middle (each side's own numbers aside).
#[test]
fn a_reads_lines_are_alike_by_their_text_throughout() {
    let read = "     1\ta\n     2\tb\n     3\tc\n     4\td\n     5\te\n";
    let t = trim(Side::numbered(read), Side::whole("a\nX\nc\nY\ne\n"));
    assert_eq!((t.head, t.tail), (1, 1));
    let x = diff(Side::numbered(read), Side::whole("a\nX\nc\nY\ne\n"), later(), &|| false).unwrap();
    assert_eq!(x.hunks, [h(1..2, 1..2), h(3..4, 3..4)], "`c` alike in the middle");
}

/// One side over [`DIFF_LINES_MAX`] (either), the other small: one block
/// at once, no line diff started.
#[test]
fn either_side_over_the_line_cap_is_one_block_at_once() {
    let big: String = (0..=DIFF_LINES_MAX).map(|i| format!("{i}\n")).collect();
    let small = "x\ny\n";
    let n = DIFF_LINES_MAX as u32 + 1;
    for (old, new, want) in [(big.as_str(), small, h(0..n, 0..2)), (small, big.as_str(), h(0..2, 0..n))] {
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            false
        };
        let x = diff(Side::whole(old), Side::whole(new), Instant::now() + Duration::from_secs(2), &stop).unwrap();
        assert_eq!((x.block, x.hunks), (true, vec![want]));
        assert_eq!(asked.get(), 0, "no line diff ran");
    }
}

/// The deadline passing while the line diff runs: one block, never its
/// partial result.
#[test]
fn a_deadline_passing_during_the_diff_is_one_block() {
    let old: String = (0..20_000).map(|i| format!("a{i}\n")).collect();
    let new: String = (0..20_000).map(|i| format!("b{i}\n")).collect();
    let x = diff(Side::whole(&old), Side::whole(&new), Instant::now() + Duration::from_millis(20), &|| false).unwrap();
    assert!(x.block, "{:?}", &x.hunks[..x.hunks.len().min(3)]);
    assert_eq!(x.hunks, [h(0..20_000, 0..20_000)]);
}

/// One side empty: an insertion or a deletion, never a block, however
/// many lines (no line diff to bound).
#[test]
fn a_pure_insertion_or_deletion_is_never_a_block() {
    let big: String = (0..=DIFF_LINES_MAX).map(|i| format!("{i}\n")).collect();
    let n = DIFF_LINES_MAX as u32 + 1;
    let x = d("", &big);
    assert_eq!((x.block, x.hunks), (false, vec![h(0..0, 0..n)]));
    let x = d(&big, "");
    assert_eq!((x.block, x.hunks), (false, vec![h(0..n, 0..0)]));
    let x = d("a\n", &format!("a\n{big}"));
    assert_eq!((x.block, x.hunks), (false, vec![h(1..1, 1..1 + n)]));
}

/// A row of the new side: in a change, or right after lines cut (a
/// deletion's bar), or neither; a cut right after a change is the cut's.
#[test]
fn a_row_is_marked_or_cut_or_neither() {
    let d = Diff { hunks: vec![h(1..2, 1..4), h(3..5, 4..4), h(6..7, 5..6), h(8..9, 7..7)], block: false };
    let at: Vec<(bool, bool)> = (0..9).map(|r| d.at(r)).collect();
    let (m, c, o) = ((true, false), (false, true), (false, false));
    assert_eq!(at, [o, m, m, m, c, m, o, c, o]);
    // A cut at the top.
    assert_eq!(Diff { hunks: vec![h(0..2, 0..0)], block: false }.at(0), c);
    assert_eq!(Diff::default().at(0), o);
}

/// The chip's next change: the first starting below the top row, the
/// first again past the last; none with no change.
#[test]
fn the_next_change_is_below_the_top_then_the_first_again() {
    let d = Diff { hunks: vec![h(1..2, 1..4), h(3..5, 4..4), h(6..7, 5..6), h(8..9, 7..7)], block: false };
    let next: Vec<Option<usize>> = [0, 1, 3, 4, 5, 7, 100].map(|t| d.next(t)).to_vec();
    assert_eq!(next, [Some(1), Some(4), Some(4), Some(5), Some(7), Some(1), Some(1)]);
    assert_eq!(Diff::default().next(0), None);
}

/// The chip's words, and what a diff asks for: the most it holds, and
/// its work for texts of so many bytes.
#[test]
fn a_diffs_words_and_asks() {
    let n = |k: usize| Diff { hunks: vec![h(0..1, 0..1); k], block: false }.says();
    assert_eq!([n(1), n(2), n(1234)], ["1 change ↓", "2 changes ↓", "1,234 changes ↓"]);
    let most = Diff { hunks: Vec::with_capacity(MARKS_MAX), block: false };
    assert_eq!(DIFF_MOST, most.bytes());
    assert_eq!(asks(10, 20), (DIFF_MOST, scratch(11, 21)));
    assert_eq!(asks(0, 0), (DIFF_MOST, scratch(1, 1)));
}
