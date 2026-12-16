//! [`super`]: a message's code nodes are the parser's, links are kept
//! only when proven, and a pane's links are read off the frame when long,
//! counted whole and bounded (Shady's review of #183: R183-01, -02, -03).

use super::*;

/// The text of each code node of `text` that may be a path.
fn found(text: &str) -> Vec<String> {
    codes(text).into_iter().map(|c| c.text.into()).collect()
}

/// The parses made here while `f` ran.
fn parses<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = PARSES.with(|p| p.get());
    let out = f();
    (out, PARSES.with(|p| p.get()) - before)
}

#[test]
fn a_code_node_may_be_a_path_and_nothing_else_is() {
    let text = "See `src/a.rs:3`, `b.rs` and `` c.rs ``.\n\n`x y` `` `d` `` `a|b` *`e.rs`* [`f.rs`](http://x) [`g.rs`]\n\n\
                ```\n`h.rs`\n```\n\n    `i.rs`\n\n| `j.rs` | k |\n|---|---|\n| `l.rs` | m |\n\n> - `n.rs`";
    assert_eq!(found(text), ["src/a.rs:3", "b.rs", "c.rs", "e.rs", "g.rs", "j.rs", "l.rs", "n.rs"]);
    // Its whole: where the parser read it, backticks and all.
    let c = codes("x `` c.rs `` y");
    assert_eq!(c[0].at, 2..12);
    // Over TEXT_MAX, none; and no more than CODES_MAX.
    assert!(codes(&format!("`a.rs` {}", " ".repeat(TEXT_MAX))).is_empty());
    assert_eq!(codes(&"`a.rs`\n\n".repeat(CODES_MAX + 9)).len(), CODES_MAX);
}

/// R183-03: lone CRs are line endings to the parser, so to its reading
/// here: a code block of any line endings has no code node in it.
#[test]
fn lone_crs_end_lines_as_the_parser_reads_them() {
    for text in [
        "intro\r~~~\r`a.rs`\r~~~",
        "intro\r\n~~~\r\n`a.rs`\r\n~~~",
        "intro\n~~~\n`a.rs`\n~~~",
        "intro\n~~~\r`a.rs`\r\n~~~",
        "intro\r\r    `a.rs`\r",
        "intro\r\n\r\n    `a.rs`\r\n",
    ] {
        assert_eq!(found(text), Vec::<String>::new(), "{text:?}");
        // Where a reading of lines by LF alone would see a code span: no
        // link made there either.
        let at = text.find('`').expect("a backtick");
        assert_eq!(linked(text, &[Code { at: at..at + 6, text: "a.rs".into() }]), None, "{text:?}");
    }
    // Before the block, it is one.
    assert_eq!(found("`a.rs`\r~~~\rx\r~~~"), ["a.rs"]);
    let text = "`a.rs`\r~~~\r`b.rs`\r~~~";
    let w = linked(text, &codes(text)).expect("linked");
    assert_eq!(w.text, "[`a.rs`](synaps-file:a.rs)\r~~~\r`b.rs`\r~~~", "the block as it was");
}

#[test]
fn a_line_is_its_paths_suffix() {
    assert_eq!(target("src/a.rs:12"), ("src/a.rs", Some(12)));
    assert_eq!(target("src/a.rs"), ("src/a.rs", None));
    assert_eq!(target(r"C:\x\a.rs:3"), (r"C:\x\a.rs", Some(3)));
    assert_eq!(target("a.rs:0"), ("a.rs", None));
    assert_eq!(target("a:b"), ("a:b", None));
    assert_eq!(target(":12"), (":12", None));
    let keys = ["a.rs", "odd:7"];
    let is = |k: &str| keys.contains(&k);
    assert_eq!(resolve("a.rs:4", is), Some(("a.rs", Some(4))));
    assert_eq!(resolve("a.rs", is), Some(("a.rs", None)));
    assert_eq!(resolve("odd:7", is), Some(("odd:7", None)), "a name with a colon");
    assert_eq!(resolve("b.rs:4", is), None);
}

