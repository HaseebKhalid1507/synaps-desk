//! The strict read parser (synaps-desk open files, DESIGN §3.3 and §12's
//! fixtures): a `read`'s history result is numbered lines, whole, cut or
//! virtualised, a dedupe stub, or not recognized. A strict rejection beats
//! an invented line number: every line the parser shows is the file's line
//! with that number, or it shows none.
//!
//! The fixtures are made by the CLI's own code, ported below line for line
//! from SynapsCLI `013d1c47` (`tools/read.rs` `execute`,
//! `runtime/tool_spill.rs` `Cut`/`assemble`/`read_preview`,
//! `runtime/helpers.rs` `truncate_tool_result`, `agent-core` `truncate_str`),
//! with sizes that are configuration swept rather than assumed.

use serde_json::json;
use synaps_client::transcript::reads::{
    DROPPED_STUB, FILE_GAP, FILE_NOTE, LINE_GAP, LINE_NOTE, MORE_LINES, PREVIEW_TRUNCATED, ReadLines, ReadRequest, ReadView, TRUNCATED,
    UNCHANGED, VIRTUALISED, read_view, unchanged_target,
};

// ── the CLI, ported ───────────────────────────────────────────────────

/// `tools/read.rs` `execute`, a text file's result.
fn read_tool(content: &str, offset: Option<u64>, limit: Option<u64>) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let total_lines = lines.len();
    let offset = offset.unwrap_or(0) as usize;
    let limit = limit.map(|l| l as usize).unwrap_or(500.min(total_lines));
    let start = offset.min(total_lines);
    let end = start.saturating_add(limit).min(total_lines);
    let mut result = String::new();
    for (i, line) in lines[start..end].iter().enumerate() {
        result.push_str(&format!("{}\t{}\n", start + i + 1, line));
    }
    if total_lines > end {
        result.push_str(&format!("\n... ({} more lines)", total_lines - end));
    }
    result
}

/// `agent-core` `truncate_str`.
fn truncate_str(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `runtime/helpers.rs` `truncate_tool_result` (spill off, or a ranged read).
fn truncate_tool_result(result: &str, max_bytes: usize) -> String {
    let text = truncate_str(result, max_bytes);
    if text.len() == result.len() {
        return text.to_string();
    }
    format!("{}\n\n[truncated — {} total bytes, showing first {}]", text, result.len(), text.len())
}

/// `tools/output.rs` `bounded_preview`: the UI lane's live result.
fn bounded_preview(s: &str, max_bytes: usize) -> String {
    let text = truncate_str(s, max_bytes);
    if text.len() == s.len() {
        return text.to_string();
    }
    format!("{}\n\n[preview truncated — {} of {} bytes shown]", text, text.len(), s.len())
}

/// `tool_spill.rs` `Cut`.
struct Cut {
    head_end: usize,
    tail_start: usize,
    total_lines: usize,
    omitted_first: usize,
    omitted_last: usize,
}

fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char_boundary(s: &str, mut i: usize) -> usize {
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

impl Cut {
    fn new(text: &str, head: usize, tail: usize) -> Option<Self> {
        let len = text.len();
        if head.saturating_add(tail) >= len {
            return None;
        }
        let bytes = text.as_bytes();
        let mut head_end = floor_char_boundary(text, head);
        if let Some(nl) = bytes[..head_end].iter().rposition(|&b| b == b'\n')
            && 2 * (nl + 1) >= head_end
        {
            head_end = nl + 1;
        }
        let mut tail_start = ceil_char_boundary(text, len - tail);
        if tail_start < len
            && bytes[tail_start - 1] != b'\n'
            && let Some(off) = bytes[tail_start..].iter().position(|&b| b == b'\n')
        {
            let line_start = tail_start + off + 1;
            if 2 * (len - line_start) >= len - tail_start {
                tail_start = line_start;
            }
        }
        let newlines = |range: std::ops::Range<usize>| bytes[range].iter().filter(|&&b| b == b'\n').count();
        let before_omitted = newlines(0..head_end);
        let within_omitted = newlines(head_end..tail_start - 1);
        let after = newlines(tail_start - 1..len);
        let total_lines = before_omitted + within_omitted + after + usize::from(!text.ends_with('\n'));
        Some(Cut {
            head_end,
            tail_start,
            total_lines,
            omitted_first: before_omitted + 1,
            omitted_last: before_omitted + within_omitted + 1,
        })
    }

    fn omitted_lines(&self) -> usize {
        self.omitted_last - self.omitted_first + 1
    }
}

/// `tool_spill.rs` `assemble`.
fn assemble(text: &str, cut: &Cut, marker: &str, note: &str) -> String {
    let (head, tail) = (&text[..cut.head_end], &text[cut.tail_start..]);
    let mut out = String::new();
    out.push_str(head);
    if !head.is_empty() && !head.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(marker);
    out.push('\n');
    out.push_str(tail);
    if !tail.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
    out.push_str(note);
    out
}

/// `tool_spill.rs` `read_preview`, for a read of `path`.
fn read_preview(text: &str, cut: &Cut, path: &str) -> String {
    let file_line_at = |pos: usize| -> Option<usize> {
        let start = text[..pos].rfind('\n').map_or(0, |nl| nl + 1);
        let digits = text[start..].split('\t').next()?;
        digits.parse::<usize>().ok().filter(|n| *n > 0)
    };
    let file_range = file_line_at(cut.head_end).zip(file_line_at(cut.tail_start - 1)).filter(|(first, last)| first <= last);
    match file_range {
        Some((first, last)) => {
            let marker = format!("[... file lines {first}-{last} omitted ...]");
            let note = format!(
                "[Output virtualised: {} bytes; file lines {first}-{last} are omitted above. \
                 Read {} with offset={} limit={} to see them.]",
                text.len(),
                path,
                first - 1,
                last - first + 1,
            );
            assemble(text, cut, &marker, &note)
        }
        None => {
            let (first, last) = (cut.omitted_first, cut.omitted_last);
            let marker = format!("[... lines {first}-{last} omitted ...]");
            let note = format!(
                "[Output virtualised: {} bytes, {} lines; lines {first}-{last} of this output \
                 are omitted above. Read {} with offset/limit to see the rest.]",
                text.len(),
                cut.total_lines,
                path,
            );
            let _ = cut.omitted_lines();
            assemble(text, cut, &marker, &note)
        }
    }
}

/// `ToolSpill::virtualise` for a read with no limit: `None` keeps it whole,
/// or (see [`cli_panics`]) the CLI makes no result at all.
fn virtualise(text: &str, threshold: usize, head: usize, tail: usize) -> Option<String> {
    if text.len() <= threshold {
        return None;
    }
    let cut = Cut::new(text, head, tail)?;
    if cli_panics(text, &cut) {
        return None;
    }
    Some(read_preview(text, &cut, "/w/src/a file.rs"))
}

/// `read_preview` slices `text[..cut.tail_start - 1]` (`tool_spill.rs:564`,
/// `013d1c47` and `origin/dev`): when the tail's cut stays mid-line just
/// after a multi-byte character, that index is inside it and the CLI
/// panics, so no such result reaches the history.
fn cli_panics(text: &str, cut: &Cut) -> bool {
    !text.is_char_boundary(cut.tail_start - 1)
}

// ── helpers ───────────────────────────────────────────────────────────

fn req(offset: Option<u64>, limit: Option<u64>) -> ReadRequest {
    let mut input = json!({"path": "/w/a.rs"});
    if let Some(o) = offset {
        input["offset"] = json!(o);
    }
    if let Some(l) = limit {
        input["limit"] = json!(l);
    }
    ReadRequest::of(&input)
}

fn lines(view: &ReadView) -> &ReadLines {
    match view {
        ReadView::Lines(l) => l,
        other => panic!("expected lines, got {other:?}"),
    }
}

fn shown<'a>(l: &'a ReadLines, text: &'a str) -> Vec<(u64, &'a str)> {
    l.lines(text).collect()
}

/// A file of `n` lines: `line 1 …`, `line 2 …`, each `width` wide.
fn file(n: usize, width: usize) -> String {
    (1..=n).map(|i| format!("{:<width$}\n", format!("line {i}"))).collect()
}

/// Every line shown is the file's line with that number; the spans are
/// in order, never overlapping, never in the gap; a total, if said, is
/// the file's; complete only if every line is shown.
fn honest(view: &ReadView, text: &str, content: &str, why: &str) {
    let truth: Vec<&str> = content.lines().collect();
    let ReadView::Lines(l) = view else { return };
    // Every span is whole lines of the text, each with its own number.
    for s in &l.spans {
        let body = text.get(s.bytes.clone()).unwrap_or_else(|| panic!("{why}: span {s:?} outside the text"));
        assert!(s.count > 0 && body.ends_with('\n'), "{why}: span {s:?}");
        assert!(s.bytes.start == 0 || text.as_bytes()[s.bytes.start - 1] == b'\n', "{why}: span {s:?} starts mid-line");
        assert_eq!(body.matches('\n').count() as u64, s.count, "{why}: span {s:?}'s count");
        for (line, n) in body.split_terminator('\n').zip(s.first..) {
            assert!(line.starts_with(&format!("{n}\t")), "{why}: line {n} is numbered {line:?}");
        }
    }
    let mut last = 0;
    for (n, line) in l.lines(text) {
        assert!(n > last, "{why}: line {n} after {last}");
        last = n;
        assert_eq!(Some(&line), truth.get(n as usize - 1), "{why}: line {n} is not the file's");
        if let Some((a, b)) = l.gap {
            assert!(n < a || n > b, "{why}: line {n} in the gap {a}-{b}");
        }
    }
    if let Some(t) = l.total {
        assert_eq!(t, truth.len() as u64, "{why}: total");
    }
    if l.complete() {
        assert_eq!(l.shown(), truth.len() as u64, "{why}: complete");
    }
}

/// A read's output's numbered lines: each number and its bytes (`\n` included).
fn numbered_lines(text: &str) -> Vec<(u64, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let n = line.split_once('\t').and_then(|(n, _)| n.parse::<u64>().ok());
        if let (Some(n), true) = (n, line.ends_with('\n')) {
            out.push((n, at..at + line.len()));
        }
        at += line.len();
    }
    out
}

