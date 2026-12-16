import os, sys
out = sys.argv[1]
# The pre-pass's caps (its early-out) and the tree's (md_tree.rs).
DEPTH_MAX, FRAME, NEST_MAX, TREE_DEPTH_MAX = 64, 4, 112, 56
at_cap = (DEPTH_MAX - FRAME - 1) // 2
twice = DEPTH_MAX - 2
def label(n): return "![" + "**" * n + "cat" + "**" * n + "](/image)"
cases = {
  # Shady R2-01 (the kit's own catch_unwind test input).
  "shady-r2-01": "a\n===\n---\nb\n===",
  # Upstream panic reports and test PRs.
  "gh22-a": "[:]:a\n-\na\n-",
  "gh22-b": "a\n-\n--\na\n-",
  "gh22-c": "[a]: b\n-\n-",
  "gh23": "*\t~~~\n1.",
  "gh23-one-list": "*\t~~~\n*",
  "gh31": "=\n=\n=\na\n=",
  "gh79": "[](a (a \n))",
  "gh205-a": "- ```\n\nx\n",
  "gh205-b": "1. ```\n\nx\n",
  "gh206": "<![C&#;",
  "gh207": "[x](/x \"> \n\")",
  "gh208": "a\n=\n-\nb\n=",
  "gh209": "[][a \n]\n\n[a ]:\0",
  "gh210-a": "x\n=\n=\nx\n=\n",
  "gh210-b": "Foo *bar*\n=========\n---------\nr*\n=========\n--------",
  "gh211": "[x](/x \"> \n\")\n\n[y](/y 'a \n')",
  "gh213-a": "---\n\n- 111\n- 222\n- 333",
  "gh213-b": "\n---\n\n- 111\n- 222\n- 333",
  "gh263-a": "![a](b \"c@d.com\ne\")",
  "gh263-b": "![a](b \"c@d.com &amp; e\")",
  "gh275": "a\n-\n===\nb\n-",
  "gh286-a": "a\n=\n---",
  "gh286-b": "[a]: b\n---\nc",
  "gh288-a": "> a\n>www.b.c",
  "gh288-b": ">>a\n>>www.b.c",
  # PR #287's ten.
  "pr287-01": "[l]:x\n-\n1\n-",
  "pr287-02": "[l]:x\n=\n1\n=",
  "pr287-03": "[l]:x\n-\n1\n2\n-",
  "pr287-04": "[l]:x\n-\n1\n=",
  "pr287-05": "[l]:x\n-",
  "pr287-06": "[l]:x\n[m]:y\n-\n1\n-",
  "pr287-07": "a\n-\n--\na\n-",
  "pr287-08": "x\n=\n=\nx\n=\n",
  "pr287-09": "[:]:a\n-\na\n-",
  "pr287-10": "=\n=\n=\na\n=",
  "pr287-footnote": "[^1]: x\n-\n1\n-",
  # #280: an image label n strong runs deep, at the cap and at twice it.
  "gh280-at-cap": label(at_cap),
  "gh280-twice-cap": label(twice),
  "gh280-original-over-cap": "![" + "**" * 1000 + "x" + "**" * 1000 + "](y)",
  # Deep shapes at and over the caps.
  "deep-quote-at-cap": ">" * (TREE_DEPTH_MAX - 3) + " x",
  "deep-quote-twice": ">" * (2 * DEPTH_MAX) + " x",
  "deep-list-at-cap": "".join("  " * k + "- x\n" for k in range((TREE_DEPTH_MAX - 3) // 2)),
  "deep-list-twice": "".join("  " * k + "- x\n" for k in range(2 * DEPTH_MAX)),
  "deep-brackets-twice": "[" * (2 * DEPTH_MAX) + "x" + "](y)" * (2 * DEPTH_MAX),
  "deep-emphasis-at-cap": "*" * (DEPTH_MAX - FRAME - 1) + "x" + "*" * (DEPTH_MAX - FRAME - 1),
  "deep-emphasis-twice": "*" * (2 * DEPTH_MAX) + "x" + "*" * (2 * DEPTH_MAX),
  # Fools the model (rule of 3), caught by the bound.
  "bound-at-cap": "a*b c** " * (NEST_MAX - FRAME - 1) + "x" + " d*" * (NEST_MAX - FRAME - 1),
  "bound-twice": "a*b c** " * (2 * NEST_MAX) + "x" + " d*" * (2 * NEST_MAX),
  "deep-footnotes-twice": "[^a]: " * (2 * DEPTH_MAX) + "x",
  "nodes-over-cap": "[a](b) " * 20000,
  # Raw HTML (D13): shown as text; the allowlist's tags as Markdown.
  "html-first": "<div align=\"center\">\n<img src=\"https://example.com/x.png\" width=\"100\">\n</div>\n\n<b>bold</b> and <script>alert(1)</script>",
  "html-div-span": "<div></span>" * 4000,
  "html-div-span-inline": "x " + "<div></span>" * 4000,
  "html-nested-divs": "<div>" * 2500 + "x" + "</div>" * 2500,
  # A piece a tag's `<` (a byte that may start an inline construct): at
  # 55 KB its parse is estimated over the most one may hold
  # (md_tree::scratch, PARSE_SCRATCH_MAX), shown as text.
  "html-nested-divs-over-cap": "<div>" * 5000 + "x" + "</div>" * 5000,
  "html-svg": "<svg><image href=\"file:///etc/passwd\"/></svg>",
  "html-img-onerror": "<img src=x onerror=alert(1)>",
  "html-iframe": "<iframe src=\"javascript:alert(1)\"></iframe>",
  "html-comment-cdata": "<!-- a --> <![CDATA[ <b> ]]> <?php x ?> <!DOCTYPE html>",
  "html-unclosed-formatting": "<b><i><u><s><em><strong>" * 1000 + "x",
  # A node a tag: at 48 KB its parse is estimated over the most one may
  # hold (md_tree::scratch, PARSE_SCRATCH_MAX), shown as text.
  "html-unclosed-formatting-over-cap": "<b><i><u><s><em><strong>" * 2000 + "x",
  "allowlist": "a<br>b<br/>c<br />d\n\n<kbd>Ctrl</kbd>+<kbd>C</kbd>\n\n<details>\n<summary>More</summary>\n\nbody <sub>2</sub> <sup>3</sup> <u>u</u>\n</details>\n\n<b>b</b> <i>i</i> <em>em</em> <strong>s</strong>",
  "allowlist-in-code": "`<br>`\n\n```\n<b>x</b>\n```\n\n    <kbd>x</kbd>",
  "allowlist-blocks-after-br": "a<br>- b\n\na<br># c\n\na<br>> d\n\na<br>1. e\n\na<br>```\n\n| a<br>b | c |\n|---|---|",
  # Images and links (§7.2): never loaded or opened by the parser.
  "images": "![a](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=) ![b](file:///etc/passwd) ![c](https://example.com/x.png) ![d](x.png)",
  "links": "[a](javascript:alert(1)) [b](file:///etc/passwd) [c](ms-msdt:x) [d](vscode://x) [e](mailto:a@b.c) [f](https://xn--80ak6aa92e.com) [g](#frag) <https://example.com>",
}
# The tree's cap (md_tree.rs), in its levels: one `*` a side a level.
one = lambda n: "*a " * n + "x" + " a*" * n
cases.update({
  "one-to-one-at-cap": one(TREE_DEPTH_MAX - 3),
  "one-to-one-over-cap": one(TREE_DEPTH_MAX - 2),
})
# Shady's review of #176: what the pre-pass let through, deep.
c, q = 15, 30
indented = ["- " * c + "a"] + [" " * (2 * c) + (">" + " " * (2 * c + 1)) * (j - 1) + ">" + " -" * c + " a" for j in range(1, q + 1)]
cases.update({
  "shady176-cr-quotes-over-cap": "x\r" + ">" * 4000 + " y",
  "shady176-dollar-meta-over-cap": "$$ $\n" + one(2000),
  "shady176-fence-in-item-over-cap": "- a\n  ```\n" + one(2000),
  "shady176-cr-fence-close-over-cap": "```\n```\r" + one(2000),
  "shady176-indented-quotes-over-cap": "\n".join(indented),
  "shady176-code-span-backslash-over-cap": "`\\` " + one(100) + " `",
  "shady176-cr-paragraphs-over-cap": "a\r\r" * 30000,
  "shady176-www-over-cap": "www.a.b " * 20000,
})
# Shady's review of #176, round 2 (P1-R2-1): whole, shallow; streamed, the
# kit parses where the desk measured nothing. The first byte of each is
# where the fuzz target cuts its stream (`parse.rs`).
cases.update({
  "shady176r2-defined-then-streamed": "[a*]: /u\n\n" + "\u24b6*\u200b " * 100 + "x" + " [a*]" * 100,
  "shady176r2-unmade-fence": "`\n```x``\n" + one(80) + " `",
})
# The `raw-*` files (each shape at the tree's cap, no pre-pass) are written
# by `render_policy::tests::write_the_raw_corpus`.
os.makedirs(out, exist_ok=True)
for k, v in cases.items():
    open(os.path.join(out, k + ".md"), "w", newline="").write(v)
print(len(cases))
