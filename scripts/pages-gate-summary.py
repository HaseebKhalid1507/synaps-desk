#!/usr/bin/env python3
"""pages-gate-summary.py --manifest M RUN_DIR...: agent pages' timing campaign judged.

The campaign's manifest (JSON, written before its first run) names what it
measures: the policy revision and the exact build it names, the candidate
binary's SHA-256, its principal test and cold test, the cold processes a
run, the runs and their A/B order, the quiet-host limits, the machine
telemetry's watcher and any source a host lacks (`env.exempt`, a
prospective exception, printed with every run), the dashboard's pids
(`dash`, recorded and excepted from the quiet rule), and every watcher a
run has, each one of those three roles (a watcher with no role has no
contract, and the manifest is refused). Each RUN_DIR is one run from
scripts/measure-run.py (run.json, rows.txt, each process's log, each
watcher's log), run with `--rows FRAME,STEPS,FIRST,TRIAL`.

The threat model is honest failure (THREAT-MODEL.md beside POLICY.md):
evidence lost, partial, twice, malformed or unreadable; a misconfigured
run; a crash; a wrong value another record contradicts. Not a forger
editing several records to agree.

Nothing is read loosely, and nothing a run declares goes unread: run.json,
rows.txt, every process's log (its rows taken as the runner takes them,
and libtest's lines), every watcher's log, and no file the run doesn't
declare. Each is read against its schema; anything else is never skipped,
merged or overwritten: a file that can't be read whole; a JSON key twice,
a NaN, an infinity or a number past 64 bits; a record or field missing,
unknown, of the wrong type, length or range; a record or row twice, out
of its order, of a kind, process, population, step or trial the campaign
doesn't declare, or of another text; a count that isn't its rows; a value
another field or record contradicts (a draw and its phases, a port's
work and its draw, a view on screen and its population, a step out of
its trial's order, the binary hashed and the binary run, a watcher's
summary and its samples). Four things are judged apart, run by run:

- execution: run.json the runner's whole record (its argv parsed as the
  runner's flags: the manifest's tests, cold processes, rows and
  watchers, STEP2_FIRST once), every process exited 0 and ran its one
  test (as its own log says too), every watcher reported, the binary the
  manifest's and the one that ran (--bin from --cwd; the runner's own
  copy of its realpath, beside it, hashed and in every process's argv),
  the processes the manifest's (its processes' logs and rows are the
  manifest's, read whatever run.json says), the run's A/B order the
  manifest's for its place;
- environment: every watcher's log its role's records, whole (the quiet
  watcher: a QUIET-SAMPLE a sample, then its WATCH-END, the busiest
  process its samples' busiest, the runner's pid excluded and the
  dashboard's excepted, no sample's busiest a pid the run names: the
  runner, a process it ran, a dashboard pid; the env watcher: scripts/measure-env.py's four
  records; the dashboard's: a PIDS-SAMPLE a sample of its pids, its most
  its samples' most), and what they say: the host quiet (the busiest
  other process and the load at the end within the limits), the static
  facts the same at start and end on the manifest's CPU, every source
  read in every sample (an exemption excuses a source that isn't there,
  never one that is there and failed or holds an impossible reading),
  every process seen, under the runner's pid, on that CPU alone, no look
  failed;
- completeness: every population the gate reads there, every draw a row
  (numbered 0..n-1, its fields well formed and agreeing: its phases
  within its draw and its rest the difference, the port's work within
  the phases, the app's element within its phases, a fresh port a page
  view rendered, the view on screen its population's), each draw what
  its population is, every step of every population there and holding
  what it must, every step's count (`STEPS`), every first show's trial
  (`FIRST`) with its one fresh draw and its draws to rest its rows', every
  transition's trial and step in its ledger (`TRIAL`) and its draws in
  the ledger's order, no row undeclared, rows.txt its logs' rows, and
  every FRAME row reported in F13;
- budgets, from each draw (never from printed quantiles; nearest rank,
  round((n-1)q)), at the limits of the manifest's gate set (`gates`, a
  set's name; revision 5's without one): I5 the port's own work p99 <= 0.05 ms and
  the app's element with the page minus with Usage, p50 and p99, <=
  0.05 ms; I6 the port's reused frames p99 and max (revision 5: 0.25 ms);
  F6 the port's fresh frames at their max (revision 5: 4 ms, "at most",
  not a p99), and in revision 6 an update's p99 too. Revision 6 (POLICY
  rev 6, set S) also gates F13-CPU on the frames the page draws in, in
  the topology that ships (layered): a steady population's whole draw
  at p99 and max, a transition's (the page shown again, a first show) at
  its max: a ceiling on each draw, not on an open's latency or its
  presents. A row whose steps may draw nothing (their declared minimum 0)
  may be empty; any other gate row without draws makes the run
  incomplete.

Reported, not gated: F13, every population's and every step's whole-draw
p99 and max (CPU side only; 6.94 ms beside them; revision 6 marks the
populations F13-CPU gates), and the paired comparisons, run by run, with
their median, min and max.

Each run is one of three (POLICY revisions 4.2, 4.3):
- counted: it executed, its evidence is whole and agrees, the host was
  quiet, and it is complete;
- excused: whole, agreeing evidence that the host wasn't as the policy
  needs (another process over the limit, the load at the end, a static
  fact changed, a source not there or not read, a process off its CPU):
  re-taken, not counted, its budgets not judged (POLICY: invalid runs are
  re-taken);
- blocking: anything else (its evidence damaged, missing or
  contradictory, its execution failed, its data incomplete): the campaign
  isn't certified while it is among the runs.
No damage another record contradicts can excuse a run: an excuse is read
only from whole records that agree. (A lone value no record contradicts,
such as a static fact that reads as changed, can't be told from the host's
own: THREAT-MODEL.md, out of scope.)

Budgets are judged in every run but the excused, from every copy of its
rows (rows.txt, and its logs' rows where they differ): a budget failed in
any FAILS the campaign. A copy is what survives of it: every whole line
of every file of it that can be read, whatever another file's state (a
file gone, cut short or not UTF-8 loses only its own lines, and blocks
the run); a failure found in a copy not whole is said so. It PASSES only
with no blocking run, exactly the manifest's number of counted runs, each
one run once (its run.json and its rows.txt its own), in its order, every
gate row present and passing in each; a PASS is the gated rows' (I5, I6,
F6; revision 6: and F13-CPU on the page's frames, for the measured scene
only), not the product's performance. Anything else is INCOMPLETE: not
certified. So the verdict is monotone: removing or damaging any evidence
never moves it toward PASS (PASS > INCOMPLETE > FAIL), but by losing every
copy of the failing draws themselves: a draw over its budget whose row
survives whole in either copy always fails the campaign. Exit status: 0
PASS, 1 FAIL, 3 INCOMPLETE, 2 a usage or manifest error.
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
U64 = 2**64 - 1  # the producers' widest number (Rust u64)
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
# The gate sets (ms). A manifest names one (`gates`); one without it is
# judged by revision 5's. Revision 6 (POLICY rev 6, frozen with set S,
# Haseeb's pick, 2026-12-07 23:03 EST; P and L were not chosen and aren't
# here): F 6.94 (144 Hz), R 1.94 kept for what the test platform doesn't
# time, W = F - R the window's CPU draw, S 3.3 a streaming session's share
# of W (calibrated on revision 5's campaign); a resting page's reuse p99
# (W - S) / k, k = 4 (an allocation, not a measured capacity); a
# transition's window draw T = W and a first show's page F6's 4; each
# rounded down to 0.01. A row with a p99 and a max: the p99 rounded down
# first, the max 1.25 x that published p99, rounded down again (I6: 0.42,
# 0.525 -> 0.52). An update's p99 is 4 / 1.25, its max F6's 4.
# `i6` and `update`: (p99, max), a p99 None not gated; `first`: the first
# show's max; `steady` (p99, max) and `transition` (max): F13-CPU on the
# frames the page draws in (None: F13 reported, not gated).
GATES = {
    'rev5': {'i6': (0.25, 0.25), 'update': (None, 4.0), 'first': 4.0, 'steady': None, 'transition': None},
    'rev6-S': {'i6': (0.42, 0.52), 'update': (3.2, 4.0), 'first': 4.0, 'steady': (5.0, 6.25), 'transition': 5.0},
}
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
# The view on screen after a step (the harness's `on_screen`): the split
# windows' drives focus the session's pane (`split_page` asserts it), the
# single windows show the page; I5's windows their own; a round trip's
# steps the view each shows.
DEST = {'stream': 'session', 'app': 'session', 'beat': 'session', 'value': 'session', 'scroll': 'session', 'resize': 'page', 'first_new': 'page', 'first_same': 'page', 'first_cold': 'page'}


def dest(drive, win, step):
    if drive == 'i5':
        return win
    if drive == 'trip':
        return step.split(':')[0]
    return DEST.get(drive)


FIELDS = ['i', 'step', 'n', 'dest', 'renders', 'port', 'draw', 'layout', 'prepaint', 'paint', 'rest', 'port_total', 'port_views', 'app_pre', 'app_paint']
NUMS = ['draw', 'layout', 'prepaint', 'paint', 'rest', 'app_pre', 'app_paint']
# rows.txt's rows (the harness's, each after its process's name): their
# fields. Nothing else is a row of this campaign.
ROWS = {'FRAME': 5 + len(FIELDS), 'STEPS': 7, 'FIRST': 8, 'TRIAL': 8}
TAGS = ','.join(ROWS)
NAT = re.compile(r'0|[1-9][0-9]{0,19}')
WORD = re.compile(r'[a-z0-9_]+')
# What names a file or a test (S3f-P3-1): a process's name (a test's last
# segment, or coldN), a test's path, a log's name.
IDENT = re.compile(r'[A-Za-z_][A-Za-z0-9_]*')
TEST_ID = re.compile(r'[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*')
LOG = re.compile(r'[0-9]{2,}-[A-Za-z_][A-Za-z0-9_]*\.log')
TEXT = re.compile(r'[a-z0-9_]+(?:-[a-z0-9_]+)*')
WIN = re.compile(r'-|[a-z0-9_]+')
STEP = re.compile(r'[a-z0-9_]+(?::[a-z0-9_]+)?')
DESTS = ('page', 'usage', 'view', 'session')
RENDERS = re.compile(r'app([01])/pane([01])/uncached([01])/live([01])/page([01])')
CPUS = re.compile(r'(0|[1-9][0-9]{0,3})(-(0|[1-9][0-9]{0,3}))?(,(0|[1-9][0-9]{0,3})(-(0|[1-9][0-9]{0,3}))?)*')
# How the runner takes a process's log (scripts/measure-run.py): libtest's
# lines, and a row's prefix on the line the test's first output shares.
RAN = re.compile(r'^running ([0-9]{1,19}) tests?$')
RESULT = re.compile(r'^test result: (\w+)\. ([0-9]{1,19}) passed; ([0-9]{1,19}) failed;')
PREFIX = re.compile(r'^test \S+ \.\.\. ')
ROW = re.compile(r'^(?:FRAME|STEPS|FIRST|TRIAL)\|')


def nat_text(s):
    """A row's natural: ASCII digits, no leading zero, within 64 bits."""
    return NAT.fullmatch(s) is not None and int(s) <= U64


