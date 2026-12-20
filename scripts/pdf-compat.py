#!/usr/bin/env python3
"""G6 on Linux (file-viewer p3-pdf-spike.md §7, §8): the compatibility set
(`scripts/pdf_compat.py`) through the real desk, re-executed as its own PDF
helper under the shipped limits, each document against its written
expectation.

    python3 scripts/pdf-compat.py BINARY [CORPUS_DIR] [--cache=DIR] [--out=FILE.jsonl] [--keep=DIR]

BINARY is a desk built with `--features pdf`. With no CORPUS_DIR the set is
written into a temporary directory first (with this Python: it needs
`scripts/pdf-compat-requirements.txt`). The documents marked `fonts: false`
run in a second desk whose fontconfig has no fonts at all
(FONTCONFIG_FILE), for §6.3's absent case; the rest see the system's.
`--keep` writes every page's raster there as a PNG.

It fails closed. The set must be exactly the pinned inventory below (every
document, its page count). Each document must have exactly one report, and
no report may be unexpected. Checked, each document: the Open's outcome;
each page's size as shown, complete and finite; the document's flags and
each page's, exactly; what the viewer shows (its card, or its banners and
each page's line), word for word; every page rendered, its raster the size
the box and scale give that page, and a valid PAM of that size written for
it (and no other PAM); and its probes on those rasters. Then the negative
controls: each listed group of a document's probes must miss on the wrong
render named. Prints a table (and appends it to $GITHUB_STEP_SUMMARY); exits
1 on any miss. Its own tests: `scripts/pdf_compat_test.py`."""
import json, math, os, struct, subprocess, sys, tempfile, zlib

BOX, SCALE, PAGES = 2048, 2, 8
DOC_BITS = ['xfa', 'xfa_dynamic', 'need_appearances']
PAGE_BITS = ['cjk_japan1', 'cjk_gb1', 'cjk_cns1', 'cjk_korea1', 'cid_unresolved', 'font_failed', 'image_failed',
             'annot_not_drawn', 'annot_unresolved', 'font_substituted']
EMPTY_FONTS = '<?xml version="1.0"?>\n<!DOCTYPE fontconfig SYSTEM "fonts.dtd">\n<fontconfig></fontconfig>\n'

# Every document of the set and its page count (0: refused at Open).
INVENTORY = {
    'form-filled-ap': 1, 'form-filled-noap': 1, 'form-incremental': 1, 'annots-markup-ap': 1, 'annots-markup-noap': 1,
    'tr-blend-modes': 1, 'ctl-blend-normal': 1, 'ctl-blend-shifted': 1, 'tr-groups': 1, 'ctl-softmask-step': 1,
    'tr-colourspaces': 1, 'tr-shadings': 1, 'chart-colour-key': 2, 'ctl-chart-shifted': 2, 'xfa-dynamic': 1,
    'geo-rotate-90': 1, 'geo-rotate-180': 1, 'geo-rotate-270': 1, 'geo-rotate-neg90': 1, 'geo-rotate-inherited': 1,
    'geo-cropbox': 1, 'geo-cropbox-rotate': 1, 'geo-mediabox-offset': 1, 'geo-userunit': 1, 'geo-mixed-sizes': 5,
    'cjk-nonembedded': 1, 'cjk-nonembedded-nofonts': 1, 'cid-identity': 1, 'form-xfa-imm1344': 1,
    'enc-rc4-40-owner': 2, 'enc-rc4-128-owner': 2, 'enc-aes-128-owner': 2, 'enc-aes-256-owner': 2,
    'enc-rc4-128-user': 0, 'enc-aes-256-user': 0, 'form-w4-filled-ap': 5, 'form-w4-filled-noap': 5,
}


def names(bits, table):
    """A flags word's names; an unknown bit by its number."""
    return sorted([n for i, n in enumerate(table) if bits >> i & 1] + [f'bit{i}' for i in range(len(table), 32) if bits >> i & 1])


def is_count(v):
    return type(v) is int and v >= 0


def is_side(v):
    return type(v) in (int, float) and math.isfinite(v) and v > 0


def raster_for(w, h):
    """The raster the desk draws a `w` x `h` page into (pdf_helper.rs `fit`;
    hayro truncates): the scale asked for, or less to fit the box."""
    s = min(SCALE, BOX / w, BOX / h)
    return math.floor(w * s), math.floor(h * s)


