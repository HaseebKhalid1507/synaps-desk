#!/usr/bin/env python3
# CI (side branch only): the GUI mutants, each on in turn (SYNAPS_MUTANT=k) in the instrumented tree's nextest
# archive: killed = a test fails (or the run passes its limit). Usage:
#   mutci.py <nextest> <archive> <mutants.json> <shard> <shards>   (FILTER: a nextest filter expression)
import json, os, subprocess, sys, time
NX, AR, muts, shard, shards = sys.argv[1], sys.argv[2], json.load(open(sys.argv[3])), int(sys.argv[4]), int(sys.argv[5])
skip = {int(x) for x in open('skip.txt').read().strip().split(',') if x} if os.path.exists('skip.txt') else set()
ks = [k for k in range(len(muts)) if k not in skip and k % shards == shard]
LIMIT = int(os.environ.get('LIMIT', '900'))
FILTER = os.environ['FILTER']
X = os.path.join(os.environ.get('RUNNER_TEMP', '/tmp'), 'x')
os.makedirs(X, exist_ok=True)
def run(k):
    env = dict(os.environ); env.pop('SYNAPS_MUTANT', None)
    if k is not None: env['SYNAPS_MUTANT'] = str(k)
    t = time.time()
    cmd = [NX, 'nextest', 'run', '--archive-file', AR, '--workspace-remap', '.', '--extract-to', X, '--extract-overwrite',
           '--ignore-default-filter', '--no-fail-fast', '--retries', '0', '-E', FILTER]
    try:
        r = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=LIMIT)
    except subprocess.TimeoutExpired:
        return 'killed (timeout)', [], time.time() - t
    out = r.stdout + r.stderr
    failed = sorted({l.split()[-1].split('::')[-1] for l in out.splitlines() if l.strip().startswith(('FAIL [', 'SIGABRT [', 'SIGSEGV [', 'TIMEOUT ['))})
    summ = [l.strip() for l in out.splitlines() if 'tests run:' in l or l.strip().startswith('Summary')]
    if r.returncode == 0: return 'SURVIVED', summ, time.time() - t
    return ('killed' if failed else f'error rc={r.returncode}'), failed or out.splitlines()[-4:], time.time() - t
v, why, dt = run(None)
print('BASELINE', v, why, f'{dt:.0f}s', flush=True)
assert v == 'SURVIVED', why
res = {}
for k in ks:
    v, why, dt = run(k)
    res.setdefault(v.split(' ')[0], []).append(k)
    print(f"{k:3} {v:16} {dt:4.0f}s {muts[k]['name'].split('src/')[1]}" + (f"  <- {', '.join(why[:3])}" if why and not v.startswith('SURV') else ''), flush=True)
print('SUMMARY', {a: len(b) for a, b in res.items()})
for k in res.get('SURVIVED', []): print('SURVIVOR', k, muts[k]['name'].split('src/')[1])
