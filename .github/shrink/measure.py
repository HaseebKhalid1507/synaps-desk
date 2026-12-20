#!/usr/bin/env python3
"""Throwaway (check/p3b-g7-shrink only): each build's size and its render
time on the G6 set, interleaved on one runner.

    measure.py BINS_DIR SET_DIR [--rounds=N] [--out=F.json]

BINS_DIR/<variant>/synaps-desktop. Variants ending `-off` are built without
the feature: sizes only. Each `-on` variant (and `base-again`, the base
binary copied, the A/A noise floor) renders every document of the set that
opens, with G6's settings (box 2048, scale 2, up to 8 pages), in one desk
process per run, no --fresh. Two warm-up runs each, uncounted; then N rounds,
the variants in a fresh random order each round. A document's render time in
a run is the sum of its pages' (host side: request to raster received). Per
variant: each document's median over the rounds, and the median of the
rounds' totals; against `base-on`."""
import json, os, random, shutil, statistics, subprocess, sys

args = [a for a in sys.argv[1:] if not a.startswith('--')]
opt = dict(a[2:].split('=', 1) for a in sys.argv[1:] if a.startswith('--'))
bins, setdir = args
rounds = int(opt.get('rounds', 25))
V = sorted(os.listdir(bins))
exe = {v: os.path.join(bins, v, 'synaps-desktop') for v in V}
for v in V:
    os.chmod(exe[v], 0o755)

def sections(f):
    out = subprocess.run(['size', '-A', '-d', f], capture_output=True, text=True, check=True).stdout
    return {l.split()[0]: int(l.split()[1]) for l in out.splitlines() if l.startswith('.')}

size = {v: os.path.getsize(exe[v]) for v in V}
secs = {v: sections(exe[v]) for v in V}
print('## Sizes (stripped release)\n')
print('| variant | bytes | vs base-on | on − its off |')
print('|---|---|---|---|')
for v in V:
    off = v[:-3] + '-off' if v.endswith('-on') else None
    d = f"{size[v] - size[off]:+,} ({(size[v] - size[off]) / 2**20:.2f} MiB)" if off in size else ''
    b = f"{size[v] - size['base-on']:+,}" if v.endswith('-on') else ''
    print(f'| {v} | {size[v]:,} | {b} | {d} |')
print()
keys = sorted({k for s in secs.values() for k in s}, key=lambda k: -secs['base-on'].get(k, 0))
print('| section | ' + ' | '.join(V) + ' |')
print('|---|' + '---|' * len(V))
for k in keys[:14]:
    print(f'| {k} | ' + ' | '.join(f"{secs[v].get(k, 0):,}" for v in V) + ' |')
print()

spec = json.load(open(os.path.join(setdir, 'expect.json')))
docs = [os.path.join(setdir, e['name'] + '.pdf') for e in spec['documents'] if e.get('open', 'ok') == 'ok' and os.path.exists(os.path.join(setdir, e['name'] + '.pdf'))]
ON = ['base-on'] + [v for v in V if v.endswith('-on') and v != 'base-on']
shutil.copytree(os.path.join(bins, 'base-on'), '/tmp/base-again', dirs_exist_ok=True)
exe['base-again'] = '/tmp/base-again/synaps-desktop'
ON.append('base-again')

def run(v):
    p = subprocess.run([exe[v], '--pdf-survival', '--pages', '8', '--box', '2048', '--scale', '2'] + docs,
                       capture_output=True, text=True, timeout=900)
    got = {}
    for l in p.stdout.splitlines():
        try:
            o = json.loads(l)
        except ValueError:
            continue
        if 'file' in o:
            if o.get('open') != 'ok' or o.get('render_errors') or 'render_ms' not in o:
                sys.exit(f'{v}: {os.path.basename(o["file"])} did not render: {o}')
            got[os.path.basename(o['file'])[:-4]] = (sum(o['render_ms']), o['open_ms'])
    if len(got) != len(docs):
        sys.exit(f'{v}: {len(got)} of {len(docs)} documents reported; exit {p.returncode}; {p.stderr[-2000:]}')
    return got

rng = random.Random(243)
for v in ON:
    run(v), run(v)
samples = {v: [] for v in ON}
for r in range(rounds):
    order = ON[:]
    rng.shuffle(order)
    for v in order:
        samples[v].append(run(v))
names = sorted(samples['base-on'][0])
med = {v: {n: statistics.median(s[n][0] for s in samples[v]) for n in names} for v in ON}
tot = {v: statistics.median(sum(s[n][0] for n in names) for s in samples[v]) for v in ON}
print(f'## Render time, G6 set ({len(names)} documents, box 2048, scale 2), median of {rounds} interleaved rounds\n')
print('| variant | total (median of rounds) | vs base-on | documents > 5% slower | worst document |')
print('|---|---|---|---|---|')
for v in ON:
    d = {n: med[v][n] / med['base-on'][n] - 1 for n in names}
    worst = max(names, key=lambda n: d[n])
    slow = [n for n in names if d[n] > 0.05]
    print(f"| {v} | {tot[v]:.1f} ms | {tot[v] / tot['base-on'] - 1:+.1%} | {len(slow)} | {worst} {d[worst]:+.1%} |")
print()
print('| document | base-on | ' + ' | '.join(ON[1:]) + ' |')
print('|---|' + '---|' * len(ON))
for n in names:
    print(f"| {n} | {med['base-on'][n]:.2f} ms | " + ' | '.join(f"{med[v][n] / med['base-on'][n] - 1:+.1%}" for v in ON[1:]) + ' |')
if 'out' in opt:
    json.dump({'size': size, 'sections': secs, 'docs': names, 'samples': samples}, open(opt['out'], 'w'))
