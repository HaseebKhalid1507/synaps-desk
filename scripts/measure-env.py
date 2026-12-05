#!/usr/bin/env python3
"""measure-env.py snap|watch [STOPFILE] [--active FILE] [--cpu N]: the machine a timing run ran on.

snap: one line, `ENV-STATIC snap {json}`: the static facts (the CPU watched,
its governor, EPP, turbo, SMT sibling, maximum frequency, the online CPUs)
and the readings now (frequency, package and core temperature, the
thermal-throttle counters).

watch STOPFILE (a watcher of scripts/measure-run.py: `measure-env.py watch
"$MEASURE_STOP" --cpu 6`; --active defaults to $MEASURE_ACTIVE, the
runner's file naming the process it runs now): `ENV-STATIC start {json}`,
then every 2 s until STOPFILE exists a sample: the CPU's frequency, its
sibling's busy share (/proc/stat), package and core temperature. Every
0.1 s between, a look at the process the runner says runs: the CPUs each
of its threads may run on, kept by the process's name. A look is one of:
no process named ("between"), the process named gone ("gone": it has
exited), still taskset, not yet the test ("starting"), the ledger itself
unreadable ("ledger_failed", with the first why), or the process's
threads: each read is kept, and a read that failed while the process and
the thread were there fails the look ("failed", with the first why): a
failure is never a gap, and what was read beside it is kept. Then
`ENV-RUN {json}` (each source's spread, the throttle counters' growth,
the affinities each measured process was seen with), `ENV-STATIC end
{json}` (every fact read again) and `WATCH-END env samples N`.

A reading it can't take is never a zero, and a read that fails is never
an absence: a source is absent only where it isn't there (no such file,
no such sensor), and failed where it is and couldn't be read (an error,
a path through a file, not text, not a number, a sensor's label or
directory unreadable, two sensors with one label). Reads taken together
(the two throttle counters; the start and the end) fail if any failed,
every why kept: an absence beside a failure never hides it. A sampled source is {"n": the samples it was read in,
"absent", "absent_why", "failed", "why", its spread}; a static fact is
its value or null, the record's "failed" saying each fact that couldn't
be read; the throttle counters' growth, or {"absent": why} or {"failed":
why}. scripts/pages-gate-summary.py judges these records.
MEASURE_ENV_ROOT (tests): where /sys and /proc are. MEASURE_ENV_INTERVAL:
the sample period, s; MEASURE_ENV_TICK: the period of the looks, s.
"""
import argparse
import json
import os
import re
import statistics
import time

ROOT = os.environ.get('MEASURE_ENV_ROOT', '/')


def at(p):
    return os.path.join(ROOT, p.lstrip('/'))


class Got:
    """A read's outcome: its value; or absent (the source isn't there:
    `why`); or failed (it is there and couldn't be read: `why`). A
    failure is never an absence."""

    def __init__(self, value=None, absent=None, failed=None):
        self.value, self.absent, self.failed = value, absent, failed

    def __repr__(self):
        return f'Got({self.value!r}, absent={self.absent!r}, failed={self.failed!r})'


def rd(p):
    """File `p`'s text, stripped: absent if it isn't there, failed if it
    can't be read, isn't text or is empty (and if a directory of its path
    is a file: something is there, not what should be)."""
    try:
        with open(at(p), 'rb') as f:
            b = f.read()
    except FileNotFoundError:
        return Got(absent=f'no {p}')
    except OSError as e:
        return Got(failed=f'{p}: {e.strerror}')
    try:
        v = b.decode('utf-8').strip()
    except UnicodeDecodeError:
        return Got(failed=f'{p}: not text')
    return Got(v) if v else Got(failed=f'{p}: empty')


NAT = re.compile(r'0|[1-9][0-9]{0,18}')  # ASCII digits, below 10^19


