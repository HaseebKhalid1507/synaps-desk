#!/usr/bin/env python3
"""measure-run.py: one timing run of a test binary's measuring tests, failing closed.

    measure-run.py --bin BIN --out DIR --test ID [--test ID ...]
                   [--cold ID --cold-n N] [--timeout S] [--cold-timeout S]
                   [--pin 'taskset -c 6'] [--cwd DIR] [--env K=V ...]
                   [--watch NAME=CMD ...] [--rows TAG,TAG,...]

Each --test runs once, in order, then --cold runs --cold-n times, each a
process of its own: `BIN ID --exact --ignored --nocapture --test-threads=1`
(after --pin's words), in its own process group, killed at its timeout.

Nothing is dropped and nothing fails quietly:
- Every process's complete output is kept (DIR/NN-<name>.log), with its
  exit status, signal, timeout, and what libtest said it ran.
- A process counts only if it exited 0, wasn't killed or timed out, and
  libtest ran exactly one test, which passed ("running 1 test" and
  "test result: ok. 1 passed; 0 failed"). Every test ID must be in the
  binary's own --list before anything runs.
- Each watcher (--watch NAME=CMD, run by the shell with MEASURE_STOP, a
  file that appears when the processes are done, MEASURE_PID, and
  MEASURE_ACTIVE, a file saying which process runs now: one JSON line,
  `{"name": NAME, "pid": PID}`, or `{"name": null, "pid": null}` between
  processes) runs for the whole run; it counts only if it exits 0 and
  prints a line beginning `WATCH-END`. Its output is kept
  (DIR/watch-NAME.log).
- The binary is one file, fixed before anything runs: --bin is a path
  from the processes' working directory (--cwd, from the runner's own;
  the runner's if none), made absolute (`bin.path`), its links resolved
  (`bin.realpath`). A path is not a file (another build can replace or
  rewrite it at any time), so the runner reads that file once, into a
  copy of its own (`bin.exec`: of its name, in a private directory beside
  it), hashing the bytes it copies (SHA-256; the source's size and mtime
  as read); the copy is what is listed and run, every process: what is
  hashed is what runs. The copy unchanged (its inode, size, mtime, ctime
  and mode) is checked before each launch and at the end; changed, the
  run fails and nothing more runs. It is removed when the run ends. run.json keeps --bin as given (`bin.arg`), the directory
  it is from (`bin.cwd`) and the runner's own working directory (`cwd`)
  and pid (`pid`).
- Rows (lines beginning with one of --rows' tags and `|`, default
  STEP2,BASE,SLOW,FRAME,STEPS,FIRST,TRIAL) are copied to DIR/rows.txt, each after its
  process's name, from every process; libtest's `test ID ... ` prefix on
  the line a test's first output shares is taken off, not the row.

DIR/run.json says all of it, and `ok`: every process and every watcher
counted. The exit status is 0 only then; 1 if the run failed; 2 on a
usage error.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

RAN = re.compile(r'^running (\d+) tests?$')
RESULT = re.compile(r'^test result: (\w+)\. (\d+) passed; (\d+) failed;')
PREFIX = re.compile(r'^test \S+ \.\.\. ')


def snapshot(real):
    """The runner's own copy of the binary at `real`, executable: (its
    directory, its path, the SHA-256 of the bytes copied, the source's
    size and mtime as opened). Torn by a build writing the source as it's
    read, its hash is no build's: the manifest's hash says so."""
    d = tempfile.mkdtemp(prefix=f'.measure-run-{os.getpid()}-', dir=os.path.dirname(real))
    try:
        dst = os.path.join(d, os.path.basename(real))
        h = hashlib.sha256()
        with open(real, 'rb') as src, open(dst, 'xb') as out:
            st = os.fstat(src.fileno())
            for chunk in iter(lambda: src.read(1 << 20), b''):
                h.update(chunk)
                out.write(chunk)
        os.chmod(dst, 0o700)
    except BaseException:
        shutil.rmtree(d, ignore_errors=True)
        raise
    return d, dst, h.hexdigest(), st.st_size, int(st.st_mtime)


def stamp(path):
    """What a change to the file at `path` changes."""
    st = os.stat(path)
    return (st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns, st.st_mode)


def libtest(log):
    """What libtest said: how many tests it ran, and its result line."""
    ran, result = None, None
    with open(log, errors='replace') as f:
        for line in f:
            line = line.rstrip('\n')
            m = RAN.match(line)
            if m:
                ran = int(m.group(1))
            m = RESULT.match(line)
            if m:
                result = {'status': m.group(1), 'passed': int(m.group(2)), 'failed': int(m.group(3))}
    return ran, result


def active(args, name, pid):
    """The process running now, for the watchers (MEASURE_ACTIVE): written
    aside, then renamed over, so a watcher reads a whole line."""
    path = os.path.join(args.out, '.active')
    with open(path + '.new', 'w') as f:
        f.write(json.dumps({'name': name, 'pid': pid}) + '\n')
    os.replace(path + '.new', path)


def run_one(k, name, test, args, timeout):
    log = os.path.join(args.out, f'{k:02d}-{name}.log')
    argv = args.pin.split() + [args.exec, test, '--exact', '--ignored', '--nocapture', '--test-threads=1']
    env = dict(os.environ)
    for kv in args.env:
        key, _, val = kv.partition('=')
        env[key] = val
    t0 = time.monotonic()
    with open(log, 'wb') as f:
        p = subprocess.Popen(argv, stdout=f, stderr=subprocess.STDOUT, cwd=args.proc_cwd, env=env, start_new_session=True)
        active(args, name, p.pid)
        timed_out = False
        try:
            rc = p.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            for sig, grace in ((signal.SIGTERM, 5), (signal.SIGKILL, None)):
                try:
                    os.killpg(p.pid, sig)
                except ProcessLookupError:
                    break
                try:
                    p.wait(timeout=grace)
                    break
                except subprocess.TimeoutExpired:
                    continue
            rc = p.wait()
        active(args, None, None)
    secs = time.monotonic() - t0
    ran, result = libtest(log)
    why = []
    if timed_out:
        why.append(f'timed out after {timeout} s')
    if rc < 0:
        why.append(f'killed by signal {-rc}')
    elif rc != 0:
        why.append(f'exit status {rc}')
    if ran != 1:
        why.append(f'libtest ran {ran} tests, not 1')
    if result is None:
        why.append('no libtest result line')
    elif (result['status'], result['passed'], result['failed']) != ('ok', 1, 0):
        why.append(f"libtest's result: {result['status']}, {result['passed']} passed, {result['failed']} failed")
    return {
        'name': name,
        'test': test,
        'argv': argv,
        'pid': p.pid,
        'log': os.path.basename(log),
        'rc': rc,
        'timed_out': timed_out,
        'seconds': round(secs, 3),
        'ran': ran,
        'result': result,
        'ok': not why,
        'why': why,
    }


def rows(out, procs, tags):
    pat = re.compile(r'^(?:%s)\|' % '|'.join(re.escape(t) for t in tags))
    n = 0
    with open(os.path.join(out, 'rows.txt'), 'w') as w:
        for p in procs:
            with open(os.path.join(out, p['log']), errors='replace') as f:
                for line in f:
                    line = PREFIX.sub('', line.rstrip('\n'), count=1)
                    if pat.match(line):
                        w.write(f"{p['name']}|{line}\n")
                        n += 1
    return n


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--bin', required=True)
    ap.add_argument('--out', required=True)
    ap.add_argument('--test', action='append', default=[], required=True)
    ap.add_argument('--cold')
    ap.add_argument('--cold-n', type=int, default=0)
    ap.add_argument('--timeout', type=float, default=2400)
    ap.add_argument('--cold-timeout', type=float, default=300)
    ap.add_argument('--pin', default='')
    ap.add_argument('--cwd', default=None)
    ap.add_argument('--env', action='append', default=[])
    ap.add_argument('--watch', action='append', default=[])
    ap.add_argument('--rows', default='STEP2,BASE,SLOW,FRAME,STEPS,FIRST,TRIAL')
    args = ap.parse_args()
    if (args.cold is None) != (args.cold_n == 0):
        ap.error('--cold and --cold-n go together')
    os.makedirs(args.out, exist_ok=True)
    if os.listdir(args.out):
        ap.error(f'{args.out} is not empty: a run is never written over another')
    here = os.getcwd()
    args.proc_cwd = os.path.normpath(os.path.join(here, args.cwd)) if args.cwd else here
    path = os.path.normpath(os.path.join(args.proc_cwd, args.bin))
    args.real = os.path.realpath(path)
    record = {'argv': sys.argv, 'cwd': here, 'pid': os.getpid(), 'started': time.strftime('%Y-%m-%dT%H:%M:%S%z'), 'why': []}
    record['bin'] = {'arg': args.bin, 'cwd': args.proc_cwd, 'path': path, 'realpath': args.real, 'exec': None, 'sha256': None, 'size': None, 'mtime': None}
    snap = None
    try:
        snap, args.exec, digest, size, mtime = snapshot(args.real)
        record['bin'].update(exec=args.exec, sha256=digest, size=size, mtime=mtime)
        args.stamp = stamp(args.exec)
        listed = subprocess.run([args.exec, '--list', '--ignored'], capture_output=True, text=True, cwd=args.proc_cwd, timeout=120)
        names = {line.rsplit(': ', 1)[0] for line in listed.stdout.splitlines() if line.endswith(': test')}
    except (OSError, subprocess.SubprocessError) as e:
        record['why'].append(f'the binary: {e}')
        names = set()
    try:
        return finish(args, record, names)
    finally:
        if snap is not None:
            shutil.rmtree(snap, ignore_errors=True)


def changed(args, when):
    """Why the copy that runs isn't the one hashed, or None."""
    try:
        if stamp(args.exec) != args.stamp:
            return f'the binary run ({args.exec}) changed during the run ({when})'
    except OSError as e:
        return f'the binary run ({args.exec}) unreadable during the run ({when}: {e.strerror})'
    return None


