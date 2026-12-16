//! A file's Changes' bodies ([`super`], DESIGN §7.6): an edit's strings, a
//! multi_edit's ops for the path as written, a write's lines and its diff
//! from the version before it, a shell command; within their rows' cap,
//! their diffs bounded, stopped when asked.

use std::time::{Duration, Instant};

use super::*;

fn later() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

fn made(m: Made<'_>) -> Vec<(Mark, String)> {
    body(m, later(), &|| false).expect("not stopped").rows.into_iter().map(|r| (r.mark, r.text.into())).collect()
}

fn r(mark: Mark, t: &str) -> (Mark, String) {
    (mark, t.to_string())
}

use Mark::{Added, Gone, Note, Same};

/// An edit: what it replaced and what with, lines alike around the change
/// as context (three at most, `⋯` past them).
#[test]
fn an_edits_body_is_its_strings_changes() {
    let old = "fn a() {\n    let x = 1;\n    let y = 2;\n    x + y\n}";
    let new = "fn a() {\n    let x = 1;\n    let y = 3;\n    x + y\n}";
    assert_eq!(
        made(Made::Edit { old, new }),
        [
            r(Same, "fn a() {"),
            r(Same, "    let x = 1;"),
            r(Gone, "    let y = 2;"),
            r(Added, "    let y = 3;"),
            r(Same, "    x + y"),
            r(Same, "}")
        ]
    );
    // Far apart: each with its context, skipped lines said.
    let old: String = (0..20).map(|i| format!("l{i}\n")).collect();
    let new = old.replace("l2\n", "two\n").replace("l15\n", "fifteen\n");
    let rows = made(Made::Edit { old: &old, new: &new });
    let marks: Vec<Mark> = rows.iter().map(|x| x.0).collect();
    assert_eq!(rows[..4], [r(Same, "l0"), r(Same, "l1"), r(Gone, "l2"), r(Added, "two")]);
    assert_eq!(rows[7], r(Note, "⋯"));
    assert_eq!(rows[8..11], [r(Same, "l12"), r(Same, "l13"), r(Same, "l14")]);
    assert_eq!(marks.last(), Some(&Note), "lines after the last context: skipped");
    // An edit of a fragment: its missing final newline is no news.
    assert!(!made(Made::Edit { old: "a", new: "b" }).iter().any(|x| x.1 == NO_NEWLINE));
    // An insertion: no old side.
    assert_eq!(made(Made::Edit { old: "", new: "x\ny" }), [r(Added, "x"), r(Added, "y")]);
}

/// A multi_edit: only its ops naming this file (however spelled), each as
/// written: a pattern stays a pattern; an insertion says where.
#[test]
fn a_multi_edits_body_is_its_ops_for_the_path_as_written() {
    let ops = serde_json::json!([
        {"path": "src/a.rs", "op": "replace", "anchor": "let x = 1;", "text": "let x = 2;"},
        {"path": "src/b.rs", "op": "replace", "anchor": "other", "text": "file"},
        {"path": "/w/src/a.rs", "op": "replace", "anchor_mode": "line_regex", "anchor": "^use .*$", "text": "use std::io;"},
        {"path": "./src/a.rs", "op": "insert_after", "anchor": "fn main() {", "text": "    init();"},
        {"path": "src/a.rs", "op": "append_jsonl", "text": "{\"k\": 1}"},
    ])
    .to_string();
    let key = PathKey::new("/w", "src/a.rs");
    let rows = made(Made::Ops { json: &ops, cwd: "/w", key: &key });
    assert_eq!(
        rows,
        [
            r(Note, "1. replace"),
            r(Gone, "let x = 1;"),
            r(Added, "let x = 2;"),
            r(Note, "2. replace, line_regex: ^use .*$"),
            r(Added, "use std::io;"),
            r(Note, "3. insert_after, exact: fn main() {"),
            r(Added, "    init();"),
            r(Note, "4. append_jsonl"),
            r(Added, "{…}"),
        ]
    );
    let none = PathKey::new("/w", "src/c.rs");
    assert_eq!(made(Made::Ops { json: &ops, cwd: "/w", key: &none }), [r(Note, "no op of it names this file as spelled here")]);
    // One op names it: not numbered.
    let b = PathKey::new("/w", "src/b.rs");
    assert_eq!(made(Made::Ops { json: &ops, cwd: "/w", key: &b }), [r(Note, "replace"), r(Gone, "other"), r(Added, "file")]);
    // Not ops at all: nothing invented.
    assert_eq!(made(Made::Ops { json: "{", cwd: "/w", key: &key }), [r(Note, "no op of it names this file as spelled here")]);
}

