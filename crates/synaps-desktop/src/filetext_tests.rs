//! A version's text as drawn ([`super`]): rows with true line numbers and
//! gap rows, found through the sparse index without a copy; hostile text
//! drawn visibly and cut; the language; highlighting from parse states the
//! same as from the start; the view state each holds.

use synaps_client::transcript::reads::{ReadLines, Span};

use super::*;

/// `lines` numbered from `first` as a read sends them (`N\tline\n`), and
/// its span.
fn numbered(first: u64, lines: &[&str]) -> (String, Span) {
    let text: String = lines.iter().enumerate().map(|(i, l)| format!("{}\t{l}\n", first + i as u64)).collect();
    let span = Span { first, count: lines.len() as u64, bytes: 0..text.len() };
    (text, span)
}

fn rows<'a>(l: &Layout, text: &'a str) -> Vec<Row<'a>> {
    (0..l.rows()).map(|i| l.row(text, i).unwrap()).collect()
}

#[test]
fn a_whole_text_is_its_lines_from_one() {
    let l = Layout::whole("a\nb\n\nc");
    let got = rows(&l, "a\nb\n\nc");
    assert_eq!(
        got,
        [Row::Line { n: 1, text: "a" }, Row::Line { n: 2, text: "b" }, Row::Line { n: 3, text: "" }, Row::Line { n: 4, text: "c" }]
    );
    // A final newline ends the last line; it starts none.
    assert_eq!(Layout::whole("a\nb\n").rows(), 2);
    assert_eq!(Layout::whole("\n").rows(), 1);
    assert_eq!(Layout::whole("").rows(), 0);
    assert!(l.row("a\nb\n\nc", 4).is_none());
    assert_eq!((l.lines(), l.last_number(), l.row_of_line(3), l.row_of_line(5)), (4, 4, Some(2), None));
    // CRLF: the CR is in the line, drawn visibly.
    let crlf = "x\r\ny\r\n";
    assert_eq!(Layout::whole(crlf).row(crlf, 0), Some(Row::Line { n: 1, text: "x\r" }));
    assert_eq!(styled("x\r", &[]).text, "x␍");
}

/// The row a view's width is measured from, and at least its columns:
/// the widest as drawn (R178-07), not the longest in bytes: tabs to
/// their stops, controls as labels, wide chars two, a long line its cut
/// and `…+N`, a gap its words; the first of equals.
#[test]
fn the_widest_row_is_the_widest_drawn() {
    assert_eq!(Layout::whole("ab\nabcd\nabc\nabcd\n").widest(), (4, 1));
    assert_eq!(Layout::whole("a\nb\nlonger at the end").widest(), (17, 2), "no newline after it");
    assert_eq!(Layout::whole("").widest(), (0, 0));
    // Shady's: 200 x's, then 100 tabs and END (fewer bytes, 403 columns).
    let text = format!("{}\n{}END\n", "x".repeat(200), "\t".repeat(100));
    assert_eq!(Layout::whole(&text).widest(), (403, 1));
    assert_eq!(styled(&format!("{}END", "\t".repeat(100)), &[]).text.chars().count(), 403);
    // Controls as their labels; wide chars two; a tab from where it is.
    assert_eq!(drawn_cols("a\u{202E}b"), 2 + 2 * 2 + 3);
    assert_eq!(drawn_cols("\u{1}x"), 2 + 1);
    assert_eq!(drawn_cols("日本\tx"), 4 + 2 + 1, "the tab at styled's column 2: two to its stop");
    // Past the cap: what's drawn, then `…+N` (N at most the bytes left).
    let long = "y".repeat(LINE_DRAW_MAX + 1234);
    assert_eq!(drawn_cols(&long), LINE_DRAW_MAX + 2 + 1 + "1,234".len());
    assert_eq!(styled(&long, &[]).text.chars().count(), LINE_DRAW_MAX + 2 + "1,234".len());
    // Never under what's drawn, whatever it is.
    for line in ["\t\u{7f}\u{85}x\u{200B}", "é\tü\u{FEFF}", &"\u{1}".repeat(LINE_DRAW_MAX + 3)] {
        let d = styled(line, &[]);
        let drawn: usize = d.text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
        assert!(drawn_cols(line) >= drawn, "{line:?}: {} < {drawn}", drawn_cols(line));
    }
    // A read's: after its number; a gap's words count too.
    let (head, h) = numbered(1, &["a"]);
    let (tail, t) = numbered(9, &["the longest line of them all"]);
    let text = format!("{head}\n... [lines 2-8 not shown] ...\n{tail}");
    let t = Span { bytes: text.len() - tail.len()..text.len(), ..t };
    let lines = ReadLines { spans: vec![h, t], total: Some(9), gap: Some((2, 8)), stopped: false, cut: false };
    assert_eq!(Layout::read(&text, &lines).widest(), (28, 2), "after the gap's row");
    let lines = ReadLines { spans: vec![numbered(9, &["short"]).1], total: Some(1_000_000), gap: None, stopped: false, cut: false };
    let (text, _) = numbered(9, &["short"]);
    let l = Layout::read(&text, &lines);
    assert_eq!(l.widest(), (drawn_cols("lines 10–1,000,000 weren't read"), 2), "a gap's words wider than its lines");
}

#[test]
fn a_reads_head_and_tail_have_the_gap_between_them() {
    let (head, h) = numbered(1, &["fn a() {", "}"]);
    let (tail, t) = numbered(9, &["// end"]);
    let text = format!("{head}\n... [lines 3-8 not shown] ...\n{tail}");
    let t = Span { bytes: text.len() - tail.len()..text.len(), ..t };
    let lines = ReadLines { spans: vec![h, t], total: Some(9), gap: Some((3, 8)), stopped: false, cut: false };
    let l = Layout::read(&text, &lines);
    let gap = Gap { first: 3, last: Some(8), why: GapWhy::NotSent };
    assert_eq!(
        rows(&l, &text),
        [Row::Line { n: 1, text: "fn a() {" }, Row::Line { n: 2, text: "}" }, Row::Gap(gap), Row::Line { n: 9, text: "// end" }]
    );
    assert_eq!(gap.words(), "lines 3–8 weren't sent");
    assert_eq!((l.lines(), l.last_number(), l.row_of_line(9), l.row_of_line(4)), (3, 9, Some(3), None));
}

/// Shady #192 R192-03: a whole text's lines, each whole (a CR before its
/// LF the line's), and whether a line end ends its last: LF, CRLF, blank
/// lines at its end, its last unended. Joined, and that line end: all of
/// it, byte for byte. A read's lines don't say.
#[test]
fn a_whole_texts_lines_and_its_last_line_end() {
    for (t, want, ended) in [
        ("a\nb\n", vec!["a", "b"], true),
        ("a\r\nb\r\n", vec!["a\r", "b\r"], true),
        ("a\n\n\n", vec!["a", "", ""], true),
        ("a\r\n\r\n\r\n", vec!["a\r", "\r", "\r"], true),
        ("a\nb", vec!["a", "b"], false),
        ("a\r\n\r\nb", vec!["a\r", "\r", "b"], false),
    ] {
        let l = Layout::whole(t);
        let got: Vec<&str> = (1..=l.lines()).map(|n| l.line(t, n).expect("its line")).collect();
        assert_eq!(got, want, "{t:?}");
        assert_eq!((l.terminated(t, l.lines()), l.terminated(t, l.lines() - 1)), (ended, false), "{t:?}");
        assert_eq!(format!("{}{}", got.join("\n"), if ended { "\n" } else { "" }), t, "{t:?}: all of it");
        assert_eq!(l.line(t, l.lines() + 1), None);
    }
    assert_eq!((Layout::whole("").line("", 1), Layout::whole("").terminated("", 1)), (None, false));
    let (text, span) = numbered(1, &["a", "b"]);
    let read = Layout::read(&text, &ReadLines { spans: vec![span], total: Some(2), gap: None, stopped: false, cut: false });
    assert_eq!((read.line(&text, 2), read.terminated(&text, 2)), (Some("b"), false), "a read's: its line, no word of its end");
}