def combined(gots, value):
    """Several reads as one: failed if any failed (every why kept), else
    absent if any is absent (every why), else `value` of their values. A
    failure is never hidden by an absence beside it."""
    failed = [g.failed for g in gots if g.failed]
    if failed:
        return Got(failed='; '.join(failed))
    absent = [g.absent for g in gots if g.value is None]
    if absent:
        return Got(absent='; '.join(absent))
    return Got(value([g.value for g in gots]))


def num(p):
    g = rd(p)
    if g.value is not None and not NAT.fullmatch(g.value):
        return Got(failed=f'{p}: {g.value[:20]!r}, not a number')
    return Got(int(g.value)) if g.value is not None else g


CPU_MAX = 4096


def cpus(spec):
    """`0-3,6` -> {0, 1, 2, 3, 6}; None if it isn't a CPU list (ASCII
    digits, each range's ends in order, below CPU_MAX)."""
    if not isinstance(spec, str) or not re.fullmatch(r'(0|[1-9][0-9]{0,3})(-(0|[1-9][0-9]{0,3}))?(,(0|[1-9][0-9]{0,3})(-(0|[1-9][0-9]{0,3}))?)*', spec):
        return None
    out = set()
    for part in spec.split(','):
        a, _, b = part.partition('-')
        lo, hi = int(a), int(b or a)
        if lo > hi or hi >= CPU_MAX:
            return None
        out.update(range(lo, hi + 1))
    return out


class Cpu:
    def __init__(self, n):
        self.n = n
        self.dir = f'/sys/devices/system/cpu/cpu{n}'
        # The sibling sampled is the one read at the start; the end's
        # static facts read it again (a change, or its loss, is seen there).
        self.sibling = self.read_sibling()
        core = rd(f'{self.dir}/topology/core_id')
        if core.value is not None and not NAT.fullmatch(core.value):
            core = Got(failed=f'{self.dir}/topology/core_id: {core.value[:20]!r}')
        self.core = core

    def read_sibling(self):
        """The CPU's SMT sibling: absent if it has none."""
        g = rd(f'{self.dir}/topology/thread_siblings_list')
        if g.value is None:
            return g
        sib = cpus(g.value)
        if sib is None or self.n not in sib:
            return Got(failed=f'{self.dir}/topology/thread_siblings_list: {g.value[:20]!r}')
        return Got(min(sib - {self.n})) if sib - {self.n} else Got(absent='no SMT sibling')

    def static(self):
        """The static facts: each its value, or null; `failed`: each fact
        that couldn't be read, why (null and not there: absent)."""
        no_turbo = rd('/sys/devices/system/cpu/intel_pstate/no_turbo')
        if no_turbo.absent:
            boost = rd('/sys/devices/system/cpu/cpufreq/boost')
            no_turbo = Got({'0': '1', '1': '0'}[boost.value]) if boost.value in ('0', '1') else boost if boost.value is None else Got(failed=f'cpufreq/boost: {boost.value[:20]!r}')
        mx = num(f'{self.dir}/cpufreq/cpuinfo_max_freq')
        online = rd('/sys/devices/system/cpu/online')
        if online.value is not None and cpus(online.value) is None:
            online = Got(failed=f'online: {online.value[:20]!r}, not a CPU list')
        facts = {
            'governor': rd(f'{self.dir}/cpufreq/scaling_governor'),
            'epp': rd(f'{self.dir}/cpufreq/energy_performance_preference'),
            'no_turbo': no_turbo,
            'sibling': self.read_sibling(),
            'max_ghz': Got(mx.value / 1e6) if mx.value is not None else mx,
            'online': online,
        }
        out = {'cpu': self.n, **{k: g.value for k, g in facts.items()}}
        out['failed'] = {k: g.failed for k, g in facts.items() if g.failed}
        return out

    def freq(self):
        f = num(f'{self.dir}/cpufreq/scaling_cur_freq')
        return Got(f.value / 1e6) if f.value is not None else f

    def temps(self):
        """(package, this core), C: each its sensor's reading; absent if
        no sensor is labelled so; failed if one so labelled can't be read
        or two are, or any sensor's label can't be read (it might be
        either). A sensor is known by its label alone."""
        names = {'Package id 0': 0}
        if self.core.value is not None:
            names[f'Core {self.core.value}'] = 1
        got = [[], []]

        def both(why):
            return Got(failed=why), Got(failed=why) if self.core.value is not None else self.core

        base = '/sys/class/hwmon'
        try:
            mons = sorted(os.listdir(at(base)))
        except FileNotFoundError:
            mons = []  # no sensors on this host
        except OSError as e:
            return both(f'{base}: {e.strerror}')
        for mon in mons:
            # Every sensor directory listed is read: one that can't be (a
            # file, unreadable, gone since it was listed) might have been
            # the sensor, so discovery failed; it never narrows.
            try:
                labels = sorted(x for x in os.listdir(at(f'{base}/{mon}')) if re.fullmatch(r'temp[0-9]+_label', x))
            except FileNotFoundError:
                return both(f'{base}/{mon}: listed, then gone')
            except OSError as e:
                return both(f'{base}/{mon}: {e.strerror}')
            for lab in labels:
                name = rd(f'{base}/{mon}/{lab}')
                if name.value is None:
                    return both(f'an unreadable sensor label: {name.failed or name.absent}')
                if name.value not in names:
                    continue
                v = num(f'{base}/{mon}/{lab[: -len("_label")]}_input')
                got[names[name.value]].append(Got(v.value / 1000) if v.value is not None else Got(failed=v.failed or f'{mon}/{lab}: its input not there'))
        out = []
        for k, (label, g) in enumerate(zip(('Package id 0', f'Core {self.core.value}'), got)):
            if k == 1 and self.core.value is None:
                out.append(Got(failed=self.core.failed) if self.core.failed else Got(absent=self.core.absent))
            elif len(g) > 1:
                out.append(Got(failed=f'{label}: {len(g)} sensors'))
            elif g:
                out.append(g[0])
            else:
                out.append(Got(absent=f'no {label} sensor'))
        return tuple(out)

    def throttle(self):
        """The (core, package) throttle counters: failed if either read
        failed, else absent if either isn't there."""
        c = num(f'{self.dir}/thermal_throttle/core_throttle_count')
        p = num(f'{self.dir}/thermal_throttle/package_throttle_count')
        return combined((c, p), tuple)


