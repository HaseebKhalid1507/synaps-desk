#!/usr/bin/env python3
"""Markdown parser survival in the release profile (file-viewer DESIGN §7.2).

The desk ships with `panic = "abort"`: a parser panic or a stack overflow
ends it, and unit tests (which unwind) prove nothing about that. This runs
the shipped binary's own Markdown entry (`synaps-desktop --md-survival`:
lone CRs, the allowlist, the bound, the kit's parser and tree, on a thread of the
smallest stack a parse runs on) on every file of the corpus, each in a
child process, and requires a clean exit and the expected answer:

- `tree N` for what is under the caps (every CommonMark spec example, every
  upstream panic report, and each shape at its cap: `*-at-cap.md`);
- `text Complex(...)` for what is over one (`*-twice*.md`, `*over-cap*.md`);
- `tree N` for `raw-*.md`, run with `--raw`: the parse and tree with no
  pre-pass and no bound, each shape as deep as the bound lets reach the
  kit (`TREE_DEPTH_MAX` tree levels), on the smallest stack.

Then each shape's limit: the deepest tree it parses into with no pre-pass
on the smallest stack (bisected, `--raw`), in tree levels as the binary
measures them (`tree N depth D`: the root one, each node one below its
parent), required to be at least 1.25 x `TREE_DEPTH_MAX`, the deepest
tree the bound lets the kit build.

    scripts/md-survival.py BIN [CORPUS]

`--safe-gate UNPATCHED_BIN`: safe mode end to end. UNPATCHED_BIN is the
desk built in release against the unpatched `markdown` 1.0.0 (no
`[patch.crates-io]`). Shady's input aborts it and leaves the marker in a
fresh state directory; the next launch (either binary) draws Markdown as
text (`text Safe`).
"""

import os
import re
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SHADY = "shady-r2-01.md"


def run(binary, path, state, stack=None):
    args = [binary, "--md-survival", "--state", str(state)]
    if stack:
        args += ["--stack", str(stack)]
    if Path(path).name.startswith("raw-"):
        args += ["--raw"]
    p = subprocess.run(args + [str(path)], capture_output=True, text=True, timeout=120)
    return p.returncode, p.stdout.strip(), p.stderr.strip()


def expected(name):
    if "twice" in name or "over-cap" in name:
        return "text Complex"
    return "tree"


def survival(binary, corpus):
    files = sorted(corpus.glob("*.md"))
    if len(files) < 650:
        sys.exit(f"{corpus}: {len(files)} files, the corpus is not all there")
    bad = []
    counts = {"tree": 0, "text": 0}
    with tempfile.TemporaryDirectory() as state:
        for f in files:
            code, out, err = run(binary, f, state)
            want = expected(f.name)
            if code != 0 or not out.startswith(want):
                why = f"signal {-code} ({signal.Signals(-code).name})" if code < 0 else f"exit {code}"
                bad.append(f"{f.name}: {why}, {out!r} (wanted {want}) {err[-300:]}")
            counts[out.split(" ")[0]] = counts.get(out.split(" ")[0], 0) + 1
            if (Path(state) / "markdown-crash").exists():
                bad.append(f"{f.name}: left the safe-mode marker")
                (Path(state) / "markdown-crash").unlink()
    print(f"{len(files)} files: {counts.get('tree', 0)} trees, {counts.get('text', 0)} as text, {len(bad)} failed")
    for b in bad:
        print("  FAIL", b)
    return not bad


def cap():
    src = (ROOT / "crates/synaps-desktop/src/md_tree.rs").read_text()
    return int(re.search(r"pub const TREE_DEPTH_MAX: usize = (\d+);", src).group(1))


MARGIN = 1.25