def read_pam(path):
    """A PAM the desk wrote (RGB_ALPHA, 8 bits): (w, h, pixels), or None."""
    try:
        with open(path, 'rb') as f:
            data = f.read()
        end = data.index(b'ENDHDR\n') + 7
        lines = data[:end].split(b'\n')
        head = dict(l.split(b' ', 1) for l in lines[1:-2])
        w, h = int(head[b'WIDTH']), int(head[b'HEIGHT'])
        ok = (lines[0] == b'P7' and head[b'DEPTH'] == b'4' and head[b'MAXVAL'] == b'255' and head[b'TUPLTYPE'] == b'RGB_ALPHA'
              and w > 0 and h > 0 and len(data) - end == w * h * 4)
    except (OSError, ValueError, KeyError):
        return None
    return (w, h, data[end:]) if ok else None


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


def read_probe(p, img):
    """A probe on a raster: its reading, its margin (how far its share is
    inside its threshold, negative when it misses), for a colour that must be
    there how far the box's mean is inside the colour's range (levels), and
    its miss, if any."""
    s, mean = share(img, p['box'], p['rgb'])
    margins = ([s - p['min']] if 'min' in p else []) + ([p['max'] - s] if 'max' in p else [])
    margin = min(margins) if margins else None
    seen = {'what': p['what'], 'share': round(s, 4), 'mean': mean, 'margin': None if margin is None else round(margin, 4)}
    if 'min' in p and None not in mean:
        seen['colour_margin'] = min(min(m - lo, hi - m) for m, (lo, hi) in zip(mean, p['rgb']))
    miss = None
    if 'min' in p and s < p['min']:
        miss = f"{p['what']}: {s:.4f} of its box in colour (mean {mean}), at least {p['min']} expected"
    elif 'max' in p and s > p['max']:
        miss = f"{p['what']}: {s:.4f} of its box in colour (mean {mean}), at most {p['max']} expected"
    elif margin is None:
        miss = f"{p['what']}: a probe with no threshold"
    return seen, miss


def pam_path(dump, name, page):
    return os.path.join(dump, f'{name}.p{page}.pam')


def inventory_misses(docs):
    """The set against the pinned inventory."""
    miss = []
    got = [e.get('name') for e in docs]
    if len(set(got)) != len(got):
        miss.append(f'duplicate documents: {sorted({n for n in got if got.count(n) > 1})}')
    for n in sorted(set(INVENTORY) - set(got)):
        miss.append(f'{n}: in the inventory, not in the set')
    for n in sorted(set(got) - set(INVENTORY), key=str):
        miss.append(f'{n}: in the set, not in the inventory')
    for e in docs:
        n = e.get('name')
        if n not in INVENTORY:
            continue
        pages = len(e.get('sizes') or []) if e.get('open') == 'ok' else 0
        if pages != INVENTORY[n] or (e.get('open') == 'ok') != (INVENTORY[n] > 0) or pages > PAGES:
            miss.append(f'{n}: {pages} pages expected ({e.get("open")}), the inventory says {INVENTORY[n]}')
    return miss


def check(e, r, dump, imgs=None):
    """`e`'s misses against its one report `r`, its probes' readings; each
    page's raster read into `imgs` (keyed by page)."""
    miss, seen = [], []
    imgs = {} if imgs is None else imgs
    if not isinstance(r, dict):
        return ['no report'], seen
    if r.get('open') != e['open']:
        return [f"open {r.get('open')!r}, expected {e['open']!r}"], seen
    shown = r.get('shown') if isinstance(r.get('shown'), dict) else {}
    if e['open'] != 'ok':
        if shown.get('card') != e['card'] or set(shown) != {'card'}:
            miss.append(f"shown {shown}, expected the card {e['card']!r} alone")
        for k in ('sizes', 'rasters', 'page_flags', 'rendered'):
            if k in r:
                miss.append(f'{k} reported for a document that did not open')
        return miss, seen
    n = len(e['sizes'])
    if r.get('pages') != n:
        miss.append(f"{r.get('pages')!r} pages, expected {n}")
    sizes = r.get('sizes')
    good = isinstance(sizes, list) and len(sizes) == n and all(isinstance(s, list) and len(s) == 2 and all(map(is_side, s)) for s in sizes)
    if not good or any(abs(a - b) > 0.5 for s, t in zip(sizes, e['sizes']) for a, b in zip(s, t)):
        miss.append(f"sizes {sizes!r}, expected {e['sizes']}")
        good = False
    if not is_count(r.get('doc_flags')):
        miss.append(f"doc flags {r.get('doc_flags')!r}, not a flags word")
    elif names(r['doc_flags'], DOC_BITS) != e['doc_flags']:
        miss.append(f"doc flags {names(r['doc_flags'], DOC_BITS)}, expected {e['doc_flags']}")
    pf = r.get('page_flags')
    if not (isinstance(pf, list) and len(pf) == n and all(map(is_count, pf))):
        miss.append(f'page flags {pf!r}: not one flags word for each of {n} pages')
    elif [names(f, PAGE_BITS) for f in pf] != e['page_flags']:
        miss.append(f"page flags {[names(f, PAGE_BITS) for f in pf]}, expected {e['page_flags']}")
    if r.get('render_errors') != []:
        miss.append(f"render errors {r.get('render_errors')!r}")
    if r.get('rendered') != n:
        miss.append(f"{r.get('rendered')!r} pages rendered of {n}")
    rasters = r.get('rasters')
    if not (isinstance(rasters, list) and len(rasters) == n):
        miss.append(f'rasters {rasters!r}: not one for each of {n} pages')
        rasters = [None] * n
    for k in range(n):
        rs = rasters[k]
        if not (isinstance(rs, list) and len(rs) == 2 and all(type(v) is int and 0 < v <= BOX for v in rs)):
            miss.append(f'page {k}: raster {rs!r}')
            continue
        if good:
            want = raster_for(*sizes[k])
            if any(abs(a - b) > 1 for a, b in zip(rs, want)):
                miss.append(f'page {k}: raster {rs}, the box and scale give {list(want)} for {sizes[k]}')
        img = read_pam(pam_path(dump, e['name'], k))
        if img is None:
            miss.append(f"page {k}: no PAM written, or not a valid one ({pam_path(dump, e['name'], k)})")
        elif [img[0], img[1]] != rs:
            miss.append(f'page {k}: its PAM is {img[0]} x {img[1]}, its raster {rs}')
        else:
            imgs[k] = img
    if shown.get('card') is not None:
        miss.append(f"card {shown['card']!r}, expected none")
    if shown.get('banners') != e['banners']:
        miss.append(f"banners {shown.get('banners')}, expected {e['banners']}")
    if shown.get('pages') != e['lines']:
        miss.append(f"page lines {shown.get('pages')}, expected {e['lines']}")
    for p in e['probes']:
        if not 0 <= p['page'] < n:
            miss.append(f"{p['what']}: page {p['page']} of {n}")
        elif p['page'] in imgs:
            s, m = read_probe(p, imgs[p['page']])
            seen.append(s)
            if m:
                miss.append(m)
        else:
            miss.append(f"{p['what']}: no raster for page {p['page']}")
    return miss, seen


