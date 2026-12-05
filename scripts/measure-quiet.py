#!/usr/bin/env python3
"""measure-quiet.py check|watch|pids: the host's other processes around a timing run.

    measure-quiet.py check [--except PID ...]
    measure-quiet.py watch STOPFILE --exclude PID [--except PID ...]
    measure-quiet.py pids STOPFILE PID [PID ...]

check (a run's start rule, POLICY revision 1): a 3 s sample of every
process's CPU; prints the 1-minute load and any process above 5%; exit 0
when the load is below 1.0 and none is above 5%. --except's pids (the
dashboard, POLICY revision 2) aren't counted.

watch (the quiet watcher of scripts/measure-run.py: `measure-quiet.py
watch "$MEASURE_STOP" --exclude "$MEASURE_PID" --except ...`): every 2 s
until STOPFILE exists, a sample: the busiest process outside the run
(not --exclude's pids or their descendants, not --except's), as
`QUIET-SAMPLE {"k", "top": {"name", "pid", "pct"} or null, "failed"}`.
Then `WATCH-END quiet {"samples", "most", "load_end", "exclude",
"except", "failed"}`: the samples taken, the busiest in any sample (the
first of the most), the 1-minute load at the end.

pids (the dashboard: recorded, not a rule): every 2 s each pid's CPU
share, null while it isn't running, as `PIDS-SAMPLE {"k", "pct":
{pid: share or null}, "failed"}`; then `WATCH-END pids {"samples",
"pids", "most": {"pid", "pct"} or null, "failed"}`.

A read that fails is said ("failed": why, each once), never skipped: a
process that exits between its listing and its read is gone, not a
failure. scripts/pages-gate-summary.py judges these records.
MEASURE_ENV_ROOT (tests): where /proc is. MEASURE_QUIET_INTERVAL: the
sample period, s.
"""
import argparse
import json
import os
import sys
import time

ROOT = os.environ.get('MEASURE_ENV_ROOT', '/')
HZ = os.sysconf('SC_CLK_TCK')


def at(p):
    return os.path.join(ROOT, p.lstrip('/'))


def snap(failed):
    """{pid: (name, ppid, cpu ticks)} of every process; each read that
    failed (not a process gone) added to `failed`."""
    out = {}
    try:
        pids = [p for p in os.listdir(at('/proc')) if p.isascii() and p.isdigit()]
    except OSError as e:
        failed.append(f'/proc: {e.strerror}')
        return out
    for p in pids:
        try:
            with open(at(f'/proc/{p}/stat'), 'rb') as f:
                s = f.read().decode()
        except (FileNotFoundError, ProcessLookupError):
            continue  # it has exited
        except OSError as e:
            failed.append(f'/proc/{p}/stat: {e.strerror}')
            continue
        except ValueError:
            failed.append(f'/proc/{p}/stat: not text')
            continue
        r = s.rfind(')')
        fields = s[r + 2 :].split()
        if s.find('(') < 0 or r < 0 or len(fields) < 13 or not all(x.isascii() and x.isdigit() for x in (fields[1], fields[11], fields[12])):
            failed.append(f'/proc/{p}/stat: not a stat line')
            continue
        out[int(p)] = (s[s.find('(') + 1 : r], int(fields[1]), int(fields[11]) + int(fields[12]))
    return out


def load(failed):
    """The 1-minute load, or None (its failure added to `failed`)."""
    try:
        with open(at('/proc/loadavg')) as f:
            v = f.read().split()[0]
        x = float(v)
        if x >= 0 and x == x and x != float('inf'):
            return round(x, 2)
        failed.append(f'/proc/loadavg: {v!r}')
    except OSError as e:
        failed.append(f'/proc/loadavg: {e.strerror}')
    except (ValueError, IndexError):
        failed.append('/proc/loadavg: not a load line')
    return None


def pct(a, b, p, dt):
    return round(100.0 * (b[p][2] - a[p][2]) / HZ / dt, 1) if p in a and p in b and dt > 0 else None


def outside(b, exclude):
    """`exclude` and every descendant of one in `b`."""
    skip = set(exclude)
    grew = True
    while grew:
        grew = False
        for p, (_, ppid, _) in b.items():
            if ppid in skip and p not in skip:
                skip.add(p)
                grew = True
    return skip


