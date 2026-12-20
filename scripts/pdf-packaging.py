#!/usr/bin/env python3
"""G7 on Linux (file-viewer p3-pdf-spike.md §8): packaging.

    python3 scripts/pdf-packaging.py pins [--deps=DIR] [--metadata-on=F --metadata-off=F]
    python3 scripts/pdf-packaging.py cost --off=BIN --on=BIN [--out=FILE.json]

`pins`: the PDF engine pinned, and what it builds into the desk in NOTICE,
against the record (scripts/pdf-engine.json):
- the manifest names hayro and read-fonts exactly as recorded: the version,
  default features off, the features listed;
- Cargo.lock has each crate the feature adds at its recorded version and
  checksum;
- cargo metadata, the feature on and off (run here unless given): the crates
  it adds are exactly the recorded ones, each with exactly its recorded
  features, and the features it adds to crates already in the desk are
  exactly the recorded ones;
- the release build's dep-info (--deps, default target/release/deps): every
  file each added crate compiles that isn't Rust source (or Markdown, its
  docs) is recorded, every recorded file is compiled, and each names the
  notices it needs;
- NOTICE holds every marker of every notice a compiled file names.
Data compiled from Rust source (generated tables) can't be told from code
mechanically: those the audit found are recorded, and each must still be
compiled. Any change to the engine's crates fails the version check first,
which is the cue to audit again.

`cost`: the binary's size and its starts, the release desk with the feature
off (--off, the shipped build) and on (--on), on this machine, against the proposed
thresholds below:
- size: the stripped release binaries' bytes and sections;
- the desk's process start, warm: exec to exit of an entry that returns at
  once (`--md-survival` with no file), the two binaries interleaved;
- the helper's start (`--pdf-survival`'s `start_ms`: spawn to Hello
  accepted, the parent's checks and limits included), warm: the process's
  first start (it chooses the faces) and RESPAWNS respawns (`--fresh`);
- cold, reported and not judged: both starts again after dropping the page
  cache, COLD times each.
The evidence must be complete (fails closed); it is written to --out, with
the thresholds and the misses, and a table goes to stdout (and
$GITHUB_STEP_SUMMARY)."""
import json, math, os, re, statistics, subprocess, sys, tempfile, time, tomllib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
RECORD = os.path.join(HERE, 'pdf-engine.json')
DESK = 'synaps-desktop'
MANIFEST = os.path.join(ROOT, 'crates', DESK, 'Cargo.toml')

# Proposed pass numbers, for review: §8 names what G7 measures, not what
# passes. Fixed before the first measurement.
# - The feature's size, on minus off: A.4's in-desk estimate (+5.9 MB) and
#   the desk's own PDF code it didn't count, under the PDFium alternative's
#   +9.6 MB (its library included), which D2's size argument rests on.
SIZE_DELTA_MAX = 8 << 20
# - What the feature adds to every launch of the desk, warm: the median of
#   exec to exit, on minus off.
PROCESS_START_DELTA_MAX_MS = 5.0
# - A helper's start, warm, over the first and every respawn: the median
#   under 50 ms leaves half of 100 ms (an answer that still feels at once)
#   for Open and the first page (A.5: first page, median 16 ms); none past
#   a quarter of Hello's 1 s deadline.
HELPER_START_MEDIAN_MAX_MS = 50.0
HELPER_START_MAX_MS = 250.0
RUNS = 101
RESPAWNS = 50
COLD = 10
# The desk's usage error for `--md-survival` with no file.
QUICK_ARGS = ['--md-survival']
QUICK_EXIT = 2


def key(name, version):
    return f'{name} {version}'


# ---- pins ----------------------------------------------------------------


def check_manifest(record, manifest):
    return []  # RED
    misses = []
    deps = manifest.get('dependencies', {})
    for name, want in record['manifest'].items():
        got = deps.get(name)
        if not isinstance(got, dict):
            misses.append(f'manifest: {name} is {got!r}, not a table')
            continue
        norm = dict(got)
        if 'features' in norm:
            norm['features'] = sorted(norm['features'])
        w = dict(want)
        if 'features' in w:
            w['features'] = sorted(w['features'])
        if norm != w:
            misses.append(f'manifest: {name} is {got}, recorded {want}')
    return misses


