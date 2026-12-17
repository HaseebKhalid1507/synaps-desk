//! The converter's gates (file-viewer DESIGN §7.2, option A's *The
//! converter*): each rule as written; an escaping fuzz (any text, in a
//! paragraph, a heading, a cell and a link's text, reads back as itself and
//! as nothing else); a round-trip fuzz (what P0's parser reads back is the
//! converter's own model of what it wrote); destinations through `Link::of`;
//! table code; the corpus; the writer's bound and the reservation.

use markdown::mdast::{AlignKind, Node};

use super::*;
use crate::html_tree::parse;
use crate::md_prepass;
use crate::md_tree;
use crate::render_policy::Link;

fn md(html: &str) -> String {
    convert(&parse(html)).expect("converted")
}

/// What P0's parser reads back from `text`.
fn mdast(text: &str) -> Node {
    markdown::to_mdast(text, &md_tree::options()).expect("parsed")
}

fn inline(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(&t.value),
            Node::Strong(s) => {
                out.push_str("⟨s⟩");
                inline(&s.children, out);
                out.push_str("⟨/s⟩");
            }
            Node::Emphasis(e) => {
                out.push_str("⟨e⟩");
                inline(&e.children, out);
                out.push_str("⟨/e⟩");
            }
            Node::InlineCode(c) => out.push_str(&format!("⟨c⟩{}⟨/c⟩", c.value)),
            Node::Link(l) => {
                out.push_str("⟨a⟩");
                inline(&l.children, out);
                out.push_str(&format!("⟨/a {}⟩", l.url));
            }
            Node::Image(i) => out.push_str(&format!("⟨img {}⟩{}⟨/img⟩", i.url, i.alt)),
            Node::Break(_) => out.push('↵'),
            other => out.push_str(&format!("⟨?{other:?}⟩")),
        }
    }
}

/// The model of what the parser read (the converter's notation).
fn model_of(n: &Node, depth: usize, out: &mut Vec<String>) {
    let pad = "  ".repeat(depth);
    let leaf = |children: &[Node]| {
        let mut s = String::new();
        inline(children, &mut s);
        normal(&s)
    };
    match n {
        Node::Root(r) => r.children.iter().for_each(|c| model_of(c, depth, out)),
        Node::Blockquote(q) => {
            out.push(format!("{pad}quote"));
            q.children.iter().for_each(|c| model_of(c, depth + 1, out));
        }
        Node::List(l) => {
            out.push(if l.ordered { format!("{pad}list {}", l.start.unwrap_or(1)) } else { format!("{pad}list") });
            l.children.iter().for_each(|c| model_of(c, depth + 1, out));
        }
        Node::ListItem(i) => {
            out.push(format!("{pad}item"));
            i.children.iter().for_each(|c| model_of(c, depth + 1, out));
        }
        Node::Paragraph(p) => out.push(format!("{pad}p: {}", leaf(&p.children))),
        Node::Heading(h) => out.push(format!("{pad}h{}: {}", h.depth, leaf(&h.children))),
        Node::Code(c) => out.push(format!("{pad}code {}: {}", c.lang.as_deref().unwrap_or(""), c.value.replace('\n', "⏎"))),
        Node::ThematicBreak(_) => out.push(format!("{pad}hr")),
        Node::Table(t) => {
            let aligns: Vec<&str> = t
                .align
                .iter()
                .map(|a| match a {
                    AlignKind::Left => ":---",
                    AlignKind::Right => "---:",
                    AlignKind::Center => ":---:",
                    AlignKind::None => "---",
                })
                .collect();
            out.push(format!("{pad}table: {}", aligns.join(" ")));
            for row in &t.children {
                out.push(format!("{pad}  row"));
                for cell in row.children().into_iter().flatten() {
                    out.push(format!("{pad}    cell: {}", leaf(cell.children().map_or(&[], |c| c))));
                }
            }
        }
        other => out.push(format!("{pad}?{other:?}")),
    }
}

fn read_back(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    model_of(&mdast(text), 0, &mut out);
    out
}

