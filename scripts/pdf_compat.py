#!/usr/bin/env python3
"""G6's compatibility set (file-viewer p3-pdf-spike.md §7, with §6.3's CJK
row): every document with its written expectation, which
`scripts/pdf-compat.py` checks against the real desk.

    python3 scripts/pdf_compat.py OUT_DIR [--cache DIR]

Writes OUT_DIR/*.pdf and OUT_DIR/expect.json. The hand-made documents are
written here, deterministically, with the standard library. The six
encrypted documents and the filled W-4s need pypdf and pycryptodome
(`scripts/pdf-compat-requirements.txt`, hash-pinned). Two real files are
fetched once into the cache (default OUT_DIR/../pdf-compat-cache) and
checked against their pinned sha256: the IRS W-4 (2026 revision) and
pdf.js's filled IMM 1344 (static XFA). Nothing binary is in the tree.

Each expectation: the Open's outcome (`ok` or the error the desk names);
each page's size in points as shown (crop and rotation applied); the
document's flags and each page's, by name, exactly; what the viewer shows
(its card, or its banners and each page's line); and probes on the real
rasters. A probe is a box in fractions of the shown page (left, top,
right, bottom) and a colour (a range per channel): at least `min`, or at
most `max`, of the box's pixels are in it.

Negative controls (`controls` in expect.json): a document's probes read on
another document's rasters, a wrong render of the same feature (all blend
modes Normal, or each drawn as the next; the bars one unit taller in the
next series' colour; a soft mask that steps instead of fading; the
appearance-less twin; the opposite rotation): each listed group of probes
must miss there. Some controls are documents of their own (`ctl-*`), made
only to be the wrong render.

Calibration. Colours are analytic where the page allows: the blend modes
by ISO 32000-2 11.3.5's formulas, the soft mask's fade as its linear
luminosity, the charts' and fills' colours as drawn. Shares were set on
poppler 26.07's rasters (supporting evidence only: §7 records where it and
hayro disagree) and then held against hayro's release rasters: CI run
50567578787 (b30d9c7e) passed all 33 documents, its readings in that run's
pdf-compat.jsonl. Each run records every probe's reading and margins (share,
and for a colour the mean's distance inside its range) in its --out lines,
and can keep the rasters (`--keep`; CI uploads them). The documents p3-pdf-spike.md §7 calls
known limitations (knockout and non-isolated groups, overprint, UserUnit)
render with no flag; their wrong pixels aren't probed."""
import hashlib, io, json, math, os, struct, sys, urllib.request, zlib

args = [a for a in sys.argv[1:] if not a.startswith('--cache=')]
if not args:
    sys.exit(__doc__)
OUT = args[0]
CACHE = next((a.split('=', 1)[1] for a in sys.argv[1:] if a.startswith('--cache=')),
             os.path.join(os.path.dirname(os.path.abspath(OUT)), 'pdf-compat-cache'))
os.makedirs(OUT, exist_ok=True)
EXPECT, CONTROLS = [], []
# A fetched file is at most this big (both are under 3 MiB).
FETCH_MAX = 8 << 20

FETCH = {
    'fw4-2026.pdf': ('https://www.irs.gov/pub/irs-prior/fw4--2026.pdf',
                     '92444d8856ce55d9e25dca8b6d1420634fc68b11e1ab1f760916ea29ddd312b2'),
    'xfa_filled_imm1344e.pdf': ('https://raw.githubusercontent.com/mozilla/pdf.js/429ffdcd2f3340d38426219dbcb84636db583745/'
                                'test/pdfs/xfa_filled_imm1344e.pdf',
                                '8313c52ea97b49908137fd744e85fc37584b502210fcc0a73d6c272cca9d7889'),
}

# What the viewer says (pdf_draw.rs: card_words, note_words), word for word.
PASSWORD = "This PDF is password-protected"
BANNER = {'xfa': "This is an XFA form: the desk shows the PDF's own pages, which may be a placeholder",
          'need_appearances': "This form asks viewers to draw its values: the desk draws only the ones it saved"}
# A page's flags, in their bits' order (pdf_proto.rs P_*), and their words.
PAGE_WORDS = [
    ('cjk_japan1', "Some Japanese text can't be shown: no Japanese font found"),
    ('cjk_gb1', "Some Simplified Chinese text can't be shown: no Simplified Chinese font found"),
    ('cjk_cns1', "Some Traditional Chinese text can't be shown: no Traditional Chinese font found"),
    ('cjk_korea1', "Some Korean text can't be shown: no Korean font found"),
    ('cid_unresolved', "Some text can't be shown: its font isn't in the PDF and its characters can't be matched"),
    ('font_failed', "Some text may be missing: a font in the PDF couldn't be read"),
    ('image_failed', "Some images may be missing: an image in the PDF couldn't be read"),
    ('annot_not_drawn', "This form has filled-in values or notes the viewer can't draw"),
    ('annot_unresolved', "A note's look couldn't be chosen: it may be drawn as another state"),
    ('font_substituted', "Some text uses a substitute font: characters may be missing or look different"),
]
# A page's line also says the document-wide ones (the font flags, bits 0-5)
# any page of it said (pdf_window.rs DOC_WIDE).
DOC_WIDE = {n for n, _ in PAGE_WORDS[:6]}


def lines_for(page_flags):
    wide = {f for fl in page_flags for f in fl if f in DOC_WIDE}
    out = []
    for fl in page_flags:
        on = set(fl) | wide
        words = [w for n, w in PAGE_WORDS if n in on]
        out.append(' · '.join(words) if words else None)
    return out


def expect(name, row, data, sizes=None, doc_flags=(), page_flags=None, probes=(), open_='ok', fonts=True, control=False):
    """One document and what the desk must do with it (`control`: made only
    to be a wrong render for the negative controls)."""
    assert name not in {e['name'] for e in EXPECT}, name
    with open(os.path.join(OUT, name + '.pdf'), 'wb') as f:
        f.write(data)
    e = {'name': name, 'row': row, 'fonts': fonts, 'open': open_, 'control': control}
    if open_ == 'ok':
        page_flags = page_flags or [[] for _ in sizes]
        assert len(page_flags) == len(sizes), name
        e.update(sizes=[list(s) for s in sizes], doc_flags=sorted(doc_flags), page_flags=[sorted(f) for f in page_flags],
                 banners=[BANNER[f] for f in ('xfa', 'need_appearances') if f in doc_flags], lines=lines_for(page_flags),
                 probes=list(probes))
    else:
        e['card'] = PASSWORD if open_ == 'doc:Password' else None
    EXPECT.append(e)


def control(what, probes_of, on, groups):
    """`probes_of`'s probes read on `on`'s rasters: in each group (probe
    indices), at least one must miss."""
    docs = {e['name']: e for e in EXPECT}
    n = len(docs[probes_of]['probes'])
    groups = [list(g) for g in groups]
    assert groups and all(g and all(0 <= i < n for i in g) for g in groups), what
    assert all(docs[probes_of]['probes'][i]['page'] < len(docs[on]['sizes']) for g in groups for i in g), what
    CONTROLS.append({'what': what, 'probes_of': probes_of, 'on': on, 'groups': groups})


def where(name, pred):
    """The indices of `name`'s probes whose `what` passes `pred`."""
    e = next(e for e in EXPECT if e['name'] == name)
    out = [i for i, p in enumerate(e['probes']) if pred(p['what'])]
    assert out, name
    return out


# ---- probes ------------------------------------------------------------------------------------


def frac(rect, box, rot=0):
    """A user-space rectangle (x0, y0, x1, y1) as fractions of the page shown
    (left, top, right, bottom): `box` the page's (crop) box, `rot` its
    /Rotate (clockwise)."""
    bx0, by0, bx1, by1 = box
    W, H = bx1 - bx0, by1 - by0
    x0, y0, x1, y1 = rect
    u0, u1, v0, v1 = x0 - bx0, x1 - bx0, by1 - y1, by1 - y0
    r = rot % 360
    if r == 0:
        f = (u0 / W, v0 / H, u1 / W, v1 / H)
    elif r == 90:
        f = ((H - v1) / H, u0 / W, (H - v0) / H, u1 / W)
    elif r == 180:
        f = ((W - u1) / W, (H - v1) / H, (W - u0) / W, (H - v0) / H)
    else:
        f = (v0 / H, (W - u1) / W, v1 / H, (W - u0) / W)
    return [round(v, 5) for v in f]


def near(r, g, b, tol=40):
    return [[max(0, c - tol), min(255, c + tol)] for c in (r, g, b)]


