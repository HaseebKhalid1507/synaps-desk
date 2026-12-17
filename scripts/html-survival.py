#!/usr/bin/env python3
"""The HTML reader's counting tree and converter in the release profile
(file-viewer DESIGN §7.2, option A's gates).

The desk ships with `panic = "abort"`: a panic ends it, and unit tests
(which unwind) prove nothing about that. This runs the shipped binary's own
entry (`synaps-desktop --html-survival [--piece N] FILE`: html5ever's
tokenizer and tree builder into the counting arena, behind the gate, then
the tree converted to Markdown, both on the smallest stack a parse runs
on) on every input, each in a child process, and requires a clean exit
and an answer (`tree … md W` or `source OVER`):

- **no panics:** the corpus (`fuzz/markdown/corpus`, read as HTML), the
  hostile shapes and every reproducer of Shady's #184 review, at about
  1 MiB, each fed in the desk's pieces, a byte at a time and at an odd
  size;
- **time:** about 1 MiB of each worst shape (adoption-agency chains,
  markers with `</b>` pairs, reconstruction at the attribute cap,
  same-name formatting tags with distinct long attributes up to the
  comparison cap, long common-prefix names, marker-heavy active
  formatting lists from cells, captions and `object`s under formatting
  tags, fosters, templates), fed at several piece sizes, each under
  CEILING_MS of wall clock (the parse's own time, as the binary measures
  it). The slowest are reported;
- **the tail:** the nodes the arena made (`made M`) within the node
  envelope, 2·HTML_NODES_MAX + 64, however the parse ended (a refused
  table text flush at the depth cap among the shapes);
- **runs:** the most runs of text forwarded between two tags or comments
  (`runs R`) at most HTML_RUNS_MAX + 1 (the one over refused unforwarded),
  with table text interrupted by errors and doctypes among the shapes;
- **the conversion:** every tree within its caps converted (`md W`, its
  bytes, or `md Long`), under CEILING_MS too (`md_ms`), tables nested
  through captions to the depth cap and side by side to the node cap
  among the shapes (Shady, #194 R1).
"""

import pathlib
import subprocess
import sys
import tempfile

RENDER_MAX = 1 << 20
TAG_ATTRS_MAX = 256
CEILING_MS = 1000
NODES_ENVELOPE = 2 * 16384 + 64
RUNS_MAX = 16384
PIECES = [4096, 1, 61]


def mib(unit, before="", after=""):
    n = (RENDER_MAX - len(before) - len(after) - 16) // len(unit)
    return before + unit * n + after


def attrs(k, value="v", prefix="a"):
    return "".join(f" {prefix}{i}={value}" for i in range(k))


def same_name(k, name=16):
    return "<b" + "".join(f" {'n' * name}{i:03}x{k:04}=1" for i in range(TAG_ATTRS_MAX)) + ">"


def fill(unit_of, cap=RENDER_MAX - 64):
    out, k = [], 0
    size = 0
    while True:
        u = unit_of(k)
        if size + len(u) > cap:
            return "".join(out)
        out.append(u)
        size += len(u)
        k += 1


