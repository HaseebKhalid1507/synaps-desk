"""The strict mutants judge (.github/workflows/mutants.yml). A run is clean
only when it tested what it was asked to:
- the selection is not empty, and it holds every mutant the run's expect
  file names;
- every shard's outcomes are present and cover exactly that shard's share;
- every mutant tried was caught or unviable, or is claimed equivalent, with
  its reason, in the run's equivalent file;
- every claim names a survivor of this run;
- every expected mutant was caught.

An empty list, a shard with no outcomes, a share not tested, a timeout, a
survivor or a claim without a reason fails. Nothing tested is never clean.

  judge.py list LIST [--expect FILE]
      The selection (`cargo mutants --list`): fails when it is empty or
      lacks a mutant the expect file names.
  judge.py shard OUT SHARE [--equivalent FILE]
      One shard: OUT (its mutants.out) holds its outcomes, and they are
      exactly SHARE (that shard's `--list`); no survivor and no timeout
      unless FILE claims it.
  judge.py all LIST DIR... [--expect FILE] [--equivalent FILE]
      The run: each DIR is one shard's artifact (mutants.out/, share.txt).
      Together they tried exactly LIST, each shard is judged as above, every
      claim in FILE names a survivor, and every expected mutant was caught
      (unviable doesn't count, and neither does missing).

Both files are the run's own, named by whoever starts it (the workflow's
`expect` and `equivalent` inputs). Neither has a default, and nothing
beside this script is read. One mutant per line, as cargo-mutants names it,
with the line and column dropped (`file: replace ...`); `#` starts a
comment. In the equivalent file, every entry ends with its reason after a
`#`. Names are compared whole, except against these two files, where the
line and column are dropped."""
import json, pathlib, re, sys

OUTCOMES = ('caught', 'missed', 'timeout', 'unviable')


def norm(l):
    return re.sub(r':\d+:\d+:', ':', l.strip())


def names(path):
    p = pathlib.Path(path)
    if not p.exists():
        return []
    return [l.strip() for l in p.read_text().splitlines() if l.strip() and not l.lstrip().startswith('#')]


def entries(path):
    """A run file's entries: (name without line and column, reason)."""
    out = []
    for l in pathlib.Path(path).read_text().splitlines():
        name, _, why = l.partition('#')
        if name.strip():
            out.append((norm(name), why.strip()))
    return out


def expected(path):
    """The expect file's names, and its problems."""
    if not pathlib.Path(path).exists():
        return set(), [f'{path}: the expect file named does not exist']
    got = {n for n, _ in entries(path)}
    return got, ([] if got else [f'{path}: names no mutant'])


def claimed(path):
    """The equivalent file's names, and its problems (a missing file, a
    claim without its reason)."""
    if path is None:
        return set(), []
    if not pathlib.Path(path).exists():
        return set(), [f'{path}: the equivalent file named does not exist']
    got, bad = set(), []
    for n, why in entries(path):
        got.add(n)
        if not why:
            bad.append(f'claimed equivalent without a reason: {n}')
    return got, bad


def selection(lst, expect):
    """The list's problems: empty, or an expected mutant not in it."""
    got = names(lst)
    bad = []
    if not got:
        bad.append(f'{lst}: no mutants selected (an empty selection tests nothing)')
    have = {norm(m) for m in got}
    bad += [f'expected, not selected: {m}' for m in sorted(expect - have)]
    return got, bad


def shard(out, share, allow):
    """One shard's outcomes by kind, and its problems."""
    out = pathlib.Path(out)
    want = names(share)
    bad = []
    if not want:
        bad.append(f'{share}: this shard was given no mutants')
    if not (out / 'outcomes.json').exists():
        bad.append(f'{out}: no outcomes.json (nothing was tested)')
        return {k: [] for k in OUTCOMES}, bad
    o = json.load(open(out / 'outcomes.json'))
    print(out, {k: o.get(k) for k in ('total_mutants',) + OUTCOMES})
    got = {k: names(out / f'{k}.txt') for k in OUTCOMES}
    tried = [m for k in OUTCOMES for m in got[k]]
    if not o.get('total_mutants') or not tried:
        bad.append(f'{out}: zero mutants tested')
    if o.get('total_mutants') != len(want):
        bad.append(f'{out}: total_mutants {o.get("total_mutants")}, its share {len(want)}')
    for m in sorted(set(want) - set(tried)):
        bad.append(f'in its share, no outcome: {m}')
    for m in sorted(set(tried) - set(want)):
        bad.append(f'an outcome outside its share: {m}')
    for k in ('missed', 'timeout'):
        for m in got[k]:
            if norm(m) in allow:
                print('EQUIVALENT', m)
            else:
                bad.append(f'{"SURVIVED" if k == "missed" else "TIMEOUT"} {m}')
    return got, bad


def option(argv, flag):
    """`flag`'s value and argv without it (None: not given)."""
    if flag not in argv:
        return None, argv
    i = argv.index(flag)
    if i + 1 >= len(argv):
        return '', argv[:i]
    return argv[i + 1], argv[:i] + argv[i + 2:]


def main(argv):
    expect_file, argv = option(argv, '--expect')
    equivalent_file, argv = option(argv, '--equivalent')
    if len(argv) < 2 or expect_file == '' or equivalent_file == '':
        print(__doc__)
        return 2
    bad = []
    expect = set()
    if expect_file is not None:
        expect, b = expected(expect_file)
        bad += b
    allow, b = claimed(equivalent_file)
    bad += b
    mode, rest = argv[0], argv[1:]
    if mode == 'list' and len(rest) == 1 and equivalent_file is None:
        got, b = selection(rest[0], expect)
        bad += b
        print(f'{len(got)} mutants selected')
    elif mode == 'shard' and len(rest) == 2 and expect_file is None:
        _, b = shard(*rest, allow)
        bad += b
    elif mode == 'all' and len(rest) >= 1:
        sel, b = selection(rest[0], expect)
        bad += b
        dirs = rest[1:]
        if not dirs:
            bad.append('no shard artifacts')
        caught, survived, tried = set(), set(), []
        for d in dirs:
            d = pathlib.Path(d)
            got, b = shard(d / 'mutants.out', d / 'share.txt', allow)
            bad += b
            caught |= {norm(m) for m in got['caught']}
            survived |= {norm(m) for k in ('missed', 'timeout') for m in got[k]}
            tried += [m for k in OUTCOMES for m in got[k]]
        if len(tried) != len(set(tried)):
            bad.append('a mutant tried in more than one shard')
        for m in sorted(set(sel) - set(tried)):
            bad.append(f'selected, never tried: {m}')
        for m in sorted(set(tried) - set(sel)):
            bad.append(f'tried, not selected: {m}')
        for m in sorted(expect - caught):
            bad.append(f'expected caught, was not: {m}')
        # A claim is about this run: one that names no survivor here is
        # stale, mistyped or wrong (a test kills it), never kept quietly.
        for m in sorted(allow - survived):
            bad.append(f'claimed equivalent, no survivor of that name in this run: {m}')
        print(f'{len(sel)} selected, {len(tried)} tried in {len(dirs)} shards, '
              f'{len(expect & caught)}/{len(expect)} expected caught, {len(allow & survived)} claimed equivalent')
    else:
        print(__doc__)
        return 2
    for b in bad:
        print('FAIL', b)
    print('clean' if not bad else f'{len(bad)} problems')
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