/// The view shows exactly `expected`: every whole line the CLI sent, no other.
fn shows_exactly(view: &ReadView, text: &str, expected: impl Iterator<Item = u64>, why: &str) {
    let ReadView::Lines(l) = view else { panic!("{why}: {view:?}") };
    let shown: Vec<u64> = l.lines(text).map(|(n, _)| n).collect();
    assert_eq!(shown, expected.collect::<Vec<_>>(), "{why}: lines shown");
}

// ── the forms, pinned to the CLI's words ──────────────────────────────

#[test]
fn every_form_is_the_clis_own_words() {
    // `tools/read.rs`: `\n... ({} more lines)`.
    assert_eq!(format!("{}12{}", MORE_LINES.0, MORE_LINES.1), "\n... (12 more lines)");
    // `tool_spill.rs` `read_preview`: both markers, both notes.
    assert_eq!(format!("{}3-9{}", FILE_GAP.0, FILE_GAP.1), "[... file lines 3-9 omitted ...]");
    assert_eq!(format!("{}3-9{}", LINE_GAP.0, LINE_GAP.1), "[... lines 3-9 omitted ...]");
    assert_eq!(
        format!("{VIRTUALISED}900{}3-9{}/w/a{}2{}7{}", FILE_NOTE[0], FILE_NOTE[1], FILE_NOTE[2], FILE_NOTE[3], FILE_NOTE[4]),
        "[Output virtualised: 900 bytes; file lines 3-9 are omitted above. Read /w/a with offset=2 limit=7 to see them.]"
    );
    assert_eq!(
        format!("{VIRTUALISED}900{}12{}3-9{}/w/a{}", LINE_NOTE[0], LINE_NOTE[1], LINE_NOTE[2], LINE_NOTE[3]),
        "[Output virtualised: 900 bytes, 12 lines; lines 3-9 of this output are omitted above. Read /w/a with offset/limit to see the rest.]"
    );
    // `helpers.rs` `truncate_tool_result`, `output.rs` `bounded_preview`.
    assert_eq!(format!("x{}9{}1{}", TRUNCATED.0, TRUNCATED.1, TRUNCATED.2), "x\n\n[truncated — 9 total bytes, showing first 1]");
    assert_eq!(
        format!("x{}1{}9{}", PREVIEW_TRUNCATED.0, PREVIEW_TRUNCATED.1, PREVIEW_TRUNCATED.2),
        "x\n\n[preview truncated — 1 of 9 bytes shown]"
    );
    // `read_dedupe.rs` `unchanged_stub`, `DROPPED_STUB`.
    assert_eq!(
        format!("{}toolu_7{}", UNCHANGED.0, UNCHANGED.1),
        "[File unchanged since your earlier read (toolu_7). That result is current; use it instead of re-reading. If it's no longer in your context, read the file again.]"
    );
    assert_eq!(DROPPED_STUB, "[Earlier file content was dropped at a context rollover; read the file again if you need it.]");
    // The port makes the same words.
    assert_eq!(truncate_tool_result("héllo", 2), "h\n\n[truncated — 6 total bytes, showing first 1]");
    assert_eq!(bounded_preview("héllo", 2), "h\n\n[preview truncated — 1 of 6 bytes shown]");
}

// ── §12's fixtures ────────────────────────────────────────────────────

#[test]
fn an_empty_file_and_an_empty_range_are_told_apart() {
    assert_eq!(read_tool("", None, None), "");
    assert_eq!(read_view("", &req(None, None)), ReadView::EmptyFile);
    // Past the end, or with a limit, empty says nothing of the file.
    assert_eq!(read_tool("a\nb\n", Some(9), None), "");
    assert_eq!(read_view("", &req(Some(9), None)), ReadView::NoLines);
    assert_eq!(read_view("", &req(None, Some(5))), ReadView::NoLines);
    assert_eq!(read_view("", &req(Some(0), Some(0))), ReadView::NoLines);
}

#[test]
fn limit_zero_shows_no_lines_and_counts_them_all() {
    let text = read_tool("a\nb\nc\n", None, Some(0));
    assert_eq!(text, "\n... (3 more lines)");
    let view = read_view(&text, &req(None, Some(0)));
    let l = lines(&view);
    assert!(l.spans.is_empty());
    assert_eq!((l.total, l.stopped, l.complete()), (Some(3), true, false));
}

#[test]
fn an_offset_past_the_end_is_no_lines() {
    let text = read_tool(&file(3, 8), Some(3), None);
    assert_eq!(read_view(&text, &req(Some(3), None)), ReadView::NoLines);
}