def check_control(c, docs, imgs):
    """A control's misses: each group of `probes_of`'s probes must miss on
    `on`'s rasters. Its readings with them."""
    e, on = docs.get(c['probes_of']), docs.get(c['on'])
    if e is None or on is None or not c.get('groups'):
        return [f"{c['what']}: an unknown document or no groups"], []
    miss, seen = [], []
    for g in c['groups']:
        got = []
        for i in g:
            p = e['probes'][i]
            img = imgs.get((c['on'], p['page']))
            if img is None:
                miss.append(f"{c['what']}: no raster of {c['on']} page {p['page']}")
                break
            s, m = read_probe(p, img)
            seen.append(s)
            got.append(m)
        else:
            if not any(got):
                miss.append(f"{c['what']}: on {c['on']}, {[e['probes'][i]['what'] for i in g]} all passed: they don't tell it apart")
    return miss, seen


def check_all(docs, controls, rows, dumps):
    """The whole run: the inventory, one report for each document and none
    other, each document, every PAM accounted for, then the controls.
    `rows`: every report line; `dumps`: each document's dump directory.
    Returns (misses, results by name, control results)."""
    fails = inventory_misses(docs) if docs else ['no documents: the set is empty']
    by = {}
    for r in rows:
        name = os.path.basename(str(r.get('file', '')))
        by.setdefault(name[:-4] if name.endswith('.pdf') else name, []).append(r)
    known = {e['name'] for e in docs}
    for n in sorted(set(by) - known):
        fails.append(f'{n}: a report for no expected document')
    results, imgs = {}, {}
    for e in docs:
        got = by.get(e['name'], [])
        pages = {}
        if len(got) != 1:
            miss, seen = [f'{len(got)} reports, expected one'], []
        else:
            miss, seen = check(e, got[0], dumps[e['name']], pages)
        imgs.update({(e['name'], k): v for k, v in pages.items()})
        results[e['name']] = (miss, seen)
        fails += [f"{e['name']}: {m}" for m in miss]
    want = {}
    for e in docs:
        want.setdefault(dumps[e['name']], set()).update(
            f"{e['name']}.p{k}.pam" for k in range(len(e.get('sizes') or [])) if e['open'] == 'ok')
    for d, names_ in want.items():
        extra = sorted(set(f for f in os.listdir(d) if f.endswith('.pam')) - names_) if os.path.isdir(d) else []
        fails += [f'{f}: a PAM no page accounts for' for f in extra]
    docs_by = {e['name']: e for e in docs}
    cres = []
    for c in controls:
        miss, seen = check_control(c, docs_by, imgs)
        cres.append((c, miss, seen))
        fails += [f'control: {m}' for m in miss]
    return fails, results, cres, imgs