/// Shady #192 R192-01: a message's text's lines longer than
/// [`LINE_DRAW_MAX`] chars are drawn whole, in parts, a row each: at most
/// that many chars a part, all of it in order; a line's rows found from
/// it, and a byte's (and its row's text before it); the widest a part. A
/// file's text: a row a line, as §7.1 draws it.
#[test]
fn a_texts_long_lines_are_drawn_in_parts() {
    let long = "x".repeat(2 * LINE_DRAW_MAX + 5);
    let wide = "é".repeat(LINE_DRAW_MAX + 1);
    let text = format!("ab\n{long}\ncd\n{wide}\nef");
    let l = Layout::whole_parted(&text);
    assert_eq!((l.lines(), l.rows(), l.parted(), l.span()), (5, 8, true, Some((1, 5))));
    assert_eq!(
        rows(&l, &text),
        [
            Row::Line { n: 1, text: "ab" },
            Row::Line { n: 2, text: &long[..LINE_DRAW_MAX] },
            Row::More { n: 2, part: 1, text: &long[LINE_DRAW_MAX..2 * LINE_DRAW_MAX] },
            Row::More { n: 2, part: 2, text: &long[2 * LINE_DRAW_MAX..] },
            Row::Line { n: 3, text: "cd" },
            Row::Line { n: 4, text: &wide[..2 * LINE_DRAW_MAX] },
            Row::More { n: 4, part: 1, text: "é" },
            Row::Line { n: 5, text: "ef" },
        ]
    );
    assert_eq!(l.row(&text, 8), None);
    assert_eq!((1..=6).map(|n| l.row_of_line(n)).collect::<Vec<_>>(), [Some(0), Some(1), Some(4), Some(5), Some(7), None]);
    assert_eq!(l.row_at(&text, 1, 1), Some((0, "a")));
    assert_eq!(l.row_at(&text, 2, 0), Some((1, "")));
    assert_eq!(l.row_at(&text, 2, LINE_DRAW_MAX - 1), Some((1, &long[..LINE_DRAW_MAX - 1])));
    assert_eq!(l.row_at(&text, 2, LINE_DRAW_MAX), Some((2, "")), "a part's first byte: its");
    assert_eq!(l.row_at(&text, 2, LINE_DRAW_MAX + 7), Some((2, &long[..7])));
    assert_eq!(l.row_at(&text, 2, long.len()), Some((3, &long[..5])), "its end: its last part's");
    assert_eq!(l.row_at(&text, 2, 10 * long.len()), Some((3, &long[..5])), "past it: the same");
    assert_eq!(l.row_at(&text, 4, 2 * LINE_DRAW_MAX + 1), Some((6, "")), "inside a char: from its start");
    assert_eq!(l.row_at(&text, 5, 2), Some((7, "ef")));
    assert_eq!(l.row_at(&text, 6, 0), None);
    assert_eq!((l.line(&text, 2), l.line(&text, 4)), (Some(long.as_str()), Some(wide.as_str())), "whole, for a copy");
    assert_eq!(l.widest(), (2 * LINE_DRAW_MAX, 5), "a part's: the é line's first");
    // A file's: a row a line.
    let f = Layout::whole(&text);
    assert_eq!((f.rows(), f.parted(), f.row(&text, 1)), (5, false, Some(Row::Line { n: 2, text: &long })));
    assert_eq!(f.row_at(&text, 2, 7), Some((1, &long[..7])));
    // Not longer: no parts (more bytes than the cap, not more chars).
    let short = "é".repeat(LINE_DRAW_MAX);
    let s = Layout::whole_parted(&short);
    assert_eq!((s.rows(), s.parted(), s.row(&short, 0)), (1, false, Some(Row::Line { n: 1, text: &short })));
}

/// A part ends where a grapheme cluster starts: a letter and its mark are
/// never apart, an emoji's sequence never split; one longer than
/// [`crate::plain::GRAPHEME_BACK`] bytes, at a character (never stuck).
#[test]
fn a_part_never_splits_a_grapheme() {
    let xs = "x".repeat(LINE_DRAW_MAX - 1);
    let t = format!("{xs}e\u{301}tail");
    let l = Layout::whole_parted(&t);
    assert_eq!(rows(&l, &t), [Row::Line { n: 1, text: &xs }, Row::More { n: 1, part: 1, text: "e\u{301}tail" }]);
    let t = format!("{xs}👩\u{200d}💻👩\u{200d}💻");
    let l = Layout::whole_parted(&t);
    assert_eq!(rows(&l, &t), [Row::Line { n: 1, text: &xs }, Row::More { n: 1, part: 1, text: "👩\u{200d}💻👩\u{200d}💻" }]);
    // 5,000 marks on one letter: parts of a character each LINE_DRAW_MAX.
    let t = format!("a{}", "\u{301}".repeat(5000));
    let l = Layout::whole_parted(&t);
    let parts: Vec<&str> = (0..l.rows())
        .map(|ix| match l.row(&t, ix) {
            Some(Row::Line { text, .. } | Row::More { text, .. }) => text,
            r => panic!("{r:?}"),
        })
        .collect();
    assert_eq!((parts.len(), parts.concat()), (3, t.clone()));
    assert!(parts.iter().all(|p| p.chars().count() <= LINE_DRAW_MAX));
}

/// What a parted layout holds is never above its estimate, its parts'
/// share (what it holds past a file's layout of the text) never above
/// the estimate's: the most parted lines (each just over the cap: within
/// 5% of it), the most parts (one line, the shortest parts: clusters cut
/// back), wide chars.
#[test]
fn a_parted_layout_holds_at_most_its_estimate() {
    let just_over = format!("{}\n", "x".repeat(LINE_DRAW_MAX + 1)).repeat(400);
    let one = "y".repeat(8 << 20);
    let backed: String = std::iter::repeat_n(format!("{}e\u{301}", "x".repeat(LINE_DRAW_MAX - 1)), 300).collect();
    let wide = "é".repeat(1 << 20);
    for (name, t) in [("just over", &just_over), ("one line", &one), ("backed", &backed), ("wide", &wide)] {
        let l = Layout::whole_parted(t);
        assert!(l.parted(), "{name}");
        assert!(Layout::estimate_parted(t.len()) >= l.bytes(), "{name}: {} < {}", Layout::estimate_parted(t.len()), l.bytes());
        let (held, room) = (l.bytes() - Layout::whole(t).bytes(), Layout::estimate_parted(t.len()) - Layout::estimate(t.len()));
        assert!(held <= room, "{name}: its parts {held} > {room}");
        if name == "just over" {
            assert!(room <= held + held / 20, "{name}: {room} for {held}");
        }
        let rows = l.rows();
        // Its bounds counted: 4 bytes a part at least.
        assert!(held >= 4 * (rows - t.matches('\n').count()), "{name}: {held} for {rows} rows");
        assert_eq!(
            (0..rows)
                .filter_map(|ix| match l.row(t, ix) {
                    Some(Row::Line { text, .. } | Row::More { text, .. }) => Some(text.len()),
                    _ => None,
                })
                .sum::<usize>()
                + t.matches('\n').count(),
            t.len(),
            "{name}: all of it"
        );
    }
}

/// R205-01: a parted layout built off the UI thread (a retained
/// output's) takes at most its two reservations at once: what it holds
/// (its view's, [`Layout::estimate_parted`]) and its vectors' room as they
/// grow (its job's, [`parted_scratch`]).
#[test]
fn a_parted_layouts_build_takes_at_most_its_reservations() {
    crate::heap::mine();
    let just_over = format!("{}\n", "x".repeat(LINE_DRAW_MAX + 1)).repeat(400);
    let one = "y".repeat(8 << 20);
    let backed: String = std::iter::repeat_n(format!("{}e\u{301}", "x".repeat(LINE_DRAW_MAX - 1)), 300).collect();
    let short = "a line of its output\n".repeat(50_000);
    let mixed: String =
        (0..2000usize).map(|i| if i.is_multiple_of(10) { format!("{}\n", "z".repeat(5000)) } else { "a short one\n".into() }).collect();
    for (name, t) in [("just over", &just_over), ("one line", &one), ("backed", &backed), ("short", &short), ("mixed", &mixed)] {
        let (l, took) = crate::heap::rise(|| Layout::whole_parted(t));
        let (view, scratch) = (Layout::estimate_parted(t.len()), parted_scratch(t.len()));
        println!("MEASURE whole_parted {name} ({} bytes): rose {took}, holds {}, view {view} + scratch {scratch}", t.len(), l.bytes());
        assert!(took >= 0 && took as usize <= view + scratch, "{name}: {took} > {view} + {scratch}");
        assert!(l.bytes() <= view, "{name}");
    }
}

#[test]
fn a_range_has_what_it_didnt_read_around_it() {
    let (text, s) = numbered(40, &["forty", "forty-one"]);
    let lines = ReadLines { spans: vec![s.clone()], total: Some(1204), gap: None, stopped: true, cut: false };
    let l = Layout::read(&text, &lines);
    let got = rows(&l, &text);
    assert_eq!(
        got,
        [
            Row::Gap(Gap { first: 1, last: Some(39), why: GapWhy::NotRead }),
            Row::Line { n: 40, text: "forty" },
            Row::Line { n: 41, text: "forty-one" },
            Row::Gap(Gap { first: 42, last: Some(1204), why: GapWhy::NotRead }),
        ]
    );
    let Row::Gap(g) = got[3] else { unreachable!() };
    assert_eq!(g.words(), "lines 42–1,204 weren't read");
    assert_eq!(l.last_number(), 1204);
    // Stopped, its total not said: the rest from where it stopped.
    let stopped = ReadLines { spans: vec![s.clone()], total: None, gap: None, stopped: true, cut: false };
    let l = Layout::read(&text, &stopped);
    assert_eq!(l.row(&text, 3), Some(Row::Gap(Gap { first: 42, last: None, why: GapWhy::NotRead })));
    assert_eq!(Gap { first: 42, last: None, why: GapWhy::NotRead }.words(), "lines from 42 weren't read");
    // Nor stopped nor cut, its total not said: nothing claimed after it.
    let open = ReadLines { spans: vec![s.clone()], total: None, gap: None, stopped: false, cut: false };
    assert_eq!(Layout::read(&text, &open).rows(), 3);
    // Up to the end: nothing after it.
    let end = ReadLines { spans: vec![s], total: Some(41), gap: None, stopped: false, cut: false };
    assert_eq!(Layout::read(&text, &end).rows(), 3);
    assert_eq!(Gap { first: 7, last: Some(7), why: GapWhy::NotSent }.words(), "line 7 wasn't sent");
    // No lines: no rows.
    let none = ReadLines { spans: Vec::new(), total: Some(0), gap: None, stopped: false, cut: false };
    assert_eq!(Layout::read("", &none).rows(), 0);
}

