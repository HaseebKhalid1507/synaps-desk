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
        ("<p><b>a</b> <b>c</b> <i>d</i> <i>e</i></p>", "**a** **c** *d* *e*\n"),
        ("a<b><i>x</i></b>b", "a***x***b\n"),
        ("<b><i>x.</i></b>b", "x\\.b\n"),
        // A plain span's runs take no room: the strong after the em's
        // closer meets the one before it.
        ("<b>x</b><i>z<b>y</b></i><b>w</b>", "**x**z**y**w\n"),
        ("<i>a</i><p>b</p><p>c</p>", "*a*\n\nb\n\nc\n"),
        // A neighbour the parser might class either way counts as each: a
        // symbol as punctuation or not, a Unicode space as a space too.
        ("<p>a<b>€x</b></p>", "a€x\n"),
        ("<b>x€</b>", "**x€**\n"),
        ("<p>a<b>éx</b></p>", "a**éx**\n"),
        ("<b>\u{a0}x</b>", "\u{a0}x\n"),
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
        ("<code>a<br>b</code>", "` a b `\n"),
        ("<code>a|b</code><code>c</code>", "` a|bc `\n"),
        // Links and images.
        ("<a href=\"http://x/(y)\">t</a>", "[t](http\\:\\/\\/x\\/\\(y\\))\n"),
        ("<a href=\"a b\">t</a>", "[t](<a b>)\n"),
        ("<a href=\"\">t</a>", "[t](<>)\n"),
        ("<a href=\"x\"></a>", "[x](x)\n"),
        ("<a href=\" \tx\ny \">t</a>", "[t](xy)\n"),
        ("<a href=\"Details  OPEN\">t</a>", "t\n"),
        ("<a href=\"details x\">t</a>", "[t](<details x>)\n"),
        ("<a href=\"x open\">t</a>", "[t](<x open>)\n"),
        ("<a href=\"details open x\">t</a>", "[t](<details open x>)\n"),
        ("<a href=details>t</a>", "[t](details)\n"),
        ("<p><a href=x>a</a></p><p>b</p>", "[a](x)\n\nb\n"),
        ("<a href=x>a</a><p>b</p><p>c</p>", "[a](x)\n\nb\n\nc\n"),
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
        ("<h4>a</h4><h5>b</h5><h6>c</h6>", "#### a\n\n##### b\n\n###### c\n"),
        ("<h1>a</h1><p>b</p><p>c</p>", "# a\n\nb\n\nc\n"),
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
        ("<pre>a<br>b</pre>", "```\na\nb\n```\n"),
        ("<pre> <code class=\"language-rust\">x</code></pre>", "```rust\n x\n```\n"),
        ("<pre>a<code class=\"language-rust\">x</code></pre>", "```\nax\n```\n"),
        ("<pre><code class=\"language-a`b x\">y</code></pre>", "```\ny\n```\n"),
        ("<ul><li><pre>a\n\nb</pre></li></ul>", "- ```\n  a\n\n  b\n  ```\n"),
        // Tables.
        ("<table><tr><th>a</th><th align=right>b</th></tr><tr><td>1</td></tr></table>", "| a | b |\n| --- | ---: |\n| 1 |  |\n"),
        ("<table><tr><td align=center>x</td></tr></table>", "|  |\n| :---: |\n| x |\n"),
        (
            "<table><tr><td align=left>a<td align=center>b<td align=right>c<td align=x>d</table>",
            "|  |  |  |  |\n| :--- | :---: | ---: | --- |\n| a | b | c | d |\n",
        ),
        ("<table><tr><td>a</td></tr></table><p>b</p><p>c</p>", "|  |\n| --- |\n| a |\n\nb\n\nc\n"),
        // A row's script (the builder's, in it): not a cell.
        ("<table><tr><script>x</script><td>a</td></tr></table>", "|  |\n| --- |\n| a |\n"),
        ("<table><caption>c</caption><tr><td>x<br>y<p>z</p></td></tr></table>", "c\n\n|  |\n| --- |\n| x y z |\n"),
        (
            "<table><tr><td><code>a|b</code></td><td><code>a\\|b</code></td></tr></table>",
            "|  |  |\n| --- | --- |\n| ` a\\|b ` | a\\\\\\|b |\n",
        ),
        ("<table></table>", ""),
        // Joined in a cell: the span before read back from its bytes.
        ("<table><tr><td><code>a|b</code><code>c</code></table>", "|  |\n| --- |\n| ` a\\|bc ` |\n"),
        ("<table><tr><td><code>a\\</code><code>|b</code></table>", "|  |\n| --- |\n| a\\\\\\|b |\n"),
        // Dropped; transparent; D13's.
        ("<script>x</script><style>y</style><p>z<!-- c --></p>", "z\n"),
        ("<p>a<svg><text>b</text></svg>c<math><mi>d</mi></math></p>", "ac\n"),
        ("<p>a<input value=b><select><option>c</select><button>d</button></p>", "ad\n"),
        ("<p><u>a</u><sub>b</sub><sup>c</sup><mark>d</mark><span style=color:red>e</span></p>", "abcde\n"),
        ("<details><summary>s</summary>t</details>", "**s**\n\nt\n"),
        ("<dl><dt>a</dt><dd>b</dd></dl>", "**a**\n\nb\n"),
        ("<dl><dt>a</dt></dl><p>b</p><p><b>c</b></p>", "**a**\n\nb\n\n**c**\n"),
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
    // A block's blank line counts: the output at the bound, then a block
    // (a paragraph's text refused first; a rule's blank line itself).
    for next in ["<p>b</p>", "<hr>"] {
        assert_eq!(convert(&parse(&format!("<p>{}</p>{next}", "x".repeat(HTML_MD_MAX - 1)))), Err(Refused::Long), "{next}");
    }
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