def throttle_growth(t0, t1):
    """The counters' growth, start (`t0`) to end (`t1`): failed if either
    end failed (each why) or they went back, or if they were read at one
    end and not there at the other; absent if not there at both."""
    failed = [f'{w}: {g.failed}' for w, g in (('start', t0), ('end', t1)) if g.failed]
    if failed:
        return {'failed': '; '.join(failed)}
    if t0.value is None and t1.value is None:
        return {'absent': t0.absent if t0.absent == t1.absent else f'start: {t0.absent}; end: {t1.absent}'}
    if t0.value is None or t1.value is None:
        return {'failed': f"read at the {'end' if t0.value is None else 'start'}, not there at the {'start' if t0.value is None else 'end'} ({t0.absent or t1.absent})"}
    grew = {'core': t1.value[0] - t0.value[0], 'package': t1.value[1] - t0.value[1]}
    return grew if min(grew.values()) >= 0 else {'failed': f'the throttle counters went back: {t0.value} then {t1.value}'}


def jiffies(cpu):
    """CPU `cpu`'s (total, idle) jiffies; failed if /proc/stat can't be
    read or has no whole line for it."""
    try:
        with open(at('/proc/stat'), 'rb') as f:
            lines = f.read().decode('utf-8').splitlines()
    except OSError as e:
        return Got(failed=f'/proc/stat: {e.strerror}')
    except UnicodeDecodeError:
        return Got(failed='/proc/stat: not text')
    mine = [x.split()[1:] for x in lines if x.startswith(f'cpu{cpu} ')]
    if len(mine) != 1 or len(mine[0]) < 5 or not all(NAT.fullmatch(x) for x in mine[0]):
        return Got(failed=f'/proc/stat: not one whole cpu{cpu} line')
    v = [int(x) for x in mine[0]]
    return Got((sum(v), v[3] + v[4]))