/// `html` converted: what P0's parser reads back is the converter's model,
/// the allowlist changes nothing, and P0's plan takes it (or refuses it
/// only over a cap of its own).
fn round_trip(html: &str) -> Result<(), String> {
    let (text, model) = match convert_with(&parse(html), true) {
        Ok(x) => x,
        Err(Refused::Long) => return Ok(()),
        Err(e) => return Err(format!("{html:?}: {e:?}")),
    };
    if md_prepass::rewrite(&text).is_some() {
        return Err(format!("{html:?}: the allowlist rewrote {text:?}"));
    }
    let back = read_back(&text);
    if back != model {
        return Err(format!("{html:?}\n--- markdown\n{text}\n--- model\n{}\n--- read back\n{}", model.join("\n"), back.join("\n")));
    }
    Ok(())
}

#[test]
fn each_rule_as_written() {
    let cases: &[(&str, &str)] = &[
        // Blocks and text.
        ("<p>a</p><p>b</p>", "a\n\nb\n"),
        ("<p>  a \n\t b  </p>", "a b\n"),
        ("a<div>b</div>c", "a\n\nb\n\nc\n"),
        (
            "<p>*a* _b_ [c](d) # 1. &lt;x&gt; &amp; \\ | ~ $ ` @ www.x.y</p>",
            "\\*a\\* \\_b\\_ \\[c\\]\\(d\\) \\# 1\\. \\<x\\> \\& \\\\ \\| \\~ \\$ \\` \\@ www\\.x\\.y\n",
        ),
        ("<p>a\u{1}b\u{7f}c</p>", "abc\n"),
        ("<p>é “x” 😀</p>", "é “x” 😀\n"),
        // Emphasis.
        ("<b>a</b>", "**a**\n"),
        ("<p><b> a </b>b</p>", "**a** b\n"),
        ("x<b>a</b>y", "x**a**y\n"),
        ("<b>(a)</b>x", "\\(a\\)x\n"),
        ("x <b>(a)</b> y", "x **\\(a\\)** y\n"),
        ("<b>a</b><b>b</b>", "**ab**\n"),
        ("<b>a<strong>b</strong></b>", "**ab**\n"),
        ("<b><i>a</i></b>", "***a***\n"),
        ("<i><b>a</b></i>", "*a*\n"),
        ("<b>a</b><i>b</i>", "**a**b\n"),
        ("<b></b>x<i> </i>", "x\n"),
        ("<em>a</em> <i>b</i>", "*a* *b*\n"),
        // Code.
        ("<code>a`b</code>", "`` a`b ``\n"),
        ("<p>x<kbd>Ctrl</kbd>y</p>", "x` Ctrl `y\n"),
        ("<code>  a  b </code>", "` a b `\n"),
        ("<code><b>a</b> <script>x</script>&lt;b&gt;</code>", "` a <b> `\n"),
        ("<code>`</code><code>b</code>", "`` `b ``\n"),
        ("<code>a</code> <code>b</code>", "` a ` ` b `\n"),
        ("x`<code>a</code>`", "x\\`` a `\\`\n"),
        ("<b><code>a</code></b><code>b</code>", "**` a `** ` b `\n"),
        ("<code>a</code><b><code>b</code></b>", "` a ` **` b `**\n"),
        ("x<i><code>a</code></i><code>b</code>y", "x` a ` ` b `y\n"),
        // Links and images.
        ("<a href=\"http://x/(y)\">t</a>", "[t](http\\:\\/\\/x\\/\\(y\\))\n"),
        ("<a href=\"a b\">t</a>", "[t](<a b>)\n"),
        ("<a href=\"\">t</a>", "[t](<>)\n"),
        ("<a href=\"x\"></a>", "[x](x)\n"),
        ("<a href=\" \tx\ny \">t</a>", "[t](xy)\n"),
        ("<a href=\"Details  OPEN\">t</a>", "t\n"),
        ("<a href=\"a&#1;b\">t</a>", "t\n"),
        ("<a>t</a>", "t\n"),
        ("<a href=x>a<a href=y>b</a></a>", "[a](x)[b](y)\n"),
        ("<a href=x>a<span><a href=y>b</a></span></a>", "[a](x)[b](y)\n"),
        ("<img src=\"a.png\" alt=\"A *b*\">", "![A \\*b\\*](a\\.png)\n"),
        ("<img alt=\"no source\">", "no source\n"),
        ("<a href=x><img src=y alt=z></a>", "[![z](y)](x)\n"),
        // Breaks.
        ("<p>a<br>b</p>", "a\\\nb\n"),
        ("<p><br>a<br></p>", "a\n"),
        ("<p>a <br> b</p>", "a\\\nb\n"),
        ("<p><b>a<br></b>b</p>", "**a**\\\nb\n"),
        ("<h1>a<br>b</h1>", "# a b\n"),
        // Headings and rules.
        ("<h2>a</h2>", "## a\n"),
        ("<h3></h3>", "###\n"),
        ("<h1>a<p>b</p></h1>", "# a b\n"),
        ("<hr>", "***\n"),
        // Quotes and lists.
        ("<blockquote><p>a</p><p>b</p></blockquote>", "> a\n>\n> b\n"),
        ("<blockquote></blockquote><blockquote> </blockquote>x", "x\n"),
        ("<ul><li>a</li><li>b</li></ul>", "- a\n\n- b\n"),
        ("<ol start=3><li>a</li><li>b</li></ol>", "3. a\n\n4. b\n"),
        ("<ol start=999999999><li>a</li><li>b</li></ol>", "999999999. a\n\n999999999. b\n"),
        ("<ol start=1000000000><li>a</li></ol>", "1. a\n"),
        ("<ol start=x><li>a</li></ol>", "1. a\n"),
        ("<ul><li><ul><li>a</li></ul></li></ul>", "-\n  - a\n"),
        ("<ul><li>a<p>b</p></li></ul>", "- a\n\n  b\n"),
        ("<ul><li>a</li></ul><ul><li>b</li></ul>", "- a\n\n+ b\n"),
        ("<ol><li>a</li></ol><ol><li>b</li></ol>", "1. a\n\n1) b\n"),
        ("<ul><li></li></ul>", "-\n"),
        ("<li>a</li>", "- a\n"),
        ("<blockquote><ul><li>a<blockquote>b</blockquote></li></ul></blockquote>", "> - a\n>\n>   > b\n"),
        ("<ul><li>a<table><tr><td><li>b</td></tr></table></li></ul>", "- a\n\n  |  |\n  | --- |\n  | b |\n"),
        ("<ul><li>a<blockquote><span><li>b</span></blockquote></ul>", "- a\n\n  > - b\n"),
        // Code blocks.
        ("<pre><code class=\"language-rust\">fn x() {\n  `a`\n}</code></pre>", "```rust\nfn x() {\n  `a`\n}\n```\n"),
        ("<pre>```\nx  \n</pre>", "````\n```\nx  \n````\n"),
        ("<pre></pre>", "```\n```\n"),
        ("<pre><code class=\"language-a`b x\">y</code></pre>", "```\ny\n```\n"),
        ("<ul><li><pre>a\n\nb</pre></li></ul>", "- ```\n  a\n\n  b\n  ```\n"),
        // Tables.
        ("<table><tr><th>a</th><th align=right>b</th></tr><tr><td>1</td></tr></table>", "| a | b |\n| --- | ---: |\n| 1 |  |\n"),
        ("<table><tr><td align=center>x</td></tr></table>", "|  |\n| :---: |\n| x |\n"),
        ("<table><caption>c</caption><tr><td>x<br>y<p>z</p></td></tr></table>", "c\n\n|  |\n| --- |\n| x y z |\n"),
        (
            "<table><tr><td><code>a|b</code></td><td><code>a\\|b</code></td></tr></table>",
            "|  |  |\n| --- | --- |\n| ` a\\|b ` | a\\\\\\|b |\n",
        ),
        ("<table></table>", ""),
        // Dropped; transparent; D13's.
        ("<script>x</script><style>y</style><p>z<!-- c --></p>", "z\n"),
        ("<p>a<svg><text>b</text></svg>c<math><mi>d</mi></math></p>", "ac\n"),
        ("<p>a<input value=b><select><option>c</select><button>d</button></p>", "ad\n"),
        ("<p><u>a</u><sub>b</sub><sup>c</sup><mark>d</mark><span style=color:red>e</span></p>", "abcde\n"),
        ("<details><summary>s</summary>t</details>", "**s**\n\nt\n"),
        ("<dl><dt>a</dt><dd>b</dd></dl>", "**a**\n\nb\n"),
    ];
    let mut bad = Vec::new();
    for (html, want) in cases {
        let got = md(html);
        if got != *want {
            bad.push(format!("{html:?}\n  got  {got:?}\n  want {want:?}"));
        }
        if let Err(e) = round_trip(html) {
            bad.push(e);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A tree over a cap is not written; past [`HTML_MD_MAX`] the walk stops.
#[test]
fn the_writer_is_bounded() {
    let over = parse(&"<div>".repeat(200));
    assert!(matches!(convert(&over), Err(Refused::Over(_))));
    // A byte under the cap with its newline, then one over.
    for (n, ok) in [(HTML_MD_MAX - 1, true), (HTML_MD_MAX, false)] {
        assert_eq!(convert(&parse(&format!("<p>{}", "x".repeat(n)))).is_ok(), ok, "{n}");
    }
    // Punctuation doubles; breaks, prefixes, cells and code fences count.
    assert_eq!(convert(&parse(&format!("<p>{}", ".".repeat(HTML_MD_MAX / 2)))), Err(Refused::Long));
    assert_eq!(convert(&parse(&format!("<pre>{}</pre>", "\n".repeat(HTML_MD_MAX)))), Err(Refused::Long));
    let deep = format!("{}<pre>{}</pre>", "<blockquote>".repeat(100), "x\n".repeat(3000));
    assert_eq!(convert(&parse(&deep)), Err(Refused::Long));
    let cells = format!("<table>{}</table>", "<tr><td>x</td></tr>".repeat(5_000));
    assert!(convert(&parse(&cells)).is_ok());
}

// ── fuzz ───────────────────────────────────────────────────────────

struct Rng(u64);

impl Rng {
    fn next(&mut self, m: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % m as u64) as usize
    }
}

/// HTML for `s`: `&`, `<` and `>` as references.
fn html_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

const ALPHABET: &[&str] = &[
    "!",
    "\"",
    "#",
    "$",
    "%",
    "&",
    "'",
    "(",
    ")",
    "*",
    "+",
    ",",
    "-",
    ".",
    "/",
    ":",
    ";",
    "<",
    "=",
    ">",
    "?",
    "@",
    "[",
    "\\",
    "]",
    "^",
    "_",
    "`",
    "{",
    "|",
    "}",
    "~",
    "a",
    "b",
    "1",
    "0",
    " ",
    "  ",
    "\t",
    "\n",
    "é",
    "\u{a0}",
    "“",
    "€",
    "😀",
    "\u{2028}",
    "©",
    "www.",
    "http://",
    "a@b.c",
    "**",
    "1.",
    "- ",
    "> ",
    "#",
    "```",
    "~~~",
    "---",
    "===",
    "|",
    "<b>",
    "</b>",
    "<br>",
    "<kbd>",
    "&amp;",
    "&#1;",
    "x_",
    "_x",
    "\\*",
    "$$",
    "[^1]",
    "<http://x>",
];

fn random_text(r: &mut Rng) -> String {
    (0..1 + r.next(24)).map(|_| ALPHABET[r.next(ALPHABET.len())]).collect()
}

/// Any text, in a paragraph, a heading, a cell and a link's text, reads
/// back as itself, whitespace collapsed, and as no other construct.
#[test]
fn text_reads_back_as_itself() {
    let mut r = Rng(0x5eed);
    let mut bad = Vec::new();
    for run in 0..4000 {
        let s = random_text(&mut r);
        let want = collapse(&s);
        let h = html_text(&s);
        for (place, html) in [
            ("p", format!("<p>{h}</p>")),
            ("h2", format!("<h2>{h}</h2>")),
            ("cell", format!("<table><tr><td>{h}</td></tr></table>")),
            ("link", format!("<p><a href=x>{h}</a></p>")),
        ] {
            let text = md(&html);
            let back = read_back(&text);
            let expect = match place {
                _ if want.is_empty() && place == "p" => vec![],
                "p" => vec![format!("p: {want}")],
                "h2" => vec![format!("h2: {want}")],
                "cell" => vec!["table: ---".into(), "  row".into(), "    cell: ".into(), "  row".into(), format!("    cell: {want}")],
                _ => vec![format!("p: ⟨a⟩{}⟨/a x⟩", if want.is_empty() { "x" } else { &want })],
            };
            if back != expect {
                bad.push(format!("run {run} {place}: {s:?}\n  {text:?}\n  {back:?}"));
            }
        }
        if bad.len() > 8 {
            break;
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Random trees: what P0's parser reads back is the converter's model.
#[test]
fn what_is_read_back_is_what_was_meant() {
    const WORDS: &[&str] = &[
        "<p>",
        "</p>",
        "<div>",
        "</div>",
        "<b>",
        "</b>",
        "<strong>",
        "</strong>",
        "<i>",
        "</i>",
        "<em>",
        "</em>",
        "<code>",
        "</code>",
        "<kbd>",
        "</kbd>",
        "<a href=\"http://x/y?a=1&amp;b=(2)\">",
        "<a href=\"a b\">",
        "<a href=\"\">",
        "<a href=rel/p.md>",
        "</a>",
        "<img src=i.png alt=\"a *b*\">",
        "<img src=\"\" alt=x>",
        "<br>",
        "<ul>",
        "</ul>",
        "<ol start=7>",
        "<ol>",
        "</ol>",
        "<li>",
        "</li>",
        "<blockquote>",
        "</blockquote>",
        "<h1>",
        "</h1>",
        "<h3>",
        "</h3>",
        "<pre>",
        "</pre>",
        "<pre><code class=language-rust>",
        "</code></pre>",
        "<hr>",
        "<table>",
        "</table>",
        "<tr>",
        "</tr>",
        "<td>",
        "</td>",
        "<th>",
        "</th>",
        "<td align=right>",
        "<caption>",
        "</caption>",
        "<dl>",
        "<dt>",
        "</dt>",
        "<dd>",
        "</dd>",
        "<details>",
        "<summary>",
        "</summary>",
        "</details>",
        "<span>",
        "</span>",
        "<u>",
        "</u>",
        "<script>x</script>",
        "<svg><b>y</b></svg>",
        " ",
        "\n",
        "a",
        "b c",
        "(x)",
        "*",
        "_",
        "`",
        "|",
        "\\",
        "#",
        "1.",
        "-",
        ">",
        "&lt;b&gt;",
        "&amp;",
        "www.x.y",
        "é",
        "“q”",
        "~",
        "$",
        "[",
        "]",
        "!",
    ];
    let mut r = Rng(0xc0de);
    let mut bad = Vec::new();
    for _ in 0..3000 {
        let html: String = (0..1 + r.next(60)).map(|_| WORDS[r.next(WORDS.len())]).collect();
        if let Err(e) = round_trip(&html) {
            bad.push(e);
            if bad.len() > 4 {
                break;
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

/// Destinations: the URL P0's parser reads is the preprocessed value, and
/// `Link::of` resolves it as it resolves the original.
#[test]
fn destinations_read_back_as_written() {
    let fixtures = [
        "&amp;amp;",
        "http://x/a\\b",
        "http://[::1]:8080/p",
        "https://x/a b",
        "x/(y)",
        "x)",
        "(",
        "<x>",
        "a\\",
        "\\",
        "%20",
        "&#x26;",
        "javascript:alert(1)",
        "mailto:a@b",
        "file:///etc/passwd",
        "../rel/path.md",
        "/abs/path.rs",
        "C:\\x\\y",
        "#frag",
        " \t http://x/\n ",
        "br",
        "kbd x",
        "details",
        "summary open",
        "details\u{a0}open",
        "*a*",
        "`x`",
        "[a](b)",
        "é😀",
    ];
    let mut bad = Vec::new();
    for v in fixtures {
        let quoted = v.replace('"', "&quot;");
        let raw = parse(&format!("<a href=\"{quoted}\">t</a>"));
        let value = raw
            .nodes
            .iter()
            .find_map(|n| match &n.data {
                Data::Element(e) if &*e.name.local == "a" => attr(e, &local_name!("href")).map(str::to_string),
                _ => None,
            })
            .expect("the href");
        let want = preprocess(&value);
        for html in [format!("<a href=\"{quoted}\">t</a>"), format!("<img src=\"{quoted}\" alt=t>")] {
            let text = md(&html);
            let back = read_back(&text);
            let url = back.first().and_then(|l| l.split(['⟨', '⟩']).find_map(|p| p.strip_prefix("/a ").or_else(|| p.strip_prefix("img "))));
            if url != Some(want.as_str()) {
                bad.push(format!("{v:?} in {html:?}: {text:?} reads {back:?}, want {want:?}"));
                continue;
            }
            if Link::of(&want) != Link::of(&value) {
                bad.push(format!("{v:?}: Link::of differs: {:?} vs {:?}", Link::of(&want), Link::of(&value)));
            }
        }
    }
    // Unwritable: the element's text alone.
    for v in ["details open", "a\u{1}b", "a\u{7f}b"] {
        assert_eq!(md(&format!("<a href=\"{v}\">t</a>")), "t\n", "{v:?}");
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Table code: `|`, `\|`, `\\|` and a trailing `\` in a cell's code read
/// back as code or as text, and never split a cell.
#[test]
fn table_code_never_splits_a_cell() {
    for v in ["|", "a|b", "\\|", "a\\|b", "\\\\|", "a\\", "\\", "||", "`|`", "a | b"] {
        let html = format!("<table><tr><td>[<code>{}</code>]</td><td>z</td></tr></table>", html_text(v));
        let text = md(&html);
        let back = read_back(&text);
        let code = format!("    cell: [⟨c⟩{v}⟨/c⟩]");
        let plain = format!("    cell: [{v}]");
        assert_eq!(back.len(), 7, "{v:?}: {text:?} {back:?}");
        assert!(back[5] == code || back[5] == plain, "{v:?}: {text:?} {back:?}");
        assert_eq!(back[6], "    cell: z", "{v:?}: {text:?}");
    }
}

/// The corpus (read as HTML), and the hostile trees at the caps: written
/// within the bound, the allowlist changing nothing, read back as meant.
#[test]
fn the_corpus_converts() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/markdown/corpus");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("the corpus").map(|e| e.expect("an entry").path()).collect();
    files.sort();
    let mut bad = Vec::new();
    let mut written = 0;
    for f in &files {
        let text = String::from_utf8_lossy(&std::fs::read(f).expect("read")).into_owned();
        if parse(&text).over().is_some() {
            continue;
        }
        written += 1;
        if let Err(e) = round_trip(&text) {
            bad.push(format!("{}: {}", f.display(), e.chars().take(600).collect::<String>()));
        }
    }
    eprintln!("corpus: {written} of {} written", files.len());
    assert!(bad.is_empty(), "{} differ:\n{}", bad.len(), bad.join("\n\n"));
}

/// No recursion: the deepest trees the arena builds, of each container,
/// convert (P0 may then refuse them as too deep for it).
#[test]
fn the_deepest_trees_convert() {
    for (head, unit) in
        [("", "<div>"), ("", "<blockquote>"), ("", "<ul><li>"), ("", "<b><i>"), ("", "<table><tr><td>"), ("<a href=x>", "<span>")]
    {
        // The most units the arena takes (a table's implied `tbody` is a
        // level more than its tags).
        let a = (1..crate::html_tree::HTML_DEPTH_MAX)
            .rev()
            .map(|n| parse(&format!("{head}{}x", unit.repeat(n))))
            .find(|a| a.over().is_none())
            .expect(unit);
        assert!(a.live().depth > crate::html_tree::HTML_DEPTH_MAX - 8, "{unit}: {}", a.live().depth);
        let out = convert(&a).expect(unit);
        assert!(out.contains('x'), "{unit}: {out:?}");
    }
}

/// Allocator witness: a conversion's peak, counted strictly, stays within
/// [`reserve`] at the writer's bound and the node cap.
#[test]
fn the_conversion_holds_within_its_reservation() {
    crate::heap::mine();
    let n = HTML_NODES_MAX - 8;
    let inputs: Vec<(&str, String)> = vec![
        ("text", format!("<p>{}", "words and words ".repeat(HTML_MD_MAX / 20))),
        ("punctuation", format!("<p>{}", "(.)".repeat(HTML_MD_MAX / 7))),
        ("spans", format!("<p>{}", "<b>a</b> <i>b</i> ".repeat(n / 6))),
        ("touching spans", format!("<p>{}", "<b>a</b><i>b</i>".repeat(n / 4))),
        ("breaks", format!("<p>{}", "a<br>".repeat(n / 2))),
        ("code", format!("<p>{}", "<code>`|`</code>".repeat(n / 2))),
        ("pre", format!("<pre>{}</pre>", "``x\n".repeat(HTML_MD_MAX / 6))),
        ("cells", format!("<table>{}</table>", "<tr><td>a</td><td>b|c</td></tr>".repeat(n / 6))),
        ("links", format!("<p>{}", "<a href=\"http://x/(y)\">t</a>".repeat(n / 2))),
        ("lists", format!("<ul>{}</ul>", "<li>a".repeat(n / 2))),
        ("quotes", format!("{}x", "<blockquote>".repeat(120))),
        // Values copied only once their room is checked; one over refused.
        ("a long href", format!("<a href=\"{}\">t</a>", "(".repeat(HTML_MD_MAX / 4 - 8))),
        ("a long alt", format!("<img src=x alt=\"{}\">", ".".repeat(HTML_MD_MAX / 4 - 8))),
        ("a long align", format!("<table><tr><td align=\"{}\">a</table>", "r".repeat(900_000))),
        ("a long class", format!("<pre><code class=\"{}\">x</code></pre>", "language-".repeat(90_000))),
        ("an href over", format!("<a href=\"{}\">t</a>", "x".repeat(HTML_MD_MAX))),
        // A line of touching runs, settled over passes.
        ("touching clusters", format!("<p>{}", "<b>a<i>b</i></b><i><b>c</b></i>".repeat(n / 8))),
    ];
    let mut bad = Vec::new();
    for (name, html) in &inputs {
        let a = parse(html);
        assert_eq!(a.over(), None, "{name}");
        let (out, held) = crate::heap::rise_strict(|| convert(&a));
        eprintln!("{name}: {held} B held of {} ({:?})", reserve(), out.as_ref().map(String::len));
        if held < 0 || held as usize > reserve() {
            bad.push(format!("{name}: {held} > {}", reserve()));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The handoff's phases (DESIGN §7.2 *The handoff*; Shady, #189 round 2,
/// item 3), each within the window's work budget alone: the tree and the
/// conversion together; then the Markdown written (at most twice its
/// bytes, a doubling string's capacity) with P0's assessment of it; then
/// the Markdown with P0's parse allowance.
#[test]
fn each_phase_fits_the_work_budget() {
    let budget = crate::work::FILE_WORK_BYTES;
    let tree = crate::html_tree::reserve(crate::md_prepass::RENDER_MAX);
    assert!(tree <= crate::html_tree::HTML_TREE_MAX, "{tree}");
    let one = tree + reserve();
    let output = 2 * HTML_MD_MAX;
    let two = output + crate::filemd::assess_scratch(HTML_MD_MAX);
    let three = output + crate::md_tree::PARSE_SCRATCH_MAX;
    eprintln!(
        "phases: tree {tree} + conversion {} = {one}; output {output} + assessment = {two}; + parse = {three}; budget {budget}",
        reserve()
    );
    for (phase, b) in [("tree and conversion", one), ("assessment", two), ("parse", three)] {
        assert!(b <= budget, "{phase}: {b} > {budget}");
    }
}