/// The most of `unit` after `head` the arena takes (a table's implied
/// `tbody` is a level more than its tags), then `x`: the HTML and its tree.
fn deepest(head: &str, unit: &str) -> (String, Arena) {
    let (html, a) = (1..crate::html_tree::HTML_DEPTH_MAX)
        .rev()
        .map(|n| format!("{head}{}x", unit.repeat(n)))
        .map(|html| {
            let a = parse(&html);
            (html, a)
        })
        .find(|(_, a)| a.over().is_none())
        .expect(unit);
    assert!(a.live().depth > crate::html_tree::HTML_DEPTH_MAX - 8, "{unit}: {}", a.live().depth);
    (html, a)
}

/// No recursion: the deepest trees the arena builds, of each container,
/// convert in one walk (P0 may then refuse them as too deep for it).
#[test]
fn the_deepest_trees_convert() {
    for (head, unit) in [
        ("", "<div>"),
        ("", "<blockquote>"),
        ("", "<ul><li>"),
        ("", "<b><i>"),
        ("", "<table><tr><td>"),
        ("", "<table><caption>"),
        ("<a href=x>", "<span>"),
    ] {
        let (out, p) = probe(&deepest(head, unit).1);
        let out = out.expect(unit);
        assert!(out.contains('x'), "{unit}: {out:?}");
        assert_eq!(p.walks, 1, "{unit}");
    }
}

/// No recursion (Shady, #194 R1): a table's captions, rows and cells are
/// frames of the one walk. A caption takes a table as its content
/// (html5ever's `InCaption` sends it through `InBody`), so tables nest
/// through captions to the depth cap, with rows around them and cells
/// holding tables of their own: each converts in one walk, captions before
/// rows, reads back as meant and holds within the reservation.
#[test]
fn tables_are_frames_of_the_one_walk() {
    crate::heap::mine();
    for unit in [
        "<table><caption>",
        "<table><tr><td>a</td></tr><caption>",
        "<table><caption>c</caption><tr><th>h<td>a<table><tr><td>b</table></table><table><caption>",
        "<table><caption><table><tr><td>",
    ] {
        let (html, a) = deepest("", unit);
        let ((out, p), held) = crate::heap::rise_strict(|| probe(&a));
        let out = out.expect(unit);
        assert!(out.contains('x'), "{unit}: {out:?}");
        assert_eq!(p.walks, 1, "{unit}");
        round_trip(&html).unwrap_or_else(|e| panic!("{unit}: {e}"));
        eprintln!("{unit}: {held} B held of {}", reserve());
        assert!(held >= 0 && held as usize <= reserve(), "{unit}: {held} B held");
    }
    // Captions before rows, wherever they are: the rows' cells held until
    // the table's end.
    for (html, want) in [
        ("<table><tr><td>a</td></tr><caption>c</caption></table>", "c\n\n|  |\n| --- |\n| a |\n"),
        (
            "<table><caption>c<table><caption>d</caption><tr><td>e</table></caption><tr><td>a</table>",
            "c\n\nd\n\n|  |\n| --- |\n| e |\n\n|  |\n| --- |\n| a |\n",
        ),
    ] {
        assert_eq!(md(html), want, "{html}");
        round_trip(html).unwrap_or_else(|e| panic!("{e}"));
    }
}

