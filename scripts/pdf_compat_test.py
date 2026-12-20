#!/usr/bin/env python3
"""Tests of G6's oracle: `scripts/pdf-compat.py` (the checker) and the
probes `scripts/pdf_compat.py` writes; and of G1's CJK check
(`scripts/pdf-survival.py`). Rust's tests and mutants don't reach them, so
they have their own.

    python3 scripts/pdf_compat_test.py [-v]

The checker is fed evidence that is complete and right (it must pass), then
the same evidence with one thing missing, short, malformed or of the wrong
size (it must fail). The probes are fed synthetic renders that are wrong in
one way the review named (a mode drawn as Normal, only the legend drawn, a
soft mask that steps, ink scattered over a page): they must miss.

PDF_COMPAT_CHECKER names another checker; PDF_COMPAT_SET a set already
made (else one is made here, with this Python: it needs
`scripts/pdf-compat-requirements.txt`; PDF_COMPAT_CACHE is its cache)."""
import importlib.util, json, math, os, shutil, subprocess, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))


def load_checker():
    path = os.environ.get('PDF_COMPAT_CHECKER') or os.path.join(HERE, 'pdf-compat.py')
    spec = importlib.util.spec_from_file_location('pdf_compat_checker', path)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


C = load_checker()


def load_survival():
    spec = importlib.util.spec_from_file_location('pdf_survival_checker', os.path.join(HERE, 'pdf-survival.py'))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m
WHITE = (255, 255, 255)
RED = (230, 20, 20)


def image(w, h, fill=WHITE):
    px = bytearray(bytes((*fill, 255)) * (w * h))
    return [w, h, px]


def rect(img, box):
    """The pixels `share` reads for `box`."""
    w, h, _ = img
    x0, x1 = max(0, int(box[0] * w)), min(w, max(int(box[0] * w) + 1, round(box[2] * w)))
    y0, y1 = max(0, int(box[1] * h)), min(h, max(int(box[1] * h) + 1, round(box[3] * h)))
    return x0, y0, x1, y1


def paint(img, box, rgb):
    w, _, px = img
    x0, y0, x1, y1 = rect(img, box)
    for y in range(y0, y1):
        px[(y * w + x0) * 4:(y * w + x1) * 4] = bytes((*rgb, 255)) * (x1 - x0)


def pam(img):
    w, h, px = img
    return b'P7\nWIDTH %d\nHEIGHT %d\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n' % (w, h) + bytes(px)


def frozen(img):
    return (img[0], img[1], bytes(img[2]))


def misses(probes, img):
    """The probes that miss on `img`."""
    out = []
    for p in probes:
        s, _ = C.share(frozen(img), p['box'], p['rgb'])
        if ('min' in p and s < p['min']) or ('max' in p and s > p['max']):
            out.append(p['what'])
    return out


# ---- the checker ------------------------------------------------------------------------------

NOTE = "This form has filled-in values or notes the viewer can't draw"
SQUARE = [0.2, 0.2, 0.4, 0.6]