#[test]
fn crlf_and_a_missing_final_newline_are_lines_not_bytes() {
    // A read is `str::lines()`: the CR of a CRLF and the final newline are
    // gone, so these three files read the same, and the view says lines.
    let (lf, crlf, bare) = ("one\ntwo\n", "one\r\ntwo\r\n", "one\ntwo");
    let text = read_tool(crlf, None, None);
    assert_eq!(text, read_tool(lf, None, None));
    assert_eq!(text, read_tool(bare, None, None));
    let view = read_view(&text, &req(None, None));
    let l = lines(&view);
    assert!(l.complete());
    assert_eq!(shown(l, &text), vec![(1, "one"), (2, "two")]);
}

#[test]
fn one_enormous_line_virtualised_shows_none_of_it() {
    // Multi-byte where the head is cut, ASCII where the tail is (see
    // `cli_panics`).
    let content = format!("{}{}\n", "é".repeat(30_000), "a".repeat(60_000));
    let text = read_tool(&content, None, None);
    let v = virtualise(&text, 12 * 1024, 4096, 2048).expect("virtualised");
    assert!(v.contains("[... file lines 1-1 omitted ...]"), "{v:.200}");
    let view = read_view(&v, &req(None, None));
    let l = lines(&view);
    // Both cuts fell inside the line: neither piece is shown as a line.
    assert!(l.spans.is_empty(), "{l:?}");
    assert_eq!((l.gap, l.total, l.complete()), (Some((1, 1)), Some(1), false));
    honest(&view, &v, &content, "enormous");
}

#[test]
fn a_cut_on_a_unicode_boundary_drops_the_cut_lines() {
    // Four-byte characters: every byte budget lands inside one somewhere.
    let content: String = (1..=400).map(|i| format!("{i:>4} 𝄞𝄞𝄞 ✓ ünïcödé {}\n", "😀".repeat(i % 7))).collect();
    let text = read_tool(&content, None, None);
    let mut seen = 0;
    for head in (2000..2100).step_by(1) {
        let v = virtualise(&text, 4096, head, 1031 + head % 2).expect("virtualised");
        let view = read_view(&v, &req(None, None));
        let l = lines(&view);
        assert_eq!(l.spans.len(), 2, "head {head}");
        honest(&view, &v, &content, &format!("head {head}"));
        seen += 1;
    }
    assert_eq!(seen, 100);
}

#[test]
fn the_file_line_form_shows_its_head_and_tail_and_names_its_gap() {
    let content = file(1200, 30);
    let text = read_tool(&content, None, Some(1200));
    // A ranged read is never virtualised: an unranged one of the same
    // output is (the input decides, as `SpillTarget::classify`).
    let text_unranged = read_tool(&content, Some(0), None);
    assert!(text_unranged.ends_with("\n... (700 more lines)"));
    let v = virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024).expect("virtualised");
    assert!(v.contains("[... file lines "));
    let view = read_view(&v, &req(None, None));
    let l = lines(&view);
    assert_eq!(l.spans.len(), 2);
    let (head, tail) = (&l.spans[0], &l.spans[1]);
    assert_eq!(head.first, 1);
    assert_eq!(l.gap, Some((head.last() + 1, tail.first - 1)));
    assert_eq!((tail.last(), l.total, l.stopped), (1200, Some(1200), false));
    honest(&view, &v, &content, "file form");
    // The same result, its input ranged: not recognized (a hook ran it).
    assert_eq!(read_view(&v, &req(None, Some(1200))), ReadView::Unrecognized);
}

#[test]
fn the_output_line_form_is_read_when_a_cut_falls_in_the_trailer() {
    let content = file(700, 30);
    let text = read_tool(&content, None, None);
    assert!(text.ends_with("\n... (200 more lines)"));
    // The tail inside the trailer's line: the output-line form.
    let v = virtualise(&text, 1024, 4096, 9).expect("virtualised");
    assert!(v.contains("[... lines "), "{}", &v[v.len() - 300..]);
    let view = read_view(&v, &req(None, None));
    let l = lines(&view);
    assert_eq!((l.spans.len(), l.spans[0].first, l.stopped), (1, 1, true));
    // Its trailer was cut: the rest isn't counted.
    assert_eq!(l.total, None);
    assert_eq!(l.gap, Some((l.spans[0].last() + 1, 500)));
    honest(&view, &v, &content, "output form, cut trailer");
    // The whole trailer kept: the file's total is known.
    let v = virtualise(&text, 1024, 4096, "... (200 more lines)".len()).expect("virtualised");
    let view = read_view(&v, &req(None, None));
    let l = lines(&view);
    assert_eq!((l.total, l.stopped), (Some(700), true));
    honest(&view, &v, &content, "output form, whole trailer");
}

#[test]
fn an_output_form_tail_must_be_the_end_of_its_trailer() {
    let content = file(700, 30);
    let text = read_tool(&content, None, None);
    let v = virtualise(&text, 1024, 4096, 9).expect("virtualised");
    let start = v.find(" omitted ...]\n").unwrap() + " omitted ...]\n".len();
    let end = start + v[start..].find('\n').unwrap();
    assert_eq!(&v[start..end], "re lines)");
    let with = |piece: &str| format!("{}{piece}{}", &v[..start], &v[end..]);
    for ok in [")", "s)", " more lines)", "0 more lines)", "200 more lines)", "(200 more lines)", " (200 more lines)", ". (200 more lines)"]
    {
        let view = read_view(&with(ok), &req(None, None));
        assert!(matches!(&view, ReadView::Lines(l) if l.stopped && l.total.is_none() && l.spans.len() == 1), "{ok:?}: {view:?}");
    }
    for bad in [
        "",
        "200 more lines",
        "200 more lines) ",
        "x more lines)",
        "(0200 more lines)",
        "X(200 more lines)",
        "(more lines)",
        "..(200 more lines)",
        "... (200 more lines)",
        "two\n",
    ] {
        assert_eq!(read_view(&with(bad), &req(None, None)), ReadView::Unrecognized, "{bad:?}");
    }
}

#[test]
fn a_more_lines_trailer_whose_context_is_cut() {
    let content = file(30, 10);
    let text = read_tool(&content, None, Some(20));
    assert!(text.ends_with("\n... (10 more lines)"));
    // Spill off: the legacy cut inside the trailer.
    for keep in text.len() - 18..text.len() {
        let cut = truncate_tool_result(&text, keep);
        let view = read_view(&cut, &req(None, Some(20)));
        let l = lines(&view);
        assert_eq!((l.shown(), l.stopped, l.cut, l.total), (20, true, true, None), "keep {keep}");
        honest(&view, &cut, &content, &format!("keep {keep}"));
    }
}

#[test]
fn spill_off_truncation_keeps_whole_lines_and_no_total() {
    let content = file(300, 40);
    let text = read_tool(&content, Some(10), Some(250));
    for keep in [1, 2, 3, 41, 42, 43, 44, 5000, 5001, 5039] {
        let cut = truncate_tool_result(&text, keep);
        let view = read_view(&cut, &req(Some(10), Some(250)));
        let l = lines(&view);
        assert!(l.cut && l.total.is_none() && !l.complete(), "keep {keep}");
        honest(&view, &cut, &content, &format!("keep {keep}"));
    }
    // A cut whose M isn't its prefix's length, or N not past it: no.
    let cut = truncate_tool_result(&text, 500);
    assert_eq!(read_view(&cut.replace("first 500", "first 499"), &req(Some(10), Some(250))), ReadView::Unrecognized);
    let n = text.len().to_string();
    assert_eq!(read_view(&cut.replace(&n, "500"), &req(Some(10), Some(250))), ReadView::Unrecognized);
}