def probe(what, page, box, rgb, lo=None, hi=None, **more):
    p = {'what': what, 'page': page, 'box': box, 'rgb': rgb, **more}
    if lo is not None:
        p['min'] = lo
    if hi is not None:
        p['max'] = hi
    return p


DARK = [[0, 110]] * 3                       # black text
INK = [[0, 120], [0, 120], [0, 255]]        # black or navy text
BLUE = [[0, 90], [0, 90], [100, 255]]       # 0 0 0.6 (and darker blues)
BRIGHT_BLUE = [[0, 90], [0, 90], [180, 255]]
GREEN = [[0, 80], [90, 190], [0, 80]]
RED = [[170, 255], [0, 70], [0, 70]]
YELLOW = [[200, 255], [200, 255], [0, 90]]
ARROW = near(204, 0, 0, 60)                 # the orientation marker's arrow


# ---- PDF building ------------------------------------------------------------------------------


def stream(data, extra=b'', compress=True):
    if compress:
        data = zlib.compress(data, 9)
        extra = b'/Filter /FlateDecode ' + extra
    return b'<< /Length %d %s >>\nstream\n' % (len(data), extra) + data + b'\nendstream'


def build(objs, root=1, trailer=b''):
    out = bytearray(b'%PDF-1.7\n%\xe2\xe3\xcf\xd3\n')
    offs = {}
    for n in sorted(objs):
        offs[n] = len(out)
        out += b'%d 0 obj\n' % n + objs[n] + b'\nendobj\n'
    x = len(out)
    top = max(objs) + 1
    out += b'xref\n0 %d\n0000000000 65535 f \n' % top
    for i in range(1, top):
        out += (b'%010d 00000 n \n' % offs[i]) if i in offs else b'0000000000 00000 f \n'
    out += b'trailer\n<< /Size %d /Root %d 0 R %s >>\nstartxref\n%d\n%%%%EOF\n' % (top, root, trailer, x)
    return bytes(out), x


HELV = b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>'
LETTER = (0, 0, 612, 792)


def text(x, y, s, size=12):
    return b'BT /F1 %d Tf %g %g Td (%s) Tj ET\n' % (size, x, y, s.encode('latin-1'))


def one_page(body, resources=b'', size=(612, 792), annots=b'', more=None, catalog=b''):
    o = {1: b'<< /Type /Catalog /Pages 2 0 R %s >>' % catalog, 2: b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>', 4: HELV,
         3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %g %g] /Resources << /Font << /F1 4 0 R >> %s >> /Contents 5 0 R %s >>' % (
             size[0], size[1], resources, annots),
         5: stream(body)}
    o.update(more or {})
    return o


# ---- forms: filled, with and without appearance streams; an incremental update -------------------

FIELDS = [('Name', 'Ada Lovelace', 72, 640), ('Amount', '1,250.00', 72, 590), ('Date', '2026-12-18', 72, 540)]


def value_ap(val, colour=b'0 0 0.6'):
    return stream(b'/Tx BMC q BT /F1 12 Tf %s rg 2 6 Td (%s) Tj ET Q EMC' % (colour, val.encode()),
                  b'/Type /XObject /Subtype /Form /BBox [0 0 300 20] /Resources << /Font << /F1 4 0 R >> >>')