/// R178-09: a result cut (the history's legacy cut, or the desk's
/// excerpt) says the lines past what's kept weren't kept, never that they
/// weren't read; a hole between a head and a tail is always "not sent",
/// whatever its trailer said; before a range, "not read".
#[test]
fn a_cut_result_says_not_kept_not_not_read() {
    // A read that reached the end (9 lines), kept to its 4th line.
    let all: Vec<String> = (1..=9).map(|n| format!("l{n}")).collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let (text, s) = numbered(1, &all);
    let mut lines = ReadLines { spans: vec![s], total: Some(9), gap: None, stopped: false, cut: false };
    assert_eq!(Layout::read(&text, &lines).rows(), 9, "whole: no gap");
    let at = text.match_indices('\n').nth(3).unwrap().0 + 3;
    lines.clip(&text, at);
    let l = Layout::read(&text, &lines);
    let gap = Gap { first: 5, last: None, why: GapWhy::NotKept };
    assert_eq!((l.rows(), l.row(&text, 4)), (5, Some(Row::Gap(gap))));
    assert_eq!(gap.words(), "lines from 5 weren't kept");
    // The legacy cut, its total said: to it, not kept.
    let (text, s) = numbered(40, &["forty"]);
    let cut = ReadLines { spans: vec![s.clone()], total: Some(90), gap: None, stopped: false, cut: true };
    let l = Layout::read(&text, &cut);
    assert_eq!(l.row(&text, 2), Some(Row::Gap(Gap { first: 41, last: Some(90), why: GapWhy::NotKept })));
    assert_eq!(l.row(&text, 0), Some(Row::Gap(Gap { first: 1, last: Some(39), why: GapWhy::NotRead })), "before its range: not read");
    // Stopped and cut: not kept (its trailer may be what was cut).
    let both = ReadLines { spans: vec![s], total: None, gap: None, stopped: true, cut: true };
    assert_eq!(Layout::read(&text, &both).row(&text, 2), Some(Row::Gap(Gap { first: 41, last: None, why: GapWhy::NotKept })));
    // A head and a tail whose trailer named another hole: still not sent.
    let (text, mut lines) = head_and_tail(&["a", "b"], 9, &["z"], 9);
    lines.gap = Some((4, 8));
    let l = Layout::read(&text, &lines);
    assert_eq!(l.row(&text, 2), Some(Row::Gap(Gap { first: 3, last: Some(8), why: GapWhy::NotSent })));
}

/// Every row of a text of many lines is the line it says, wherever the
/// index puts it (strides, their ends, a line split by none).
#[test]
fn the_sparse_index_finds_every_line() {
    for n in [1usize, 63, 64, 65, 127, 128, 129, 1000] {
        let lines: Vec<String> = (0..n).map(|i| "x".repeat(i % 7) + &i.to_string()).collect();
        let text = lines.join("\n");
        let l = Layout::whole(&text);
        assert_eq!(l.rows(), n);
        for (i, want) in lines.iter().enumerate() {
            assert_eq!(l.row(&text, i), Some(Row::Line { n: i as u64 + 1, text: want }), "{n} lines, row {i}");
        }
        // A read's, numbered: the number is not drawn.
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (read, s) = numbered(1, &refs);
        let l = Layout::read(&read, &ReadLines { spans: vec![s], total: Some(n as u64), gap: None, stopped: false, cut: false });
        for (i, want) in lines.iter().enumerate() {
            assert_eq!(l.row(&read, i), Some(Row::Line { n: i as u64 + 1, text: want }));
        }
    }
}

/// §7.1: 8 MiB of bare newlines needs 512 KiB of index, and its estimate
/// (reserved before it is built) is never below what it holds.
#[test]
fn the_index_is_one_offset_every_64_lines() {
    let text = "\n".repeat(8 << 20);
    let l = Layout::whole(&text);
    assert_eq!(l.rows(), 8 << 20);
    assert!(l.bytes() <= (512 << 10) + 1024, "{}", l.bytes());
    assert!(Layout::estimate(text.len()) >= l.bytes());
    let short = "a\nb";
    assert!(Layout::estimate(short.len()) >= Layout::whole(short).bytes());
    let long = "x".repeat(8 << 20);
    let one = Layout::whole(&long);
    assert_eq!((one.rows(), one.row(&long, 0).map(|r| matches!(r, Row::Line { text, .. } if text.len() == 8 << 20))), (1, Some(true)));
    assert!(Layout::estimate(long.len()) >= one.bytes());
}

#[test]
fn a_nul_byte_is_binary() {
    assert!(Layout::whole("a\0b").binary);
    assert_eq!(Layout::whole("a\0b").rows(), 0);
    let (text, s) = numbered(1, &["a\0"]);
    assert!(Layout::read(&text, &ReadLines { spans: vec![s], total: Some(1), gap: None, stopped: false, cut: false }).binary);
    assert!(!Layout::whole("a␀b").binary);
}

/// §7.1's Trojan Source defence: controls and bidi marks are drawn as
/// what they are; tabs go to the next stop.
#[test]
fn hostile_text_is_drawn_visibly() {
    let line = "a\u{1b}[31m\u{202E}b\u{2066}c\u{200B}\u{7f}\u{85}";
    let d = styled(line, &[]);
    assert_eq!(d.text, "a␛[31m⟮RLO⟯b⟮LRI⟯c⟮ZWSP⟯␡⟮U+0085⟯");
    assert!(d.runs.iter().any(|(r, t)| *t == Tone::Control && &d.text[r.clone()] == "␛"));
    assert!(d.runs.iter().any(|(r, t)| *t == Tone::Control && &d.text[r.clone()] == "⟮RLO⟯"));
    assert_eq!(styled("\tx\ty", &[]).text, "    x   y");
    assert_eq!(styled("ab\u{0}", &[]).text, "ab␀");
    for c in
        ['\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{200E}', '\u{200F}', '\u{061C}', '\u{FEFF}']
    {
        let d = styled(&c.to_string(), &[]);
        assert!(d.text.starts_with('⟮') && d.text.ends_with('⟯'), "{c:?}: {}", d.text);
    }
    assert_eq!(styled("é漢😀", &[]).text, "é漢😀", "text is itself");
}

#[test]
fn a_long_line_is_drawn_to_its_cap_then_counted() {
    let line = "é".repeat(LINE_DRAW_MAX + 1234);
    let d = styled(&line, &[(0..line.len(), Tone::Str)]);
    assert_eq!(d.more, 1234);
    assert!(d.text.ends_with("…+1,234"));
    assert_eq!(d.text.chars().count(), LINE_DRAW_MAX + "…+1,234".chars().count());
    assert_eq!(d.runs, [(0..LINE_DRAW_MAX * 2, Tone::Str), (LINE_DRAW_MAX * 2..d.text.len(), Tone::Control)]);
    let exact = "x".repeat(LINE_DRAW_MAX);
    assert_eq!(styled(&exact, &[]), Drawn { text: exact.clone(), runs: vec![(0..LINE_DRAW_MAX, Tone::Plain)], more: 0 });
}

#[test]
fn tones_are_carried_over_to_what_is_drawn() {
    // `\tlet s = "\x1b";`: the keyword, the string with a control in it.
    let line = "\tlet s = \"\u{1b}\";";
    let tones = [(1..4, Tone::Keyword), (9..12, Tone::Str)];
    let d = styled(line, &tones);
    assert_eq!(d.text, "    let s = \"␛\";");
    let got: Vec<(&str, Tone)> = d.runs.iter().map(|(r, t)| (&d.text[r.clone()], *t)).collect();
    assert_eq!(
        got,
        [
            ("    ", Tone::Plain),
            ("let", Tone::Keyword),
            (" s = ", Tone::Plain),
            ("\"", Tone::Str),
            ("␛", Tone::Control),
            ("\"", Tone::Str),
            (";", Tone::Plain)
        ]
    );
}

#[test]
fn the_language_is_the_extensions_then_the_first_lines() {
    let name = |p: &str, first: &str| syntax_for(p, first).map(|s| s.name.clone());
    assert_eq!(name("/w/src/main.rs", "").as_deref(), Some("Rust"));
    assert_eq!(name("C:\\w\\a.py", "").as_deref(), Some("Python"));
    assert_eq!(name("/w/tool", "#!/usr/bin/env python3").as_deref(), Some("Python"));
    assert_eq!(name("/w/Makefile", "").as_deref(), Some("Makefile"));
    assert_eq!(name("/w/notes.unknown-ext", "hello"), None);
    assert_eq!(name("/w/plain.txt", ""), None, "plain text is no language");
}

fn rust(lines: usize) -> String {
    let mut s = String::new();
    for i in 0..lines {
        match i % 5 {
            0 => s.push_str(&format!("fn f{i}() -> u32 {{ {i} }}\n")),
            1 => s.push_str("/* a comment\n"),
            2 => s.push_str("   still the comment */ let s = \"x\";\n"),
            3 => s.push_str("// a line comment\n"),
            _ => s.push_str("let n = 0x1f; // n\n"),
        }
    }
    s
}

/// `lines` short lines of Rust (a comment opened and closed across two).
fn short(lines: usize) -> String {
    let mut s = String::new();
    for i in 0..lines {
        s.push_str(["let a = 1;\n", "/* c\n", "c */\n", "// x\n"][i % 4]);
    }
    s
}

fn toned<'a>(l: &'a str, runs: &[(Range<usize>, Tone)]) -> Vec<(&'a str, Tone)> {
    runs.iter().map(|(r, t)| (&l[r.clone()], *t)).collect()
}