#[test]
fn the_live_preview_cut_is_never_a_history_form() {
    let content = file(100, 40);
    let text = read_tool(&content, None, None);
    let live = bounded_preview(&text, 1000);
    assert!(live.contains("[preview truncated — "));
    // It never reaches the history; if a result says it, it isn't a read's.
    assert_eq!(read_view(&live, &req(None, None)), ReadView::Unrecognized);
    // The history's copy is the whole read.
    let view = read_view(&text, &req(None, None));
    assert!(lines(&view).complete());
}

#[test]
fn stubs_name_their_read_and_nothing_else() {
    let stub = format!("{}toolu_01A{}", UNCHANGED.0, UNCHANGED.1);
    assert_eq!(read_view(&stub, &req(None, None)), ReadView::Unchanged("toolu_01A".into()));
    assert_eq!(unchanged_target(&stub), Some("toolu_01A"));
    // Exactly the stub, or not one.
    for bad in [
        format!("{stub} "),
        format!("{}{}", UNCHANGED.0, UNCHANGED.1),
        format!("{}a)b{}", UNCHANGED.0, UNCHANGED.1),
        stub.replace("current", "kurrent"),
    ] {
        assert_eq!(unchanged_target(&bad), None, "{bad}");
        assert_eq!(read_view(&bad, &req(None, None)), ReadView::Unrecognized, "{bad}");
    }
    assert_eq!(read_view(DROPPED_STUB, &req(None, None)), ReadView::Dropped);
    assert_eq!(read_view(&format!("{DROPPED_STUB}\n"), &req(None, None)), ReadView::Unrecognized);
}

#[test]
fn a_hook_rewritten_result_is_recognized_only_if_its_framing_holds() {
    // Numbers that don't start at offset + 1, skip, repeat or overflow.
    let r = req(Some(10), None);
    for bad in [
        "1\tfake\n",
        "11\ta\n13\tb\n",
        "11\ta\n11\ta\n",
        "011\ta\n",
        "+11\ta\n",
        "11 a\n",
        "11\ta",
        "11\ta\n\n... (0 more lines)",
        "11\ta\n\n... (01 more lines)",
        "11\ta\n... (3 more lines)",
        "11\ta\n\n... (3 more lines)\n",
        "11\ta\nsome prose\n",
    ] {
        assert_eq!(read_view(bad, &r), ReadView::Unrecognized, "{bad:?}");
    }
    // An offset at the edge of u64: checked, never wrapped.
    let edge = ReadRequest { offset: u64::MAX, limit: None, ranged: false };
    assert_eq!(read_view("18446744073709551616\tx\n", &edge), ReadView::Unrecognized);
    assert_eq!(read_view("1\tx\n", &edge), ReadView::Unrecognized);
    // More lines than its limit, or a trailer before its limit is reached.
    assert_eq!(read_view("1\ta\n2\tb\n", &req(None, Some(1))), ReadView::Unrecognized);
    assert_eq!(read_view("1\ta\n\n... (4 more lines)", &req(None, Some(2))), ReadView::Unrecognized);
    // One that holds is recognized: parsing is not proof of the disk.
    let fake = "11\tlooks real\n12\tand consistent\n";
    let view = read_view(fake, &r);
    assert_eq!(shown(lines(&view), fake), vec![(11, "looks real"), (12, "and consistent")]);
}

/// `prefix` as the legacy cut leaves it, of a result `total` bytes long.
fn cut_of(prefix: &str, total: usize) -> String {
    format!("{prefix}{}{total}{}{}{}", TRUNCATED.0, TRUNCATED.1, prefix.len(), TRUNCATED.2)
}

#[test]
fn a_cut_piece_must_be_the_start_of_what_came_next() {
    let base = "1\ta\n2\tb\n";
    // After a limit's lines, the trailer's start, cut anywhere in it.
    let stopped = req(None, Some(2));
    for ok in ["\n", "\n.", "\n... (", "\n... (1", "\n... (12", "\n... (12 ", "\n... (12 more lin"] {
        let view = read_view(&cut_of(&format!("{base}{ok}"), 200), &stopped);
        assert!(matches!(&view, ReadView::Lines(l) if l.stopped && l.shown() == 2), "{ok:?}: {view:?}");
    }
    for bad in ["\n..X", "\n... (012", "\n... ( more", "\n... (12 more lines)", "\n... (12 more lXnes", "\n... (12x", "\n... (x"] {
        assert_eq!(read_view(&cut_of(&format!("{base}{bad}"), 200), &stopped), ReadView::Unrecognized, "{bad:?}");
    }
    // Otherwise the next line's start: its number, cut, or its number and tab.
    let open = req(None, None);
    for ok in ["", "3", "3\t", "3\tc"] {
        let view = read_view(&cut_of(&format!("{base}{ok}"), 200), &open);
        assert!(matches!(&view, ReadView::Lines(l) if !l.stopped && l.shown() == 2 && l.cut), "{ok:?}: {view:?}");
    }
    let wide = format!("{}9\tx", (1..=8).map(|i| format!("{i}\tx\n")).collect::<String>());
    assert!(matches!(read_view(&cut_of(&format!("{wide}\n1"), 900), &open), ReadView::Lines(l) if l.shown() == 9));
    for bad in ["4", "31", "x", "3x", "4\tc", "zz\n3"] {
        assert_eq!(read_view(&cut_of(&format!("{base}{bad}"), 200), &open), ReadView::Unrecognized, "{bad:?}");
    }
}

#[test]
fn marker_text_inside_a_numbered_line_is_the_files() {
    let content = [
        "[... file lines 2-3 omitted ...]",
        "",
        "... (3 more lines)",
        "[Output virtualised: 9 bytes; file lines 1-1 are omitted above. Read x with offset=0 limit=1 to see them.]",
        "\t[truncated — 9 total bytes, showing first 1]",
        "[File unchanged since your earlier read (x). That result is current; use it instead of re-reading. If it's no longer in your context, read the file again.]",
    ]
    .join("\n");
    let text = read_tool(&content, None, None);
    let view = read_view(&text, &req(None, None));
    let l = lines(&view);
    assert!(l.complete());
    assert_eq!(shown(l, &text).len(), 6);
    honest(&view, &text, &content, "markers inside");
    // The same lines virtualised: the real marker is the framing's.
    let big: String = (0..200).map(|i| format!("{}\n", content.lines().nth(i % 6).unwrap())).collect();
    let text = read_tool(&big, None, None);
    let v = virtualise(&text, 4096, 2048, 1024).expect("virtualised");
    let view = read_view(&v, &req(None, None));
    assert_eq!(lines(&view).spans.len(), 2);
    honest(&view, &v, &big, "markers inside, virtualised");
}