def pairs(ps):
    if len({k for k, _ in ps}) != len(ps):
        raise ValueError('a key twice')
    return dict(ps)


def running(active):
    """What the runner's ledger says runs now: (name, pid); None, no
    process; or a str, why the ledger can't be read (never a gap)."""
    try:
        with open(active) as f:
            text = f.read()
    except OSError as e:
        return f'unreadable ({e.strerror})'
    except ValueError:
        return 'not text'
    try:
        a = json.loads(text, object_pairs_hook=pairs)
    except ValueError:
        return f'not JSON: {text[:40]!r}'
    if a == {'name': None, 'pid': None}:
        return None
    ok = isinstance(a, dict) and set(a) == {'name', 'pid'} and isinstance(a['name'], str) and a['name']
    if ok and isinstance(a['pid'], int) and not isinstance(a['pid'], bool) and a['pid'] > 0:
        return a['name'], a['pid']
    return f'not a ledger line: {text[:40]!r}'


GONE, STARTING = 'gone', 'starting'


def look(pid):
    """GONE (the process has exited), STARTING (still taskset), or (the
    allowed-CPU list of each thread read, why each read that failed while
    its process and thread were there failed)."""
    base = at(f'/proc/{pid}')
    try:
        with open(os.path.join(base, 'comm')) as f:
            comm = f.read().strip()
    except OSError as e:
        return GONE if not os.path.isdir(base) else ([], [f'comm: {e.strerror}'])
    except ValueError:
        return [], ['comm: not text']
    if comm == 'taskset':
        return STARTING
    got, failed = [], []
    try:
        tids = sorted(t for t in os.listdir(os.path.join(base, 'task')) if t.isascii() and t.isdigit())
    except OSError as e:
        if not os.path.isdir(base):
            return GONE
        return [], [f'task: {e.strerror}']
    for tid in tids:
        d = os.path.join(base, 'task', tid)
        try:
            with open(os.path.join(d, 'status')) as f:
                v = next((x.split(':', 1)[1].strip() for x in f if x.startswith('Cpus_allowed_list:')), None)
        except OSError as e:
            if os.path.isdir(d):
                failed.append(f'thread {tid}: {e.strerror}')
            continue  # else the thread has exited
        except ValueError:
            failed.append(f'thread {tid}: not text')
            continue
        if cpus(v) is None:
            failed.append(f'thread {tid}: no Cpus_allowed_list')
        else:
            got.append(v)
    if not got and not failed:
        if not os.path.isdir(base):
            return GONE
        failed.append('no thread listed')
    return got, failed


def spread(gots, keys):
    """A sampled source's record: the samples it was read in (`n`) and
    their spread; the samples it wasn't there in (`absent`, the first
    why) and those it couldn't be read in (`failed`, the first why)."""
    got = [g.value for g in gots if g.value is not None]
    absent = [g.absent for g in gots if g.value is None and not g.failed]
    failed = [g.failed for g in gots if g.failed]
    s = {'n': len(got), 'absent': len(absent), 'absent_why': absent[0] if absent else None, 'failed': len(failed), 'why': failed[0] if failed else None}
    for k in keys if got else ():
        s[k] = round({'min': min, 'max': max, 'median': statistics.median, 'mean': statistics.mean}[k](got), 3)
    return s