def form(with_ap, need_appearances=False):
    o = {1: b'<< /Type /Catalog /Pages 2 0 R /AcroForm 5 0 R >>', 2: b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>', 4: HELV}
    body = b'0 0 0 rg\n' + text(72, 720, 'Filled form: values below should be visible', 16)
    widgets = []
    n = 10
    for name, val, x, y in FIELDS:
        body += text(x, y + 26, name + ':', 10)
        body += b'0.6 G %g %g 300 20 re S\n' % (x, y)
        ap = b''
        if with_ap:
            o[n + 1] = value_ap(val)
            ap = b'/AP << /N %d 0 R >>' % (n + 1)
        o[n] = b'<< /Type /Annot /Subtype /Widget /FT /Tx /T (%s) /V (%s) /DA (/Helv 12 Tf 0 0 0.6 rg) /Rect [%g %g %g %g] /F 4 /P 3 0 R %s >>' % (
            name.encode(), val.encode(), x, y, x + 300, y + 20, ap)
        widgets.append(n)
        n += 2
    body += text(72, 506, 'Agree (checked):', 10)
    ap = b''
    if with_ap:
        o[n + 1] = stream(b'q 0 0 0.6 RG 2 w 2 2 m 16 16 l 2 16 m 16 2 l S Q', b'/Type /XObject /Subtype /Form /BBox [0 0 18 18]')
        o[n + 2] = stream(b'', b'/Type /XObject /Subtype /Form /BBox [0 0 18 18]')
        ap = b'/AP << /N << /Yes %d 0 R /Off %d 0 R >> >>' % (n + 1, n + 2)
    o[n] = b'<< /Type /Annot /Subtype /Widget /FT /Btn /T (Agree) /V /Yes /AS /Yes /Rect [170 500 188 518] /F 4 /P 3 0 R /MK << /CA (8) >> %s >>' % ap
    body += b'0.6 G 170 500 18 18 re S\n'
    widgets.append(n)
    refs = b' '.join(b'%d 0 R' % w for w in widgets)
    o[3] = b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 6 0 R /Annots [%s] >>' % refs
    o[5] = b'<< /Fields [%s] /DR << /Font << /Helv 4 0 R >> >> /DA (/Helv 12 Tf 0 g) %s >>' % (
        refs, b'/NeedAppearances true' if need_appearances else b'')
    o[6] = stream(body)
    return o


def value_box(x, y):
    return frac((x + 2, y + 4, x + 128, y + 18), LETTER)


CHECKBOX = frac((172, 502, 186, 516), LETTER)


def form_probes(drawn):
    ps = []
    for name, _, x, y in FIELDS:
        ps.append(probe(f'{name} value', 0, value_box(x, y), BLUE, lo=0.02) if drawn else
                  probe(f'{name} value not drawn', 0, value_box(x, y), BLUE, hi=0.002))
    ps.append(probe('the checkbox', 0, CHECKBOX, BLUE, lo=0.08) if drawn else
              probe('the checkbox not drawn', 0, CHECKBOX, BLUE, hi=0.002))
    return ps


filled, filled_x = build(form(True))
expect('form-filled-ap', 'Filled form, values with appearance streams', filled, [(612, 792)], probes=form_probes(True))
expect('form-filled-noap', 'Filled form, values without appearance streams (NeedAppearances)', build(form(False, True))[0],
       [(612, 792)], doc_flags=['need_appearances'], page_flags=[['annot_not_drawn']], probes=form_probes(False))

# The update changes Name to Grace Hopper, its new appearance green.
upd = bytearray(filled)
o = form(True)
new = {10: o[10].replace(b'(Ada Lovelace)', b'(Grace Hopper)').replace(b'/AP << /N 11 0 R >>', b'/AP << /N 30 0 R >>'),
       30: value_ap('Grace Hopper', b'0 0.5 0')}
noffs = {}
for k in sorted(new):
    noffs[k] = len(upd)
    upd += b'%d 0 obj\n' % k + new[k] + b'\nendobj\n'
nx = len(upd)
upd += b'xref\n10 1\n%010d 00000 n \n30 1\n%010d 00000 n \n' % (noffs[10], noffs[30])
upd += b'trailer\n<< /Size 31 /Root 1 0 R /Prev %d >>\nstartxref\n%d\n%%%%EOF\n' % (filled_x, nx)
expect('form-incremental', 'Incremental update changing a value', bytes(upd), [(612, 792)],
       probes=[probe('Name: the update\'s value (green)', 0, value_box(72, 640), GREEN, lo=0.02),
               probe('Name: not the first revision\'s (blue)', 0, value_box(72, 640), BLUE, hi=0.002),
               probe('Amount: unchanged', 0, value_box(72, 590), BLUE, lo=0.02)])

# ---- markup annotations, with and without appearance streams ----------------------------------------

MARKUP = [
    (b'/Subtype /Highlight /C [1 1 0] /QuadPoints [70 720 370 720 70 695 370 695]', [70, 695, 370, 720],
     b'q /GS0 gs 1 1 0 rg 0 0 300 25 re f Q', b'/ExtGState << /GS0 << /BM /Multiply >> >>',
     ('the highlight', (75, 715, 365, 719), YELLOW, 0.7)),
    (b'/Subtype /Square /C [1 0 0] /BS << /W 3 >>', [62, 585, 200, 625], b'q 1 0 0 RG 3 w 1.5 1.5 135 37 re S Q', b'',
     ('the square\'s left side', (62.4, 595, 64.6, 615), RED, 0.6)),
    (b'/Subtype /StrikeOut /C [1 0 0] /QuadPoints [70 520 260 520 70 495 260 495]', [70, 495, 260, 520],
     b'q 1 0 0 RG 2 w 0 9 m 190 9 l S Q', b'', ('the strike-out', (80, 503.3, 250, 504.7), RED, 0.6)),
    (b'/Subtype /FreeText /DA (/Helv 14 Tf 0 0 1 rg) /Contents (Reviewer note: check totals)', [300, 590, 560, 620],
     b'q BT /F1 14 Tf 0 0 1 rg 4 10 Td (Reviewer note: check totals) Tj ET Q', b'/Font << /F1 4 0 R >>',
     ('the free text', (304, 600, 480, 610), BRIGHT_BLUE, 0.03)),
    (b'/Subtype /Ink /C [0 0.6 0] /InkList [[80 420 120 460 160 420 200 460 240 420]] /BS << /W 3 >>', [75, 415, 245, 465],
     b'q 0 0.6 0 RG 3 w 5 5 m 45 45 l 85 5 l 125 45 l 165 5 l S Q', b'', ('the ink', (99, 439, 101, 441), GREEN, 0.6)),
]


def markup(with_ap):
    body = b'0 0 0 rg\n' + text(72, 700, 'Highlighted sentence for review.', 18) + text(72, 600, 'Boxed area', 18) + \
        text(72, 500, 'Struck out text here', 18)
    more, annots, n = {}, [], 10
    for d, rect, ap, res, _ in MARKUP:
        a = b''
        if with_ap:
            more[n + 1] = stream(ap, b'/Type /XObject /Subtype /Form /BBox [0 0 %g %g] /Resources << %s >>' % (
                rect[2] - rect[0], rect[3] - rect[1], res))
            a = b'/AP << /N %d 0 R >>' % (n + 1)
        more[n] = b'<< /Type /Annot %s /Rect [%g %g %g %g] /F 4 /P 3 0 R %s >>' % (d, *rect, a)
        annots.append(n)
        n += 2
    return build(one_page(body, annots=b'/Annots [%s]' % b' '.join(b'%d 0 R' % a for a in annots), more=more))[0]


expect('annots-markup-ap', 'Markup annotations with appearance streams', markup(True), [(612, 792)],
       probes=[probe(w, 0, frac(r, LETTER), c, lo=m) for *_, (w, r, c, m) in MARKUP])
expect('annots-markup-noap', 'Markup annotations without appearance streams', markup(False), [(612, 792)],
       page_flags=[['annot_not_drawn']],
       probes=[probe(w + ' not drawn', 0, frac(r, LETTER), c, hi=0.002) for *_, (w, r, c, m) in MARKUP])

# ---- colour and transparency -------------------------------------------------------------------------

MODES = [b'Normal', b'Multiply', b'Screen', b'Overlay', b'Darken', b'Lighten', b'ColorDodge', b'ColorBurn',
         b'HardLight', b'SoftLight', b'Difference', b'Exclusion', b'Hue', b'Saturation', b'Color', b'Luminosity']


def circle(cx, cy, r):
    k = 0.5523 * r
    return (b'%g %g m %g %g %g %g %g %g c %g %g %g %g %g %g c %g %g %g %g %g %g c %g %g %g %g %g %g c h' % (
        cx + r, cy, cx + r, cy + k, cx + k, cy + r, cx, cy + r, cx - k, cy + r, cx - r, cy + k, cx - r, cy,
        cx - r, cy - k, cx - k, cy - r, cx, cy - r, cx + k, cy - r, cx + r, cy - k, cx + r, cy))


def cell(i):
    return 40 + (i % 4) * 140, 600 - (i // 4) * 150


# Each mode's cell: the source, orange, over four backdrop stripes chosen
# so that every mode differs from every other by at least 61 levels in some
# channel over some stripe (asserted below), then probed on each stripe.
SOURCE = (1, 0.6, 0.1)
BACKDROPS = [('crimson', (0.6, 0, 0.3)), ('lavender', (0.5, 0.4, 0.8)), ('mint', (0.3, 1, 0.6)), ('lilac', (0.8, 0.6, 1))]
BLEND_TOL = 20


def _lum(c):
    return 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]


def _clip(c):
    lu, lo, hi = _lum(c), min(c), max(c)
    if lo < 0:
        c = [lu + (v - lu) * lu / (lu - lo) for v in c]
    if hi > 1:
        c = [lu + (v - lu) * (1 - lu) / (hi - lu) for v in c]
    return c


def _set_lum(c, lu):
    d = lu - _lum(c)
    return _clip([v + d for v in c])


def _set_sat(c, sa):
    hi, lo = max(c), min(c)
    return [0, 0, 0] if hi == lo else [(v - lo) * sa / (hi - lo) for v in c]


def _sat(c):
    return max(c) - min(c)


def _hard(b, s):
    return b * 2 * s if s <= 0.5 else b + (2 * s - 1) - b * (2 * s - 1)


def _soft(b, s):
    if s <= 0.5:
        return b - (1 - 2 * s) * b * (1 - b)
    d = ((16 * b - 12) * b + 4) * b if b <= 0.25 else math.sqrt(b)
    return b + (2 * s - 1) * (d - b)


def _sep(f):
    return lambda cb, cs: [f(b, s) for b, s in zip(cb, cs)]


# ISO 32000-2 11.3.5: B(backdrop, source).
BLEND_FN = {
    'Normal': _sep(lambda b, s: s), 'Multiply': _sep(lambda b, s: b * s), 'Screen': _sep(lambda b, s: b + s - b * s),
    'Overlay': _sep(lambda b, s: _hard(s, b)), 'Darken': _sep(min), 'Lighten': _sep(max),
    'ColorDodge': _sep(lambda b, s: 0 if b == 0 else 1 if s >= 1 else min(1, b / (1 - s))),
    'ColorBurn': _sep(lambda b, s: 1 if b == 1 else 0 if s <= 0 else 1 - min(1, (1 - b) / s)),
    'HardLight': _sep(_hard), 'SoftLight': _sep(_soft), 'Difference': _sep(lambda b, s: abs(b - s)),
    'Exclusion': _sep(lambda b, s: b + s - 2 * b * s),
    'Hue': lambda cb, cs: _set_lum(_set_sat(cs, _sat(cb)), _lum(cb)),
    'Saturation': lambda cb, cs: _set_lum(_set_sat(cb, _sat(cs)), _lum(cb)),
    'Color': lambda cb, cs: _set_lum(cs, _lum(cb)), 'Luminosity': lambda cb, cs: _set_lum(cb, _lum(cs)),
}
assert [m.decode() for m in MODES] == list(BLEND_FN)


def blended(mode, backdrop):
    return tuple(round(v * 255) for v in BLEND_FN[mode](backdrop, SOURCE))


# The probes discriminate by construction: every other mode's colour is
# more than twice the tolerance away from this one's, over some stripe.
for _a in BLEND_FN:
    for _b in BLEND_FN:
        if _a != _b:
            assert max(max(abs(x - y) for x, y in zip(blended(_a, bd), blended(_b, bd))) for _, bd in BACKDROPS) > 2 * BLEND_TOL + 20


def stripe_box(i, k):
    """Inside stripe `k` of cell `i` and inside its circle (user space)."""
    x, y = cell(i)
    x0 = x + (18, 42, 72, 96)[k]
    return (x0, y + 47, x0 + 6, y + 53)


def blend(modes=MODES):
    """The cells, each its stripes then the orange circle in `modes[i]`."""
    gs = b' '.join(b'/B%d << /BM /%s >>' % (i, m) for i, m in enumerate(modes))
    body = b''
    for i, m in enumerate(MODES):
        x, y = cell(i)
        body += b'q ' + b' '.join(b'%g %g %g rg %g %g 30 100 re f' % (*c, x + 30 * k, y) for k, (_, c) in enumerate(BACKDROPS)) + b' Q\n'
        body += b'q /B%d gs %g %g %g rg %s f Q\n' % (i, *SOURCE, circle(x + 60, y + 50, 50))
        body += b'0 g ' + text(x, y - 16, m.decode(), 10)
    return build(one_page(body, b'/ExtGState << %s >>' % gs))[0]


expect('tr-blend-modes', '16 blend modes, each over four backdrops (analytic, ISO 32000-2 11.3.5)', blend(), [(612, 792)],
       probes=[probe(f'{m} over {bn}', 0, frac(stripe_box(i, k), LETTER), near(*blended(m, bd), BLEND_TOL), lo=0.8,
                     mode=m, backdrop=list(bd), rgb_at=list(blended(m, bd)))
               for i, m in enumerate(x.decode() for x in MODES) for k, (bn, bd) in enumerate(BACKDROPS)])
# Wrong renders: every mode drawn as Normal; each drawn as the next.
expect('ctl-blend-normal', 'Control: the blend page with every mode Normal', blend([b'Normal'] * 16), [(612, 792)], control=True)
expect('ctl-blend-shifted', 'Control: the blend page with each mode drawn as the next', blend(MODES[1:] + MODES[:1]), [(612, 792)],
       control=True)
control('every mode but Normal is not Normal', 'tr-blend-modes', 'ctl-blend-normal',
        [where('tr-blend-modes', lambda w, m=m: w.startswith(m + ' over ')) for m in BLEND_FN if m != 'Normal'])
control('no mode is the next one', 'tr-blend-modes', 'ctl-blend-shifted',
        [where('tr-blend-modes', lambda w, m=m: w.startswith(m + ' over ')) for m in BLEND_FN])


def groups(step=False):
    """`step`: the soft mask black on its left half and white on its right,
    a step where the real one fades."""
    two = b'/A50 gs 1 0 0 rg %s f 0 0 1 rg %s f' % (circle(60, 60, 45), circle(110, 60, 45))

    def form_x(group):
        return (b'/Type /XObject /Subtype /Form /BBox [0 0 180 120] /Resources << /ExtGState << /A50 << /ca 0.5 >> '
                b'/M << /BM /Multiply >> >> >> /Group %s' % group)
    more = {10: stream(two, form_x(b'<< /S /Transparency >>')), 11: stream(two, form_x(b'<< /S /Transparency /K true >>'))}
    multiply = b'/M gs 0 0.8 0 rg 20 20 140 80 re f'
    more[12] = stream(multiply, form_x(b'<< /S /Transparency /I true >>'))
    more[13] = stream(multiply, form_x(b'<< /S /Transparency /I false >>'))
    # The soft mask: the luminosity of a left-to-right gradient.
    more[14] = b'<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 180 0] /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1 >> /Extend [true true] >>'
    more[15] = stream(b'0 g 0 0 90 120 re f 1 g 90 0 90 120 re f' if step else b'/Sh0 sh', b'/Type /XObject /Subtype /Form /BBox [0 0 180 120] /Group << /S /Transparency /CS /DeviceGray >> /Resources << /Shading << /Sh0 14 0 R >> >>')
    body = b'0 g ' + text(40, 740, 'Groups: normal | knockout | isolated multiply | non-isolated multiply | soft mask', 10)
    body += b'q 1 0 0 1 40 560 cm /X0 Do Q q 1 0 0 1 300 560 cm /X1 Do Q\n'
    body += b'q 1 0.8 0 rg 40 380 180 120 re f 300 380 180 120 re f Q q 1 0 0 1 40 380 cm /X2 Do Q q 1 0 0 1 300 380 cm /X3 Do Q\n'
    body += b'q 0.2 0.2 0.8 rg 40 200 180 120 re f Q q 1 0 0 1 40 200 cm /SM gs 1 0.3 0 rg 0 0 180 120 re f Q\n'
    body += b'q /CA50 gs 0 0.5 0 RG 12 w 300 200 m 480 320 l S 300 320 m 480 200 l S Q\n'
    res = (b'/XObject << /X0 10 0 R /X1 11 0 R /X2 12 0 R /X3 13 0 R >> /ExtGState << /SM << /SMask << /S /Luminosity /G 15 0 R >> >> '
           b'/CA50 << /CA 0.5 >> >>')
    return build(one_page(body, res, more=more))[0]




def faded(t):
    """The soft mask's colour at `t` across it: the orange (1 0.3 0) at
    alpha `t` (the mask's luminosity, linear) over the blue (0.2 0.2 0.8)."""
    return tuple(round(255 * ((1 - t) * b + t * o)) for b, o in zip((0.2, 0.2, 0.8), (1, 0.3, 0)))


# The knockout and the non-isolated group are a known limitation (§7): they
# render with no flag, and their (wrong) pixels aren't pinned.
FADE = [0.25, 0.5, 0.75]
expect('tr-groups', 'Knockout and non-isolated groups (known limitation); soft mask; constant alpha', groups(), [(612, 792)],
       probes=[probe('soft mask: transparent at its left (the blue under it)', 0, frac((42, 230, 50, 290), LETTER),
                     [[0, 100], [0, 100], [150, 255]], lo=0.8),
               probe('soft mask: opaque at its right (orange)', 0, frac((210, 230, 218, 290), LETTER),
                     [[220, 255], [50, 120], [0, 60]], lo=0.8)] +
              [probe(f'soft mask: faded at {t}', 0, frac((40 + 180 * t - 1, 230, 40 + 180 * t + 1, 290), LETTER), near(*faded(t), 20),
                     lo=0.8, rgb_at=list(faded(t))) for t in FADE] +
              [probe('constant alpha 0.5: green over white', 0, frac((343, 228, 347, 232), LETTER), near(128, 191, 128, 30), lo=0.8)])
expect('ctl-softmask-step', 'Control: the same page, its soft mask a step (no fade)', groups(step=True), [(612, 792)], control=True)
control('the soft mask fades, not steps', 'tr-groups', 'ctl-softmask-step',
        [where('tr-groups', lambda w: w == 'soft mask: faded at 0.25'), where('tr-groups', lambda w: w == 'soft mask: faded at 0.75')])


def srgb_icc():
    """A minimal ICC v2 display profile: sRGB's D50 primaries, gamma 2.2."""
    def s15(v):
        return struct.pack('>i', round(v * 65536))

    def xyz(x, y, z):
        return b'XYZ \0\0\0\0' + s15(x) + s15(y) + s15(z)
    desc = b'sRGB (gamma 2.2)\0'
    tags = [(b'desc', b'desc\0\0\0\0' + struct.pack('>I', len(desc)) + desc + b'\0' * 12 + b'\0' * 67),
            (b'cprt', b'text\0\0\0\0' + b'No copyright\0'),
            (b'wtpt', xyz(0.9642, 1.0, 0.8249)),
            (b'rXYZ', xyz(0.4361, 0.2225, 0.0139)), (b'gXYZ', xyz(0.3851, 0.7169, 0.0971)), (b'bXYZ', xyz(0.1431, 0.0606, 0.7141))]
    curv = b'curv\0\0\0\0' + struct.pack('>IH', 1, 0x0233) + b'\0\0'
    tags += [(b'rTRC', curv), (b'gTRC', curv), (b'bTRC', curv)]
    off = 128 + 4 + 12 * len(tags)
    table, data = struct.pack('>I', len(tags)), b''
    for sig, body in tags:
        while (off + len(data)) % 4:
            data += b'\0'
        table += sig + struct.pack('>II', off + len(data), len(body))
        data += body
    size = off + len(data)
    head = (struct.pack('>I', size) + b'\0' * 4 + struct.pack('>I', 0x02100000) + b'mntrRGB XYZ ' + b'\0' * 12 + b'acsp' +
            b'\0' * 24 + struct.pack('>I', 0) + s15(0.9642) + s15(1.0) + s15(0.8249) + b'\0' * 48)
    assert len(head) == 128
    return head + table + data


def colourspaces():
    more = {10: stream(srgb_icc(), b'/N 3 /Alternate /DeviceRGB'),
            11: b'<< /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [0 0.92 0.76 0] /N 1 >>',
            12: stream(b'{ dup 0.92 mul exch 0.76 mul 0 }', b'/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1 0 1]', compress=False)}
    pal = bytes([255, 0, 0, 0, 160, 0, 0, 0, 255, 255, 200, 0, 128, 0, 128, 0, 200, 200, 90, 90, 90, 255, 128, 0])
    cs = (b'/ColorSpace << /RGB /DeviceRGB /Cal [/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] /Matrix [0.4124 0.2126 0.0193 0.3576 0.7152 0.1192 0.1805 0.0722 0.9505] >>] '
          b'/Lab [/Lab << /WhitePoint [0.9642 1 0.8249] /Range [-128 127 -128 127] >>] /ICC [/ICCBased 10 0 R] '
          b'/Idx [/Indexed /DeviceRGB 7 <%s>] /Spot [/Separation /PANTONE#20185#20C /DeviceCMYK 11 0 R] '
          b'/DN [/DeviceN [/Cyan /Spot2] /DeviceCMYK 12 0 R] >>') % pal.hex().encode()
    body = b''
    for i, (name, sel, cols) in enumerate(SPACES):
        y = 700 - i * 80
        body += b'0 g ' + text(40, y + 55, name, 10)
        for j, (c, _) in enumerate(cols):
            body += b'q %s %s %g %g 100 45 re f Q\n' % (sel, c, 40 + j * 120, y)
    # Overprint: magenta over cyan, OP on at the right (not simulated: §7).
    body += b'0 g ' + text(40, 75, 'Overprint: magenta over cyan, OP on (right)', 10)
    body += b'q 1 0 0 0 k 40 20 200 45 re f Q q 0 1 0 0 k 120 20 60 45 re f Q q 1 0 0 0 k 300 20 200 45 re f Q q /OP gs 0 1 0 0 k 380 20 60 45 re f Q\n'
    return build(one_page(body, cs + b' /ExtGState << /OP << /OP true /op true /OPM 1 >> >>', more=more))[0]


R_, G_, B_ = [[170, 255], [0, 90], [0, 90]], [[0, 110], [100, 255], [0, 140]], [[0, 100], [0, 100], [120, 255]]
SPACES = [
    ('DeviceRGB', b'/RGB cs', [(b'1 0 0 sc', R_), (b'0 0.6 0 sc', near(0, 153, 0)), (b'0 0 1 sc', B_), (b'1 0.8 0 sc', near(255, 204, 0))]),
    ('DeviceCMYK', b'', [(b'0 1 1 0 k', R_), (b'1 0 1 0 k', G_), (b'1 1 0 0 k', B_), (b'0 0 0 1 k', [[0, 80]] * 3)]),
    ('CalRGB', b'/Cal cs', [(b'1 0 0 sc', R_), (b'0 1 0 sc', G_), (b'0 0 1 sc', B_), (b'0.5 0.5 0.5 sc', [[90, 170]] * 3)]),
    ('Lab', b'/Lab cs', [(b'53 80 67 sc', R_), (b'88 -86 83 sc', G_), (b'32 79 -108 sc', B_),
                         (b'97 -22 94 sc', [[200, 255], [200, 255], [0, 110]])]),
    ('ICCBased sRGB', b'/ICC cs', [(b'1 0 0 sc', R_), (b'0 1 0 sc', G_), (b'0 0 1 sc', B_), (b'0.2 0.6 0.9 sc', near(51, 153, 230))]),
    ('Indexed', b'/Idx cs', [(b'0 sc', near(255, 0, 0)), (b'3 sc', near(255, 200, 0)), (b'4 sc', near(128, 0, 128)),
                             (b'7 sc', near(255, 128, 0))]),
    ('Separation (PANTONE 185 C)', b'/Spot cs', [(b'1 scn', [[180, 255], [0, 100], [0, 120]]), (b'0.66 scn', None),
                                                 (b'0.33 scn', None), (b'0.1 scn', [[225, 255], [190, 255], [190, 255]])]),
    ('DeviceN (Cyan + spot)', b'/DN cs', [(b'1 0 scn', [[0, 70], [120, 255], [180, 255]]), (b'0 1 scn', [[180, 255], [0, 100], [0, 120]]),
                                          (b'1 1 scn', None), (b'0.5 0.5 scn', None)]),
]
expect('tr-colourspaces', 'DeviceRGB / CMYK / Gray, CalRGB, Lab, ICCBased, Indexed, Separation, DeviceN; overprint', colourspaces(),
       [(612, 792)],
       probes=[probe(f'{name} swatch {j + 1}', 0, frac((40 + j * 120 + 20, 700 - i * 80 + 10, 40 + j * 120 + 80, 700 - i * 80 + 35), LETTER),
                     rgb, lo=0.9)
               for i, (name, _, cols) in enumerate(SPACES) for j, (_, rgb) in enumerate(cols) if rgb])


def shadings():
    rainbow = (b'<< /FunctionType 3 /Domain [0 1] /Bounds [0.25 0.5 0.75] /Encode [0 1 0 1 0 1 0 1] /Functions ['
               b'<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [1 1 0] /N 1 >> << /FunctionType 2 /Domain [0 1] /C0 [1 1 0] /C1 [0 1 0] /N 1 >> '
               b'<< /FunctionType 2 /Domain [0 1] /C0 [0 1 0] /C1 [0 0 1] /N 1 >> << /FunctionType 2 /Domain [0 1] /C0 [0 0 1] /C1 [1 0 1] /N 1 >>] >>')
    more = {10: b'<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [40 600 560 600] /Function %s /Extend [false false] >>' % rainbow,
            11: b'<< /ShadingType 3 /ColorSpace /DeviceRGB /Coords [160 420 0 160 420 100] /Function << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [0.8 0.1 0.1] /N 1 >> >>',
            12: stream(b'{ 2 copy mul 3 1 roll pop pop dup 1 exch sub 0.5 }', b'/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1]', compress=False),
            13: b'<< /ShadingType 1 /ColorSpace /DeviceRGB /Domain [0 1 0 1] /Matrix [200 0 0 200 340 320] /Function 12 0 R >>'}
    tri = b''.join(bytes([0]) + int(x).to_bytes(2, 'big') + int(y).to_bytes(2, 'big') + bytes(c) for x, y, c in
                   ((40, 60, (255, 0, 0)), (280, 60, (0, 255, 0)), (160, 260, (0, 0, 255))))
    more[14] = stream(tri, b'/ShadingType 4 /ColorSpace /DeviceRGB /BitsPerCoordinate 16 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 65535 0 65535 0 1 0 1 0 1]', compress=False)
    pts = [(340, 60), (340, 130), (340, 200), (340, 260), (420, 270), (500, 250), (560, 260), (560, 190),
           (560, 130), (560, 60), (480, 50), (410, 70)]
    patch = bytes([0]) + b''.join(int(x).to_bytes(2, 'big') + int(y).to_bytes(2, 'big') for x, y in pts) + bytes(
        [255, 0, 0, 255, 255, 0, 0, 0, 255, 0, 255, 0])
    more[15] = stream(patch, b'/ShadingType 6 /ColorSpace /DeviceRGB /BitsPerCoordinate 16 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 65535 0 65535 0 1 0 1 0 1]', compress=False)
    more[16] = stream(b'0 0 0.6 rg 0 0 10 10 re f 10 10 10 10 re f 1 0.6 0 rg 10 0 10 10 re f 0 10 10 10 re f',
                      b'/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 20 20] /XStep 20 /YStep 20 /Resources << >>')
    body = b'0 g ' + text(40, 740, 'Axial (stitched), radial, function-based (Type 4), triangle mesh, Coons patch, tiling', 10)
    body += b'q 40 560 520 80 re W n /S0 sh Q q 60 320 200 200 re W n /S1 sh Q q 340 320 200 200 re W n /S2 sh Q /S3 sh /S4 sh\n'
    body += b'q /Pattern cs /P0 scn 40 280 520 30 re f Q\n'
    res = b'/Shading << /S0 10 0 R /S1 11 0 R /S2 13 0 R /S3 14 0 R /S4 15 0 R >> /Pattern << /P0 16 0 R >>'
    return build(one_page(body, res, more=more))[0]


def at(x, y, r=3):
    return frac((x - r, y - r, x + r, y + r), LETTER)


expect('tr-shadings', 'Shadings types 1-4 and 6, tiling pattern', shadings(), [(612, 792)],
       probes=[probe('axial: red to yellow (orange)', 0, at(105, 600), [[200, 255], [80, 180], [0, 60]], lo=0.8),
               probe('axial: green to blue (teal)', 0, at(365, 600), [[0, 60], [80, 180], [80, 180]], lo=0.8),
               probe('radial: white at the centre', 0, at(160, 420), [[225, 255]] * 3, lo=0.8),
               probe('radial: red at its edge', 0, at(254, 420), [[170, 240], [0, 80], [0, 80]], lo=0.8),
               probe('radial: nothing past its edge', 0, at(66, 326), [[240, 255]] * 3, lo=0.95),
               probe('function-based: high xy (magenta-red)', 0, at(520, 500), near(207, 48, 128), lo=0.8),
               probe('function-based: low xy (green)', 0, at(360, 340), near(3, 252, 128), lo=0.8),
               probe('triangle mesh: red at its red corner', 0, at(65, 68, 2), [[180, 255], [0, 80], [0, 70]], lo=0.8),
               probe('Coons patch: filled (its corners\' mix)', 0, at(450, 160, 6), [[40, 215], [40, 215], [0, 170]], lo=0.8),
               probe('tiling: the blue squares', 0, frac((50, 285, 550, 305), LETTER), near(0, 0, 153, 30), lo=0.35),
               probe('tiling: the orange squares', 0, frac((50, 285, 550, 305), LETTER), near(255, 153, 0, 30), lo=0.35)])

# Charts where colour is the only key: six series in tab10, then a pie.
TAB10 = [(0x1f, 0x77, 0xb4), (0xff, 0x7f, 0x0e), (0x2c, 0xa0, 0x2c), (0xd6, 0x27, 0x28), (0x94, 0x67, 0xbd), (0x8c, 0x56, 0x4b)]
PIE = [(30, (0xd6, 0x27, 0x28)), (25, (0x2c, 0xa0, 0x2c)), (20, (0x1f, 0x77, 0xb4)), (15, (0xff, 0x7f, 0x0e)), (10, (0x94, 0x67, 0xbd))]


def rg(c):
    return b'%.4f %.4f %.4f rg' % tuple(v / 255 for v in c)


# Series k's value in group g, and its bar (user space: left, bottom, top).
VALS = [[(k * 7 + g * 3) % 9 + 2 for g in range(5)] for k in range(6)]


def bar(k, g, more=0):
    return 70 + g * 100 + k * 13, 50, 50 + (VALS[k][g] + more) * 25


def charts(wrong=False):
    """`wrong`: the legend as it is, but each bar one unit taller and drawn
    in the next series' colour, and each wedge in the next wedge's."""
    turn = 1 if wrong else 0
    p1 = b'0 g ' + text(60, 410, 'Colour is the only key: six series', 14) + b'0 G 1 w 50 50 m 50 330 l S 50 50 m 580 50 l S\n'
    for k, c in enumerate(TAB10):
        p1 += rg(c) + b' %g 360 12 12 re f\n' % (60 + k * 90)
        p1 += b'0 g ' + text(76 + k * 90, 362, f'region {k + 1}', 9)
        for g in range(5):
            x, y0, y1 = bar(k, g, turn)
            p1 += rg(TAB10[(k + turn) % 6]) + b' %g %g 12 %g re f\n' % (x, y0, y1 - y0)
    p2 = b'0 g ' + text(60, 410, 'Pie: legend by colour only', 14)
    a = math.pi / 2
    for i, (share, _) in enumerate(PIE):
        c = PIE[(i + turn) % len(PIE)][1]
        b = a - 2 * math.pi * share / 100
        pts = [(306 + 150 * math.cos(a + (b - a) * t / 40), 200 + 150 * math.sin(a + (b - a) * t / 40)) for t in range(41)]
        p2 += rg(c) + b' 306 200 m ' + b' '.join(b'%.2f %.2f l' % p for p in pts) + b' h f\n'
        a = b
    o = {1: b'<< /Type /Catalog /Pages 2 0 R >>', 2: b'<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>', 4: HELV,
         3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 432] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
         5: stream(p1),
         6: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 432] /Resources << /Font << /F1 4 0 R >> >> /Contents 7 0 R >>',
         7: stream(p2)}
    return build(o)[0]