def check_lock(record, lock):
    return []  # RED
    misses = []
    have = {key(p['name'], p['version']): p.get('checksum') for p in lock.get('package', [])}
    for k, want in record['adds'].items():
        if k not in have:
            misses.append(f'Cargo.lock: no {k}')
        elif have[k] != want['checksum']:
            misses.append(f'Cargo.lock: {k} checksum {have[k]}, recorded {want["checksum"]}')
    return misses


def closure(meta):
    """The desk's normal dependencies, transitively: key -> (features, package)."""
    nodes = {n['id']: n for n in meta['resolve']['nodes']}
    pk = {p['id']: p for p in meta['packages']}
    roots = [i for i, p in pk.items() if p['name'] == DESK and p.get('source') is None]
    if len(roots) != 1:
        raise ValueError(f'{len(roots)} {DESK} packages in the metadata')
    seen, todo = set(), list(roots)
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]['deps']:
            if any(k.get('kind') is None for k in d['dep_kinds']):
                todo.append(d['pkg'])
    return {key(pk[i]['name'], pk[i]['version']): (sorted(nodes[i]['features']), pk[i]) for i in seen}


def check_metadata(record, meta_on, meta_off):
    return []  # RED
    misses = []
    try:
        on, off = closure(meta_on), closure(meta_off)
    except (KeyError, ValueError, TypeError) as e:
        return [f'metadata: unreadable ({e})']
    adds = {k for k in on if k not in off}
    for k in sorted(adds - set(record['adds'])):
        misses.append(f'metadata: the feature adds {k}, not recorded')
    for k in sorted(set(record['adds']) - adds):
        misses.append(f'metadata: recorded {k}, not added by the feature')
    for k in sorted(adds & set(record['adds'])):
        if on[k][0] != sorted(record['adds'][k]['features']):
            misses.append(f'metadata: {k} features {on[k][0]}, recorded {record["adds"][k]["features"]}')
    changes = {}
    for k in set(on) & set(off):
        if k.split(' ')[0] == DESK:
            continue
        extra = sorted(set(on[k][0]) - set(off[k][0]))
        if extra:
            changes[k] = extra
    want = {k: sorted(v) for k, v in record['changes'].items()}
    for k in sorted(set(changes) | set(want)):
        if changes.get(k) != want.get(k):
            misses.append(f'metadata: the feature adds features {changes.get(k, [])} to {k}, recorded {want.get(k, [])}')
    return misses


REGISTRY = re.compile(r'/registry/src/[^/]+/([^/]+)/(.+)$')
BUILD_OUT = re.compile(r'/build/[^/]+-[0-9a-f]{16}/out/(.+)$')


def dep_paths(text):
    """Every path a dep-info file names (`target: dep dep ...` lines)."""
    paths = []
    for line in text.splitlines():
        head, sep, deps = line.partition(': ')
        # Comments (`# env-dep:`) and rules with no dependencies name nothing.
        if not sep or line.startswith('#'):
            continue
        for p in re.split(r'(?<!\\) ', deps.strip()):
            if p:
                paths.append(os.path.normpath(p.replace('\\ ', ' ')))
    return paths


def compiled_files(dep_infos):
    """crate directory ("name-version") -> the files its compiles named:
    relative to the crate, `OUT_DIR/...` for build output, or the whole path
    for anything else. A dep-info file is its first source's crate's."""
    out = {}
    for _, text in dep_infos:
        paths = dep_paths(text)
        first = next((REGISTRY.search(p) for p in paths if REGISTRY.search(p)), None)
        if first is None:
            continue
        crate = first.group(1)
        files = out.setdefault(crate, set())
        for p in paths:
            m, b = REGISTRY.search(p), BUILD_OUT.search(p)
            if m and m.group(1) == crate:
                files.add(m.group(2))
            elif b:
                files.add('OUT_DIR/' + b.group(1))
            elif not p.endswith('.d'):
                files.add(p)
    return out


def is_source(f):
    return f.endswith('.rs') and not f.startswith('OUT_DIR/') and not f.startswith('/')


def notices_of(v):
    return [v] if isinstance(v, str) else list(v)