def finite(v):
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return False
    return abs(v) <= U64 if isinstance(v, int) else math.isfinite(v)


def count(v):
    return isinstance(v, int) and not isinstance(v, bool) and 0 <= v <= U64


def cpu_list(v):
    """A CPU list (`0-3,6`): ASCII, each range's ends in order, below 4096."""
    if not isinstance(v, str) or CPUS.fullmatch(v) is None:
        return False
    return all(int(a) <= int(b or a) < 4096 for a, _, b in (x.partition('-') for x in v.split(',')))


# The quiet rule's limits and the CPU: what the policy can name.
STATIC = {
    'governor': lambda v: isinstance(v, str) and v != '',
    'epp': lambda v: isinstance(v, str) and v != '',
    'no_turbo': lambda v: v in ('0', '1'),
    'sibling': lambda v: count(v) and v < 4096,
    'online': cpu_list,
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


# ── strict reading: a record is whole and known, or it isn't taken ──


class Bad(ValueError):
    """An input not its schema: never a crash, never taken."""


def strict_json(text):
    """JSON as these scripts write it: no key twice, no NaN or infinity,
    no number past 64 bits."""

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
            raise Bad(f'{s[:20]} not a finite number')
        return v

    def whole(s):
        if len(s.lstrip('-')) > 20 or abs(int(s)) > U64:
            raise Bad(f'{s[:20]}.. past 64 bits')
        return int(s)

    def const(c):
        raise Bad(f'{c} not JSON')

    try:
        v = json.loads(text, object_pairs_hook=obj, parse_float=num, parse_int=whole, parse_constant=const)
    except Bad:
        raise
    except (ValueError, RecursionError) as e:
        raise Bad(f'not JSON ({str(e)[:60]})') from None
    # S3g-P3-1: JSON's \u escapes can spell a lone surrogate, which is no
    # text (it can't be written out): in a key or a value, the record's bad.
    todo = [v]
    while todo:
        x = todo.pop()
        if isinstance(x, dict):
            todo += x.keys()
            todo += x.values()
        elif isinstance(x, list):
            todo += x
        elif isinstance(x, str):
            try:
                x.encode('utf-8')
            except UnicodeEncodeError as e:
                raise Bad(f'a lone surrogate (U+{ord(x[e.start]):04X}) in a string: not text') from None
    return v


def read_text(path):
    """A file's text, read whole: UTF-8. Bad if not, or if its path can't
    be a file's (a NUL, a lone surrogate)."""
    try:
        with open(path, 'rb') as f:
            b = f.read()
    except OSError as e:
        raise Bad(f'unreadable ({e.strerror or e})') from None
    except ValueError as e:
        raise Bad(f'not a path ({e})') from None
    try:
        return b.decode('utf-8')
    except UnicodeDecodeError:
        raise Bad('not UTF-8') from None


def read_part(path):
    """What survives of a file of lines (S3g-P2-1): (its lines, each ended
    and UTF-8; what isn't whole: its last line cut short, lines not UTF-8,
    each left out; its bytes). Bad only if it can't be read at all."""
    try:
        with open(path, 'rb') as f:
            b = f.read()
    except OSError as e:
        raise Bad(f'unreadable ({e.strerror or e})') from None
    except ValueError as e:
        raise Bad(f'not a path ({e})') from None
    parts = b.split(b'\n')
    lines, odd = [], []
    for k, x in enumerate(parts[:-1], 1):
        try:
            lines.append(x.decode('utf-8'))
        except UnicodeDecodeError:
            odd.append(k)
    why = [f'{len(odd)} of its lines not UTF-8 (line {odd[0]} the first), left out'] if odd else []
    if parts[-1]:
        why.append('its last line cut short')
    return lines, why, b


def read_lines(path):
    """A file's lines, read whole: its last line ended. Bad if not."""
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
    return isinstance(v, int) and not isinstance(v, bool) and abs(v) <= U64


def pct(v):
    return finite(v) and v >= 0


def none(v):
    return v is None


def maybe(p):
    return lambda v: v is None or p(v)


def abspath(v):
    """An absolute, normal path (what os.path.normpath leaves alone)."""
    return text(v) and '\x00' not in v and os.path.isabs(v) and os.path.normpath(v) == v and not v.startswith('//')


def when(v):
    """run.json's time (`%Y-%m-%dT%H:%M:%S%z`), or None."""
    if not isinstance(v, str) or not re.fullmatch(r'[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}[+-][0-9]{4}', v):
        return None
    try:
        return datetime.datetime.strptime(v, '%Y-%m-%dT%H:%M:%S%z')
    except ValueError:
        return None


def hex64(v):
    return isinstance(v, str) and re.fullmatch(r'[0-9a-f]{64}', v) is not None


def short(v):
    s = repr(v)
    return s if len(s) <= 40 else s[:37] + '...'


def many(item, lo=0, hi=None):
    """A list of `item`s, `lo` to `hi` of them."""
    return ('list', item, lo, hi)


def shape(v, s, at=''):
    """Where `v` isn't schema `s`: [] if nowhere. `s`: a predicate; a dict,
    an object of exactly those keys (a key ending `?` may be absent); a
    one-item list, a list of those; many(...), a list of so many;
    ('map', key predicate, s), an object of any keys; ('or', s, ...), any
    one of them."""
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
        s = many(s[0])
    if isinstance(s, tuple) and s[0] == 'list':
        if not isinstance(v, list):
            return [f'{at or "it"} {short(v)}, not a list']
        out = [] if s[2] <= len(v) and (s[3] is None or len(v) <= s[3]) else [f'{at or "it"}: {len(v)} items, not {s[2]}..{"" if s[3] is None else s[3]}']
        return out + [w for k, x in enumerate(v) for w in shape(x, s[1], sub(k))]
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


def word(v):
    return isinstance(v, str) and WORD.fullmatch(v) is not None


def ident(pat):
    return lambda v: isinstance(v, str) and pat.fullmatch(v) is not None


# The manifest's schema.
MANIFEST = {
    'policy': text,
    'build': text,
    'text': lambda v: isinstance(v, str) and TEXT.fullmatch(v) is not None,
    'runs': pos,
    'order': many(lambda v: v in ('A', 'B'), 1),
    'candidate': {'sha256': hex64, 'test': ident(TEST_ID), 'cold': ident(TEST_ID), 'cold_n': nat},
    'quiet': {'watch': word, 'other_max_pct': pct, 'end_load_max': lambda v: pct(v) and v > 0},
    'env': {'watch': word, 'cpu': lambda v: count(v) and v < 4096, 'exempt?': [lambda v: v in SOURCES]},
    'dash?': {'watch': word, 'pids': many(pos, 1)},
    'watchers': many(word, 1),
    'gates?': lambda v: isinstance(v, str) and v in GATES,
}
# run.json, as scripts/measure-run.py writes it.
RUN = {
    'argv': many(text, 1),
    'cwd': abspath,
    'pid': pos,
    'started': lambda v: when(v) is not None,
    'ended': lambda v: when(v) is not None,
    'why': [text],
    # The binary: --bin as given, from cwd, made absolute (path), its links
    # resolved (realpath); the runner's copy of it that ran (exec), hashed.
    'bin': {'arg': text, 'cwd': abspath, 'path': abspath, 'realpath': abspath, 'exec': abspath, 'sha256': hex64, 'size': nat, 'mtime': nat},
    'expected': {'tests': [ident(TEST_ID)], 'cold': maybe(ident(TEST_ID)), 'cold_n': nat, 'processes': nat},
    'processes': [
        {
            'name': ident(IDENT),
            'test': ident(TEST_ID),
            'argv': many(text, 1),
            'pid': pos,
            'log': ident(LOG),
            'rc': integer,
            'timed_out': flag,
            'seconds': pct,
            'ran': maybe(nat),
            'result': ('or', none, {'status': text, 'passed': nat, 'failed': nat}),
            'ok': flag,
            'why': [text],
        }
    ],
    'watchers': [{'name': word, 'cmd': text, 'log': lambda v: isinstance(v, str) and re.fullmatch(r'watch-[a-z0-9_]+\.log', v) is not None, 'rc': integer, 'ok': flag, 'why': [text]}],
    'rows': nat,
    'ok': flag,
}
# The runner's flags (scripts/measure-run.py): how many times each may be
# given (None: any).
FLAGS = {'--bin': 1, '--out': 1, '--test': 1, '--cold': 1, '--cold-n': 1, '--timeout': 1, '--cold-timeout': 1, '--pin': 1, '--cwd': 1, '--env': None, '--watch': None, '--rows': 1}
# The env watcher's records (scripts/measure-env.py).
ENV_STATIC = {
    'cpu': nat,
    'governor': maybe(text),
    'epp': maybe(text),
    'no_turbo': maybe(text),
    'sibling': maybe(nat),
    'max_ghz': maybe(finite),
    'online': maybe(text),
    'failed': ('map', lambda k: k in STATIC, text),
}


def sampled(fields):
    base = {'n': nat, 'absent': nat, 'absent_why': maybe(text), 'failed': nat, 'why': maybe(text)}
    return ('or', {**base, 'n': pos, **{f: finite for f in fields}}, {**base, 'n': lambda v: v == 0 and count(v)})


ENV_RUN = {
    'samples': nat,
    **{k: sampled(fields) for k, (fields, _) in SAMPLED.items()},
    'throttle': ('or', {'core': nat, 'package': nat}, {'absent': text}, {'failed': text}),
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
        {'absent': text},
    ),
}
# The quiet watcher's and the dashboard's records (scripts/measure-quiet.py).
BUSY = {'name': text, 'pid': pos, 'pct': pct}
QUIET_SAMPLE = {'k': pos, 'top': ('or', none, BUSY), 'failed': [text]}
QUIET_END = {'samples': nat, 'most': ('or', none, BUSY), 'load_end': ('or', none, pct), 'exclude': many(pos, 1, 1), 'except': [pos], 'failed': [text]}
PIDS_SAMPLE = {'k': pos, 'pct': ('map', lambda k: nat_text(k) and k != '0', ('or', none, pct)), 'failed': [text]}
PIDS_END = {'samples': nat, 'pids': many(pos, 1), 'most': ('or', none, {'pid': pos, 'pct': pct}), 'failed': [text]}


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
        raise ValueError("the manifest's order is not one A or B a run")
    roles = {m['quiet']['watch']: 'quiet', m['env']['watch']: 'env'}
    if 'dash' in m:
        roles[m['dash']['watch']] = 'dash'
        if len(set(m['dash']['pids'])) != len(m['dash']['pids']):
            raise ValueError("the manifest's dash names a pid twice")
    if len(roles) != 2 + ('dash' in m):
        raise ValueError("the manifest's quiet, env and dash watchers are not each another")
    w = m['watchers']
    if len(set(w)) != len(w):
        raise ValueError("the manifest's watchers name one twice")
    for x in w:
        if x not in roles:
            raise ValueError(f'watcher {x} has no role (quiet, env or dash): its log would have no contract')
    for x, role in roles.items():
        if x not in w:
            raise ValueError(f"the {role} watcher {x} is not one of the manifest's watchers")
    ex = m['env'].get('exempt', [])
    if len(set(ex)) != len(ex):
        raise ValueError("the manifest's env.exempt names a source twice")
    m['roles'] = roles
    return m