#[test]
fn an_empty_tail_or_a_note_inside_a_line_is_never_the_note() {
    // Both forms, their tail taken out: the CLI's tail is never empty.
    let content = file(1200, 30);
    let text = read_tool(&content, None, None);
    for v in [virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024), virtualise(&read_tool(&file(700, 30), None, None), 1024, 4096, 9)] {
        let v = v.expect("virtualised");
        let marker = v.find("\n[").unwrap() + 1;
        let end = marker + v[marker..].find('\n').unwrap() + 1;
        let note = v.rfind("\n\n").unwrap();
        assert!(matches!(read_view(&v, &req(None, None)), ReadView::Lines(_)));
        let empty = format!("{}{}", &v[..end], &v[note + 1..]);
        assert_eq!(read_view(&empty, &req(None, None)), ReadView::Unrecognized);
    }
    // The note's words inside a tail line: the file's, not the note.
    let rows: Vec<String> = (0..400).map(|i| if i > 360 { format!("{VIRTUALISED}{i}") } else { "x".repeat(30) }).collect();
    let content = rows.join("\n") + "\n";
    let text = read_tool(&content, None, None);
    let v = virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024).expect("virtualised");
    let tail = v.find(" omitted ...]\n").unwrap();
    assert!(v[tail..v.rfind("\n\n").unwrap()].contains(VIRTUALISED));
    let view = read_view(&v, &req(None, None));
    assert_eq!(lines(&view).spans.len(), 2);
    honest(&view, &v, &content, "the note's words in the tail");
}

#[test]
fn a_tail_piece_is_kept_exactly_where_the_cli_keeps_it() {
    // 600 lines, read unlimited: 500 shown and a trailer, 21 bytes after
    // line 500 (`\n` and `... (100 more lines)`, no `\n` of its own).
    let rows: Vec<String> = (1..=600).map(|i| format!("{i:0>30}")).collect();
    let content = rows.join("\n") + "\n";
    let text = read_tool(&content, None, None);
    assert!(text.ends_with("\n\n... (100 more lines)"));
    let after = "\n... (100 more lines)".len();
    // The tail starting at the blank line: no lines, the total from the trailer.
    let v = virtualise(&text, 1024, 4096, after).expect("virtualised");
    assert!(v.contains("[... file lines ") && v.contains("-500 omitted ...]\n\n... (100 more lines)\n"), "{}", &v[v.len() - 200..]);
    let view = read_view(&v, &req(None, None));
    let l = lines(&view);
    assert_eq!((l.spans.len(), l.total, l.stopped), (1, Some(600), true));
    honest(&view, &v, &content, "tail at the blank line");
    // A piece of line 500 as long as what follows it: the CLI keeps it.
    let v = virtualise(&text, 1024, 4096, 2 * after + 1).expect("virtualised");
    let piece = v.find(" omitted ...]\n").unwrap() + " omitted ...]\n".len();
    assert_eq!(v[piece..].find('\n'), Some(after), "a piece of {after} bytes");
    let view = read_view(&v, &req(None, None));
    let l = lines(&view);
    assert_eq!((l.spans.len(), l.total, l.stopped), (1, Some(600), true));
    honest(&view, &v, &content, "a piece as long as the rest");
    // One byte shorter, the CLI would have moved to the next line: not its shape.
    let short = format!("{}{}", &v[..piece], &v[piece + 1..]);
    assert_eq!(read_view(&short, &req(None, None)), ReadView::Unrecognized);
    // The same without a trailer: the last line, 7 bytes, after the piece.
    let content = rows[..499].join("\n") + "\nshort\n";
    let text = read_tool(&content, None, None);
    let v = virtualise(&text, 1024, 4096, 2 * "500\tshort\n".len() + 1).expect("virtualised");
    let view = read_view(&v, &req(None, None));
    assert_eq!(lines(&view).total, Some(500));
    honest(&view, &v, &content, "a piece, no trailer");
    let piece = v.find(" omitted ...]\n").unwrap() + " omitted ...]\n".len();
    let short = format!("{}{}", &v[..piece], &v[piece + 1..]);
    assert_eq!(read_view(&short, &req(None, None)), ReadView::Unrecognized);
}

#[test]
fn an_output_line_note_must_say_its_markers_lines() {
    let v = virtualise(&read_tool(&file(700, 30), None, None), 1024, 4096, 9).expect("virtualised");
    assert!(matches!(read_view(&v, &req(None, None)), ReadView::Lines(_)));
    let at = v.rfind(LINE_NOTE[1]).unwrap() + LINE_NOTE[1].len();
    let (a, b) = v[at..at + v[at..].find(' ').unwrap()].split_once('-').unwrap();
    let b1 = b.parse::<u64>().unwrap() + 1;
    let wrong = format!("{}{a}-{b1}{}", &v[..at], &v[at + a.len() + 1 + b.len()..]);
    assert_eq!(read_view(&wrong, &req(None, None)), ReadView::Unrecognized);
}

/// `v` with its marker's and note's numbers `from` (`A-B`) made `to`, the
/// file-line note's offset and limit with them, as the CLI would write them.
fn renumber(v: &str, from: (u64, u64), to: (u64, u64)) -> String {
    let (a, b) = from;
    let (x, y) = to;
    let out = v
        .replace(&format!("lines {a}-{b} "), &format!("lines {x}-{y} "))
        .replace(&format!("offset={} limit={}", a - 1, b - a + 1), &format!("offset={} limit={}", x - 1, y - x + 1));
    assert_eq!(out.matches(&format!("lines {x}-{y} ")).count(), 2, "{x}-{y}");
    out
}

/// A virtualised result's marker numbers.
fn marker_of(v: &str) -> (u64, u64) {
    let at = v.find("lines ").unwrap() + "lines ".len();
    let (a, b) = v[at..at + v[at..].find(' ').unwrap()].split_once('-').unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}

#[test]
fn a_head_that_disagrees_with_its_marker_is_not_recognized() {
    let r = req(None, None);
    // The file-line form, the head cut at a line: its marker moved on.
    let text = read_tool(&file(1200, 30), None, Some(1200));
    let v = virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024).expect("virtualised");
    let (a, b) = marker_of(&v);
    assert!(matches!(read_view(&v, &r), ReadView::Lines(_)));
    assert_eq!(read_view(&renumber(&v, (a, b), (a + 3, b)), &r), ReadView::Unrecognized);
    // A whole head, then a piece of the next line's number: the CLI moves
    // such a cut back to the line's start, so it never writes it.
    let marker = v.find("[... file lines").unwrap();
    let next = a.to_string();
    let forged = format!("{}{}\n{}", &v[..marker], &next[..1], &v[marker..]);
    assert_eq!(read_view(&forged, &r), ReadView::Unrecognized);
    // An offset read whose marker starts at the offset: no line 0 to keep.
    let r3 = req(Some(3), None);
    let text = read_tool(&file(1200, 30), Some(3), None);
    let v = virtualise(&text, 0, 0, 2 * 1024).expect("virtualised");
    let (a, b) = marker_of(&v);
    assert_eq!(a, 4);
    assert!(matches!(read_view(&v, &r3), ReadView::Lines(_)));
    assert_eq!(read_view(&renumber(&v, (a, b), (3, b)), &r3), ReadView::Unrecognized);
    // The output-line form, its head at the blank line.
    let text = read_tool(&file(700, 30), None, None);
    let blank = text.rfind("\n\n").unwrap() + 2;
    let v = virtualise(&text, 0, blank, 9).expect("virtualised");
    assert!(v.contains("[... lines "), "{v}");
    let view = read_view(&v, &r);
    assert_eq!(lines(&view).spans[0].count, 500);
    // Only the trailer's line is omitted (`502-502`): the marker says one
    // more line, the head has none more.
    let (a, b) = marker_of(&v);
    assert_eq!((a, b), (502, 502));
    assert_eq!(read_view(&renumber(&v, (a, b), (a - 1, b)), &r), ReadView::Unrecognized);
    // A head of one byte, a piece of line 1's number: it shows no line.
    // Not a number, or nothing before the marker: not the CLI's.
    let text = read_tool(&file(1200, 30), None, Some(1200));
    let v = virtualise(&text, 0, 1, 2 * 1024).expect("virtualised");
    let marker = v.find("[... file lines").unwrap();
    assert_eq!(&v[..marker], "1\n");
    assert!(matches!(read_view(&v, &r), ReadView::Lines(l) if l.spans.len() == 1 && l.spans[0].first > 1));
    for forged in ["x\n", "\n"] {
        assert_eq!(read_view(&format!("{forged}{}", &v[marker..]), &r), ReadView::Unrecognized, "{forged:?}");
    }
}

