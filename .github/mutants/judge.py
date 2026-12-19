"""The strict mutants judge (.github/workflows/mutants.yml). A run is clean
only when it tested what it was asked to:
- the selection is not empty, it holds every mutant the run's expect file
  names, and nothing beyond the run's target;
- every shard's outcomes are present and cover exactly that shard's share;
- every mutant tried was caught or unviable, or is claimed equivalent, with
  its reason, in the run's equivalent file;
- every claim names a survivor of this run;
- every expected mutant was caught.

An empty list, a shard with no outcomes, a share not tested, a timeout, a
survivor or a claim without a reason fails. Nothing tested is never clean.

  judge.py list LIST [--expect FILE] [--re R]... [--exclude-re R]...
      The selection (`cargo mutants --list`): fails when it is empty, lacks
      a mutant the expect file names, or holds one beyond the target: one
      that matches none of the `--re`s (when any is given) or matches an
      `--exclude-re`. cargo-mutants 27.1.0 applies neither to its field
      deletions (`delete field x from struct Y expression`, which
      `visit_expr_struct` adds without `allows_mutant`), so its own
      filter can't be trusted to have done it. Each R must be in the
      portable subset (`portable`), read the same by Rust's `regex`
      (cargo-mutants) and Python's `re` (here).
  judge.py shard OUT SHARE [--list LIST --equivalent FILE]
      One shard: OUT (its mutants.out) holds its outcomes, and they are
      exactly SHARE (that shard's `--list`); no survivor and no timeout
      unless FILE claims it. A claim is resolved against the whole
      selection, LIST: a name unique in the share may not be in the run.
  judge.py all LIST DIR... [--expect FILE] [--equivalent FILE]
      The run: each DIR is one shard's artifact (mutants.out/, share.txt).
      Together they tried exactly LIST, each shard is judged as above, every
      claim in FILE names a survivor, and every expected mutant was caught
      (unviable doesn't count, and neither does missing).

Both files are the run's own, named by whoever starts it (the workflow's
`expect` and `equivalent` inputs). Neither has a default, and nothing
beside this script is read. One mutant per line, `#` starts a comment, and
in the equivalent file every entry ends with its reason after a `#`.

Each entry names exactly one site of the run's selection (Shady #224 B1):
- as `--list` names it, line and column included (`file:line:col: what`):
  that site, which must be in the selection;
- or without them (`file: what`): the one site of the selection with that
  name. Two sites can share it (repeated operators in one function; two
  field deletions in one expression): then it is ambiguous, and fails,
  naming the sites to choose from.
No two entries of a file may name the same site. Every comparison after
that is of whole names: a claim pardons its site alone, and an
expectation is met by its site alone."""
import json, pathlib, re, sys

OUTCOMES = ('caught', 'missed', 'timeout', 'unviable')


SITED = re.compile(r'^(\S+?):(\d+):(\d+): ')


def norm(l):
    """A name without its line and column."""
    return SITED.sub(r'\1: ', l.strip(), count=1)


def site(l):
    """A name's `line:col`."""
    m = SITED.match(l)
    return f'{m[2]}:{m[3]}' if m else '?'


# The regex dialect both engines read alike: printable ASCII; literals;
# `.`; `^` and `$` (names are one line); groups `( )` and `(?: )`; `|`;
# `* + ?`, `{n}`, `{n,}`, `{n,m}`, each optionally lazy (`?`); classes
# `[...]` / `[^...]` of literals and letter or digit ranges; and a
# backslash only before a metacharacter. Outside it: `\b \d \w \s` (both
# Unicode, defined differently: Rust's `\w` has marks and connector
# punctuation, Python's has `²`), `\<` (a word start in Rust, `<` in
# Python), `\p{..}`, other escapes, flags, look-arounds, names and
# back-references, `[[:alpha:]]`, nested classes and set operations,
# `{,m}`, a `{` that isn't a repetition (literal in Python, an error in
# Rust), possessive and doubled repetitions.
ESCAPABLE = set('\\.+*?()|[]{}^$-')
IN_CLASS_ESCAPABLE = set('\\[]^-')
IN_CLASS_NOT = set('[&~|')
REPEAT = re.compile(r'\{([0-9]+)(?:(,)([0-9]*))?\}')
WHY_NOT = ('outside the portable regex subset (judge.py\'s `portable`; '
           'for \\b, \\d, \\w or \\s spell the ASCII class out, as select.sh does: '
           '(?:^|[^A-Za-z0-9_])NAME(?:$|[^A-Za-z0-9_]))')