def telemetry(lines, cpu, procs, exempt=()):
    """The env watcher's records judged against the CPU the campaign
    watches and the processes the run ran (`procs`: name -> the runner's
    pid, None where run.json can't say): (what's wrong with the evidence,
    what it says of the host that isn't as the policy needs, what was
    recorded). Nothing is taken that isn't whole: a record out of its
    place, twice or missing, a field missing, unknown, malformed or not
    finite, a count or why another contradicts, is wrong, never a crash.
    An exemption excuses a source that isn't there, nothing else."""
    bad, noise, rec = [], [], {}
    tags = [next((t for t in ENV_LOG[:3] if x.startswith(t + ' ')), 'WATCH-END' if x.startswith('WATCH-END') else repr(x[:20])) for x in lines]
    if tags != list(ENV_LOG):
        return [f"records {', '.join(tags) or 'none'}; not {', '.join(ENV_LOG)}"], noise, rec
    recs = []
    for x, tag in zip(lines, ENV_LOG[:3]):
        try:
            v = strict_json(x[len(tag) + 1 :])
        except Bad as e:
            bad.append(f'a malformed {tag} record ({e})')
            continue
        errs = shape(v, ENV_RUN if tag == 'ENV-RUN' else ENV_STATIC)
        if errs:
            bad.append(say(f'a malformed {tag} record', errs))
        else:
            recs.append(v)
    end = re.fullmatch(r'WATCH-END env samples (0|[1-9][0-9]{0,19})', lines[3])
    if not end:
        bad.append(f'a malformed WATCH-END line: {lines[3][:60]!r}')
    if bad:
        return bad, noise, rec
    start, run, stop = recs
    if int(end.group(1)) != run['samples']:
        bad.append(f"its WATCH-END says {end.group(1)} samples, its ENV-RUN {run['samples']}")
    for when_, v in (('start', start), ('end', stop)):
        if v['cpu'] != cpu:
            bad.append(f"the CPU watched {v['cpu']!r}, not the manifest's cpu{cpu} ({when_})")
        for k, why in v['failed'].items():
            if v[k] is not None:
                bad.append(f'{k} read ({v[k]!r}) and failed ({why}) ({when_})')
            else:
                noise.append(f'{k} not read: {why} ({when_})')
    for k, ok in STATIC.items():
        a, b = start[k], stop[k]
        wrong = [f'{k} not a reading: {val!r} ({w})' for w, val in (('start', a), ('end', b)) if val is not None and not ok(val)]
        gone = [w for w, v in (('start', start), ('end', stop)) if v[k] is None and k not in v['failed']]
        if wrong:
            bad += wrong
        elif a is not None and b is not None:
            if a != b and k == 'sibling':
                # The sibling's busy share was sampled of the start's
                # sibling: another at the end, and it isn't whole.
                bad.append(f'sibling changed during the run ({a} to {b}): its busy share sampled of cpu{a} alone')
            elif a != b:
                noise.append(f'{k} changed during the run ({a} to {b})')
            else:
                rec[k] = a
        elif len(gone) == 1 and (a is not None or b is not None):
            bad.append(f'{k} read at one end, not there at the {gone[0]}')
        elif len(gone) == 2 and k not in exempt:
            noise.append(f'{k} not there')
    n = run['samples']
    if n < 1:
        bad.append(f'{n!r} samples, not one or more')
        return bad, noise, rec
    for k, (fields, holds) in SAMPLED.items():
        s = run[k]
        if s['n'] + s['absent'] + s['failed'] != n:
            bad.append(f"{k}: read {s['n']}, absent {s['absent']}, failed {s['failed']}: not its {n} samples")
        elif (s['absent_why'] is None) != (s['absent'] == 0) or (s['why'] is None) != (s['failed'] == 0):
            bad.append(f"{k}: its counts and their whys disagree (absent {s['absent']}: {s['absent_why']!r}; failed {s['failed']}: {s['why']!r})")
        elif s['n'] and not holds(s):
            bad.append(f'{k} not a reading: ' + ', '.join(f'{f} {s[f]!r}' for f in fields))
        else:
            if s['failed']:
                noise.append(f"{k} not read in {s['failed']} of {n} samples ({s['why']})")
            if s['absent'] and k not in exempt:
                noise.append(f"{k} not there in {s['absent']} of {n} samples ({s['absent_why']})")
            if s['n']:
                rec[k] = s
    t = run['throttle']
    if 'failed' in t:
        noise.append(f"throttle counters not read ({t['failed']})")
    elif 'absent' in t:
        if 'throttle' not in exempt:
            noise.append(f"throttle counters not there ({t['absent']})")
    else:
        rec['throttle'] = t
    a = run['affinity']
    if 'absent' in a:
        if 'affinity' not in exempt:
            noise.append(f"affinity not watched ({a['absent']})")
        return bad, noise, rec
    by, wrong, off = a['by_process'], [], []
    looks = a['between'] + a['gone'] + a['starting'] + a['ledger_failed'] + sum(p['n'] for p in by.values())
    if looks != a['ticks']:
        wrong.append(f"{looks} looks, not its {a['ticks']} ticks")
    if (a['ledger_why'] is None) != (a['ledger_failed'] == 0):
        wrong.append(f"the runner's ledger failed {a['ledger_failed']} times, its why {a['ledger_why']!r}")
    elif a['ledger_failed']:
        off.append(f"the runner's ledger not read in {a['ledger_failed']} of {a['ticks']} looks ({a['ledger_why']})")
    for name, pid in procs.items():
        p = by.get(name)
        if p is None:
            off.append(f'{name} never seen running')
            continue
        if pid is not None and p['pid'] != pid:
            wrong.append(f"{name} seen as pid {p['pid']}, not the runner's {pid}")
        if (p['why'] is None) != (p['failed'] == 0) or p['failed'] > p['n'] or max(p['cpus'].values(), default=0) > p['n']:
            wrong.append(f"{name}: {p['failed']} of its {p['n']} looks failed (its why {p['why']!r}), its CPUs {p['cpus']}")
            continue
        if p['failed']:
            off.append(f"{name}: {p['failed']} of its {p['n']} looks failed ({p['why']})")
        elsewhere = {c: k for c, k in p['cpus'].items() if c != str(cpu)}
        if elsewhere:
            off.append(f'{name} seen on cpus {sorted(elsewhere)} in {max(elsewhere.values())} of {p["n"]} looks, not on cpu{cpu} alone')
        elif not p['failed'] and p['cpus'].get(str(cpu), 0) != p['n']:
            wrong.append(f"{name} seen on cpu{cpu} in {p['cpus'].get(str(cpu), 0)} of {p['n']} looks, none failed")
    wrong += [f'{name}: a process the run did not run' for name in by if name not in procs]
    bad += wrong
    noise += off
    if not wrong and not off:
        rec['affinity'] = a
    return bad, noise, rec