#[test]
fn a_gap_that_runs_backwards_or_from_zero_is_no_gap() {
    let content = file(1200, 30);
    let text = read_tool(&content, None, Some(1200));
    let v = virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024).expect("virtualised");
    let at = v.find(FILE_GAP.0).unwrap() + FILE_GAP.0.len();
    let (a, b) = v[at..at + v[at..].find(FILE_GAP.1).unwrap()].split_once('-').unwrap();
    let (a, b) = (a.to_string(), b.to_string());
    assert!(matches!(read_view(&v, &req(None, None)), ReadView::Lines(_)));
    // Marker and note agree, as the CLI would write them: only the range is wrong.
    for (x, y) in [(b.as_str(), a.as_str()), ("0", b.as_str())] {
        let bad = v.replace(&format!("lines {a}-{b}"), &format!("lines {x}-{y}"));
        assert_eq!(bad.matches(&format!("lines {x}-{y}")).count(), 2, "{x}-{y}");
        assert_eq!(read_view(&bad, &req(None, None)), ReadView::Unrecognized, "{x}-{y}");
    }
}

#[test]
fn a_note_that_disagrees_with_its_marker_is_not_recognized() {
    let content = file(1200, 30);
    let text = read_tool(&content, None, Some(1200));
    let v = virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024).expect("virtualised");
    let at = v.find("[... file lines ").unwrap();
    let end = at + v[at..].find(" omitted").unwrap();
    let range = v[at + "[... file lines ".len()..end].to_string();
    let (a, b) = range.split_once('-').unwrap();
    let (a, b): (u64, u64) = (a.parse().unwrap(), b.parse().unwrap());
    for bad in [
        v.replacen(&format!("lines {a}-{b} are"), &format!("lines {a}-{} are", b + 1), 1),
        v.replacen(&format!("offset={}", a - 1), &format!("offset={a}"), 1),
        v.replacen(&format!("limit={}", b - a + 1), &format!("limit={}", b - a), 1),
        v.replacen(&format!("[... file lines {a}-{b}"), &format!("[... file lines {}-{b}", a + 1), 1),
        v.replacen(&format!("[... file lines {a}-{b}"), &format!("[... file lines {b}-{a}"), 1),
        v.replacen(" bytes; file", " bytes;  file", 1),
        v.replacen("\n\n[Output virtualised", "\n[Output virtualised", 1),
    ] {
        assert_ne!(bad, v);
        assert_eq!(read_view(&bad, &req(None, None)), ReadView::Unrecognized, "{}", &bad[bad.len() - 200..]);
    }
    // Its note's N no more than what it shows: nothing was left out.
    let n = text.len().to_string();
    assert_eq!(read_view(&v.replacen(&n, "10", 1), &req(None, None)), ReadView::Unrecognized);
    // A path that holds the note's own words is still a path.
    let cut = Cut::new(&text, 4 * 1024, 2 * 1024).unwrap();
    let odd = read_preview(&text, &cut, "/w/x with offset=1 limit=1 to see them.] with offset=2");
    let view = read_view(&odd, &req(None, None));
    honest(&view, &odd, &content, "odd path");
    assert_eq!(lines(&view).spans.len(), 2);
}

#[test]
fn an_excerpt_keeps_whole_lines_and_a_gap_only_between_what_it_kept() {
    let content = file(1200, 30);
    let text = read_tool(&content, None, Some(1200));
    let v = virtualise(&text, 12 * 1024, 4 * 1024, 2 * 1024).expect("virtualised");
    let ReadView::Lines(whole) = read_view(&v, &req(None, None)) else { panic!() };
    let (head, tail) = (whole.spans[0].clone(), whole.spans[1].clone());
    // Past the tail's lines (in the note): both spans, the gap between.
    let mut l = whole.clone();
    l.clip(&v, tail.bytes.end + 5);
    assert_eq!((l.spans.len(), l.gap, l.total, l.cut), (2, whole.gap, None, true));
    // Inside the tail: its whole lines kept, the gap still between.
    let mut l = whole.clone();
    l.clip(&v, tail.bytes.start + 40);
    assert_eq!((l.spans.len(), l.spans[1].count, l.gap), (2, 1, whole.gap));
    honest(&ReadView::Lines(l), &v, &content, "inside the tail");
    // Inside the head: one span, no gap shown past it.
    let mut l = whole.clone();
    l.clip(&v, head.bytes.start + 100);
    assert_eq!((l.spans.len(), l.spans[0].first, l.gap), (1, 1, None));
    assert_eq!(l.spans[0].bytes.end, v[..100].rfind('\n').unwrap() + 1);
    honest(&ReadView::Lines(l), &v, &content, "inside the head");
    // Before the first line ends: nothing.
    let mut l = whole;
    l.clip(&v, 3);
    assert_eq!((l.spans.len(), l.gap), (0, None));
}

// ── the sweep: the CLI's output, every budget ─────────────────────────