/// Code spans are admitted whole (Shady, #194 R2): a span's room (what
/// waits before it, its fences and padding, its `\|`s; joined to the span
/// before it, the two as one) is checked before its line grows. At the
/// bound it is written; one byte over, refused, the lines still within it.
#[test]
fn code_spans_are_admitted_whole() {
    let m = HTML_MD_MAX;
    let ticks = |k: usize| "`".repeat(k);
    let pipes = |k: usize| "|".repeat(k);
    // v backticks: fences of v + 1 each, a space inside each, a newline.
    let v = (m - 5) / 3;
    assert_eq!(3 * v + 5, m);
    // p pipes in a cell, each `\|`: `|  |`, `| --- |`, `| ` 2·p + 4 ` |`.
    let p = (m - 22) / 2;
    assert_eq!(2 * p + 22, m);
    let mut cases = Vec::new();
    for (over, n) in [(false, 0), (true, 1)] {
        cases.push((format!("<p><code>{}</code>", ticks(v + n)), over));
        cases.push((format!("<p><code>{}</code><code>{}</code>", ticks(1000), ticks(v - 1000 + n)), over));
        cases.push((format!("<p><b>a</b> <code>{}</code>", ticks(v - 2 + n)), over));
        cases.push((format!("<table><tr><td><code>{}</code>", pipes(p + n)), over));
        // A `\|` in a cell: the value as text, `\\\|`, then each `x`.
        cases.push((format!("<table><tr><td><code>\\|{}</code>", "x".repeat(m - 22 + n)), over));
    }
    // Far over: written whole, these would leave a line half again the
    // bound.
    cases.push((format!("<p><code>{}</code>", ticks(m * 9 / 20)), true));
    cases.push((format!("<p><code>{0}</code><code>{0}</code>", ticks(m * 2 / 11)), true));
    cases.push((format!("<p><i>a</i><code>{}</code>", ticks(m * 9 / 20)), true));
    for (html, over) in &cases {
        let a = parse(html);
        let (out, probe) = probe(&a);
        let name = &html[..html.len().min(40)];
        assert_eq!(out.as_ref().err(), over.then_some(&Refused::Long), "{name}");
        if let Ok(out) = &out {
            assert_eq!(out.len(), m, "{name}");
        }
        assert!(probe.most <= m + 4 * a.nodes.len(), "{name}: {} > {m}", probe.most);
    }
}

/// A line's emphasis as the walk writes it: spans that nest, none inside
/// one of its kind (merged), and one of a kind opened where one closed
/// merged with it. Text is `x`.
fn nested_line(r: &mut Rng) -> Line {
    let mut l = Line::new(Mode::Flow, false);
    let (mut open, mut last): (Vec<Option<usize>>, Option<usize>) = (Vec::new(), None);
    let close = |l: &mut Line, at: Option<usize>| {
        let i = at?;
        l.spans[i].close = l.text.len() as u32;
        l.text.push_str(l.spans[i].kind.run());
        Some(i)
    };
    for _ in 0..1 + r.next(16) {
        match r.next(20) {
            0..8 if open.len() < 5 => {
                let kind = if r.next(2) == 0 { Emph::Em } else { Emph::Strong };
                if open.iter().flatten().any(|&i| l.spans[i].kind == kind) {
                    open.push(None);
                } else if let Some(i) = last.filter(|&i| l.spans[i].kind == kind) {
                    l.text.truncate(l.spans[i].close as usize);
                    l.spans[i].close = NO;
                    open.push(Some(i));
                } else {
                    l.spans.push(Span { kind, open: l.text.len() as u32, close: NO, plain: false, into: NO, model_close: 0 });
                    l.text.push_str(kind.run());
                    open.push(Some(l.spans.len() - 1));
                }
                last = None;
            }
            8..15 if !open.is_empty() => last = close(&mut l, open.pop().flatten()).or(last),
            _ => {
                l.text.push('x');
                last = None;
            }
        }
    }
    while let Some(at) = open.pop() {
        close(&mut l, at);
    }
    l
}

