#!/usr/bin/env python3
"""Tests of G7's checker, `scripts/pdf-packaging.py`: Rust's tests and
mutants don't reach it, so it has its own.

    python3 scripts/pdf_packaging_test.py [-v]

`pins` is fed a small engine whose manifest, lock, metadata, dep-info and
NOTICE all agree with its record (it must pass), then each one wrong in one
way (it must fail, saying so). `cost` is fed complete evidence inside every
threshold, then evidence at each threshold (it passes) and past it, short,
malformed or missing (it fails). The real record is checked for its own
consistency. No build, no binary."""
import copy, importlib.util, json, math, os, sys, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('pdf_packaging', os.path.join(HERE, 'pdf-packaging.py'))
P = importlib.util.module_from_spec(spec)
spec.loader.exec_module(P)

REG = '/home/u/.cargo/registry/src/index.crates.io-x'


def record():
    return {
        'manifest': {'eng': {'version': '=1.0.0', 'default-features': False, 'features': ['b', 'a'], 'optional': True}},
        'adds': {
            'eng 1.0.0': {'checksum': 'c1', 'features': ['a', 'b']},
            'helper 2.0.0': {'checksum': 'c2', 'features': []},
            'mac 1.0.0': {'checksum': 'c3', 'features': [], 'proc-macro': True},
        },
        'changes': {'shared 1.0.0': ['x']},
        'compiled': {'eng 1.0.0': {'assets/font.pfb': 'lic', 'src/gen/table.rs': ['lic', 'facts']}},
        'notices': {
            'lic': {'marker': ['Lic (the font):', 'Copyright 2001 Lic'], 'why': 'its README'},
            'facts': {'marker': [], 'why': 'names and numbers'},
        },
    }


def manifest():
    return {'dependencies': {'eng': {'version': '=1.0.0', 'default-features': False, 'features': ['a', 'b'], 'optional': True}}}


def lock():
    return {'package': [{'name': 'eng', 'version': '1.0.0', 'checksum': 'c1'}, {'name': 'helper', 'version': '2.0.0', 'checksum': 'c2'},
                        {'name': 'mac', 'version': '1.0.0', 'checksum': 'c3'}, {'name': 'shared', 'version': '1.0.0', 'checksum': 's'},
                        {'name': 'synaps-desktop', 'version': '0.0.1'}]}


def meta(graph):
    """graph: key -> (features, [dependency keys], kind of each edge or None)."""
    ids = {k: f'id:{k}' for k in graph}
    packages = [{'id': ids[k], 'name': k.split(' ')[0], 'version': k.split(' ')[1],
                 'source': None if k.startswith('synaps-desktop ') else 'registry'} for k in graph]
    nodes = [{'id': ids[k], 'features': f, 'deps': [{'pkg': ids[d], 'dep_kinds': [{'kind': kind}]} for d, kind in deps]}
             for k, (f, deps) in graph.items()]
    return {'packages': packages, 'resolve': {'nodes': nodes}}


def graph_on():
    return {
        'synaps-desktop 0.0.1': (['pdf'], [('eng 1.0.0', None), ('shared 1.0.0', None), ('tool 1.0.0', 'dev')]),
        'eng 1.0.0': (['a', 'b'], [('helper 2.0.0', None), ('mac 1.0.0', None), ('shared 1.0.0', None)]),
        'helper 2.0.0': ([], []),
        'mac 1.0.0': ([], []),
        'shared 1.0.0': (['x', 'y'], []),
        'tool 1.0.0': ([], []),
    }


def graph_off():
    return {'synaps-desktop 0.0.1': ([], [('shared 1.0.0', None), ('tool 1.0.0', 'dev')]), 'shared 1.0.0': (['y'], []),
            'tool 1.0.0': ([], [])}


def dinfo(crate, files):
    deps = ' '.join(f'{REG}/{crate}/{f}' for f in files)
    return (f'{crate}.d', f'/t/deps/{crate}-h.d: {deps}\n\n/t/deps/lib{crate}-h.rlib: {deps}\n\n'
                          + ''.join(f'{REG}/{crate}/{f}:\n' for f in files) + '\n# env-dep:CARGO_PKG_NAME=x\n')