class Checker(unittest.TestCase):
    """One document of two pages (100 x 50 and 50 x 100 points, so rasters
    of 200 x 100 and 100 x 200), a probe on its first page's red square, the
    second page's flag; its report and its PAMs."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix='pdf-compat-test-')
        self.e = {'name': 'doc', 'row': 'a test', 'fonts': True, 'open': 'ok', 'control': False,
                  'sizes': [[100, 50], [50, 100]], 'doc_flags': [], 'page_flags': [[], ['annot_not_drawn']],
                  'banners': [], 'lines': [None, NOTE],
                  'probes': [{'what': 'the red square', 'page': 0, 'box': SQUARE, 'rgb': [[200, 255], [0, 60], [0, 60]], 'min': 0.8}]}
        self.r = {'file': '/set/doc.pdf', 'open': 'ok', 'pages': 2, 'sizes': [[100.0, 50.0], [50.0, 100.0]], 'doc_flags': 0,
                  'page_flags': [0, 1 << 7], 'render_errors': [], 'rendered': 2, 'rasters': [[200, 100], [100, 200]],
                  'shown': {'banners': [], 'pages': [None, NOTE]}}
        self.write(0, 200, 100)
        self.write(1, 100, 200)

    def tearDown(self):
        shutil.rmtree(self.dir)

    def write(self, page, w, h, data=None):
        img = image(w, h)
        if page == 0:
            paint(img, SQUARE, RED)
        with open(os.path.join(self.dir, f'doc.p{page}.pam'), 'wb') as f:
            f.write(pam(img) if data is None else data(pam(img)))

    def misses(self):
        return C.check(self.e, self.r, self.dir)[0]

    def fails(self, why):
        m = self.misses()
        self.assertTrue(m, f'{why}: passed')

    def test_complete_right_evidence_passes(self):
        self.assertEqual(self.misses(), [])

    def test_the_wrong_outcome_fails(self):
        self.r['open'] = 'doc:Password'
        self.fails('the wrong outcome')

    def test_no_rasters_array_fails(self):
        del self.r['rasters']
        self.fails('no rasters')

    def test_an_empty_rasters_array_fails(self):
        self.r['rasters'] = []
        self.fails('empty rasters')

    def test_a_short_rasters_array_fails(self):
        self.r['rasters'] = [[200, 100]]
        self.fails('one raster for two pages')

    def test_a_page_with_no_raster_fails(self):
        self.r['rasters'] = [[200, 100], None]
        self.fails('a null raster')

    def test_rasters_at_the_wrong_scale_fail(self):
        # Half the scale asked for: the right shape, and PAMs that agree.
        self.r['rasters'] = [[100, 50], [50, 100]]
        self.write(0, 100, 50)
        self.write(1, 50, 100)
        self.fails('rasters at half the scale')

    def test_a_raster_past_the_box_fails(self):
        self.e['sizes'] = self.r['sizes'] = [[100.0, 50.0], [50.0, 2000.0]]
        self.r['rasters'] = [[200, 100], [100, 4000]]
        self.write(1, 100, 4000)
        self.fails('a raster taller than the box')

    def test_a_short_size_pair_fails(self):
        self.r['sizes'] = [[100.0], [50.0, 100.0]]
        self.fails('a size with one side')

    def test_a_missing_size_fails(self):
        self.r['sizes'] = [[100.0, 50.0]]
        self.fails('one size for two pages')

    def test_a_size_that_is_not_finite_fails(self):
        self.r['sizes'] = [[math.nan, 50.0], [50.0, 100.0]]
        self.fails('a NaN side')

    def test_a_missing_pages_count_fails(self):
        del self.r['pages']
        self.fails('no page count')

    def test_no_pam_for_a_page_with_no_probes_fails(self):
        os.remove(os.path.join(self.dir, 'doc.p1.pam'))
        self.fails('no PAM for page 1')

    def test_a_pam_smaller_than_its_raster_fails(self):
        self.write(0, 199, 100)
        self.fails('a PAM a pixel narrower than its raster')

    def test_a_truncated_pam_fails(self):
        self.write(1, 100, 200, lambda d: d[:-4])
        self.fails('a PAM a pixel short')

    def test_a_pam_of_three_channels_fails(self):
        self.write(1, 100, 200, lambda d: d.replace(b'DEPTH 4', b'DEPTH 3'))
        self.fails('a PAM of depth 3')

    def test_short_page_flags_fail(self):
        self.r['page_flags'] = [0]
        self.fails('one flags word for two pages')

    def test_a_null_page_flags_word_fails(self):
        self.r['page_flags'] = [0, None]
        self.fails('a null flags word')

    def test_a_page_not_rendered_fails(self):
        self.r['rendered'] = 1
        self.fails('one page rendered of two')

    def test_no_render_errors_field_fails(self):
        del self.r['render_errors']
        self.fails('no render errors field')

    def test_a_refused_document_reporting_rasters_fails(self):
        e = {'name': 'doc', 'row': 'x', 'fonts': True, 'open': 'doc:Password', 'control': False, 'card': 'This PDF is password-protected'}
        r = {'file': '/set/doc.pdf', 'open': 'doc:Password', 'shown': {'card': 'This PDF is password-protected'}, 'rasters': [[200, 100]]}
        self.assertTrue(C.check(e, r, self.dir)[0])
        del r['rasters']
        self.assertEqual(C.check(e, r, self.dir)[0], [])

    # ---- the whole run: one report for each document, no other report or PAM -----------------

    def run_all(self, rows, docs=None, controls=()):
        docs = [self.e] if docs is None else docs
        return C.check_all(docs, list(controls), rows, {e['name']: self.dir for e in docs})[0]

    def test_a_run_whose_misses_are_only_the_inventory_has_no_other(self):
        self.assertEqual([m for m in self.run_all([self.r]) if 'inventory' not in m], [])

    def test_a_run_with_no_report_for_a_document_fails(self):
        self.assertTrue([m for m in self.run_all([]) if 'reports' in m])

    def test_a_run_with_two_reports_for_a_document_fails(self):
        self.assertTrue([m for m in self.run_all([self.r, dict(self.r)]) if 'reports' in m])

    def test_a_run_with_a_report_for_no_document_fails(self):
        self.assertTrue([m for m in self.run_all([self.r, dict(self.r, file='/set/other.pdf')]) if 'no expected' in m])

    def test_a_run_with_a_stray_pam_fails(self):
        with open(os.path.join(self.dir, 'doc.p2.pam'), 'wb') as f:
            f.write(pam(image(2, 2)))
        self.assertTrue([m for m in self.run_all([self.r]) if 'no page accounts for' in m])

    def test_an_empty_set_fails(self):
        self.assertTrue(C.check_all([], [], [], {})[0])

    def test_a_set_missing_an_inventory_document_fails(self):
        docs = [{'name': n, 'open': 'ok', 'sizes': [[1, 1]] * k} if k else {'name': n, 'open': 'doc:Password'}
                for n, k in C.INVENTORY.items()]
        self.assertEqual(C.inventory_misses(docs), [])
        self.assertTrue(C.inventory_misses(docs[1:]))
        self.assertTrue(C.inventory_misses(docs + [docs[0]]))

    def test_a_set_with_a_page_count_not_the_inventorys_fails(self):
        docs = [{'name': n, 'open': 'ok', 'sizes': [[1, 1]] * k} if k else {'name': n, 'open': 'doc:Password'}
                for n, k in C.INVENTORY.items()]
        docs[0] = dict(docs[0], sizes=docs[0]['sizes'] * 2)
        self.assertTrue(C.inventory_misses(docs))

    # ---- controls: a probe fed a wrong render must miss ----------------------------------------

    def test_a_control_whose_probes_still_pass_fails(self):
        c = {'what': 'w', 'probes_of': 'doc', 'on': 'doc', 'groups': [[0]]}
        # The "wrong" render has the red square too: the probe can't tell.
        same = image(200, 100)
        paint(same, SQUARE, RED)
        self.assertTrue(C.check_control(c, {'doc': self.e}, {('doc', 0): frozen(same)})[0])
        # A white one: the probe misses, so the control passes.
        self.assertEqual(C.check_control(c, {'doc': self.e}, {('doc', 0): frozen(image(200, 100))})[0], [])

    def test_a_control_with_no_raster_fails(self):
        c = {'what': 'w', 'probes_of': 'doc', 'on': 'doc', 'groups': [[0]]}
        self.assertTrue(C.check_control(c, {'doc': self.e}, {})[0])


# ---- the probes ------------------------------------------------------------------------------

SET = None


def the_set():
    global SET
    if SET is None:
        d = os.environ.get('PDF_COMPAT_SET')
        if not d:
            d = tempfile.mkdtemp(prefix='pdf-compat-set-')
            cache = os.environ.get('PDF_COMPAT_CACHE')
            subprocess.run([sys.executable, os.path.join(HERE, 'pdf_compat.py'), d] + ([f'--cache={cache}'] if cache else []),
                           check=True, stdout=subprocess.DEVNULL)
        with open(os.path.join(d, 'expect.json')) as f:
            spec = json.load(f)
        SET = {e['name']: e for e in (spec['documents'] if isinstance(spec, dict) else spec)}
    return SET


MODES = ['Normal', 'Multiply', 'Screen', 'Overlay', 'Darken', 'Lighten', 'ColorDodge', 'ColorBurn', 'HardLight', 'SoftLight',
         'Difference', 'Exclusion', 'Hue', 'Saturation', 'Color', 'Luminosity']


def letter():
    return image(1224, 1584)


def centre(rgb):
    return tuple((lo + hi) // 2 for lo, hi in rgb)


class Probes(unittest.TestCase):

    def test_the_set_made_here_is_the_inventory(self):
        self.assertEqual(C.inventory_misses(list(the_set().values())), [])

    def mode_probes(self, m):
        return [p for p in the_set()['tr-blend-modes']['probes'] if p['what'].startswith(m + ' over ')]

    def test_every_blend_mode_is_probed_and_none_passes_as_normal(self):
        # Every probed box painted as Normal paints it (the orange itself).
        bad = []
        for m in MODES:
            ps = self.mode_probes(m)
            img = letter()
            for p in ps:
                paint(img, p['box'], (255, 153, 26))
            if not ps:
                bad.append(f'{m}: no probe')
            elif (m == 'Normal') == bool(misses(ps, img)):
                bad.append(f'{m}: Normal\'s colour {"misses" if m == "Normal" else "passes"}')
        self.assertEqual(bad, [])

    def test_every_blend_mode_rejects_every_other_modes_colours(self):
        for m in MODES:
            for o in MODES:
                img = letter()
                for p, q in zip(self.mode_probes(m), self.mode_probes(o)):
                    paint(img, p['box'], tuple(q['rgb_at']))
                got = misses(self.mode_probes(m), img)
                if m == o:
                    self.assertEqual(got, [], m)
                else:
                    self.assertTrue(got, f'{m}: passes {o}')

    def test_the_bar_chart_is_more_than_its_legend(self):
        # Only the legend and the pie drawn, every other probe box white.
        e = the_set()['chart-colour-key']
        imgs = [image(1224, 864), image(1224, 864)]
        for p in e['probes']:
            if p['what'].startswith(('legend', 'wedge')):
                paint(imgs[p['page']], p['box'], centre(p['rgb']))
        got = [w for k in (0, 1) for w in misses([p for p in e['probes'] if p['page'] == k], imgs[k])]
        self.assertTrue([w for w in got if w.startswith('bar ')], 'no bar probe missed')

    def test_a_soft_mask_that_steps_does_not_pass_as_a_fade(self):
        # Each soft-mask box as a step at the middle paints it: the blue
        # under it on the left half, the orange on the right.
        e = the_set()['tr-groups']
        ps = [p for p in e['probes'] if p['what'].startswith('soft mask')]
        img = letter()
        for p in ps:
            t = ((p['box'][0] + p['box'][2]) / 2 * 612 - 40) / 180
            paint(img, p['box'], (51, 51, 204) if t < 0.5 else (255, 77, 0))
        self.assertTrue(misses(ps, img), 'a step passes')

    def test_ink_scattered_over_a_page_is_not_the_xfa_placeholder(self):
        # One pixel in a hundred black, all over the page.
        img = letter()
        w, h, px = img
        for y in range(0, h):
            for x in range((y * 37) % 10, w, 10):
                if (x // 10 + y) % 10 == 0:
                    px[(y * w + x) * 4:(y * w + x) * 4 + 3] = b'\0\0\0'
        self.assertTrue(misses(the_set()['form-xfa-imm1344']['probes'], img), 'speckles pass')

    def test_a_white_page_fails_every_probe_for_a_colour_not_white(self):
        for e in the_set().values():
            for p in e.get('probes', []):
                white_ok = all(lo <= 255 <= hi for lo, hi in p['rgb'])
                if 'min' in p and not white_ok:
                    self.assertEqual(misses([p], letter()), [p['what']], (e['name'], p['what']))

    def test_every_probe_passes_its_own_colour(self):
        # The oracle is satisfiable: each box painted its range's centre
        # (white for a probe that something must not be there).
        for e in the_set().values():
            for p in e.get('probes', []):
                img = image(1224, 1584)
                if 'min' in p:
                    paint(img, p['box'], centre(p['rgb']))
                self.assertEqual(misses([p], img), [], (e['name'], p['what']))


# ---- G1's non-embedded Japanese document ----------------------------------------------------------


class SurvivalCjk(unittest.TestCase):
    S = load_survival()

    def row(self, flags, **more):
        return {'file': 'ok-cjk-not-embedded.pdf', 'open': 'ok', 'rendered': 1, 'render_errors': [], 'pixel_flags': flags, **more}

    def test_with_no_fonts_it_must_warn_alone(self):
        m = self.S.cjk_misses
        self.assertEqual(m(self.row(1), False), [])
        self.assertTrue(m(self.row(1 << 9), False))
        self.assertTrue(m(self.row(1 | 1 << 9), False))
        self.assertTrue(m(self.row(0), False))

    def test_with_the_systems_fonts_it_must_warn_or_substitute(self):
        m = self.S.cjk_misses
        self.assertEqual(m(self.row(1), None), [])
        self.assertEqual(m(self.row(1 << 9), None), [])
        self.assertTrue(m(self.row(0), None))
        self.assertTrue(m(self.row(1 | 1 << 9), None))

    def test_no_report_or_no_render_fails(self):
        m = self.S.cjk_misses
        self.assertTrue(m(None, False))
        self.assertTrue(m(self.row(1, rendered=0), False))
        self.assertTrue(m(self.row(1, open='doc:Invalid'), None))
        self.assertTrue(m(self.row(None), None))


if __name__ == '__main__':
    unittest.main()