/// Touching runs, settled in one pass: on random lines as the walk writes
/// them, no two live runs touch once the plain runs are cut, but a strong's
/// directly around its em (DESIGN §7.2 *The converter*). A strong's partner
/// is a live em.
#[test]
fn touching_runs_are_settled_in_one_pass() {
    let mut r = Rng(0x70c4);
    let mut settled = 0;
    for _ in 0..20_000 {
        let mut l = nested_line(&mut r);
        let before = l.text.clone();
        l.touching();
        settled += l.spans.iter().filter(|s| s.plain).count();
        let partner = l.pairs();
        let (_, places) = l.render();
        let mut runs: Vec<(usize, usize, usize)> = places
            .iter()
            .enumerate()
            .filter(|(i, _)| l.spans[*i].live())
            .flat_map(|(i, &(o, c))| [(o, l.spans[i].len(), i), (c, l.spans[i].len(), i)])
            .collect();
        runs.sort_unstable();
        for w in runs.windows(2) {
            let ((a, n, i), (b, _, j)) = (w[0], w[1]);
            assert!(a + n != b || i == j || partner[i] == j, "{before:?}: {:?}", l.spans);
        }
    }
    assert!(settled > 1000, "{settled}");
    let line = |text: &str, spans: &[(Emph, u32, u32)]| {
        let mut l = Line::new(Mode::Flow, false);
        l.text = text.into();
        l.spans = spans.iter().map(|&(kind, open, close)| Span { kind, open, close, plain: false, into: NO, model_close: 0 }).collect();
        l
    };
    let mut l = line("***x***", &[(Emph::Strong, 0, 5), (Emph::Em, 2, 4)]);
    assert_eq!(l.pairs(), [1, 0]);
    l.spans[1].plain = true;
    assert_eq!(l.pairs(), [usize::MAX, usize::MAX]);
}

/// Text, links' ends and images are admitted as written (punctuation and
/// destinations escaped, `<…>` included, a textless link's destination as
/// its text): at the bound written, one byte over refused; far over,
/// refused with the lines within the bound.
#[test]
fn text_links_and_images_are_admitted_as_written() {
    let m = HTML_MD_MAX;
    let x = |k: usize| "x".repeat(k);
    let dots = |k: usize| ".".repeat(k);
    let mut cases: Vec<(String, Option<usize>)> = Vec::new();
    for n in [0, 1] {
        let fits = |len: usize| (n == 0).then_some(len);
        // `[t](` h `)`, a newline.
        cases.push((format!("<a href=\"{}\">t</a>", x(m - 6 + n)), fits(m)));
        // `[t](<y ` k `>)`.
        cases.push((format!("<a href=\"y {}\">t</a>", x(m - 10 + n)), fits(m)));
        // `[` h `](` h `)`.
        cases.push((format!("<a href=\"{}\"></a>", x((m - 5) / 2 + n)), fits(m - 1)));
        // `![a](` h `)`; no source, the alt as text.
        cases.push((format!("<img src=\"{}\" alt=a>", x(m - 7 + n)), fits(m)));
        cases.push((format!("<img alt=\"{}\">", x(m - 1 + n)), fits(m)));
        // `\.` a dot.
        cases.push((format!("<p>{}", dots((m - 1) / 2 + n)), fits(m - 1)));
    }
    for far in [
        format!("<p>{}", x(m * 3 / 2)),
        format!("<p>{}", dots(m * 3 / 4)),
        format!("<a href=\"{}\"></a>", dots(m * 3 / 4)),
        format!("<img alt=\"{}\">", dots(m * 3 / 4)),
    ] {
        cases.push((far, None));
    }
    for (html, len) in &cases {
        let a = parse(html);
        let (out, probe) = probe(&a);
        let name = &html[..html.len().min(30)];
        assert_eq!(out.as_ref().map(String::len).ok(), *len, "{name}");
        assert!(len.is_some() || out == Err(Refused::Long), "{name}");
        assert!(probe.most <= m + 4 * a.nodes.len(), "{name}: {} > {m}", probe.most);
    }
}

