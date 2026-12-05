#!/usr/bin/env python3
"""pages-gate-summary.py --manifest M RUN_DIR...: agent pages' timing campaign judged.

The campaign's manifest (JSON, written before its first run) names what it
measures: the policy revision and the exact build it names, the candidate
binary's SHA-256, its principal test and cold test, the cold processes a
run, the runs and their A/B order, the quiet-host limits, the machine
telemetry's watcher and any source a host lacks (`env.exempt`, a
prospective exception, printed with every run), and every watcher a run
has. Each RUN_DIR is one run from scripts/measure-run.py (run.json,
rows.txt, its watchers' logs), run with `--rows FRAME,STEPS,FIRST,TRIAL`.

Nothing is read loosely. Every input is read against its schema, and
anything else is never skipped, merged or overwritten: a file that can't
be read whole (gone, not UTF-8, its last line cut short); a JSON key twice,
a NaN or an infinity; a record or field missing, unknown, of the wrong
type or out of range; a record or row twice, out of its order, of a kind,
process, population, step or trial the campaign doesn't declare, or of
another text; a count that isn't its rows (the runner's row count, a
population's STEPS, a transition's ledger, a first show's draws to rest,
the telemetry's samples and looks). Each makes its run invalid or
incomplete, and the campaign is never PASS with it.
Four things are judged apart, run by run:

- execution: run.json the runner's whole record (its argv parsed as the
  runner's flags: the manifest's tests, cold processes, rows and
  watchers, STEP2_FIRST once), every process exited 0 and ran its one
  test, every watcher reported, the binary the manifest's, the processes
  the manifest's (the principal test once, then cold1..coldN), the run's
  A/B order the manifest's for its place;
- environment: the quiet watcher's WATCH-END line, once and last (the
  busiest other process's share, the 1-minute load at the end, over one
  sample or more) within the limits, and the machine's telemetry: the env
  watcher's log exactly its four records in order (ENV-STATIC start,
  ENV-RUN, ENV-STATIC end, WATCH-END with ENV-RUN's samples), each whole
  (scripts/measure-env.py); its static facts the same at start and end,
  on the manifest's CPU (`env.cpu`); every required source read in every
  sample, its fields finite and in order (a reading it couldn't take is
  unavailable, never zero); every look accounted for (its ticks: no
  process, a process gone, a process starting, a look at one), none
  failed; every process the run ran seen, under the runner's pid, every
  thread of it, on that CPU alone in every look, and no process the run
  didn't run;
- completeness: every population the gate reads there, every draw a row
  (`FRAME`, numbered 0..n-1, its fields well formed), each draw what its
  population is (stream, app, beat, I5: the port reused, the app's view
  rendered or not as the drive says; I5's Usage: no port), every step of
  every population there (`n`, 0..steps-1) and holding what it must (an
  update's step, value, scroll and resize, fresh page work: a page view
  rendered in the port's draw; a step may add replayed draws), every
  step's count (`STEPS`, once, in its order, a zero only where a step may
  draw nothing), every first show's trial (`FIRST`, in order) with its one
  fresh draw and its draws to rest its FRAME rows', every cold process's
  one first show, every gate row with draws to judge; every transition's
  trial and step in its ledger (`TRIAL`, in order, the step's draws as the
  step counted them, a zero said) and its FRAME rows the ledger's; no row
  of a population, step, trial or text the campaign doesn't declare; and
  every FRAME row in rows.txt reported in F13;
- budgets, from each draw (never from printed quantiles; nearest rank,
  round((n-1)q)): I5 the port's own work p99 <= 0.05 ms and the app's
  element with the page minus with Usage, p50 and p99, <= 0.05 ms; I6
  the port's reused frames p99 and max <= 0.25 ms; F6 the port's fresh
  frames at most 4 ms (their max: "at most", not a p99).

Reported, not gated: F13, every population's and every step's whole-draw
p99 and max (CPU side only; 6.94 ms beside them), a population with no
draws said so, every frame in one row (an undeclared population or step,
or another text's, in a row of its own, said so; the FRAME rows reported
against rows.txt's); and the paired comparisons, run by run (layered minus
unlayered, each drive; dense minus empty, the neighbour's stream; page
minus Usage, I5), with their median, min and max over the valid runs.

Budgets are judged in every run that executed and was valid, complete or
not: a budget failed in any of them FAILS the campaign. It PASSES only
with exactly the manifest's number of runs that executed, were valid and
complete, each one run once (its run.json and its rows.txt its own), in its order, every gate row present and
passing in every one; a PASS is the gated rows' (I5, I6, F6), not the
product's performance. Anything else is INCOMPLETE: not certified. Exit
status: 0 PASS, 1 FAIL, 3 INCOMPLETE, 2 a usage or manifest error.
"""
import argparse
import collections
import datetime
import hashlib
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
# rows.txt's rows (the harness's, each after its process's name): their
# fields. Nothing else is a row of this campaign.
ROWS = {'FRAME': 5 + len(FIELDS), 'STEPS': 7, 'FIRST': 8, 'TRIAL': 8}
NAT = re.compile(r'0|[1-9][0-9]*')
WORD = re.compile(r'[a-z0-9_]+')
TEXT = re.compile(r'[a-z0-9_]+(?:-[a-z0-9_]+)*')
WIN = re.compile(r'-|[a-z0-9_]+')
STEP = re.compile(r'[a-z0-9_]+(?::[a-z0-9_]+)?')
DESTS = ('page', 'usage', 'view', 'session')
RENDERS = re.compile(r'app([01])/pane([01])/uncached([01])/live([01])/page([01])')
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
    'online': lambda v: isinstance(v, str) and re.fullmatch(r'[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*', v) is not None,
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
# The env watcher's log: these records, in this order, nothing else.
ENV_LOG = ('ENV-STATIC start', 'ENV-RUN', 'ENV-STATIC end', 'WATCH-END')


