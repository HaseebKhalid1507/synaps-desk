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
/// and its first line's: its estimate, reached by runs a state's distance
/// and a line long; what it holds is never above what it says.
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
            assert_eq!(Prepared::estimate(l.lines(), 1), p.bytes(), "{n}: reached");
        }
    }
    // Two runs, each a state's distance and a line long: reached.
    let (text, lines) = head_and_tail(&["let a = 1;"; 257], 1000, &["let b = 2;"; 257], 1300);
    let l = Layout::read(&text, &lines);
    let p = prepare("/w/a.rs", &text, &l, &|| false);
    assert_eq!((l.run_count(), p.states()), (2, 4));
    assert_eq!(Prepared::estimate(l.lines(), l.run_count()), p.bytes());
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
    let long = format!("let s = \"{}\";\n", "x".repeat(3 * LINE_DRAW_MAX));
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
