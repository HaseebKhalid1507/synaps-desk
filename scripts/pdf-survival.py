#!/usr/bin/env python3
"""G1 on Linux (file-viewer p3-pdf-spike.md §8): the survival corpus
(`scripts/pdf_corpus.py`: 59 hostile files and a few ordinary ones) through
the real desk, re-executed as its own PDF helper, under the shipped limits.

    python3 scripts/pdf-survival.py BINARY [CORPUS_DIR] [--out FILE.jsonl]

BINARY is a desk built with `--features pdf`. With no CORPUS_DIR the corpus
is generated into a temporary directory. Checks: the parent survives every
file and reports on each; ordinary documents render; no window is left
stranded, paused, disabled or out of budget; every helper failure has its
exit attributed. Prints a table (and appends it to $GITHUB_STEP_SUMMARY).

The corpus runs with the system's fonts, so the parent passes whatever CJK
faces it finds (§6.2). Its non-embedded Japanese document must then say
either that no Japanese face was found (`cjk_japan1`) or that a substitute
drew it (`font_substituted`), never neither nor both. Then it runs once more
alone, in a desk whose fontconfig has no fonts (FONTCONFIG_FILE), where no
face is passed: there it must render and warn `cjk_japan1`."""
import json, os, subprocess, sys, tempfile

PAGES = 4
BAD = ('stranded', 'paused', 'no_budget', 'disabled', 'helper:spawn', 'helper:rejected', 'raster_size')
CJK = 'ok-cjk-not-embedded'
P_CJK_JAPAN1, P_FONT_SUBSTITUTED = 1 << 0, 1 << 9
EMPTY_FONTS = '<?xml version="1.0"?>\n<!DOCTYPE fontconfig SYSTEM "fonts.dtd">\n<fontconfig></fontconfig>\n'


def cjk_misses(r, faces):
    """The Japanese document's misses: `faces` False, run with no fonts (it
    must warn); None, with the system's (it must warn or substitute)."""
    if r is None:
        return ['no report']
    if r.get('open') != 'ok' or r.get('rendered') != 1 or r.get('render_errors'):
        return [f'did not render: {r}']
    f = r.get('pixel_flags')
    if type(f) is not int:
        return [f'pixel flags {f!r}']
    warned, substituted = bool(f & P_CJK_JAPAN1), bool(f & P_FONT_SUBSTITUTED)
    if faces is False:
        return [] if warned and not substituted else [f'no fonts: cjk_japan1 {warned}, font_substituted {substituted}; the warning alone expected']
    return [] if warned != substituted else [f'system fonts: cjk_japan1 {warned}, font_substituted {substituted}; exactly one expected']


def run_alone(binary, path):
    """`path` alone in a desk with no fonts: its report, or None."""
    with tempfile.TemporaryDirectory(prefix='pdf-survival-nofonts-') as d:
        conf = os.path.join(d, 'no-fonts.conf')
        with open(conf, 'w') as f:
            f.write(EMPTY_FONTS)
        p = subprocess.run([binary, '--pdf-survival', '--pages', str(PAGES), '--box', '1024', '--scale', '2', '--fresh', path],
                           capture_output=True, text=True, timeout=600, env=dict(os.environ, FONTCONFIG_FILE=conf))
    rows = [json.loads(l) for l in p.stdout.splitlines() if l.startswith('{')]
    return next((r for r in rows if 'file' in r), None), p.returncode