def portable(p):
    """None when the regex `p` is in the subset both engines read alike;
    else what in it isn't."""
    if not p:
        return 'empty'
    if any(not ' ' <= c <= '~' for c in p):
        return 'a character that is not printable ASCII'
    i, depth, atom = 0, 0, False  # atom: what was last can be repeated
    while i < len(p):
        c = p[i]
        if c == '\\':
            if i + 1 == len(p) or p[i + 1] not in ESCAPABLE:
                return f'{p[i:i + 2]}: a backslash only before a metacharacter'
            i, atom = i + 2, True
        elif c == '[':
            j = i + 1 + (p[i + 1:i + 2] == '^')
            items, last = 0, None  # last: the literal a `-` can range from
            while True:
                if j == len(p):
                    return 'an unclosed ['
                d = p[j]
                if d == ']':
                    break
                if d == '\\':
                    if j + 1 == len(p) or p[j + 1] not in IN_CLASS_ESCAPABLE:
                        return f'{p[j:j + 2]} in a class: only \\\\ \\[ \\] \\^ \\- escaped'
                    last, j = None, j + 2
                elif d == '-':
                    hi = p[j + 1:j + 2]
                    if not (last and last.isalnum() and hi.isalnum() and last <= hi
                            and (last.isdigit(), last.islower()) == (hi.isdigit(), hi.islower())):
                        return 'a - in a class only between two letters or two digits (escape a literal one)'
                    last, j = None, j + 2
                elif d in IN_CLASS_NOT:
                    return f'{d} in a class (nested classes and set operations in Rust)'
                else:
                    last, j = d, j + 1
                items += 1
            if not items:
                return 'an empty class'
            i, atom = j + 1, True
        elif c == '(':
            if p.startswith('(?', i):
                if not p.startswith('(?:', i):
                    return f'{p[i:i + 3]}: only (?: groups (no flags, look-arounds, names)'
                i += 3
            else:
                i += 1
            depth, atom = depth + 1, False
        elif c == ')':
            if not depth:
                return 'an unmatched )'
            depth, i, atom = depth - 1, i + 1, True
        elif c in '|^$':
            i, atom = i + 1, False
        elif c in '*+?{':
            if not atom:
                return f'{c} repeats nothing, an anchor or a repetition'
            if c == '{':
                m = REPEAT.match(p, i)
                if not m:
                    return 'a { that is not {n}, {n,} or {n,m} (escape a literal one)'
                if m[3] and int(m[3]) < int(m[1]):
                    return f'{m[0]}: its bounds are reversed'
                i = m.end()
            else:
                i += 1
            if p[i:i + 1] == '?':
                i += 1
            atom = False
        elif c in ']}':
            return f'an unescaped {c}'
        else:
            i, atom = i + 1, True
    if depth:
        return 'an unclosed ('
    try:
        re.compile(p)
    except re.error as e:
        return f'not a regex: {e}'
    return None


def names(path):
    p = pathlib.Path(path)
    if not p.exists():
        return []
    return [l.strip() for l in p.read_text().splitlines() if l.strip() and not l.lstrip().startswith('#')]


def entries(path):
    """A run file's entries: (name as written, reason)."""
    out = []
    for l in pathlib.Path(path).read_text().splitlines():
        name, _, why = l.partition('#')
        if name.strip():
            out.append((name.strip(), why.strip()))
    return out


def resolve(found, sel, what):
    """Each entry of `found` as the one site of the selection `sel` it
    names (the module's doc), and the problems: an entry naming none, one
    naming several, two naming one."""
    sites, by_name = set(sel), {}
    for m in sel:
        by_name.setdefault(norm(m), []).append(m)
    got, bad = set(), []
    for n, _ in found:
        named = ([n] if n in sites else []) if SITED.match(n) else by_name.get(n, [])
        if not named:
            bad.append(f'{what}, not selected: {n}')
        elif len(named) > 1:
            bad.append(f'{what}, ambiguous: {len(named)} sites ({", ".join(site(m) for m in named)}); '
                       f'name one, with its line and column as --list shows it: {n}')
        elif named[0] in got:
            bad.append(f'{what} more than once: {named[0]}')
        else:
            got.add(named[0])
    return got, bad