def infos():
    return [dinfo('eng-1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'src/../assets/font.pfb', 'src/../README.md']),
            dinfo('helper-2.0.0', ['src/lib.rs'])]


NOTICE = 'Things.\n\nLic (the font):\n\n  Copyright 2001 Lic\n'


class Pins(unittest.TestCase):
    def check(self, rec=None, man=None, lk=None, on=None, off=None, di=None, notice=NOTICE):
        return P.check_pins(rec or record(), man or manifest(), lk or lock(), meta(on or graph_on()), meta(off or graph_off()),
                            infos() if di is None else di, notice)

    def fails(self, what, **kw):
        misses = self.check(**kw)
        self.assertTrue(any(what in m for m in misses), f'no miss with {what!r}: {misses}')
        return misses

    def test_an_engine_that_agrees_with_its_record_passes(self):
        self.assertEqual(self.check(), [])

    def test_default_features_on_fail(self):
        m = manifest()
        del m['dependencies']['eng']['default-features']
        self.fails('manifest: eng', man=m)

    def test_a_feature_more_or_a_version_not_exact_fails(self):
        m = manifest()
        m['dependencies']['eng']['features'].append('c')
        self.fails('manifest: eng', man=m)
        m = manifest()
        m['dependencies']['eng']['version'] = '1.0.0'
        self.fails('manifest: eng', man=m)
        self.fails('manifest: eng is None', man={'dependencies': {}})

    def test_a_checksum_or_crate_not_in_the_lock_fails(self):
        lk = lock()
        lk['package'][1]['checksum'] = 'other'
        self.fails('Cargo.lock: helper 2.0.0 checksum other', lk=lk)
        lk = lock()
        del lk['package'][0]
        self.fails('Cargo.lock: no eng 1.0.0', lk=lk)

    def test_a_crate_the_feature_adds_not_recorded_fails(self):
        g = graph_on()
        g['extra 1.0.0'] = ([], [])
        g['helper 2.0.0'] = ([], [('extra 1.0.0', None)])
        self.fails('metadata: the feature adds extra 1.0.0, not recorded', on=g)

    def test_a_recorded_crate_the_feature_no_longer_adds_fails(self):
        g = graph_on()
        g['eng 1.0.0'] = (['a', 'b'], [('mac 1.0.0', None), ('shared 1.0.0', None)])
        del g['helper 2.0.0']
        self.fails('metadata: recorded helper 2.0.0, not added', on=g, di=[infos()[0]])

    def test_a_build_or_dev_dependency_is_not_one_the_feature_adds(self):
        g = graph_on()
        g['builder 1.0.0'] = ([], [])
        g['eng 1.0.0'] = (['a', 'b'], [('helper 2.0.0', None), ('mac 1.0.0', None), ('shared 1.0.0', None), ('builder 1.0.0', 'build')])
        self.assertEqual(self.check(on=g), [])

    def test_an_added_crates_features_not_recorded_fail(self):
        g = graph_on()
        g['helper 2.0.0'] = (['simd'], [])
        self.fails("metadata: helper 2.0.0 features ['simd'], recorded []", on=g)

    def test_a_feature_added_to_a_crate_already_in_the_desk_must_be_recorded(self):
        g = graph_on()
        g['shared 1.0.0'] = (['x', 'y', 'z'], [])
        self.fails("metadata: the feature adds features ['x', 'z'] to shared 1.0.0, recorded ['x']", on=g)
        g = graph_on()
        g['shared 1.0.0'] = (['y'], [])
        self.fails("metadata: the feature adds features [] to shared 1.0.0, recorded ['x']", on=g)

    def test_unreadable_metadata_fails(self):
        misses = P.check_metadata(record(), {'packages': [], 'resolve': {'nodes': []}}, meta(graph_off()))
        self.assertTrue(misses and misses[0].startswith('metadata: unreadable'), misses)

    def test_a_compiled_file_not_recorded_fails(self):
        di = [dinfo('eng-1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb', 'assets/new.icc']), infos()[1]]
        self.fails('eng 1.0.0: compiles assets/new.icc, not recorded', di=di)

    def test_build_output_and_files_elsewhere_must_be_recorded(self):
        files = ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb']
        name, text = dinfo('eng-1.0.0', files)
        text = text.replace(': ', ': /t/build/eng-0123456789abcdef/out/data.bin /elsewhere/x.txt ', 1)
        misses = self.check(di=[(name, text), infos()[1]])
        self.assertIn('eng 1.0.0: compiles OUT_DIR/data.bin, not recorded', misses)
        self.assertIn('eng 1.0.0: compiles /elsewhere/x.txt, not recorded', misses)

    def test_a_recorded_file_not_compiled_fails(self):
        di = [dinfo('eng-1.0.0', ['src/lib.rs', 'src/gen/table.rs']), infos()[1]]
        self.fails('eng 1.0.0: recorded assets/font.pfb, not compiled', di=di)
        di = [dinfo('eng-1.0.0', ['src/lib.rs', 'assets/font.pfb']), infos()[1]]
        self.fails('eng 1.0.0: recorded src/gen/table.rs, not compiled', di=di)

    def test_a_crate_with_no_dep_info_fails_but_a_proc_macro_needs_none(self):
        misses = self.fails('dep-info: none for helper 2.0.0', di=[infos()[0]])
        self.assertFalse(any('mac 1.0.0' in m for m in misses), misses)

    def test_docs_and_source_need_no_record(self):
        di = [dinfo('eng-1.0.0', ['src/lib.rs', 'src/more.rs', 'generated/tables.rs', 'src/gen/table.rs', 'assets/font.pfb', 'README.md']),
              infos()[1]]
        self.assertEqual(self.check(di=di), [])

    def test_compiled_files_recorded_for_a_crate_not_added_fail(self):
        r = record()
        r['compiled']['shared 1.0.0'] = {'x.bin': 'lic'}
        self.fails('record: compiled files for shared 1.0.0', rec=r)

    def test_an_undefined_notice_fails(self):
        r = record()
        r['compiled']['eng 1.0.0']['assets/font.pfb'] = 'nope'
        self.fails("names notice 'nope', not defined", rec=r)

    def test_a_marker_missing_from_notice_fails(self):
        self.fails("NOTICE: no 'Copyright 2001 Lic' (notice 'lic')", notice='Lic (the font):\n')
        self.fails("NOTICE: no 'Lic (the font):' (notice 'lic')", notice='Copyright 2001 Lic\n')

    def test_a_notice_saying_nothing_of_its_source_fails(self):
        r = record()
        r['notices']['facts']['why'] = ''
        self.fails("record: notice 'facts' says nothing", rec=r)

    def test_dep_info_paths_are_read_as_make_writes_them(self):
        text = '/t/a.d: /r/x\\ y.rs /r/./z/../b.rs\n\n/r/x\\ y.rs:\n# env-dep:K=V\n/t/liba.rlib: /r/c.rs\n'
        self.assertEqual(P.dep_paths(text), ['/r/x y.rs', '/r/b.rs', '/r/c.rs'])

    def test_the_table_names_every_compiled_file_and_the_misses(self):
        t = P.pins_table({**record(), 'manifest': {'hayro': {'version': '=1', 'features': ['a']}}}, ['m1'])
        self.assertIn('| eng 1.0.0 | assets/font.pfb | lic |', t)
        self.assertIn('| eng 1.0.0 | src/gen/table.rs | lic, facts |', t)
        self.assertIn('- m1', t)