def wedges():
    out, a = [], math.pi / 2
    for share, c in PIE:
        m = a - math.pi * share / 100
        out.append((306 + 90 * math.cos(m), 200 + 90 * math.sin(m), c))
        a -= 2 * math.pi * share / 100
    return out


CHART = (0, 0, 612, 432)
WHITE = [[235, 255]] * 3
# Each bar: its series' colour just under its value's height, and nothing
# just above it (its height is the data's, to 1.5 pt: 0.06 of a unit).
expect('chart-colour-key', 'Charts where colour is the only key (bars, pie)', charts(), [(612, 432), (612, 432)],
       probes=[probe(f'legend {k + 1}', 0, frac((63 + k * 90, 363, 69 + k * 90, 369), CHART), near(*c, 25), lo=0.8)
               for k, c in enumerate(TAB10)] +
              [p for k, c in enumerate(TAB10) for g in range(5) for x, _, top in [bar(k, g)] for p in (
                  probe(f'bar {g + 1}.{k + 1}: series {k + 1}\'s colour up to {VALS[k][g]}', 0, frac((x + 3, top - 5, x + 9, top - 1.5), CHART),
                        near(*c, 25), lo=0.8),
                  probe(f'bar {g + 1}.{k + 1}: nothing above {VALS[k][g]}', 0, frac((x + 3, top + 1.5, x + 9, top + 5), CHART), WHITE, lo=0.9))] +
              [probe(f'wedge {k + 1}', 1, frac((x - 4, y - 4, x + 4, y + 4), CHART), near(*c, 25), lo=0.8)
               for k, (x, y, c) in enumerate(wedges())])