def png(img):
    """A raster as a PNG (RGB), with the standard library."""
    w, h, px = img
    rgb = bytearray(w * h * 3)
    rgb[0::3], rgb[1::3], rgb[2::3] = px[0::4], px[1::4], px[2::4]
    raw = b''.join(b'\0' + bytes(rgb[y * w * 3:(y + 1) * w * 3]) for y in range(h))

    def chunk(t, d):
        return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d))
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)) +
            chunk(b'IDAT', zlib.compress(raw, 6)) + chunk(b'IEND', b''))


def run(binary, files, dump, env):
    p = subprocess.run([binary, '--pdf-survival', '--pages', str(PAGES), '--box', str(BOX), '--scale', str(SCALE), '--fresh',
                        '--dump', dump] + files, capture_output=True, text=True, timeout=1800, env=env)
    lines = []
    for l in p.stdout.splitlines():
        try:
            lines.append(json.loads(l))
        except ValueError:
            pass
    return p, lines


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
    with open(os.path.join(corpus, 'expect.json')) as f:
        spec = json.load(f)
    docs, controls = spec.get('documents', []), spec.get('controls', [])
    fails, rows, dumps = [], [], {}
    conf = os.path.join(work.name, 'no-fonts.conf')
    with open(conf, 'w') as f:
        f.write(EMPTY_FONTS)
    for fonts in (True, False):
        some = [e for e in docs if e['fonts'] == fonts]
        if not some:
            continue
        dump = os.path.join(work.name, 'dump-fonts' if fonts else 'dump-none')
        os.makedirs(dump)
        dumps.update({e['name']: dump for e in some})
        env = dict(os.environ)
        if not fonts:
            env['FONTCONFIG_FILE'] = conf
        p, lines = run(binary, [os.path.join(corpus, e['name'] + '.pdf') for e in some], dump, env)
        if p.returncode != 0:
            fails.append(f"the desk exited {p.returncode} ({'system fonts' if fonts else 'no fonts'}): {p.stderr[-2000:]}")
        if not any('parent' in l for l in lines):
            fails.append(f"no parent line ({'system fonts' if fonts else 'no fonts'}): the parent did not survive")
        rows += [l for l in lines if 'file' in l]
    more, results, cres, imgs = check_all(docs, controls, rows, dumps)
    fails += more
    if 'keep' in opt:
        os.makedirs(opt['keep'], exist_ok=True)
        for (name, k), img in sorted(imgs.items()):
            with open(os.path.join(opt['keep'], f'{name}.p{k}.png'), 'wb') as f:
                f.write(png(img))
    if 'out' in opt:
        by = {}
        for r in rows:
            by.setdefault(os.path.basename(r['file'])[:-4], []).append(r)
        with open(opt['out'], 'w') as f:
            for e in docs:
                miss, seen = results[e['name']]
                f.write(json.dumps({'name': e['name'], 'rows': by.get(e['name'], []), 'probes': seen, 'misses': miss}, ensure_ascii=False) + '\n')
            for c, miss, seen in cres:
                f.write(json.dumps({'control': c['what'], 'probes_of': c['probes_of'], 'on': c['on'], 'readings': seen, 'misses': miss},
                                   ensure_ascii=False) + '\n')
    table = ['| document | §7 row | outcome | flags | pages | probes | least margin | result |', '|---|---|---|---|---|---|---|---|']
    for e in docs:
        miss, seen = results[e['name']]
        flags = ', '.join(e.get('doc_flags', []) + sorted({f for fl in e.get('page_flags', []) for f in fl})) or '—'
        ms = [s['margin'] for s in seen if s['margin'] is not None]
        table.append(f"| {e['name']} | {e['row']} | {e['open']} | {flags} | {len(e.get('sizes') or [])} | {len(seen)} | "
                     f"{min(ms) if ms else '—'} | {'ok' if not miss else 'MISS'} |")
    ctable = ['| control | probes of | on | groups | result |', '|---|---|---|---|---|']
    for c, miss, _ in cres:
        ctable.append(f"| {c['what']} | {c['probes_of']} | {c['on']} | {len(c['groups'])} | {'told apart' if not miss else 'MISS'} |")
    text = (f'## PDF compatibility set (G6, Linux)\n\n{len(docs)} documents (inventory {len(INVENTORY)}), '
            f'{sum(len(e.get("sizes") or []) for e in docs)} pages, {len(controls)} negative controls.\n\n' + '\n'.join(table) +
            '\n\n' + '\n'.join(ctable) + '\n')
    if fails:
        text += '\n**Misses:**\n' + ''.join(f'- {f}\n' for f in fails)
    print(text)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as f:
            f.write(text)
    sys.exit(1 if fails else 0)


if __name__ == '__main__':
    main()
