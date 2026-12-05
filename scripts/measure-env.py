#!/usr/bin/env python3
"""measure-env.py snap|watch [STOPFILE] [--pid PID] [--cpu N]: the machine a timing run ran on.

snap: one line, `ENV-STATIC snap {json}`: the static facts (the CPU watched,
its governor, EPP, turbo, SMT sibling, maximum frequency, the online CPUs)
and the readings now (frequency, package and core temperature, the
thermal-throttle counters).

watch STOPFILE (a watcher of scripts/measure-run.py: `measure-env.py watch
"$MEASURE_STOP" --pid "$MEASURE_PID" --cpu 6`): `ENV-STATIC start {json}`,
then every 2 s until STOPFILE exists a sample: the CPU's frequency, its
sibling's busy share (/proc/stat), package and core temperature, and the
CPU affinity of PID's descendants that are pinned (allowed fewer than every
online CPU: the test process under taskset). Then `ENV-RUN {json}` (each
source's spread, the throttle counters' growth, the affinities seen),
`ENV-STATIC end {json}` and `WATCH-END env samples N`.

A reading it can't take is unavailable, never zero: a sampled source is
{"n": the samples it was read in, its spread} or {"n": 0, "unavailable":
why}; a static fact it can't read is null; the throttle counters
{"unavailable": why}. scripts/pages-gate-summary.py judges these records.
MEASURE_ENV_ROOT (tests): where /sys and /proc are. MEASURE_ENV_INTERVAL:
the sample period, s.
"""
import argparse
import glob
import json
import os
import statistics
import time

ROOT = os.environ.get('MEASURE_ENV_ROOT', '/')


def at(p):
    return os.path.join(ROOT, p.lstrip('/'))


def rd(p):
    try:
        with open(at(p)) as f:
            return f.read().strip() or None
    except OSError:
        return None


def num(p):
    v = rd(p)
    return int(v) if v is not None and v.isdigit() else None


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
        sib = cpus(rd(f'{self.dir}/topology/thread_siblings_list')) or set()
        self.sibling = min(sib - {n}) if sib - {n} else None
        self.core = rd(f'{self.dir}/topology/core_id')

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
            'sibling': self.sibling,
            'max_ghz': mx / 1e6 if mx is not None else None,
            'online': rd('/sys/devices/system/cpu/online'),
        }

    def freq(self):
        f = num(f'{self.dir}/cpufreq/scaling_cur_freq')
        return f / 1e6 if f is not None else None

    def temps(self):
        """(package, this core), C; None for a sensor not there."""
        pkg = mine = None
        for lab in sorted(glob.glob(at('/sys/class/hwmon/hwmon*/temp*_label'))):
            try:
                with open(lab) as f:
                    name = f.read().strip()
                with open(lab.replace('_label', '_input')) as f:
                    val = f.read().strip()
            except OSError:
                continue
            if not val.isdigit():
                continue
            if name == 'Package id 0':
                pkg = int(val) / 1000
            elif self.core is not None and name == f'Core {self.core}':
                mine = int(val) / 1000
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
                    v = [int(x) for x in line.split()[1:]]
                    return sum(v), v[3] + v[4]
    except (OSError, ValueError, IndexError):
        pass
    return None


def pinned(pid, online):
    """The CPU lists of `pid`'s descendants allowed fewer than every online CPU."""
    kids = {}
    for d in glob.glob(at('/proc/[0-9]*')):
        try:
            with open(os.path.join(d, 'stat')) as f:
                s = f.read()
            kids.setdefault(int(s[s.rfind(')') + 2:].split()[1]), []).append(int(os.path.basename(d)))
        except (OSError, ValueError, IndexError):
            continue
    out, todo = [], list(kids.get(pid, []))
    while todo:
        p = todo.pop()
        todo += kids.get(p, [])
        try:
            with open(at(f'/proc/{p}/status')) as f:
                allowed = next((x.split(':', 1)[1].strip() for x in f if x.startswith('Cpus_allowed_list:')), None)
        except OSError:
            continue
        if cpus(allowed) and (online is None or cpus(allowed) < online):
            out.append(allowed)
    return out


def spread(vals, samples, why, keys):
    got = [v for v in vals if v is not None]
    if not got:
        return {'n': 0, 'unavailable': why}
    s = {'n': len(got)}
    for k in keys:
        s[k] = round({'min': min, 'max': max, 'median': statistics.median, 'mean': statistics.mean}[k](got), 3)
    return s


def watch(stop, pid, cpu):
    c = Cpu(cpu)
    print('ENV-STATIC start ' + json.dumps(c.static()), flush=True)
    online = cpus(rd('/sys/devices/system/cpu/online'))
    interval = float(os.environ.get('MEASURE_ENV_INTERVAL', '2'))
    t0 = c.throttle()
    freqs, sibs, pkgs, cores, pins = [], [], [], [], {}
    seen = 0
    a = jiffies(c.sibling) if c.sibling is not None else None
    n = 0
    while not os.path.exists(stop):
        time.sleep(interval)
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
        if pid is not None:
            lists = pinned(pid, online)
            if lists:
                seen += 1
                for x in set(lists):
                    pins[x] = pins.get(x, 0) + 1
    t1 = c.throttle()
    run = {
        'samples': n,
        'freq': spread(freqs, n, f'no cpu{cpu} scaling_cur_freq', ('min', 'median', 'max')),
        'sibling_busy': spread(sibs, n, 'no SMT sibling' if c.sibling is None else f'no cpu{c.sibling} line in /proc/stat', ('max', 'mean')),
        'temp_pkg': spread(pkgs, n, 'no Package id 0 sensor', ('max',)),
        'temp_core': spread(cores, n, f'no Core {c.core} sensor', ('max',)),
        'throttle': {'core': t1[0] - t0[0], 'package': t1[1] - t0[1]} if t0 and t1 else {'unavailable': f'no cpu{cpu} thermal_throttle counters'},
        'affinity': {'n': seen, 'cpus': pins} if pid is not None else {'n': 0, 'cpus': {}, 'unavailable': 'no --pid'},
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
    ap.add_argument('--pid', type=int)
    ap.add_argument('--cpu', type=int, default=6)
    a = ap.parse_args()
    if a.mode == 'snap':
        snap(a.cpu)
    elif not a.stop:
        ap.error('watch needs its STOPFILE')
    else:
        watch(a.stop, a.pid, a.cpu)


if __name__ == '__main__':
    main()