def check_compiled(record, dep_infos):
    return []  # RED
    misses = []
    built = compiled_files(dep_infos)
    for k in sorted(record['compiled']):
        if k not in record['adds']:
            misses.append(f'record: compiled files for {k}, not a crate the feature adds')
    for k, info in sorted(record['adds'].items()):
        if info.get('proc-macro'):
            continue
        name, version = k.split(' ')
        files = built.get(f'{name}-{version}')
        if files is None:
            misses.append(f'dep-info: none for {k} (not built?)')
            continue
        rec = record['compiled'].get(k, {})
        assets = {f for f in files if not is_source(f) and not f.endswith('.md')}
        for f in sorted(assets - set(rec)):
            misses.append(f'{k}: compiles {f}, not recorded')
        for f in sorted(set(rec) - files):
            misses.append(f'{k}: recorded {f}, not compiled')
        for f, v in sorted(rec.items()):
            for n in notices_of(v):
                if n not in record['notices']:
                    misses.append(f'record: {k} {f} names notice {n!r}, not defined')
    return misses


def check_notice(record, notice):
    return []  # RED
    misses = []
    used = {n for files in record['compiled'].values() for v in files.values() for n in notices_of(v)}
    for n in sorted(used):
        entry = record['notices'].get(n)
        if entry is None:
            continue
        if not entry.get('why'):
            misses.append(f'record: notice {n!r} says nothing of where it comes from')
        for m in entry['marker']:
            if m not in notice:
                misses.append(f'NOTICE: no {m!r} (notice {n!r})')
    return misses


def check_pins(record, manifest, lock, meta_on, meta_off, dep_infos, notice):
    return (check_manifest(record, manifest) + check_lock(record, lock) + check_metadata(record, meta_on, meta_off)
            + check_compiled(record, dep_infos) + check_notice(record, notice))


def pins_table(record, misses):
    lines = ['## PDF engine pinned, its notices (G7, Linux)', '']
    m = record['manifest']['hayro']
    lines.append(f"hayro `{m['version']}`, default features off, features {', '.join(m['features'])}; "
                 f"{len(record['adds'])} crates added by the feature, each at its version, checksum and features; "
                 f"features added to {len(record['changes'])} crates already in the desk.")
    lines += ['', '| crate | compiled file | notices |', '|---|---|---|']
    for k, files in sorted(record['compiled'].items()):
        for f, v in sorted(files.items()):
            lines.append(f"| {k} | {f} | {', '.join(notices_of(v))} |")
    lines.append('')
    lines += ([f'**Misses ({len(misses)}):**'] + [f'- {x}' for x in misses]) if misses else ['ok: pinned, and every notice in NOTICE']
    return '\n'.join(lines) + '\n'


def metadata(features):
    cmd = ['cargo', 'metadata', '--locked', '--offline', '--format-version', '1', '--filter-platform', 'x86_64-unknown-linux-gnu']
    if features:
        cmd += ['--features', features]
    return json.loads(subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, text=True).stdout)


def pins_main(args):
    deps = opt(args, '--deps') or os.path.join(ROOT, 'target', 'release', 'deps')
    on_f, off_f = opt(args, '--metadata-on'), opt(args, '--metadata-off')
    record = json.loads(read(RECORD))
    manifest = tomllib.loads(read(opt(args, '--manifest') or MANIFEST))
    lock = tomllib.loads(read(opt(args, '--lock') or os.path.join(ROOT, 'Cargo.lock')))
    notice = read(opt(args, '--notice') or os.path.join(ROOT, 'NOTICE'))
    meta_on = json.loads(read(on_f)) if on_f else metadata(f'{DESK}/pdf')
    meta_off = json.loads(read(off_f)) if off_f else metadata(None)
    infos = [(n, read(os.path.join(deps, n))) for n in sorted(os.listdir(deps)) if n.endswith('.d')]
    misses = check_pins(record, manifest, lock, meta_on, meta_off, infos, notice)
    report(pins_table(record, misses))
    return 1 if misses else 0


# ---- cost ----------------------------------------------------------------


def finite(x, positive=False):
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and (x > 0 if positive else x >= 0)


def check_size(e):
    return [], 0  # RED
    misses = []
    s = e.get('size') or {}
    for b in ('off', 'on'):
        one = s.get(b) or {}
        if not (isinstance(one.get('bytes'), int) and one['bytes'] > 0):
            misses.append(f'size: no byte count for the desk with the feature {b}')
        if not one.get('sections'):
            misses.append(f'size: no sections for the desk with the feature {b}')
    if misses:
        return misses, None
    delta = s['on']['bytes'] - s['off']['bytes']
    if delta > SIZE_DELTA_MAX:
        misses.append(f'size: the feature adds {delta} bytes, past {SIZE_DELTA_MAX}')
    return misses, delta