def watch(stop, active, cpu):
    c = Cpu(cpu)
    print('ENV-STATIC start ' + json.dumps(c.static()), flush=True)
    interval = float(os.environ.get('MEASURE_ENV_INTERVAL', '2'))
    tick = float(os.environ.get('MEASURE_ENV_TICK', '0.1'))
    t0 = c.throttle()
    freqs, sibs, pkgs, cores = [], [], [], []
    seen = {}
    gaps = {'ticks': 0, 'between': 0, 'gone': 0, 'starting': 0, 'ledger_failed': 0, 'ledger_why': None}
    a = jiffies(c.sibling.value) if c.sibling.value is not None else None
    n = 0
    due = time.monotonic() + interval
    while not os.path.exists(stop):
        time.sleep(tick)
        if active:
            gaps['ticks'] += 1
            r = running(active)
            lk = look(r[1]) if isinstance(r, tuple) else None
            if isinstance(r, str):
                gaps['ledger_failed'] += 1
                gaps['ledger_why'] = gaps['ledger_why'] or r
            elif r is None:
                gaps['between'] += 1
            elif lk in (GONE, STARTING):
                gaps[lk] += 1
            else:
                name, pid = r
                got, failed = lk
                p = seen.setdefault(name, {'pid': pid, 'n': 0, 'failed': 0, 'why': None, 'cpus': {}})
                if p['pid'] != pid:
                    failed.append(f'pid {pid} named too (first {p["pid"]})')
                p['n'] += 1
                for x in sorted(set(got)):
                    p['cpus'][x] = p['cpus'].get(x, 0) + 1
                if failed:
                    p['failed'] += 1
                    p['why'] = p['why'] or failed[0]
        if time.monotonic() < due:
            continue
        due += interval
        n += 1
        freqs.append(c.freq())
        if c.sibling.value is None:
            sibs.append(c.sibling)
        else:
            b = jiffies(c.sibling.value)
            if b.failed or a.failed:
                sibs.append(Got(failed=b.failed or f'the reading before: {a.failed}'))
            elif b.value[0] <= a.value[0] or not 0 <= b.value[1] - a.value[1] <= b.value[0] - a.value[0]:
                sibs.append(Got(failed=f'cpu{c.sibling.value} jiffies {a.value} then {b.value}'))
            else:
                sibs.append(Got(100.0 * ((b.value[0] - a.value[0]) - (b.value[1] - a.value[1])) / (b.value[0] - a.value[0])))
            a = b
        pkg, core = c.temps()
        pkgs.append(pkg)
        cores.append(core)
    throttle = throttle_growth(t0, c.throttle())
    run = {
        'samples': n,
        'freq': spread(freqs, ('min', 'median', 'max')),
        'sibling_busy': spread(sibs, ('max', 'mean')),
        'temp_pkg': spread(pkgs, ('max',)),
        'temp_core': spread(cores, ('max',)),
        'throttle': throttle,
        'affinity': dict(tick=tick, **gaps, by_process=seen) if active else {'absent': 'no --active ledger (MEASURE_ACTIVE)'},
    }
    print('ENV-RUN ' + json.dumps(run))
    print('ENV-STATIC end ' + json.dumps(c.static()))
    print(f'WATCH-END env samples {n}', flush=True)


def snap(cpu):
    c = Cpu(cpu)
    s = c.static()
    pkg, core = c.temps()
    t = c.throttle()
    say = lambda g: g.value if g.value is not None else {'failed': g.failed} if g.failed else {'absent': g.absent}
    if t.value is not None:
        t = Got(dict(zip(('core', 'package'), t.value)))
    s.update(freq_ghz=say(c.freq()), temp_pkg=say(pkg), temp_core=say(core), throttle=say(t))
    print('ENV-STATIC snap ' + json.dumps(s))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('mode', choices=('snap', 'watch'))
    ap.add_argument('stop', nargs='?')
    ap.add_argument('--active', default=os.environ.get('MEASURE_ACTIVE'))
    ap.add_argument('--cpu', type=int, default=6)
    a = ap.parse_args()
    if a.mode == 'snap':
        snap(a.cpu)
    elif not a.stop:
        ap.error('watch needs its STOPFILE')
    else:
        watch(a.stop, a.active, a.cpu)


if __name__ == '__main__':
    main()