expect('ctl-chart-shifted', 'Control: the charts, legend as it is, each bar a unit taller in the next colour, wedges recoloured',
       charts(wrong=True), [(612, 432), (612, 432)], control=True)
control('each bar\'s colour, each bar\'s height and each wedge\'s colour are checked', 'chart-colour-key', 'ctl-chart-shifted',
        [[i] for i in where('chart-colour-key', lambda w: w.startswith(('bar ', 'wedge ')))])

# ---- XFA ------------------------------------------------------------------------------------------

xdp = (b'<?xml version="1.0" encoding="UTF-8"?><xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/"><template xmlns="http://www.xfa.org/schema/xfa-template/3.3/">'
       b'<subform name="form1" layout="tb"><field name="Name"><ui><textEdit/></ui><value><text>Ada Lovelace</text></value></field></subform></template></xdp:xdp>')
expect('xfa-dynamic', 'XFA, dynamic (NeedsRendering, a "Please wait" page)',
       build(one_page(text(72, 700, 'Please wait...', 18) + text(72, 670, 'If this message is not eventually replaced by the proper contents of the document,', 10) +
                      text(72, 655, 'your PDF viewer may not be able to display this type of document.', 10),
                      catalog=b'/AcroForm 6 0 R /NeedsRendering true', more={6: b'<< /Fields [] /XFA 7 0 R >>', 7: stream(xdp)}))[0],
       [(612, 792)], doc_flags=['xfa', 'xfa_dynamic'],
       probes=[probe('the placeholder page is drawn', 0, frac((72, 700, 180, 713), LETTER), DARK, lo=0.1)])