def samples(xs, n, what):
    """`n` runs of `what`, each finite and exited as expected: their times."""
    if not isinstance(xs, list) or len(xs) != n:
        return None, [f'{what}: {len(xs) if isinstance(xs, list) else "no"} runs, {n} expected']
    bad = [x for x in xs if not (isinstance(x, dict) and finite(x.get('ms')) and x.get('rc') == QUICK_EXIT)]
    if bad:
        return None, [f'{what}: {len(bad)} runs without a time or not exiting {QUICK_EXIT}, first {bad[0]}']
    return [x['ms'] for x in xs], []


def check_process(e):
    return [], 0.0  # RED
    p = e.get('process_start') or {}
    off, m1 = samples(p.get('off'), RUNS, 'process start, the feature off')
    on, m2 = samples(p.get('on'), RUNS, 'process start, the feature on')
    if m1 or m2:
        return m1 + m2, None
    delta = statistics.median(on) - statistics.median(off)
    return ([f'process start: the feature adds {delta:.2f} ms to the median, past {PROCESS_START_DELTA_MAX_MS}']
            if delta > PROCESS_START_DELTA_MAX_MS else []), delta


def starts(run, n, what):
    """A `--pdf-survival` run's `n` files, each opened, its page drawn and
    its helper's start reported: their starts."""
    if not isinstance(run, dict) or run.get('rc') != 0:
        return None, [f'{what}: the run exited {run.get("rc") if isinstance(run, dict) else None}, not 0']
    rows = run.get('rows')
    if not isinstance(rows, list) or len(rows) != n:
        return None, [f'{what}: {len(rows) if isinstance(rows, list) else "no"} files reported, {n} expected']
    misses = []
    for i, r in enumerate(rows):
        if r.get('open') != 'ok' or r.get('rendered') != 1 or r.get('render_errors') != []:
            misses.append(f'{what}: file {i} not opened and drawn: {r}')
        elif not finite(r.get('start_ms'), positive=True):
            misses.append(f'{what}: file {i} reports no start')
    if misses:
        return None, misses
    return [r['start_ms'] for r in rows], []


def check_helper(e):
    return [], (0.0, 0.0, 0.0)  # RED
    xs, misses = starts(e.get('helper_start'), 1 + RESPAWNS, 'helper start')
    if misses:
        return misses, None
    med, top = statistics.median(xs), max(xs)
    if med > HELPER_START_MEDIAN_MAX_MS:
        misses.append(f'helper start: median {med:.1f} ms, past {HELPER_START_MEDIAN_MAX_MS}')
    if top > HELPER_START_MAX_MS:
        misses.append(f'helper start: one took {top:.1f} ms, past {HELPER_START_MAX_MS}')
    return misses, (med, top, xs[0])


def check_cold(e):
    return [], (0.0, 0.0, 0.0, 0.0)  # RED
    c = e.get('cold')
    if not isinstance(c, dict):
        return ['cold: not measured'], None
    misses = []
    if c.get('dropped') != 3 * COLD:
        misses.append(f'cold: the page cache dropped {c.get("dropped")} times, {3 * COLD} expected')
    off, m1 = samples(c.get('off'), COLD, 'cold process start, the feature off')
    on, m2 = samples(c.get('on'), COLD, 'cold process start, the feature on')
    misses += m1 + m2
    runs = c.get('helper')
    hs = []
    if not isinstance(runs, list) or len(runs) != COLD:
        misses.append(f'cold helper start: {len(runs) if isinstance(runs, list) else "no"} runs, {COLD} expected')
    else:
        for i, r in enumerate(runs):
            x, m = starts(r, 1, f'cold helper start {i}')
            misses += m
            hs += x or []
    if misses:
        return misses, None
    return [], (statistics.median(off), statistics.median(on), statistics.median(hs), max(hs))


def check_cost(e):
    m1, size = check_size(e)
    m2, proc = check_process(e)
    m3, helper = check_helper(e)
    m4, cold = check_cold(e)
    return m1 + m2 + m3 + m4, {'size': size, 'process': proc, 'helper': helper, 'cold': cold}


