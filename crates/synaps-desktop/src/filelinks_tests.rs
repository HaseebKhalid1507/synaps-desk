//! [`super`]: which code spans may be paths, the layer that links them,
//! and that the parser reads the linked text as the text with links:
//! every code span where it was, each linked one inside its link, no
//! text more (fixtures, then a generated corpus); a row's links found
//! again only when its text changes, checked again only when the wire did.

use markdown::mdast::Node;

use super::*;

/// Each span's text as spelled.
fn found(text: &str) -> Vec<&str> {
    spans(text).into_iter().map(|s| &text[s.path]).collect()
}

#[test]
fn a_code_span_may_be_a_path_and_nothing_else_is() {
    assert_eq!(found("see `src/a.rs` and `src/b.rs:12`."), ["src/a.rs", "src/b.rs:12"]);
    assert_eq!(found("`` a.rs `` and ```b.rs```"), ["a.rs", "b.rs"]);
    assert_eq!(found("- one `a.rs`\n- two `b.rs`\n"), ["a.rs", "b.rs"]);
    assert_eq!(found("> quoted `a.rs`"), ["a.rs"]);
    assert_eq!(found("| a | `b.rs` |\n|---|---|\n| `c.rs` | d |"), ["b.rs", "c.rs"]);
    // Not a path's: spaces, a pipe, a backtick, too long, empty.
    let long = format!("`{}`", "a".repeat(SPAN_MAX + 1));
    for t in ["` a.rs`", "`a.rs `", "`a b`", "`a|b`", "`` a`b ``", "` `", "``", long.as_str(), "`a\tb`"] {
        assert!(found(t).is_empty(), "{t:?}: {:?}", found(t));
    }
}

#[test]
fn code_blocks_link_text_and_autolinks_are_left_be() {
    let none = [
        "```\n`a.rs`\n```",
        "~~~rust\n`a.rs`\n~~~",
        "    `a.rs` indented",
        "\t`a.rs` tabbed",
        "[see `a.rs`](https://example.com)",
        "![`a.rs`](x.png)",
        "[x]`a.rs`",
        "<https://example.com/`a.rs`>",
        "[label]: https://example.com \"`a.rs`\"",
        "[label]:\n`a.rs`",
        "[x](`a.rs`)",
        "[x](u \"`a.rs`\")",
        "\\`a.rs`",
        "`a.rs",
    ];
    for t in none {
        assert!(found(t).is_empty(), "{t:?}: {:?}", found(t));
    }
    // A fence closed: what follows is prose again.
    assert_eq!(found("```\n`x.rs`\n```\nthen `a.rs`"), ["a.rs"]);
    // A fence of four closes only with four or more.
    assert_eq!(found("````\n```\n`x.rs`\n````\n`a.rs`"), ["a.rs"]);
    // Backticks with a backtick in their info string: inline code.
    assert_eq!(found("```a.rs``` and `b.rs`"), ["a.rs", "b.rs"]);
    // Fences and indented code in containers; inline math's own text.
    assert!(found("> ```\n> `a.rs`").is_empty());
    assert!(found("- ```\n  `a.rs`\n  ```").is_empty());
    assert!(found(">     `a.rs`").is_empty());
    assert!(found("-     `a.rs`").is_empty());
    assert_eq!(found("$`m.rs`$ and `a.rs` and $5"), ["a.rs"]);
    // An indented line goes on a paragraph: its backticks pair with it.
    assert!(found("x `y\n    `a.rs`\n`b.rs` z").is_empty());
}

#[test]
fn a_span_its_block_and_its_line_pair_differently_is_left_be() {
    // The block pairs the first line's backtick with the second's first:
    // linking the second line's would move a span.
    assert!(found("x `y\n`a.rs` z").is_empty());
    // Both agree: the line's own spans.
    assert_eq!(found("one `a.rs`\ntwo `b.rs`"), ["a.rs", "b.rs"]);
}