/// Every shape a read takes in the history, over files with short, long,
/// blank and multi-byte lines, ranges, budgets and cuts: recognized, and
/// never an invented line. Budgets are sampled (`step_by`), plus the edges
/// a step skips; not every possible cut.
#[test]
fn every_shape_the_cli_makes_is_recognized_and_honest() {
    let files = [
        file(40, 6),
        file(600, 12),
        (1..=120).map(|i| format!("{}\n", "ß".repeat(i % 37))).collect::<String>(),
        (1..=90).map(|i| if i % 5 == 0 { "\n".to_string() } else { format!("{i}\tx\n") }).collect::<String>(),
        format!("{}\nshort\n{}", "w".repeat(3000), "z".repeat(2500)),
        // Short lines, then long ones: a head cut inside a long line stays there.
        format!("a\nb\n{}\n{}\n", "x".repeat(4000), "y".repeat(3000)),
    ];
    let mut cases = 0usize;
    for content in &files {
        for (offset, limit) in [(None, None), (Some(3), None), (Some(0), Some(25)), (Some(7), Some(1000)), (None, Some(0))] {
            let text = read_tool(content, offset, limit);
            let sent = numbered_lines(&text);
            let r = req(offset, limit);
            let whole = read_view(&text, &r);
            assert!(!matches!(whole, ReadView::Unrecognized), "whole: {offset:?} {limit:?}");
            honest(&whole, &text, content, "whole");
            if !sent.is_empty() {
                shows_exactly(&whole, &text, sent.iter().map(|l| l.0), "whole");
            }
            cases += 1;
            let step = (text.len() / 97).max(1);
            for keep in (0..text.len()).step_by(step) {
                let cut = truncate_tool_result(&text, keep);
                let view = read_view(&cut, &r);
                assert!(!matches!(view, ReadView::Unrecognized), "cut {keep}: {cut:?}");
                honest(&view, &cut, content, &format!("cut {keep}"));
                // Always lines (the cut keeps the note, so it is never
                // empty): exactness is never skipped.
                let kept = truncate_str(&text, keep).len();
                shows_exactly(&view, &cut, sent.iter().filter(|l| l.1.end <= kept).map(|l| l.0), &format!("cut {keep}"));
                cases += 1;
            }
            if r.ranged {
                continue;
            }
            // Every step, and the edges a step skips: a head in line 1's
            // number, a head or tail in the blank line and the trailer.
            let heads = (0..text.len()).step_by(step * 2).chain(1..4).chain(text.len().saturating_sub(24)..text.len());
            for head in heads {
                for tail in (1..text.len().saturating_sub(head)).step_by(step * 2).chain(2..26) {
                    let Some(v) = virtualise(&text, 0, head, tail) else { continue };
                    let view = read_view(&v, &r);
                    assert!(!matches!(view, ReadView::Unrecognized), "head {head} tail {tail}:\n{v}");
                    honest(&view, &v, content, &format!("head {head} tail {tail}"));
                    let c = Cut::new(&text, head, tail).unwrap();
                    // One whole line from the tail's start, nothing numbered
                    // after it, at least as long as what follows it: the CLI
                    // could as well have kept it as a piece of the line
                    // before, so no reading shows it.
                    let in_tail: Vec<_> = sent.iter().filter(|l| l.1.start >= c.tail_start).collect();
                    let ambiguous = matches!(in_tail.as_slice(), [l] if l.1.start == c.tail_start && l.1.len() > text.len() - l.1.end);
                    let whole = sent.iter().filter(|l| l.1.end <= c.head_end || (l.1.start >= c.tail_start && !ambiguous));
                    shows_exactly(&view, &v, whole.map(|l| l.0), &format!("head {head} tail {tail}:\n{v}"));
                    cases += 1;
                }
            }
        }
    }
    eprintln!(
        "SWEEP {cases} CLI-shaped results (sampled budgets and targeted edges): all recognized, every whole line sent shown, no other"
    );
    assert!(cases > 10_000, "{cases}");
}

// ── malformed framing: rejected, never a panic ────────────────────────

/// Characters wider than a byte (two, three, four; a combining mark; the
/// replacement character) and ones that look like digits but aren't ASCII.
const WIDE: [&str; 8] = ["é", "ß", "中", "😀", "\u{301}", "\u{FFFD}", "１", "٣"];

/// The output-line form whose trailer's own line is cut (`b == t`): its
/// tail is `tail`, a piece of that line.
fn output_form(tail: &str) -> String {
    format!(
        "1\tx\n{}2-4{}\n{tail}\n\n{VIRTUALISED}999{}4{}2-4{}/w/a{}",
        LINE_GAP.0, LINE_GAP.1, LINE_NOTE[0], LINE_NOTE[1], LINE_NOTE[2], LINE_NOTE[3]
    )
}

/// `s` with `w` at each of its character boundaries.
fn with_each_place<'a>(s: &'a str, w: &'a str) -> impl Iterator<Item = String> + 'a {
    s.char_indices().map(|(i, _)| i).chain([s.len()]).map(move |i| format!("{}{w}{}", &s[..i], &s[i..]))
}

/// Shady's R175-01: a trailer piece's digits are found by character, its
/// split must be too. Not the CLI's output (it writes ASCII framing), but a
/// hook may rewrite a result into anything.
#[test]
fn a_wide_character_in_a_trailer_piece_is_not_recognized_nor_a_panic() {
    let text = concat!(
        "1\tx\n",
        "[... lines 2-4 omitted ...]\n",
        "é more lines)\n\n",
        "[Output virtualised: 999 bytes, 4 lines; lines 2-4 of this output ",
        "are omitted above. Read /w/a with offset/limit to see the rest.]",
    );
    assert_eq!(text, output_form("é more lines)"));
    assert_eq!(read_view(text, &ReadRequest::default()), ReadView::Unrecognized);
    // The form itself is read: a real piece of the trailer's end.
    assert!(matches!(read_view(&output_form("2 more lines)"), &ReadRequest::default()), ReadView::Lines(_)));
    let line = &MORE_LINES.0[1..];
    let trailer = format!("{line}12{}", MORE_LINES.1);
    let mut cases = 0;
    for w in WIDE {
        // A wide character anywhere in any end of the trailer's line (the
        // output form's tail), or in any start of it (the legacy cut).
        for (i, _) in trailer.char_indices() {
            for tail in with_each_place(&trailer[i..], w) {
                assert_eq!(read_view(&output_form(&tail), &ReadRequest::default()), ReadView::Unrecognized, "{tail:?}");
                cases += 1;
            }
            for piece in with_each_place(&trailer[..i + 1], w) {
                let cut = cut_of(&format!("1\tx\n\n{piece}"), 4000);
                assert_eq!(read_view(&cut, &ReadRequest::default()), ReadView::Unrecognized, "{cut:?}");
                cases += 1;
            }
        }
        // In a piece of a line's number: the next line's (a cut), line 1's
        // (a virtualised head).
        for piece in with_each_place("12", w) {
            let cut = cut_of(&format!("1\tx\n2\ty\n3\tz\n4\tw\n5\tv\n6\tu\n7\tt\n8\ts\n9\tr\n10\tq\n11\tp\n{piece}"), 4000);
            assert_eq!(read_view(&cut, &ReadRequest::default()), ReadView::Unrecognized, "{cut:?}");
            cases += 1;
        }
    }
    eprintln!("WIDE {cases} framings with a wide character: none recognized, none a panic");
}

/// splitmix64: the same inputs on every run and every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    /// A character boundary of `s`, any.
    fn boundary(&mut self, s: &str) -> usize {
        let at = self.below(s.len() + 1);
        (0..=at).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0)
    }
}

