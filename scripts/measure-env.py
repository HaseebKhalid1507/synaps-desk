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

A reading it can't take is unavailable, never zero: a sampled source is
{"n": the samples it was read in, its spread} or {"n": 0, "unavailable":
why}; a static fact it can't read is null; the throttle counters
{"unavailable": why}. scripts/pages-gate-summary.py judges these records.
MEASURE_ENV_ROOT (tests): where /sys and /proc are. MEASURE_ENV_INTERVAL:
the sample period, s; MEASURE_ENV_TICK: the period of the looks, s.
"""
import argparse
import glob
import json
import os
import re
import statistics
import time

ROOT = os.environ.get('MEASURE_ENV_ROOT', '/')


def at(p):
    return os.path.join(ROOT, p.lstrip('/'))


def rd(p):
    try:
        with open(at(p)) as f:
            return f.read().strip() or None
    except (OSError, ValueError):
        return None


NAT = re.compile(r'[0-9]+')


def num(p):
    v = rd(p)
    return int(v) if v is not None and NAT.fullmatch(v) else None


def cpus(spec):
    """`0-3,6` -> {0, 1, 2, 3, 6}; None if it isn't a CPU list."""
    out = set()
    for part in (spec or '').split(','):
        a, _, b = part.partition('-')
        if not a.isdigit() or (b and not b.isdigit()):
            return None
        out.update(range(int(a), int(b or a) + 1))
    return out or None


class Cpu:
    def __init__(self, n):
        self.n = n
        self.dir = f'/sys/devices/system/cpu/cpu{n}'
        # The sibling sampled is the one read at the start; the end's
        # static facts read it again (a change, or its loss, is seen there).
        self.sibling = self.read_sibling()
        self.core = rd(f'{self.dir}/topology/core_id')

    def read_sibling(self):
        sib = cpus(rd(f'{self.dir}/topology/thread_siblings_list')) or set()
        return min(sib - {self.n}) if sib - {self.n} else None

    def static(self):
        no_turbo = rd('/sys/devices/system/cpu/intel_pstate/no_turbo')
        if no_turbo is None:
            boost = rd('/sys/devices/system/cpu/cpufreq/boost')
            no_turbo = {'0': '1', '1': '0'}.get(boost)
        mx = num(f'{self.dir}/cpufreq/cpuinfo_max_freq')
        return {
            'cpu': self.n,
            'governor': rd(f'{self.dir}/cpufreq/scaling_governor'),
            'epp': rd(f'{self.dir}/cpufreq/energy_performance_preference'),
            'no_turbo': no_turbo,
            'sibling': self.read_sibling(),
            'max_ghz': mx / 1e6 if mx is not None else None,
            'online': rd('/sys/devices/system/cpu/online'),
        }

    def freq(self):
        f = num(f'{self.dir}/cpufreq/scaling_cur_freq')
        return f / 1e6 if f is not None else None

    def temps(self):
        """(package, this core), C; None for a sensor not there, not read,
        or there twice (which is it?)."""
        want = {'Package id 0': 0, f'Core {self.core}': 1} if self.core is not None else {'Package id 0': 0}
        got = [[], []]
        for lab in sorted(glob.glob(at('/sys/class/hwmon/hwmon*/temp*_label'))):
            try:
                with open(lab) as f:
                    name = f.read().strip()
            except (OSError, ValueError):
                continue
            if name not in want:
                continue
            try:
                with open(lab.replace('_label', '_input')) as f:
                    val = f.read().strip()
            except (OSError, ValueError):
                val = None
            got[want[name]].append(int(val) / 1000 if val is not None and NAT.fullmatch(val) else None)
        pkg, mine = (g[0] if len(g) == 1 else None for g in got)
        return pkg, mine

    def throttle(self):
        c = num(f'{self.dir}/thermal_throttle/core_throttle_count')
        p = num(f'{self.dir}/thermal_throttle/package_throttle_count')
        return (c, p) if c is not None and p is not None else None


def jiffies(cpu):
    """CPU `cpu`'s (total, idle) jiffies, or None."""
    try:
        with open(at('/proc/stat')) as f:
            for line in f:
                if line.startswith(f'cpu{cpu} '):
                    xs = line.split()[1:]
                    if not all(NAT.fullmatch(x) for x in xs):
                        return None
                    v = [int(x) for x in xs]
                    return sum(v), v[3] + v[4]
    except (OSError, ValueError, IndexError):
        pass
    return None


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
    for d in sorted(glob.glob(os.path.join(base, 'task', '[0-9]*'))):
        tid = os.path.basename(d)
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


def spread(vals, samples, why, keys):
    got = [v for v in vals if v is not None]
    if not got:
        return {'n': 0, 'unavailable': why}
    s = {'n': len(got)}
    for k in keys:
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
    a = jiffies(c.sibling) if c.sibling is not None else None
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
        b = jiffies(c.sibling) if c.sibling is not None else None
        busy = None
        if a and b and b[0] > a[0]:
            busy = 100.0 * ((b[0] - a[0]) - (b[1] - a[1])) / (b[0] - a[0])
        sibs.append(busy)
        a = b
        pkg, core = c.temps()
        pkgs.append(pkg)
        cores.append(core)
    t1 = c.throttle()
    run = {
        'samples': n,
        'freq': spread(freqs, n, f'no cpu{cpu} scaling_cur_freq', ('min', 'median', 'max')),
        'sibling_busy': spread(sibs, n, 'no SMT sibling' if c.sibling is None else f'no cpu{c.sibling} line in /proc/stat', ('max', 'mean')),
        'temp_pkg': spread(pkgs, n, 'no one readable Package id 0 sensor', ('max',)),
        'temp_core': spread(cores, n, f'no one readable Core {c.core} sensor', ('max',)),
        'throttle': {'core': t1[0] - t0[0], 'package': t1[1] - t0[1]} if t0 and t1 else {'unavailable': f'no cpu{cpu} thermal_throttle counters'},
        'affinity': dict(tick=tick, **gaps, by_process=seen)
        if active
        else {'unavailable': 'no --active ledger (MEASURE_ACTIVE)'},
    }
    print('ENV-RUN ' + json.dumps(run))
    print('ENV-STATIC end ' + json.dumps(c.static()))
    print(f'WATCH-END env samples {n}', flush=True)


def snap(cpu):
    c = Cpu(cpu)
    s = c.static()
    pkg, core = c.temps()
    t = c.throttle()
    s.update(freq_ghz=c.freq(), temp_pkg=pkg, temp_core=core, throttle={'core': t[0], 'package': t[1]} if t else None)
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