def cost_table(e, misses, got):
    def mb(b):
        return f'{b / 2**20:.2f} MiB'
    lines = ['## PDF helper cost: size and start (G7, Linux)', '']
    r = e.get('runner') or {}
    lines.append(f"Runner: {r.get('image', '?')}, {r.get('cpus', '?')} CPUs, {r.get('cpu', '?')}, kernel {r.get('kernel', '?')}.")
    lines += ['', '| measure | the feature off | on | on − off | pass at | result |', '|---|---|---|---|---|---|']
    s = e.get('size') or {}
    if got['size'] is not None:
        lines.append(f"| binary (stripped release) | {s['off']['bytes']:,} B | {s['on']['bytes']:,} B | "
                     f"+{got['size']:,} B ({mb(got['size'])}) | ≤ {mb(SIZE_DELTA_MAX)} | "
                     f"{'ok' if got['size'] <= SIZE_DELTA_MAX else 'MISS'} |")
    if got['process'] is not None:
        p = e['process_start']
        mo = statistics.median(x['ms'] for x in p['off'])
        mn = statistics.median(x['ms'] for x in p['on'])
        lines.append(f"| process start, warm (median of {RUNS}) | {mo:.2f} ms | {mn:.2f} ms | {got['process']:+.2f} ms | "
                     f"≤ +{PROCESS_START_DELTA_MAX_MS} ms | {'ok' if got['process'] <= PROCESS_START_DELTA_MAX_MS else 'MISS'} |")
    if got['helper'] is not None:
        med, top, first = got['helper']
        ok = med <= HELPER_START_MEDIAN_MAX_MS and top <= HELPER_START_MAX_MS
        lines.append(f"| helper start, warm (first {first:.1f} ms, {RESPAWNS} respawns): median / max | — | "
                     f"{med:.1f} / {top:.1f} ms | — | ≤ {HELPER_START_MEDIAN_MAX_MS:g} / {HELPER_START_MAX_MS:g} ms | {'ok' if ok else 'MISS'} |")
    if got['cold'] is not None:
        po, pn, hm, ht = got['cold']
        lines.append(f"| process start, cold (median of {COLD}) | {po:.1f} ms | {pn:.1f} ms | {pn - po:+.1f} ms | reported | — |")
        lines.append(f"| helper start, cold (median / max of {COLD}) | — | {hm:.1f} / {ht:.1f} ms | — | reported | — |")
    if got['size'] is not None:
        so, sn = s['off']['sections'], s['on']['sections']
        rows = sorted(((n, so.get(n, 0), sn.get(n, 0)) for n in set(so) | set(sn)), key=lambda t: -abs(t[2] - t[1]))
        lines += ['', '| section | off | on | on − off |', '|---|---|---|---|']
        lines += [f'| {n} | {a:,} | {b:,} | {b - a:+,} |' for n, a, b in rows if b != a][:12]
    lines.append('')
    lines += ([f'**Misses ({len(misses)}):**'] + [f'- {x}' for x in misses]) if misses else ['ok: within every proposed threshold']
    return '\n'.join(lines) + '\n'


def sections(path):
    out = subprocess.run(['size', '-A', '-d', path], check=True, capture_output=True, text=True).stdout
    secs = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) >= 3 and parts[0].startswith('.') and parts[1].isdigit():
            secs[parts[0]] = int(parts[1])
    return secs


def quick(binary):
    t = time.perf_counter_ns()
    rc = subprocess.run([binary] + QUICK_ARGS, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL).returncode
    return {'ms': (time.perf_counter_ns() - t) / 1e6, 'rc': rc}


def survival(binary, pdf, n, fresh):
    args = [binary, '--pdf-survival'] + (['--fresh'] if fresh else []) + ['--pages', '1', '--scale', '1', '--box', '1024']
    p = subprocess.run(args + [pdf] * n, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=600)
    rows = []
    for line in p.stdout.splitlines():
        try:
            o = json.loads(line)
        except ValueError:
            continue
        if isinstance(o, dict) and 'file' in o:
            rows.append({k: o.get(k) for k in ('open', 'rendered', 'render_errors', 'start_ms', 'open_ms', 'render_ms_max', 'spawns')})
    return {'rc': p.returncode, 'rows': rows, 'stderr': p.stderr[-2000:]}