# ---- geometry ------------------------------------------------------------------------------------


def marker(w, h, x0=0, y0=0):
    """An orientation marker: a frame, a red arrow and TOP at the top, corner labels."""
    return (b'0.85 0.9 1 rg %g %g %g %g re f 0 g 3 w %g %g %g %g re S\n' % (x0, y0, w, h, x0 + 4, y0 + 4, w - 8, h - 8) +
            b'0.8 0 0 rg %g %g m %g %g l %g %g l f\n' % (x0 + w / 2 - 30, y0 + h - 80, x0 + w / 2 + 30, y0 + h - 80, x0 + w / 2, y0 + h - 30) +
            b'0 g ' + text(x0 + w / 2 - 20, y0 + h - 110, 'TOP', 20) + text(x0 + 12, y0 + 12, 'bottom-left', 10) +
            text(x0 + w - 70, y0 + h - 24, 'top-right', 10))


def arrow(w, h, x0=0, y0=0):
    """A box inside the marker's arrow (user space)."""
    return (x0 + w / 2 - 10, y0 + h - 77, x0 + w / 2 + 10, y0 + h - 57)


# The third of a page shown farthest from its top, by its rotation.
FAR = {0: [0, 2 / 3, 1, 1], 90: [0, 0, 1 / 3, 1], 180: [0, 0, 1, 1 / 3], 270: [2 / 3, 0, 1, 1]}


def up(page, rect, box, rot=0):
    """The arrow where `rot` puts it, and none in the third opposite."""
    return [probe(f'the arrow, rotated {rot}', page, frac(rect, box, rot), ARROW, lo=0.8),
            probe('no arrow in the third opposite', page, [round(v, 5) for v in FAR[rot % 360]], ARROW, hi=0.001)]