#[test]
fn a_destination_is_encoded_and_read_back() {
    for s in ["src/a.rs", "dir with space/(x)[y]<z>.md", r"C:\x\a.rs:3", "über/naïve.rs", "100%.txt", "a#b?c"] {
        let mut e = String::new();
        encode(s, &mut e);
        assert!(e.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~/%".contains(&b)), "{e}");
        assert_eq!(decode(&e).as_deref(), Some(s));
    }
    assert_eq!(decode("%zz"), None);
    assert_eq!(decode("%4"), None);
    assert_eq!(decode("%FF"), None, "not UTF-8");
}

#[test]
fn a_link_wraps_its_node_and_maps_find_through() {
    let text = "see `src/a.rs:3` and `b.rs` and `c.rs`";
    let c = codes(text);
    let on = [c[0].clone(), c[2].clone()];
    let w = linked(text, &on).expect("linked");
    assert_eq!(w.text, "see [`src/a.rs:3`](synaps-file:src/a.rs%3A3) and `b.rs` and [`c.rs`](synaps-file:c.rs)");
    // A match in a linked node: the same letters.
    let at = text.find("a.rs").unwrap();
    assert_eq!(&w.text[w.map(at..at + 4)], "a.rs");
    let at = text.find("and `b").unwrap();
    assert_eq!(&w.text[w.map(at..at + 6)], "and `b");
    // A match over a node's whole: its backticks, not the link's syntax.
    let at = text.find("`c.rs`").unwrap();
    assert_eq!(&w.text[w.map(at..at + 6)], "`c.rs`");
    assert_eq!(linked(text, &[]), None);
}

/// A link is kept only if the parser reads the linked text as the text
/// with it: one that would change the tree is not made.
#[test]
fn a_link_that_would_change_the_tree_is_not_made() {
    // `[x]` then the link would be a full reference to `` `a.rs` ``.
    let text = "[x]`a.rs`\n\n[`a.rs`]: /u";
    assert_eq!(found(text), ["a.rs"]);
    assert_eq!(linked(text, &codes(text)), None);
    // Not where it was read: no node there, no link.
    let text = "`a.rs` and `b.rs`";
    assert_eq!(linked(text, &[Code { at: 3..9, text: "a.rs".into() }]), None);
    // Its text not the node's: not its link.
    assert_eq!(linked(text, &[Code { at: 0..6, text: "b.rs".into() }]), None);
    // A text the desk already linked as it would: not made again.
    let text = "[`a.rs`](synaps-file:a.rs) `a.rs`";
    assert_eq!(found(text), ["a.rs"]);
    assert_eq!(linked(text, &codes(text)), None);
    // The links in emphasis, a table, a list, a heading: kept.
    let text = "*`a.rs`* x\n\n| `b.rs` | y |\n|---|---|\n\n- `c.rs:2`\n\n# `d.rs`";
    let w = linked(text, &codes(text)).expect("linked");
    assert_eq!(w.text.matches(SCHEME).count(), 4, "{}", w.text);
}

/// R183-01: a long row's codes are read off the frame, by one parse
/// admitted first, and none for a text P0 would not parse; never a pass
/// a code node over the text before it.
#[test]
fn a_long_rows_codes_are_read_off_the_frame_by_one_admitted_parse() {
    crate::heap::mine();
    let turns = Turns::with(2);
    let shapes = [
        ("spans", "`a` ".repeat(65_536)),
        ("one cell", format!("| {}", "`a` ".repeat(65_535))),
        ("paragraphs", "`a`\n\n".repeat(52_428)),
        ("prose", format!("`a.rs` {}", "word ".repeat(10_000))),
    ];
    for (name, text) in shapes {
        let text: SharedString = text.into();
        let mut l = Links::default();
        let ((got, job), n) = parses(|| l.linked(1, &text, "s", 1, true, &turns, |k| k == "a.rs"));
        assert!(got.is_none() && n == 0, "{name}: nothing parsed in the frame");
        let (job, turn) = job.expect("a job");
        assert_eq!(turns.taken(), 1, "{name}: with its turn");
        let ((done, n), peak) = crate::heap::rise(|| parses(|| job.run()));
        drop(turn);
        let admitted = md_tree::admit(&md_tree::normalize(&text)).is_ok();
        assert_eq!(n, usize::from(admitted), "{name}: one parse, if admitted");
        assert!(peak <= md_tree::PARSE_SCRATCH_MAX as isize, "{name}: {peak} B");
        eprintln!("LONG {name} {} B: admitted {admitted}, peak {peak} B", text.len());
        assert!(l.landed(done));
        // Linked (off the frame again), and then at rest.
        let (got, job) = l.linked(1, &text, "s", 1, true, &turns, |k| k == "a.rs");
        assert!(got.is_none());
        if let Some((job, _turn)) = job {
            assert_eq!(name, "prose");
            let (done, peak) = crate::heap::rise(|| job.run());
            assert!(peak <= md_tree::PARSE_SCRATCH_MAX as isize, "{name}: {peak} B");
            assert!(l.landed(done));
        }
        let ((got, job), n) = parses(|| l.linked(1, &text, "s", 1, true, &turns, |k| k == "a.rs"));
        assert!(job.is_none() && n == 0);
        assert_eq!(got.is_some(), name == "prose", "{name}");
    }
    // No turn free: no job, drawn without; one later.
    let text: SharedString = format!("`a.rs` {}", "word ".repeat(1_000)).into();
    let (a, b) = (turns.take(), turns.take());
    let mut l = Links::default();
    assert!(l.linked(1, &text, "s", 1, true, &turns, |_| true).1.is_none());
    drop((a, b));
    assert!(l.linked(1, &text, "s", 1, true, &turns, |_| true).1.is_some());
    // Not settled (the reply being written): not read at all.
    let mut l = Links::default();
    assert!(matches!(l.linked(1, &text, "s", 1, false, &turns, |_| true), (None, None)));
    assert_eq!(l.rows(), 0);
}

/// R183-02: all a pane keeps of its links is counted, a row with no key as
/// any other, and stays under its bounds; what it counts is what it holds.
#[test]
fn a_panes_link_state_is_all_counted_and_bounded() {
    crate::heap::mine();
    let turns = Turns::with(2);
    // The parser's own first-use state, made before anything is measured.
    let _ = linked("`a.rs`", &codes("`a.rs`"));
    for (name, text, rows) in [
        ("short paragraphs", "`a`\n\n".repeat(819), ROWS_MAX + 50),
        ("long paragraphs", "`a`\n\n".repeat(52_428), 64),
        ("keys", format!("`a.rs` {}\n\n", "x".repeat(SPAN_MAX)).repeat(3), ROWS_MAX + 50),
    ] {
        let at = crate::heap::here();
        let mut l = Links::default();
        for id in 0..rows as u64 {
            let text: SharedString = text.clone().into();
            let (_, job) = l.linked(id, &text, "s", 1, true, &turns, |k| k == "a.rs");
            if let Some((job, _turn)) = job {
                l.landed(job.run());
            }
            let _ = l.linked(id, &text, "s", 1, true, &turns, |k| k == "a.rs");
            assert!(l.rows() <= ROWS_MAX && l.bytes() <= LINKS_BYTES, "{name}: {} rows, {} B", l.rows(), l.bytes());
            assert_eq!(l.recount() + l.slots(), l.bytes(), "{name}: counted as held");
            if let Some(c) = l.codes_of(id) {
                assert!(c.len() <= CODES_MAX, "{name}");
            }
        }
        // What it holds, measured, is no more than it counts.
        let held = crate::heap::here() - at;
        assert!(held <= l.bytes() as isize, "{name}: {held} B held, {} B counted", l.bytes());
        eprintln!("HELD {name}: {} rows, {} B counted, {held} B held", l.rows(), l.bytes());
        drop(l);
    }
}

/// A row's codes are read again only when its text changes; checked
/// against the index only when the wire did; linked again only if which
/// are keys changed.
#[test]
fn a_rows_links_are_read_again_only_when_its_text_or_the_wire_changes() {
    let turns = Turns::with(2);
    let mut l = Links::default();
    let text: SharedString = "`a.rs` and `b.rs`".into();
    let checked = std::cell::Cell::new(0);
    let keys = std::cell::RefCell::new(vec!["a.rs"]);
    let is_key = |k: &str| {
        checked.set(checked.get() + 1);
        keys.borrow().contains(&k)
    };
    let (got, _) = l.linked(1, &text, "s", 1, true, &turns, is_key);
    assert_eq!(&*got.expect("linked").text, "[`a.rs`](synaps-file:a.rs) and `b.rs`");
    assert_eq!(l.scans.get(), 1);
    let n = checked.get();
    let (again, _) = l.linked(1, &text, "s", 1, true, &turns, is_key);
    assert!(again.is_some());
    assert_eq!((l.scans.get(), checked.get()), (1, n), "at rest: nothing read, nothing checked");
    // The wire changed, the same keys: checked, not linked again.
    let (_, p) = parses(|| l.linked(1, &text, "s", 2, true, &turns, is_key));
    assert_eq!((l.scans.get(), p), (1, 0));
    assert!(checked.get() > n);
    // A key more: linked again.
    keys.borrow_mut().push("b.rs");
    let (got, _) = l.linked(1, &text, "s", 3, true, &turns, is_key);
    assert_eq!(got.expect("linked").text.matches(SCHEME).count(), 2);
    assert_eq!(l.scans.get(), 1);
    // Its text changed, or its session: read again.
    let grown: SharedString = "`a.rs` and `b.rs`!".into();
    let _ = l.linked(1, &grown, "s", 3, true, &turns, is_key);
    let _ = l.linked(1, &grown, "t", 3, true, &turns, is_key);
    assert_eq!(l.scans.get(), 3);
    assert!(l.of(1, &grown).is_some() && l.of(1, &text).is_none());
}

/// A pane keeps [`ROWS_MAX`] rows; past that, the drawn longest ago go,
/// never the one drawn now; a job of a row let go lands on nothing.
#[test]
fn a_panes_rows_are_bounded_and_a_stale_job_lands_on_nothing() {
    let turns = Turns::with(4);
    let mut l = Links::default();
    let small: SharedString = "`a.rs`".into();
    for id in 0..ROWS_MAX as u64 {
        let _ = l.linked(id, &small, "s", 1, true, &turns, |k| k == "a.rs");
    }
    assert_eq!(l.rows(), ROWS_MAX);
    let _ = l.linked(ROWS_MAX as u64, &small, "s", 1, true, &turns, |k| k == "a.rs");
    assert_eq!(l.rows(), ROWS_MAX);
    assert!(l.of(0, &small).is_none() && l.of(ROWS_MAX as u64, &small).is_some());
    // A job whose row's text changed since lands on nothing.
    let long: SharedString = format!("`a.rs` {}", "word ".repeat(1_000)).into();
    let (_, job) = l.linked(7, &long, "s", 1, true, &turns, |_| true);
    let (job, _turn) = job.expect("a job");
    let _ = l.linked(7, &small, "s", 1, true, &turns, |_| true);
    assert!(!l.landed(job.run()));
}

/// A link of the text's own is kept as it is: only the desk's links, each
/// around one code node, are made that node to compare (mutants).
#[test]
fn a_texts_own_links_are_compared_as_they_are() {
    for text in ["[x](http://u) `a.rs`", "[`x.rs`](http://u) `a.rs`", "[`x.rs`](http://u \"t\") `a.rs`"] {
        let on: Vec<Code> = codes(text).into_iter().filter(|c| &*c.text == "a.rs").collect();
        assert_eq!(on.len(), 1, "{text}");
        let w = linked(text, &on).expect(text);
        assert_eq!(w.text.matches(SCHEME).count(), 1, "{}", w.text);
    }
}

/// A tree is let go a node at a time: deeper than a small stack could
/// drop it by recursion.
#[test]
fn a_tree_is_let_go_a_node_at_a_time() {
    std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(|| {
            let mut root = Node::Blockquote(markdown::mdast::Blockquote { children: Vec::new(), position: None });
            for _ in 0..200_000 {
                root = Node::Blockquote(markdown::mdast::Blockquote { children: vec![root], position: None });
            }
            drop_tree(root);
        })
        .expect("a thread")
        .join()
        .expect("let go");
}

/// What a row counts is what the allocator holds for it: never less, and
/// no more than 64 B over.
#[test]
fn a_rows_count_is_what_it_holds() {
    crate::heap::mine();
    let _ = linked("`a.rs`", &codes("`a.rs`"));
    for (text, keys) in [("`a.rs` and `b.rs:3` x", 2), ("`a.rs` and `b.rs`", 0), ("no code here", 0)] {
        let at = crate::heap::here();
        let text: SharedString = String::from(text).into();
        let session: Arc<str> = Arc::from(String::from("session"));
        let found = codes(&text);
        let on: Vec<bool> = found.iter().map(|c| keys > 0 && c.text.starts_with(['a', 'b'])).collect();
        let pick: Vec<Code> = found.iter().zip(&on).filter(|(_, on)| **on).map(|(c, _)| c.clone()).collect();
        let made = on.clone();
        let link = linked(&text, &pick).map(Linked::of);
        drop(pick);
        assert_eq!(link.is_some(), keys > 0, "{text}");
        let row = Row { text, session, codes: Some(found), wire: 1, on, linked: link, made, job: None, drawn: 1 };
        let (counted, held) = (row.bytes() as isize, crate::heap::here() - at);
        eprintln!("ROW {:?}: {counted} B counted, {held} B held", &*row.text);
        assert!(held <= counted && counted <= held + 64, "{}: {counted} B counted, {held} B held", row.text);
        drop(row);
    }
}

/// A row not settled gets its links only if made for its very text; a row
/// of exactly PLAN_SYNC_MAX bytes is read in the frame; a link job of a
/// row let go never lands on the row made since, whatever its jobs.
#[test]
fn a_rows_links_are_its_texts_and_its_jobs_its_own() {
    let turns = Turns::with(4);
    let mut l = Links::default();
    let one: SharedString = "`a.rs` one".into();
    let two: SharedString = "`a.rs` two".into();
    assert!(l.linked(1, &one, "s", 1, true, &turns, |_| true).0.is_some());
    assert!(l.linked(1, &one, "s", 1, false, &turns, |_| true).0.is_some(), "its own, not read");
    assert!(l.linked(1, &two, "s", 1, false, &turns, |_| true).0.is_none(), "not another text's");
    assert!(l.linked(1, &one, "t", 1, false, &turns, |_| true).0.is_none(), "nor another session's");
    let edge: SharedString = format!("`a.rs`{}", " ".repeat(render_policy::PLAN_SYNC_MAX - 6)).into();
    assert_eq!(edge.len(), render_policy::PLAN_SYNC_MAX);
    let (got, job) = l.linked(2, &edge, "s", 1, true, &turns, |_| true);
    assert!(got.is_some() && job.is_none(), "in the frame");
    // A long row: its codes' job, then its link job, kept in flight.
    let long = |w: &str| -> SharedString { format!("`a.rs` {}", w.repeat(1_000)).into() };
    let (t1, t2) = (long("word "), long("other "));
    let (_, job) = l.linked(3, &t1, "s", 1, true, &turns, |_| true);
    let (job, turn) = job.expect("its codes' job");
    drop(turn);
    assert!(l.landed(job.run()));
    let (_, job) = l.linked(3, &t1, "s", 1, true, &turns, |_| true);
    let (first, _held) = job.expect("its link job");
    // Its text changes: the same again for the new one.
    let (_, job) = l.linked(3, &t2, "s", 1, true, &turns, |_| true);
    let (job, turn) = job.expect("its codes' job");
    drop(turn);
    assert!(l.landed(job.run()));
    let (_, job) = l.linked(3, &t2, "s", 1, true, &turns, |_| true);
    let (second, _turn) = job.expect("its link job");
    assert!(!l.landed(first.run()), "the first text's links never land on the second");
    assert!(l.landed(second.run()));
    assert!(l.linked(3, &t2, "s", 1, true, &turns, |_| true).0.is_some_and(|w| w.text.starts_with("[`a.rs`](synaps-file:a.rs) other")));
}
