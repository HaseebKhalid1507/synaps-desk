#!/usr/bin/env python3
"""Markdown parser survival in the release profile (file-viewer DESIGN §7.2).

The desk ships with `panic = "abort"`: a parser panic or a stack overflow
ends it, and unit tests (which unwind) prove nothing about that. This runs
the shipped binary's own Markdown entry (`synaps-desktop --md-survival`:
the allowlist, the pre-pass, the kit's parser and tree, on a thread of the
smallest stack a parse runs on) on every file of the corpus, each in a
child process, and requires a clean exit and the expected answer:

- `tree N` for what is under the caps (every CommonMark spec example, every
  upstream panic report, and each shape at its cap: `*-at-cap.md`);
- `text Complex(...)` for what is over one (`*-twice*.md`, `*over-cap*.md`);
- `tree N` for `raw-*.md`, run with `--raw`: the parse and tree with no
  pre-pass, each shape as deep as the pre-pass lets reach the parser
  (`NEST_MAX` in all), on the smallest stack.

Then each shape's limit: the deepest it parses into a tree with no
pre-pass on the smallest stack (bisected, `--raw`), in tree levels,
required to be at least 1.25 x `NEST_MAX` for what the pre-pass lets
through; block quotes and a list alone are shown, not required (the model
counts container levels as they are, so they never pass deeper than
`RENDER_DEPTH_MAX`).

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


def caps():
    src = (ROOT / "crates/synaps-desktop/src/md_prepass.rs").read_text()
    get = lambda name: int(re.search(rf"pub const {name}: usize = (\d+);", src).group(1))
    return get("RENDER_DEPTH_MAX"), get("NEST_MAX")


MARGIN = 1.25


def shapes(depth_max, nest_max):
    """Each shape: its containers' tree levels, and its text with k levels
    of inline nesting inside them. Required: NEST_MAX in all (what the
    pre-pass lets reach the parser); shown only: containers alone."""
    c = depth_max - 4
    em = lambda k: "*" * k + "x" + "*" * k
    nested = lambda n: "".join("  " * j + "- x\n" for j in range(n))
    return {
        "emphasis": (True, 0, em),
        "image-label": (True, 0, lambda k: "![" + "**" * (k // 2) + "x" + "**" * (k // 2) + "](y)"),
        "brackets": (True, 0, lambda k: "[" * k + "x" + "](y)" * k),
        "quotes-emphasis": (True, c, lambda k: ">" * c + " " + em(k)),
        "list-emphasis": (True, c, lambda k: nested(c // 2) + "  " * (c // 2) + em(k)),
        "quotes": (False, 0, lambda k: ">" * k + " x"),
        "list": (False, 0, lambda k: nested(k // 2)),
    }


def limits(binary):
    depth_max, nest_max = caps()
    need = -(-int(nest_max * MARGIN * 4) // 4)
    print(f"each shape's limit on the smallest stack, no pre-pass, in tree levels "
          f"(RENDER_DEPTH_MAX {depth_max}, NEST_MAX {nest_max}; required {need}, {MARGIN} x NEST_MAX):")
    ok = True
    with tempfile.TemporaryDirectory() as state:
        def survives(text):
            f = Path(state) / "raw-probe.md"
            f.write_text(text)
            try:
                code, out, _ = run(binary, f, state)
            except subprocess.TimeoutExpired:
                return False
            return code == 0 and out.startswith("tree")

        for name, (required, c, shape) in shapes(depth_max, nest_max).items():
            top = 1024 if name.startswith("list") else 4096
            lo, hi = 0, top
            if survives(shape(hi)):
                lo = hi
            while hi - lo > 1 and lo < top:
                mid = (lo + hi) // 2
                lo, hi = (mid, hi) if survives(shape(mid)) else (lo, mid)
            total = c + lo
            good = total >= need
            ok &= good or not required
            what = f"required {need}" if required else "not required"
            print(f"  {name}: {'>= ' if lo == top else ''}{total} ({what}){'' if good or not required else '  FAIL'}")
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