/// A value over its room is refused before it is copied (Shady, #194 R2):
/// refusing it, a conversion holds no more than what it admitted (a code
/// span's value, gathered to size to be measured as a span; a table's
/// cells as they came, while they fit) and a few blocks.
#[test]
fn values_over_their_room_are_not_copied() {
    crate::heap::mine();
    let m = HTML_MD_MAX;
    let cell = format!("<td>{}", "x".repeat(m / 8));
    for (name, html, admitted) in [
        ("a code span's fences", format!("<p><code>{}</code>", "`".repeat(m * 9 / 20)), m * 9 / 20),
        ("a code span's value", format!("<p><code>{}</code>", "x".repeat(m + 1)), 0),
        ("a pre's text", format!("<pre>{}</pre>", "x".repeat(m + 1)), 0),
        ("an href", format!("<a href=\"{}\">t</a>", "x".repeat(m + 1)), 0),
        ("an image's alt and src", format!("<img src=\"{0}\" alt=\"{0}\">", "x".repeat(m / 2 + 1)), 0),
        ("an image's src", format!("<img src=\"{}\">", "x".repeat(m + 1)), 0),
        // Seven cells fit (fifteen are there), each held made to size; the
        // line each was written in, and its render, at most twice one.
        ("a table's cells", format!("<table><tr>{}", cell.repeat(15)), m + m / 4),
    ] {
        let a = parse(&html);
        let ((out, _), held) = crate::heap::rise_strict(|| probe(&a));
        assert_eq!(out, Err(Refused::Long), "{name}");
        eprintln!("{name}: {held} B held");
        assert!(held >= 0 && held as usize <= admitted + (16 << 10), "{name}: {held} B held, {admitted} admitted");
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
        // A line of touching runs.
        ("touching clusters", format!("<p>{}", "<b>a<i>b</i></b><i><b>c</b></i>".repeat(n / 8))),
        // Code spans at the bound: fences, joined, pipes in a cell.
        ("a code span at the bound", format!("<p><code>{}</code>", "`".repeat((HTML_MD_MAX - 5) / 3))),
        ("joined code spans", format!("<p><code>{0}</code><code>{0}</code>", "`".repeat(HTML_MD_MAX / 7))),
        ("code spans joined in turn", format!("<p>{}", "<code>`</code>".repeat(n / 2))),
        ("pipes in a cell", format!("<table><tr><td><code>{}</code>", "|".repeat((HTML_MD_MAX - 22) / 2))),
        ("a pre at the bound", format!("<pre>{}</pre>", "x".repeat(HTML_MD_MAX - 10))),
        // Tables nested through captions, deepest and side by side.
        ("captions", deepest("", "<table><caption>").0),
        ("captions side by side", format!("{}x{}", "<table><caption>".repeat(60), "</caption></table>".repeat(60)).repeat(n / 122)),
        ("cells around captions", deepest("", "<table><tr><td>a</td></tr><caption>").0),
    ];
    let mut bad = Vec::new();
    for (name, html) in &inputs {
        let a = parse(html);
        assert_eq!(a.over(), None, "{name}");
        let ((out, p), held) = crate::heap::rise_strict(|| probe(&a));
        eprintln!("{name}: {held} B held of {}, lines {} ({:?})", reserve(), p.most, out.as_ref().map(String::len));
        if held < 0 || held as usize > reserve() {
            bad.push(format!("{name}: {held} > {}", reserve()));
        }
        // The output, held cells and lines: within the bound but for a few
        // bytes a node.
        if p.most > HTML_MD_MAX + 4 * a.nodes.len() {
            bad.push(format!("{name}: lines {} > {} + 4·{}", p.most, HTML_MD_MAX, a.nodes.len()));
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
    // The reservation as derived (DESIGN §7.2 *Memory*, the converter's),
    // each term.
    assert_eq!(terms(), TERMS);
    assert_eq!(reserve(), RESERVE);
}

/// [`terms`] on a 64-bit target (DESIGN §7.2).
const TERMS: Terms = Terms {
    text: 4_980_752,
    frames: 108,
    span: 116,
    touch: 144,
    render: 144,
    partners: 68,
    cell: 224,
    row: 208,
    writer: 55_728,
    blocks: 2_048,
};

/// [`reserve`] on a 64-bit target (DESIGN §7.2).
const RESERVE: usize = 11_068_208;