def once(seq):
    return list(dict.fromkeys(seq))


def samples(stop, interval, each):
    """Every `interval` s until `stop` exists, a sample: `each(k, a, b, dt,
    failed)`'s record (the snaps before and now, the reads that failed
    since the last), printed; the records."""
    out = []
    failed = []
    a, t0 = snap(failed), time.monotonic()
    while not os.path.exists(stop):
        time.sleep(interval)
        b, t1 = snap(failed), time.monotonic()
        tag, rec = each(len(out) + 1, a, b, t1 - t0, once(failed))
        print(f'{tag} ' + json.dumps(rec), flush=True)
        out.append(rec)
        failed = []
        a, t0 = b, t1
    return out


def watch(stop, exclude, excepted, interval):
    def each(k, a, b, dt, failed):
        skip = outside(b, exclude) | set(excepted) | {os.getpid()}
        top = None
        for p, (name, _, _) in sorted(b.items()):
            v = pct(a, b, p, dt)
            if p not in skip and v is not None and v > 0.5 and (top is None or v > top['pct']):
                top = {'name': name, 'pid': p, 'pct': v}
        return 'QUIET-SAMPLE', {'k': k, 'top': top, 'failed': failed}

    got = samples(stop, interval, each)
    tops = [r['top'] for r in got if r['top'] is not None]
    most = max(tops, key=lambda t: t['pct']) if tops else None
    failed = []
    end = {'samples': len(got), 'most': most, 'load_end': load(failed), 'exclude': list(exclude), 'except': list(excepted), 'failed': failed}
    print('WATCH-END quiet ' + json.dumps(end), flush=True)


def pids(stop, which, interval):
    def each(k, a, b, dt, failed):
        return 'PIDS-SAMPLE', {'k': k, 'pct': {str(p): pct(a, b, p, dt) for p in which}, 'failed': failed}

    got = samples(stop, interval, each)
    seen = [{'pid': int(p), 'pct': v} for r in got for p, v in r['pct'].items() if v is not None]
    most = max(seen, key=lambda s: s['pct']) if seen else None
    print('WATCH-END pids ' + json.dumps({'samples': len(got), 'pids': list(which), 'most': most, 'failed': []}), flush=True)


def check(excepted):
    failed = []
    a = snap(failed)
    t0 = time.monotonic()
    time.sleep(3)
    b = snap(failed)
    dt = time.monotonic() - t0
    skip = set(excepted) | {os.getpid()}
    hot = sorted(((pct(a, b, p, dt), p, b[p][0]) for p in b if p not in skip and (pct(a, b, p, dt) or 0) > 5), reverse=True)
    lo = load(failed)
    print(f'load {lo}; above 5%: ' + (', '.join(f'{n}({p}) {c:.0f}%' for c, p, n in hot) or 'none') + (f"; failed: {'; '.join(once(failed)[:3])}" if failed else ''))
    return 0 if lo is not None and lo < 1.0 and not hot and not failed else 1


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('mode', choices=('check', 'watch', 'pids'))
    ap.add_argument('rest', nargs='*')
    ap.add_argument('--exclude', type=int, action='append', default=[])
    ap.add_argument('--except', dest='excepted', type=int, action='append', default=[])
    a = ap.parse_args(argv)
    interval = float(os.environ.get('MEASURE_QUIET_INTERVAL', '2'))
    if a.mode == 'check':
        if a.rest:
            ap.error('check takes no STOPFILE')
        return check(a.excepted)
    if not a.rest:
        ap.error(f'{a.mode} needs its STOPFILE')
    if a.mode == 'watch':
        if len(a.rest) != 1 or len(a.exclude) != 1:
            ap.error('watch: STOPFILE, and --exclude the runner\'s pid once')
        watch(a.rest[0], a.exclude, a.excepted, interval)
        return 0
    try:
        which = [int(x) for x in a.rest[1:]]
    except ValueError:
        ap.error('pids: each a pid')
    if not which or len(set(which)) != len(which) or min(which) <= 0:
        ap.error('pids: one pid or more, each once')
    pids(a.rest[0], which, interval)
    return 0


if __name__ == '__main__':
    sys.exit(main())
