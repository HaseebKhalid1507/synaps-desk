#!/usr/bin/env python3
"""pages-gate-summary.py --manifest M RUN_DIR...: agent pages' timing campaign judged.

The campaign's manifest (JSON, written before its first run) names what it
measures: the policy revision and the exact build it names, the candidate
binary's SHA-256, its principal test and cold test, the cold processes a
run, the runs and their A/B order, the quiet-host limits, the machine
telemetry's watcher and any source a host lacks (`env.exempt`, a
prospective exception, printed with every run). Each RUN_DIR is one run
from scripts/measure-run.py (run.json, rows.txt, its watchers' logs).
Four things are judged apart, run by run:

- execution: the runner's own verdict (every process exited 0 and ran its
  one test, every watcher reported), the binary the manifest's, the
  processes the manifest's (the principal test once, the cold test
  cold_n times), the run's A/B order the manifest's for its place;
- environment: the quiet watcher's WATCH-END line (the busiest other
  process's share, the 1-minute load at the end, over one sample or more)
  within the limits, and the machine's telemetry recorded: the env
  watcher's records (scripts/measure-env.py), its static facts read at
  its start and end and the same at both, on the manifest's CPU
  (`env.cpu`); every required source read in every sample, its fields
  all there, finite and in order (a reading it couldn't take is
  unavailable, never zero); every process the run ran (the runner's
  ledger, MEASURE_ACTIVE, names it) seen, every thread of it, on that CPU
  alone, and no process the run didn't run. A `WATCH-END` line alone is
  not telemetry;
- completeness: every population the gate reads there, every draw a row
  (`FRAME`, numbered 0..n-1, its fields well formed), each draw what its
  population is (stream, app, beat, I5: the port reused, the app's view
  rendered or not as the drive says; I5's Usage: no port), every step of
  every population there (`n`, 0..steps-1) and holding what it must (an
  update's step, value, scroll and resize, fresh page work: a page view
  rendered in the port's draw; a step may add replayed draws), every
  step's count (`STEPS`, a zero only where a step may draw nothing),
  every first show's trial (`FIRST`) with its one fresh draw, every cold
  process's one first show, every gate row with draws to judge; every
  transition's trial and step in its ledger (`TRIAL`, the step's draws as
  the step counted them, a zero said) and its FRAME rows the ledger's;
  no row of a population, step or trial the campaign doesn't declare;
- budgets, from each draw (never from printed quantiles; nearest rank,
  round((n-1)q)): I5 the port's own work p99 <= 0.05 ms and the app's
  element with the page minus with Usage, p50 and p99, <= 0.05 ms; I6
  the port's reused frames p99 and max <= 0.25 ms; F6 the port's fresh
  frames at most 4 ms (their max: "at most", not a p99).

Reported, not gated: F13, every population's and every step's whole-draw
p99 and max (CPU side only; 6.94 ms beside them), a population with no
draws said so, every frame in one row (an undeclared population or step
in a row of its own, said so); and the paired comparisons, run by run (layered minus
unlayered, each drive; dense minus empty, the neighbour's stream; page
minus Usage, I5), with their median, min and max over the valid runs.

Budgets are judged in every run that executed and was valid, complete or
not: a budget failed in any of them FAILS the campaign. It PASSES only
with exactly the manifest's number of runs that executed, were valid and
complete, in its order, every gate row present and passing in every one;
a PASS is the gated rows' (I5, I6, F6), not the product's performance.
Anything else is INCOMPLETE: not certified. Exit status: 0 PASS, 1 FAIL,
3 INCOMPLETE, 2 a usage or manifest error.
"""
import argparse
import collections
import json
import math
import os
import re
import statistics
import sys