def drop_caches():
    return subprocess.run(['sudo', '-n', 'sh', '-c', 'sync && echo 3 > /proc/sys/vm/drop_caches'],
                          stdin=subprocess.DEVNULL, capture_output=True).returncode == 0


def one_page_pdf():
    """A letter page of Helvetica text (a standard font: the embedded Foxit face)."""
    content = b'BT /F1 24 Tf 72 700 Td (Packaging, measured) Tj ET'
    objs = [b'<< /Type /Catalog /Pages 2 0 R >>', b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
            b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
            b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
            b'<< /Length %d >>\nstream\n' % len(content) + content + b'\nendstream']
    out, offs = bytearray(b'%PDF-1.7\n'), []
    for i, o in enumerate(objs, 1):
        offs.append(len(out))
        out += b'%d 0 obj\n' % i + o + b'\nendobj\n'
    xref = len(out)
    out += b'xref\n0 %d\n0000000000 65535 f \n' % (len(objs) + 1) + b''.join(b'%010d 00000 n \n' % o for o in offs)
    out += b'trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n' % (len(objs) + 1, xref)
    return bytes(out)


def runner():
    cpu = next((line.split(':', 1)[1].strip() for line in read('/proc/cpuinfo').splitlines() if line.startswith('model name')), '?')
    return {'image': f"{os.environ.get('ImageOS', '?')} {os.environ.get('ImageVersion', '?')}", 'cpus': os.cpu_count(),
            'cpu': cpu, 'kernel': os.uname().release}


def measure(off, on):
    e = {'runner': runner(), 'size': {}}
    for b, path in (('off', off), ('on', on)):
        e['size'][b] = {'bytes': os.stat(path).st_size, 'sections': sections(path)}
    for _ in range(3):
        quick(off), quick(on)
    p = {'off': [], 'on': []}
    for i in range(RUNS):
        for b in (('off', 'on') if i % 2 == 0 else ('on', 'off')):
            p[b].append(quick(off if b == 'off' else on))
    e['process_start'] = p
    with tempfile.TemporaryDirectory() as d:
        pdf = os.path.join(d, 'page.pdf')
        with open(pdf, 'wb') as f:
            f.write(one_page_pdf())
        e['helper_start'] = survival(on, pdf, 1 + RESPAWNS, fresh=True)
        c = {'dropped': 0, 'off': [], 'on': [], 'helper': []}
        for _ in range(COLD):
            for b, path in (('off', off), ('on', on)):
                c['dropped'] += drop_caches()
                c[b].append(quick(path))
            c['dropped'] += drop_caches()
            c['helper'].append(survival(on, pdf, 1, fresh=False))
        e['cold'] = c
    return e


def cost_main(args):
    off, on, out = opt(args, '--off'), opt(args, '--on'), opt(args, '--out')
    if not off or not on:
        print(__doc__.split('\n\n')[1], file=sys.stderr)
        return 2
    e = measure(off, on)
    misses, got = check_cost(e)
    if out:
        with open(out, 'w') as f:
            json.dump({'thresholds': thresholds(), 'evidence': e, 'misses': misses}, f, indent=1)
    report(cost_table(e, misses, got))
    return 1 if misses else 0


def thresholds():
    return {'size_delta_max': SIZE_DELTA_MAX, 'process_start_delta_max_ms': PROCESS_START_DELTA_MAX_MS,
            'helper_start_median_max_ms': HELPER_START_MEDIAN_MAX_MS, 'helper_start_max_ms': HELPER_START_MAX_MS,
            'runs': RUNS, 'respawns': RESPAWNS, 'cold': COLD}


# ---- both ----------------------------------------------------------------


def read(path):
    with open(path) as f:
        return f.read()


def opt(args, name):
    for a in args:
        if a.startswith(name + '='):
            return a.split('=', 1)[1]
    return None


def report(text):
    print(text)
    summary = os.environ.get('GITHUB_STEP_SUMMARY')
    if summary:
        with open(summary, 'a') as f:
            f.write(text + '\n')


def main(argv):
    if len(argv) >= 1 and argv[0] == 'pins':
        return pins_main(argv[1:])
    if len(argv) >= 1 and argv[0] == 'cost':
        return cost_main(argv[1:])
    print(__doc__.split('\n\n')[1], file=sys.stderr)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