def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--out')]
    out = next((a.split('=', 1)[1] for a in sys.argv[1:] if a.startswith('--out=')), None)
    if not args:
        sys.exit(__doc__)
    binary = os.path.abspath(args[0])
    tmp = None
    if len(args) > 1:
        corpus = args[1]
    else:
        tmp = tempfile.TemporaryDirectory(prefix='pdf-survival-')
        corpus = tmp.name
        subprocess.run([sys.executable, os.path.join(os.path.dirname(__file__), 'pdf_corpus.py'), corpus], check=True)
    index = [l.rstrip('\n').split('\t') for l in open(os.path.join(corpus, 'index.tsv'))]
    files = [os.path.join(corpus, r[0] + '.pdf') for r in index]
    p = subprocess.run([binary, '--pdf-survival', '--pages', str(PAGES), '--box', '1024', '--scale', '2', '--fresh'] + files,
                       capture_output=True, text=True, timeout=3600)
    if out:
        open(out, 'w').write(p.stdout)
    lines = [json.loads(l) for l in p.stdout.splitlines() if l.startswith('{')]
    rows = {os.path.basename(r['file'])[:-4]: r for r in lines if 'file' in r}
    parent = next((r['parent'] for r in lines if 'parent' in r), None)
    fails = []
    if p.returncode != 0:
        fails.append(f'the desk exited {p.returncode}: {p.stderr[-2000:]}')
    if parent is None:
        fails.append('no parent line: the parent did not survive')
    table = ['| file | class | open | pages rendered | failures | attributed to | open ms | slowest page ms | helper VmPeak MiB |',
             '|---|---|---|---|---|---|---|---|---|']
    tally = {}
    for name, cls, what, _ in index:
        r = rows.get(name)
        if r is None:
            fails.append(f'{name}: no report')
            continue
        errs = [e for _, e in r.get('render_errors', [])]
        outcomes = [r.get('open', '?')] + errs
        for o in outcomes:
            if any(o.startswith(b) for b in BAD):
                fails.append(f'{name}: {o}')
        helper = [o for o in outcomes if o.startswith('helper:')]
        if helper and 'exit' not in r:
            fails.append(f'{name}: a helper failure with no exit seen')
        if cls == 'ordinary':
            want = min(PAGES, r.get('pages', 0))
            if r.get('open') != 'ok' or r.get('rendered') != want or errs:
                fails.append(f'{name}: an ordinary document did not render: {r}')
        if name == CJK:
            fails += [f'{name}: {m}' for m in cjk_misses(r, None)]
        if any(o.endswith(':allocator') for o in helper):
            who = 'allocator'
        elif any('deadline' in o for o in helper):
            who = 'deadline'
        elif helper:
            who = {'signal 6': 'abort (RLIMIT_AS: allocation failed, no allocator marker)', 'signal 11': 'SIGSEGV (stack)',
                   'signal 9': 'killed', 'signal 24': 'RLIMIT_CPU'}.get(r.get('exit'), r.get('exit', '?'))
        else:
            who = ''
        tally[(cls, who or 'none')] = tally.get((cls, who or 'none'), 0) + 1
        vm = (r.get('helper') or {}).get('vm_peak_kb')
        table.append(f"| {name} | {cls} | {r.get('open')} | {r.get('rendered', '')} | {', '.join(sorted(set(errs)))} | {who} | "
                     f"{r.get('open_ms', '')} | {r.get('render_ms_max', '')} | {round(vm / 1024, 1) if vm else ''} |")
    cjk = []
    if any(n == CJK for n, *_ in index):
        alone, code = run_alone(binary, os.path.join(corpus, CJK + '.pdf'))
        if code != 0:
            fails.append(f'{CJK} with no fonts: the desk exited {code}')
        fails += [f'{CJK} with no fonts: {m}' for m in cjk_misses(alone, False)]
        say = lambda r: 'none' if r is None else ', '.join(n for b, n in ((P_CJK_JAPAN1, 'cjk_japan1'), (P_FONT_SUBSTITUTED, 'font_substituted'))
                                                            if (r.get('pixel_flags') or 0) & b) or 'neither'
        cjk = [f"{CJK}: with the system's fonts {say(rows.get(CJK))}; alone with no fonts {say(alone)}.", '']
    else:
        fails.append(f'{CJK}: not in the corpus')
    summary = ['### PDF survival (G1, Linux, the re-executed desk)', '',
               f"{len(rows)} of {len(index)} files reported; parent peak RSS "
               f"{round(parent['vm_hwm_kb'] / 1024, 1) if parent else '?'} MiB, {parent['threads'] if parent else '?'} threads at the end.", '',
               '| class | attributed to | files |', '|---|---|---|']
    summary += [f'| {c} | {w} | {n} |' for (c, w), n in sorted(tally.items())]
    text = '\n'.join(summary + [''] + cjk + table) + '\n'
    print(text)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        open(os.environ['GITHUB_STEP_SUMMARY'], 'a').write(text)
    if fails:
        print('FAILED:\n' + '\n'.join(fails))
        sys.exit(1)
    print('ok: every file reported, the parent survived')


if __name__ == '__main__':
    main()