MS = 1e6
F13 = 6.94
WINS3 = ('layered', 'unlayered', 'empty')
WINS2 = ('layered', 'unlayered')
# What each draw of a population must be (by its port's draw and what
# rendered in it).
CLASSES = {
    'reused, the app rendered': lambda f: f['port'] == 'reuse' and f['did']['page'] == 0 and f['did']['app'] == 1,
    "reused, the app's view not rendered": lambda f: f['port'] == 'reuse' and f['did']['page'] == 0 and f['did']['app'] == 0,
    'no port, the app rendered': lambda f: f['port'] == 'none' and f['did']['app'] == 1,
    'the port drawn': lambda f: f['port'] in ('fresh', 'reuse'),
}
# Fresh page work: the port's draw fresh, a page view rendered in it.
FRESH = lambda f: f['port'] == 'fresh' and f['did']['page'] == 1
# The populations the gate reads (step 3b's harness): drive -> (steps a
# window measures: its measured blocks x 50; what each window's draws
# are; what each step must hold: a draw, or fresh page work).
DRIVES = {
    'stream': (550, dict.fromkeys(WINS3, 'reused, the app rendered'), 'a draw'),
    'app': (550, dict.fromkeys(WINS3, 'reused, the app rendered'), 'a draw'),
    'beat': (550, dict.fromkeys(WINS3, "reused, the app's view not rendered"), 'a draw'),
    'value': (350, dict.fromkeys(WINS2, 'the port drawn'), 'fresh page work'),
    'scroll': (350, dict.fromkeys(WINS2, 'the port drawn'), 'fresh page work'),
    'resize': (100, dict.fromkeys(WINS2, 'the port drawn'), 'fresh page work'),
    'i5': (550, {'page': 'reused, the app rendered', 'usage': 'no port, the app rendered'}, 'a draw'),
}
# The round trip's steps with their fewest draws (0: a STEPS row must say
# so); each measured round trip draws on both switches.
TRIP = {'usage:switch': 100, 'usage:next': 0, 'page:switch': 100, 'page:next': 0, 'page:clock': 0}
TRIPS = 100
FIRST = {'first:open': 1, 'first:next': 0, 'first:clock': 0}
FIRST_TRIALS = 20
FIELDS = ['i', 'step', 'n', 'dest', 'renders', 'port', 'draw', 'layout', 'prepaint', 'paint', 'rest', 'port_total', 'port_views', 'app_pre', 'app_paint']
NUMS = ['draw', 'layout', 'prepaint', 'paint', 'rest', 'app_pre', 'app_paint']
# The machine telemetry every run records (POLICY revision 3, "recorded
# with every run"; scripts/measure-env.py's records): the static facts at
# the watcher's start and end, the same at both, the CPU the manifest's;
# each sampled source read in every sample, its fields all there, finite
# and in order; the throttle counters' growth; every measured process
# seen running on the watched CPU alone, every thread of it.
STATIC = {
    'governor': lambda v: isinstance(v, str) and v != '',
    'epp': lambda v: isinstance(v, str) and v != '',
    'no_turbo': lambda v: v in ('0', '1'),
    'sibling': lambda v: isinstance(v, int) and not isinstance(v, bool) and v >= 0,
    'online': lambda v: isinstance(v, str) and re.fullmatch(r'\d+(-\d+)?(,\d+(-\d+)?)*', v) is not None,
    'max_ghz': lambda v: finite(v) and v > 0,
}
# Each sampled source's fields, and what holds among them.
SAMPLED = {
    'freq': (('min', 'median', 'max'), lambda s: 0 < s['min'] <= s['median'] <= s['max']),
    'sibling_busy': (('mean', 'max'), lambda s: 0 <= s['mean'] <= s['max'] <= 100),
    'temp_pkg': (('max',), lambda s: 0 < s['max'] < 150),
    'temp_core': (('max',), lambda s: 0 < s['max'] < 150),
}
SOURCES = tuple(STATIC) + tuple(SAMPLED) + ('throttle', 'affinity')