def records(lines, sample, end, tag_s, tag_e):
    """A watcher's log as its records: a `tag_s` record a sample, k = 1..n
    in order, then its `tag_e` record: (samples, end, what's wrong)."""
    if not lines:
        return [], None, ['no records']
    out, bad = [], []
    for k, x in enumerate(lines[:-1], 1):
        if not x.startswith(tag_s + ' '):
            return [], None, [f'line {k} not a {tag_s} record: {x[:40]!r}']
        try:
            v = strict_json(x[len(tag_s) + 1 :])
        except Bad as e:
            return [], None, [f'a malformed {tag_s} record ({e})']
        errs = shape(v, sample)
        if errs:
            return [], None, [say(f'a malformed {tag_s} record', errs)]
        if v['k'] != k:
            return [], None, [f'{tag_s} {v["k"]} where sample {k} is']
        out.append(v)
    if not lines[-1].startswith(tag_e + ' '):
        return [], None, [f'no {tag_e} record last: {lines[-1][:40]!r}']
    try:
        e = strict_json(lines[-1][len(tag_e) + 1 :])
    except Bad as x:
        return [], None, [f'a malformed {tag_e} record ({x})']
    errs = shape(e, end)
    if errs:
        return [], None, [say(f'a malformed {tag_e} record', errs)]
    if e['samples'] != len(out):
        bad.append(f"its {tag_e} says {e['samples']} samples, {len(out)} {tag_s} records")
    elif not out:
        bad.append('no sample')
    return out, e, bad


def most(seen):
    """The most of `seen` (the first of the most), or None."""
    return max(seen, key=lambda s: s['pct']) if seen else None


