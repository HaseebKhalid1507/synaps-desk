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

/// The row a view's width is measured from: the longest line's, the
/// first of equals; a gap is never it.
#[test]
fn the_widest_row_is_the_longest_lines() {
    assert_eq!(Layout::whole("ab\nabcd\nabc\nabcd\n").widest_row(), 1);
    assert_eq!(Layout::whole("a\nb\nlonger at the end").widest_row(), 2, "no newline after it");
    assert_eq!(Layout::whole("").widest_row(), 0);
    let (head, h) = numbered(1, &["a"]);
    let (tail, t) = numbered(9, &["the longest line"]);
    let text = format!("{head}\n... [lines 2-8 not shown] ...\n{tail}");
    let t = Span { bytes: text.len() - tail.len()..text.len(), ..t };
    let lines = ReadLines { spans: vec![h, t], total: Some(9), gap: Some((2, 8)), stopped: false, cut: false };
    assert_eq!(Layout::read(&text, &lines).widest_row(), 2, "after the gap's row");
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