/// A write: `wrote N lines`; with the version it followed, its diff from
/// it (a read's lines compared by their text), a missing final newline
/// said; an excerpt isn't compared.
#[test]
fn a_writes_body_is_its_lines_and_its_diff_from_the_version_before() {
    assert_eq!(made(Made::Write { content: "a\nb\n", len: 4, prev: None }), [r(Note, "wrote 2 lines")]);
    assert_eq!(made(Made::Write { content: "a", len: 1, prev: None }), [r(Note, "wrote 1 line")]);
    let prev = Side::whole("a\nb\nc\n");
    assert_eq!(
        made(Made::Write { content: "a\nB\nc\n", len: 6, prev: Some(prev) }),
        [r(Note, "wrote 3 lines"), r(Same, "a"), r(Gone, "b"), r(Added, "B"), r(Same, "c")]
    );
    // Its final newline gone: the last line changed, and said.
    assert_eq!(
        made(Made::Write { content: "a\nb\nc", len: 5, prev: Some(prev) }),
        [r(Note, "wrote 3 lines"), r(Same, "a"), r(Same, "b"), r(Gone, "c"), r(Added, "c"), r(Note, NO_NEWLINE)]
    );
    // After a read: its lines by their text.
    let read = Side::numbered("     1\ta\n     2\tb\n     3\tc");
    assert_eq!(made(Made::Write { content: "a\nb\nc\n", len: 6, prev: Some(read) }), [r(Note, "wrote 3 lines"), r(Note, SAME_LINES)]);
    // An excerpt (its first bytes kept): not compared.
    assert_eq!(made(Made::Write { content: "a\n", len: 10 << 20, prev: Some(prev) }), [r(Note, "wrote 1 line (the first 2 B kept)")]);
}

/// A shell command: its lines, then that its effect isn't on the wire.
#[test]
fn a_shell_calls_body_is_its_command_and_says_its_effect_isnt_on_the_wire() {
    assert_eq!(
        made(Made::Shell { command: "sed -i 's/a/b/' src/a.rs", len: 24 }),
        [r(Same, "sed -i 's/a/b/' src/a.rs"), r(Note, SHELL_EFFECT)]
    );
    assert_eq!(
        made(Made::Shell { command: "rm a\n", len: 9 << 20 }),
        [r(Same, "rm a"), r(Note, "… (the first 5 B of 9 MiB kept)"), r(Note, SHELL_EFFECT)]
    );
    let long: String = (0..1000).map(|i| format!("echo {i} >> a\n")).collect();
    let rows = made(Made::Shell { command: &long, len: long.len() });
    assert_eq!(rows.len(), BODY_ROWS_MAX - 2);
    assert_eq!(rows[rows.len() - 2], r(Note, &format!("… {} more lines", 1000 - (BODY_ROWS_MAX - 4))));
    assert_eq!(rows.last(), Some(&r(Note, SHELL_EFFECT)));
}

/// A body has at most [`BODY_ROWS_MAX`] rows, its last saying exactly how
/// many lines are past it; a line is cut at [`LINE_DRAW_MAX`] characters.
#[test]
fn a_body_stops_at_its_cap_and_says_how_many_more() {
    let new: String = (0..1000).map(|i| format!("n{i}\n")).collect();
    let rows = made(Made::Edit { old: "", new: &new });
    assert_eq!(rows.len(), BODY_ROWS_MAX);
    assert_eq!(rows.last().unwrap(), &r(Note, &format!("… {} more lines", 1000 - (BODY_ROWS_MAX - 1))));
    assert!(rows[..BODY_ROWS_MAX - 1].iter().all(|x| x.0 == Added));
    let wide = "é".repeat(LINE_DRAW_MAX + 10);
    let rows = made(Made::Edit { old: "", new: &wide });
    assert_eq!(rows[0].1.chars().count(), LINE_DRAW_MAX);
    // What it holds is what it says.
    let b = body(Made::Edit { old: "", new: &new }, later(), &|| false).unwrap();
    assert!(b.bytes() >= b.rows.iter().map(|x| x.text.len()).sum::<usize>() + b.rows.len() * std::mem::size_of::<BodyRow>());
}

/// Past its deadline, one block, said; asked to stop, nothing.
#[test]
fn a_bodys_diff_is_bounded_and_stops() {
    let past = Instant::now().checked_sub(Duration::from_millis(1)).unwrap_or_else(Instant::now);
    let b = body(Made::Edit { old: "a\nb\nc\n", new: "a\nB\nC\n" }, past, &|| false).unwrap();
    assert_eq!(b.rows[0], BodyRow { mark: Note, text: "lines 2–3 replaced".into(), cut: 0 });
    assert!(body(Made::Edit { old: "a\nb\n", new: "a\nc\n" }, later(), &|| true).is_none());
}