#[test]
fn a_rust_file_is_highlighted() {
    let text = rust(5);
    let l = Layout::whole(&text);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    assert_eq!(p.language(), Some("Rust"));
    let h = highlight(&p, &l, &text, 0..5);
    let line = |i: usize| match l.row(&text, i) {
        Some(Row::Line { text, .. }) => text,
        _ => unreachable!(),
    };
    assert_eq!(toned(line(0), &h[0]), [("fn", Tone::Keyword), ("u32", Tone::Keyword), ("0", Tone::Number)]);
    assert_eq!(toned(line(1), &h[1]), [("/* a comment", Tone::Comment)]);
    let two = toned(line(2), &h[2]);
    assert_eq!(two[0], ("   still the comment */", Tone::Comment), "{two:?}");
    assert!(two.contains(&("let", Tone::Keyword)) && two.contains(&("\"x\"", Tone::Str)), "{two:?}");
    assert_eq!(toned(line(3), &h[3]), [("// a line comment", Tone::Comment)]);
    assert!(toned(line(4), &h[4]).contains(&("0x1f", Tone::Number)));
    // Plain text, a binary one, or one over the cap: no syntax, no tones.
    let plain = prepare("/w/a.txt", "fn x", &Layout::whole("fn x"), &|| false);
    assert_eq!((plain.language(), highlight(&plain, &Layout::whole("fn x"), "fn x", 0..1)), (None, vec![vec![]]));
    let big = format!("fn a() {{}}\n{}", "x".repeat(HL_MAX));
    assert_eq!(prepare("/w/a.rs", &big, &Layout::whole(&big), &|| false).language(), None);
}

/// Highlighting rows from the nearest parse state draws them as a parse
/// from the start would (a comment open across a state's line included),
/// and keeps at most [`HL_CHECKPOINTS`] states (and one per run), at
/// least 256 lines apart.
#[test]
fn rows_from_a_parse_state_are_toned_as_from_the_start() {
    // 66,000 lines (short ones: under `HL_MAX`): a state every 257 (lines
    // ÷ 256), 257 of them.
    for (lines, ats) in
        [(10usize, &[0, 3][..]), (300, &[0, 255, 256, 257, 293]), (2000, &[510, 511, 512, 513, 1993]), (66_000, &[771, 1027])]
    {
        let text = if lines > 10_000 { short(lines) } else { rust(lines) };
        assert!(text.len() <= HL_MAX);
        let l = Layout::whole(&text);
        let p = prepare("/w/a.rs", &text, &l, &|| false);
        assert!(p.states() <= HL_CHECKPOINTS + 1, "{lines}: {}", p.states());
        assert_eq!(p.every, 256.max(lines / 256));
        let whole = Prepared { every: usize::MAX, states: vec![vec![p.states[0][0].clone()]], ..p.clone() };
        for &at in ats {
            let rows = at..(at + 7).min(lines);
            assert_eq!(highlight(&p, &l, &text, rows.clone()), highlight(&whole, &l, &text, rows.clone()), "{lines} lines, rows {rows:?}");
        }
    }
}

#[test]
fn a_reads_runs_are_parsed_apart() {
    // The head opens a comment; the tail, after the gap, isn't in it.
    let (head, h) = numbered(1, &["/* open"]);
    let (tail, t) = numbered(9, &["fn x() {}"]);
    let text = format!("{head}{tail}");
    let t = Span { bytes: head.len()..text.len(), ..t };
    let lines = ReadLines { spans: vec![h, t], total: Some(9), gap: Some((2, 8)), stopped: false, cut: false };
    let l = Layout::read(&text, &lines);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    assert_eq!(p.states(), 2, "one per run");
    let hl = highlight(&p, &l, &text, 0..l.rows());
    assert_eq!(hl[0], [(0..7, Tone::Comment)]);
    assert!(hl[1].is_empty(), "the gap row");
    assert_eq!(hl[2].first(), Some(&(0..2, Tone::Keyword)), "{:?}", hl[2]);
}

#[test]
fn a_prepare_no_longer_wanted_stops() {
    let text = rust(2000);
    let l = Layout::whole(&text);
    let asked = std::cell::Cell::new(0);
    let p = prepare("/w/a.rs", &text, &l, &|| {
        asked.set(asked.get() + 1);
        asked.get() > 2
    });
    assert_eq!((p.language(), p.states()), (None, 0), "stopped: nothing kept");
    assert_eq!(asked.get(), 3);
}

#[test]
fn the_margin_is_bounded_by_the_rows() {
    assert_eq!(margin(10..40, 1000), 0..240);
    assert_eq!(margin(500..540, 600), 300..600);
    assert_eq!(margin(0..0, 0), 0..0);
}

/// [`STATE_BYTES`]: the heap one parse state holds (a Rust file's, deep
/// in nested scopes), measured, at most the constant.
#[test]
fn a_parse_state_is_measured() {
    crate::heap::mine();
    let text = rust(3000);
    let l = Layout::whole(&text);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    let mut most = 0isize;
    for s in p.states.iter().flatten() {
        let (kept, rose) = crate::heap::rise(|| s.clone());
        most = most.max(rose);
        drop(kept);
    }
    eprintln!("PARSE-STATE {most} B at most (of {} states); STATE_BYTES {STATE_BYTES}", p.states());
    assert!(most > 0 && most as usize <= STATE_BYTES, "{most}");
    assert!(Prepared::estimate(l.lines(), 1) >= p.bytes());
}

#[test]
fn a_count_is_grouped_in_thousands() {
    let got: Vec<String> = [0, 7, 123, 1234, 123456, 1234567].into_iter().map(grouped).collect();
    assert_eq!(got, ["0", "7", "123", "1,234", "123,456", "1,234,567"]);
}

/// A read's edges: a span of no lines is no run; one that stopped
/// having shown none claims nothing after it; a row past a last gap is
/// none; a total one line past the last read is that line, not read.
#[test]
fn a_reads_edges_are_what_it_says() {
    let empty = Span { first: 5, count: 0, bytes: 0..0 };
    let l = Layout::read("", &ReadLines { spans: vec![empty], total: Some(10), gap: None, stopped: false, cut: false });
    assert_eq!(rows(&l, ""), [Row::Gap(Gap { first: 1, last: Some(10), why: GapWhy::NotRead })]);
    assert_eq!(l.run_count(), 0);
    for (stopped, cut) in [(true, false), (false, true)] {
        let none = ReadLines { spans: Vec::new(), total: None, gap: None, stopped, cut };
        assert_eq!(Layout::read("", &none).rows(), 0, "nothing shown: nothing claimed");
    }
    let (text, s) = numbered(1, &["a", "b"]);
    let one_more = Layout::read(&text, &ReadLines { spans: vec![s], total: Some(3), gap: None, stopped: true, cut: false });
    assert_eq!(rows(&one_more, &text)[2], Row::Gap(Gap { first: 3, last: Some(3), why: GapWhy::NotRead }));
    assert_eq!((one_more.row(&text, 3), one_more.row(&text, 9)), (None, None), "past its last gap: none");
    assert_eq!((one_more.run_count(), Layout::whole("a\nb").run_count(), Layout::whole("").run_count()), (1, 1, 0));
}

/// The rows of a read with its head and tail; `first` and `tail` lines.
fn head_and_tail(head: &[&str], tail_first: u64, tail: &[&str], total: u64) -> (String, ReadLines) {
    let (h_text, h) = numbered(1, head);
    let (t_text, t) = numbered(tail_first, tail);
    let text = format!("{h_text}\n... [lines {}-{} not shown] ...\n{t_text}", h.last() + 1, tail_first - 1);
    let t = Span { bytes: text.len() - t_text.len()..text.len(), ..t };
    let lines =
        ReadLines { spans: vec![h, t], total: Some(total), gap: Some((head.len() as u64 + 1, tail_first - 1)), stopped: false, cut: false };
    (text, lines)
}

/// What a layout holds is what [`Layout::bytes`] says (the heap's own
/// count), and its estimate is never below it: the most segs a read
/// makes (a range's head and tail, a gap before, between and after:
/// five, in eight slots) and its index's offsets.
#[test]
fn a_layout_holds_what_it_says_and_its_estimate_is_never_below() {
    crate::heap::mine();
    let range = |first: u64, n: usize| {
        let lines: Vec<String> = (0..n).map(|i| "x".repeat(i % 3)).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let (text, s) = numbered(first, &refs);
        (text, ReadLines { spans: vec![s], total: Some(first + n as u64 + 9), gap: None, stopped: true, cut: false })
    };
    let (tiny, five) = {
        let (h_text, h) = numbered(3, &["a"]);
        let (t_text, t) = numbered(6, &["b"]);
        let text = format!("{h_text}\n... [lines 4-5 not shown] ...\n{t_text}");
        let t = Span { bytes: text.len() - t_text.len()..text.len(), ..t };
        (text, ReadLines { spans: vec![h, t], total: Some(9), gap: Some((4, 5)), stopped: false, cut: false })
    };
    let (big, long) = range(40, 5000);
    let (ht, ht_lines) = head_and_tail(&["fn a() {"; 300], 900, &["}"; 300], 1500);
    let nl = "\n".repeat(10_000);
    let texts: [&str; 4] = ["", "a", "a\nb\n", &nl];
    let reads = [
        ("five segs", tiny.as_str(), Some(&five)),
        ("a range", big.as_str(), Some(&long)),
        ("head and tail", ht.as_str(), Some(&ht_lines)),
    ];
    for (name, text, lines) in reads.into_iter().chain(texts.iter().map(|t| ("whole", *t, None))) {
        let before = crate::heap::here();
        let l = match lines {
            Some(r) => Layout::read(text, r),
            None => Layout::whole(text),
        };
        let held = (crate::heap::here() - before) as usize;
        assert_eq!(l.bytes(), std::mem::size_of::<Layout>() + held, "{name}");
        assert!(Layout::estimate(text.len()) >= l.bytes(), "{name}: {} < {}", Layout::estimate(text.len()), l.bytes());
    }
    assert_eq!(Layout::read(&tiny, &five).rows(), 5, "the most segs a read makes");
}