class Run:
    def __init__(self, path, m):
        self.path, self.m = path, m
        self.name = os.path.basename(os.path.normpath(path))
        self.real = os.path.realpath(path)
        self.digest = self.rows_digest = None
        # What's wrong: its execution; its evidence of the host (damaged,
        # missing or contradictory); its data. And what whole evidence
        # says of the host that the policy re-takes a run for.
        self.exec_why, self.env_why, self.data_why, self.noise_why = [], [], [], []
        self.run = None
        self.order = None
        self.started = None
        self.machine, self.machine_quiet, self.machine_dash = {}, None, None
        self.gates, self.alt_gates, self.f13, self.pairs = [], [], [], []
        self.empty_ok = set()
        self.part = self.alt_part = False  # its copies of its rows not whole
        self.reset()
        try:
            raw = read_text(os.path.join(path, 'run.json'))
            self.digest = hashlib.sha256(raw.encode()).hexdigest()
            self.run = strict_json(raw)
            self.execution()
        except Bad as e:
            self.exec_why.append(f'run.json {e}')
            self.run = None
        self.inventory()
        self.environment()
        lines, alt = self.rows()
        self.parse(lines)
        self.completeness()
        self.gates = self.gate_rows()
        for name, _, v in self.gates:
            if v is None and name not in self.empty_ok:
                self.data_why.append(f'{name}: no draws to judge')
        self.f13 = self.f13_rows()
        reported = sum(v[0] for _, v in self.f13 if v)
        if reported != self.raw_frames:
            self.data_why.append(f'{self.raw_frames} FRAME rows, {reported} reported in F13')
        self.pairs = self.paired()
        if alt is not None:
            # The other copy of its rows, judged too: a budget failed in
            # either fails the campaign.
            other = Run.__new__(Run)
            other.__dict__.update(self.__dict__)
            other.reset()
            other.data_why = []
            other.parse(alt)
            self.alt_gates = other.gate_rows()

    def reset(self):
        self.frames = collections.defaultdict(list)    # (proc, drive, win) -> [dict]: the manifest's text
        self.other = collections.defaultdict(list)     # (proc, drive, win, text) -> [dict]: another text's
        self.steps = {}                                 # (proc, drive, win, step) -> n
        self.steps_seen = collections.defaultdict(list)  # (proc, drive, win) -> [step], as read
        self.first = collections.defaultdict(list)      # (proc, kind) -> [(trial, build, apply, rest)], as read
        self.ledger = collections.defaultdict(dict)     # (proc, drive, win) -> {(trial, step): draws}
        self.ledger_seq = collections.defaultdict(list)  # (proc, drive, win) -> [(trial, step)], as read
        self.raw_frames = 0

    def status(self):
        """counted, excused (whole evidence of a host the policy re-takes
        a run for, nothing else wrong) or blocking."""
        if self.exec_why or self.env_why or self.data_why:
            return 'blocking'
        return 'excused' if self.noise_why else 'counted'

    def judged(self):
        """Its budgets judged: every run but the excused (whole evidence
        that the host wasn't quiet, nothing else wrong)."""
        return self.status() != 'excused'

    def procs(self):
        """(name, test) of each process the manifest declares, in order:
        whose logs are read and whose rows are judged, whatever run.json
        says (S3f-P2-1: a run.json that says otherwise blocks the run; it
        never changes which evidence is read)."""
        c = self.m['candidate']
        return [(self.principal(), c['test'])] + [(f'cold{k}', c['cold']) for k in range(1, c['cold_n'] + 1)]

    def execution(self):
        """run.json the runner's whole record, and what it says the
        manifest's; self.run None if it isn't the runner's record at all."""
        r, c, why = self.run, self.m['candidate'], self.exec_why
        errs = shape(r, RUN)
        if errs:
            why.append(say("run.json not the runner's record", errs))
            self.run = None
            return
        if not r['ok'] or r['why']:
            why.append('the runner failed it: ' + '; '.join(r['why'][:3]))
        b = r['bin']
        if b['sha256'] != c['sha256']:
            why.append(f"binary {b['sha256'][:12]}, not the manifest's {c['sha256'][:12]}")
        self.started, ended = when(r['started']), when(r['ended'])
        if ended < self.started:
            why.append(f"ended {r['ended']}, before it started {r['started']}")
        tests = [p['test'] for p in r['processes']]
        want = [(self.principal(), c['test'])] + [(f'cold{k}', c['cold']) for k in range(1, c['cold_n'] + 1)]
        if [(p['name'], p['test']) for p in r['processes']] != want:
            why.append(f'processes {len(tests)} ({", ".join(sorted(set(tests)))}), not the test then {c["cold_n"]} cold (cold1..)')
        if r['expected'] != {'tests': [c['test']], 'cold': c['cold'], 'cold_n': c['cold_n'], 'processes': c['cold_n'] + 1}:
            why.append(f"it expected {r['expected']}, not the manifest's processes")
        if len({p['pid'] for p in r['processes']} | {r['pid']}) != len(r['processes']) + 1:
            why.append('a pid twice among the runner and its processes')
        opts = self.argv()
        # The binary hashed is the binary run: --bin from the processes'
        # directory (--cwd from the runner's own), its realpath in every
        # process's argv.
        if opts is not None:
            cwd = os.path.normpath(os.path.join(r['cwd'], opts['--cwd'][0])) if opts['--cwd'] else r['cwd']
            if opts['--bin'] != [b['arg']] or b['cwd'] != cwd:
                why.append(f"bin.arg {b['arg']!r} from {b['cwd']!r}: not --bin {opts['--bin'][0]!r} from its --cwd {cwd!r}")
        if b['path'] != os.path.normpath(os.path.join(b['cwd'], b['arg'])):
            why.append(f"bin.path {b['path']!r}: not bin.arg {b['arg']!r} from {b['cwd']!r}")
        # S3f-P2-4: what ran is the runner's own copy of the binary, the
        # file it hashed: never the file at a path another build can
        # replace. Of the binary's name, in the runner's own directory
        # beside it (.measure-run-PID-*), so the test binary is itself.
        snap = os.path.dirname(b['exec'])
        if os.path.basename(b['exec']) != os.path.basename(b['realpath']) or os.path.dirname(snap) != os.path.dirname(b['realpath']) or not os.path.basename(snap).startswith(f".measure-run-{r['pid']}-"):
            why.append(f"bin.exec {b['exec']!r}: not a copy of {b['realpath']!r} (the runner runs and hashes its own copy)")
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
            if opts is not None and p['argv'] != opts['--pin'][0].split() + [b['exec'], p['test'], '--exact', '--ignored', '--nocapture', '--test-threads=1']:
                bad.append(f"its argv {' '.join(p['argv'])[:80]!r}, not the runner's (the binary its copy, bin.exec)")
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
                why.append(f'argv: {flag_[:40]!r} not a flag of the runner')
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
        if opts['--rows'] != [TAGS]:
            why.append(f"argv: --rows {opts['--rows'][0][:40]!r}, not {TAGS}")
        for k in ('--timeout', '--cold-timeout'):
            for v in opts[k]:
                try:
                    ok = math.isfinite(float(v)) and float(v) > 0
                except ValueError:
                    ok = False
                if not ok:
                    why.append(f'argv: {k} {v[:20]!r}')
        env = [kv.partition('=') for kv in opts['--env']]
        keys = [k for k, _, _ in env]
        if any(not k or not eq for k, eq, _ in env) or len(set(keys)) != len(keys):
            why.append(f"argv: --env {opts['--env']}: not each KEY=VALUE, each key once")
        self.order = dict((k, v) for k, _, v in env).get('STEP2_FIRST')
        if self.order not in ('A', 'B'):
            why.append('no STEP2_FIRST=A or B in its environment')
        return opts

    def inventory(self):
        """The run's directory holds what it declares, nothing else."""
        want = {'run.json', 'rows.txt'} | {f'{k:02d}-{name}.log' for k, (name, _) in enumerate(self.procs(), 1)} | {f'watch-{w}.log' for w in self.m['watchers']}
        try:
            extra = sorted(set(os.listdir(self.path)) - want)
        except OSError as e:
            self.exec_why.append(f'the run directory unreadable ({e.strerror or e})')
            return
        if extra:
            self.exec_why.append(f"{len(extra)} files the run doesn't declare: {', '.join(x[:40] for x in extra[:3])}")

    def watch_log(self, name):
        return read_lines(os.path.join(self.path, f'watch-{name}.log'))

    def environment(self):
        """Every watcher's log, read as its role's records."""
        for name, role in self.m['roles'].items():
            try:
                lines = self.watch_log(name)
            except Bad as e:
                self.env_why.append(f"the {role} watcher's log {e}")
                continue
            if role == 'quiet':
                self.quiet(lines)
            elif role == 'dash':
                self.dash(lines)
            else:
                said = {p['name']: p['pid'] for p in self.run['processes']} if self.run else {}
                pids = {n: said.get(n) for n, _ in self.procs()}
                bad, noise, self.machine = telemetry(lines, self.m['env']['cpu'], pids, self.m['env'].get('exempt', []))
                self.env_why += [f'machine telemetry: {w}' for w in bad]
                self.noise_why += [f'machine telemetry: {w}' for w in noise]

    def quiet(self, lines):
        """The quiet watcher's records (scripts/measure-quiet.py watch):
        its busiest its samples', the runner's pid excluded, the
        dashboard's excepted; then the host's quiet judged."""
        qz = self.m['quiet']
        got, e, bad = records(lines, QUIET_SAMPLE, QUIET_END, 'QUIET-SAMPLE', 'WATCH-END quiet')
        # S3f-P2-3: every sample's busiest is another process: never one
        # the run names (a process it ran; the runner, which it excluded,
        # and the dashboard, which it excepted, each checked below against
        # run.json and the manifest).
        known = {}
        if self.run is not None:
            known.update({p['pid']: f"{p['name']}'s (pid {p['pid']})" for p in self.run['processes']})
        if e is not None:
            known.update({p: f"the runner's, which it excluded (pid {p})" for p in e['exclude']})
            known.update({p: f"the dashboard's, which it excepted (pid {p})" for p in e['except']})
        for r in got:
            if r['top'] is not None and r['top']['pid'] in known:
                bad.append(f"sample {r['k']}'s busiest other process is {known[r['top']['pid']]}")
        if e is not None:
            top = most([r['top'] for r in got if r['top'] is not None])
            if e['most'] != top:
                bad.append(f"its busiest {e['most']} is not its samples' busiest {top}")
            if self.run is not None and e['exclude'] != [self.run['pid']]:
                bad.append(f"it excluded {e['exclude']}, not the runner's pid {self.run['pid']}")
            if sorted(e['except']) != sorted(self.m.get('dash', {}).get('pids', [])):
                bad.append(f"it excepted {e['except']}, not the dashboard's pids {self.m.get('dash', {}).get('pids', [])}")
            if e['load_end'] is None and not e['failed']:
                bad.append('no load at the end, and no read failed')
        self.env_why += [f"the quiet watcher's log: {w}" for w in bad]
        if bad:
            return
        failed = list(dict.fromkeys([w for r in got for w in r['failed']] + e['failed']))
        if failed:
            self.noise_why.append(f"the quiet watcher's reads failed {len(failed)} ways ({'; '.join(failed[:2])})")
        if e['most'] is not None and e['most']['pct'] > qz['other_max_pct']:
            self.noise_why.append(f"{e['most']['name']}({e['most']['pid']}) at {e['most']['pct']:.0f}% (limit {qz['other_max_pct']}%)")
        if e['load_end'] is not None and e['load_end'] >= qz['end_load_max']:
            self.noise_why.append(f"load {e['load_end']} at the end (limit under {qz['end_load_max']})")
        self.machine_quiet = e['most']

    def dash(self, lines):
        """The dashboard's records (scripts/measure-quiet.py pids): the
        manifest's pids, each in every sample, its most its samples'.
        Recorded, not a rule; a read that failed is a run re-taken."""
        want = self.m['dash']['pids']
        got, e, bad = records(lines, PIDS_SAMPLE, PIDS_END, 'PIDS-SAMPLE', 'WATCH-END pids')
        if e is not None:
            if e['pids'] != want:
                bad.append(f"its pids {e['pids']}, not the manifest's {want}")
            keys = [str(p) for p in want]
            off = next((r['k'] for r in got if list(r['pct']) != keys), None)
            if off is not None:
                bad.append(f"sample {off}'s pids are not the manifest's")
            top = most([{'pid': int(p), 'pct': v} for r in got for p, v in r['pct'].items() if v is not None])
            if e['most'] != top:
                bad.append(f"its most {e['most']} is not its samples' most {top}")
        self.env_why += [f"the dashboard's log: {w}" for w in bad]
        if bad:
            return
        failed = list(dict.fromkeys([w for r in got for w in r['failed']] + e['failed']))
        if failed:
            self.noise_why.append(f"the dashboard's reads failed {len(failed)} ways ({'; '.join(failed[:2])})")
        self.machine_dash = e['most']

    def logs(self):
        """Each process's log: its rows as the runner takes them (after its
        name), and libtest's lines against run.json's record of it. (rows,
        whole): every whole line of every log that can be read is kept,
        whatever another log's state (S3g-P2-1); whole only if every log
        is; rows None only if no log can be read at all."""
        out, whole, read = [], True, 0
        recs = {p['name']: p for p in self.run['processes']} if self.run else {}
        for k, (name, _) in enumerate(self.procs(), 1):
            log = f'{k:02d}-{name}.log'
            try:
                lines, why, _ = read_part(os.path.join(self.path, log))
            except Bad as e:
                self.exec_why.append(f'{log} {e}')
                whole = False
                continue
            read += 1
            if why:
                self.exec_why += [f'{log} {w}' for w in why]
                whole = False
            ran, result = [], []
            s = ''.join(x + '\n' for x in lines)
            for line in s.replace('\r\n', '\n').replace('\r', '\n').split('\n')[:-1]:
                mo = RAN.match(line)
                if mo:
                    ran.append(int(mo.group(1)))
                mo = RESULT.match(line)
                if mo:
                    result.append({'status': mo.group(1), 'passed': int(mo.group(2)), 'failed': int(mo.group(3))})
                line = PREFIX.sub('', line, count=1)
                if ROW.match(line):
                    out.append(f'{name}|{line}')
            if len(ran) != 1 or len(result) != 1:
                self.exec_why.append(f"{log}: {len(ran)} of libtest's 'running' lines and {len(result)} of its result lines, not one each")
            p = recs.get(name)
            if p is not None and (p['ran'], p['result']) != (ran[-1] if ran else None, result[-1] if result else None):
                self.exec_why.append(f"{log}: libtest ran {ran[-1] if ran else None}, its result {result[-1] if result else None}; run.json says {p['ran']}, {p['result']}")
        return (out if read else None), whole

    def rows(self):
        """The run's rows, two copies: rows.txt's and its logs', each what
        survives of it (S3g-P2-1: a file lost, cut short or not UTF-8 loses
        its own lines, never another's). The first: a whole copy (rows.txt,
        else its logs), else what survives (rows.txt's, else its logs');
        the other copy too where the two differ. Each is judged."""
        why = self.data_why
        txt, txt_whole = None, False
        try:
            txt, bad, raw = read_part(os.path.join(self.path, 'rows.txt'))
            self.rows_digest = hashlib.sha256(raw).hexdigest()
            why += [f'rows.txt {w}' for w in bad]
            txt_whole = not bad
        except Bad as e:
            why.append(f'rows.txt {e}')
        if txt is not None and self.run is not None and len(txt) != self.run['rows']:
            why.append(f"rows.txt holds {len(txt)} rows, the runner wrote {self.run['rows']}")
        logs, logs_whole = self.logs()
        copies = [(c, w) for c, w in ((txt, txt_whole), (logs, logs_whole)) if c is not None]
        copies.sort(key=lambda c: not c[1])
        if not copies:
            why.append('no rows: neither rows.txt nor any of its logs read')
            return [], None
        (first, self.part), rest = (copies[0][0], not copies[0][1]), copies[1:]
        if txt is not None and logs is not None and txt != logs:
            k = next((k for k, (a, b) in enumerate(zip(txt, logs)) if a != b), min(len(txt), len(logs)))
            why.append(f'rows.txt is not its logs\' rows ({len(txt)} rows, its logs {len(logs)}; first apart at row {k}: {(txt[k:k + 1] or ["none"])[0][:60]!r})')
            self.alt_part = not rest[0][1]
            return first, rest[0][0]
        return first, None

    def parse(self, lines):
        """The rows, every one read: each a row of this campaign, whole, of
        a process the run ran, once; another text's kept apart (its frames
        reported); nothing skipped."""
        why = self.data_why
        text = self.m['text']
        procs = {name for name, _ in self.procs()}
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
                f = self.frame(dict(zip(FIELDS, p[5:])))
                self.frames[(p[0], p[3], p[4])].append(f)
                odd = contradiction(f)
                if odd:
                    what = f'a FRAME row its own fields contradict ({odd})'
            if what is not None:
                wrong.setdefault(what, [0, line])[0] += 1
        for what, (n, line) in wrong.items():
            why.append(f'{what}: {line[:100]!r}' if n == 1 else f'{what} ({n} rows; the first {line[:100]!r})')
        for t, tags in alien.items():
            why.append(f"{sum(tags.values())} rows of text {t[:20]!r}, not the manifest's {text!r} ({', '.join(f'{g} {k}' for g, k in sorted(tags.items()))})")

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
            ok = WIN.fullmatch(p[4]) and STEP.fullmatch(p[5]) and nat_text(p[6])
        elif tag == 'TRIAL':
            ok = WIN.fullmatch(p[4]) and nat_text(p[5]) and STEP.fullmatch(p[6]) and nat_text(p[7])
        else:
            ok = all(nat_text(x) for x in p[4:8])
        return None if ok else f'a malformed {tag} row'

    @staticmethod
    def frame(d):
        """A FRAME row's fields checked: its numbers numbers, its step and
        view what they can be, its port's fields there exactly when it
        drew; None if not."""
        if not all(nat_text(d[k]) for k in ['i', 'n'] + NUMS) or STEP.fullmatch(d['step']) is None or d['dest'] not in DESTS:
            return None
        d['did'] = did(d['renders'])
        if d['did'] is None or d['port'] not in ('fresh', 'reuse', 'none'):
            return None
        if d['port'] == 'none':
            return d if (d['port_total'], d['port_views']) == ('-', '-') else None
        if not (nat_text(d['port_total']) and nat_text(d['port_views'])) or int(d['port_views']) > int(d['port_total']):
            return None
        return d

    def principal(self):
        return self.m['candidate']['test'].rsplit('::', 1)[-1]

    def pop(self, drive, win, proc=None):
        return self.frames.get((proc or self.principal(), drive, win), [])

    def colds(self):
        return [name for name, _ in self.procs() if name.startswith('cold')]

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
        dec = self.declared()
        for key, fs in self.frames.items():
            idx = [int(f['i']) for f in fs]
            if idx != list(range(len(idx))):
                why.append(f'{"/".join(key)}: draws numbered {idx[:3]}.., not 0..{len(idx) - 1}')
            if key in dec:
                odd = [f for f in fs if f['step'] in dec[key][0] and f['dest'] != dest(key[1], key[2], f['step'])]
                if odd:
                    f = odd[0]
                    why.append(f"{key[0]} {key[1]}/{key[2]}: {len(odd)} draws with {f['dest']} on screen, not {dest(key[1], key[2], f['step'])} (draw {f['i']}, {f['step']})")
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
        for c in self.colds():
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
                # In trial order, and each trial's steps in their order.
                last = None
                for f in fs:
                    if f['step'] not in steps:
                        continue
                    at = (int(f['n']), steps.index(f['step']))
                    if last is not None and at < last[0]:
                        why.append(f"{name}: draws out of order (draw {f['i']}: trial {at[0]} {f['step']} after trial {last[0][0]} {last[1]})")
                        break
                    last = (at, f['step'])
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

    # ── the gate's rows, from the draws ──

    def ns(self, fs, field):
        return [int(f[field]) for f in fs]

    def cold(self):
        return [f for key, fs in self.frames.items() if key[1] == 'first_cold' for f in fs]

    def gate_rows(self):
        """(row, limit, value in ms or None: no draws) for every gate row
        of the manifest's set, always each of them. The rows whose steps
        may draw nothing (their declared minimum 0) are named in
        `empty_ok`: no draws there is nothing to judge, not a gap."""
        g = GATES[self.m.get('gates', 'rev5')]
        self.empty_ok = set()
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
            out.append((f'I6 port reuse {drive} ({win}) p99', g['i6'][0], q(t, 0.99) / MS if t else None))
            out.append((f'I6 port reuse {drive} ({win}) max', g['i6'][1], max(t) / MS if t else None))
        for drive in ('value', 'scroll', 'resize'):
            t = self.ns(fresh(self.pop(drive, 'layered')), 'port_total')
            if g['update'][0] is not None:
                out.append((f'F6 port fresh {drive} (layered) p99', g['update'][0], q(t, 0.99) / MS if t else None))
            out.append((f'F6 port fresh {drive} (layered) max', g['update'][1], max(t) / MS if t else None))
        for kind in ('first_new', 'first_same'):
            t = self.ns([f for f in fresh(self.pop(kind, '-')) if f['step'] == 'first:open'], 'port_total')
            out.append((f'F6 first show {kind} max', g['first'], max(t) / MS if t else None))
        t = self.ns([f for f in fresh(self.cold()) if f['step'] == 'first:open'], 'port_total')
        out.append(('F6 first show first_cold max (the cold processes pooled)', g['first'], max(t) / MS if t else None))
        if g['steady'] is not None:
            out += self.f13_gates(g)
        return out

    def f13_populations(self):
        """F13-CPU's scope (POLICY rev 6 §3): the frames the page draws in,
        in the topology that ships: (its F13 row's name, steady or
        transition, its steps' declared minimum, its draws). Every other
        population (the unlayered and empty controls, Usage's I5 window,
        the round trip's Usage steps) is reported, never gated."""
        P = self.principal()
        out = []
        for drive in ('stream', 'app', 'beat', 'value', 'scroll', 'resize'):
            out.append((f'{drive} (layered)', 'steady', 1, self.pop(drive, 'layered')))
        out.append(('i5 (page)', 'steady', 1, self.pop('i5', 'page')))
        trip = self.pop('trip', 'layered')
        for step in ('page:switch', 'page:next', 'page:clock'):
            out.append((f'trip (layered) {step}', 'transition' if step == 'page:switch' else 'steady', TRIP[step], [f for f in trip if f['step'] == step]))
        for kind, fs, tail in (('first_new', self.pop('first_new', '-', P), ''), ('first_same', self.pop('first_same', '-', P), ''), ('first_cold', self.cold(), ' (the cold processes pooled)')):
            for step in FIRST:
                out.append((f'{kind} {step}{tail}', 'transition' if step == 'first:open' else 'steady', FIRST[step], [f for f in fs if f['step'] == step]))
        return out

    def f13_gates(self, g):
        """F13-CPU's rows: a steady population's whole draw at p99 and
        max, a transition's at max."""
        out = []
        for name, kind, least, fs in self.f13_populations():
            t = self.ns(fs, 'draw')
            rows = [('p99', g['steady'][0], q(t, 0.99) if t else None), ('max', g['steady'][1], max(t) if t else None)] if kind == 'steady' else [('max', g['transition'], max(t) if t else None)]
            for stat, limit, v in rows:
                row = f'F13-CPU {name} {stat}'
                if least == 0:
                    self.empty_ok.add(row)
                out.append((row, limit, v / MS if v is not None else None))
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