def inputs():
    full_b = "<b" + attrs(TAG_ATTRS_MAX) + ">"
    divs = lambda n: "<div>" * n
    shapes = {
        # Time's worst shapes.
        "adoption-chains": mib("<a><b><p></a>", after="x"),
        "adoption-b": mib("<b><p></b>", after="x"),
        "markers-b-pairs": mib("<td><b></b>", "<table><tr><b>"),
        "reconstruct-at-attr-cap": mib("<p>x</p>", full_b * 32),
        "same-name-long-attrs": fill(same_name),
        "common-prefix-names": fill(lambda k: same_name(k, 200)),
        "markers-cells": mib("<b><table><tr><td>", "<b>"),
        "markers-captions": mib("<b><table><caption>", "<b>"),
        "markers-objects": mib("<b><object>", "<b>"),
        "fosters": mib("<b>x", "<table>"),
        "templates": mib("<template><b>"),
        "nested-divs": mib("<div>"),
        "div-span": mib("<div></span>"),
        "table-text": mib("x\n", "<table>"),
        # A table text flush refused at the depth cap: appended to a table
        # at level 128, or fostered into an `a` reconstructed at 128.
        "depth-table-newlines": mib("\n", divs(125) + "<table>"),
        "depth-table-fostered": mib("x\n", divs(124) + "<p><a></p><div><table>"),
        "long-value": '<a b="' + "v" * (RENDER_MAX - 16) + '">',
        "long-comment": "<!--" + "c" * (RENDER_MAX - 16) + "-->",
        "one-letter-attrs": "<a" + " b" * 12000 + ">",
        "nul-text": mib("\0"),
        # Table text interrupted without a flush: errors, doctypes; the
        # cap reached, and runs reset by tags under it.
        "table-errors": mib("x<1 ", "<table>"),
        "table-doctypes": mib("x<!doctype a>", "<table>"),
        "table-errors-tags": mib("x<1 " * 1000 + "<b>", "<table>"),
        "table-references": mib("&nGt;", "<table>"),
        "table-one-run": "<table>" + "x" * (RENDER_MAX - 16),
        "words": mib("words and words "),
        # Tables nested through captions (a caption takes a table as its
        # content): to the depth cap, with rows and cells around them, and
        # side by side to the node cap.
        "captions-deep": "<table><caption>" * 61 + "x",
        "captions-rows-deep": "<table><tr><td>a</td></tr><caption>" * 40 + "x",
        "captions-cells-deep": "<table><caption><table><tr><td>" * 25 + "x",
        "captions-wide": ("<table><caption>" * 60 + "x" + "</caption></table>" * 60) * 134,
        "code-at-the-bound": "<p><code>" + "`" * (((512 << 10) - 5) // 3) + "</code>",
    }
    # Every reproducer of Shady's #184 review, at about 1 MiB.
    for p in ["<xmp><!--</xmp>", "<iframe><!--</iframe>", "<noembed><!--</noembed>", "<noframes><!--</noframes>",
              "<noscript><!--</noscript>", "<select><script><!--</script></select>", "x<frameset><script><!--</script>",
              "<svg></x></svg><style><!--</style>", "<svg><![CDATA[><!--]]>", "<xmp><a title=\"</xmp>", "<xmp><script></xmp>"]:
        shapes["B1 " + p] = mib("<div>", p)
    shapes["B2 svg"] = mib("<g/>", "<svg/>")
    shapes["B2 math"] = mib("<mi/>", "<math/>")
    shapes["B3 unquoted"] = mib("<div>", '<span title="x>', '">')
    shapes["B3 menuitem"] = mib("<menuitem></menuitem>")
    shapes["B3 foreign style"] = mib("&lt;div&gt;", "<svg><style>", "</style></svg>")
    shapes["S1"] = mib("<p>x</p>", full_b * 32 + "</p>")
    return shapes


def run(binary, path, piece):
    p = subprocess.run([binary, "--html-survival", "--piece", str(piece), str(path)], capture_output=True, text=True, timeout=600)
    line = p.stdout.strip()
    ok = p.returncode == 0 and (line.startswith("tree ") or line.startswith("source "))
    if ok and line.startswith("tree "):
        ok = " md " in line and " md_ms " in line
    ms = int(line.split(" ms ", 1)[1].split()[0]) if ok else None
    md_ms = int(line.rsplit(" md_ms ", 1)[1].split()[0]) if ok and line.startswith("tree ") else 0
    made = int(line.split(" made ", 1)[1].split()[0]) if ok else None
    runs = int(line.split(" runs ", 1)[1].split()[0]) if ok else None
    return ok, line or p.stderr.strip()[-300:], p.returncode, ms, md_ms, made, runs


def main():
    if len(sys.argv) != 2:
        print("usage: html-survival.py BINARY", file=sys.stderr)
        return 2
    binary = sys.argv[1]
    root = pathlib.Path(__file__).resolve().parent.parent
    corpus = sorted((root / "fuzz/markdown/corpus").iterdir())
    bad, times, conversions, n = [], [], [], 0
    with tempfile.TemporaryDirectory() as tmp:
        files = list(corpus)
        for name, text in inputs().items():
            assert len(text.encode()) <= RENDER_MAX, (name, len(text))
            f = pathlib.Path(tmp) / (name.replace(" ", "_").replace("/", "_").replace("<", "(").replace(">", ")").replace('"', "'").replace("!", "") + ".html")
            f.write_bytes(text.encode())
            files.append(f)
        for f in files:
            for piece in PIECES if f.parent != root / "fuzz/markdown/corpus" else [4096, 1]:
                ok, line, code, ms, md_ms, made, runs = run(binary, f, piece)
                n += 1
                if not ok:
                    bad.append(f"{f.name} --piece {piece}: exit {code}: {line}")
                    continue
                times.append((ms, f.name, piece, line))
                if line.startswith("tree "):
                    conversions.append((md_ms, f.name, piece, line))
                if ms > CEILING_MS:
                    bad.append(f"{f.name} --piece {piece}: {ms} ms > {CEILING_MS} ms: {line}")
                if md_ms > CEILING_MS:
                    bad.append(f"{f.name} --piece {piece}: converted in {md_ms} ms > {CEILING_MS} ms: {line}")
                if made > NODES_ENVELOPE:
                    bad.append(f"{f.name} --piece {piece}: made {made} > {NODES_ENVELOPE}: {line}")
                if runs > RUNS_MAX + 1:
                    bad.append(f"{f.name} --piece {piece}: runs {runs} > {RUNS_MAX + 1}: {line}")
    times.sort(reverse=True)
    conversions.sort(reverse=True)
    print(f"HTML-SURVIVAL: {n} runs, {len(conversions)} converted, {len(bad)} bad; the slowest:")
    for ms, name, piece, line in times[:12]:
        print(f"  {ms:6} ms  {name} --piece {piece}: {line}")
    print("the slowest conversions:")
    for ms, name, piece, line in conversions[:8]:
        print(f"  {ms:6} ms  {name} --piece {piece}: {line}")
    for b in bad:
        print("BAD", b)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