/// A preparation keeps at most a state every [`every`] lines of each run
/// and its first line's, so many reached by runs a state's distance and a
/// line long; what it holds is never above what it says, nor what it says
/// above its estimate (R178-10: states are metered, the estimate a cap).
#[test]
fn a_preparation_holds_at_most_its_estimate_and_reaches_it() {
    crate::heap::mine();
    // Each preparation's grammar its own, gone with it: what's left is
    // its states (the same text prepared first, so the scopes it names
    // are named).
    for n in [1, 256, 257, 3 * 256 + 1, 2000] {
        let text = rust(n);
        let l = Layout::whole(&text);
        let _ = prepare("/w/a.go", &text, &l, &|| false);
        let before = crate::heap::here();
        let p = prepare("/w/a.go", &text, &l, &|| false);
        let held = (crate::heap::here() - before) as usize;
        assert!(p.bytes() >= std::mem::size_of::<Prepared>() + held, "{n}: {} < {held}", p.bytes());
        assert!(Prepared::estimate(l.lines(), 1) >= p.bytes(), "{n}");
        if n % 256 == 1 {
            assert_eq!(p.states(), n / 256 + 1, "{n}: reached");
        }
    }
    // Two runs, each a state's distance and a line long: reached.
    let (text, lines) = head_and_tail(&["let a = 1;"; 257], 1000, &["let b = 2;"; 257], 1300);
    let l = Layout::read(&text, &lines);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    assert_eq!((l.run_count(), p.states()), (2, 4));
    assert!(Prepared::estimate(l.lines(), l.run_count()) >= p.bytes());
}

/// A preparation's and a highlight's scratch (their work reservations):
/// what they keep, the parse's own and the grammar's; the heap they rise
/// to, measured, within it: the parse's own with a grammar warm, the
/// whole job's (its grammar made and dropped) too.
#[test]
fn a_preparation_stays_within_its_scratch() {
    crate::heap::mine();
    assert_eq!(prepare_scratch(1000, 2, "Rust"), PREP_FIXED + Prepared::estimate(1000, 2) + GRAMMAR_DEFAULT);
    assert_eq!(prepare_scratch(1000, 2, "TypeScript"), PREP_FIXED + Prepared::estimate(1000, 2) + grammar_bytes("TypeScript"));
    // Tones: a row's runs at most its chars drawn, as a `Vec` grows (4, 8,
    // 16 …); a gap's none.
    let (row, run) = (std::mem::size_of::<Vec<(Range<usize>, Tone)>>(), std::mem::size_of::<(Range<usize>, Tone)>());
    let text = format!("ab\n\nabcdefghi\n{}\n", "x".repeat(3 * LINE_DRAW_MAX));
    let l = Layout::whole(&text);
    assert_eq!(tones_scratch(&l, &text, 0..0, "Go"), PREP_FIXED + GRAMMAR_DEFAULT);
    assert_eq!(tones_scratch(&l, &text, 0..3, "Go"), PREP_FIXED + 3 * row + (4 + 16) * run + GRAMMAR_DEFAULT);
    assert_eq!(tones_scratch(&l, &text, 3..4, "Ruby"), PREP_FIXED + row + 2048 * run + grammar_bytes("Ruby"));
    let samples = [
        ("/w/a.md", "# T\n\nsome *text* `code` [l](u)\n```rust\nfn a() {}\n```\n> q\n"),
        ("/w/a.java", "class A { String s = \"x\"; /* c */ }\n"),
        ("/w/a.yaml", "a:\n  - b: [1, \"s\"] # c\n"),
    ];
    let (mut most, mut job) = ((0, ""), (0, ""));
    for (path, src) in samples {
        let set = grammar();
        let warm = src.repeat(20);
        drop(prepare_in(&set, path, &warm, &Layout::whole(&warm), &|| false));
        for reps in [1, 100, 3000] {
            let text = src.repeat(reps);
            let l = Layout::whole(&text);
            let lang = language(path, &text, &l).unwrap().name.as_str();
            let (p, rose) = crate::heap::rise(|| prepare_in(&set, path, &text, &l, &|| false));
            let rose = rose as usize;
            assert!(rose <= prepare_scratch(l.lines(), l.run_count(), lang) - grammar_bytes(lang), "{path} ×{reps}: {rose}");
            most = most.max((rose.saturating_sub(p.bytes()), path));
            let rows = l.rows().min(450);
            let (_, rose) = crate::heap::rise(|| highlight_in(&set, &p, &l, &text, 0..rows));
            assert!((rose as usize) <= tones_scratch(&l, &text, 0..rows, lang) - grammar_bytes(lang), "{path} ×{reps}: tones {rose}");
            // The whole job: its grammar made, parsed with, dropped.
            let (q, rose) = crate::heap::rise(|| prepare(path, &text, &l, &|| false));
            assert!((rose as usize) <= prepare_scratch(l.lines(), l.run_count(), lang), "{path} ×{reps}: job {rose}");
            job = job.max((rose as usize, path));
            let (_, rose) = crate::heap::rise(|| highlight(&q, &l, &text, 0..rows));
            assert!((rose as usize) <= tones_scratch(&l, &text, 0..rows, lang), "{path} ×{reps}: tones job {rose}");
        }
    }
    eprintln!(
        "PREP-SCRATCH the parse's own, at most {} B ({}); PREP_FIXED {PREP_FIXED}; a whole job's Rust heap at most {} B ({})",
        most.0, most.1, job.0, job.1
    );
}

/// Run `body` (test `name`'s) in a process of its own, the test binary
/// again with only it (malloc's counts are the process's: the other tests'
/// threads would be counted too), and pass on what it says.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn alone(name: &str, body: impl FnOnce()) {
    const ALONE: &str = "SYNAPS_TEST_ALONE";
    if std::env::var(ALONE).is_ok_and(|n| n == name) {
        return body();
    }
    let test = format!("filetext::tests::{name}");
    let out = std::process::Command::new(crate::test_exe::this_binary())
        .args([test.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(ALONE, name)
        .output()
        .expect("the test binary again");
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{name}, alone: {said}");
}

/// The heap malloc has in use (Linux, glibc): Oniguruma's compiled
/// patterns are C's, which the counting allocator never sees.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_used() -> isize {
    // SAFETY: glibc's, no arguments; it only reads the allocator's counts.
    let m = unsafe { libc::mallinfo2() };
    (m.uordblks + m.hblkhd) as isize
}

/// A grammar is its job's: made when the job starts, all of it gone when
/// the job ends (nothing of one held between jobs, Shady #178 R178-01);
/// what a preparation keeps is its parse states, what it says it holds.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_grammar_goes_with_its_job() {
    alone("a_grammar_goes_with_its_job", || {
        let text = "export class A<T> extends B { private x = 1; f(y: string): void { const z = `t${y}`; } }\n// c\n".repeat(400);
        let l = Layout::whole(&text);
        // The scopes the parse names, named once for the process.
        drop(prepare("/w/a.ts", &text, &l, &|| false));
        let before = malloc_used();
        let p = prepare("/w/a.ts", &text, &l, &|| false);
        let tones = highlight(&p, &l, &text, 300..700);
        let kept = malloc_used() - before;
        let tb = tones.capacity() * std::mem::size_of::<Vec<(Range<usize>, Tone)>>()
            + tones.iter().map(|r| r.capacity() * std::mem::size_of::<(Range<usize>, Tone)>()).sum::<usize>();
        eprintln!("GRAMMAR TypeScript: after a preparation and a highlight, {kept} B held: states {} B, tones {tb} B", p.bytes());
        assert_eq!(p.language(), Some("TypeScript"));
        assert!((kept as usize) <= p.bytes() + 2 * tb + (64 << 10), "{kept} B held: a grammar stayed");
    });
}

