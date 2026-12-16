#!/usr/bin/env python3
# The UI mutants (cargo-mutants' in-diff list, those of the files named) compiled into one tree, each
# behind SYNAPS_MUTANT=<its index in the list>: each mutated function's body becomes a match on the
# active mutant, one arm a mutant's body, the last the body as it is. Unset: the code as it is.
# Usage: instrument.py <mutants.json> <files,..> [skip,..]   (in the worktree, on a committed tree)
import json, os, re, subprocess, sys, tempfile
W = os.path.expanduser(os.environ.get('MUTW', '.'))
S = 'crates/synaps-desktop/src/'
muts = json.load(open(sys.argv[1]))
files_on = set(sys.argv[2].split(','))
skip = {int(x) for x in sys.argv[3].split(',') if x} if len(sys.argv) > 3 else set()
orig = {}
def src(f):
    if f not in orig: orig[f] = open(os.path.join(W, f)).read()
    return orig[f]
by_fn = {}
for k, m in enumerate(muts):
    if k in skip or m['file'].split('/')[-1] not in files_on: continue
    sp = m['function']['span']
    by_fn.setdefault((m['file'], sp['start']['line'], sp['end']['line'], m['function']['function_name']), []).append(k)
def body(lines, short):
    fi = next(i for i, l in enumerate(lines) if re.search(r'\bfn ' + re.escape(short) + r'\b', l))
    si = next(i for i in range(fi, len(lines)) if lines[i].rstrip().endswith('{'))
    assert lines[-1].strip() == '}', lines[-1]
    return fi, si, lines[si + 1:-1]
out = {}
for (f, a, b, name), ks in sorted(by_fn.items(), key=lambda x: (x[0][0], -x[0][1])):
    lines = out.setdefault(f, src(f).split('\n'))
    o = src(f).split('\n')
    fn = o[a - 1:b]
    short = name.split('::')[-1].split('>')[-1].strip()
    fi, si, ob = body(fn, short)
    ind = re.match(r'\s*', fn[fi]).group(0) + '    '
    arms = []
    for k in ks:
        with tempfile.NamedTemporaryFile('w', suffix='.rs', delete=False) as t: t.write(src(f))
        diff = '--- a\n+++ b\n' + muts[k]['diff'].split('\n', 2)[2]
        p = subprocess.run(['patch', '-s', t.name], input=diff, capture_output=True, text=True)
        assert p.returncode == 0, (muts[k]['name'], p.stdout, p.stderr)
        mt = open(t.name).read().split('\n'); os.unlink(t.name)
        d = len(mt) - len(o)
        _, _, mb = body(mt[a - 1:b + d], short)
        arms += [ind + f'    Some({k}) => {{'] + ['    ' + l for l in mb] + [ind + '    }']
    new = fn[:fi] + [ind[:-4] + '#[allow(clippy::all, unused_variables, unused_mut, unreachable_code, unused_assignments, unused_imports)]'] + fn[fi:si + 1] \
        + [ind + 'match crate::mutant::active() {'] + arms + [ind + '    _ => {'] + ['    ' + l for l in ob] + [ind + '    }', ind + '}'] + [fn[-1]]
    lines[a - 1:b] = new
for f, lines in out.items():
    open(os.path.join(W, f), 'w').write('\n'.join(lines))
open(os.path.join(W, S + 'mutant.rs'), 'w').write('''//! Mutation testing only (never merged): the mutant `SYNAPS_MUTANT` names, if any.
use std::sync::OnceLock;

pub(crate) fn active() -> Option<u32> {
    static ON: OnceLock<Option<u32>> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("SYNAPS_MUTANT").ok().and_then(|s| s.parse().ok()))
}
''')
p = os.path.join(W, S + 'main.rs'); s = open(p).read()
if 'mod mutant;' not in s: s = s.replace('mod files;\n', 'mod files;\nmod mutant;\n', 1)
open(p, 'w').write(s)
print('functions', len(by_fn), 'mutants', sum(len(v) for v in by_fn.values()))