/// What a body holds and reserves, exactly: its rows (their slots, their
/// text); its estimate room for its rows at the cap (a note's words and an
/// allocation each) and its text up to what the cap can draw; its work, its
/// diff's, the ops parsed and the rows it builds. The estimate covers a
/// full body and is no more than a few times it.
#[test]
fn a_bodys_bytes_estimate_and_scratch_are_exact() {
    let b = body(Made::Edit { old: "a\nb\n", new: "a\nc\n" }, later(), &|| false).unwrap();
    let text: usize = b.rows.iter().map(|x| x.text.len()).sum();
    assert_eq!(b.bytes(), std::mem::size_of::<Body>() + b.rows.capacity() * std::mem::size_of::<BodyRow>() + text);
    let slot = std::mem::size_of::<BodyRow>() + 64;
    assert_eq!(estimate(0), std::mem::size_of::<Body>() + BODY_ROWS_MAX * slot);
    assert_eq!(estimate(1000) - estimate(0), 1000);
    let most = BODY_ROWS_MAX * LINE_DRAW_MAX * 4;
    assert_eq!(estimate(10 * most) - estimate(0), most);
    assert_eq!(scratch(10, 20, 0), crate::diff::scratch(11, 21) + estimate(30));
    assert_eq!(scratch(10, 20, 5), crate::diff::scratch(11, 21) + 20 + estimate(35));
    // A full body of the widest lines: within its estimate, and not far.
    let wide: String = (0..BODY_ROWS_MAX).map(|i| format!("{i}{}\n", "é".repeat(LINE_DRAW_MAX))).collect();
    let full = body(Made::Edit { old: "", new: &wide }, later(), &|| false).unwrap();
    assert_eq!(full.rows.len(), BODY_ROWS_MAX);
    assert!(full.bytes() <= estimate(wide.len()), "{} > {}", full.bytes(), estimate(wide.len()));
    assert!(estimate(wide.len()) < 2 * full.bytes());
    // A full body of one-character lines: within, at most five times.
    let short: String = (0..2 * BODY_ROWS_MAX).map(|_| "x\n").collect();
    let full = body(Made::Edit { old: "", new: &short }, later(), &|| false).unwrap();
    assert!(full.bytes() <= estimate(short.len()) && estimate(short.len()) < 5 * full.bytes());
}

/// A body past its cap says exactly how many of its lines aren't shown:
/// changes with context before and after, old and new sides counted.
#[test]
fn a_full_bodys_count_of_the_rest_is_exact() {
    // 300 lines, each changed (old and new: 600 rows), with 3 alike before.
    let old: String = (0..303).map(|i| format!("o{i}\n")).collect();
    let new: String = (0..303).map(|i| if i < 3 { format!("o{i}\n") } else { format!("n{i}\n") }).collect();
    let rows = made(Made::Edit { old: &old, new: &new });
    assert_eq!(rows.len(), BODY_ROWS_MAX);
    // Planned: 3 alike, 300 gone, 300 added; shown: BODY_ROWS_MAX - 1.
    assert_eq!(rows.last().unwrap(), &r(Note, &format!("… {} more lines", 603 - (BODY_ROWS_MAX - 1))));
    assert_eq!(rows[..4], [r(Same, "o0"), r(Same, "o1"), r(Same, "o2"), r(Gone, "o3")]);
    // Context after, and a first change after line 3 (skipped lines said).
    let old: String = (0..400).map(|i| format!("l{i}\n")).collect();
    let new: String = (0..400).map(|i| if (10..310).contains(&i) { format!("m{i}\n") } else { format!("l{i}\n") }).collect();
    let rows = made(Made::Edit { old: &old, new: &new });
    assert_eq!(rows[0], r(Note, "⋯"));
    assert_eq!(rows[1..4], [r(Same, "l7"), r(Same, "l8"), r(Same, "l9")]);
    // Planned: 3 before, 300 gone, 300 added, 3 after; shown: the note,
    // then BODY_ROWS_MAX - 2 lines.
    assert_eq!(rows.last().unwrap(), &r(Note, &format!("… {} more lines", 606 - (BODY_ROWS_MAX - 2))));
}

/// A write whose whole content is kept (its length its text's) is
/// compared with the version before it; only one cut short isn't.
#[test]
fn a_whole_write_is_compared_and_only_an_excerpt_isnt() {
    let prev = Side::whole("a\nb\n");
    let rows = made(Made::Write { content: "a\nc\n", len: 4, prev: Some(prev) });
    assert_eq!(rows, [r(Note, "wrote 2 lines"), r(Same, "a"), r(Gone, "b"), r(Added, "c")]);
    let rows = made(Made::Write { content: "a\nc\n", len: 5, prev: Some(prev) });
    assert_eq!(rows, [r(Note, "wrote 2 lines (the first 4 B kept)")]);
}