def contradiction(f):
    """What a FRAME row's own fields contradict, or None. Only what the
    instruments guarantee (gpui-pre 0.3.15 `Window::draw`, window.rs
    3861-4010: the draw's start, then its three phases one after another,
    then its end, one clock): the phases within the draw and the rest the
    difference (the harness writes draw.saturating_sub(phases)); the port's
    work (its build in the root's render, its prepaint, its paint) within
    the phases; the app's element's prepaint and paint within theirs; a
    page view rendered if and only if its port drew fresh (the port is the
    page views' root: they render in its draw alone, and its draw is fresh
    when one did, page.rs Port::paint); none with no port drawn."""
    draw, lay, pre, paint, rest = (int(f[k]) for k in ('draw', 'layout', 'prepaint', 'paint', 'rest'))
    work = lay + pre + paint
    if work > draw:
        return f'its phases {work} ns, more than its draw {draw}'
    if rest != draw - work:
        return f'its rest {rest} ns, not its draw less its phases {draw - work}'
    if int(f['app_pre']) > pre or int(f['app_paint']) > paint:
        return f"the app's element {f['app_pre']}/{f['app_paint']} ns, more than its phases {pre}/{paint}"
    if f['port'] != 'none' and int(f['port_total']) > work:
        return f"the port's work {f['port_total']} ns, more than the draw's phases {work}"
    if f['port'] == 'fresh' and f['did']['page'] != 1:
        return 'a fresh port, no page view rendered'
    if f['port'] == 'reuse' and f['did']['page'] != 0:
        return 'a reused port, a page view rendered'
    if f['port'] == 'none' and f['did']['page'] != 0:
        return 'no port drawn, a page view rendered'
    return None


