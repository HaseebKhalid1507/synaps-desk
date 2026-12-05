#!/usr/bin/env python3
"""pages-gate-summary.py --manifest M RUN_DIR...: agent pages' timing campaign judged.

The campaign's manifest (JSON, written before its first run) names what it
measures: the policy revision and the exact build it names, the candidate
binary's SHA-256, its principal test and cold test, the cold processes a
run, the runs and their A/B order, the quiet-host limits. Each RUN_DIR is
one run from scripts/measure-run.py (run.json, rows.txt, its watchers'
logs). Four things are judged apart, run by run:

- execution: the runner's own verdict (every process exited 0 and ran its
  one test, every watcher reported), the binary the manifest's, the
  processes the manifest's (the principal test once, the cold test
  cold_n times), the run's A/B order the manifest's for its place;
- environment: the quiet watcher's WATCH-END line (the busiest other
  process's share, the 1-minute load at the end) within the limits, and
  the machine's telemetry present (the env watcher's WATCH-END line);
- completeness: every population the gate reads there with its draws
  (`FRAME` rows numbered 0..n-1, none missing or twice), every step's
  count (`STEPS`, a zero only where a step may draw nothing), every
  first show's trial (`FIRST`), every cold process's one first show;
- budgets, from each draw (never from printed quantiles; nearest rank,
  round((n-1)q)): I5 the port's own work p99 <= 0.05 ms and the app's
  element with the page minus with Usage, p50 and p99, <= 0.05 ms; I6
  the port's reused frames p99 and max <= 0.25 ms; F6 the port's fresh
  frames at most 4 ms (their max: "at most", not a p99); F13 whole-draw
  p99 <= 6.94 ms, reported (CPU side only), not a gate.

Budgets are judged in every run that executed and was valid, complete or
not: a budget failed in any of them FAILS the campaign. It PASSES only
with exactly the manifest's number of runs that executed, were valid and
complete, in its order, every gate row passing in every one. Anything
else is INCOMPLETE: not certified. Exit status: 0 PASS, 1 FAIL, 3 INCOMPLETE,
2 a usage or manifest error.
"""
import argparse
import collections
import json
import os
import re
import sys

MS = 1e6
# The populations the gate reads (step 3b's harness): drive -> (windows,
# fewest draws a window: its measured blocks x 50 steps, a draw or more
# a step).
DRIVES = {
    'stream': (('layered', 'unlayered', 'empty'), 550),
    'app': (('layered', 'unlayered', 'empty'), 550),
    'beat': (('layered', 'unlayered', 'empty'), 550),
    'value': (('layered', 'unlayered'), 350),
    'scroll': (('layered', 'unlayered'), 350),
    'resize': (('layered', 'unlayered'), 100),
    'i5': (('page', 'usage'), 550),
}
# Steps with their fewest draws; 0: a STEPS row must say so.
TRIP = {'usage:switch': 100, 'usage:next': 0, 'page:switch': 100, 'page:next': 0, 'page:clock': 0}
FIRST = {'first:open': 1, 'first:next': 0, 'first:clock': 0}
FIRST_TRIALS = 20
FIELDS = ['i', 'step', 'dest', 'renders', 'port', 'draw', 'layout', 'prepaint', 'paint', 'rest', 'port_total', 'port_views', 'app_pre', 'app_paint']


def q(ns, p):
    s = sorted(ns)
    return s[round((len(s) - 1) * p)]


def load_manifest(path):
    with open(path) as f:
        m = json.load(f)
    need = {'policy': str, 'build': str, 'text': str, 'runs': int, 'order': list, 'candidate': dict, 'quiet': dict}
    for k, t in need.items():
        if not isinstance(m.get(k), t):
            raise ValueError(f'the manifest has no {k} ({t.__name__})')
    c = m['candidate']
    for k, t in {'sha256': str, 'test': str, 'cold': str, 'cold_n': int}.items():
        if not isinstance(c.get(k), t):
            raise ValueError(f"the manifest's candidate has no {k} ({t.__name__})")
    if len(m['order']) != m['runs'] or any(o not in ('A', 'B') for o in m['order']):
        raise ValueError('the manifest\'s order is not one A or B a run')
    for k in ('other_max_pct', 'end_load_max'):
        if not isinstance(m['quiet'].get(k), (int, float)):
            raise ValueError(f"the manifest's quiet has no {k}")
    return m