def geo(pages, pages_extra=b''):
    o = {1: b'<< /Type /Catalog /Pages 2 0 R >>', 4: HELV}
    kids, n = [], 10
    for content, attrs in pages:
        o[n] = b'<< /Type /Page /Parent 2 0 R /Resources << /Font << /F1 4 0 R >> >> /Contents %d 0 R %s >>' % (n + 1, attrs)
        o[n + 1] = stream(content)
        kids.append(n)
        n += 2
    o[2] = b'<< /Type /Pages /Kids [%s] /Count %d %s >>' % (b' '.join(b'%d 0 R' % k for k in kids), len(kids), pages_extra)
    return build(o)[0]


LET = (marker(612, 792), b'/MediaBox [0 0 612 792]')
A = arrow(612, 792)
for r in (90, 180, 270, -90):
    name = 'geo-rotate-neg90' if r < 0 else f'geo-rotate-{r}'
    expect(name, f'/Rotate {r}', geo([(LET[0], LET[1] + b' /Rotate %d' % r)]), [(792, 612) if r % 180 else (612, 792)],
           probes=up(0, A, LETTER, r))
expect('geo-rotate-inherited', '/Rotate 90 inherited from the page tree', geo([LET], b'/Rotate 90'), [(792, 612)], probes=up(0, A, LETTER, 90))
CROP = (150, 450, 462, 792)
expect('geo-cropbox', 'CropBox', geo([(LET[0], LET[1] + b' /CropBox [150 450 462 792]')]), [(312, 342)], probes=up(0, A, CROP))
expect('geo-cropbox-rotate', 'CropBox + Rotate 90', geo([(LET[0], LET[1] + b' /CropBox [150 450 462 792] /Rotate 90')]), [(342, 312)],
       probes=up(0, A, CROP, 90))
expect('geo-mediabox-offset', 'MediaBox with a negative origin', geo([(marker(612, 792, -306, -396), b'/MediaBox [-306 -396 306 396]')]),
       [(612, 792)], probes=up(0, arrow(612, 792, -306, -396), (-306, -396, 306, 396)))
# UserUnit is ignored (§7): sized in user units, like poppler.
expect('geo-userunit', 'UserUnit 2 (ignored, recorded)', geo([(marker(400, 300), b'/MediaBox [0 0 400 300] /UserUnit 2.0')]), [(400, 300)],
       probes=up(0, arrow(400, 300), (0, 0, 400, 300)))
MIXED = [(595, 842), (792, 612), (842, 1191), (227, 1700), (252, 144)]
expect('geo-mixed-sizes', 'Mixed page sizes (A4, Letter landscape, A3, a receipt, a business card)',
       geo([(marker(w, h), b'/MediaBox [0 0 %g %g]' % (w, h)) for w, h in MIXED]), MIXED,
       probes=[p for i, (w, h) in enumerate(MIXED) for p in up(i, arrow(w, h), (0, 0, w, h))])

# ---- §6.3's CJK row -------------------------------------------------------------------------------


def type0(n, base, enc, ordering, sup):
    return {n: b'<< /Type /Font /Subtype /Type0 /BaseFont /%s /Encoding /%s /DescendantFonts [%d 0 R] >>' % (base, enc, n + 1),
            n + 1: b'<< /Type /Font /Subtype /CIDFontType0 /BaseFont /%s /CIDSystemInfo << /Registry (Adobe) /Ordering (%s) '
                   b'/Supplement %d >> /FontDescriptor %d 0 R /DW 1000 >>' % (base, ordering, sup, n + 2),
            n + 2: b'<< /Type /FontDescriptor /FontName /%s /Flags 6 /FontBBox [0 -141 1000 859] /ItalicAngle 0 '
                   b'/Ascent 859 /Descent -141 /CapHeight 700 /StemV 80 >>' % base}


def ucs2(s):
    return b'<' + s.encode('utf-16-be').hex().encode() + b'>'


CJK_LINES = [('F1', '東京都は日本の首都であり、政治・経済・文化の中心地である。'), ('F1', '令和六年度 予算の概要について（報告）'),
             ('F2', '北京是中华人民共和国的首都，是全国的政治中心。'), ('F2', '关于进一步加强数据安全管理的通知'),
             ('F3', '서울특별시는 대한민국의 수도이자 최대 도시이다.'), ('F3', '2024년도 예산안 개요')]


def cjk():
    c = b'BT 56 760 Td ' + b' '.join(b'/%s 15 Tf %s Tj 0 -30 Td' % (f.encode(), ucs2(t)) for f, t in CJK_LINES * 4) + b' ET'
    o = {1: b'<< /Type /Catalog /Pages 2 0 R >>', 2: b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
         3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 10 0 R /F2 20 0 R /F3 30 0 R >> >> /Contents 4 0 R >>',
         4: stream(c)}
    o.update(type0(10, b'MS-Mincho', b'UniJIS-UCS2-H', b'Japan1', 6))
    o.update(type0(20, b'SimSun', b'UniGB-UCS2-H', b'GB1', 5))
    o.update(type0(30, b'Batang', b'UniKS-UCS2-H', b'Korea1', 2))
    return build(o)[0]


A4 = (0, 0, 595, 842)
CJK_TEXT = [('Japanese', (56, 757, 400, 772)), ('Chinese', (56, 697, 300, 712)), ('Korean', (56, 637, 300, 652))]
expect('cjk-nonembedded', 'Non-embedded Japanese, Chinese and Korean, with the system\'s faces (§6.3)', cjk(), [A4[2:]],
       page_flags=[['font_substituted']],
       probes=[probe(f'{lang} drawn', 0, frac(r, A4), DARK, lo=0.04) for lang, r in CJK_TEXT])
expect('cjk-nonembedded-nofonts', 'The same with no faces: blank, with the warning (§6.3)', cjk(), [A4[2:]], fonts=False,
       page_flags=[['cjk_japan1', 'cjk_gb1', 'cjk_korea1']],
       probes=[probe(f'{lang} not drawn', 0, frac(r, A4), DARK, hi=0.002) for lang, r in CJK_TEXT])


def identity():
    o = {1: b'<< /Type /Catalog /Pages 2 0 R >>', 2: b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
         3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 300] /Resources << /Font << /F1 4 0 R /F2 7 0 R >> >> /Contents 5 0 R >>',
         4: b'<< /Type /Font /Subtype /Type0 /BaseFont /MS-Gothic /Encoding /Identity-H /DescendantFonts [6 0 R] >>',
         6: b'<< /Type /Font /Subtype /CIDFontType2 /BaseFont /MS-Gothic /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 8 0 R /DW 1000 >>',
         8: b'<< /Type /FontDescriptor /FontName /MS-Gothic /Flags 4 /FontBBox [0 -141 1000 859] /ItalicAngle 0 /Ascent 859 /Descent -141 /CapHeight 700 /StemV 80 >>',
         7: b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
         5: stream(b'BT /F2 14 Tf 40 240 Td (Identity-H, not embedded:) Tj ET BT /F1 36 Tf 40 160 Td <0f6b0f6c0f6d0f6e0f6f> Tj ET')}
    return build(o)[0]


IDB = (0, 0, 612, 300)
expect('cid-identity', 'Identity-ordered, non-embedded CID font: blank, with the warning (§6.3)', identity(), [(612, 300)],
       page_flags=[['cid_unresolved']],
       probes=[probe('the label is drawn', 0, frac((40, 240, 200, 251), IDB), DARK, lo=0.05),
               probe('the CID text is not', 0, frac((40, 155, 225, 200), IDB), DARK, hi=0.002)])

# ---- fetched, and made with pypdf --------------------------------------------------------------------


def fetched(name):
    url, sha = FETCH[name]
    os.makedirs(CACHE, exist_ok=True)
    path = os.path.join(CACHE, name)
    data = None
    if os.path.isfile(path) and os.path.getsize(path) <= FETCH_MAX:
        with open(path, 'rb') as f:
            data = f.read(FETCH_MAX + 1)
    if data is None or hashlib.sha256(data).hexdigest() != sha:
        with urllib.request.urlopen(url, timeout=60) as r:
            data = r.read(FETCH_MAX + 1)
        if len(data) > FETCH_MAX:
            sys.exit(f'{name}: over {FETCH_MAX} bytes ({url})')
        got = hashlib.sha256(data).hexdigest()
        if got != sha:
            sys.exit(f'{name}: sha256 {got}, pinned {sha} ({url})')
        with open(path, 'wb') as f:
            f.write(data)
    return data