/// Every language's grammar within what its job reserves for it
/// ([`grammar_bytes`]): its set, and every pattern of it and of the
/// languages it embeds or includes deserialized and compiled (more than a
/// job can reach). Measured with malloc's counts (Linux, glibc).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn every_grammar_is_within_its_bound() {
    alone("every_grammar_is_within_its_bound", || {
        use std::collections::{HashMap, HashSet};
        use syntect::parsing::syntax_definition::{ContextReference, MatchOperation, Pattern};
        let before = malloc_used();
        let set = grammar();
        let skeleton = malloc_used() - before;
        drop(set);
        let b = grammar().into_builder();
        let defs = b.syntaxes();
        // A linked reference is to a syntax by its position (`ContextId` says
        // it only in its `Debug`).
        let target = |r: &ContextReference| -> Option<usize> {
            match r {
                ContextReference::ByScope { scope, .. } => defs.iter().position(|d| d.scope == *scope),
                ContextReference::File { name, .. } => defs.iter().position(|d| d.name == *name),
                _ => {
                    let t = format!("{r:?}");
                    t.split("syntax_index: ").nth(1)?.split([',', ' ', '}']).next()?.parse().ok()
                }
            }
        };
        let (mut own, mut refs) = (HashMap::new(), HashMap::new());
        for (i, d) in defs.iter().enumerate() {
            let before = malloc_used();
            let copy = d.clone();
            let mut to = HashSet::new();
            for c in copy.contexts.values() {
                for p in &c.patterns {
                    let mut push = |r: &ContextReference| to.extend(target(r));
                    match p {
                        Pattern::Match(m) => {
                            // Not one that refers back to a capture (compiled
                            // per match, then dropped: the parse's scratch).
                            if syntect::parsing::Regex::try_compile(m.regex.regex_str()).is_none() {
                                m.regex.is_match("");
                            }
                            if let MatchOperation::Push(v) | MatchOperation::Set(v) = &m.operation {
                                v.iter().for_each(&mut push);
                            }
                            m.with_prototype.iter().for_each(&mut push);
                        }
                        Pattern::Include(r) => push(r),
                    }
                }
            }
            own.insert(i, malloc_used() - before);
            drop(copy);
            to.remove(&i);
            refs.insert(i, to);
        }
        // Over its bound: what the table should say (a quarter more than
        // measured: malloc's counts vary run to run by a few per cent).
        let mut over = Vec::new();
        let mut most = (0, String::new());
        let mut tightest = (0.0f64, String::new());
        for (i, d) in defs.iter().enumerate() {
            let (mut seen, mut todo) = (HashSet::from([i]), vec![i]);
            while let Some(j) = todo.pop() {
                todo.extend(refs[&j].iter().filter(|k| seen.insert(**k)));
            }
            let need = (skeleton + seen.iter().map(|j| own[j]).sum::<isize>()) as usize;
            most = most.max((need, d.name.clone()));
            let ratio = need as f64 / grammar_bytes(&d.name) as f64;
            if ratio > tightest.0 {
                tightest = (ratio, d.name.clone());
            }
            if need > grammar_bytes(&d.name) {
                over.push(format!("(\"{}\", {} << 20),", d.name, (need + need / 4).div_ceil(1 << 20)));
            }
        }
        eprintln!(
            "GRAMMAR-BOUND {} languages, the set {skeleton} B, the most {} B ({}); the tightest at {:.0} % of its bound ({})",
            defs.len(),
            most.0,
            most.1,
            tightest.0 * 100.,
            tightest.1
        );
        assert!(over.is_empty(), "past their bound:\n{}", over.join("\n"));
    });
}

/// The language index holds what it says, loaded and its first-line
/// patterns compiled (a copy of it measured: the index is the process's).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn the_language_index_is_what_it_says() {
    alone("the_language_index_is_what_it_says", || {
        let before = malloc_used();
        let index = grammar();
        assert!(index.find_syntax_by_first_line("#!/usr/bin/env python3").is_some());
        let _ = index.find_syntax_by_first_line("no language says this");
        let held = malloc_used() - before;
        eprintln!("INDEX {held} B; INDEX_BYTES {INDEX_BYTES}");
        assert!(held as usize <= INDEX_BYTES, "{held}");
    });
}

/// Tabs go to the next stop from the column they're at, whatever came
/// before them (a control drawn as one char).
#[test]
fn a_tab_goes_to_the_next_stop() {
    assert_eq!(styled("ab\tc", &[]).text, "ab  c");
    assert_eq!(styled("a\t\tb", &[]).text, "a       b");
    assert_eq!(styled("\u{1}\tx", &[]).text, "␁   x");
    assert_eq!(styled("\u{202E}\tx", &[]).text, "⟮RLO⟯   x", "five chars: to column 8");
}

/// Every row's runs are of its line, in order, none empty, none touching
/// one of its own tone; none past what's drawn.
#[test]
fn highlighted_runs_are_whole_and_in_order() {
    let samples = [
        ("/w/a.rs", rust(40)),
        ("/w/a.py", "def f(x):\n    return f\"{x}\\n\"  # c\n@d\nclass A(B): pass\n".repeat(5)),
        ("/w/a.json", "{\"a\": [1, 2.5e3, true, null, \"s\\\"\"]}\n".repeat(5)),
        ("/w/a.rst", "Title\n=====\n\n*e* **b** ``c`` `l <u>`_\n".repeat(5)),
        ("/w/a.html", "<a href=\"x\">t</a><script>var x = 1;</script>\n".repeat(5)),
        ("/w/a.sh", "echo \"$x\" ${y:-z} # c\n".repeat(5)),
    ];
    let mut runs = 0;
    for (path, text) in &samples {
        let l = Layout::whole(text);
        let p = prepare(path, text, &l, &|| false);
        let h = highlight(&p, &l, text, 0..l.rows());
        for (i, row) in h.iter().enumerate() {
            let Some(Row::Line { text: line, .. }) = l.row(text, i) else { unreachable!() };
            for (k, (r, t)) in row.iter().enumerate() {
                assert!(r.start < r.end && r.end <= line.len(), "{path} row {i}: {r:?} of {}", line.len());
                if let Some((prev, pt)) = k.checked_sub(1).map(|k| &row[k]) {
                    assert!(prev.end <= r.start && !(prev.end == r.start && pt == t), "{path} row {i}: {prev:?} {r:?}");
                }
                runs += 1;
            }
        }
    }
    assert!(runs > 200, "{runs}");
    // A line past what's drawn: its runs stop there.
    let long = format!("let s = \"{}\";\n", "x".repeat(LINE_DRAW_MAX + 100));
    let l = Layout::whole(&long);
    let p = prepare("/w/a.rs", &long, &l, &|| false);
    let h = highlight(&p, &l, &long, 0..1);
    let drawn = long.char_indices().nth(LINE_DRAW_MAX).unwrap().0;
    assert!(h[0].last().is_some_and(|(r, _)| r.end == drawn), "{:?}", h[0].last());
}

/// Each run of a read is highlighted from its own states: the tail's
/// rows past its first state from the tail's, never the head's (an open
/// comment there).
#[test]
fn each_run_is_highlighted_from_its_own_states() {
    let head: Vec<&str> = std::iter::once("/*").chain(std::iter::repeat_n("still a comment", 599)).collect();
    let (text, lines) = head_and_tail(&head, 1000, &["let a = 1;"; 600], 1599);
    let l = Layout::read(&text, &lines);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    assert_eq!(l.run_count(), 2);
    // The tail's row 300 (its second state's span): `let` a keyword.
    let row = 600 + 1 + 300;
    let h = highlight(&p, &l, &text, row..row + 1);
    assert_eq!(h[0].first().map(|(r, t)| (r.clone(), *t)), Some((0..3, Tone::Keyword)));
    let head_row = highlight(&p, &l, &text, 300..301);
    assert_eq!(head_row[0].first().map(|(_, t)| *t), Some(Tone::Comment));
}

/// What's drawn in a tone of its own: the runs not plain.
#[test]
fn only_toned_runs_are_coloured() {
    let d = styled("let a\u{1}", &[(0..3, Tone::Keyword), (3..5, Tone::Plain)]);
    let toned: Vec<(Range<usize>, Tone)> = d.toned().cloned().collect();
    assert_eq!(toned, [(0..3, Tone::Keyword), (5..8, Tone::Control)]);
}

/// `drawn_cols`, exactly (mutants on #178 round 2): a line of exactly
/// `LINE_DRAW_MAX` bytes has no `…+N`; past it, N's digits are the bytes
/// left; a wide char's line past the cap counts what's drawn then `…+N`;
/// a tab after an ASCII char or a control goes to its stop from the column
/// it's at, and the next tab from there.
#[test]
fn drawn_cols_counts_exactly() {
    assert_eq!(drawn_cols(&"y".repeat(LINE_DRAW_MAX)), LINE_DRAW_MAX, "at the cap: nothing more");
    // `…` two columns, `+` one, then N's digits.
    assert_eq!(drawn_cols(&"y".repeat(LINE_DRAW_MAX + 5)), LINE_DRAW_MAX + 3 + 1, "+5");
    assert_eq!(drawn_cols(&"y".repeat(LINE_DRAW_MAX + 12_345)), LINE_DRAW_MAX + 3 + "12,345".len());
    // Wide chars past the cap: two columns each drawn, N's digits the
    // bytes left's (14: at least the chars left, `…+7` as drawn).
    let wide = "é".repeat(LINE_DRAW_MAX + 7);
    assert_eq!(drawn_cols(&wide), 2 * LINE_DRAW_MAX + 3 + "14".len());
    assert_eq!(styled(&wide, &[]).text, format!("{}…+7", "é".repeat(LINE_DRAW_MAX)));
    // Tabs from the column they're at.
    assert_eq!(drawn_cols("a\t\tx"), 4 + 4 + 1);
    assert_eq!(drawn_cols("é\t\tx"), 2 + 3 + 4 + 1);
    assert_eq!(drawn_cols("\u{1}\tx"), 2 + 3 + 1, "a control's label is a column");
    for line in ["a\t\tx", "é\t\tx", "\u{1}\tx"] {
        let d = styled(line, &[]);
        assert_eq!(d.text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>(), drawn_cols(line), "{line:?}");
    }
}

/// The CLI's read tool and its result's virtualisation, ported as
/// synaps-client's `tests/reads.rs` ports them (`tools/read.rs` `execute`,
/// `tool_spill.rs` `read_preview` and `assemble`): what the history holds.
mod cli {
    /// A text file's result: `N\tline` each, then `... (K more lines)`.
    pub(super) fn read(content: &str) -> String {
        let lines: Vec<&str> = content.lines().collect();
        let end = 500.min(lines.len());
        let mut out: String = lines[..end].iter().enumerate().map(|(i, l)| format!("{}\t{l}\n", i + 1)).collect();
        if lines.len() > end {
            out.push_str(&format!("\n... ({} more lines)", lines.len() - end));
        }
        out
    }