def finite(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def count(v):
    return isinstance(v, int) and not isinstance(v, bool) and v >= 0


def q(ns, p):
    s = sorted(ns)
    return s[round((len(s) - 1) * p)]


def did(tag):
    """`app1/pane0/uncached0/live0/page0` -> {'app': 1, ...}, or None."""
    out = {}
    for part in tag.split('/'):
        m = re.fullmatch(r'([a-z]+)([01])', part)
        if not m:
            return None
        out[m.group(1)] = int(m.group(2))
    return out if set(out) == {'app', 'pane', 'uncached', 'live', 'page'} else None


def load_manifest(path):
    with open(path) as f:
        m = json.load(f)
    need = {'policy': str, 'build': str, 'text': str, 'runs': int, 'order': list, 'candidate': dict, 'quiet': dict, 'env': dict}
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
    if not count(m['env'].get('cpu')):
        raise ValueError("the manifest's env has no cpu (the CPU the runs are pinned to)")
    ex = m['env'].get('exempt', [])
    if not isinstance(ex, list) or any(x not in SOURCES for x in ex):
        raise ValueError(f"the manifest's env.exempt names a source not among {', '.join(SOURCES)}")
    return m


def telemetry(lines, cpu, procs, exempt=()):
    """The env watcher's records judged against the CPU the campaign
    watches and the processes the run ran: (what's wrong, what was
    recorded). Nothing is taken that isn't whole: a record or field
    missing, malformed or not finite is wrong, never a crash."""
    why, rec = [], {}
    static, run = [], None
    for x in lines:
        tag = next((t for t in ('ENV-STATIC start', 'ENV-STATIC end', 'ENV-RUN') if x.startswith(t + ' ')), None)
        if tag:
            try:
                v = json.loads(x[len(tag) + 1 :])
            except ValueError:
                v = None
            if not isinstance(v, dict):
                why.append(f'a malformed {tag} record')
            elif tag == 'ENV-RUN':
                run = v
            else:
                static.append((tag.split()[1], v))
    if [s for s, _ in static] != ['start', 'end']:
        why.append(f"static facts at {[s for s, _ in static] or 'no point'}, not the watcher's start and end")
    for when, v in static:
        if v.get('cpu') != cpu or isinstance(v.get('cpu'), bool):
            why.append(f"the CPU watched {v.get('cpu')!r}, not the manifest's cpu{cpu} ({when})")
        for k, ok in STATIC.items():
            val = v.get(k)
            if ok(val):
                rec.setdefault(k, val)
                if rec[k] != val:
                    why.append(f'{k} changed during the run ({rec[k]} to {val})')
            elif k not in exempt:
                why.append(f'{k} unavailable ({when})' if val is None else f'{k} not a reading: {val!r} ({when})')
    if not isinstance(run, dict):
        why.append('no ENV-RUN record')
        return why, rec
    n = run.get('samples')
    if not count(n) or n < 1:
        why.append(f'{n!r} samples, not one or more')
        return why, rec
    for k, (fields, holds) in SAMPLED.items():
        s = run.get(k)
        got = s.get('n') if isinstance(s, dict) else None
        if isinstance(s, dict) and got == n and all(finite(s.get(f)) for f in fields) and holds(s):
            rec[k] = s
        elif k in exempt:
            continue
        elif not count(got) or got == 0:
            why.append(f'{k} unavailable' + (f" ({s['unavailable']})" if isinstance(s, dict) and s.get('unavailable') else ''))
        elif got != n:
            why.append(f'{k} unavailable in {n - got} of {n} samples')
        else:
            why.append(f'{k} not a reading: ' + ', '.join(f'{f} {s.get(f)!r}' for f in fields))
    t = run.get('throttle')
    if isinstance(t, dict) and count(t.get('core')) and count(t.get('package')):
        rec['throttle'] = t
    elif 'throttle' not in exempt:
        why.append('throttle counters unavailable' + (f" ({t['unavailable']})" if isinstance(t, dict) and t.get('unavailable') else ''))
    a = run.get('affinity')
    by = a.get('by_process') if isinstance(a, dict) else None
    if isinstance(by, dict) and all(count(a.get(f)) for f in ('ticks', 'between', 'starting')):
        bad = []
        for name in procs:
            p = by.get(name)
            if not isinstance(p, dict) or not count(p.get('n')) or p['n'] < 1 or not isinstance(p.get('cpus'), dict):
                bad.append(f'{name} never seen running')
                continue
            off = {c: k for c, k in p['cpus'].items() if c != str(cpu)}
            if off:
                bad.append(f'{name} seen on cpus {sorted(off)} in {max(off.values())} of {p["n"]} looks, not on cpu{cpu} alone')
        bad += [f'{name}: a process the run did not run' for name in by if name not in procs]
        why += bad
        if not bad:
            rec['affinity'] = a
    elif 'affinity' not in exempt:
        why.append('affinity unavailable' + (f" ({a['unavailable']})" if isinstance(a, dict) and a.get('unavailable') else ''))
    return why, rec


class Run:
    def __init__(self, path, m):
        self.path, self.m = path, m
        self.name = os.path.basename(os.path.normpath(path))
        self.exec_why, self.env_why, self.data_why = [], [], []
        self.frames = collections.defaultdict(list)   # (proc, drive, win) -> [dict]
        self.steps = {}                                # (proc, drive, win, step) -> n
        self.first = collections.defaultdict(list)     # (proc, kind) -> [(trial, build, apply, rest)]
        self.ledger = collections.defaultdict(dict)    # (proc, drive, win) -> {(trial, step): draws}
        self.order = None
        self.started = ''
        self.machine = {}
        self.gates, self.f13, self.pairs = [], [], []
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
        self.gates = self.gate_rows()
        for name, _, v in self.gates:
            if v is None:
                self.data_why.append(f'{name}: no draws to judge')
        self.f13 = self.f13_rows()
        self.pairs = self.paired()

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

    def watch_log(self, name):
        """Watcher `name`'s log lines, or None."""
        for w in self.run.get('watchers', []):
            if w.get('name') == name:
                try:
                    with open(os.path.join(self.path, w['log']), errors='replace') as f:
                        return f.read().splitlines()
                except OSError:
                    return None
        return None

    def environment(self):
        qz = self.m['quiet']
        lines = self.watch_log(qz.get('watch', 'quiet')) or []
        ends = [x for x in lines if x.startswith('WATCH-END')]
        mo = ends and re.match(r'^WATCH-END other-max (.+?) ([\d.]+)%; load-end ([\d.]+); samples (\d+)$', ends[-1])
        if not mo:
            self.env_why.append('no quiet watcher\'s WATCH-END line (other-max ...; load-end ...; samples ...)')
        elif int(mo.group(4)) < 1:
            self.env_why.append('the quiet watcher took no sample')
        else:
            pct, load = float(mo.group(2)), float(mo.group(3))
            if pct > qz['other_max_pct']:
                self.env_why.append(f'{mo.group(1)} at {pct:.0f}% (limit {qz["other_max_pct"]}%)')
            if load >= qz['end_load_max']:
                self.env_why.append(f'load {load} at the end (limit under {qz["end_load_max"]})')
        lines = self.watch_log(self.m['env'].get('watch', 'env'))
        if lines is None:
            self.env_why.append('no machine telemetry (no env watcher log)')
            return
        procs = [p.get('name') for p in self.run.get('processes', [])]
        why, self.machine = telemetry(lines, self.m['env']['cpu'], procs, self.m['env'].get('exempt', []))
        self.env_why += [f'machine telemetry: {w}' for w in why]

    def read_rows(self):
        text = self.m['text']
        try:
            with open(os.path.join(self.path, 'rows.txt'), errors='replace') as f:
                lines = f.readlines()
        except OSError:
            self.data_why.append('no rows.txt')
            return
        for line in lines:
            line = line.rstrip('\n')
            p = line.split('|')
            if len(p) < 3 or p[2] != text:
                continue
            proc, tag = p[0], p[1]
            if tag == 'FRAME' and len(p) == 5 + len(FIELDS):
                d = self.frame(dict(zip(FIELDS, p[5:])))
                if d is None:
                    self.data_why.append(f'a malformed FRAME row: {line[:100]!r}')
                else:
                    self.frames[(proc, p[3], p[4])].append(d)
            elif tag == 'STEPS' and len(p) == 7 and p[6].isdigit():
                self.steps[(proc, p[3], p[4], p[5])] = int(p[6])
            elif tag == 'FIRST' and len(p) == 8 and all(x.isdigit() for x in p[4:8]):
                self.first[(proc, p[3])].append(tuple(int(x) for x in p[4:8]))
            elif tag == 'TRIAL' and len(p) == 8 and p[5].isdigit() and p[7].isdigit():
                at = (int(p[5]), p[6])
                if at in self.ledger[(proc, p[3], p[4])]:
                    self.data_why.append(f'a TRIAL row twice: {line[:100]!r}')
                self.ledger[(proc, p[3], p[4])][at] = int(p[7])
            elif tag in ('FRAME', 'STEPS', 'FIRST', 'TRIAL'):
                self.data_why.append(f'a malformed {tag} row: {line[:100]!r}')

    @staticmethod
    def frame(d):
        """A FRAME row's fields checked: its numbers numbers, its port's
        fields there exactly when it drew; None if not."""
        if not (d['i'].isdigit() and d['n'].isdigit() and all(d[k].isdigit() for k in NUMS)):
            return None
        d['did'] = did(d['renders'])
        drew = d['port'] in ('fresh', 'reuse')
        if d['did'] is None or d['port'] not in ('fresh', 'reuse', 'none'):
            return None
        if drew != (d['port_total'].isdigit() and d['port_views'].isdigit()) or (not drew and (d['port_total'], d['port_views']) != ('-', '-')):
            return None
        if drew and int(d['port_views']) > int(d['port_total']):
            return None
        return d

    def principal(self):
        return self.m['candidate']['test'].rsplit('::', 1)[-1]

    def pop(self, drive, win, proc=None):
        return self.frames.get((proc or self.principal(), drive, win), [])

    def colds(self):
        return [p['name'] for p in (self.run or {}).get('processes', []) if p.get('name', '').startswith('cold')]

    def declared(self):
        """Every population the campaign declares: (proc, drive, window) ->
        (its steps, its trials: a transition's, each with a ledger row a
        step; None for a drive, whose steps are numbered in its rows)."""
        P = self.principal()
        out = {}
        for drive, (_, wins, _) in DRIVES.items():
            for win in wins:
                out[(P, drive, win)] = ((drive,), None)
        for win in WINS2:
            out[(P, 'trip', win)] = (tuple(TRIP), TRIPS)
        for kind in ('first_new', 'first_same'):
            out[(P, kind, '-')] = (tuple(FIRST), FIRST_TRIALS)
        for c in self.colds():
            out[(c, 'first_cold', '-')] = (tuple(FIRST), 1)
        return out

    def completeness(self):
        why = self.data_why
        for key, fs in self.frames.items():
            idx = [int(f['i']) for f in fs]
            if idx != list(range(len(idx))):
                why.append(f'{"/".join(key)}: draws numbered {idx[:3]}.., not 0..{len(idx) - 1}')
        P = self.principal()
        for drive, (steps, wins, need) in DRIVES.items():
            for win, cls in wins.items():
                fs = self.pop(drive, win)
                name = f'{drive}/{win}'
                if len(fs) < steps:
                    why.append(f'{name}: {len(fs)} draws, not {steps} or more')
                if (P, drive, win, drive) not in self.steps:
                    why.append(f'{name}: no STEPS row')
                elif self.steps[(P, drive, win, drive)] != len(fs):
                    why.append(f'{name}: STEPS says {self.steps[(P, drive, win, drive)]}, {len(fs)} FRAME rows')
                bad = [f for f in fs if not CLASSES[cls](f)]
                if bad:
                    why.append(f"{name}: {len(bad)} draws not {cls} (draw {bad[0]['i']}: port {bad[0]['port']}, {bad[0]['renders']})")
                self.each_step(name, fs, steps, {drive: FRESH if need == 'fresh page work' else (lambda f: True)}, need)
        for win in ('layered', 'unlayered'):
            self.step_counts(P, 'trip', win, TRIP)
            fs = self.pop('trip', win)
            self.each_step(f'trip/{win}', fs, TRIPS, {'usage:switch': lambda f: True, 'page:switch': lambda f: True}, 'a draw on each switch')
        for kind in ('first_new', 'first_same'):
            self.step_counts(P, kind, '-', FIRST)
            trials = sorted(t[0] for t in self.first.get((P, kind), []))
            if trials != list(range(FIRST_TRIALS)):
                why.append(f'{kind}: trials {trials[:3]}.. ({len(trials)}), not 0..{FIRST_TRIALS - 1}')
            self.one_fresh_open(kind, self.pop(kind, '-'), FIRST_TRIALS)
        cold = self.colds()
        if len(cold) != self.m['candidate']['cold_n']:
            why.append(f'{len(cold)} cold processes, not {self.m["candidate"]["cold_n"]}')
        for c in cold:
            self.step_counts(c, 'first_cold', '-', FIRST)
            if [t[0] for t in self.first.get((c, 'first_cold'), [])] != [0]:
                why.append(f'{c}: not one first show')
            self.one_fresh_open(c, self.pop('first_cold', '-', c), 1)
        self.nothing_undeclared()

    def nothing_undeclared(self):
        """Every FRAME, STEPS and TRIAL row in a declared population and
        step; every transition's trial and step in its ledger, a zero
        said, and its FRAME rows the ledger's."""
        why, dec = self.data_why, self.declared()
        for key, fs in self.frames.items():
            name = f'{key[0]} {key[1]}/{key[2]}'
            if key not in dec:
                why.append(f'{name}: an undeclared population ({len(fs)} draws)')
                continue
            steps, trials = dec[key]
            for step, k in collections.Counter(f['step'] for f in fs if f['step'] not in steps).items():
                why.append(f'{name}: {k} draws of an undeclared step {step}')
            if trials is not None:
                ns = [int(f['n']) for f in fs]
                if ns != sorted(ns):
                    k = next(i for i in range(1, len(ns)) if ns[i] < ns[i - 1])
                    why.append(f"{name}: trials out of order (draw {fs[k]['i']}: trial {ns[k]} after {ns[k - 1]})")
                out = sorted({int(f['n']) for f in fs if int(f['n']) >= trials})
                if out:
                    why.append(f'{name}: {sum(1 for f in fs if int(f["n"]) >= trials)} draws in trials not 0..{trials - 1} ({", ".join(map(str, out[:3]))})')
        for (proc, drive, win, step) in self.steps:
            key = (proc, drive, win)
            if key not in dec:
                if key not in self.frames:
                    why.append(f'{proc} {drive}/{win}: a STEPS row for an undeclared population')
            elif step not in dec[key][0]:
                why.append(f'{proc} {drive}/{win}: a STEPS row for an undeclared step {step}')
        for key, rows in self.ledger.items():
            steps, trials = dec.get(key, ((), None))
            for n, step in sorted(rows):
                if trials is None or n >= trials or step not in steps:
                    why.append(f'{key[0]} {key[1]}/{key[2]}: a ledger row for trial {n} {step}, not a declared trial and step')
        for key, (steps, trials) in dec.items():
            if trials is None:
                continue
            drew = collections.Counter((int(f['n']), f['step']) for f in self.frames.get(key, []))
            rows = self.ledger.get(key, {})
            for n in range(trials):
                for step in steps:
                    name = f'{key[0]} {key[1]}/{key[2]} trial {n} {step}'
                    if (n, step) not in rows:
                        why.append(f'{name}: no ledger row')
                    elif rows[(n, step)] != drew[(n, step)]:
                        why.append(f'{name}: its ledger says {rows[(n, step)]} draws, {drew[(n, step)]} FRAME rows')

    def each_step(self, name, fs, steps, needs, what):
        """Every step 0..steps-1 there, in order, each holding `needs`
        (step -> what one of its draws must be)."""
        ns = [int(f['n']) for f in fs]
        if ns != sorted(ns) or (ns and ns[-1] >= steps):
            self.data_why.append(f'{name}: steps out of order or past {steps - 1}')
        by = collections.defaultdict(list)
        for f in fs:
            by[int(f['n'])].append(f)
        lacking = [k for k in range(steps) if not all(any(f['step'] == s and ok(f) for f in by[k]) for s, ok in needs.items())]
        if lacking:
            self.data_why.append(f'{name}: {len(lacking)} of {steps} steps without {what} (step {lacking[0]} the first)')

    def one_fresh_open(self, name, fs, trials):
        by = collections.Counter(int(f['n']) for f in fs if f['step'] == 'first:open' and FRESH(f))
        wrong = [t for t in range(trials) if by[t] != 1]
        if wrong or sum(by.values()) != trials:
            self.data_why.append(f'{name}: {trials - len(wrong)} of {trials} trials with one fresh first:open draw (trial {wrong[0] if wrong else "?"} not)')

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
        """It executed as the manifest says, on a quiet host, its machine recorded."""
        return not (self.exec_why or self.env_why)

    def ok(self):
        return self.valid() and not self.data_why

    # ── the gate's rows, from the draws ──

    def ns(self, fs, field):
        return [int(f[field]) for f in fs]

    def cold(self):
        return [f for key, fs in self.frames.items() if key[1] == 'first_cold' for f in fs]

    def gate_rows(self):
        """(row, limit, value in ms or None: no draws) for every gate row,
        always each of them."""
        out = []
        reuse = lambda fs: [f for f in fs if f['port'] == 'reuse']
        fresh = lambda fs: [f for f in fs if f['port'] == 'fresh']
        own = lambda fs: [int(f['port_total']) - int(f['port_views']) for f in fs]
        page = reuse(self.pop('i5', 'page'))
        out.append(('I5 port own work (i5 page) p99', 0.05, q(own(page), 0.99) / MS if page else None))
        app = {w: [int(f['app_pre']) for f in self.pop('i5', w) if f['did']['app'] == 1] for w in ('page', 'usage')}
        for p, name in ((0.5, 'p50'), (0.99, 'p99')):
            both = app['page'] and app['usage']
            out.append((f'I5 AppView page - Usage {name}', 0.05, (q(app['page'], p) - q(app['usage'], p)) / MS if both else None))
        for drive, win in (('stream', 'layered'), ('app', 'layered'), ('beat', 'layered'), ('i5', 'page')):
            t = self.ns(reuse(self.pop(drive, win)), 'port_total')
            out.append((f'I6 port reuse {drive} ({win}) p99', 0.25, q(t, 0.99) / MS if t else None))
            out.append((f'I6 port reuse {drive} ({win}) max', 0.25, max(t) / MS if t else None))
        for drive in ('value', 'scroll', 'resize'):
            t = self.ns(fresh(self.pop(drive, 'layered')), 'port_total')
            out.append((f'F6 port fresh {drive} (layered) max', 4.0, max(t) / MS if t else None))
        for kind in ('first_new', 'first_same'):
            t = self.ns([f for f in fresh(self.pop(kind, '-')) if f['step'] == 'first:open'], 'port_total')
            out.append((f'F6 first show {kind} max', 4.0, max(t) / MS if t else None))
        t = self.ns([f for f in fresh(self.cold()) if f['step'] == 'first:open'], 'port_total')
        out.append(('F6 first show first_cold max (the cold processes pooled)', 4.0, max(t) / MS if t else None))
        return out

    def f13_rows(self):
        """(population, (draws, p99, max) in ms, or None: no draws) for
        every declared population and step (reported, not gated), then
        one for each undeclared one seen: every frame is in one row."""
        dec, P = self.declared(), self.principal()

        def name(proc, drive, win, step):
            key = (proc, drive, win)
            if key not in dec:
                return f'{proc} {drive} ({win}) {step} (undeclared)'
            odd = step not in dec[key][0]
            if drive in DRIVES:
                return f'{drive} ({win}) {step} (undeclared)' if odd else f'{drive} ({win})'
            if drive == 'trip':
                return f'trip ({win}) {step}' + (' (undeclared)' if odd else '')
            if drive == 'first_cold':
                return f"first_cold {step} (the cold processes pooled{'; undeclared' if odd else ''})"
            return f'{drive} {step}' + (' (undeclared)' if odd else '')

        rows = collections.OrderedDict()
        for drive, (_, wins, _) in DRIVES.items():
            for win in wins:
                rows[name(P, drive, win, drive)] = []
        for win in WINS2:
            for step in TRIP:
                rows[name(P, 'trip', win, step)] = []
        for kind in ('first_new', 'first_same'):
            for step in FIRST:
                rows[name(P, kind, '-', step)] = []
        for step in FIRST:
            rows[f'first_cold {step} (the cold processes pooled)'] = []
        extra = collections.defaultdict(list)
        for (proc, drive, win), fs in self.frames.items():
            for f in fs:
                k = name(proc, drive, win, f['step'])
                (rows[k] if k in rows else extra[k]).append(f)
        rows.update(sorted(extra.items()))
        out = []
        for k, fs in rows.items():
            t = self.ns(fs, 'draw')
            out.append((k, (len(t), q(t, 0.99) / MS, max(t) / MS) if t else None))
        return out

    def paired(self):
        """(comparison, value in ms or None) run by run (reported, not
        gated): layered minus unlayered, each drive, the port's (its
        gated draws: reused, or fresh for an update) and the whole draw's
        p50 and p99; dense minus empty for the neighbour's stream; page
        minus Usage for I5 (the app's element, and the whole draw)."""
        out = []
        port = lambda fs, kind: self.ns([f for f in fs if f['port'] == kind], 'port_total')

        def delta(name, a, b):
            for p, pn in ((0.5, 'p50'), (0.99, 'p99')):
                out.append((f'{name} {pn}', (q(a, p) - q(b, p)) / MS if a and b else None))

        for drive in ('stream', 'app', 'beat', 'value', 'scroll', 'resize'):
            kind = 'fresh' if DRIVES[drive][2] == 'fresh page work' else 'reuse'
            la, un = self.pop(drive, 'layered'), self.pop(drive, 'unlayered')
            delta(f'{drive}: layered - unlayered, port {kind}', port(la, kind), port(un, kind))
            delta(f'{drive}: layered - unlayered, draw', self.ns(la, 'draw'), self.ns(un, 'draw'))
        de, em = self.pop('stream', 'layered'), self.pop('stream', 'empty')
        delta('stream: dense - empty, port reuse', port(de, 'reuse'), port(em, 'reuse'))
        delta('stream: dense - empty, draw', self.ns(de, 'draw'), self.ns(em, 'draw'))
        pg, us = self.pop('i5', 'page'), self.pop('i5', 'usage')
        delta('i5: page - Usage, AppView', self.ns(pg, 'app_pre'), self.ns(us, 'app_pre'))
        delta('i5: page - Usage, draw', self.ns(pg, 'draw'), self.ns(us, 'draw'))
        return out


def cell(why):
    return 'ok' if not why else '**' + '; '.join(why[:3]) + (f' (+{len(why) - 3})' if len(why) > 3 else '') + '**'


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
    ex = m['env'].get('exempt', [])
    if ex:
        print(f"Telemetry sources exempt by the manifest (a prospective exception): {', '.join(ex)}.\n")
    print('| run | order | execution | environment | completeness | machine |')
    print('|---|---|---|---|---|---|')
    for r in runs:
        mc = r.machine
        f = mc.get('freq')
        machine = '; '.join(
            x
            for x in (
                ' '.join(f'{k} {mc[k]}' for k in STATIC if k in mc),
                f"{f['min']:.2f}/{f['median']:.2f}/{f['max']:.2f} GHz" if f else '',
                f"sibling max {mc['sibling_busy']['max']:.0f}%" if 'sibling_busy' in mc else '',
                f"pkg {mc['temp_pkg']['max']:.0f} C" if 'temp_pkg' in mc else '',
                f"throttle +{mc['throttle']['core']}/+{mc['throttle']['package']}" if 'throttle' in mc else '',
            )
            if x
        )
        print(f'| {r.name} | {r.order or "?"} | {cell(r.exec_why)} | {cell(r.env_why)} | {cell(r.data_why)} | {machine or "–"} |')
    judged = [r for r in runs if r.valid()]
    good = [r for r in judged if r.ok()]
    failed = []
    for r in judged:
        for name, limit, v in r.gates:
            if v is not None and v > limit:
                failed.append(f'{r.name}: {name} {v:.3f} ms (limit {limit})')
    if judged:
        names = ' | '.join(r.name for r in judged)
        line = '|---|' + '---|' * (len(judged) + 1)
        print(f'\n## Gated rows (ms)\n\n| row | limit | {names} | verdict |\n{line}---|')
        for k, (name, limit, _) in enumerate(judged[0].gates):
            vals = [r.gates[k][2] for r in judged]
            seen = [v for v in vals if v is not None]
            worst = max(seen) if seen else None
            if worst is not None and worst > limit:
                verdict = f'**FAIL** ({worst:.3f}, {worst / limit:.1f}×)'
            elif len(seen) < len(vals):
                verdict = '**no draws** in ' + ', '.join(r.name for r, v in zip(judged, vals) if v is None)
            else:
                verdict = 'pass'
            print(f'| {name} | {limit} | ' + ' | '.join('–' if v is None else f'{v:.3f}' for v in vals) + f' | {verdict} |')
        print(f'\n## F13, whole-window draw (CPU side only): reported, not gated\n\nEach cell: p99 / max (draws). {F13} ms beside them.\n\n| population | {names} | report |\n|---|' + '---|' * (len(judged) + 1))
        names13 = list(collections.OrderedDict.fromkeys(name for r in judged for name, _ in r.f13))
        for name in names13:
            vals = [dict(r.f13).get(name) for r in judged]
            over = [v for v in vals if v and v[2] > F13]
            seen = [v for v in vals if v]
            if not seen:
                report = 'no draws'
            elif over:
                report = f"over: p99 {max(v[1] for v in seen):.3f}, max {max(v[2] for v in seen):.3f}"
            else:
                report = 'within'
            cells = ['0 draws' if v is None else f'{v[1]:.3f} / {v[2]:.3f} ({v[0]})' for v in vals]
            print(f'| {name} | ' + ' | '.join(cells) + f' | {report} |')
        print(f'\n## Paired comparisons (ms), run by run: reported, not gated\n\nThe run is the unit: median, min and max over the valid runs.\n\n| comparison | {names} | median | min | max |\n|---|' + '---|' * (len(judged) + 3))
        for k, (name, _) in enumerate(judged[0].pairs):
            vals = [r.pairs[k][1] for r in judged]
            seen = [v for v in vals if v is not None]
            spread = [f'{statistics.median(seen):.3f}', f'{min(seen):.3f}', f'{max(seen):.3f}'] if seen else ['–'] * 3
            print(f'| {name} | ' + ' | '.join('–' if v is None else f'{v:.3f}' for v in vals) + ' | ' + ' | '.join(spread) + ' |')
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
        verdict, code = "PASS: the gated rows (I5, I6, F6) in every run; F13 and the comparisons are reported, not gated. Not an approval of the product's whole performance", 0
    print(f'\n**Campaign: {verdict}**')
    for w in failed + why:
        print(f'- {w}')
    return code


if __name__ == '__main__':
    sys.exit(main())
