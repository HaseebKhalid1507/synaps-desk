#!/usr/bin/env python3
"""G6 on Linux (file-viewer p3-pdf-spike.md §7, §8): the compatibility set
(`scripts/pdf_compat.py`) through the real desk, re-executed as its own PDF
helper under the shipped limits, each document against its written
expectation.

    python3 scripts/pdf-compat.py BINARY [CORPUS_DIR] [--cache=DIR] [--out=FILE.jsonl]

BINARY is a desk built with `--features pdf`. With no CORPUS_DIR the set is
written into a temporary directory first (with this Python: it needs
`scripts/pdf-compat-requirements.txt`). The documents marked `fonts: false`
run in a second desk whose fontconfig has no fonts at all
(FONTCONFIG_FILE), for §6.3's absent case; the rest see the system's.

Checked, each document: the Open's outcome; each page's size as shown; the
document's flags and each page's, exactly; what the viewer shows (its
card, or its banners and each page's line), word for word; every page
rendered; and its probes on the rasters the desk wrote (`--dump`). Prints
a table (and appends it to $GITHUB_STEP_SUMMARY); exits 1 on any miss."""
import json, os, subprocess, sys, tempfile

BOX, SCALE = 2048, 2
DOC_BITS = ['xfa', 'xfa_dynamic', 'need_appearances']
PAGE_BITS = ['cjk_japan1', 'cjk_gb1', 'cjk_cns1', 'cjk_korea1', 'cid_unresolved', 'font_failed', 'image_failed',
             'annot_not_drawn', 'annot_unresolved', 'font_substituted']
EMPTY_FONTS = '<?xml version="1.0"?>\n<!DOCTYPE fontconfig SYSTEM "fonts.dtd">\n<fontconfig></fontconfig>\n'


def names(bits, table):
    """A flags word's names; an unknown bit by its number."""
    return sorted([n for i, n in enumerate(table) if bits >> i & 1] + [f'bit{i}' for i in range(len(table), 32) if bits >> i & 1])


def read_pam(path):
    """A PAM the desk wrote (RGB_ALPHA): (w, h, pixels), or None."""
    try:
        with open(path, 'rb') as f:
            data = f.read()
        end = data.index(b'ENDHDR\n') + 7
        head = dict(l.split(b' ', 1) for l in data[:end].split(b'\n')[1:-2])
        w, h, d = int(head[b'WIDTH']), int(head[b'HEIGHT']), int(head[b'DEPTH'])
    except (OSError, ValueError, KeyError):
        return None
    return (w, h, data[end:]) if data.startswith(b'P7\n') and d == 4 and len(data) - end == w * h * 4 else None


def share(img, box, rgb):
    """The share of `box`'s pixels (fractions of the page) whose channels are
    each in `rgb`'s range; and the box's mean colour."""
    w, h, px = img
    x0, x1 = max(0, int(box[0] * w)), min(w, max(int(box[0] * w) + 1, round(box[2] * w)))
    y0, y1 = max(0, int(box[1] * h)), min(h, max(int(box[1] * h) + 1, round(box[3] * h)))
    (rl, rh), (gl, gh), (bl, bh) = rgb
    hit = n = 0
    tot = [0, 0, 0]
    for y in range(y0, y1):
        row = px[(y * w + x0) * 4:(y * w + x1) * 4]
        for i in range(0, len(row), 4):
            r, g, b = row[i], row[i + 1], row[i + 2]
            n += 1
            tot[0] += r
            tot[1] += g
            tot[2] += b
            hit += rl <= r <= rh and gl <= g <= gh and bl <= b <= bh
    return (hit / n if n else 0.0), [round(t / n) if n else None for t in tot]


def run(binary, files, dump, env):
    p = subprocess.run([binary, '--pdf-survival', '--pages', '8', '--box', str(BOX), '--scale', str(SCALE), '--fresh',
                        '--dump', dump] + files, capture_output=True, text=True, timeout=1800, env=env)
    rows = [json.loads(l) for l in p.stdout.splitlines() if l.startswith('{')]
    return p, {os.path.basename(r['file'])[:-4]: r for r in rows if 'file' in r}