fn entry(tool: &'static str, outcome: Outcome) -> Entry {
    Entry {
        call: "c1".into(),
        tool,
        verb: "",
        at: Some("2026-12-12T14:05:00Z".into()),
        outcome,
        live: false,
        order: None,
        input: Held::None,
        prev: None,
        read: None,
    }
}

/// An entry's line: its time, its tool (a shell's touch), its outcome in
/// the house's words (never a claim about the file), what a read showed,
/// where it was heard, its order note.
#[test]
fn an_entrys_line_says_each_part() {
    let clock = |at: &str| Some(at[11..16].to_string());
    let line = |e: &Entry| header(e, &clock);
    assert_eq!(line(&entry("edit", Outcome::Done)), "14:05 · edit · reported successful");
    assert_eq!(line(&entry("edit", Outcome::Running)), "14:05 · edit · running…");
    assert_eq!(line(&entry("edit", Outcome::Failed("".into()))), "14:05 · edit · failed");
    assert_eq!(line(&entry("edit", Outcome::Failed("old_string not found".into()))), "14:05 · edit · failed: old_string not found");
    assert_eq!(
        line(&entry("multi_edit", Outcome::Failed("rollback failed".into()))),
        "14:05 · multi_edit · failed: rollback failed (it may have changed the file before it failed)"
    );
    assert_eq!(line(&entry("write", Outcome::NotRun)), "14:05 · write · didn't run: nothing changed");
    assert_eq!(line(&entry("write", Outcome::Unsure)), "14:05 · write · cancelled or not known: it may or may not have landed");
    let mut e = entry("bash", Outcome::Done);
    (e.verb, e.at, e.live, e.order) = ("sed -i", None, true, Some(Order::Unknown { changes: 2 }));
    assert_eq!(line(&e), "bash: sed -i · reported successful · as heard live · 2 changes in one step; the order they ran in isn't known");
    e.order = Some(Order::Proved);
    assert!(line(&e).ends_with(" · as heard live · in the order heard"));
    // A read: what it showed.
    let read = |text: &str, input: serde_json::Value| {
        let req = synaps_client::transcript::reads::ReadRequest::of(&input);
        let mut e = entry("read", Outcome::Done);
        e.read = Some(synaps_client::transcript::reads::read_view(text, &req));
        line(&e)
    };
    assert_eq!(read("1\ta\n2\tb\n", serde_json::json!({})), "14:05 · read · reported successful · 2 lines");
    assert_eq!(read("1\ta\n", serde_json::json!({})), "14:05 · read · reported successful · 1 line");
    assert_eq!(
        read("41\ta\n42\tb\n\n... (3 more lines)", serde_json::json!({"offset": 40, "limit": 2})),
        "14:05 · read · reported successful · lines 41–42 of 45"
    );
    let mut e = entry("read", Outcome::Done);
    e.read = Some(ReadView::Unrecognized);
    assert_eq!(line(&e), format!("14:05 · read · reported successful · {}", wirefiles::UNRECOGNIZED));
    e.read = Some(ReadView::Dropped);
    assert_eq!(line(&e), format!("14:05 · read · reported successful · {}", wirefiles::NOT_KEPT_HISTORY));
    e.read = Some(ReadView::EmptyFile);
    assert!(line(&e).ends_with(" · an empty file"));
    e.read = Some(ReadView::NoLines);
    assert!(line(&e).ends_with(" · no lines in that range"));
}

/// What an entry's input holds when it has no body to make: kept (a
/// body), let go of, refused (over the cap, no room), none (a read has
/// none to show; anything else, its text isn't kept).
#[test]
fn an_entrys_input_line_says_what_it_holds() {
    let id = crate::wirefiles::SourceId::of;
    let with = |input: Held, tool: &'static str| {
        let mut e = entry(tool, Outcome::Done);
        e.input = input;
        input_line(&e, |s| s == id(1))
    };
    assert_eq!(with(Held::Kept(id(1)), "edit"), None);
    assert_eq!(with(Held::Excerpt(id(1), 99), "write"), None);
    assert_eq!(with(Held::Kept(id(2)), "edit").as_deref(), Some(NOT_KEPT));
    assert_eq!(with(Held::Excerpt(id(2), 99), "write").as_deref(), Some(NOT_KEPT));
    assert_eq!(with(Held::Refused(Refused::OverMax, 9 << 20), "write").as_deref(), Some("not kept: over 8 MiB"));
    assert_eq!(with(Held::Refused(Refused::NoRoom, 10), "edit").as_deref(), Some("not kept: too large with the other open files"));
    assert_eq!(with(Held::None, "read"), None);
    assert_eq!(with(Held::None, "edit").as_deref(), Some(NOT_KEPT));
    assert_eq!(with(Held::None, "bash").as_deref(), Some(NOT_KEPT));
}