/// A span is one the parser reads whatever the lines around it are: a
/// run left open before it, an unclosed line before it, a table's cells,
/// a fence in a list or a quote (none taken past it until a block at
/// column 0 after a blank line), math's fences.
#[test]
fn a_span_is_taken_whatever_the_lines_around_it_are() {
    let none = [
        // A run left open before it on its line may close on a later one.
        "``a `src/x.rs`\n``",
        // A heading's open run, then a paragraph: lines before it closed.
        "# `a\n`b\n`src/x.rs`",
        "`a\n- `b\n`src/x.rs`",
        // A link's text or title over lines.
        "[a\n`src/x.rs`](u)",
        "[a](u\n'`src/x.rs`')",
        // A table's cell pairs it otherwise.
        "| `a | b` `src/x.rs` |\n|---|---|",
        "x `a | b` `src/x.rs`",
        // Code in an item, not a fence (4 columns past its indent).
        "1. a\n\n       ```\n`src/x.rs`",
        // No item: a `.` with no number, an empty item.
        ". a\n  ```\n  x\n  ```\n`src/x.rs`",
        "- \n  ```\n  x\n  ```\n`src/x.rs`",
        // An escaped backtick: read otherwise in a span than out of one.
        "`a\\` `src/x.rs`",
        // Fences that may be in a list or a quote.
        "- ~~~\n- \n\n<src/b.rs:3]*\n~~~\n)`$`\n|([(~~~\n> \\)        ```\n~~~\n",
        "- a\n    ```\n\n  `src/x.rs`",
        "  ```\n\nfoo `src/x.rs`\n```",
        "* * *\n  ```\n\n`src/x.rs`",
        // A `2.` going on a paragraph is its text: the fence may be top-level.
        "p\n2. a\n   ```\n   x\n   ```\n`src/x.rs`",
        "> ```\n> x\n```\n\n`src/x.rs`",
        // A fence in a quote: its close isn't followed (nothing after).
        "> ```\n> `a.rs`\n> ```\n\nThen open `src/x.rs`.",
        // Math's fence.
        "$$\n`src/x.rs`\n$$",
        // Starting with a backtick, a line is no table's row; with a link,
        // it may be.
        "`src/x.rs`\n|---|",
        "`src/x.rs`\n---",
        "| a |\n|---|\n`src/x.rs` |",
        "a\n-\nb\n`src/x.rs`",
        // An indented line after it: its paragraph's after a link, not
        // after a backtick (as the parser reads them).
        "`src/x.rs` x\n\t```\n    y",
        "`src/x.rs` x\n2. y",
        "`src/x.rs` x\n-\n",
        // A bracket left open before it, a `]` before that aside.
        "a ][\t`src/x.rs`\n](u)",
        // A space and a tab: four columns in, indented code.
        " \t`src/x.rs`~~~",
        "- `src/x.rs`\n  |---|",
    ];
    for t in none {
        assert!(found(t).is_empty(), "{t:?}: {:?}", found(t));
        agrees(t);
    }
    // A fence in a list's item, followed to its close; past a fence that
    // may be in one, a block at column 0 after a blank line.
    for (t, want) in [
        ("1. Run:\n   ```sh\n   cargo build\n   ```\n2. Then `src/x.rs`", &["src/x.rs"][..]),
        ("- ```\n  `a.rs`\n  ```\n- `src/x.rs`", &["src/x.rs"]),
        ("2. a\n   ```\n   x\n   ```\n`src/x.rs`", &["src/x.rs"]),
        // Its list's next item (`2.`, as its `1.`): the fence is in it.
        ("1. a\n2. ```\n   x\n   ```\n3. `src/x.rs`", &["src/x.rs"]),
        // Indented code at the top: past it after a blank line.
        ("    ```\n\n`src/x.rs`", &["src/x.rs"]),
        // Text, not a fence or a table's row; lines closed.
        (". ~~~\n`src/x.rs`", &["src/x.rs"]),
        ("a-b\n`src/x.rs`", &["src/x.rs"]),
        ("a <b> c\n`src/x.rs`", &["src/x.rs"]),
        ("[a] b\n`src/x.rs`", &["src/x.rs"]),
        // A line 4 columns past the item's indent is its fence's text, not
        // its close; a text line neither.
        ("- ```\n      ```\n  x\n  `a.rs`\n  ```\n- `src/x.rs`", &["src/x.rs"]),
        // A tab after a space: to column 4, in the item's fence's reach.
        ("- a\n  \t```\n  `a.rs`\n  \t```\n- `src/x.rs`", &["src/x.rs"]),
        // Five spaces after a marker: the item's indent is 2 (its code).
        ("-     x\n  ```\n  `a.rs`\n  ```\n- `src/x.rs`", &["src/x.rs"]),
        // A heading after a line's first span is read alike.
        ("`src/x.rs` x\n# h", &["src/x.rs"]),
        // A marker's fence; then its item's text, its list's next.
        ("1. ```\n   x\n   ```\n   `a.rs`\n1. `src/x.rs`", &["a.rs", "src/x.rs"]),
        // An item whose text has dashes is no thematic break.
        ("- a --\n  ```\n  `a.rs`\n  ```\n- `src/x.rs`", &["src/x.rs"]),
        ("- a\n\n  ~~~\n  `a.rs`\n- `src/x.rs`", &["src/x.rs"]),
        ("> a\n```\n`a.rs`\n```\n\nThen open `src/x.rs`.", &["src/x.rs"]),
    ] {
        assert_eq!(found(t), want, "{t:?}");
        agrees(t);
    }
    // A line's first span, no table beside it.
    let t = "- `src/a.rs`: the store\n- `src/b.rs` too\n\n`src/c.rs` is new\nand `src/d.rs`\n# `src/e.rs`\n> `src/f.rs`";
    assert_eq!(found(t), ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs", "src/e.rs", "src/f.rs"]);
    agrees(t);
    // An escaped pipe parts no cells.
    let t = "| `a \\| b` `src/x.rs` |";
    assert_eq!(found(t), ["src/x.rs"]);
    agrees(t);
    // A table's own spans, each in its cell.
    let t = "| File | What |\n|---|---|\n| `src/a.rs` | the `x` |\n";
    assert_eq!(found(t), ["src/a.rs", "x"]);
    agrees(t);
}

#[test]
fn backticks_are_paired_in_one_pass() {
    // Every run a different length, none closed: each looked up once.
    let mut t = String::new();
    for n in 1..=400 {
        t.push_str(&"`".repeat(n));
        t.push(' ');
    }
    let t = t.repeat(4);
    assert!(t.len() > 300_000 / 2);
    let at = std::time::Instant::now();
    let _ = pairs(&t, 0..t.len());
    let math = t.replace('`', "$");
    let _ = pairs(&math, 0..math.len());
    assert!(at.elapsed() < std::time::Duration::from_secs(2), "{:?}", at.elapsed());
    // At the cap, looked for; past it, nothing is.
    let at_cap = format!("`a.rs`{}", " ".repeat(TEXT_MAX - 6));
    assert_eq!(found(&at_cap), ["a.rs"]);
    assert!(spans(&"`a.rs` ".repeat(TEXT_MAX / 7 + 1)).is_empty());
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
fn a_link_wraps_its_span_and_maps_find_through() {
    let text = "see `src/a.rs:3` and `b.rs` and `c.rs`";
    let s = spans(text);
    let w = link(text, &s, &[true, false, true]).expect("linked");
    assert_eq!(w.text, "see [`src/a.rs:3`](synaps-file:src/a.rs%3A3) and `b.rs` and [`c.rs`](synaps-file:c.rs)");
    // A match in a linked span: the same letters.
    let at = text.find("a.rs").unwrap();
    let r = w.map(at..at + 4);
    assert_eq!(&w.text[r], "a.rs");
    let at = text.find("and `b").unwrap();
    let r = w.map(at..at + 6);
    assert_eq!(&w.text[r], "and `b");
    // A match over a span's whole: its backticks, not the link's syntax.
    let at = text.find("`c.rs`").unwrap();
    assert_eq!(&w.text[w.map(at..at + 6)], "`c.rs`");
    assert_eq!(link(text, &s, &[false, false, false]), None);
    let many = "`a.rs` ".repeat(LINKS_MAX + 5);
    let s = spans(&many);
    let w = link(&many, &s, &vec![true; s.len()]).expect("linked");
    assert_eq!(w.text.matches(SCHEME).count(), LINKS_MAX);
}

// ── the parser agrees ────────────────────────────────────────────────

/// The inline code values in `text`'s tree, each with whether it is the
/// only child of a link to the desk's scheme; and its text nodes' words.
fn read(text: &str) -> (Vec<(String, bool)>, String) {
    fn walk(n: &Node, linked: bool, codes: &mut Vec<(String, bool)>, words: &mut String) {
        match n {
            Node::InlineCode(c) => codes.push((c.value.clone(), linked)),
            Node::Text(t) => words.push_str(&t.value),
            Node::Link(l) if l.url.starts_with(SCHEME) => {
                assert!(matches!(l.children.as_slice(), [Node::InlineCode(_)]), "a link of one span: {l:?}");
                for c in &l.children {
                    walk(c, true, codes, words);
                }
            }
            n => {
                for c in n.children().into_iter().flatten() {
                    walk(c, linked, codes, words);
                }
            }
        }
    }
    let root = markdown::to_mdast(text, &crate::md_tree::options()).expect("parsed");
    let (mut codes, mut words) = (Vec::new(), String::new());
    walk(&root, false, &mut codes, &mut words);
    (codes, words)
}

/// `text` with every span it finds linked, read as the parser reads it:
/// the same spans and words, the linked ones in their links.
fn agrees(text: &str) -> usize {
    check(text).unwrap_or_else(|e| panic!("{e}"))
}

/// [`agrees`], said: the spans linked, or how the parser read otherwise.
fn check(text: &str) -> Result<usize, String> {
    let s = spans(text);
    let on = vec![true; s.len()];
    let Some(w) = link(text, &s, &on) else { return Ok(0) };
    let (before, words) = read(text);
    let (after, linked_words) = read(&w.text);
    let codes = |c: &[(String, bool)]| c.iter().map(|c| c.0.clone()).collect::<Vec<_>>();
    if codes(&before) != codes(&after) {
        return Err(format!("the same code spans: {text:?} as {:?}", w.text));
    }
    if words != linked_words {
        return Err(format!("no words more: {text:?} as {:?}: {words:?} then {linked_words:?}", w.text));
    }
    let n = after.iter().filter(|c| c.1).count();
    if n != s.len().min(LINKS_MAX) {
        return Err(format!("each found span linked: {text:?} as {:?}", w.text));
    }
    Ok(n)
}

#[test]
fn the_parser_reads_each_fixture_as_written_with_its_links() {
    for t in [
        "see `src/a.rs` and `src/b.rs:12`.",
        "- one `a.rs`\n- two `b.rs`\n\n> `c.rs`",
        "| a | `b.rs` |\n|---|---|\n| `c.rs` | d |",
        "# `head.rs`\n\ntext `a.rs`(not a link) and *`em.rs`* and **`b.rs`**",
        "```\n`x.rs`\n```\nthen `a.rs` and $`m.rs`$",
        "x `y\n`a.rs` z",
        "[see `a.rs`](https://example.com) and `b.rs`",
        "a `b.rs`\nsetext `c.rs`\n===",
        "1. `a.rs`\n   `b.rs`\n2. `c.rs`",
        "<b>`a.rs`</b> and <`b.rs`>",
    ] {
        agrees(t);
    }
}

/// A corpus made from the pieces that pair, nest and break blocks: every
/// span found, linked, reads as written.
#[test]
fn the_parser_reads_a_generated_corpus_as_written_with_its_links() {
    const PIECES: [&str; 40] = [
        "`",
        "``",
        "a.rs",
        "src/b.rs:3",
        " ",
        "\n",
        "\n\n",
        "[",
        "]",
        "(",
        ")",
        "!",
        "<",
        ">",
        "\\",
        "```\n",
        "~~~\n",
        "    ",
        "- ",
        "> ",
        "|",
        "$",
        "*",
        "_",
        "x",
        "](u)",
        "1. ",
        "# ",
        "\t",
        "&amp;",
        "  ",
        "   ",
        "2. ",
        "* ",
        "$$\n",
        "  ```\n",
        "---\n",
        "|---|\n",
        "`src/c.rs`",
        "\\`",
    ];
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut cases, mut links, mut wrong) = (0, 0, Vec::new());
    for _ in 0..40_000 {
        let n = 1 + next() % 40;
        let t: String = (0..n).map(|_| PIECES[(next() % PIECES.len() as u64) as usize]).collect();
        match check(&t) {
            Ok(k) => {
                cases += usize::from(k > 0);
                links += k;
            }
            Err(e) => wrong.push(e),
        }
    }
    eprintln!("CORPUS 40000 texts, {cases} with links, {links} links");
    assert!(wrong.is_empty(), "{} read otherwise:\n{}", wrong.len(), wrong[..wrong.len().min(12)].join("\n"));
    assert!(cases > 2000, "the corpus links: {cases}");
}

// ── a row's links ────────────────────────────────────────────────────

#[test]
fn a_rows_links_are_found_again_only_when_its_text_or_the_wire_changes() {
    let mut l = Links::default();
    let text: SharedString = "see `a.rs` and `b.rs`".into();
    let asked = std::cell::Cell::new(0);
    let keys = std::cell::RefCell::new(vec!["a.rs"]);
    let is = |k: &str| {
        asked.set(asked.get() + 1);
        keys.borrow().contains(&k)
    };
    let first = l.linked(1, &text, "s", 1, is).expect("a.rs is a key");
    assert_eq!(&*first.text, "see [`a.rs`](synaps-file:a.rs) and `b.rs`");
    assert_eq!((l.scans.get(), asked.get()), (1, 2));
    // At rest: nothing looked for, nothing asked, the same text.
    for _ in 0..10 {
        let again = l.linked(1, &text, "s", 1, is).expect("kept");
        assert!(std::ptr::eq(again.text.as_ptr(), first.text.as_ptr()));
    }
    assert_eq!((l.scans.get(), asked.get()), (1, 2));
    // The wire changed, the keys didn't: asked, not made again.
    let again = l.linked(1, &text, "s", 2, is).expect("kept");
    assert!(std::ptr::eq(again.text.as_ptr(), first.text.as_ptr()));
    assert_eq!((l.scans.get(), asked.get()), (1, 4));
    // `b.rs` became a key: made again.
    keys.borrow_mut().push("b.rs");
    let both = l.linked(1, &text, "s", 3, is).expect("both");
    assert_eq!(both.text.matches(SCHEME).count(), 2);
    // Neither is now (its session's lineage replaced): no link.
    keys.borrow_mut().clear();
    assert!(l.linked(1, &text, "s", 4, is).is_none());
    // Another session's row with the same id and text: found anew.
    assert!(l.linked(1, &text, "t", 4, is).is_none());
    assert_eq!(l.scans.get(), 2);
    // Find reads the layer of the text as written, and only of it.
    keys.borrow_mut().push("a.rs");
    let _ = l.linked(1, &text, "t", 5, is);
    assert!(l.of(1, &text).is_some());
    assert!(l.of(1, "other").is_none());
}

#[test]
fn a_panes_links_are_bounded() {
    let mut l = Links::default();
    let text: SharedString = format!("`a.rs` {}", "x".repeat(64 * 1024)).into();
    for id in 0..(ROWS_MAX as u64 + 100) {
        let _ = l.linked(id, &text, "s", 1, |k| k == "a.rs");
        assert!(l.rows.len() <= ROWS_MAX && l.bytes <= LINKED_BYTES, "{} rows, {} B", l.rows.len(), l.bytes);
    }
    // The row drawn now is never the one let go.
    assert!(l.of(ROWS_MAX as u64 + 99, &text).is_some());
    // As many rows as the cap are all kept.
    let mut l = Links::default();
    let small: SharedString = "`a.rs`".into();
    for id in 0..ROWS_MAX as u64 {
        let _ = l.linked(id, &small, "s", 1, |k| k == "a.rs");
    }
    assert_eq!(l.rows.len(), ROWS_MAX);
    // Its bytes are its linked texts', a link made, let go, made again.
    let mut l = Links::default();
    for (wire, on) in [(1, true), (2, false), (3, true), (4, true), (5, false)] {
        let _ = l.linked(0, &small, "s", wire, |k| on && k == "a.rs");
        let held: usize = l.rows.values().map(|r| r.linked.as_ref().map_or(0, |k| k.text.len())).sum();
        assert_eq!(l.bytes, held, "wire {wire}");
    }
}