def cell(why):
    return 'ok' if not why else '**' + '; '.join(why[:3]) + (f' (+{len(why) - 3})' if len(why) > 3 else '') + '**'


# Where a failure was found: (its other copy, that copy not whole).
WHERE = {
    (False, False): '',
    (True, False): ' (in its other copy of its rows)',
    (False, True): ' (in what survives of its rows: not whole)',
    (True, True): ' (in what survives of its other copy of its rows: not whole)',
}


def judge(runs, m):
    """The campaign's verdict on its runs (sorted by start): (exit status,
    budgets failed, what keeps it from passing). FAIL: a budget failed in
    a run judged (any but the excused), in either copy of its rows.
    INCOMPLETE: a blocking run, a run twice, or the counted runs not the
    manifest's number in its order. PASS: neither."""
    failed = []
    for r in runs:
        if not r.judged():
            continue
        for gates, where in ((r.gates, WHERE[False, r.part]), (r.alt_gates, WHERE[True, r.alt_part])):
            for name, limit, v in gates:
                if v is not None and v > limit:
                    failed.append(f'{r.name}: {name} {v:.3f} ms (limit {limit}){where}')
    failed = list(dict.fromkeys(failed))
    counted = [r for r in runs if r.status() == 'counted']
    why = [f'{r.name}: blocking (not counted and not excused: its evidence or data not whole, or its execution failed)' for r in runs if r.status() == 'blocking']
    for k, r in enumerate(runs):
        for r2 in runs[k + 1 :]:
            if r.real == r2.real or (r.digest and r.digest == r2.digest):
                why.append(f'the same run twice: {r.name}, {r2.name}')
            elif r.rows_digest and r.rows_digest == r2.rows_digest:
                why.append(f'the same rows.txt in two runs: {r.name}, {r2.name}')
            elif r.started is not None and r.started == r2.started:
                why.append(f'two runs started at once: {r.name}, {r2.name}')
    if len(counted) != m['runs']:
        why.append(f"{len(counted)} counted runs, not the manifest's {m['runs']}")
    elif [r.order for r in counted] != m['order']:
        why.append(f"the counted runs' order {[r.order for r in counted]}, not the manifest's {m['order']}")
    return (1 if failed else 3 if why else 0), failed, why


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--manifest', required=True)
    ap.add_argument('runs', nargs='*')
    # S3g-P3-1: whatever text reaches the report (a file's name not UTF-8,
    # an argv's), it's written, escaped; never a traceback.
    for out in (sys.stdout, sys.stderr):
        if hasattr(out, 'reconfigure'):
            out.reconfigure(errors='backslashreplace')
    a = ap.parse_args(argv)
    try:
        m = load_manifest(a.manifest)
    except (OSError, ValueError) as e:
        print(f'manifest: {e}')
        return 2
    runs = sorted((Run(p, m) for p in a.runs), key=lambda r: (r.started is None, r.started.timestamp() if r.started else 0))
    g = GATES[m.get('gates', 'rev5')]
    print(f"# Agent pages' timing campaign: {m['policy']}; {m['build']}; {m['text']}\n")
    ex = m['env'].get('exempt', [])
    if ex:
        print(f"Telemetry sources exempt by the manifest (a prospective exception: excused only where not there): {', '.join(ex)}.\n")
    print('| run | order | status | execution | environment | completeness | not as the policy needs (re-taken) | machine |')
    print('|---|---|---|---|---|---|---|---|')
    for r in runs:
        mc = r.machine
        f = mc.get('freq')
        qz, dash = r.machine_quiet, r.machine_dash
        machine = '; '.join(
            x
            for x in (
                ' '.join(f'{k} {mc[k]}' for k in STATIC if k in mc),
                f"{f['min']:.2f}/{f['median']:.2f}/{f['max']:.2f} GHz" if f else '',
                f"sibling max {mc['sibling_busy']['max']:.0f}%" if 'sibling_busy' in mc else '',
                f"pkg {mc['temp_pkg']['max']:.0f} C" if 'temp_pkg' in mc else '',
                f"throttle +{mc['throttle']['core']}/+{mc['throttle']['package']}" if 'throttle' in mc else '',
                f"busiest other {qz['name']} {qz['pct']:.0f}%" if qz else '',
                f"dashboard max {dash['pct']:.0f}%" if dash else '',
            )
            if x
        )
        print(f'| {r.name} | {r.order or "?"} | {r.status()} | {cell(r.exec_why)} | {cell(r.env_why)} | {cell(r.data_why)} | {cell(r.noise_why)} | {machine or "–"} |')
    judged = [r for r in runs if r.judged()]
    code, failed, why = judge(runs, m)
    if judged:
        names = ' | '.join(r.name for r in judged)
        line = '|---|' + '---|' * (len(judged) + 1)
        print(f'\n## Gated rows (ms), every run but the excused\n\n| row | limit | {names} | verdict |\n{line}---|')
        for k, (name, limit, _) in enumerate(judged[0].gates):
            vals = [r.gates[k][2] for r in judged]
            seen = [v for v in vals if v is not None]
            worst = max(seen) if seen else None
            if worst is not None and worst > limit:
                verdict = f'**FAIL** ({worst:.3f}, {worst / limit:.1f}×)'
            elif len(seen) < len(vals) and name in judged[0].empty_ok:
                verdict = 'no draws (its steps may draw none)' if not seen else 'pass (no draws in ' + ', '.join(r.name for r, v in zip(judged, vals) if v is None) + ': its steps may draw none)'
            elif len(seen) < len(vals):
                verdict = '**no draws** in ' + ', '.join(r.name for r, v in zip(judged, vals) if v is None)
            else:
                verdict = 'pass'
            print(f'| {name} | {limit} | ' + ' | '.join('–' if v is None else f'{v:.3f}' for v in vals) + f' | {verdict} |')
        gated = {name for name, _, _, _ in judged[0].f13_populations()} if g['steady'] is not None else set()
        head = 'every population reported; F13-CPU gates the frames the page draws in (layered), above' if gated else 'reported, not gated'
        print(f'\n## F13, whole-window draw (CPU side only): {head}\n\nEach cell: p99 / max (draws). {F13} ms beside them.\n\n| population | {names} | report |\n|---|' + '---|' * (len(judged) + 1))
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
            print(f'| {name} | ' + ' | '.join(cells) + f" | {report}{' (gated)' if name in gated else ''} |")
        print('\nFRAME rows reported / read: ' + ', '.join(f'{r.name} {sum(v[0] for _, v in r.f13 if v)} / {r.raw_frames}' for r in judged) + '.')
        print(f'\n## Paired comparisons (ms), run by run: reported, not gated\n\nThe run is the unit: median, min and max over the runs judged.\n\n| comparison | {names} | median | min | max |\n|---|' + '---|' * (len(judged) + 3))
        for k, (name, _) in enumerate(judged[0].pairs):
            vals = [r.pairs[k][1] for r in judged]
            seen = [v for v in vals if v is not None]
            spread = [f'{statistics.median(seen):.3f}', f'{min(seen):.3f}', f'{max(seen):.3f}'] if seen else ['–'] * 3
            print(f'| {name} | ' + ' | '.join('–' if v is None else f'{v:.3f}' for v in vals) + ' | ' + ' | '.join(spread) + ' |')
    passed = (
        "PASS: the gated rows (I5, I6, F6) in every run; F13 and the comparisons are reported, not gated. Not an approval of the product's whole performance"
        if g['steady'] is None
        else f"PASS (revision 6, set {m['gates']}): the gated rows (I5, I6, F6, and F13-CPU on the frames the page draws in) in every run, for the measured scene only, on this host's CPU test platform. Not the renderer or the present, not F8's cap, not the product's F13: the frames the page isn't drawn in (the Usage switch among them) are reported, not gated"
    )
    verdict = {1: 'FAIL', 3: 'INCOMPLETE (not certified)', 0: passed}[code]
    excused = [r.name for r in runs if r.status() == 'excused']
    print(f'\n**Campaign: {verdict}**' + (f" (excused and re-taken: {', '.join(excused)})" if excused else ''))
    for w in failed + why:
        print(f'- {w}')
    return code


if __name__ == '__main__':
    sys.exit(main())