class TheRecord(unittest.TestCase):
    """The real record, on its own: every name it uses defined, every crate
    pinned whole."""

    def setUp(self):
        with open(P.RECORD) as f:
            self.r = json.load(f)

    def test_every_added_crate_has_its_checksum_and_features(self):
        for k, v in self.r['adds'].items():
            self.assertRegex(v['checksum'], r'^[0-9a-f]{64}$', k)
            self.assertEqual(v['features'], sorted(v['features']), k)

    def test_every_compiled_file_is_an_added_crates_and_names_defined_notices(self):
        for k, files in self.r['compiled'].items():
            self.assertIn(k, self.r['adds'])
            for f, v in files.items():
                for n in P.notices_of(v):
                    self.assertIn(n, self.r['notices'], f'{k} {f}')

    def test_every_notice_says_where_it_comes_from(self):
        for n, e in self.r['notices'].items():
            self.assertTrue(e['why'], n)
            self.assertIsInstance(e['marker'], list, n)

    def test_hayro_is_pinned_exactly_with_its_defaults_off(self):
        h = self.r['manifest']['hayro']
        self.assertTrue(h['version'].startswith('='))
        self.assertIs(h['default-features'], False)
        self.assertEqual(sorted(h['features']), sorted(self.r['adds'][f"hayro {h['version'][1:]}"]['features']))