def expected(path, sel):
    """The sites the expect file names in the selection `sel`, and its
    problems."""
    if not pathlib.Path(path).exists():
        return set(), [f'{path}: the expect file named does not exist']
    found = entries(path)
    if not found:
        return set(), [f'{path}: names no mutant']
    return resolve(found, sel, 'expected')


def claimed(path, sel):
    """The sites the equivalent file claims in the selection `sel`, and
    its problems (a missing file, a claim without its reason)."""
    if path is None:
        return set(), []
    if not pathlib.Path(path).exists():
        return set(), [f'{path}: the equivalent file named does not exist']
    found = entries(path)
    bad = [f'claimed equivalent without a reason: {n}' for n, why in found if not why]
    got, b = resolve(found, sel, 'claimed equivalent')
    return got, bad + b


def selection(lst, targets=(), excludes=()):
    """The list's problems: empty, or a mutant beyond the target."""
    got = names(lst)
    bad = []
    if not got:
        bad.append(f'{lst}: no mutants selected (an empty selection tests nothing)')
    for r in [*targets, *excludes]:
        why = portable(r)
        if why:
            bad.append(f'the regex {r!r} is {WHY_NOT}: {why}')
    if any(portable(r) for r in [*targets, *excludes]):
        return got, bad
    for m in got:
        if targets and not any(re.search(t, m) for t in targets):
            bad.append(f'selected beyond the target (matches no --re; name its function, or narrow the files or base): {m}')
        if any(re.search(x, m) for x in excludes):
            bad.append(f'selected though excluded (narrow the files or base): {m}')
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
            if m in allow:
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


def options(argv, flag):
    """Every value of a repeated `flag`, and argv without them (None
    among them: one given without its value)."""
    got = []
    while flag in argv:
        v, argv = option(argv, flag)
        got.append(v or None)
    return got, argv


def usage():
    print('usage:', __doc__)
    return 2


def main(argv):
    expect_file, argv = option(argv, '--expect')
    equivalent_file, argv = option(argv, '--equivalent')
    list_file, argv = option(argv, '--list')
    targets, argv = options(argv, '--re')
    excludes, argv = options(argv, '--exclude-re')
    if len(argv) < 2 or '' in (expect_file, equivalent_file, list_file) or None in targets + excludes:
        return usage()
    mode, rest = argv[0], argv[1:]
    if (targets or excludes) and mode != 'list':
        return usage()
    # The selection every entry is resolved against: the list itself, or
    # a shard's `--list` (only a shard takes one, and only with claims).
    if mode == 'shard':
        if len(rest) != 2 or expect_file is not None or (list_file is None) != (equivalent_file is None):
            return usage()
        sel = names(list_file) if list_file else []
    elif list_file is None and rest and mode in ('list', 'all'):
        sel = names(rest[0])
    else:
        return usage()
    bad = []
    expect = set()
    if expect_file is not None:
        expect, b = expected(expect_file, sel)
        bad += b
    allow, b = claimed(equivalent_file, sel)
    bad += b
    if mode == 'list' and len(rest) == 1 and equivalent_file is None:
        got, b = selection(rest[0], targets, excludes)
        bad += b
        print(f'{len(got)} mutants selected')
    elif mode == 'shard':
        _, b = shard(*rest, allow)
        bad += b
    elif mode == 'all':
        sel, b = selection(rest[0])
        bad += b
        dirs = rest[1:]
        if not dirs:
            bad.append('no shard artifacts')
        caught, survived, tried = set(), set(), []
        for d in dirs:
            d = pathlib.Path(d)
            got, b = shard(d / 'mutants.out', d / 'share.txt', allow)
            bad += b
            caught |= set(got['caught'])
            survived |= {m for k in ('missed', 'timeout') for m in got[k]}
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
            bad.append(f'claimed equivalent, not a survivor in this run: {m}')
        print(f'{len(sel)} selected, {len(tried)} tried in {len(dirs)} shards, '
              f'{len(expect & caught)}/{len(expect)} expected caught, {len(allow & survived)} claimed equivalent')
    else:
        return usage()
    for b in bad:
        print('FAIL', b)
    print('clean' if not bad else f'{len(bad)} problems')
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