def shapes():
    """Each shape, k levels of its kind deep (`render_policy::tests::shapes`
    has them too): inline nesting, containers, and containers with
    emphasis inside. Its k's top for the bisection."""
    em = lambda k: "*a " * k + "x" + " a*" * k
    lst = lambda k: "".join("  " * j + "- x\n" for j in range(k))
    return {
        "emphasis": (1024, em),
        "strong": (1024, lambda k: "**a " * k + "x" + " a**" * k),
        "strikethrough": (1024, lambda k: "~~a " * k + "x" + " a~~" * k),
        "link-emphasis": (1024, lambda k: f"[{em(k)}](y)"),
        "table-emphasis": (1024, lambda k: f"| {em(k)} |\n|---|\n| x |"),
        "heading-emphasis": (1024, lambda k: f"# {em(k)}"),
        "math-emphasis": (1024, lambda k: f"${em(k)}$"),
        "quotes": (2048, lambda k: ">" * k + " x"),
        "list": (300, lambda k: lst(k) + "  " * k + "x"),
        "footnotes": (2048, lambda k: "[^a]: " * k + "x"),
        "quotes-emphasis": (1024, lambda k: ">" * 20 + " " + em(k)),
        "list-emphasis": (1024, lambda k: lst(10) + "  " * 10 + em(k)),
    }


def limits(binary):
    tree_max = cap()
    need = -(-int(tree_max * MARGIN * 4) // 4)
    print(f"each shape's limit on the smallest stack, no pre-pass, in tree levels "
          f"(TREE_DEPTH_MAX {tree_max}; required {need}, {MARGIN} x TREE_DEPTH_MAX):")
    ok = True
    with tempfile.TemporaryDirectory() as state:
        def depth(text):
            """The tree's levels if it survives, else None."""
            f = Path(state) / "raw-probe.md"
            f.write_text(text)
            try:
                code, out, _ = run(binary, f, state)
            except subprocess.TimeoutExpired:
                return None
            m = re.match(r"tree \d+ depth (\d+)", out)
            return int(m.group(1)) if code == 0 and m else None

        for name, (top, shape) in shapes().items():
            lo, hi, best = 0, top, None
            d = depth(shape(hi))
            if d is not None:
                lo, best = hi, d
            while hi - lo > 1 and lo < top:
                mid = (lo + hi) // 2
                d = depth(shape(mid))
                if d is not None:
                    lo, best = mid, d
                else:
                    hi = mid
            best = best or 0
            good = best >= need
            ok &= good
            print(f"  {name}: {'>= ' if lo == top else ''}{best} levels (k {lo}){'' if good else '  FAIL'}")
    return ok


def safe_gate(patched, unpatched, corpus):
    shady = corpus / SHADY
    ok = True
    with tempfile.TemporaryDirectory() as state:
        marker = Path(state) / "markdown-crash"
        code, out, err = run(unpatched, shady, state)
        crashed = code < 0 and -code == signal.SIGABRT
        print(f"unpatched on Shady's input: exit {code} ({'SIGABRT' if crashed else 'no abort'}), out {out!r}")
        ok &= crashed
        print(f"marker: {marker.read_text().strip() if marker.exists() else 'NONE'}")
        ok &= marker.exists()
        for name, binary in [("unpatched", unpatched), ("patched", patched)]:
            code, out, err = run(binary, shady, state)
            print(f"next launch ({name}): exit {code}, {out!r}")
            ok &= code == 0 and out == "text Safe"
    with tempfile.TemporaryDirectory() as state:
        code, out, err = run(patched, shady, state)
        print(f"patched on Shady's input, no marker: exit {code}, {out!r}")
        ok &= code == 0 and out.startswith("tree")
    return ok


def main():
    args = sys.argv[1:]
    unpatched = None
    if "--safe-gate" in args:
        i = args.index("--safe-gate")
        unpatched = args[i + 1]
        del args[i : i + 2]
    if not args:
        sys.exit(__doc__)
    binary = args[0]
    corpus = Path(args[1]) if len(args) > 1 else ROOT / "fuzz" / "markdown" / "corpus"
    if unpatched:
        ok = safe_gate(binary, unpatched, corpus)
    else:
        ok = survival(binary, corpus)
        ok &= limits(binary)
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