/// An entry's body's key: its input kept (not a read's); a write's
/// version before it only while kept and its whole content kept; a
/// multi_edit's, of the path (two paths, two bodies).
#[test]
fn an_entrys_body_key_is_what_its_body_is_made_of() {
    let id = crate::wirefiles::SourceId::of;
    let prev = crate::wirefiles::Whole { source: id(7), bytes: (0, 4), numbered: false };
    let kept = |s: SourceId| s != id(9);
    let key = PathKey::new("/w", "a.rs");
    let with = |tool: &'static str, input: Held, prev: Option<crate::wirefiles::Whole>| {
        let mut e = entry(tool, Outcome::Done);
        (e.input, e.prev) = (input, prev);
        body_key(&e, &key, kept)
    };
    let body = |input: u64, prev, path| Some(Extra::Body { input: id(input), prev, path });
    assert_eq!(with("edit", Held::Kept(id(1)), None), body(1, None, 0));
    assert_eq!(with("edit", Held::Kept(id(1)), Some(prev)), body(1, None, 0), "only a write's");
    assert_eq!(with("write", Held::Kept(id(1)), Some(prev)), body(1, Some(prev), 0));
    assert_eq!(with("write", Held::Excerpt(id(1), 99), Some(prev)), body(1, None, 0), "an excerpt: not compared");
    let gone = crate::wirefiles::Whole { source: id(9), ..prev };
    assert_eq!(with("write", Held::Kept(id(1)), Some(gone)), body(1, None, 0), "the version before let go of");
    assert_eq!(with("bash", Held::Excerpt(id(1), 99), None), body(1, None, 0));
    assert_eq!(with("read", Held::Kept(id(1)), None), None);
    assert_eq!(with("edit", Held::Kept(id(9)), None), None, "its input let go of");
    assert_eq!(with("edit", Held::None, None), None);
    assert_eq!(with("edit", Held::Refused(Refused::OverMax, 9), None), None);
    // A multi_edit's: of the path.
    let mut e = entry("multi_edit", Outcome::Done);
    e.input = Held::Kept(id(1));
    let (a, b) = (body_key(&e, &key, kept), body_key(&e, &PathKey::new("/w", "b.rs"), kept));
    assert!(matches!(a, Some(Extra::Body { path, .. }) if path > 1), "{a:?}");
    assert!(a.is_some() && b.is_some() && a != b);
    assert_eq!(a, body_key(&e, &PathKey::new("/w", "./a.rs"), kept), "however spelled");
}

/// What making a body asks for, by tool: an edit's strings against each
/// other, a write against the version before it, a multi_edit's ops
/// parsed, a shell's command.
#[test]
fn a_bodys_asks_are_its_tools() {
    assert_eq!(asks("edit", 10, 99), (estimate(10), scratch(10, 10, 0)));
    assert_eq!(asks("write", 10, 30), (estimate(40), scratch(30, 10, 0)));
    assert_eq!(asks("multi_edit", 10, 99), (estimate(10), scratch(10, 10, 10)));
    assert_eq!(asks("bash", 10, 99), (estimate(10), scratch(0, 10, 0)));
    assert!(asks("write", 10, 30) != asks("edit", 10, 30) && asks("multi_edit", 10, 0) != asks("edit", 10, 0));
}

/// Where each entry's rows are: its line, then its rows; which entries a
/// range of rows shows (a row of one is enough); the rows a list shows.
#[test]
fn changes_rows_are_found_by_entry_and_by_range() {
    let s = Starts::new([0usize, 2, 1].into_iter());
    assert_eq!(s.rows(), 6);
    let at: Vec<Option<(usize, usize)>> = (0..7).map(|ix| s.at(ix)).collect();
    assert_eq!(at, [Some((0, 0)), Some((1, 0)), Some((1, 1)), Some((1, 2)), Some((2, 0)), Some((2, 1)), None]);
    let on = |r: std::ops::Range<usize>| s.on(r).collect::<Vec<_>>();
    assert_eq!(on(0..1), [0]);
    assert_eq!(on(1..4), [1]);
    assert_eq!(on(3..5), [1, 2]);
    assert_eq!(on(4..5), [2]);
    assert_eq!(on(0..6), [0, 1, 2]);
    assert_eq!(on(6..9), Vec::<usize>::new());
    assert_eq!(Starts::new(std::iter::empty()).at(0), None);
    assert_eq!([rows_in(100., 20.), rows_in(101., 20.), rows_in(0., 20.)], [6, 7, 1]);
}