/// What a mutation splices in: the framing's own words and numbers, wide
/// characters, line ends, and (elsewhere) arbitrary bytes.
fn pieces() -> Vec<String> {
    let mut p: Vec<String> = [
        "\n",
        "\n\n",
        "\t",
        "\r",
        "\0",
        "[",
        "]",
        "-",
        " ",
        "0",
        "1",
        "2",
        "4",
        "9",
        "12",
        "01",
        "4294967296",
        "18446744073709551615",
        "18446744073709551616",
        MORE_LINES.0,
        MORE_LINES.1,
        FILE_GAP.0,
        FILE_GAP.1,
        LINE_GAP.0,
        LINE_GAP.1,
        VIRTUALISED,
        TRUNCATED.0,
        TRUNCATED.1,
        TRUNCATED.2,
        PREVIEW_TRUNCATED.0,
        PREVIEW_TRUNCATED.1,
        PREVIEW_TRUNCATED.2,
        UNCHANGED.0,
        UNCHANGED.1,
        DROPPED_STUB,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    p.extend(FILE_NOTE.iter().chain(LINE_NOTE.iter()).map(|s| s.to_string()));
    p.extend(WIDE.iter().map(|s| s.to_string()));
    p.push(format!("{}\n", &MORE_LINES.0[1..]));
    p
}

/// `s`, changed one to three times at random character boundaries.
fn mutate(rng: &mut Rng, s: &str, pieces: &[String]) -> String {
    let mut s = s.to_string();
    for _ in 0..1 + rng.below(3) {
        let i = rng.boundary(&s);
        let j = rng.boundary(&s);
        let (a, b) = (i.min(j), i.max(j));
        match rng.below(7) {
            0 => s.insert_str(i, &pieces[rng.below(pieces.len())]),
            1 => s.replace_range(a..b, ""),
            2 => s.replace_range(a..b, &pieces[rng.below(pieces.len())]),
            3 => s.truncate(i),
            4 => s = s[i..].to_string(),
            5 => {
                let dup = s[a..b].to_string();
                let k = rng.boundary(&s);
                s.insert_str(k, &dup);
            }
            _ => {
                let bytes: Vec<u8> = (0..1 + rng.below(12)).map(|_| rng.next() as u8).collect();
                s.insert_str(i, &String::from_utf8_lossy(&bytes));
            }
        }
    }
    s
}

/// Whatever `text` is, what the parser shows is lines of it, each with
/// the number it is shown with, in order, never in its gap.
fn well_formed(view: &ReadView, text: &str, why: &dyn Fn() -> String) {
    let ReadView::Lines(l) = view else { return };
    let mut before: Option<(usize, u64)> = None;
    for s in &l.spans {
        let body = text.get(s.bytes.clone()).unwrap_or_else(|| panic!("{}: span {s:?} not in the text", why()));
        assert!(s.count > 0 && body.ends_with('\n'), "{}: span {s:?}", why());
        assert!(s.bytes.start == 0 || text.as_bytes()[s.bytes.start - 1] == b'\n', "{}: span {s:?} starts mid-line", why());
        assert_eq!(body.matches('\n').count() as u64, s.count, "{}: span {s:?}'s count", why());
        for (line, n) in body.split_terminator('\n').zip(s.first..) {
            assert!(line.starts_with(&format!("{n}\t")), "{}: line {n} is {line:?}", why());
        }
        let last = s.first.checked_add(s.count - 1).unwrap_or_else(|| panic!("{}: span {s:?} past u64", why()));
        if let Some((end, prev)) = before {
            assert!(end <= s.bytes.start && prev < s.first, "{}: span {s:?} out of order", why());
        }
        before = Some((s.bytes.end, last));
    }
    if let Some((a, b)) = l.gap {
        assert!(1 <= a && a <= b, "{}: gap {a}-{b}", why());
        for (n, _) in l.lines(text) {
            assert!(n < a || n > b, "{}: line {n} in the gap {a}-{b}", why());
        }
    }
    if let (Some(t), Some((_, last))) = (l.total, before) {
        assert!(t >= last, "{}: total {t} before line {last}", why());
    }
    if l.complete() {
        assert_eq!(Some(l.shown()), l.total, "{}: complete", why());
    }
}

/// The parser on anything, at any character boundary: it answers (most
/// often `Unrecognized`), it never panics, and whatever it shows is lines
/// of the text numbered as shown. Seeded with what the CLI makes, then
/// changed: framing pieces and wide characters spliced in, ranges cut,
/// repeated or replaced, arbitrary bytes (lossily decoded). Every boundary
/// of the small seeds exhaustively, the rest at random (fixed seed).
#[test]
fn any_text_at_any_boundary_is_answered_never_a_panic() {
    let contents = [
        "a\n".to_string(),
        "é\nß\n\n中😀\n".to_string(),
        (1..=30).map(|i| format!("{}\n", "ß".repeat(i % 7))).collect::<String>(),
        (1..=12).map(|i| format!("{i}\t{}\n", "中".repeat(i % 4))).collect::<String>(),
        format!("{}\n{}\n", "é".repeat(90), "😀".repeat(40)),
    ];
    let mut seeds: Vec<String> = vec![
        output_form("é more lines)"),
        output_form("2 more lines)"),
        cut_of("1\tx\n\n... (1", 4000),
        format!("{}c1){}", UNCHANGED.0, UNCHANGED.1),
        DROPPED_STUB.to_string(),
    ];
    for content in &contents {
        for (offset, limit) in [(None, None), (Some(2), None), (Some(0), Some(5))] {
            let text = read_tool(content, offset, limit);
            for keep in (0..text.len()).step_by((text.len() / 5).max(1)) {
                seeds.push(truncate_tool_result(&text, keep));
            }
            for (head, tail) in [(1, 2), (3, 7), (8, 8), (text.len() / 2, 9), (2, text.len() / 3)] {
                seeds.extend(virtualise(&text, 0, head, tail));
            }
            seeds.push(text);
        }
    }
    let reqs = [
        ReadRequest::default(),
        req(Some(2), None),
        req(Some(0), Some(5)),
        req(None, Some(0)),
        ReadRequest { offset: u64::MAX, limit: None, ranged: false },
        ReadRequest { offset: u64::MAX - 1, limit: Some(u64::MAX), ranged: true },
    ];
    let pieces = pieces();
    let mut rng = Rng(0x175_0001);
    let mut cases = 0usize;
    let mut lines = 0usize;
    let mut check = |text: &str, r: &ReadRequest, rng: &mut Rng| {
        let view = read_view(text, r);
        well_formed(&view, text, &|| format!("{r:?} {text:?}"));
        if let ReadView::Lines(l) = &view {
            lines += 1;
            // The desk's excerpt keeps a start of the text: whatever stays
            // is still its lines.
            let at = rng.boundary(text);
            let mut kept = l.clone();
            kept.clip(text, at);
            well_formed(&ReadView::Lines(kept), &text[..at], &|| format!("clip {at} {r:?} {text:?}"));
        }
        cases += 1;
    };
    // Exhaustive on the small seeds: every boundary, every wide character
    // and line end there; every start and end.
    for seed in seeds.iter().filter(|s| s.len() <= 400) {
        let ends: Vec<usize> = seed.char_indices().map(|(i, _)| i).chain([seed.len()]).collect();
        for &i in &ends {
            for w in WIDE.iter().chain(&["\n", "\t", "0", "9"]) {
                check(&format!("{}{w}{}", &seed[..i], &seed[i..]), &ReadRequest::default(), &mut rng);
            }
            check(&seed[..i], &reqs[i % reqs.len()], &mut rng);
            check(&seed[i..], &reqs[i % reqs.len()], &mut rng);
        }
    }
    // At random: any seed, changed, under any request; and bytes alone.
    for k in 0..40_000 {
        let seed = &seeds[rng.below(seeds.len())];
        let text = if k % 10 == 9 {
            let bytes: Vec<u8> = (0..rng.below(300))
                .map(|_| {
                    *[b'\n', b'\t', b'[', b']', b'1', b'2', b' ', b'.', b'(', b')', 0xC3, 0xA9, 0xE4, 0xF0, 0x80, 0xFF]
                        .get(rng.below(20))
                        .unwrap_or(&(rng.next() as u8))
                })
                .collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            mutate(&mut rng, seed, &pieces)
        };
        let r = reqs[rng.below(reqs.len())];
        check(&text, &r, &mut rng);
    }
    eprintln!(
        "FUZZ {cases} texts ({} seeds, every boundary of the small ones, then random changes): none a panic; {lines} showed lines, each numbered as shown",
        seeds.len()
    );
    assert!(cases > 100_000 && lines > 1_000, "{cases} {lines}");
}