def finite(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def count(v):
    return isinstance(v, int) and not isinstance(v, bool) and v >= 0


# ── strict reading: a record is whole and known, or it isn't taken ──


class Bad(ValueError):
    """An input not its schema: never a crash, never taken."""


def strict_json(text):
    """JSON as these scripts write it: no key twice, no NaN or infinity."""

    def obj(pairs):
        out = {}
        for k, v in pairs:
            if k in out:
                raise Bad(f'key {k!r} twice')
            out[k] = v
        return out

    def num(s):
        v = float(s)
        if not math.isfinite(v):
            raise Bad(f'{s} not a finite number')
        return v

    def const(c):
        raise Bad(f'{c} not JSON')

    try:
        return json.loads(text, object_pairs_hook=obj, parse_float=num, parse_constant=const)
    except Bad:
        raise
    except (ValueError, RecursionError) as e:
        raise Bad(f'not JSON ({e})') from None


def read_text(path):
    """A file's text, read whole: UTF-8, its last line ended. Bad if not."""
    try:
        with open(path, 'rb') as f:
            b = f.read()
    except OSError as e:
        raise Bad(f'unreadable ({e.strerror or e})') from None
    try:
        s = b.decode('utf-8')
    except UnicodeDecodeError:
        raise Bad('not UTF-8') from None
    return s


def read_lines(path):
    s = read_text(path)
    if s and not s.endswith('\n'):
        raise Bad('its last line cut short')
    return s.split('\n')[:-1]


def read_json(path):
    return strict_json(read_text(path))


nat = count


def pos(v):
    return count(v) and v > 0


def text(v):
    return isinstance(v, str) and v != ''


def flag(v):
    return isinstance(v, bool)


def integer(v):
    return isinstance(v, int) and not isinstance(v, bool)


def maybe(p):
    return lambda v: v is None or p(v)


def when(v):
    """run.json's time (`%Y-%m-%dT%H:%M:%S%z`), or None."""
    if not isinstance(v, str) or not re.fullmatch(r'[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}[+-][0-9]{4}', v):
        return None
    try:
        return datetime.datetime.strptime(v, '%Y-%m-%dT%H:%M:%S%z')
    except ValueError:
        return None


def cpu_list(v):
    return isinstance(v, str) and re.fullmatch(r'[0-9]+(-[0-9]+)?(,[0-9]+(-[0-9]+)?)*', v) is not None


def hex64(v):
    return isinstance(v, str) and re.fullmatch(r'[0-9a-f]{64}', v) is not None


def short(v):
    s = repr(v)
    return s if len(s) <= 40 else s[:37] + '...'


def shape(v, s, at=''):
    """Where `v` isn't schema `s`: [] if nowhere. `s`: a predicate; a dict,
    an object of exactly those keys (a key ending `?` may be absent); a
    one-item list, a list of those; ('map', key predicate, s), an object
    of any keys; ('or', s, ...), any one of them."""
    sub = lambda k: f'{at}.{k}' if at else str(k)
    if isinstance(s, dict):
        if not isinstance(v, dict):
            return [f'{at or "it"} {short(v)}, not an object']
        keys = {k.rstrip('?'): k.endswith('?') for k in s}
        out = [f'{sub(k)} missing' for k, opt in keys.items() if not opt and k not in v]
        out += [f'{sub(k)} not its field' for k in v if k not in keys]
        for k, sk in s.items():
            if k.rstrip('?') in v:
                out += shape(v[k.rstrip('?')], sk, sub(k.rstrip('?')))
        return out
    if isinstance(s, list):
        if not isinstance(v, list):
            return [f'{at or "it"} {short(v)}, not a list']
        return [w for k, x in enumerate(v) for w in shape(x, s[0], sub(k))]
    if isinstance(s, tuple) and s[0] == 'map':
        if not isinstance(v, dict):
            return [f'{at or "it"} {short(v)}, not an object']
        return [w for k, x in v.items() for w in ([] if s[1](k) else [f'{sub(k)}: not a key here']) + shape(x, s[2], sub(k))]
    if isinstance(s, tuple) and s[0] == 'or':
        tries = [shape(v, alt, at) for alt in s[1:]]
        return [] if any(not t for t in tries) else min(tries, key=len)
    return [] if s(v) else [f'{at or "it"} {short(v)}']


def say(what, errs):
    return f'{what} ({"; ".join(errs[:3])}' + (f'; +{len(errs) - 3}' if len(errs) > 3 else '') + ')'


# The manifest's schema.
MANIFEST = {
    'policy': text,
    'build': text,
    'text': lambda v: isinstance(v, str) and TEXT.fullmatch(v) is not None,
    'runs': pos,
    'order': [lambda v: v in ('A', 'B')],
    'candidate': {'sha256': hex64, 'test': text, 'cold': text, 'cold_n': nat},
    'quiet': {'watch': text, 'other_max_pct': finite, 'end_load_max': finite},
    'env': {'watch': text, 'cpu': nat, 'exempt?': [lambda v: v in SOURCES]},
    'watchers': [text],
}
# run.json, as scripts/measure-run.py writes it.
RUN = {
    'argv': [text],
    'started': lambda v: when(v) is not None,
    'ended': lambda v: when(v) is not None,
    'why': [text],
    'bin': {'path': text, 'sha256': hex64, 'size': nat, 'mtime': nat},
    'expected': {'tests': [text], 'cold': maybe(text), 'cold_n': nat, 'processes': nat},
    'processes': [
        {
            'name': text,
            'test': text,
            'argv': [text],
            'pid': pos,
            'log': text,
            'rc': integer,
            'timed_out': flag,
            'seconds': lambda v: finite(v) and v >= 0,
            'ran': maybe(nat),
            'result': ('or', lambda v: v is None, {'status': text, 'passed': nat, 'failed': nat}),
            'ok': flag,
            'why': [text],
        }
    ],
    'watchers': [{'name': text, 'cmd': text, 'log': text, 'rc': integer, 'ok': flag, 'why': [text]}],
    'rows': nat,
    'ok': flag,
}
# The runner's flags (scripts/measure-run.py): how many times each may be
# given (None: any).
FLAGS = {'--bin': 1, '--out': 1, '--test': 1, '--cold': 1, '--cold-n': 1, '--timeout': 1, '--cold-timeout': 1, '--pin': 1, '--cwd': 1, '--env': None, '--watch': None, '--rows': 1}
# The env watcher's records (scripts/measure-env.py).
ENV_STATIC = {'cpu': nat, 'governor': maybe(text), 'epp': maybe(text), 'no_turbo': maybe(text), 'sibling': maybe(nat), 'max_ghz': maybe(finite), 'online': maybe(text)}


def sampled(fields):
    return ('or', {'n': pos, **{f: finite for f in fields}}, {'n': lambda v: v == 0 and count(v), 'unavailable': text})


ENV_RUN = {
    'samples': nat,
    **{k: sampled(fields) for k, (fields, _) in SAMPLED.items()},
    'throttle': ('or', {'core': nat, 'package': nat}, {'unavailable': text}),
    'affinity': (
        'or',
        {
            'tick': lambda v: finite(v) and v > 0,
            'ticks': nat,
            'between': nat,
            'gone': nat,
            'starting': nat,
            'ledger_failed': nat,
            'ledger_why': maybe(text),
            'by_process': ('map', text, {'pid': pos, 'n': pos, 'failed': nat, 'why': maybe(text), 'cpus': ('map', cpu_list, pos)}),
        },
        {'unavailable': text},
    ),
}


def q(ns, p):
    s = sorted(ns)
    return s[round((len(s) - 1) * p)]


def did(tag):
    """`app1/pane0/uncached0/live0/page0` -> {'app': 1, ...}, or None."""
    m = RENDERS.fullmatch(tag)
    return dict(zip(('app', 'pane', 'uncached', 'live', 'page'), map(int, m.groups()))) if m else None


def load_manifest(path):
    m = read_json(path)
    errs = shape(m, MANIFEST)
    if errs:
        raise ValueError('; '.join(errs[:3]))
    if len(m['order']) != m['runs']:
        raise ValueError('the manifest\'s order is not one A or B a run')
    w = m['watchers']
    if len(set(w)) != len(w) or m['quiet']['watch'] not in w or m['env']['watch'] not in w or m['quiet']['watch'] == m['env']['watch']:
        raise ValueError("the manifest's watchers are not each named once, its quiet and env watchers two of them")
    ex = m['env'].get('exempt', [])
    if len(set(ex)) != len(ex):
        raise ValueError("the manifest's env.exempt names a source twice")
    return m


def telemetry(lines, cpu, procs, exempt=()):
    """The env watcher's records judged against the CPU the campaign
    watches and the processes the run ran (`procs`: name -> the runner's
    pid): (what's wrong, what was recorded). Nothing is taken that isn't
    whole: a record out of its place, twice or missing, a field missing,
    unknown, malformed or not finite is wrong, never a crash."""
    why, rec = [], {}
    tags = [next((t for t in ENV_LOG[:3] if x.startswith(t + ' ')), 'WATCH-END' if x.startswith('WATCH-END') else repr(x[:20])) for x in lines]
    if tags != list(ENV_LOG):
        return [f"records {', '.join(tags) or 'none'}; not {', '.join(ENV_LOG)}"], rec
    recs = []
    for x, tag in zip(lines, ENV_LOG[:3]):
        try:
            v = strict_json(x[len(tag) + 1 :])
        except Bad as e:
            why.append(f'a malformed {tag} record ({e})')
            continue
        errs = shape(v, ENV_RUN if tag == 'ENV-RUN' else ENV_STATIC)
        if errs:
            why.append(say(f'a malformed {tag} record', errs))
        else:
            recs.append(v)
    end = re.fullmatch(r'WATCH-END env samples (0|[1-9][0-9]*)', lines[3])
    if not end:
        why.append(f'a malformed WATCH-END line: {lines[3][:60]!r}')
    if why:
        return why, rec
    start, run, stop = recs
    if int(end.group(1)) != run['samples']:
        why.append(f"its WATCH-END says {end.group(1)} samples, its ENV-RUN {run['samples']}")
    for when_, v in (('start', start), ('end', stop)):
        if v['cpu'] != cpu:
            why.append(f"the CPU watched {v['cpu']!r}, not the manifest's cpu{cpu} ({when_})")
        for k, ok in STATIC.items():
            val = v[k]
            if ok(val):
                rec.setdefault(k, val)
                if rec[k] != val:
                    why.append(f'{k} changed during the run ({rec[k]} to {val})')
            elif val is not None:
                why.append(f'{k} not a reading: {val!r} ({when_})')
            elif k not in exempt:
                why.append(f'{k} unavailable ({when_})')
    n = run['samples']
    if n < 1:
        why.append(f'{n!r} samples, not one or more')
        return why, rec
    for k, (fields, holds) in SAMPLED.items():
        s = run[k]
        if s['n'] == n and holds(s):
            rec[k] = s
        elif s['n'] > n:
            why.append(f'{k} read in {s["n"]} samples, more than the {n} taken')
        elif k in exempt and s['n'] < n:
            continue
        elif s['n'] == 0:
            why.append(f"{k} unavailable ({s['unavailable']})")
        elif s['n'] != n:
            why.append(f'{k} unavailable in {n - s["n"]} of {n} samples')
        else:
            why.append(f'{k} not a reading: ' + ', '.join(f'{f} {s[f]!r}' for f in fields))
    t = run['throttle']
    if 'unavailable' not in t:
        rec['throttle'] = t
    elif 'throttle' not in exempt:
        why.append(f"throttle counters unavailable ({t['unavailable']})")
    a = run['affinity']
    if 'unavailable' in a:
        if 'affinity' not in exempt:
            why.append(f"affinity unavailable ({a['unavailable']})")
        return why, rec
    by, bad = a['by_process'], []
    looks = a['between'] + a['gone'] + a['starting'] + a['ledger_failed'] + sum(p['n'] for p in by.values())
    if looks != a['ticks']:
        bad.append(f"{looks} looks, not its {a['ticks']} ticks")
    if (a['ledger_why'] is None) != (a['ledger_failed'] == 0):
        bad.append(f"the runner's ledger failed {a['ledger_failed']} times, its why {a['ledger_why']!r}")
    elif a['ledger_failed']:
        bad.append(f"the runner's ledger unreadable in {a['ledger_failed']} of {a['ticks']} looks ({a['ledger_why']})")
    for name, pid in procs.items():
        p = by.get(name)
        if p is None:
            bad.append(f'{name} never seen running')
            continue
        if p['pid'] != pid:
            bad.append(f"{name} seen as pid {p['pid']}, not the runner's {pid}")
        if (p['why'] is None) != (p['failed'] == 0) or p['failed'] > p['n']:
            bad.append(f"{name}: {p['failed']} of its {p['n']} looks failed, its why {p['why']!r}")
        elif p['failed']:
            bad.append(f"{name}: {p['failed']} of its {p['n']} looks failed ({p['why']})")
        off = {c: k for c, k in p['cpus'].items() if c != str(cpu)}
        if off:
            bad.append(f'{name} seen on cpus {sorted(off)} in {max(off.values())} of {p["n"]} looks, not on cpu{cpu} alone')
        elif p['cpus'].get(str(cpu), 0) != p['n']:
            bad.append(f"{name} seen on cpu{cpu} in {p['cpus'].get(str(cpu), 0)} of {p['n']} looks")
    bad += [f'{name}: a process the run did not run' for name in by if name not in procs]
    why += bad
    if not bad:
        rec['affinity'] = a
    return why, rec


class Run:
    def __init__(self, path, m):
        self.path, self.m = path, m
        self.name = os.path.basename(os.path.normpath(path))
        self.real = os.path.realpath(path)
        self.digest = self.rows_digest = None
        self.exec_why, self.env_why, self.data_why = [], [], []
        self.frames = collections.defaultdict(list)    # (proc, drive, win) -> [dict]: the manifest's text
        self.other = collections.defaultdict(list)     # (proc, drive, win, text) -> [dict]: another text's
        self.steps = {}                                 # (proc, drive, win, step) -> n
        self.steps_seen = collections.defaultdict(list)  # (proc, drive, win) -> [step], as read
        self.first = collections.defaultdict(list)      # (proc, kind) -> [(trial, build, apply, rest)], as read
        self.ledger = collections.defaultdict(dict)     # (proc, drive, win) -> {(trial, step): draws}
        self.ledger_seq = collections.defaultdict(list)  # (proc, drive, win) -> [(trial, step)], as read
        self.raw_frames = 0
        self.run = None
        self.order = None
        self.started = None
        self.machine = {}
        self.gates, self.f13, self.pairs = [], [], []
        try:
            raw = read_text(os.path.join(path, 'run.json'))
            self.digest = hashlib.sha256(raw.encode()).hexdigest()
            self.run = strict_json(raw)
        except Bad as e:
            self.exec_why.append(f'run.json {e}')
            return
        if not self.execution():
            return
        self.environment()
        self.read_rows()
        self.completeness()
        self.gates = self.gate_rows()
        for name, _, v in self.gates:
            if v is None:
                self.data_why.append(f'{name}: no draws to judge')
        self.f13 = self.f13_rows()
        reported = sum(v[0] for _, v in self.f13 if v)
        if reported != self.raw_frames:
            self.data_why.append(f'{self.raw_frames} FRAME rows in rows.txt, {reported} reported in F13')
        self.pairs = self.paired()

    def execution(self):
        """run.json the runner's whole record, and what it says the
        manifest's; False if it isn't the runner's record at all."""
        r, c, why = self.run, self.m['candidate'], self.exec_why
        errs = shape(r, RUN)
        if errs:
            why.append(say("run.json not the runner's record", errs))
            return False
        if not r['ok'] or r['why']:
            why.append('the runner failed it: ' + '; '.join(r['why'][:3]))
        if r['bin']['sha256'] != c['sha256']:
            why.append(f"binary {r['bin']['sha256'][:12]}, not the manifest's {c['sha256'][:12]}")
        self.started, ended = when(r['started']), when(r['ended'])
        if ended < self.started:
            why.append(f"ended {r['ended']}, before it started {r['started']}")
        tests = [p['test'] for p in r['processes']]
        want = [(c['test'].rsplit('::', 1)[-1], c['test'])] + [(f'cold{k}', c['cold']) for k in range(1, c['cold_n'] + 1)]
        if [(p['name'], p['test']) for p in r['processes']] != want:
            why.append(f'processes {len(tests)} ({", ".join(sorted(set(tests)))}), not the test then {c["cold_n"]} cold (cold1..)')
        if r['expected'] != {'tests': [c['test']], 'cold': c['cold'], 'cold_n': c['cold_n'], 'processes': c['cold_n'] + 1}:
            why.append(f"it expected {r['expected']}, not the manifest's processes")
        if len({p['pid'] for p in r['processes']}) != len(r['processes']):
            why.append('a pid twice among its processes')
        opts = self.argv()
        for k, p in enumerate(r['processes'], 1):
            bad = []
            if p['rc'] != 0:
                bad.append(f"exit status {p['rc']}")
            if p['timed_out']:
                bad.append('timed out')
            if p['ran'] != 1 or p['result'] != {'status': 'ok', 'passed': 1, 'failed': 0}:
                bad.append(f"libtest ran {p['ran']}, its result {p['result']}")
            if not p['ok'] or p['why']:
                bad.append('the runner failed it')
            if opts is not None and p['argv'] != opts['--pin'][0].split() + opts['--bin'] + [p['test'], '--exact', '--ignored', '--nocapture', '--test-threads=1']:
                bad.append(f"its argv {' '.join(p['argv'])[:80]!r}, not the runner's")
            if p['log'] != f"{k:02d}-{p['name']}.log":
                bad.append(f"its log {p['log']!r}")
            if bad:
                why.append(f"{p['name']}: {'; '.join(bad)}")
        names = [w['name'] for w in r['watchers']]
        if names != self.m['watchers']:
            why.append(f"watchers {names}, not the manifest's {self.m['watchers']}")
        for w in r['watchers']:
            if w['rc'] != 0 or not w['ok'] or w['why'] or w['log'] != f"watch-{w['name']}.log":
                why.append(f"watcher {w['name']}: exit status {w['rc']}, {'ok' if w['ok'] else 'failed'}{': ' + '; '.join(w['why'][:2]) if w['why'] else ''}, its log {w['log']!r}")
        if opts is not None and [x.partition('=')[::2] for x in opts['--watch']] != [(w['name'], w['cmd']) for w in r['watchers']]:
            why.append("its --watch flags not its watchers")
        return True

    def argv(self):
        """The runner's argv as its flags (FLAGS: each with its one value),
        checked against the manifest: {flag: [values]}, or None if it
        isn't the runner's."""
        a, c, why = self.run['argv'], self.m['candidate'], self.exec_why
        rest = a[1:]
        if os.path.basename(a[0]) != 'measure-run.py' or len(rest) % 2:
            why.append(f"argv {' '.join(a)[:80]!r}..: not measure-run.py's flags, each with its value")
            return None
        opts = {k: [] for k in FLAGS}
        for flag_, val in zip(rest[::2], rest[1::2]):
            if flag_ not in FLAGS:
                why.append(f'argv: {flag_!r} not a flag of the runner')
                return None
            opts[flag_].append(val)
        bad = [k for k, once in FLAGS.items() if once and len(opts[k]) > 1]
        bad += [k for k in ('--bin', '--out', '--test', '--cold', '--cold-n', '--rows') if not opts[k]]
        if bad:
            why.append(f"argv: {', '.join(bad)} not given once")
            return None
        opts['--pin'] = opts['--pin'] or ['']
        if (opts['--test'], opts['--cold'], opts['--cold-n']) != ([c['test']], [c['cold']], [str(c['cold_n'])]):
            why.append(f"argv: --test {opts['--test']}, --cold {opts['--cold']}, --cold-n {opts['--cold-n']}, not the manifest's")
        if opts['--rows'] != ['FRAME,STEPS,FIRST,TRIAL']:
            why.append(f"argv: --rows {opts['--rows'][0]!r}, not FRAME,STEPS,FIRST,TRIAL")
        for k in ('--timeout', '--cold-timeout'):
            for v in opts[k]:
                try:
                    ok = math.isfinite(float(v)) and float(v) > 0
                except ValueError:
                    ok = False
                if not ok:
                    why.append(f'argv: {k} {v!r}')
        env = [kv.partition('=') for kv in opts['--env']]
        keys = [k for k, _, _ in env]
        if any(not k or not eq for k, eq, _ in env) or len(set(keys)) != len(keys):
            why.append(f"argv: --env {opts['--env']}: not each KEY=VALUE, each key once")
        self.order = dict((k, v) for k, _, v in env).get('STEP2_FIRST')
        if self.order not in ('A', 'B'):
            why.append('no STEP2_FIRST=A or B in its environment')
        return opts

    def watch_log(self, name):
        """Watcher `name`'s log lines; Bad if it has none, or it can't be read."""
        ws = [w for w in self.run['watchers'] if w['name'] == name]
        if len(ws) != 1:
            raise Bad(f'{len(ws)} watchers named {name}')
        return read_lines(os.path.join(self.path, ws[0]['log']))

    def environment(self):
        qz = self.m['quiet']
        try:
            lines = self.watch_log(qz['watch'])
        except Bad as e:
            self.env_why.append(f"the quiet watcher's log: {e}")
        else:
            self.quiet(lines)
        try:
            lines = self.watch_log(self.m['env']['watch'])
        except Bad as e:
            self.env_why.append(f'no machine telemetry (the env watcher\'s log: {e})')
            return
        procs = {p['name']: p['pid'] for p in self.run['processes']}
        why, self.machine = telemetry(lines, self.m['env']['cpu'], procs, self.m['env'].get('exempt', []))
        self.env_why += [f'machine telemetry: {w}' for w in why]

    def quiet(self, lines):
        """The quiet watcher's record: its WATCH-END line, once, its last
        (the lines before it are the watcher's notes)."""
        qz = self.m['quiet']
        ends = [k for k, x in enumerate(lines) if x.startswith('WATCH-END')]
        if len(ends) > 1:
            self.env_why.append(f"the quiet watcher's WATCH-END line {len(ends)} times")
            return
        if ends and ends[0] != len(lines) - 1:
            self.env_why.append("the quiet watcher's WATCH-END line not its last")
            return
        num = r'([0-9]+(?:\.[0-9]+)?)'
        mo = ends and re.fullmatch(rf'WATCH-END other-max (.+) {num}%; load-end {num}; samples (0|[1-9][0-9]*)', lines[-1])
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

    def read_rows(self):
        """rows.txt, every row read: each a row of this campaign, whole,
        of a process the run ran, once; another text's kept apart (its
        frames reported); nothing skipped."""
        why = self.data_why
        try:
            raw = read_text(os.path.join(self.path, 'rows.txt'))
            if raw and not raw.endswith('\n'):
                raise Bad('its last line cut short')
        except Bad as e:
            why.append(f'rows.txt {e}')
            return
        self.rows_digest = hashlib.sha256(raw.encode()).hexdigest()
        lines = raw.split('\n')[:-1]
        if len(lines) != self.run['rows']:
            why.append(f"rows.txt holds {len(lines)} rows, the runner wrote {self.run['rows']}")
        text = self.m['text']
        procs = {p['name'] for p in self.run['processes']}
        wrong = collections.OrderedDict()                       # what -> [rows, the first]
        alien = collections.defaultdict(collections.Counter)    # text -> {tag: rows}
        for line in lines:
            p = line.split('|')
            tag = p[1] if len(p) > 1 else None
            if tag == 'FRAME':
                self.raw_frames += 1
            what = self.row(p, procs)
            if what is None and p[2] != text:
                alien[p[2]][tag] += 1
                if tag == 'FRAME':
                    self.other[(p[0], p[3], p[4], p[2])].append(self.frame(dict(zip(FIELDS, p[5:]))))
                continue
            if what is None and tag == 'STEPS':
                key = (p[0], p[3], p[4], p[5])
                if key in self.steps:
                    what = 'a STEPS row twice'
                else:
                    self.steps[key] = int(p[6])
                    self.steps_seen[key[:3]].append(p[5])
            elif what is None and tag == 'TRIAL':
                at = (int(p[5]), p[6])
                if at in self.ledger[(p[0], p[3], p[4])]:
                    what = 'a TRIAL row twice'
                else:
                    self.ledger[(p[0], p[3], p[4])][at] = int(p[7])
                    self.ledger_seq[(p[0], p[3], p[4])].append(at)
            elif what is None and tag == 'FIRST':
                self.first[(p[0], p[3])].append(tuple(int(x) for x in p[4:8]))
            elif what is None:
                self.frames[(p[0], p[3], p[4])].append(self.frame(dict(zip(FIELDS, p[5:]))))
            if what is not None:
                wrong.setdefault(what, [0, line])[0] += 1
        for what, (n, line) in wrong.items():
            why.append(f'{what}: {line[:100]!r}' if n == 1 else f'{what} ({n} rows; the first {line[:100]!r})')
        for t, tags in alien.items():
            why.append(f"{sum(tags.values())} rows of text {t!r}, not the manifest's {text!r} ({', '.join(f'{g} {k}' for g, k in sorted(tags.items()))})")

    def row(self, p, procs):
        """What's wrong with a row (its |-split fields), or None: one of
        this campaign's, whole, of a process the run ran."""
        tag = p[1] if len(p) > 1 else None
        if tag not in ROWS:
            return 'an unknown row'
        if len(p) != ROWS[tag] or TEXT.fullmatch(p[2]) is None or WORD.fullmatch(p[3]) is None:
            return f'a malformed {tag} row'
        if p[0] not in procs:
            return f'a {tag} row of a process the run did not run'
        if tag == 'FRAME':
            ok = WIN.fullmatch(p[4]) and self.frame(dict(zip(FIELDS, p[5:]))) is not None
        elif tag == 'STEPS':
            ok = WIN.fullmatch(p[4]) and STEP.fullmatch(p[5]) and NAT.fullmatch(p[6])
        elif tag == 'TRIAL':
            ok = WIN.fullmatch(p[4]) and NAT.fullmatch(p[5]) and STEP.fullmatch(p[6]) and NAT.fullmatch(p[7])
        else:
            ok = all(NAT.fullmatch(x) for x in p[4:8])
        return None if ok else f'a malformed {tag} row'

    @staticmethod
    def frame(d):
        """A FRAME row's fields checked: its numbers numbers, its step and
        view what they can be, its port's fields there exactly when it
        drew; None if not."""
        if not all(NAT.fullmatch(d[k]) for k in ['i', 'n'] + NUMS) or STEP.fullmatch(d['step']) is None or d['dest'] not in DESTS:
            return None
        d['did'] = did(d['renders'])
        if d['did'] is None or d['port'] not in ('fresh', 'reuse', 'none'):
            return None
        if d['port'] == 'none':
            return d if (d['port_total'], d['port_views']) == ('-', '-') else None
        if not (NAT.fullmatch(d['port_total']) and NAT.fullmatch(d['port_views'])) or int(d['port_views']) > int(d['port_total']):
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
            trials = [t[0] for t in self.first.get((P, kind), [])]
            if trials != list(range(FIRST_TRIALS)):
                why.append(f'{kind}: trials {trials[:3]}.. ({len(trials)}), not 0..{FIRST_TRIALS - 1} in order')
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
        """Every FRAME, STEPS, FIRST and TRIAL row in a declared population
        and step, STEPS and TRIAL rows in their order; every transition's
        trial and step in its ledger, a zero said, and its FRAME rows the
        ledger's; every first show's draws to rest its FRAME rows'."""
        why, dec = self.data_why, self.declared()
        P = self.principal()
        firsts = {(P, 'first_new'), (P, 'first_same')} | {(c, 'first_cold') for c in self.colds()}
        for (proc, kind), rs in self.first.items():
            if (proc, kind) not in firsts:
                why.append(f'{proc} {kind}: an undeclared FIRST population ({len(rs)} rows)')
                continue
            fs = self.frames.get((proc, kind, '-'), [])
            for t, _, _, rest in rs:
                drew = sum(int(f['draw']) for f in fs if int(f['n']) == t)
                if drew != rest:
                    why.append(f'{proc} {kind} trial {t}: its FIRST row says {rest} ns to rest, its FRAME rows {drew}')
        for key, seen in self.steps_seen.items():
            if key in dec:
                order = dec[key][0]
                rank = [order.index(s) if s in order else len(order) for s in seen]
                if rank != sorted(rank):
                    why.append(f'{key[0]} {key[1]}/{key[2]}: STEPS rows out of order ({", ".join(seen)})')
        for key, seq in self.ledger_seq.items():
            steps = dec.get(key, ((), None))[0]
            at = [(n, steps.index(s)) for n, s in seq if s in steps]
            if at != sorted(at):
                k = next(i for i in range(1, len(at)) if at[i] < at[i - 1])
                why.append(f'{key[0]} {key[1]}/{key[2]}: ledger rows out of order (trial {at[k][0]} {steps[at[k][1]]} after trial {at[k - 1][0]} {steps[at[k - 1][1]]})')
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
        one for each undeclared one seen, another text's too: every frame
        is in one row."""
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
        for (proc, drive, win, t), fs in self.other.items():
            for f in fs:
                extra[f"{proc} {drive} ({win}) {f['step']} (text {t}; undeclared)"].append(f)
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
    runs = sorted((Run(p, m) for p in a.runs), key=lambda r: (r.started is None, r.started.timestamp() if r.started else 0))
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
        print('\nFRAME rows reported / in rows.txt: ' + ', '.join(f'{r.name} {sum(v[0] for _, v in r.f13 if v)} / {r.raw_frames}' for r in judged) + '.')
        print(f'\n## Paired comparisons (ms), run by run: reported, not gated\n\nThe run is the unit: median, min and max over the valid runs.\n\n| comparison | {names} | median | min | max |\n|---|' + '---|' * (len(judged) + 3))
        for k, (name, _) in enumerate(judged[0].pairs):
            vals = [r.pairs[k][1] for r in judged]
            seen = [v for v in vals if v is not None]
            spread = [f'{statistics.median(seen):.3f}', f'{min(seen):.3f}', f'{max(seen):.3f}'] if seen else ['–'] * 3
            print(f'| {name} | ' + ' | '.join('–' if v is None else f'{v:.3f}' for v in vals) + ' | ' + ' | '.join(spread) + ' |')
    why = []
    for k, r in enumerate(runs):
        for r2 in runs[k + 1 :]:
            if r.real == r2.real or (r.digest and r.digest == r2.digest):
                why.append(f'the same run twice: {r.name}, {r2.name}')
            elif r.rows_digest and r.rows_digest == r2.rows_digest:
                why.append(f'the same rows.txt in two runs: {r.name}, {r2.name}')
            elif r in good and r2 in good and r.started == r2.started:
                why.append(f'two runs started at once: {r.name}, {r2.name}')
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