    fn floor(s: &str, mut i: usize) -> usize {
        i = i.min(s.len());
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn ceil(s: &str, mut i: usize) -> usize {
        while i < s.len() && !s.is_char_boundary(i) {
            i += 1;
        }
        i
    }

    /// `text` virtualised: `head` bytes, a marker, `tail` bytes, a note.
    pub(super) fn virtualise(text: &str, head: usize, tail: usize) -> String {
        let (len, bytes) = (text.len(), text.as_bytes());
        assert!(head + tail < len);
        let mut head_end = floor(text, head);
        if let Some(nl) = bytes[..head_end].iter().rposition(|&b| b == b'\n')
            && 2 * (nl + 1) >= head_end
        {
            head_end = nl + 1;
        }
        let mut tail_start = ceil(text, len - tail);
        if tail_start < len
            && bytes[tail_start - 1] != b'\n'
            && let Some(off) = bytes[tail_start..].iter().position(|&b| b == b'\n')
        {
            let line_start = tail_start + off + 1;
            if 2 * (len - line_start) >= len - tail_start {
                tail_start = line_start;
            }
        }
        assert!(text.is_char_boundary(tail_start - 1), "the CLI would panic");
        let newlines = |r: std::ops::Range<usize>| bytes[r].iter().filter(|&&b| b == b'\n').count();
        let before = newlines(0..head_end);
        let within = newlines(head_end..tail_start - 1);
        let after = newlines(tail_start - 1..len);
        let total = before + within + after + usize::from(!text.ends_with('\n'));
        let line_at = |pos: usize| -> Option<usize> {
            let start = text[..pos].rfind('\n').map_or(0, |nl| nl + 1);
            text[start..].split('\t').next()?.parse::<usize>().ok().filter(|n| *n > 0)
        };
        let (marker, note) = match line_at(head_end).zip(line_at(tail_start - 1)).filter(|(f, l)| f <= l) {
            Some((f, l)) => (
                format!("[... file lines {f}-{l} omitted ...]"),
                format!(
                    "[Output virtualised: {len} bytes; file lines {f}-{l} are omitted above. Read /w/a.rs with offset={} limit={} to see them.]",
                    f - 1,
                    l - f + 1
                ),
            ),
            None => {
                let (f, l) = (before + 1, before + within + 1);
                (
                    format!("[... lines {f}-{l} omitted ...]"),
                    format!(
                        "[Output virtualised: {len} bytes, {total} lines; lines {f}-{l} of this output are omitted above. Read /w/a.rs with offset/limit to see the rest.]"
                    ),
                )
            }
        };
        let (h, t) = (&text[..head_end], &text[tail_start..]);
        let mut out = h.to_string();
        if !h.is_empty() && !h.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&marker);
        out.push('\n');
        out.push_str(t);
        if !t.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
        out.push_str(&note);
        out
    }

    /// What the parser makes of a result of an unranged read.
    pub(super) fn lines(result: &str) -> synaps_client::transcript::reads::ReadLines {
        use synaps_client::transcript::reads::{ReadRequest, ReadView, read_view};
        match read_view(result, &ReadRequest::of(&serde_json::json!({"path": "/w/a.rs"}))) {
            ReadView::Lines(l) => l,
            other => panic!("not lines: {other:?}"),
        }
    }
}

/// Every gap row agrees with the parser: lines it says the result left
/// out are "not sent", never "not read"; every one of them has a row.
fn agrees(l: &Layout, text: &str, lines: &ReadLines) {
    let gaps: Vec<Gap> = rows(l, text).into_iter().filter_map(|r| if let Row::Gap(g) = r { Some(g) } else { None }).collect();
    if let Some((a, b)) = lines.gap {
        for n in a..=b {
            let g = gaps.iter().find(|g| g.first <= n && g.last.is_none_or(|e| n <= e));
            assert_eq!(g.map(|g| g.why), Some(GapWhy::NotSent), "line {n}: {gaps:?}");
        }
    }
}

/// R178-09 (Shady's repro 1): one enormous line virtualised, both pieces
/// inside it: the parser keeps no line, says line 1 was left out; the view
/// says it wasn't sent (it was read).
#[test]
fn a_read_with_no_whole_line_says_its_line_wasnt_sent() {
    let content = format!("{}{}\n", "é".repeat(30_000), "a".repeat(60_000));
    let v = cli::virtualise(&cli::read(&content), 4096, 2048);
    let lines = cli::lines(&v);
    assert_eq!((lines.spans.len(), lines.gap, lines.total, lines.cut), (0, Some((1, 1)), Some(1), false));
    let l = Layout::read(&v, &lines);
    let gap = Gap { first: 1, last: Some(1), why: GapWhy::NotSent };
    assert_eq!(rows(&l, &v), [Row::Gap(gap)]);
    assert_eq!(gap.words(), "line 1 wasn't sent");
}

/// R178-09 (Shady's repro 2): the output form, its trailer cut: a whole
/// head, the lines to 500 left out of what was sent, the rest (after 500)
/// not read; the two said apart.
#[test]
fn a_cut_trailers_omitted_lines_are_not_sent_then_not_read() {
    let content: String = (1..=700).map(|i| format!("{:<30}\n", format!("line {i}"))).collect();
    let v = cli::virtualise(&cli::read(&content), 4096, 9);
    let lines = cli::lines(&v);
    let h = lines.spans[0].last();
    assert_eq!((lines.spans.len(), lines.gap, lines.total, lines.stopped), (1, Some((h + 1, 500)), None, true));
    let l = Layout::read(&v, &lines);
    let tail: Vec<Row> = rows(&l, &v).into_iter().skip(h as usize).collect();
    assert_eq!(
        tail,
        [
            Row::Gap(Gap { first: h + 1, last: Some(500), why: GapWhy::NotSent }),
            Row::Gap(Gap { first: 501, last: None, why: GapWhy::NotRead })
        ]
    );
    agrees(&l, &v, &lines);
}

/// R178-09: a head cut inside the first line, a whole tail: the lines
/// before the tail weren't sent (the read began at line 1); a whole head
/// and a tail cut inside the last line: after the head, not sent.
#[test]
fn a_head_only_or_tail_only_read_says_the_rest_wasnt_sent() {
    // Tail only: line 1 enormous, then 300 short lines.
    let content = format!("{}\n{}", "x".repeat(20_000), (2..=301).map(|i| format!("line {i}\n")).collect::<String>());
    let v = cli::virtualise(&cli::read(&content), 4096, 2048);
    let lines = cli::lines(&v);
    assert_eq!(lines.spans.len(), 1, "{lines:?}");
    let s = &lines.spans[0];
    assert!(s.first > 1 && s.last() == 301 && lines.gap == Some((1, s.first - 1)), "{lines:?}");
    let l = Layout::read(&v, &lines);
    assert_eq!(l.row(&v, 0), Some(Row::Gap(Gap { first: 1, last: Some(s.first - 1), why: GapWhy::NotSent })));
    agrees(&l, &v, &lines);
    // Head only: 300 short lines, then the last one enormous.
    let content = format!("{}{}\n", (1..=300).map(|i| format!("line {i}\n")).collect::<String>(), "x".repeat(20_000));
    let v = cli::virtualise(&cli::read(&content), 2048, 4096);
    let lines = cli::lines(&v);
    assert_eq!(lines.spans.len(), 1, "{lines:?}");
    let s = &lines.spans[0];
    assert!(s.first == 1 && lines.gap == Some((s.last() + 1, 301)), "{lines:?}");
    let l = Layout::read(&v, &lines);
    assert_eq!(l.row(&v, s.count as usize), Some(Row::Gap(Gap { first: s.last() + 1, last: Some(301), why: GapWhy::NotSent })));
    assert_eq!(l.rows(), s.count as usize + 1, "nothing after line 301 claimed");
    agrees(&l, &v, &lines);
}

/// What `prepare` held after it ran (the heap's count: Rust's blocks) and
/// the most it held at once, `text` named `path`; and the preparation.
fn witnessed(path: &str, text: &str) -> (Prepared, usize, usize) {
    crate::heap::mine();
    // The process's one-time tables (scope names) made first.
    let warm = "fn a() { let s = r#\"x\"#; }\n[1, [2]]\n";
    drop(prepare(path, warm, &Layout::whole(warm), &|| false));
    let l = Layout::whole(text);
    let before = crate::heap::here();
    let (p, peak) = crate::heap::rise(|| prepare(path, text, &l, &|| false));
    let held = (crate::heap::here() - before).max(0) as usize;
    (p, held, peak.max(0) as usize)
}

/// R178-10 (Shady's repro): a raw string opened on a 600 KiB line and
/// left open for 65,536 lines. syntect keeps a copy of the opening line in
/// the state of a context that refers back to it, so every checkpoint
/// would hold one (149 MiB charged as 512 KiB). Now: never more held than
/// charged, never more charged than reserved, the parse within its work
/// reservation; here, too complex to highlight: plain.
#[test]
fn a_raw_strings_opening_line_isnt_kept_in_every_checkpoint() {
    let text = format!("let s = r#\"{}{}", "x".repeat(600 * 1024), "\n".repeat(65_536));
    assert!(text.len() < HL_MAX);
    let l = Layout::whole(&text);
    let (reserved, work) = (Prepared::estimate(l.lines(), l.run_count()), prepare_scratch(l.lines(), l.run_count(), "Rust"));
    let (p, held, peak) = witnessed("/w/big.rs", &text);
    eprintln!("RAW-STRING held {held} B, charged {} B, reserved {reserved} B; peak {peak} B, work {work} B", p.bytes());
    assert!(held <= p.bytes() + (64 << 10), "{held} B held, {} charged", p.bytes());
    assert!(p.bytes() <= reserved && peak <= work, "{} of {reserved}; {peak} of {work}", p.bytes());
    assert!(p.declined() && p.language().is_none(), "too complex: plain");
}