def check(e, r, dump):
    """`e`'s misses against its row `r`, and its probes' readings."""
    miss, seen = [], []
    if r is None:
        return ['no report'], seen
    if r.get('open') != e['open']:
        miss.append(f"open {r.get('open')!r}, expected {e['open']!r}")
    shown = r.get('shown') or {}
    if e['open'] != 'ok':
        if shown.get('card') != e['card']:
            miss.append(f"card {shown.get('card')!r}, expected {e['card']!r}")
        return miss, seen
    if miss:
        return miss, seen
    sizes = r.get('sizes') or []
    if len(sizes) != len(e['sizes']) or any(abs(a - b) > 0.5 for s, t in zip(sizes, e['sizes']) for a, b in zip(s, t)):
        miss.append(f"sizes {sizes}, expected {e['sizes']}")
    if names(r.get('doc_flags', 0), DOC_BITS) != e['doc_flags']:
        miss.append(f"doc flags {names(r.get('doc_flags', 0), DOC_BITS)}, expected {e['doc_flags']}")
    got = [None if f is None else names(f, PAGE_BITS) for f in r.get('page_flags') or []]
    if got != e['page_flags']:
        miss.append(f"page flags {got}, expected {e['page_flags']}")
    if r.get('render_errors'):
        miss.append(f"render errors {r['render_errors']}")
    if r.get('rendered') != len(e['sizes']):
        miss.append(f"{r.get('rendered')} pages rendered of {len(e['sizes'])}")
    for k, (rs, s) in enumerate(zip(r.get('rasters') or [], e['sizes'])):
        # The raster is the page as shown: its sides in the page's ratio.
        if rs is None or abs(rs[0] / rs[1] - s[0] / s[1]) > 0.02 * s[0] / s[1]:
            miss.append(f'page {k}: raster {rs} for a {s[0]} x {s[1]} page')
    if shown.get('card') is not None:
        miss.append(f"card {shown['card']!r}, expected none")
    if shown.get('banners') != e['banners']:
        miss.append(f"banners {shown.get('banners')}, expected {e['banners']}")
    if shown.get('pages') != e['lines']:
        miss.append(f"page lines {shown.get('pages')}, expected {e['lines']}")
    imgs = {}
    for p in e['probes']:
        path = os.path.join(dump, f"{e['name']}.p{p['page']}.pam")
        if p['page'] not in imgs:
            imgs[p['page']] = read_pam(path)
            if imgs[p['page']] is None:
                miss.append(f"page {p['page']}: no raster written, or not a PAM ({path})")
        if imgs[p['page']] is None:
            continue
        s, mean = share(imgs[p['page']], p['box'], p['rgb'])
        seen.append({'what': p['what'], 'share': round(s, 4), 'mean': mean})
        if 'min' in p and s < p['min']:
            miss.append(f"{p['what']}: {s:.4f} of its box in colour (mean {mean}), at least {p['min']} expected")
        if 'max' in p and s > p['max']:
            miss.append(f"{p['what']}: {s:.4f} of its box in colour (mean {mean}), at most {p['max']} expected")
    return miss, seen


def main():
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    opt = dict(a[2:].split('=', 1) for a in sys.argv[1:] if a.startswith('--') and '=' in a)
    if not args:
        sys.exit(__doc__)
    binary = os.path.abspath(args[0])
    work = tempfile.TemporaryDirectory(prefix='pdf-compat-')
    corpus = args[1] if len(args) > 1 else os.path.join(work.name, 'set')
    if len(args) == 1:
        gen = [sys.executable, os.path.join(os.path.dirname(os.path.abspath(__file__)), 'pdf_compat.py'), corpus]
        subprocess.run(gen + ([f"--cache={opt['cache']}"] if 'cache' in opt else []), check=True)
    expect = json.load(open(os.path.join(corpus, 'expect.json')))
    fails, rows, out = [], {}, []
    conf = os.path.join(work.name, 'no-fonts.conf')
    with open(conf, 'w') as f:
        f.write(EMPTY_FONTS)
    for fonts in (True, False):
        docs = [e for e in expect if e['fonts'] == fonts]
        if not docs:
            continue
        dump = os.path.join(work.name, 'dump-fonts' if fonts else 'dump-none')
        os.makedirs(dump)
        env = dict(os.environ)
        if not fonts:
            env['FONTCONFIG_FILE'] = conf
        p, got = run(binary, [os.path.join(corpus, e['name'] + '.pdf') for e in docs], dump, env)
        if p.returncode != 0:
            fails.append(f"the desk exited {p.returncode} ({'system fonts' if fonts else 'no fonts'}): {p.stderr[-2000:]}")
        for e in docs:
            miss, seen = check(e, got.get(e['name']), dump)
            rows[e['name']] = (miss, seen)
            fails += [f"{e['name']}: {m}" for m in miss]
            out.append({'name': e['name'], 'row': got.get(e['name']), 'probes': seen, 'misses': miss})
    if 'out' in opt:
        with open(opt['out'], 'w') as f:
            f.write(''.join(json.dumps(o, ensure_ascii=False) + '\n' for o in out))
    table = ['| document | §7 row | outcome | flags | probes | result |', '|---|---|---|---|---|---|']
    for e in expect:
        miss, seen = rows.get(e['name'], (['not run'], []))
        flags = ', '.join(e.get('doc_flags', []) + sorted({f for fl in e.get('page_flags', []) for f in fl})) or '—'
        table.append(f"| {e['name']} | {e['row']} | {e['open']} | {flags} | {len(seen)} | {'ok' if not miss else 'MISS'} |")
    text = '## PDF compatibility set (G6, Linux)\n\n' + '\n'.join(table) + '\n'
    if fails:
        text += '\n**Misses:**\n' + ''.join(f'- {f}\n' for f in fails)
    print(text)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as f:
            f.write(text)
    sys.exit(1 if fails else 0)


if __name__ == '__main__':
    main()