# The real IMM 1344's PDF page is Adobe's own "Please wait..." placeholder
# (the form is in its XFA, which no PDF renderer here draws): p3-pdf-spike.md
# §7 called it complete, which poppler's and hayro's rasters both refute.
# What is probed is that placeholder, region by region (its lines' boxes
# from poppler at 144 dpi; minimums at about 0.4 of poppler's share), and
# nothing else on the page.
imm = fetched('xfa_filled_imm1344e.pdf')
IMM = [('"Please wait..."', (72, 702, 200, 721), 0.07), ('its first paragraph', (72, 655, 515, 682), 0.04),
       ('its second paragraph', (72, 615, 511, 642), 0.04), ('its third', (72, 588, 470, 602), 0.05),
       ('its trademark lines', (72, 549, 539, 576), 0.03)]
expect('form-xfa-imm1344', 'XFA, IMM 1344 (real): NeedsRendering; its PDF page is Adobe\'s "Please wait..." placeholder', imm,
       [(612, 792)], doc_flags=['xfa', 'xfa_dynamic'],
       probes=[probe(f'the placeholder: {w}', 0, frac(r, LETTER), DARK, lo=m) for w, r, m in IMM] +
              [probe('nothing right of its heading', 0, frac((220, 700, 576, 740), LETTER), DARK, hi=0.0005),
               probe('nothing below it', 0, frac((36, 36, 576, 540), LETTER), DARK, hi=0.0005)])

try:
    import logging
    from pypdf import PdfReader, PdfWriter
    from pypdf.generic import BooleanObject, NameObject
except ImportError:
    sys.exit('pypdf is needed for the encrypted and W-4 documents: pip install --require-hashes -r scripts/pdf-compat-requirements.txt')
logging.getLogger('pypdf').setLevel(logging.ERROR)


def plain():
    """Two pages to encrypt: text, a green fill and a magenta image (its
    stream decrypted too), then a blue fill."""
    img = zlib.compress(bytes([255, 0, 255]) * 16)
    o = {1: b'<< /Type /Catalog /Pages 2 0 R >>', 2: b'<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>', 4: HELV,
         3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> /XObject << /Im0 8 0 R >> >> /Contents 5 0 R >>',
         5: stream(b'0 g ' + text(72, 760, 'Encrypted: the owner password alone (or a user password)', 14) +
                   b'0 0.6 0 rg 72 600 200 100 re f q 200 0 0 100 320 600 cm /Im0 Do Q\n'),
         6: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 7 0 R >>',
         7: stream(b'0 g ' + text(72, 760, 'Page two', 14) + b'0 0 1 rg 72 600 200 100 re f\n'),
         8: b'<< /Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceRGB /BitsPerComponent 8 '
            b'/Filter /FlateDecode /Length %d >>\nstream\n' % len(img) + img + b'\nendstream'}
    return build(o, trailer=b'/Info << /Title (Encrypted test) >>')[0]


PLAIN = plain()
ENC_PROBES = [probe('page 1: the green fill', 0, frac((90, 620, 250, 680), A4), near(0, 153, 0), lo=0.9),
              probe('page 1: the magenta image', 0, frac((340, 620, 500, 680), A4), near(255, 0, 255), lo=0.9),
              probe('page 2: the blue fill', 1, frac((90, 620, 250, 680), A4), near(0, 0, 255), lo=0.9)]
for algo, user, name in (('RC4-40', '', 'enc-rc4-40-owner'), ('RC4-128', '', 'enc-rc4-128-owner'), ('AES-128', '', 'enc-aes-128-owner'),
                         ('AES-256', '', 'enc-aes-256-owner'), ('RC4-128', 'secret', 'enc-rc4-128-user'),
                         ('AES-256', 'secret', 'enc-aes-256-user')):
    w = PdfWriter(clone_from=io.BytesIO(PLAIN))
    w.encrypt(user_password=user, owner_password='owner', algorithm=algo)
    b = io.BytesIO()
    w.write(b)
    if user:
        expect(name, f'Encrypted, {algo}, a user password: refused, the password card', b.getvalue(), open_='doc:Password')
    else:
        expect(name, f'Encrypted, {algo}, the owner password only', b.getvalue(), [A4[2:]] * 2, probes=ENC_PROBES)

# The W-4, its first eight text fields filled; then the same with those
# fields' appearance streams removed (NeedAppearances).
W4 = fetched('fw4-2026.pdf')
r = PdfReader(io.BytesIO(W4))
txt = [k for k, v in (r.get_fields() or {}).items() if v.get('/FT') == '/Tx'][:8]
vals = {k: f'Value {i + 1}' for i, k in enumerate(txt)}


def field_name(a):
    d, parts = a, []
    for _ in range(16):
        if '/T' in d:
            parts.append(str(d['/T']))
        if '/Parent' not in d:
            break
        d = d['/Parent'].get_object()
    return '.'.join(reversed(parts))


for ap, name in ((True, 'form-w4-filled-ap'), (False, 'form-w4-filled-noap')):
    w = PdfWriter(clone_from=io.BytesIO(W4))
    af = w._root_object['/AcroForm']
    if '/XFA' in af:
        del af['/XFA']
    for page in w.pages:
        w.update_page_form_field_values(page, vals, auto_regenerate=False)
    boxes = []
    for i, page in enumerate(w.pages):
        mb = [float(v) for v in page.mediabox]
        for a in page.get('/Annots') or []:
            a = a.get_object()
            if field_name(a) not in vals:
                continue
            x0, y0, x1, y1 = [float(v) for v in a['/Rect']]
            # Inside the field, clear of its border.
            boxes.append((i, field_name(a), frac((min(x0, x1) + 2, min(y0, y1) + 2, max(x0, x1) - 2, max(y0, y1) - 2), mb)))
            if not ap and '/AP' in a:
                del a['/AP']
    if not ap:
        af[NameObject('/NeedAppearances')] = BooleanObject(True)
    b = io.BytesIO()
    w.write(b)
    sizes = [(round(float(p.mediabox.width), 2), round(float(p.mediabox.height), 2)) for p in w.pages]
    pf = [[] for _ in sizes]
    pf[0] = ['annot_unresolved'] if ap else ['annot_not_drawn', 'annot_unresolved']
    expect(name, 'IRS W-4 filled, appearances kept' if ap else 'IRS W-4 filled, appearances removed (NeedAppearances)', b.getvalue(),
           sizes, doc_flags=[] if ap else ['need_appearances'], page_flags=pf,
           probes=[probe(f'{f.split(".")[-1]} {"drawn" if ap else "not drawn"}', i, bx, INK, **({'lo': 0.01} if ap else {'hi': 0.002}))
                   for i, f, bx in boxes])

# ---- negative controls: each document's probes on a wrong render of the same thing ----------------


def each(name, on, what):
    control(what, name, on, [[i] for i in range(len(next(e for e in EXPECT if e['name'] == name)['probes']))])


each('form-filled-ap', 'form-filled-noap', 'the values drawn are not absent')
each('form-filled-noap', 'form-filled-ap', 'the values not drawn are not drawn')
control('the update, not the first revision', 'form-incremental', 'form-filled-ap',
        [where('form-incremental', lambda w: 'green' in w), where('form-incremental', lambda w: 'first revision' in w)])
each('annots-markup-ap', 'annots-markup-noap', 'the markup drawn is not absent')
each('annots-markup-noap', 'annots-markup-ap', 'the markup not drawn is not drawn')
each('geo-rotate-90', 'geo-rotate-270', '90 is not 270')
each('geo-rotate-270', 'geo-rotate-90', '270 is not 90')
each('geo-rotate-180', 'geo-mediabox-offset', '180 is not 0')
each('cjk-nonembedded', 'cjk-nonembedded-nofonts', 'the CJK drawn with faces is not blank')
each('cjk-nonembedded-nofonts', 'cjk-nonembedded', 'the CJK blank without faces is not drawn')
each('form-w4-filled-ap', 'form-w4-filled-noap', 'the W-4 values drawn are not absent')
each('form-w4-filled-noap', 'form-w4-filled-ap', 'the W-4 values not drawn are not drawn')
control('not a two-line placeholder', 'form-xfa-imm1344', 'xfa-dynamic',
        [where('form-xfa-imm1344', lambda w, k=k: w.endswith(k)) for k in ('second paragraph', 'its third', 'trademark lines')])
control('not a complete form page', 'form-xfa-imm1344', 'form-w4-filled-ap', [where('form-xfa-imm1344', lambda w: w == 'nothing below it')])

with open(os.path.join(OUT, 'expect.json'), 'w') as f:
    json.dump({'documents': EXPECT, 'controls': CONTROLS}, f, indent=1, ensure_ascii=False)
print(len(EXPECT), 'documents,', len(CONTROLS), 'controls')