// ── Shady round 1 (#180) ─────────────────────────────────────────────

/// Shady R180-01: what a multi_edit's body takes, counted by the test
/// binary's allocator ([`crate::heap`]), is within the work it reserves
/// ([`asks`]): its ops read as it needs them, an `append_jsonl`'s value
/// skipped unread (never built), dense or deep; an op's long strings,
/// escaped; many small ops. A failed or denied call's body is its input's
/// all the same.
#[test]
fn a_multi_edits_body_takes_no_more_than_it_reserves() {
    crate::heap::mine();
    let key = PathKey::new("/w", "a");
    let jsonl = |value: String| format!(r#"{{"path":"a","op":"append_jsonl","value":{{"x":{value}}}}}"#);
    let zeros = |n: usize| format!("[{}]", vec!["0"; n].join(","));
    let cases = [
        ("dense values", format!("[{}]", vec![jsonl(zeros(400_000)); 8].join(","))),
        ("deep values", format!("[{}]", jsonl(format!("{}{}", "[".repeat(300_000), "]".repeat(300_000))))),
        ("many ops", format!("[{}]", vec![r#"{"path":"a","op":"replace","anchor":"x","text":"y"}"#; 100_000].join(","))),
        (
            "long escaped strings",
            serde_json::json!([{"path": "a", "op": "replace", "anchor": "x\n".repeat(600_000), "text": "y\n".repeat(700_000)}]).to_string(),
        ),
    ];
    for (name, json) in cases {
        let (_, scratch) = asks("multi_edit", json.len(), 0);
        let (b, took) = crate::heap::rise(|| body(Made::Ops { json: &json, cwd: "/w", key: &key }, later(), &|| false).expect("made"));
        eprintln!("OPS-SCRATCH {name}: {} B of JSON, at most {took} B taken, {scratch} B reserved, {} rows", json.len(), b.rows.len());
        assert!(took.max(0) as usize <= scratch, "{name}: {took} B taken, {scratch} B reserved");
        assert!(b.rows.len() <= BODY_ROWS_MAX && b.rows.len() > 1, "{name}: {} rows", b.rows.len());
    }
    // Its outcome isn't its body's: a failed or denied call's is its input's.
    let mut e = entry("multi_edit", Outcome::Done);
    e.input = Held::Kept(crate::wirefiles::SourceId::of(1));
    let done = body_key(&e, &key, |_| true);
    for o in [Outcome::Failed("no match".into()), Outcome::NotRun] {
        e.outcome = o;
        assert!(done.is_some() && body_key(&e, &key, |_| true) == done);
    }
}

/// Shady R180-05: the cap is the whole body's. Ops past it aren't read
/// into it; one last row says what isn't shown (the lines of the op it
/// stopped in, the ops after it), never a note per op.
#[test]
fn a_multi_edits_body_stops_at_the_cap_across_its_ops() {
    let key = PathKey::new("/w", "a");
    let ops = |n: usize, lines: usize| {
        let text: String = (0..lines).map(|i| format!("n{i}\n")).collect();
        serde_json::Value::Array(
            (0..n).map(|_| serde_json::json!({"path": "a", "op": "insert_after", "anchor": "x", "text": text})).collect(),
        )
        .to_string()
    };
    // 64 ops of 1,000 lines: the first fills it.
    let rows = made(Made::Ops { json: &ops(64, 1000), cwd: "/w", key: &key });
    assert_eq!(rows.len(), BODY_ROWS_MAX);
    assert_eq!(rows[0], r(Note, "1. insert_after, exact: x"));
    assert!(rows[1..BODY_ROWS_MAX - 1].iter().all(|x| x.0 == Added));
    assert_eq!(rows[BODY_ROWS_MAX - 1], r(Note, &format!("… {} more lines, and 63 more ops", 1000 - (BODY_ROWS_MAX - 2))));
    // Ops of two lines (three rows): 133 fill it to its last row; the
    // 134th's heading doesn't fit, counted with the ops after it.
    let rows = made(Made::Ops { json: &ops(200, 2), cwd: "/w", key: &key });
    assert_eq!(rows.len(), BODY_ROWS_MAX);
    assert_eq!(rows[BODY_ROWS_MAX - 4], r(Note, "133. insert_after, exact: x"));
    assert_eq!(rows[BODY_ROWS_MAX - 1], r(Note, "… 67 more ops"));
    // One line of one op past it: said as one.
    let rows = made(Made::Ops { json: &ops(200, 1), cwd: "/w", key: &key });
    assert_eq!(rows[BODY_ROWS_MAX - 2], r(Note, "200. insert_after, exact: x"));
    assert_eq!(rows[BODY_ROWS_MAX - 1], r(Note, "… 1 more line"));
    // Every body within it, notes and all.
    for json in [ops(64, 1000), ops(200, 2), ops(500, 0), ops(3, 300)] {
        assert!(made(Made::Ops { json: &json, cwd: "/w", key: &key }).len() <= BODY_ROWS_MAX);
    }
}

/// Shady R180-06: a line past [`LINE_DRAW_MAX`] characters keeps the count
/// of those it cut, drawn as the source view draws one (`…+N`): a
/// difference past the cut is said, never the same line twice in silence.
/// Counted in characters; a shell command's line and an op's heading
/// alike; a short line as it is.
#[test]
fn a_line_past_the_cap_says_what_it_cut() {
    let same = "é".repeat(LINE_DRAW_MAX);
    let (old, new) = (format!("{same}a"), format!("{same}bç"));
    let b = body(Made::Edit { old: &old, new: &new }, later(), &|| false).unwrap();
    let [gone, added] = &b.rows[..] else { panic!("{:?}", b.rows) };
    assert_eq!((gone.mark, gone.cut, added.mark, added.cut), (Gone, 1, Added, 2));
    assert_eq!(gone.text, added.text, "the same up to the cut");
    let (g, a) = (gone.drawn(), added.drawn());
    assert!(g.text.ends_with("…+1") && a.text.ends_with("…+2"), "{:?} / {:?}", &g.text[g.text.len() - 8..], &a.text[a.text.len() - 8..]);
    assert_eq!((g.text.chars().count(), g.more), (LINE_DRAW_MAX + 3, 1));
    assert_eq!(g.toned().last().map(|(_, t)| *t), Some(crate::filetext::Tone::Control));
    let cmd = format!("echo {}", "x".repeat(LINE_DRAW_MAX + 5));
    let b = body(Made::Shell { command: &cmd, len: cmd.len() }, later(), &|| false).unwrap();
    assert_eq!((b.rows[0].text.chars().count(), b.rows[0].cut), (LINE_DRAW_MAX, 10));
    let ops =
        serde_json::json!([{"path": "a", "op": "replace", "anchor_mode": "line_regex", "anchor": "y".repeat(LINE_DRAW_MAX), "text": "z"}]);
    let b = body(Made::Ops { json: &ops.to_string(), cwd: "/w", key: &PathKey::new("/w", "a") }, later(), &|| false).unwrap();
    assert_eq!((b.rows[0].mark, b.rows[0].cut), (Note, "replace, line_regex: ".len()));
    let b = body(Made::Edit { old: "a\tb", new: "c" }, later(), &|| false).unwrap();
    assert_eq!((b.rows[0].cut, b.rows[0].drawn()), (0, crate::filetext::styled("a\tb", &[])));
}

/// Round 1's mutants: wherever a full body stops (at a skip's `⋯`, at a
/// line with its missing-newline note, at the trailing `⋯`), its last row
/// is its rest; with room, a trailing `⋯` is said once.
#[test]
fn a_full_bodys_last_row_is_its_rest_wherever_it_stops() {
    let lines = |r: std::ops::Range<usize>, p: &str| r.map(|i| format!("{p}{i}\n")).collect::<String>();
    // 393 lines inserted after the third, then a change at 500: the skip's
    // `⋯` doesn't fit, and the second change's 8 lines are the rest.
    let old = lines(0..1000, "l");
    let new = format!("{}{}{}x\n{}", lines(0..3, "l"), lines(0..393, "n"), lines(3..500, "l"), lines(501..1000, "l"));
    let rows = made(Made::Edit { old: &old, new: &new });
    assert_eq!(rows.len(), BODY_ROWS_MAX);
    assert_eq!(rows[BODY_ROWS_MAX - 2..], [r(Same, "l5"), r(Note, "… 8 more lines")]);
    // A write's last line, its newline missing, needs its note's row too:
    // not shown, it's the rest.
    let content = format!("{}last", lines(0..396, "x"));
    let b = body(Made::Write { content: &content, len: content.len(), prev: Some(Side::whole("a\n")) }, later(), &|| false).unwrap();
    let rows: Vec<(Mark, String)> = b.rows.iter().map(|x| (x.mark, x.text.to_string())).collect();
    assert_eq!(rows.len(), BODY_ROWS_MAX - 1);
    assert_eq!(rows[BODY_ROWS_MAX - 3..], [r(Added, "x395"), r(Note, "… 1 more line")]);
    // Changes up to the cap, lines alike after them: the trailing `⋯` in
    // its last slot.
    let new = format!("{}{}", lines(0..396, "n"), lines(0..10, "l"));
    let rows = made(Made::Edit { old: &lines(0..10, "l"), new: &new });
    assert_eq!(rows.len(), BODY_ROWS_MAX);
    assert_eq!(rows[BODY_ROWS_MAX - 2..], [r(Same, "l2"), r(Note, "⋯")]);
    // Room left: one.
    let rows = made(Made::Edit { old: &lines(0..10, "l"), new: &format!("x\n{}", lines(1..10, "l")) });
    assert_eq!(rows, [r(Gone, "l0"), r(Added, "x"), r(Same, "l1"), r(Same, "l2"), r(Same, "l3"), r(Note, "⋯")]);
}

/// Round 1's mutants: an op with no anchor is its name alone; an op or a
/// field that isn't what an op is (an array, a number) is none, and the
/// ops after it are read all the same. Counting ops reads only their
/// paths: nothing of a long escaped field is copied.
#[test]
fn a_multi_edits_odd_ops_are_skipped_and_counting_reads_only_paths() {
    let key = PathKey::new("/w", "a");
    let ops = serde_json::json!([
        ["not", "an", "op"],
        7,
        {"path": ["a"], "op": "replace", "anchor": "x", "text": "y"},
        {"path": "a", "op": "append", "text": "z", "anchor_mode": 3},
        {"path": "a", "op": "replace", "anchor": "x", "text": "y"},
    ])
    .to_string();
    let rows = made(Made::Ops { json: &ops, cwd: "/w", key: &key });
    assert_eq!(rows, [r(Note, "1. append"), r(Added, "z"), r(Note, "2. replace"), r(Gone, "x"), r(Added, "y")]);
    crate::heap::mine();
    let long = |c: &str| format!("{c}\n").repeat(50_000);
    let op =
        serde_json::json!([{"path": "a", "op": long("o"), "anchor": long("x"), "anchor_mode": long("m"), "text": long("y")}]).to_string();
    let (n, took) = crate::heap::rise(|| {
        let mut n = 0;
        each_op(&op, "/w", &key, true, &|| false, &mut |_| {
            n += 1;
            true
        });
        n
    });
    assert!(n == 1 && took < 4096, "counting: {n} ops, {took} B");
    let (_, took) = crate::heap::rise(|| each_op(&op, "/w", &key, false, &|| false, &mut |_| true));
    assert!(took >= 4 * 100_000, "reading its strings: {took} B");
}

// ── Shady round 2 (#180) ─────────────────────────────────────────────

/// Shady R180-01b: an op's path is matched in place, however many its
/// parts. Before an ordinary op, an unmatched path of millions of
/// components (POSIX, and Windows with either separator, under the
/// payload cap) takes the body no more than it reserves, and matching it
/// takes nothing at all.
#[test]
fn an_ops_path_is_matched_in_place_however_many_its_parts() {
    crate::heap::mine();
    let op = |path: &str| serde_json::json!({"path": path, "op": "append_jsonl", "value": {}});
    for (cwd, sep, n) in [("/w", "/", 4_000_000), (r"C:\w", r"\", 2_700_000), (r"C:\w", "/", 4_000_000)] {
        let key = PathKey::new(cwd, "a");
        let long = format!("{}z", format!("a{sep}").repeat(n));
        let json = serde_json::json!([op(&long), op("a")]).to_string();
        assert!(json.len() < 8 << 20, "{cwd} {sep}: {} B, under the payload cap", json.len());
        let (is, took) = crate::heap::rise(|| key.is(cwd, &long));
        assert!(!is && took == 0, "{cwd} {sep}: matching it took {took} B");
        let (_, scratch) = asks("multi_edit", json.len(), 0);
        let (b, took) = crate::heap::rise(|| body(Made::Ops { json: &json, cwd, key: &key }, later(), &|| false).expect("made"));
        eprintln!("PATH-SCRATCH {cwd} {sep}: {} B of JSON, at most {took} B taken, {scratch} B reserved", json.len());
        assert!(took.max(0) as usize <= scratch, "{cwd} {sep}: {took} B taken, {scratch} B reserved");
        let rows: Vec<_> = b.rows.iter().map(|r| (r.mark, &*r.text)).collect();
        assert_eq!(rows, [(Note, "append_jsonl"), (Added, "{…}")], "{cwd} {sep}: the ordinary op's");
    }
}