def quick(ms, n, rc=2):
    return [{'ms': ms, 'rc': rc} for _ in range(n)]


def run(n, start=10.0):
    return {'rc': 0, 'rows': [{'open': 'ok', 'rendered': 1, 'render_errors': [], 'start_ms': start} for _ in range(n)]}


def evidence():
    return {
        'runner': {'image': 'ubuntu24 1', 'cpus': 4, 'cpu': 'x', 'kernel': '6'},
        'size': {'off': {'bytes': 30_000_000, 'sections': {'.text': 20_000_000, '.rodata': 5_000_000}},
                 'on': {'bytes': 36_000_000, 'sections': {'.text': 24_000_000, '.rodata': 6_500_000}}},
        'process_start': {'off': quick(5.0, P.RUNS), 'on': quick(5.5, P.RUNS)},
        'helper_start': run(1 + P.RESPAWNS),
        'cold': {'dropped': 3 * P.COLD, 'off': quick(40.0, P.COLD), 'on': quick(60.0, P.COLD), 'helper': [run(1, 30.0) for _ in range(P.COLD)]},
    }


class Cost(unittest.TestCase):
    def misses(self, e):
        return P.check_cost(e)[0]

    def fails(self, e, what):
        m = self.misses(e)
        self.assertTrue(any(what in x for x in m), f'no miss with {what!r}: {m}')

    def test_complete_evidence_inside_every_threshold_passes(self):
        misses, got = P.check_cost(evidence())
        self.assertEqual(misses, [])
        self.assertEqual(got['size'], 6_000_000)
        self.assertAlmostEqual(got['process'], 0.5)
        self.assertEqual(got['helper'], (10.0, 10.0, 10.0))
        self.assertEqual(got['cold'], (40.0, 60.0, 30.0, 30.0))

    def test_the_size_at_its_threshold_passes_and_a_byte_past_fails(self):
        e = evidence()
        e['size']['on']['bytes'] = e['size']['off']['bytes'] + P.SIZE_DELTA_MAX
        self.assertEqual(self.misses(e), [])
        e['size']['on']['bytes'] += 1
        self.fails(e, f'size: the feature adds {P.SIZE_DELTA_MAX + 1} bytes')

    def test_a_size_or_its_sections_missing_fail(self):
        e = evidence()
        del e['size']['off']['bytes']
        self.fails(e, 'size: no byte count for the desk with the feature off')
        e = evidence()
        e['size']['on']['bytes'] = 0
        self.fails(e, 'size: no byte count for the desk with the feature on')
        e = evidence()
        e['size']['on']['sections'] = {}
        self.fails(e, 'size: no sections for the desk with the feature on')
        e = evidence()
        del e['size']
        self.fails(e, 'size: no byte count')

    def test_the_process_start_at_its_threshold_passes_and_past_fails(self):
        e = evidence()
        e['process_start']['on'] = quick(5.0 + P.PROCESS_START_DELTA_MAX_MS, P.RUNS)
        self.assertEqual(self.misses(e), [])
        e['process_start']['on'] = quick(5.01 + P.PROCESS_START_DELTA_MAX_MS, P.RUNS)
        self.fails(e, 'process start: the feature adds 5.01 ms')

    def test_the_process_start_is_judged_by_its_medians(self):
        e = evidence()
        # A few slow runs on, the median unmoved.
        e['process_start']['on'][:10] = quick(500.0, 10)
        self.assertEqual(self.misses(e), [])

    def test_process_runs_short_wrong_or_without_a_time_fail(self):
        e = evidence()
        e['process_start']['off'] = quick(5.0, P.RUNS - 1)
        self.fails(e, f'process start, the feature off: {P.RUNS - 1} runs, {P.RUNS} expected')
        e = evidence()
        e['process_start']['on'][3] = {'ms': 5.0, 'rc': 0}
        self.fails(e, 'process start, the feature on: 1 runs without a time or not exiting 2')
        e = evidence()
        e['process_start']['on'][3] = {'ms': math.nan, 'rc': 2}
        self.fails(e, 'process start, the feature on: 1 runs')
        e = evidence()
        e['process_start'] = {}
        self.fails(e, 'process start, the feature off: no runs')

    def test_the_helpers_start_at_its_thresholds_passes_and_past_fails(self):
        e = evidence()
        e['helper_start'] = run(1 + P.RESPAWNS, P.HELPER_START_MEDIAN_MAX_MS)
        self.assertEqual(self.misses(e), [])
        e['helper_start'] = run(1 + P.RESPAWNS, P.HELPER_START_MEDIAN_MAX_MS + 0.1)
        self.fails(e, 'helper start: median 50.1 ms')
        e = evidence()
        e['helper_start']['rows'][7]['start_ms'] = P.HELPER_START_MAX_MS
        self.assertEqual(self.misses(e), [])
        e['helper_start']['rows'][7]['start_ms'] = P.HELPER_START_MAX_MS + 0.1
        self.fails(e, 'helper start: one took 250.1 ms')

    def test_a_helper_run_short_failed_or_without_a_start_fails(self):
        e = evidence()
        e['helper_start'] = run(P.RESPAWNS)
        self.fails(e, f'helper start: {P.RESPAWNS} files reported, {P.RESPAWNS + 1} expected')
        e = evidence()
        e['helper_start']['rc'] = 1
        self.fails(e, 'helper start: the run exited 1')
        e = evidence()
        del e['helper_start']['rows'][4]['start_ms']
        self.fails(e, 'helper start: file 4 reports no start')
        e = evidence()
        e['helper_start']['rows'][4]['start_ms'] = 0
        self.fails(e, 'helper start: file 4 reports no start')
        e = evidence()
        e['helper_start']['rows'][2]['open'] = 'helper:deadline:open'
        self.fails(e, 'helper start: file 2 not opened and drawn')
        e = evidence()
        e['helper_start']['rows'][2]['render_errors'] = [[0, 'helper:gone:render']]
        self.fails(e, 'helper start: file 2 not opened and drawn')
        e = evidence()
        e['helper_start']['rows'][2]['rendered'] = 0
        self.fails(e, 'helper start: file 2 not opened and drawn')
        e = evidence()
        del e['helper_start']
        self.fails(e, 'helper start: the run exited None')

    def test_cold_starts_are_reported_not_judged(self):
        e = evidence()
        e['cold']['on'] = quick(5000.0, P.COLD)
        e['cold']['helper'] = [run(1, 4000.0) for _ in range(P.COLD)]
        self.assertEqual(self.misses(e), [])

    def test_cold_evidence_incomplete_fails(self):
        e = evidence()
        del e['cold']
        self.fails(e, 'cold: not measured')
        e = evidence()
        e['cold']['dropped'] -= 1
        self.fails(e, f'cold: the page cache dropped {3 * P.COLD - 1} times')
        e = evidence()
        e['cold']['off'] = quick(40.0, P.COLD - 1)
        self.fails(e, 'cold process start, the feature off')
        e = evidence()
        e['cold']['helper'][3] = run(1, 0)
        self.fails(e, 'cold helper start 3: file 0 reports no start')
        e = evidence()
        e['cold']['helper'] = e['cold']['helper'][:-1]
        self.fails(e, f'cold helper start: {P.COLD - 1} runs')

    def test_the_table_reports_each_measure_and_the_sections_moved(self):
        e = evidence()
        misses, got = P.check_cost(e)
        t = P.cost_table(e, misses, got)
        self.assertIn('+6,000,000 B', t)
        self.assertIn('| .text | 20,000,000 | 24,000,000 | +4,000,000 |', t)
        self.assertIn('10.0 / 10.0 ms', t)
        self.assertIn('ok: within every proposed threshold', t)
        # Partial evidence still makes a table, with its misses.
        e = evidence()
        del e['helper_start']
        misses, got = P.check_cost(e)
        self.assertIn('**Misses (1):**', P.cost_table(e, misses, got))

    def test_the_measured_page_is_a_well_formed_pdf(self):
        pdf = P.one_page_pdf()
        self.assertTrue(pdf.startswith(b'%PDF-1.7\n') and pdf.endswith(b'%%EOF\n'))
        start = int(pdf.rsplit(b'startxref\n', 1)[1].split(b'\n')[0])
        self.assertTrue(pdf[start:].startswith(b'xref\n0 6\n'))
        offsets = [int(x.split()[0]) for x in pdf[start:].split(b'\n')[3:8]]
        for i, o in enumerate(offsets, 1):
            self.assertTrue(pdf[o:].startswith(b'%d 0 obj\n' % i), i)


if __name__ == '__main__':
    unittest.main()