/// R178-10: deep nesting (a JSON array 4,000 deep, a bracket a line): its
/// state's stack grows a level a line. Held within what's charged, charged
/// within what's reserved, the parse within its work: too complex, plain.
/// Nesting 20 deep is highlighted, its states charged what they hold.
#[test]
fn a_deep_parse_state_is_charged_or_declined() {
    let deep = format!("{}{}", "[\n".repeat(4000), "]\n".repeat(4000));
    let l = Layout::whole(&deep);
    let (reserved, work) = (Prepared::estimate(l.lines(), l.run_count()), prepare_scratch(l.lines(), l.run_count(), "JSON"));
    let (p, held, peak) = witnessed("/w/deep.json", &deep);
    eprintln!("DEEP-STATE held {held} B, charged {} B, reserved {reserved} B; peak {peak} B, work {work} B", p.bytes());
    assert!(held <= p.bytes() + (64 << 10) && p.bytes() <= reserved && peak <= work);
    assert!(p.declined(), "too complex: plain");
    let some = format!("{}{}", "[1,\n".repeat(20), "2]\n".repeat(20)).repeat(200);
    let l = Layout::whole(&some);
    let (p, held, _) = witnessed("/w/some.json", &some);
    assert!(!p.declined() && p.language() == Some("JSON"), "highlighted");
    assert!(held <= p.bytes() + (64 << 10) && p.bytes() <= Prepared::estimate(l.lines(), l.run_count()));
}

/// R178-10: what a state is charged covers what a clone of it holds (the
/// heap's count of Rust's blocks), across languages and shapes: plain
/// code, a raw string open over short lines (a copied line a level), a
/// deep stack, Markdown's embeds.
#[test]
fn a_states_charge_covers_its_clone() {
    crate::heap::mine();
    let raw = format!("fn a() {{\n    let s = r##\"{}\"##;\n}}\n", "short line\n".repeat(600));
    let samples = [
        ("/w/a.rs", rust(800)),
        ("/w/raw.rs", raw),
        ("/w/deep.json", format!("{}{}", "[\n".repeat(300), "]\n".repeat(300))),
        ("/w/a.md", "# T\n\n```rust\nfn a() {}\n```\n\n- [x] *a* `b`\n".repeat(200)),
        ("/w/a.ts", "export class A<T> { f(y: string): void { const z = `t${y}`; } }\n".repeat(600)),
    ];
    let mut most = 0.0f64;
    for (path, text) in &samples {
        let l = Layout::whole(text);
        let p = prepare(path, text, &l, &|| false);
        for s in p.states.iter().flatten() {
            let charged = state_heap(s, usize::MAX).expect("no bound");
            let (kept, rose) = crate::heap::rise(|| s.clone());
            drop(kept);
            assert!(rose.max(0) as usize <= charged, "{path}: {rose} B held, {charged} charged");
            most = most.max(rose as f64 / charged as f64);
        }
    }
    eprintln!("STATE-CHARGE a clone at most {:.0} % of its charge", most * 100.);
}

/// R178-10: the same with malloc's counts (Rust's blocks, Oniguruma's C
/// regions, malloc's own overhead), a process of its own: a state that
/// refers back (a raw string open) is charged at least what its clone
/// takes from malloc.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_states_charge_covers_its_clone_in_malloc() {
    alone("a_states_charge_covers_its_clone_in_malloc", || {
        let raw = format!("fn a() {{\n    let s = r##\"{}\"##;\n}}\n", "short line\n".repeat(600));
        let l = Layout::whole(&raw);
        let p = prepare("/w/raw.rs", &raw, &l, &|| false);
        assert!(p.states() > 1);
        for s in p.states.iter().flatten() {
            let charged = state_heap(s, usize::MAX).expect("no bound");
            let before = malloc_used();
            let kept = s.clone();
            let took = malloc_used() - before;
            drop(kept);
            assert!(took.max(0) as usize <= charged, "{took} B from malloc, {charged} charged");
        }
    });
}

/// R178-10: a line longer than [`HL_LINE_MAX`] anywhere: the version is
/// declined before that line is parsed (plain); one at the bound is not.
#[test]
fn a_line_over_the_highlighting_bound_declines_the_version() {
    let over = format!("fn a() {{}}\n// {}\nfn b() {{}}\n", "x".repeat(HL_LINE_MAX));
    let p = prepare("/w/a.rs", &over, &Layout::whole(&over), &|| false);
    assert!(p.declined() && p.states() == 0);
    let at = format!("fn a() {{}}\n//{}\nfn b() {{}}\n", "x".repeat(HL_LINE_MAX - 2));
    let p = prepare("/w/a.rs", &at, &Layout::whole(&at), &|| false);
    assert!(!p.declined() && p.language() == Some("Rust"));
}

/// R178-10: hostile lines at [`HL_LINE_MAX`]: heredocs opened by the
/// hundred on one line (each a context that keeps the line), raw strings
/// by the hundred, then lines the states are kept over. Whatever it comes
/// to (highlighted or declined), it holds no more than it's charged, is
/// charged no more than reserved, and its parse stays within its work.
#[test]
fn hostile_lines_at_the_bound_stay_within_their_budgets() {
    let lines = [("/w/h.sh", "cat <<A1 "), ("/w/h.rb", "f(<<~A1, "), ("/w/h.pl", "print <<A1, "), ("/w/r.rs", "r#\"x\"# ")];
    for (path, piece) in lines {
        let line = piece.repeat(HL_LINE_MAX / piece.len());
        assert!(line.len() <= HL_LINE_MAX);
        let text = format!("{line}\n{}", "body\n".repeat(1500));
        let l = Layout::whole(&text);
        let name = language(path, &text, &l).map(|s| s.name.as_str()).expect("a language");
        let (reserved, work) = (Prepared::estimate(l.lines(), 1), prepare_scratch(l.lines(), 1, name));
        let (p, held, peak) = witnessed(path, &text);
        eprintln!(
            "HOSTILE {path}: declined {}, held {held} B, charged {} B, reserved {reserved} B; peak {peak} B, work {work} B",
            p.declined(),
            p.bytes()
        );
        assert!(held <= p.bytes() + (64 << 10) && p.bytes() <= reserved && peak <= work, "{path}");
    }
}

/// R178-09: what the parser says was left out after the last line shown,
/// the total not said, nor stopped nor cut: those lines weren't sent, and
/// nothing after them is claimed; an interval before the last line shown
/// adds nothing after it.
#[test]
fn lines_left_out_after_the_last_shown_are_not_sent() {
    let (text, s) = numbered(1, &["a", "b", "c"]);
    let mut lines = ReadLines { spans: vec![s], total: None, gap: Some((4, 9)), stopped: false, cut: false };
    let l = Layout::read(&text, &lines);
    assert_eq!((l.rows(), l.row(&text, 3)), (4, Some(Row::Gap(Gap { first: 4, last: Some(9), why: GapWhy::NotSent }))));
    lines.gap = Some((2, 3));
    assert_eq!(Layout::read(&text, &lines).rows(), 3, "nothing after the last shown");
    lines.gap = Some((4, 4));
    assert_eq!(Layout::read(&text, &lines).row(&text, 3), Some(Row::Gap(Gap { first: 4, last: Some(4), why: GapWhy::NotSent })));
}

/// A state's meter, exactly: a byte a byte its `Debug` says, 32 a list or
/// string it says, 256 a capture region; at its cap, said; a byte under
/// it, `None`. A fresh state (no string, no region), and one a heredoc's
/// line is copied into (a region and a string; no `[` or `"` in it).
#[test]
fn a_states_meter_is_exact_and_stops_at_its_cap() {
    let set = grammar();
    let text = "cat <<EOF\nbody\n";
    let l = Layout::whole(text);
    let ix = language("/w/h.sh", text, &l).and_then(|x| INDEX.syntaxes().iter().position(|s| std::ptr::eq(s, x))).unwrap();
    let mut s = State { parse: ParseState::new(&set.syntaxes()[ix]), scopes: ScopeStack::new() };
    for n in [0, 1] {
        if n == 1 {
            step(&mut s, "cat <<EOF\n", &set, |_, _| {});
        }
        let said = format!("{:?}{:?}", s.parse, s.scopes);
        let regions = said.matches("Region {").count();
        assert_eq!(regions > 0, n == 1, "{n}");
        let want = said.len() * METER_BYTE + (said.matches('[').count() + said.matches('"').count()) * METER_LIST + regions * REGION_BYTES;
        assert_eq!(state_heap(&s, usize::MAX), Some(want), "{n}");
        assert_eq!(state_heap(&s, want), Some(want), "{n}: at its cap");
        assert_eq!(state_heap(&s, want - 1), None, "{n}: over");
    }
}

/// What a preparation says it holds: itself, its lists' room, and its
/// states' meters, each kept state metered as it was kept.
#[test]
fn a_preparations_bytes_are_its_lists_and_its_states_meters() {
    let (text, lines) = head_and_tail(&["let a = 1;"; 600], 1000, &["let b = 2;"; 300], 1300);
    let l = Layout::read(&text, &lines);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    assert!(!p.declined() && p.states() == 3 + 2);
    let metered: usize = p.states.iter().flatten().map(|s| state_heap(s, usize::MAX).unwrap()).sum();
    assert_eq!(p.held, metered);
    let lists = p.states.capacity() * std::mem::size_of::<Vec<State>>()
        + p.states.iter().map(|v| v.capacity() * std::mem::size_of::<State>()).sum::<usize>();
    assert_eq!((p.states.capacity(), p.states[0].capacity(), p.states[1].capacity()), (2, 3, 2));
    assert_eq!(p.bytes(), std::mem::size_of::<Prepared>() + lists + metered);
}