def finish(args, record, names):
    expected = args.test + ([args.cold] if args.cold else [])
    record['expected'] = {'tests': args.test, 'cold': args.cold, 'cold_n': args.cold_n, 'processes': len(args.test) + args.cold_n}
    for t in expected:
        if t not in names:
            record['why'].append(f'{t} is not in the binary\'s --list')
    procs, watchers = [], []
    if not record['why']:
        stop = os.path.join(args.out, '.stop')
        active(args, None, None)
        env = dict(os.environ, MEASURE_STOP=stop, MEASURE_PID=str(os.getpid()), MEASURE_ACTIVE=os.path.join(args.out, '.active'))
        for w in args.watch:
            name, _, cmd = w.partition('=')
            log = os.path.join(args.out, f'watch-{name}.log')
            f = open(log, 'wb')
            watchers.append((name, cmd, log, f, subprocess.Popen(['bash', '-c', cmd], stdout=f, stderr=subprocess.STDOUT, env=env)))
        plan = [(t.rsplit('::', 1)[-1], t, args.timeout) for t in args.test]
        plan += [(f'cold{k}', args.cold, args.cold_timeout) for k in range(1, args.cold_n + 1)]
        for k, (name, test, timeout) in enumerate(plan, 1):
            bad = changed(args, f'before {name}')
            if bad:
                record['why'].append(bad)
                break
            procs.append(run_one(k, name, test, args, timeout))
        bad = changed(args, 'at the end')
        if bad and not any('changed during the run' in w for w in record['why']):
            record['why'].append(bad)
        open(stop, 'w').close()
        for name, cmd, log, f, p in watchers:
            try:
                rc = p.wait(timeout=60)
            except subprocess.TimeoutExpired:
                p.kill()
                rc = p.wait()
            f.close()
            text = open(log, errors='replace').read()
            why = []
            if rc != 0:
                why.append(f'exit status {rc}')
            if not any(line.startswith('WATCH-END') for line in text.splitlines()):
                why.append('no WATCH-END line')
            record.setdefault('watchers', []).append({'name': name, 'cmd': cmd, 'log': os.path.basename(log), 'rc': rc, 'ok': not why, 'why': why})
        os.remove(stop)
        os.remove(os.path.join(args.out, '.active'))
    record['processes'] = procs
    record.setdefault('watchers', [])
    record['rows'] = rows(args.out, procs, args.rows.split(','))
    for p in procs:
        record['why'] += [f"{p['name']} ({p['test']}): {w}" for w in p['why']]
    for w in record['watchers']:
        record['why'] += [f"watcher {w['name']}: {x}" for x in w['why']]
    if len(procs) != record['expected']['processes'] and not record['why']:
        record['why'].append(f"{len(procs)} processes ran, not {record['expected']['processes']}")
    record['ok'] = not record['why']
    record['ended'] = time.strftime('%Y-%m-%dT%H:%M:%S%z')
    with open(os.path.join(args.out, 'run.json'), 'w') as f:
        json.dump(record, f, indent=1)
    print(f"measure-run: {'ok' if record['ok'] else 'FAILED'}; {len(procs)} processes, {record['rows']} rows, in {args.out}")
    for w in record['why']:
        print(f'  {w}')
    return 0 if record['ok'] else 1


if __name__ == '__main__':
    sys.exit(main())
