//! [`super`]: the complexity pre-pass and the raw-HTML allowlist.

use super::*;

fn ok(text: &str) -> Assessment {
    assess(text).unwrap_or_else(|e| panic!("refused: {e:?}"))
}

fn deep(text: &str) -> (usize, usize) {
    match assess(text) {
        Err(Refusal::Deep { depth, bound }) => (depth, bound),
        r => panic!("not refused as deep: {r:?}"),
    }
}

fn rw(text: &str) -> String {
    rewrite(text).map_or_else(|| text.to_string(), |r| r.text)
}

/// Upstream #280's shape: an image whose label is `n` strong runs deep.
fn image_label(n: usize) -> String {
    format!("![{}cat{}](/image)", "**".repeat(n), "**".repeat(n))
}

// ── assess ────────────────────────────────────────────────────────────

#[test]
fn prose_lists_code_and_tables_pass() {
    let a = ok(
        "# Title\n\nSome *emphasis*, **strong**, `code` and [a link](https://x.y).\n\n- one\n- two\n  - nested\n\n> quote\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    );
    assert!(a.depth < 16 && a.bound < 16, "{a:?}");
    assert_eq!(a.lines, 14);
}

#[test]
fn a_source_over_render_max_is_refused_before_it_is_counted() {
    let big = "a".repeat(RENDER_MAX + 1);
    assert_eq!(assess(&big), Err(Refusal::Large(RENDER_MAX + 1)));
    assert!(assess(&"a".repeat(RENDER_MAX)).is_ok());
}

/// Upstream #280 at the cap renders; at twice the cap it is text.
#[test]
fn upstream_280_at_the_cap_passes_and_at_twice_the_cap_is_refused() {
    let at = ok(&image_label(AT_CAP_280));
    assert!(at.depth <= RENDER_DEPTH_MAX && at.depth + 2 > RENDER_DEPTH_MAX, "at the cap: {at:?}");
    let (depth, _) = deep(&image_label(TWICE_CAP_280));
    assert!(depth >= 2 * RENDER_DEPTH_MAX, "{depth}");
}

/// The nesting of #280's shape at the cap and at twice it
/// (`fuzz/markdown/corpus`).
pub(crate) const AT_CAP_280: usize = (RENDER_DEPTH_MAX - FRAME - 1) / 2;
pub(crate) const TWICE_CAP_280: usize = RENDER_DEPTH_MAX - 2;

#[test]
fn a_delimiter_run_of_n_counts_as_n_levels() {
    let a = ok(&format!("{}x{}", "*".repeat(20), "*".repeat(20)));
    assert_eq!(a.depth, 20 + FRAME);
    let a = ok(&format!("{}x{}", "_".repeat(10), "_".repeat(10)));
    assert_eq!(a.depth, 10 + FRAME);
}

#[test]
fn deep_block_quotes_lists_and_footnotes_are_refused() {
    deep(&format!("{}x", ">".repeat(RENDER_DEPTH_MAX)));
    deep(&format!("{}x", "- ".repeat(RENDER_DEPTH_MAX)));
    deep(&format!("{}x", "1. ".repeat(RENDER_DEPTH_MAX)));
    deep(&format!("{}x", "[^a]: ".repeat(RENDER_DEPTH_MAX)));
    // Nested by indentation, a marker a line.
    let list: String = (0..RENDER_DEPTH_MAX).map(|k| format!("{}- x\n", "  ".repeat(k))).collect();
    deep(&list);
    // Containers deep enough, under the cap.
    let a = ok(&format!("{}x", "> ".repeat(20)));
    assert!(a.depth >= 20, "{a:?}");
}

#[test]
fn nested_links_and_images_are_refused() {
    deep(&format!("{}x{}", "![".repeat(RENDER_DEPTH_MAX), "](y)".repeat(RENDER_DEPTH_MAX)));
    deep(&format!("{}x{}", "[".repeat(RENDER_DEPTH_MAX), "](y)".repeat(RENDER_DEPTH_MAX)));
}

/// What agents write is not refused: a tight list of bold labels, a long
/// paragraph of them, JSON and C and Python in fenced code without a blank
/// line, snake_case names.
#[test]
fn common_long_text_is_not_refused() {
    let labels: String = (0..400).map(|k| format!("- **Name {k}**: what it does, *briefly*\n")).collect();
    ok(&labels);
    // The bound is loose on a long block: 70 bold and italic pairs pass
    // (bound 3 × 70 / 2 + FRAME), 75 do not; 100 bold cells of a table
    // pass, 110 do not.
    let paragraph = |n: usize| (0..n).map(|k| format!("**w{k}** and *v{k}* ")).collect::<String>();
    ok(&paragraph(70));
    deep(&paragraph(75));
    let table = |n: usize| format!("| a | b |\n|---|---|\n{}", "| **x** | y |\n".repeat(n));
    ok(&table(100));
    deep(&table(110));
    let json = format!("```json\n{}\n```\n", (0..3000).map(|k| format!("[{k}, [\"a\", [\"b\"]]],")).collect::<Vec<_>>().join("\n"));
    ok(&json);
    let c = format!("```c\n{}```\n", "char **argv = *ptr; int *p = &x;\n".repeat(600));
    ok(&c);
    let py = format!("```python\n{}```\n", "def __init__(self, some_value, other_value): self.__dict__[some_name] = x\n".repeat(600));
    ok(&py);
    let snake: String = (0..2000).map(|k| format!("a_snake_case_name_{k} ")).collect();
    ok(&snake);
}

/// The model can be fooled: the rule of 3 leaves openers open that it
/// closed. The bound can't: `a*b` opens, `c**` can't close it (lengths
/// summing to 3), and the `d*` after `x` close them all, nested.
#[test]
fn the_bound_catches_nesting_the_model_misses() {
    let k = NEST_MAX + 8;
    let text = format!("{}x{}", "a*b c** ".repeat(k), " d*".repeat(k));
    let a = count(text.as_bytes());
    assert!(a.depth < RENDER_DEPTH_MAX, "the model is fooled: {a:?}");
    let (_, bound) = deep(&text);
    assert!(bound >= k, "{bound}");
}

#[test]
fn the_bound_is_never_under_the_model() {
    for text in [
        image_label(10),
        "*a **b *c* d** e*".to_string(),
        "[a [b [c](x)](y)](z)".to_string(),
        "> - > - *x* **y**\n> - > - [z](w)".to_string(),
        "`code *not* emphasis` *but this*".to_string(),
    ] {
        let a = count(text.as_bytes());
        assert!(a.bound >= a.depth, "{text:?}: {a:?}");
    }
}

#[test]
fn code_spans_and_escapes_close_nothing_in_the_model() {
    // A `*` in code or escaped is text: what opened stays open.
    let a = count(b"*a `*` b*");
    assert_eq!(a.depth, 1 + FRAME);
    let a = count(b"*a \\* b*");
    assert_eq!(a.depth, 1 + FRAME);
}

#[test]
fn inline_nesting_never_crosses_a_blank_line() {
    let half = format!("{}x", "*".repeat(40));
    let text = format!("{half}\n\n{half}\n\n{half}");
    let a = ok(&text);
    assert_eq!(a.depth, 40 + FRAME);
}

#[test]
fn too_many_nodes_are_refused() {
    let text = "[a](b) ".repeat(RENDER_NODES_MAX / 4);
    assert!(matches!(assess(&text), Err(Refusal::Nodes(_))), "{:?}", assess(&text).map(|a| a.nodes));
    let lines = "a\n".repeat(RENDER_NODES_MAX / 2 + 1);
    assert!(matches!(assess(&lines), Err(Refusal::Nodes(_))));
}

#[test]
fn counting_is_linear() {
    // A quarter megabyte of each worst shape counts in one pass (a
    // quadratic pass would take minutes here, even in release; a debug
    // build on a slow runner takes well under a second).
    for unit in ["*", "_a", "a*", "[", "]", "`", "<b>", "\\*", "- ", "> ", "a_b ", "**x** "] {
        let text = unit.repeat(RENDER_MAX / 4 / unit.len());
        let t = std::time::Instant::now();
        let _ = count(text.as_bytes());
        let _ = rewrite(&text);
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{unit:?}: {:?}", t.elapsed());
    }
}

#[test]
fn the_node_cap_is_inclusive() {
    // Each line is 2 nodes: 25,000 lines are the cap, one more is over it.
    let at = "a\n".repeat(RENDER_NODES_MAX / 2 - 1);
    assert_eq!(count(at.as_bytes()).nodes, RENDER_NODES_MAX);
    assert!(assess(&at).is_ok());
    let over = "a\n".repeat(RENDER_NODES_MAX / 2);
    assert_eq!(assess(&over), Err(Refusal::Nodes(RENDER_NODES_MAX + 2)));
}

#[test]
fn the_depth_caps_are_inclusive() {
    // `>` × n then text: n containers, the frame round them.
    let quotes = |n: usize| format!("{} x", ">".repeat(n));
    let at = quotes(RENDER_DEPTH_MAX - FRAME);
    assert_eq!(ok(&at).depth, RENDER_DEPTH_MAX);
    deep(&quotes(RENDER_DEPTH_MAX - FRAME + 1));
    // The bound's, with the model fooled (shallow).
    let fool = |k: usize| format!("{}x{}", "a*b c** ".repeat(k), " d*".repeat(k));
    let at = ok(&fool(NEST_MAX - FRAME));
    assert_eq!(at.bound, NEST_MAX, "{at:?}");
    let (depth, bound) = deep(&fool(NEST_MAX - FRAME + 1));
    assert!(depth < RENDER_DEPTH_MAX && bound == NEST_MAX + 1, "{depth} {bound}");
}

#[test]
fn a_list_level_counts_two_tree_levels() {
    // Its list and its item, three deep: six.
    assert_eq!(count(b"- x\n  - x\n    - x").depth, 6 + FRAME);
    assert_eq!(count(b"- - - x").depth, 6 + FRAME);
    assert_eq!(count(b"1. x").depth, 2 + FRAME);
    assert_eq!(count(b"> > x").depth, 2 + FRAME);
    assert_eq!(count(b"> x").depth, 1 + FRAME);
    assert_eq!(count(b"x").depth, FRAME);
}

#[test]
fn a_prefix_counts_markers_and_their_indentation() {
    let p = prefix(b"> - 1. [^a]: x");
    assert_eq!((p.markers, p.indent, p.end, p.list, p.levels), (4, 4, 13, true, 6));
    let p = prefix(b"    - x");
    assert_eq!((p.markers, p.indent, p.levels), (1, 5, 6));
    assert_eq!(prefix(b"\t- x").levels, 6);
    assert_eq!(prefix(b"   - x").levels, 4, "a column short of two: one level");
    assert_eq!(prefix(b"    1. x").levels, 6);
    assert_eq!(prefix(b"  1) x").levels, 4);
    let p = prefix(b"  >\t> x");
    assert_eq!((p.markers, p.indent, p.end, p.list), (2, 7, 6, false));
    assert_eq!(prefix(b"x"), Prefix::default());
    assert_eq!(prefix(b"10. x").markers, 1);
    assert_eq!(prefix(b"123456789) x").markers, 1);
    assert_eq!(prefix(b"1234567890. x").markers, 0, "at most 9 digits");
    assert_eq!(prefix(b"1.x").markers, 0);
    assert_eq!(prefix(b"-x").markers, 0);
    assert_eq!(prefix(b"-").markers, 1, "an empty item");
    assert_eq!(prefix(b"[^a] x").markers, 0);
    assert_eq!(prefix(b"[^a]x").markers, 0);
}

#[test]
fn a_line_starts_a_block_as_commonmark_reads_its_prefix() {
    use Start::*;
    for (line, start) in [
        (&b"- x"[..], Some(Item)),
        (b"+ x", Some(Item)),
        (b"* x", Some(Item)),
        (b"-\tx", Some(Item)),
        (b"1. x", Some(Item)),
        (b"1) x", Some(Item)),
        (b"2. x", None),
        (b"-x", None),
        (b"1.x", None),
        (b"- ", None),
        (b"   - x", Some(Item)),
        (b"    - x", None),
        (b"\t- x", None),
        (b"> - x", Some(Item)),
        (b">    - x", Some(Item)),
        (b">     - x", None),
        (b">\t- x", Some(Item)),
        (b">\t\t- x", None),
        (b"># x", Some(Heading)),
        (b"# x", Some(Heading)),
        (b"###### x", Some(Heading)),
        (b"####### x", None),
        (b"#x", None),
        (b"#", Some(Heading)),
        (b"#\tx", Some(Heading)),
        (b"#\r", Some(Heading)),
        (b"```", Some(Fence)),
        (b"~~~ rust", Some(Fence)),
        (b"``` a`b", None),
        (b"~~~ a`b", Some(Fence)),
        (b"$$", None),
        (b"plain", None),
        (b"", None),
    ] {
        assert_eq!(starts(line), start, "{:?}", String::from_utf8_lossy(line));
    }
}

#[test]
fn a_backtick_fence_has_no_backtick_in_its_info() {
    assert!(info_ok(b"```rust", (b'`', 3)));
    assert!(!info_ok(b"``` a`b", (b'`', 3)));
    assert!(info_ok(b"~~~ a`b", (b'~', 3)));
    assert!(!info_ok(b"  ```a`", (b'`', 3)));
    assert!(info_ok(b"  ````x", (b'`', 4)));
}

/// A fence at the top is code for both measures until its closing fence;
/// one in a container, for the model only.
#[test]
fn a_fence_is_code_until_it_closes() {
    let deep = format!("{}x{}", "*".repeat(100), "*".repeat(100));
    let a = count(format!("```\n{deep}\n```\n").as_bytes());
    assert!(a.depth < 10 && a.bound < 10, "{a:?}");
    let after = count(format!("```\nx\n```\n{deep}").as_bytes());
    assert!(after.depth >= 100, "closed: {after:?}");
    for open in ["```\nx\n    ```\n", "```\n> ```\n", "````\nx\n```\n", "~~~\nx\n```\n"] {
        let a = count(format!("{open}{deep}").as_bytes());
        assert!(a.depth < 10 && a.bound < 10, "{open:?} still open: {a:?}");
    }
    let a = count(format!("``` a`b\n{deep}").as_bytes());
    assert!(a.depth >= 100, "no fence: {a:?}");
    let a = count(format!("> ```\n> {deep}\n> ```").as_bytes());
    assert!(a.depth < 10 && a.bound >= 100, "in a quote: {a:?}");
}

/// A heading or a fence line is a block of its own: what is around it
/// does not pair across it.
#[test]
fn a_heading_or_a_fence_line_ends_a_block() {
    let half = format!("{}x", "*".repeat(30));
    let close = format!("y{}", "*".repeat(30));
    for mid in ["# h", "- item", "1. item", "```"] {
        let a = count(format!("{half}\n{mid}\n{close}").as_bytes());
        assert!(a.bound < 30, "{mid:?}: {a:?}");
    }
    let a = count(format!("{half}\nplain\n{close}").as_bytes());
    assert!(a.bound >= 30, "one paragraph: {a:?}");
}

/// The bound by brute force: every cut between bytes, each byte's part
/// (opener, closer) read off its own run, the cuts' sums of
/// min(opened before, closing after) per kind.
fn bound_by_cuts(b: &[u8], defs: bool) -> usize {
    let ws = |x: Option<&u8>| x.is_none_or(|x| x.is_ascii_whitespace());
    let role = |i: usize| -> Option<(usize, bool, bool)> {
        let c = b[i];
        let k = kind(c)?;
        if k == 3 {
            return Some((3, c == b'[', c == b']' && (defs || b.get(i + 1) == Some(&b'('))));
        }
        let s = (0..=i).rev().take_while(|&j| b[j] == c).last().unwrap_or(i);
        let e = (i..b.len()).take_while(|&j| b[j] == c).last().unwrap_or(i) + 1;
        let (before, after) = (s.checked_sub(1).map(|j| &b[j]), b.get(e));
        if c == b'_' && before.is_some_and(u8::is_ascii_alphanumeric) && after.is_some_and(u8::is_ascii_alphanumeric) {
            return None;
        }
        Some((k, !ws(after), !ws(before)))
    };
    let roles: Vec<_> = (0..b.len()).map(role).collect();
    (0..=b.len())
        .map(|x| {
            (0..4)
                .map(|k| {
                    let opened = roles[..x].iter().flatten().filter(|r| r.0 == k && r.1).count();
                    let closing = roles[x..].iter().flatten().filter(|r| r.0 == k && r.2).count();
                    opened.min(closing)
                })
                .sum::<usize>()
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn the_bound_is_the_best_cut() {
    let alphabet = b"*_~[]( a:\n";
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..4000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let len = (seed % 24) as usize;
        let text: Vec<u8> = (0..len).map(|k| alphabet[((seed >> (k % 8 * 8)) as usize + k * 7) % alphabet.len()]).collect();
        for defs in [false, true] {
            assert_eq!(bounded(&text, defs), bound_by_cuts(&text, defs), "{:?} defs {defs}", String::from_utf8_lossy(&text));
        }
    }
    // Shapes the generator may miss: long runs that both open and close.
    for text in [&b"a**b**c**d"[..], b"x***y***z", b"a_b_c", b"__a__", b"~~a~~", b"[[a](b)](c)", b"[[a]]", b"*a**b***c****d"] {
        for defs in [false, true] {
            assert_eq!(bounded(text, defs), bound_by_cuts(text, defs), "{:?}", String::from_utf8_lossy(text));
        }
    }
}

#[test]
fn each_kind_nests_on_its_own() {
    for (text, n) in [(&b"__a__"[..], 2), (b"~~a~~", 2), (b"**a**", 2), (b"a_b_c", 0), (b"[[a]]", 0), (b"[[a](b)](c)", 2)] {
        assert_eq!(count(text).bound, n + FRAME, "{:?}", String::from_utf8_lossy(text));
    }
    // A definition anywhere: any `]` may close.
    assert_eq!(count(b"[[a]]\n\n[a]: b").bound, 2 + FRAME);
    // Indentation alone is no container.
    assert_eq!(count(b"      x").depth, FRAME);
}

#[test]
fn a_delimiter_run_is_one_node_a_bracket_each() {
    assert_eq!(specials(b"***"), 2);
    assert_eq!(specials(b"*_*"), 6);
    assert_eq!(specials(b"**a**"), 4);
    assert_eq!(specials(b"[]"), 4);
    assert_eq!(specials(b"abc"), 0);
}

// ── rewrite ───────────────────────────────────────────────────────────

#[test]
fn text_without_tags_is_not_rewritten() {
    assert_eq!(rewrite("plain *text* with a < b and a > c"), None);
    assert_eq!(rewrite("no angle brackets at all"), None);
}

#[test]
fn br_is_a_hard_break() {
    assert_eq!(rw("a<br>b"), "a\\\nb");
    assert_eq!(rw("a<br/>b"), "a\\\nb");
    assert_eq!(rw("a<br />b"), "a\\\nb");
    assert_eq!(rw("a<BR>b"), "a\\\nb");
    assert_eq!(rw("a <br> b"), "a \\\nb");
    // At a line's end, its line ending is the break.
    assert_eq!(rw("a<br>\nb"), "a\\\nb");
    assert_eq!(rw("a<br>  \nb"), "a\\\nb");
    // Several are one.
    assert_eq!(rw("a<br><br>b"), "a\\\nb");
    assert_eq!(rw("a<br> <br>\nb"), "a\\\nb");
    // Nothing before it, or nothing after it in its block: nothing.
    assert_eq!(rw("<br>a"), "a");
    assert_eq!(rw("a<br>"), "a");
    assert_eq!(rw("a<br>\n\nb"), "a\n\nb");
    // In a quote or a list item the rest continues its paragraph.
    assert_eq!(rw("> a<br>b"), "> a\\\nb");
    assert_eq!(rw("- a<br>b"), "- a\\\nb");
}

#[test]
fn a_break_never_starts_a_block() {
    assert_eq!(rw("a<br>- b"), "a\\\n\\- b");
    assert_eq!(rw("a<br>* b"), "a\\\n\\* b");
    assert_eq!(rw("a<br># b"), "a\\\n\\# b");
    assert_eq!(rw("a<br>> b"), "a\\\n\\> b");
    assert_eq!(rw("a<br>1. b"), "a\\\n1\\. b");
    assert_eq!(rw("a<br>```"), "a\\\n\\```");
    assert_eq!(rw("a<br>==="), "a\\\n\\===");
    assert_eq!(rw("a<br>---"), "a\\\n\\---");
    // Emphasis is not a block: left as it is.
    assert_eq!(rw("a<br>*b*"), "a\\\n*b*");
}

#[test]
fn br_in_a_table_row_or_a_heading_is_a_space() {
    assert_eq!(rw("| a<br>b | c |\n|---|---|"), "| a b | c |\n|---|---|");
    assert_eq!(rw("# a<br>b"), "# a b");
}

#[test]
fn kbd_is_code() {
    assert_eq!(rw("press <kbd>Ctrl</kbd>+<kbd>C</kbd>"), "press `Ctrl`+`C`");
    assert_eq!(rw("<KBD>Esc</KBD>"), "`Esc`");
    // A backtick inside, or a space at an end, or nothing: the text.
    assert_eq!(rw("<kbd>a`b</kbd>"), "a`b");
    assert_eq!(rw("<kbd> a</kbd>"), " a");
    assert_eq!(rw("<kbd></kbd>x"), "x");
}

#[test]
fn bold_and_italic_are_emphasis() {
    assert_eq!(rw("<b>x</b>"), "**x**");
    assert_eq!(rw("<strong>x y</strong>"), "**x y**");
    assert_eq!(rw("<i>x</i> and <em>y</em>"), "*x* and *y*");
    assert_eq!(rw("in<b>side</b>word"), "in**side**word");
    assert_eq!(rw("<b><i>x</i></b>"), "***x***");
    // Not tight: the text.
    assert_eq!(rw("<b> x</b>"), " x");
    // Unpaired, crossed, or over two lines: as written.
    assert_eq!(rewrite("<b>x"), None);
    assert_eq!(rewrite("x</b>"), None);
    assert_eq!(rw("<b><i>x</b></i>"), "<b>*x</b>*");
    assert_eq!(rewrite("<b>x\ny</b>"), None);
}

#[test]
fn underline_sub_and_sup_are_plain_text() {
    assert_eq!(rw("<u>x</u>"), "x");
    assert_eq!(rw("H<sub>2</sub>O and x<sup>2</sup>"), "H2O and x2");
}

#[test]
fn details_go_and_a_summary_is_a_bold_line() {
    assert_eq!(rw("<details>\n<summary>More</summary>\n\nbody\n</details>"), "\n**More**\n\nbody\n");
    assert_eq!(rw("<details open><summary>More</summary>\nbody\n</details>"), "**More**\\\nbody\n");
    assert_eq!(rw("<summary>unclosed"), "unclosed");
}

#[test]
fn code_and_escapes_are_left_as_written() {
    assert_eq!(rewrite("use `<br>` here"), None);
    assert_eq!(rewrite("use ``a <b>x</b> `` here"), None);
    assert_eq!(rewrite("```\na<br>b\n```"), None);
    assert_eq!(rewrite("~~~html\n<b>x</b>\n~~~"), None);
    assert_eq!(rewrite("$$\n<b>x</b>\n$$"), None);
    assert_eq!(rewrite("    a<br>b"), None);
    assert_eq!(rewrite("a \\<br> b"), None);
    // A span over two lines of a paragraph.
    assert_eq!(rewrite("`a\n<br>` b"), None);
    // After the fence, tags again.
    assert_eq!(rw("```\n<b>x</b>\n```\n<b>y</b>"), "```\n<b>x</b>\n```\n**y**");
}

#[test]
fn every_other_tag_shows_as_written() {
    for text in [
        "<div>x</div>",
        "<img src=\"x.png\">",
        "<script>alert(1)</script>",
        "<a href=\"javascript:x\">y</a>",
        "<b class=\"x\">y</b>",
        "<br class=x>",
        "</br>",
        "<details closed>x",
        "<div></span><div></span><div></span>",
        "<!-- comment -->",
        "<![CDATA[x]]>",
        "<https://example.com>",
        "[x](<b>)",
    ] {
        assert_eq!(rewrite(text), None, "{text}");
    }
}

#[test]
fn a_range_of_the_source_maps_into_the_rewrite() {
    let src = "ab<br>cd <b>ef</b> gh";
    let r = rewrite(src).expect("rewritten");
    assert_eq!(r.text, "ab\\\ncd **ef** gh");
    let find = |s: &str| src.find(s).map(|i| i..i + s.len()).expect("in the source");
    for word in ["ab", "cd", "ef", "gh"] {
        assert_eq!(&r.text[r.map(find(word))], word, "{word}");
    }
    // A range over a change takes all of it.
    assert_eq!(&r.text[r.map(find("b<br>c"))], "b\\\nc");
    assert_eq!(&r.text[r.map(find("<b>ef</b>"))], "**ef**");
}

/// The characterisation's inputs: blocks made by a fixed generator from the
/// constructs the pre-pass reads (delimiter runs, brackets, code spans and
/// fences, escapes, punctuation and letters ASCII and not, containers, the
/// allowlist's tags and others), 1 to 40 pieces each.
fn golden_inputs() -> Vec<String> {
    const PIECES: &[&str] = &[
        "*",
        "**",
        "***",
        "_",
        "__",
        "~",
        "~~",
        "[",
        "]",
        "![",
        "](u)",
        "`",
        "``",
        "\\",
        "\\*",
        "a",
        "b",
        "é",
        "«",
        "»",
        "\"",
        ".",
        " ",
        "  ",
        "\n",
        "\n\n",
        "> ",
        ">",
        "- ",
        "* ",
        "1. ",
        "2) ",
        "   ",
        "    ",
        "```",
        "~~~",
        "```rust",
        "<b>",
        "</b>",
        "<i>",
        "</i>",
        "<br>",
        "<br/>",
        "<kbd>",
        "</kbd>",
        "<em>",
        "</em>",
        "<strong>",
        "</strong>",
        "<details>",
        "</details>",
        "<summary>",
        "</summary>",
        "<u>",
        "</u>",
        "<sub>",
        "</sub>",
        "<sup>",
        "</sup>",
        "<x>",
        "<B>",
        "<",
        ">",
        "|",
        "| a |",
        "|---|",
        "---",
        "# ",
        "\t",
        "[^1]: ",
        "&amp;",
        "😀",
        "x_y",
        "a*b",
    ];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    // And blocks made by hand where a branch turns on one byte: a fence's
    // indent, `<details open>`, a `<br/>` closed or not, a link
    // destination's `](<`, what a `<br>` leaves at a line's start.
    const MADE: &[&str] = &[
        " ```\n<b>x</b>\n ```",
        "  ```\n<b>x</b>",
        "   ~~~\n<i>x</i>\n~~~",
        "    ```\n<b>x</b>",
        "  $$\n<b>x</b>\n$$",
        "<details >x</details>",
        "<details open>x</details>",
        "<details  open >x</details>",
        "<details opener>x</details>",
        "<b open>x</b>",
        "</details open>",
        "a<br/>b",
        "a</br/>b",
        "a</br>b",
        "a<br />b",
        "](<b>x</b>",
        "[ab](<b>x</b>)",
        "[a](<b>x</b>)",
        "a<br>2024 b",
        "a<br>1. b",
        "a<br>1) b",
        "a<br>1.b",
        "a<br>12. b",
        "a<br>1234567890. b",
        "a<br>1\tb",
        "a<br>1.\tb",
        "a<br>1.",
        "a<br>- b",
        "a<br>-b",
        "a<br># b",
        "a<br>```",
        "a<br>---",
        "a<br>x",
    ];
    (0..1500)
        .map(|_| {
            let n = 1 + (next() % 40) as usize;
            (0..n).map(|_| PIECES[(next() % PIECES.len() as u64) as usize]).collect()
        })
        .chain(MADE.iter().map(|s| s.to_string()))
        .collect()
}

/// Every answer the pre-pass gives on `text`: the assessment and the
/// count, the rewrite and its map over the text's ranges, the model's and
/// the bound's nesting, its code spans, and each line's prefix and start.
fn answers(text: &str) -> String {
    let b = text.as_bytes();
    let rw = rewrite(text);
    let cuts: Vec<usize> = text.char_indices().map(|(i, _)| i).step_by(2).collect();
    let maps: Option<Vec<_>> = rw.as_ref().map(|r| cuts.iter().map(|&i| r.map(i..text.len())).collect());
    let lines: Vec<_> = text.split('\n').map(|l| (prefix(l.as_bytes()), starts(l.as_bytes()))).collect();
    format!(
        "{:?}|{:?}|{rw:?}|{maps:?}|{}|{}|{}|{:?}|{lines:?}",
        assess(text),
        count(b),
        modelled(b),
        bounded(b, false),
        bounded(b, true),
        code_spans(b)
    )
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, c| (h ^ u64::from(c)).wrapping_mul(0x100_0000_01b3))
}

const GOLDEN: &str = include_str!("md_prepass_golden.txt");

/// A characterisation, not a specification: every answer the pre-pass
/// gives on 1,533 blocks ([`golden_inputs`]), each hashed and
/// kept in `md_prepass_golden.txt`, as this code gives them. The tests
/// above say what the answers should be; this one holds every branch to
/// what it does (cargo-mutants), and names the first input whose answers
/// moved. A change meant is written again with `golden_write`.
#[test]
fn the_pre_pass_answers_as_it_did() {
    let want: Vec<(usize, u64)> = GOLDEN
        .lines()
        .filter_map(|l| {
            let (i, h) = l.trim().split_once(' ')?;
            Some((i.parse().ok()?, u64::from_str_radix(h, 16).ok()?))
        })
        .collect();
    let inputs = golden_inputs();
    assert_eq!(want.len(), inputs.len(), "md_prepass_golden.txt: one line an input");
    for ((i, h), text) in want.into_iter().zip(&inputs) {
        let got = answers(text);
        assert_eq!(fnv(&got), h, "input {i} {text:?}: {got}");
    }
}

/// Writes `md_prepass_golden.txt` from this code's answers.
#[test]
#[ignore = "writes md_prepass_golden.txt: run after a change meant"]
fn golden_write() {
    let out: String = golden_inputs().iter().enumerate().map(|(i, t)| format!("{i} {:016x}\n", fnv(&answers(t)))).collect();
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/md_prepass_golden.txt"), out).expect("written");
}

// ── Shady's review of #176 (P1-2, P1-3, P1-4): the early-out's model ────

/// `n` nested emphasis, one `*` a side a level.
fn one_to_one(n: usize) -> String {
    "*a ".repeat(n) + "x" + &" a*".repeat(n)
}

/// P1-3: the columns before a `>` or a footnote definition count as a
/// list's levels, as they do before a list marker: a line that continues
/// list items by indentation and then opens a quote is in all of them.
#[test]
fn indentation_before_a_quote_counts_its_lists() {
    let base = count(b"b").depth;
    assert_eq!(count(b"- a\n  > b").depth - base, 3, "list, item, quote");
    assert_eq!(prefix(b"  > b").levels, 3);
    assert_eq!(prefix(b"    [^a]: b").levels, 5);
    assert_eq!(prefix(b">     > b").levels, 6, "a quote, four columns (two lists), a quote");
}

/// P1-2a: a `$` fence's meta has no `$` (else the line is a paragraph):
/// what follows is not code.
#[test]
fn a_dollar_fence_has_no_dollar_in_its_meta() {
    assert!(!info_ok(b"$$ $", (b'$', 2)));
    assert!(!info_ok(b"$$ a$b", (b'$', 2)));
    assert!(info_ok(b"$$ tex", (b'$', 2)));
    assert!(assess(&format!("$$ $\n{}", one_to_one(70))).is_err(), "counted");
}

/// P1-2b: a fence indented past column 0 may be in a list item (it ends
/// with the item): not code for the bound.
#[test]
fn an_indented_fence_is_code_for_the_model_only() {
    let a = count(format!("- a\n  ```\n{}", one_to_one(120)).as_bytes());
    assert!(a.bound > NEST_MAX, "{a:?}");
    let a = count(format!("```\n{}", one_to_one(120)).as_bytes());
    assert!(a.bound < 10, "at column 0, code: {a:?}");
}

/// P1-4: a backslash escapes nothing in a code span, so `` `\` `` is a
/// whole one; what follows it is not in a span.
#[test]
fn a_backslash_in_a_code_span_escapes_nothing() {
    assert_eq!(code_spans(b"`\\` x"), vec![0..3]);
    assert!(count(format!("`\\` {} `", one_to_one(70)).as_bytes()).depth > RENDER_DEPTH_MAX);
}

/// A `www.` literal counts a link and its text once: not again inside a
/// longer run of `w`s, nor without its dot.
#[test]
fn a_www_literal_counts_once() {
    assert_eq!(specials(b"www.a"), 2);
    assert_eq!(specials(b"a www.b"), 2);
    assert_eq!(specials(b"wwww.a"), 0);
    assert_eq!(specials(b"www"), 0);
}

/// Shady's review of #176, round 3, P2-R3-1: a paragraph of close-only
/// emphasis runs at the node cap passes every other cap, and its parse
/// walks each run back to the first (312 million steps, about 0.6 s).
#[test]
fn close_only_runs_at_the_node_cap_are_refused_for_their_walk() {
    let text = "a* ".repeat(24_999);
    assert_eq!(count(text.as_bytes()).nodes, RENDER_NODES_MAX, "at the node cap");
    assert_eq!(assess(&text), Err(Refusal::Walk(24_999 * 24_999)));
}

/// A block of 2,000 runs is at [`WALK_MAX`] and measured; one more is over.
#[test]
fn a_block_at_the_walk_cap_is_measured() {
    assert_eq!(WALK_MAX, 2_000 * 2_000);
    assert_eq!(ok(&"a* ".repeat(2_000)).walk, WALK_MAX);
    assert_eq!(assess(&"a* ".repeat(2_001)), Err(Refusal::Walk(2_001 * 2_001)));
}

/// The walk is counted a block at a time: two paragraphs of 1,400
/// close-only runs are measured; the same with no blank line between, one
/// paragraph, is over. A closing run is tried a marker at a time and walks
/// back over runs, each once; one that can't close (after whitespace, or
/// `_` in a word) isn't tried.
#[test]
fn the_walk_is_counted_a_block_at_a_time() {
    let half = "a* ".repeat(1_400);
    assert_eq!(ok(&format!("{half}\n\n{half}")).walk, 2 * 1_400 * 1_400);
    assert_eq!(assess(&format!("{half}\n{half}")), Err(Refusal::Walk(2_800 * 2_800)));
    assert_eq!(ok("a** b_ c~~ d").walk, (2 + 1 + 2) * 3);
    assert_eq!(ok("# a*\n- b* c*\n").walk, 1 + 2 * 2);
    assert_eq!(ok("*a _b snake_case").walk, 0, "openers and a word's _ walk nothing");
    let snake: String = (0..2000).map(|k| format!("a_snake_case_name_{k} ")).collect();
    assert_eq!(ok(&format!("{snake}x*")).walk, 8001, "a closer walks back over a word's _");
}