class Run:
    def __init__(self, path, m):
        self.path, self.m = path, m
        self.name = os.path.basename(os.path.normpath(path))
        self.exec_why, self.env_why, self.data_why = [], [], []
        self.frames = collections.defaultdict(list)   # (proc, drive, win) -> [dict]
        self.steps = {}                                # (proc, drive, win, step) -> n
        self.first = collections.defaultdict(list)     # (proc, kind) -> [(trial, build, apply, rest)]
        self.order = None
        self.started = ''
        try:
            with open(os.path.join(path, 'run.json')) as f:
                self.run = json.load(f)
        except (OSError, ValueError) as e:
            self.run = None
            self.exec_why.append(f'no run.json ({e})')
            return
        self.started = self.run.get('started', '')
        self.execution()
        self.environment()
        self.read_rows()
        self.completeness()

    def execution(self):
        r, c = self.run, self.m['candidate']
        if not r.get('ok'):
            self.exec_why.append('the runner failed it: ' + '; '.join(r.get('why', [])[:3]))
        if r.get('bin', {}).get('sha256') != c['sha256']:
            self.exec_why.append(f"binary {r.get('bin', {}).get('sha256', '?')[:12]}, not the manifest's {c['sha256'][:12]}")
        want = [c['test']] + [c['cold']] * c['cold_n']
        got = [p.get('test') for p in r.get('processes', [])]
        if got != want:
            self.exec_why.append(f'processes {len(got)} ({", ".join(sorted(set(got)))}), not the test then {c["cold_n"]} cold')
        env = dict(kv.partition('=')[::2] for kv in self.argv_env())
        self.order = env.get('STEP2_FIRST')
        if self.order not in ('A', 'B'):
            self.exec_why.append('no STEP2_FIRST=A or B in its environment')

    def argv_env(self):
        a = self.run.get('argv', [])
        return [a[i + 1] for i, x in enumerate(a[:-1]) if x == '--env']

    def watch_end(self, name):
        for w in self.run.get('watchers', []):
            if w.get('name') == name:
                try:
                    with open(os.path.join(self.path, w['log']), errors='replace') as f:
                        lines = f.read().splitlines()
                except OSError:
                    return None
                ends = [x for x in lines if x.startswith('WATCH-END')]
                return ends[-1] if ends else None
        return None

    def environment(self):
        qz = self.m['quiet']
        end = self.watch_end(qz.get('watch', 'quiet'))
        mo = end and re.match(r'^WATCH-END other-max (.+?) ([\d.]+)%; load-end ([\d.]+)', end)
        if not mo:
            self.env_why.append('no quiet watcher\'s WATCH-END line (other-max ...; load-end ...)')
        else:
            pct, load = float(mo.group(2)), float(mo.group(3))
            if pct > qz['other_max_pct']:
                self.env_why.append(f'{mo.group(1)} at {pct:.0f}% (limit {qz["other_max_pct"]}%)')
            if load >= qz['end_load_max']:
                self.env_why.append(f'load {load} at the end (limit under {qz["end_load_max"]})')
        if not self.watch_end(self.m.get('env', {}).get('watch', 'env')):
            self.env_why.append('no machine telemetry (the env watcher\'s WATCH-END line)')

    def read_rows(self):
        text = self.m['text']
        try:
            with open(os.path.join(self.path, 'rows.txt'), errors='replace') as f:
                lines = f.readlines()
        except OSError:
            self.data_why.append('no rows.txt')
            return
        for line in lines:
            p = line.rstrip('\n').split('|')
            if len(p) < 3 or p[2] != text:
                continue
            proc, tag = p[0], p[1]
            if tag == 'FRAME' and len(p) == 5 + len(FIELDS):
                d = dict(zip(FIELDS, p[5:]))
                self.frames[(proc, p[3], p[4])].append(d)
            elif tag == 'STEPS' and len(p) == 7:
                self.steps[(proc, p[3], p[4], p[5])] = int(p[6])
            elif tag == 'FIRST' and len(p) == 8:
                self.first[(proc, p[3])].append(tuple(int(x) for x in p[4:8]))
            elif tag in ('FRAME', 'STEPS', 'FIRST'):
                self.data_why.append(f'a malformed {tag} row: {line[:80]!r}')

    def principal(self):
        return self.m['candidate']['test'].rsplit('::', 1)[-1]

    def pop(self, drive, win, proc=None):
        return self.frames.get((proc or self.principal(), drive, win), [])

    def completeness(self):
        why = self.data_why
        for key, fs in self.frames.items():
            idx = [int(f['i']) for f in fs]
            if idx != list(range(len(idx))):
                why.append(f'{"/".join(key)}: draws numbered {idx[:3]}.., not 0..{len(idx) - 1}')
        P = self.principal()
        for drive, (wins, least) in DRIVES.items():
            for win in wins:
                n = len(self.pop(drive, win))
                if n < least:
                    why.append(f'{drive}/{win}: {n} draws, not {least} or more')
                if (P, drive, win, drive) not in self.steps:
                    why.append(f'{drive}/{win}: no STEPS row')
                elif self.steps[(P, drive, win, drive)] != n:
                    why.append(f'{drive}/{win}: STEPS says {self.steps[(P, drive, win, drive)]}, {n} FRAME rows')
        for win in ('layered', 'unlayered'):
            self.step_counts(P, 'trip', win, TRIP)
        for kind in ('first_new', 'first_same'):
            self.step_counts(P, kind, '-', FIRST)
            trials = sorted(t[0] for t in self.first.get((P, kind), []))
            if trials != list(range(FIRST_TRIALS)):
                why.append(f'{kind}: trials {trials[:3]}.. ({len(trials)}), not 0..{FIRST_TRIALS - 1}')
            fresh = [f for f in self.pop(kind, '-') if f['step'] == 'first:open' and f['port'] == 'fresh']
            if len(fresh) != FIRST_TRIALS:
                why.append(f'{kind}: {len(fresh)} fresh first:open draws, not {FIRST_TRIALS}')
        cold = [p['name'] for p in (self.run or {}).get('processes', []) if p.get('name', '').startswith('cold')]
        if len(cold) != self.m['candidate']['cold_n']:
            why.append(f'{len(cold)} cold processes, not {self.m["candidate"]["cold_n"]}')
        for c in cold:
            self.step_counts(c, 'first_cold', '-', FIRST)
            if [t[0] for t in self.first.get((c, 'first_cold'), [])] != [0]:
                why.append(f'{c}: not one first show')
            fresh = [f for f in self.pop('first_cold', '-', c) if f['step'] == 'first:open' and f['port'] == 'fresh']
            if len(fresh) != 1:
                why.append(f'{c}: {len(fresh)} fresh first:open draws, not 1')

    def step_counts(self, proc, drive, win, steps):
        fs = self.pop(drive, win, proc)
        for step, least in steps.items():
            n = sum(1 for f in fs if f['step'] == step)
            said = self.steps.get((proc, drive, win, step))
            if said is None:
                self.data_why.append(f'{proc} {drive}/{win} {step}: no STEPS row')
            elif said != n:
                self.data_why.append(f'{proc} {drive}/{win} {step}: STEPS says {said}, {n} FRAME rows')
            elif n < least:
                self.data_why.append(f'{proc} {drive}/{win} {step}: {n} draws, not {least} or more')

    def valid(self):
        """It executed as the manifest says, on a quiet host."""
        return not (self.exec_why or self.env_why)

    def ok(self):
        return self.valid() and not self.data_why

    # ── the gate's rows, from the draws ──

    def ns(self, fs, field):
        return [int(f[field]) for f in fs]

    def rows(self):
        """(row, limit, value (ms), gate?) for every row."""
        out = []
        reuse = lambda fs: [f for f in fs if f['port'] == 'reuse']
        fresh = lambda fs: [f for f in fs if f['port'] == 'fresh']
        own = lambda fs: [int(f['port_total']) - int(f['port_views']) for f in fs]
        page = reuse(self.pop('i5', 'page'))
        if page:
            out.append(('I5 port own work (i5 page) p99', 0.05, q(own(page), 0.99) / MS, True))
        app = {w: [int(f['app_pre']) for f in self.pop('i5', w) if f['renders'].startswith('app1/')] for w in ('page', 'usage')}
        if app['page'] and app['usage']:
            for p, name in ((0.5, 'p50'), (0.99, 'p99')):
                out.append((f'I5 AppView page - Usage {name}', 0.05, (q(app['page'], p) - q(app['usage'], p)) / MS, True))
        for drive, win in (('stream', 'layered'), ('app', 'layered'), ('beat', 'layered'), ('i5', 'page')):
            fs = reuse(self.pop(drive, win))
            if fs:
                t = self.ns(fs, 'port_total')
                out.append((f'I6 port reuse {drive} ({win}) p99', 0.25, q(t, 0.99) / MS, True))
                out.append((f'I6 port reuse {drive} ({win}) max', 0.25, max(t) / MS, True))
        for drive in ('value', 'scroll', 'resize'):
            fs = fresh(self.pop(drive, 'layered'))
            if fs:
                out.append((f'F6 port fresh {drive} (layered) max', 4.0, max(self.ns(fs, 'port_total')) / MS, True))
        for kind in ('first_new', 'first_same'):
            fs = [f for f in fresh(self.pop(kind, '-')) if f['step'] == 'first:open']
            if fs:
                out.append((f'F6 first show {kind} max', 4.0, max(self.ns(fs, 'port_total')) / MS, True))
        cold = [f for key, fs in self.frames.items() if key[1] == 'first_cold' for f in fs]
        fs = [f for f in fresh(cold) if f['step'] == 'first:open']
        if fs:
            out.append((f'F6 first show first_cold max ({len(fs)} processes)', 4.0, max(self.ns(fs, 'port_total')) / MS, True))
        for drive in ('stream', 'app', 'beat', 'value', 'scroll', 'resize'):
            fs = self.pop(drive, 'layered')
            if fs:
                out.append((f'F13 draw {drive} (layered) p99', 6.94, q(self.ns(fs, 'draw'), 0.99) / MS, False))
        for drive, win, steps in [('trip', 'layered', TRIP)] + [(k, '-', FIRST) for k in ('first_new', 'first_same')]:
            for step in steps:
                fs = [f for f in self.pop(drive, win) if f['step'] == step]
                if fs:
                    out.append((f'F13 draw {drive} {step} p99', 6.94, q(self.ns(fs, 'draw'), 0.99) / MS, False))
        fs = [f for f in cold if f['step'] == 'first:open']
        if fs:
            out.append(('F13 draw first_cold first:open p99', 6.94, q(self.ns(fs, 'draw'), 0.99) / MS, False))
        return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--manifest', required=True)
    ap.add_argument('runs', nargs='*')
    a = ap.parse_args(argv)
    try:
        m = load_manifest(a.manifest)
    except (OSError, ValueError) as e:
        print(f'manifest: {e}')
        return 2
    runs = sorted((Run(p, m) for p in a.runs), key=lambda r: r.started)
    print(f"# Agent pages' timing campaign: {m['policy']}; {m['build']}; {m['text']}\n")
    print('| run | order | execution | environment | completeness |')
    print('|---|---|---|---|---|')
    for r in runs:
        cell = lambda why: 'ok' if not why else '**' + '; '.join(why[:3]) + (f' (+{len(why) - 3})' if len(why) > 3 else '') + '**'
        print(f'| {r.name} | {r.order or "?"} | {cell(r.exec_why)} | {cell(r.env_why)} | {cell(r.data_why)} |')
    judged = [r for r in runs if r.valid()]
    good = [r for r in judged if r.ok()]
    failed, rows = [], collections.OrderedDict()
    for r in judged:
        for name, limit, v, gate in r.rows():
            rows.setdefault((name, limit, gate), {})[r.name] = v
            if gate and v > limit:
                failed.append(f'{r.name}: {name} {v:.3f} ms (limit {limit})')
    # A row a valid run lacks is a completeness failure, said above.
    if judged:
        print('\n| row | limit | ' + ' | '.join(r.name for r in judged) + ' | verdict |')
        print('|---|---|' + '---|' * len(judged) + '---|')
        for (name, limit, gate), vals in rows.items():
            cells = [f'{vals[r.name]:.3f}' if r.name in vals else '–' for r in judged]
            worst = max(vals.values())
            verdict = ('pass' if worst <= limit else f'**FAIL** ({worst:.3f}, {worst / limit:.1f}×)') if gate else ('reported' if worst <= limit else f'reported, over ({worst:.3f})')
            print(f'| {name} | {limit} | ' + ' | '.join(cells) + f' | {verdict} |')
    why = []
    if len(good) != m['runs']:
        why.append(f"{len(good)} valid, complete runs, not the manifest's {m['runs']}")
    elif [r.order for r in good] != m['order']:
        why.append(f"the runs' order {[r.order for r in good]}, not the manifest's {m['order']}")
    if failed:
        verdict, code = 'FAIL', 1
    elif why:
        verdict, code = 'INCOMPLETE (not certified)', 3
    else:
        verdict, code = 'PASS', 0
    print(f'\n**Campaign: {verdict}**')
    for w in failed + why:
        print(f'- {w}')
    return code


if __name__ == '__main__':
    sys.exit(main())
