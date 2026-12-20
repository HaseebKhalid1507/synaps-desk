#!/usr/bin/env python3
"""Tests of G7's checker, `scripts/pdf-packaging.py`: Rust's tests and
mutants don't reach it, so it has its own.

    python3 scripts/pdf_packaging_test.py [-v]

`pins` is fed a small engine whose manifest, lock, metadata, dep-info and
NOTICE all agree with its record (it must pass), then each one wrong in one
way (it must fail, saying so); the build's JSON is read as cargo writes it,
in either layout of the build directory; and the command itself is run on a
build directory that isn't target/release/deps, and on missing evidence (it
must fail, saying what is missing, with no traceback). `package` assembles
and checks a small engine's package, then each file of it missing, extra or
changed, and licences that aren't whole. `cost` is fed complete evidence
inside every threshold, then evidence at each threshold (it passes) and
past it, short, malformed or missing (it fails). The real record and NOTICE
are checked for their own consistency. No build, no binary."""
import copy, hashlib, importlib.util, json, math, os, shutil, subprocess, sys, tarfile, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, 'pdf-packaging.py')
spec = importlib.util.spec_from_file_location('pdf_packaging', SCRIPT)
P = importlib.util.module_from_spec(spec)
spec.loader.exec_module(P)

REG = '/home/u/.cargo/registry/src/index.crates.io-x'
LIC_TEXT = ('Copyright 2001 Lic. Redistribution and use in source and binary forms, with or without modification, '
            'are permitted provided that the following conditions are met: Redistributions of source code must retain '
            'the above copyright notice, this list of conditions and the following disclaimer. Redistributions in '
            'binary form must reproduce the above copyright notice, this list of conditions and the following '
            'disclaimer in the documentation and/or other materials provided with the distribution. Neither the name '
            'of Lic nor the names of its contributors may be used to endorse or promote products derived from this '
            'software without specific prior written permission. THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS '
            'AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE '
            'IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT '
            'SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DAMAGES, EVEN IF ADVISED OF THE '
            'POSSIBILITY OF SUCH DAMAGE.')
ATTRIBUTION = 'Based on source code originally developed in the Old project. Copyright (c) 2002-2007, old.org'
MIT_TEXT = ('Copyright (c) 2019 Someone\n\nPermission is hereby granted, free of charge, to any person obtaining a copy '
            'of this software.\n\nThe above copyright notice and this permission notice shall be included in all\n'
            'copies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF '
            'ANY KIND.\n')
APACHE_TEXT = ('Apache License\n  Version 2.0, January 2004\n\nTERMS AND CONDITIONS FOR USE, REPRODUCTION, AND '
               'DISTRIBUTION\n\n4. Redistribution. ...\n\n7. Disclaimer of Warranty. ...\n\nEND OF TERMS AND CONDITIONS\n')


# Each licence `lacks` knows, whole, and a part to cut from it.
LICENCES = {
    'MIT': (MIT_TEXT.replace('“AS IS”', "'AS IS'"), 'shall be included'),
    'Apache-2.0': (APACHE_TEXT, 'END OF TERMS'),
    'BSD-3-Clause': (LIC_TEXT, 'Neither the name'),
    'BSD-2-Clause': (LIC_TEXT.replace('Neither the name of Lic nor the names of its contributors may be used to endorse or promote '
                                      'products derived from this software without specific prior written permission. ', ''),
                     'Redistributions in binary form'),
    'ISC': ('Copyright (c) 2020 A\n\nPermission to use, copy, modify, and distribute this software for any purpose with or without '
            'fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.\n\n'
            'THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES ...', 'appear in all copies'),
    '0BSD': ('Copyright (C) 2020 A\n\nPermission to use, copy, modify, and/or distribute this software for any purpose with or '
             'without fee is hereby granted.\n\nTHE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES ...',
             'AUTHOR DISCLAIMS'),
    'Zlib': ('(C) 2024 A\n\nThis software is provided \'as-is\', without any express or implied\nwarranty.\n\nPermission is '
             'granted to anyone to use this software for any purpose, including commercial applications, and to alter it and '
             'redistribute it freely, subject to the following restrictions:\n\n1. The origin of this software must not be '
             'misrepresented; ...\n3. This notice may not be removed or altered from any source distribution.',
             'must not be misrepresented'),
    'Unicode-3.0': ('UNICODE LICENSE V3\n\nCOPYRIGHT AND PERMISSION NOTICE\n\nCopyright © 1991-2023 Unicode, Inc.\n\nPermission is '
                    'hereby granted, free of charge, to any person obtaining a copy of data files and any associated '
                    'documentation ...\n\nTHE DATA FILES AND SOFTWARE ARE PROVIDED "AS IS" ...', 'UNICODE LICENSE V3'),
    'Unlicense': ('This is free and unencumbered software released into the public domain.\n\nTHE SOFTWARE IS PROVIDED "AS IS", '
                  'WITHOUT WARRANTY OF ANY KIND ...', 'public domain'),
    'CC0-1.0': ('Creative Commons Legal Code\n\nCC0 1.0 Universal\n\n... 2. Waiver. ... 4. Limitations and Disclaimers. ...',
                '2. Waiver.'),
    'BSL-1.0': ('Boost Software License - Version 1.0 - August 17th, 2003\n\nPermission is hereby granted, free of charge, to any '
                'person or organization obtaining a copy of the software and accompanying documentation covered by this license '
                '...\n\nTHE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND ...', 'person or organization'),
    'MPL-2.0': ('Mozilla Public License Version 2.0\n==================================\n\n1. Definitions\n...\n6. Disclaimer of '
                'Warranty\n...\nExhibit A - Source Code Form License Notice\n...', 'Exhibit A'),
}


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def record():
    return {
        'manifest': {'eng': {'version': '=1.0.0', 'default-features': False, 'features': ['b', 'a'], 'optional': True}},
        'adds': {
            'eng 1.0.0': {'checksum': 'c1', 'features': ['a', 'b'], 'licence': 'Apache-2.0 OR MIT'},
            'helper 2.0.0': {'checksum': 'c2', 'features': [], 'licence': 'BSD-3-Clause AND MIT'},
            'mac 1.0.0': {'checksum': 'c3', 'features': [], 'proc-macro': True, 'licence': 'MIT/Apache-2.0'},
        },
        'changes': {'shared 1.0.0': ['x']},
        'compiled': {'eng 1.0.0': {'assets/font.pfb': 'lic', 'src/gen/table.rs': ['lic', 'old', 'facts']}},
        'notices': {
            'lic': {'licence': 'BSD-3-Clause', 'why': 'its README', 'text': ['Lic (the font):', LIC_TEXT]},
            'old': {'licence': 'Apache-2.0', 'why': 'its NOTICE', 'text': ['Old (its NOTICE):', ATTRIBUTION]},
            'facts': {'licence': 'none', 'why': 'names and numbers', 'text': []},
        },
        'licences': {
            'eng 1.0.0': {'LICENSE-APACHE': sha(APACHE_TEXT), 'LICENSE-MIT': sha(MIT_TEXT)},
            'helper 2.0.0': {'LICENSE': {'sha256': sha(LIC_TEXT), 'from': 'vendor/helper/LICENSE', 'why': 'none in its archive'},
                             'LICENSE.MIT': sha(MIT_TEXT)},
            'mac 1.0.0': {'LICENSE-MIT': sha(MIT_TEXT)},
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


def dtext(crate_dir, files, out='/t/build/eng/0123456789abcdef/out'):
    deps = ' '.join(f'{crate_dir}/{f}' for f in files)
    return (f'{out}/eng-h.d: {deps}\n\n{out}/libeng-h.rlib: {deps}\n\n'
            + ''.join(f'{crate_dir}/{f}:\n' for f in files) + '\n# env-dep:CARGO_PKG_NAME=x\n')


def dinfo(k, files):
    crate_dir = f"{REG}/{k.replace(' ', '-')}"
    return (k, crate_dir, dtext(crate_dir, files))


def infos():
    return [dinfo('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'src/../assets/font.pfb', 'src/../README.md']),
            dinfo('helper 2.0.0', ['src/lib.rs'])]


NOTICE = f'Things.\n\nLic (the font):\n\n  {LIC_TEXT}\n\nOld (its NOTICE):\n\n  {ATTRIBUTION}\n'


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
        di = [dinfo('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb', 'assets/new.icc']), infos()[1]]
        self.fails('eng 1.0.0: compiles assets/new.icc, not recorded', di=di)

    def test_build_output_in_either_layout_and_files_elsewhere_must_be_recorded(self):
        k, d, text = dinfo('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb'])
        text = text.replace(': ', ': /t/build/eng/0123456789abcdef/out/new.bin /t/deps/../build/eng-0123456789abcdef/out/old.bin '
                            '/elsewhere/x.txt ', 1)
        misses = self.check(di=[(k, d, text), infos()[1]])
        self.assertIn('eng 1.0.0: compiles OUT_DIR/new.bin, not recorded', misses)
        self.assertIn('eng 1.0.0: compiles OUT_DIR/old.bin, not recorded', misses)
        self.assertIn('eng 1.0.0: compiles /elsewhere/x.txt, not recorded', misses)

    def test_another_crates_file_is_not_this_crates(self):
        k, d, text = dinfo('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb'])
        text = text.replace(': ', f': {REG}/eng-1.0.0-fork/assets/x.bin ', 1)
        self.fails(f'eng 1.0.0: compiles {REG}/eng-1.0.0-fork/assets/x.bin, not recorded', di=[(k, d, text), infos()[1]])

    def test_a_recorded_file_not_compiled_fails(self):
        di = [dinfo('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs']), infos()[1]]
        self.fails('eng 1.0.0: recorded assets/font.pfb, not compiled', di=di)
        di = [dinfo('eng 1.0.0', ['src/lib.rs', 'assets/font.pfb']), infos()[1]]
        self.fails('eng 1.0.0: recorded src/gen/table.rs, not compiled', di=di)

    def test_a_crate_with_no_dep_info_fails_but_a_proc_macro_needs_none(self):
        misses = self.fails('dep-info: none for helper 2.0.0', di=[infos()[0]])
        self.assertFalse(any('mac 1.0.0' in m for m in misses), misses)

    def test_a_crate_recorded_as_not_built_must_not_be_compiled_and_say_why(self):
        r = record()
        r['adds']['helper 2.0.0'].update({'built': False, 'not-built': 'a weak optional feature only'})
        self.assertEqual(self.check(rec=r, di=[infos()[0]]), [])
        self.fails('dep-info: helper 2.0.0 is compiled, recorded as not built', rec=r)
        del r['adds']['helper 2.0.0']['not-built']
        self.fails('record: helper 2.0.0 recorded as not built, saying nothing of why', rec=r, di=[infos()[0]])

    def test_a_crates_units_are_read_together(self):
        a = dinfo('eng 1.0.0', ['src/lib.rs', 'assets/font.pfb'])
        b = dinfo('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs'])
        self.assertEqual(self.check(di=[a, b, infos()[1]]), [])

    def test_docs_and_source_need_no_record(self):
        di = [dinfo('eng 1.0.0', ['src/lib.rs', 'src/more.rs', 'generated/tables.rs', 'src/gen/table.rs', 'assets/font.pfb', 'README.md']),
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

    def test_a_notice_saying_nothing_of_its_source_fails(self):
        r = record()
        r['notices']['facts']['why'] = ''
        self.fails("record: notice 'facts' says nothing", rec=r)

    def test_notice_text_is_compared_whatever_its_wrapping_and_indent(self):
        wrapped = NOTICE.replace('Lic (the font):', 'Lic (the\nfont):').replace(' conditions ', '\n      conditions ')
        self.assertEqual(self.check(notice=wrapped.replace('"AS IS"', '“AS IS”')), [])

    def test_a_notice_missing_a_condition_fails(self):
        cut = 'Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following ' \
              'disclaimer in the documentation and/or other materials provided with the distribution. '
        self.assertIn(cut, NOTICE)
        self.fails("NOTICE: notice 'lic' lacks 'Copyright 2001 Lic.", notice=NOTICE.replace(cut, ''))

    def test_a_notice_missing_its_disclaimer_fails(self):
        i = NOTICE.index('THIS SOFTWARE IS PROVIDED')
        j = NOTICE.index('SUCH DAMAGE.') + len('SUCH DAMAGE.')
        self.fails("NOTICE: notice 'lic' lacks", notice=NOTICE[:i] + NOTICE[j:])

    def test_a_notice_missing_an_attribution_fails(self):
        self.fails("NOTICE: notice 'old' lacks 'Based on source code", notice=NOTICE.replace('Copyright (c) 2002-2007, old.org', ''))

    def test_a_heading_and_copyright_alone_fail(self):
        self.fails("NOTICE: notice 'lic' lacks", notice='Lic (the font):\n\n  Copyright 2001 Lic.\n\nOld (its NOTICE):\n\n' + ATTRIBUTION)
        self.fails("NOTICE: notice 'lic' lacks 'Lic (the font):'", notice=NOTICE.replace('Lic (the font):', ''))

    def test_a_bsd_notice_whose_recorded_text_is_not_the_whole_licence_fails(self):
        for part, cut in [('condition 2', 'Redistributions in binary form must'), ('condition 3', 'Neither the name'),
                          ('the disclaimer', 'IN NO EVENT'), ('the grant', 'Redistribution and use')]:
            r = record()
            r['notices']['lic']['text'] = ['Lic (the font):', LIC_TEXT.replace(cut, 'X')]
            self.fails(f"record: notice 'lic''s text is not the whole BSD-3-Clause licence: no {part}", rec=r)
        r = record()
        r['notices']['lic']['text'] = ['Lic (the font):', 'Copyright 2001 Lic.']
        self.fails("record: notice 'lic''s text is not the whole BSD-3-Clause licence: no the grant", rec=r)

    def test_a_notice_without_text_fails(self):
        r = record()
        del r['notices']['old']['text']
        self.fails("record: notice 'old' has no text", rec=r)

    def test_dep_info_paths_are_read_as_make_writes_them(self):
        text = '/t/a.d: /r/x\\ y.rs /r/./z/../b.rs\n\n/r/x\\ y.rs:\n# env-dep:K=V\n/t/liba.rlib: /r/c.rs\n'
        self.assertEqual(P.dep_paths(text), ['/r/x y.rs', '/r/b.rs', '/r/c.rs'])

    def test_the_table_names_every_compiled_file_and_the_misses(self):
        t = P.pins_table(record(), ['m1'])
        self.assertIn('eng `=1.0.0`, default features off, features b, a. 3 crates added by the feature', t)
        self.assertIn('| eng 1.0.0 | assets/font.pfb | lic |', t)
        self.assertIn('| eng 1.0.0 | src/gen/table.rs | lic, old, facts |', t)
        self.assertIn('- m1', t)


def artifact(k, crate_dir, lib, kind='lib', **more):
    n, v = k.split(' ')
    m = {'reason': 'compiler-artifact', 'package_id': f'registry+https://github.com/rust-lang/crates.io-index#{n}@{v}',
         'manifest_path': f'{crate_dir}/Cargo.toml', 'target': {'kind': [kind], 'name': n}, 'filenames': [lib], 'fresh': False}
    m.update(more)
    return json.dumps(m)


def desk_artifact(exe, features=('pdf',)):
    return json.dumps({'reason': 'compiler-artifact', 'package_id': 'path+file:///w/crates/synaps-desktop#0.0.1',
                       'manifest_path': '/w/crates/synaps-desktop/Cargo.toml', 'target': {'kind': ['bin'], 'name': 'synaps-desktop'},
                       'filenames': [exe], 'executable': exe, 'features': list(features), 'fresh': False})


FINISHED = json.dumps({'reason': 'build-finished', 'success': True})


class Build(unittest.TestCase):
    def test_a_git_crates_licence_and_files_are_its_checkouts(self):
        with tempfile.TemporaryDirectory() as d:
            t = Tree(d)
            crate = t.path('git/checkouts/cards-0123/e764803/crates/cards')
            self.assertEqual(P.checkout_root(crate), t.path('git/checkouts/cards-0123/e764803'))
            self.assertEqual(P.declared_licence(crate, P.checkout_root(crate)), 'MIT')
            self.assertIsNone(P.declared_licence(crate))
            self.assertIsNone(P.checkout_root(t.path('registry')))
            t.write('git/checkouts/cards-0123/e764803/Cargo.toml', '[workspace]\nmembers = ["crates/*"]\n')
            self.assertIsNone(P.declared_licence(crate, P.checkout_root(crate)))
            t.write('git/checkouts/cards-0123/e764803/Cargo.toml', 'not toml [')
            self.assertIsNone(P.declared_licence(crate, P.checkout_root(crate)))
            # Its own directory's licence files first.
            t.write('git/checkouts/cards-0123/e764803/crates/cards/LICENSE-MIT', MIT_TEXT)
            units = [{'key': 'cards 0.1.0', 'dir': crate, 'source': 'git'}]
            crates, sources, _ = P.inventory(record(), t.path('repo'), units)
            self.assertEqual(crates['cards 0.1.0']['files'], {'LICENSE-MIT': ''})
            self.assertEqual(sources, {('cards 0.1.0', 'LICENSE-MIT'): os.path.join(crate, 'LICENSE-MIT')})

    def test_where_a_package_comes_from(self):
        self.assertEqual(P.package_source('registry+https://github.com/rust-lang/crates.io-index#hayro@0.10.0'), 'registry')
        self.assertEqual(P.package_source('sparse+https://index.crates.io/#hayro@0.10.0'), 'registry')
        self.assertEqual(P.package_source('git+https://github.com/o/cards?rev=e76#cards-spec@0.1.0'), 'git')
        self.assertEqual(P.package_source('path+file:///w/crates/synaps-client#0.0.1'), 'path')
        self.assertEqual(P.package_source('hayro 0.10.0 (registry+https://github.com/rust-lang/crates.io-index)'), 'registry')
        self.assertEqual(P.package_source('desk 0.0.1 (path+file:///w/crates/desk)'), 'path')
        self.assertEqual(P.package_source('cards 0.1.0 (git+https://github.com/o/cards?rev=e76#e76)'), 'git')

    def test_package_ids_in_every_form(self):
        self.assertEqual(P.package_key('registry+https://github.com/rust-lang/crates.io-index#hayro-font@0.6.0'), 'hayro-font 0.6.0')
        self.assertEqual(P.package_key('path+file:///w/crates/synaps-desktop#0.0.1'), 'synaps-desktop 0.0.1')
        self.assertEqual(P.package_key('path+file:///w/crates/desk#synaps-desktop@0.0.1'), 'synaps-desktop 0.0.1')
        self.assertEqual(P.package_key('git+https://github.com/o/cards?rev=e76#cards-spec@0.1.0'), 'cards-spec 0.1.0')
        self.assertEqual(P.package_key('hayro 0.10.0 (registry+https://github.com/rust-lang/crates.io-index)'), 'hayro 0.10.0')

    def test_each_librarys_dep_info_is_beside_it_in_either_layout(self):
        text = '\n'.join([
            artifact('eng 1.0.0', '/r/eng-1.0.0', '/b/release/build/eng/0123456789abcdef/out/libeng-0123456789abcdef.rlib'),
            artifact('helper 2.0.0', '/r/helper-2.0.0', '/t/release/deps/libhelper-fedcba9876543210.rmeta'),
            artifact('mac 1.0.0', '/r/mac-1.0.0', '/t/release/deps/libmac-00000000000000aa.so', kind='proc-macro'),
            artifact('eng 1.0.0', '/r/eng-1.0.0', '/b/release/build/eng/1111111111111111/build-script-build', kind='custom-build'),
            'Compiling? no: not JSON' if False else desk_artifact('/t/release/synaps-desktop'), FINISHED])
        units, desk, misses = P.read_build(text)
        self.assertEqual(misses, [])
        self.assertEqual(desk['executable'], '/t/release/synaps-desktop')
        self.assertEqual([(u['key'], u['dir'], u['dep_info']) for u in units], [
            ('eng 1.0.0', '/r/eng-1.0.0', '/b/release/build/eng/0123456789abcdef/out/eng-0123456789abcdef.d'),
            ('helper 2.0.0', '/r/helper-2.0.0', '/t/release/deps/helper-fedcba9876543210.d'),
            ('mac 1.0.0', '/r/mac-1.0.0', '/t/release/deps/mac-00000000000000aa.d')])

    def test_what_isnt_a_successful_pdf_build_of_the_desk_is_no_evidence(self):
        lib = artifact('eng 1.0.0', '/r/eng-1.0.0', '/t/deps/libeng-h.rlib')
        exe = desk_artifact('/t/synaps-desktop')
        cases = [
            ('', 'build: no compiler-artifact messages'),
            ('\n'.join([lib, exe]), 'build: no build-finished message'),
            ('\n'.join([lib, exe, json.dumps({'reason': 'build-finished', 'success': False})]), 'build: it did not finish successfully'),
            ('\n'.join([lib, FINISHED]), 'build: 0 synaps-desktop binaries built, 1 expected'),
            ('\n'.join([lib, desk_artifact('/t/synaps-desktop', ()), FINISHED]), 'build: synaps-desktop built without the pdf feature'),
            ('\n'.join([lib, exe, '   Compiling eng v1.0.0', FINISHED]), 'build: line 3 is not a JSON message'),
            ('\n'.join([lib, exe, '[1]', FINISHED]), 'build: line 3 is not a JSON message'),
            ('\n'.join([artifact('eng 1.0.0', '/r/eng-1.0.0', '/t/deps/eng.txt'), exe, FINISHED]), 'build: eng 1.0.0 built a library with no library file'),
            ('\n'.join([json.dumps({'reason': 'compiler-artifact', 'package_id': 'x#y@1'}), exe, FINISHED]), 'build: line 1, a compiler-artifact message without'),
        ]
        for text, what in cases:
            misses = P.read_build(text)[2]
            self.assertTrue(any(what in m for m in misses), f'{what!r}: {misses}')

    def test_a_missing_dep_info_is_a_miss_and_others_crates_are_not_read(self):
        units = [{'key': 'eng 1.0.0', 'dir': '/r/e', 'dep_info': '/b/eng-h.d'}, {'key': 'other 1.0.0', 'dir': '/r/o', 'dep_info': '/b/o.d'}]
        seen = []

        def read_file(p):
            seen.append(p)
            raise FileNotFoundError(2, 'No such file or directory')
        infos, misses = P.dep_infos(record(), units, read_file)
        self.assertEqual((infos, seen), ([], ['/b/eng-h.d']))
        self.assertEqual(misses, ["dep-info: eng 1.0.0's library has none beside it (/b/eng-h.d: No such file or directory)"])


class Tree:
    """A small engine on disk: its record, manifest, lock, metadata, NOTICE,
    crate sources, a build somewhere other than target/release/deps, and
    that build's JSON."""

    def __init__(self, d, layout='new'):
        self.d = d
        w = lambda rel, text: self.write(rel, text)
        r = record()
        w('record.json', json.dumps(r))
        w('Cargo.toml', '[dependencies]\neng = { version = "=1.0.0", default-features = false, features = ["a", "b"], optional = true }\n')
        w('Cargo.lock', ''.join(f'[[package]]\nname = "{p["name"]}"\nversion = "{p["version"]}"\n'
                                + (f'checksum = "{p["checksum"]}"\n' if 'checksum' in p else '') + '\n' for p in lock()['package']))
        w('meta-on.json', json.dumps(meta(graph_on())))
        w('meta-off.json', json.dumps(meta(graph_off())))
        w('repo/NOTICE', NOTICE)
        w('repo/LICENSE', MIT_TEXT)
        w('repo/LICENSE-APACHE', APACHE_TEXT)
        w('repo/crates/synaps-desktop/assets/fonts/OFL-Sans.txt', 'SIL Open Font License 1.1\n')
        w('repo/crates/synaps-desktop/assets/fonts/Sans.ttf', 'not a licence')
        w('repo/vendor/helper/LICENSE', LIC_TEXT)
        w('repo/crates/client/Cargo.toml', '[package]\nname = "client"\nversion = "0.0.1"\nlicense = "MIT"\n')
        reg = os.path.join(d, 'registry')
        self.crates = {k: os.path.join(reg, k.replace(' ', '-')) for k in list(r['adds']) + ['base 1.0.0']}
        # A crate the desk had before the feature (MIT, like Tokio); the
        # desk's own crate; a crate from git, its licence and licence file
        # its workspace's.
        w('registry/base-1.0.0/Cargo.toml', '[package]\nname = "base"\nversion = "1.0.0"\nlicense = "MIT"\n')
        w('registry/base-1.0.0/LICENSE-MIT', MIT_TEXT)
        w('registry/base-1.0.0/src/lib.rs', '')
        w('git/checkouts/cards-0123/e764803/.cargo-ok', '')
        w('git/checkouts/cards-0123/e764803/Cargo.toml', '[workspace]\nmembers = ["crates/*"]\n[workspace.package]\nlicense = "MIT"\n')
        w('git/checkouts/cards-0123/e764803/LICENSE', MIT_TEXT)
        w('git/checkouts/cards-0123/e764803/crates/cards/Cargo.toml', '[package]\nname = "cards"\nversion = "0.1.0"\nlicense.workspace = true\n')
        w('registry/eng-1.0.0/src/lib.rs', '')
        w('registry/eng-1.0.0/assets/font.pfb', '')
        w('registry/eng-1.0.0/LICENSE-APACHE', APACHE_TEXT)
        w('registry/eng-1.0.0/LICENSE-MIT', MIT_TEXT)
        w('registry/helper-2.0.0/LICENSE.MIT', MIT_TEXT)
        w('registry/mac-1.0.0/LICENSE-MIT', MIT_TEXT)
        exe = w('elsewhere/out/release/synaps-desktop', '\x7fELF desk')
        os.chmod(exe, 0o755)
        lines = []
        for k, files in (('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb']), ('helper 2.0.0', ['src/lib.rs']),
                         ('mac 1.0.0', ['src/lib.rs'])):
            n = k.split(' ')[0]
            out = (os.path.join(d, 'elsewhere', 'bd', 'release', 'build', n, '0123456789abcdef', 'out') if layout == 'new'
                   else os.path.join(d, 'elsewhere', 'target', 'release', 'deps'))
            lib = os.path.join(out, f'lib{n}-0123456789abcdef.' + ('so' if n == 'mac' else 'rlib'))
            w(os.path.relpath(lib, d), '')
            w(os.path.relpath(os.path.join(out, f'{n}-0123456789abcdef.d'), d), dtext(self.crates[k], files, out))
            lines.append(artifact(k, self.crates[k], lib, kind='proc-macro' if n == 'mac' else 'lib'))
        for k, pid, crate in (('base 1.0.0', None, self.crates['base 1.0.0']),
                              ('client 0.0.1', f"path+file://{d}/repo/crates/client#0.0.1", self.path('repo/crates/client')),
                              ('cards 0.1.0', 'git+https://github.com/o/cards?rev=e76#cards@0.1.0',
                               self.path('git/checkouts/cards-0123/e764803/crates/cards'))):
            n = k.split(' ')[0]
            lib = self.path(f'elsewhere/bd/release/deps/lib{n}-0123456789abcdef.rlib')
            w(os.path.relpath(lib, d), '')
            lines.append(artifact(k, crate, lib, **({'package_id': pid} if pid else {})))
        lines += [desk_artifact(exe), FINISHED]
        self.exe = exe
        w('build.jsonl', '\n'.join(lines) + '\n')

    def write(self, rel, text):
        p = os.path.join(self.d, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, 'w') as f:
            f.write(text)
        return p

    def path(self, rel):
        return os.path.join(self.d, rel)

    def args(self, cmd, **over):
        a = {'--record': self.path('record.json'), '--build-json': self.path('build.jsonl')}
        if cmd == 'pins':
            a.update({'--manifest': self.path('Cargo.toml'), '--lock': self.path('Cargo.lock'), '--notice': self.path('repo/NOTICE'),
                      '--metadata-on': self.path('meta-on.json'), '--metadata-off': self.path('meta-off.json')})
        else:
            a['--root'] = self.path('repo')
        a.update(over)
        return [cmd] + [f'{k}={v}' for k, v in a.items() if v is not None]

    def run(self, cmd, *extra, **over):
        env = {k: v for k, v in os.environ.items() if k != 'GITHUB_STEP_SUMMARY'}
        p = subprocess.run([sys.executable, SCRIPT] + self.args(cmd, **over) + list(extra), cwd=self.d, capture_output=True,
                           text=True, env=env, timeout=60)
        return p.returncode, p.stdout, p.stderr


class Invocation(unittest.TestCase):
    """The commands as CI runs them, from a directory that isn't the
    repository, on a build that isn't in target/release/deps."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = Tree(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def assertNoTraceback(self, out, err):
        self.assertNotIn('Traceback', out + err)

    def test_pins_reads_the_build_where_cargo_put_it(self):
        rc, out, err = self.t.run('pins')
        self.assertNoTraceback(out, err)
        self.assertEqual((rc, err), (0, ''), out)
        self.assertIn('ok: pinned, and every notice in NOTICE', out)
        self.assertFalse(os.path.exists(self.t.path('target')))

    def test_pins_reads_the_older_layout_too(self):
        with tempfile.TemporaryDirectory() as d:
            rc, out, err = Tree(d, layout='old').run('pins')
        self.assertEqual(rc, 0, out + err)

    def test_pins_without_the_builds_json_says_so(self):
        rc, out, err = self.t.run('pins', **{'--build-json': None})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 2)
        self.assertIn('pins needs --build-json=FILE', err)

    def test_pins_with_the_builds_json_missing_says_so(self):
        rc, out, err = self.t.run('pins', **{'--build-json': self.t.path('nope.jsonl')})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1)
        self.assertIn(f"- build: cannot read {self.t.path('nope.jsonl')} (No such file or directory)", out)

    def test_pins_with_a_dep_info_file_gone_says_which(self):
        d = self.t.path('elsewhere/bd/release/build/helper/0123456789abcdef/out/helper-0123456789abcdef.d')
        os.remove(d)
        rc, out, err = self.t.run('pins')
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1)
        self.assertIn(f"- dep-info: helper 2.0.0's library has none beside it ({d}: No such file or directory)", out)
        self.assertIn('- dep-info: none for helper 2.0.0 (not built?)', out)

    def test_pins_on_a_failed_build_says_so(self):
        text = P.read(self.t.path('build.jsonl')).replace('"success": true', '"success": false')
        self.t.write('build.jsonl', text)
        rc, out, err = self.t.run('pins')
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- build: it did not finish successfully', out)

    def test_package_makes_a_package_that_passes_its_check(self):
        tar = self.t.path('pkg.tar.gz')
        rc, out, err = self.t.run('package', **{'--out': tar})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 0, out + err)
        with tarfile.open(tar) as t:
            names = sorted(m.name for m in t.getmembers() if m.isfile())
            mode = t.getmember(f'{P.PKG}/synaps-desktop').mode
        self.assertTrue(mode & 0o100)
        self.assertEqual(names, sorted(f'{P.PKG}/{n}' for n in [
            'synaps-desktop', 'NOTICE', 'LICENSE', 'LICENSE-APACHE', 'licenses/README.txt', 'licenses/fonts/OFL-Sans.txt',
            'licenses/crates/eng-1.0.0/LICENSE-APACHE', 'licenses/crates/eng-1.0.0/LICENSE-MIT',
            'licenses/crates/helper-2.0.0/LICENSE', 'licenses/crates/helper-2.0.0/LICENSE.MIT', 'licenses/crates/mac-1.0.0/LICENSE-MIT',
            'licenses/crates/base-1.0.0/LICENSE-MIT', 'licenses/crates/cards-0.1.0/LICENSE']))
        self.assertIn("the licence files of the 5 other crates the build compiled (7 files: 1 from their repositories, 1 from a git "
                      "repository's root)", out)
        rc, out, err = self.t.run('package-check', tar)
        self.assertEqual(rc, 0, out + err)
        with open(self.t.exe, 'rb') as f:
            good = hashlib.sha256(f.read()).hexdigest()
        self.assertEqual(self.t.run('package-check', tar, **{'--bin-sha256': good})[0], 0)
        rc, out, _ = self.t.run('package-check', tar, **{'--bin-sha256': '0' * 64})
        self.assertEqual(rc, 1)
        self.assertIn("synaps-desktop is not the build's", out)
        # Checked against a build that compiled less: what it didn't compile
        # is no part of its package.
        text = ''.join(line for line in P.read(self.t.path('build.jsonl')).splitlines(True) if 'base@1.0.0' not in line)
        self.t.write('less.jsonl', text)
        rc, out, _ = self.t.run('package-check', tar, **{'--build-json': self.t.path('less.jsonl')})
        self.assertEqual(rc, 1)
        self.assertIn('- package: licence files for base 1.0.0, which the build did not compile\n', out)

    def test_package_check_needs_the_builds_json(self):
        rc, out, err = self.t.run('package-check', self.t.path('pkg.tar.gz'), **{'--build-json': None})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 2)
        self.assertIn('package-check needs the package (FILE.tar.gz) and --build-json=FILE', err)
        self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        rc, out, err = self.t.run('package-check', self.t.path('pkg.tar.gz'), **{'--build-json': self.t.path('nope.jsonl')})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1)
        self.assertIn(f"- build: cannot read {self.t.path('nope.jsonl')} (No such file or directory)", out)

    def test_every_crate_the_build_compiled_has_its_licence_files_not_only_the_added(self):
        # R243-03: a crate the desk had before the feature (Tokio, say).
        os.remove(self.t.path('registry/base-1.0.0/LICENSE-MIT'))
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- package: base 1.0.0 has no licence file, and none is recorded\n', out)
        self.assertIn('- package: no licence files for base 1.0.0, which the build compiled\n', out)
        # Recorded, from its repository, it passes.
        r = record()
        r['licences']['base 1.0.0'] = {'LICENSE-MIT': {'sha256': sha(MIT_TEXT), 'from': 'vendor/helper/LICENSE.MIT', 'why': 'none in its archive'}}
        self.t.write('repo/vendor/helper/LICENSE.MIT', MIT_TEXT)
        self.t.write('record.json', json.dumps(r))
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 0, out + err)
        self.assertIn('  base 1.0.0  MIT  LICENSE-MIT (not in its archive: from its repository)\n',
                      tarfile.open(self.t.path('pkg.tar.gz')).extractfile(f'{P.PKG}/{P.INDEX}').read().decode())

    def test_the_package_before_r243_03_misses_every_crate_but_the_added(self):
        # What #243 delivered until R243-03: the added crates' licences only.
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 0, out + err)
        old = self.t.path('old')
        with tarfile.open(self.t.path('pkg.tar.gz')) as t:
            t.extractall(old, filter='data')
        for k in ('base-1.0.0', 'cards-0.1.0'):
            shutil.rmtree(os.path.join(old, P.PKG, 'licenses', 'crates', k))
        index = os.path.join(old, P.PKG, P.INDEX)
        text = P.read(index)
        with open(index, 'w') as f:
            f.write(''.join(line for line in text.splitlines(True) if not line.startswith(('  base ', '  cards '))))
        with tarfile.open(self.t.path('old.tar.gz'), 'w:gz') as t:
            t.add(os.path.join(old, P.PKG), arcname=P.PKG)
        rc, out, err = self.t.run('package-check', self.t.path('old.tar.gz'))
        self.assertEqual(rc, 1)
        self.assertEqual([x for x in out.splitlines() if 'which the build compiled' in x],
                         ['- package: no licence files for base 1.0.0, which the build compiled',
                          '- package: no licence files for cards 0.1.0, which the build compiled'])
        self.assertIn('**Misses (3):**', out)
        self.assertIn('- package: licenses/README.txt is not as recorded\n', out)

    def test_the_executable_alone_is_no_package(self):
        # What #243's first head uploaded: the desk, nothing else.
        d = self.t.path('only')
        os.makedirs(os.path.join(d, P.PKG))
        os.rename(self.t.exe, os.path.join(d, P.PKG, 'synaps-desktop'))
        tar = self.t.path('only.tar.gz')
        with tarfile.open(tar, 'w:gz') as t:
            t.add(os.path.join(d, P.PKG), arcname=P.PKG)
        rc, out, err = self.t.run('package-check', tar)
        self.assertEqual(rc, 1)
        for f in ['NOTICE', 'LICENSE', 'LICENSE-APACHE', 'licenses/README.txt', 'licenses/fonts/OFL-Sans.txt']:
            self.assertIn(f'- package: no {f}\n', out)
        for k in ['eng 1.0.0', 'helper 2.0.0', 'mac 1.0.0']:
            self.assertIn(f'- package: no licence files for {k}, which the feature adds\n', out)
        for k in ['base 1.0.0', 'cards 0.1.0']:
            self.assertIn(f'- package: no licence files for {k}, which the build compiled\n', out)

    def test_a_crate_with_an_unrecorded_licence_file_or_not_built_fails_the_package(self):
        self.t.write('registry/eng-1.0.0/NOTICE', 'more')
        text = ''.join(line for line in P.read(self.t.path('build.jsonl')).splitlines(True) if 'mac@1.0.0' not in line)
        self.t.write('build.jsonl', text)
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- package: eng 1.0.0 has NOTICE, not recorded', out)
        self.assertIn('- package: no licence files for mac 1.0.0, which the feature adds', out)

    def test_a_crate_stating_no_licence_or_a_recorded_file_missing_fails_the_package(self):
        self.t.write('registry/base-1.0.0/Cargo.toml', '[package]\nname = "base"\nversion = "1.0.0"\n')
        os.remove(self.t.path('repo/vendor/helper/LICENSE'))
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- package: base 1.0.0 states no licence in its manifest\n', out)
        self.assertIn('- package: base 1.0.0 (): no choice of its licences', out)
        self.assertIn('- package: helper 2.0.0 has no LICENSE (vendor/helper/LICENSE)\n', out)

    def test_package_needs_its_arguments(self):
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.zip')})
        self.assertEqual(rc, 2)
        self.assertIn('package needs --build-json=FILE and --out=FILE.tar.gz', err)
        self.assertEqual(subprocess.run([sys.executable, SCRIPT, 'nope'], capture_output=True).returncode, 2)


class Package(unittest.TestCase):
    """`check_package` on a package made from the small engine, then each
    way it can be wrong."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = Tree(self.tmp.name)
        units, desk, misses = P.read_build(P.read(self.t.path('build.jsonl')))
        self.assertEqual(misses, [])
        self.pkg = self.t.path('pkg')
        self.assertEqual(P.assemble(record(), self.t.path('repo'), units, desk, self.pkg), [])
        self.compiled = P.compiled_crates(units, self.t.path('repo'))

    def tearDown(self):
        self.tmp.cleanup()

    def misses(self, rec=None):
        return P.check_package(rec or record(), self.t.path('repo'), self.pkg, compiled=self.compiled)

    def index(self, edit):
        """The package's index, `edit`ed (a function of its crates)."""
        crates = P.parse_index(P.read(self.at(P.INDEX)))
        edit(crates)
        with open(self.at(P.INDEX), 'w') as f:
            f.write(P.index_text(record(), crates, self.t.path('repo')))

    def fails(self, what, rec=None):
        m = self.misses(rec)
        self.assertTrue(any(what in x for x in m), f'no miss with {what!r}: {m}')

    def at(self, rel):
        return os.path.join(self.pkg, rel)

    def test_the_package_passes(self):
        self.assertEqual(self.misses(), [])
        self.assertEqual(sorted(self.compiled), ['base 1.0.0', 'cards 0.1.0', 'eng 1.0.0', 'helper 2.0.0', 'mac 1.0.0'])

    def test_the_desks_own_crates_are_licensed_by_its_licence_a_vendored_one_is_not_its_own(self):
        units = [{'key': 'client 0.0.1', 'dir': self.t.path('repo/crates/client'), 'source': 'path'},
                 {'key': 'markdown 1.0.0', 'dir': self.t.path('repo/vendor/markdown'), 'source': 'path'},
                 {'key': 'client 0.0.1', 'dir': '/r/client-0.0.1', 'source': 'registry'}]
        self.assertEqual(P.compiled_crates(units, self.t.path('repo')), {'markdown 1.0.0', 'client 0.0.1'})
        self.assertEqual(P.own_crates(self.t.path('repo')), {'client'})
        self.assertEqual(P.own_crates(self.t.path('nowhere')), set())

    def test_a_crate_the_build_compiled_missing_from_the_package_fails(self):
        shutil.rmtree(self.at('licenses/crates/base-1.0.0'))
        self.fails('package: no licenses/crates/base-1.0.0/LICENSE-MIT')
        self.index(lambda c: c.pop('base 1.0.0'))
        self.assertEqual(self.misses(), ['package: no licence files for base 1.0.0, which the build compiled'])
        # Not given the build, the added crates are still required.
        self.assertEqual(P.check_package(record(), self.t.path('repo'), self.pkg), [])
        self.index(lambda c: c.pop('eng 1.0.0'))
        shutil.rmtree(self.at('licenses/crates/eng-1.0.0'))
        self.assertIn('package: no licence files for eng 1.0.0, which the feature adds',
                      P.check_package(record(), self.t.path('repo'), self.pkg))

    def test_a_crate_listed_with_files_other_than_recorded_or_a_licence_not_recorded_fails(self):
        self.index(lambda c: c['eng 1.0.0']['files'].pop('LICENSE-APACHE'))
        os.remove(self.at('licenses/crates/eng-1.0.0/LICENSE-APACHE'))
        self.fails("package: eng 1.0.0's files {'LICENSE-MIT': ''}, recorded {'LICENSE-APACHE': '', 'LICENSE-MIT': ''}")
        self.index(lambda c: c['helper 2.0.0']['files'].update({'LICENSE': ''}))
        self.fails("package: helper 2.0.0's files {'LICENSE': '', 'LICENSE.MIT': ''}, recorded")
        self.index(lambda c: c['eng 1.0.0'].update({'licence': 'MIT'}))
        self.fails("package: eng 1.0.0's licence 'MIT', recorded 'Apache-2.0 OR MIT'")

    def test_a_file_missing_extra_or_changed_fails(self):
        os.remove(self.at('NOTICE'))
        self.fails('package: no NOTICE')
        with open(self.at('licenses/crates/eng-1.0.0/LICENSE-MIT'), 'a') as f:
            f.write('x')
        self.fails('package: licenses/crates/eng-1.0.0/LICENSE-MIT is not as recorded')
        with open(self.at('licenses/extra.txt'), 'w') as f:
            f.write('x')
        self.fails('package: licenses/extra.txt, not expected')
        with open(self.at('licenses/README.txt'), 'a') as f:
            f.write('x')
        self.fails('package: licenses/README.txt is not as recorded')

    def test_the_repositorys_files_are_what_the_package_must_carry(self):
        with open(self.t.path('repo/NOTICE'), 'a') as f:
            f.write('more\n')
        self.fails('package: NOTICE is not as recorded')

    def test_the_desk_missing_not_elf_or_not_executable_fails(self):
        os.chmod(self.at('synaps-desktop'), 0o644)
        self.fails('package: synaps-desktop is not executable')
        with open(self.at('synaps-desktop'), 'w') as f:
            f.write('#!/bin/sh\n')
        self.fails('package: synaps-desktop is not an ELF executable')
        os.remove(self.at('synaps-desktop'))
        self.fails('package: no synaps-desktop')

    def test_an_added_crate_without_licence_files_fails(self):
        r = record()
        del r['licences']['mac 1.0.0']
        self.fails('record: no licence files for mac 1.0.0', rec=r)
        r = record()
        r['licences']['mac 1.0.0'] = {}
        self.fails('record: no licence files for mac 1.0.0', rec=r)
        # Any crate the build compiled may have its files recorded; one it
        # didn't may not.
        r = record()
        r['licences']['shared 1.0.0'] = {'LICENSE': sha(MIT_TEXT)}
        r['no-copyright'] = {'other 1.0.0': 'why'}
        self.assertEqual(P.record_misses(r, self.compiled | {'shared 1.0.0'}), ['record: other 1.0.0, which the build did not compile'])
        self.assertEqual(P.record_misses(r, self.compiled), ['record: other 1.0.0, which the build did not compile',
                                                             'record: shared 1.0.0, which the build did not compile'])
        self.assertEqual(P.record_misses(r), [])
        r = record()
        r['adds']['mac 1.0.0']['built'] = False
        self.fails('record: licence files for mac 1.0.0, recorded as not built', rec=r)
        del r['licences']['mac 1.0.0']
        self.assertFalse(any('mac 1.0.0' in m for m in self.misses(r)), self.misses(r))

    def test_a_licence_file_from_elsewhere_must_say_why_and_be_hashed(self):
        r = record()
        del r['licences']['helper 2.0.0']['LICENSE']['why']
        self.fails('record: helper 2.0.0 LICENSE comes from vendor/helper/LICENSE, saying nothing of why', rec=r)
        r = record()
        r['licences']['eng 1.0.0']['LICENSE-MIT'] = 'abc'
        self.fails('record: eng 1.0.0 LICENSE-MIT has no sha256', rec=r)

    def test_every_licence_an_and_needs_must_be_whole(self):
        cut = LIC_TEXT.replace('Redistributions in binary form must', 'X')
        with open(self.at('licenses/crates/helper-2.0.0/LICENSE'), 'w') as f:
            f.write(cut)
        r = record()
        r['licences']['helper 2.0.0']['LICENSE']['sha256'] = sha(cut)
        self.fails("package: helper 2.0.0 (BSD-3-Clause AND MIT): no choice of its licences has every text whole among its files "
                   "(whole: ['MIT'])", rec=r)

    def test_one_choice_of_an_or_whole_is_enough_and_none_fails(self):
        for expr, ok in (('MIT OR BSD-3-Clause', True), ('(BSD-3-Clause OR Zlib) AND MIT', False), ('BSD-3-Clause', False),
                         ('MIT OR', False), ('', False)):
            self.index(lambda c: c['base 1.0.0'].update({'licence': expr}))
            if ok:
                self.assertEqual(self.misses(), [])
            else:
                self.fails(f"package: base 1.0.0 ({expr}): no choice")

    def test_a_licence_text_cut_short_is_not_whole(self):
        for lic, text, cut in [('MIT', MIT_TEXT, 'shall be included'), ('Apache-2.0', APACHE_TEXT, 'END OF TERMS'),
                               ('BSD-3-Clause', LIC_TEXT, 'EVEN IF ADVISED')]:
            self.assertEqual(P.lacks(P.norm(text), lic), [], lic)
            self.assertNotEqual(P.lacks(P.norm(text.replace(cut, 'X')), lic), [], lic)
        self.assertEqual(P.lacks(P.norm(MIT_TEXT.replace('Copyright (c) 2019 Someone', '')), 'MIT'), ['a copyright'])

    def test_spdx_choices(self):
        self.assertEqual(P.alternatives('MIT OR Apache-2.0'), [{'MIT'}, {'Apache-2.0'}])
        self.assertEqual(P.alternatives('MIT/Apache-2.0'), [{'MIT'}, {'Apache-2.0'}])
        self.assertEqual(P.alternatives('MIT / Apache-2.0'), [{'MIT'}, {'Apache-2.0'}])
        self.assertEqual(P.alternatives('BSD-3-Clause AND MIT'), [{'BSD-3-Clause', 'MIT'}])
        # AND binds tighter than OR; brackets group.
        self.assertEqual(P.alternatives('A AND B OR C'), [{'A', 'B'}, {'C'}])
        self.assertEqual(P.alternatives('A OR B AND C'), [{'A'}, {'B', 'C'}])
        self.assertEqual(P.alternatives('(MIT OR Apache-2.0) AND Unicode-3.0'), [{'MIT', 'Unicode-3.0'}, {'Apache-2.0', 'Unicode-3.0'}])
        self.assertEqual(P.alternatives('A AND (B OR C) AND D'), [{'A', 'B', 'D'}, {'A', 'C', 'D'}])
        self.assertEqual(P.alternatives('Apache-2.0 WITH LLVM-exception OR MIT'), [{'Apache-2.0 WITH LLVM-exception'}, {'MIT'}])
        for bad in ('', 'MIT OR', 'OR MIT', '(MIT', 'MIT)', 'MIT WITH', 'MIT Apache-2.0', '()', 'AND'):
            self.assertEqual(P.alternatives(bad), [], bad)

    def test_a_licence_text_with_an_exception_or_unknown_is_not_whole(self):
        self.index(lambda c: c['base 1.0.0'].update({'licence': 'MIT WITH Nothing'}))
        self.fails('package: base 1.0.0 (MIT WITH Nothing): no choice')
        self.index(lambda c: c['base 1.0.0'].update({'licence': 'GPL-2.0-only'}))
        self.fails('package: base 1.0.0 (GPL-2.0-only): no choice')

    def test_a_licence_naming_no_copyright_holder_needs_the_record_to_say_so(self):
        bare = MIT_TEXT.replace('Copyright (c) 2019 Someone', '')
        with open(self.at('licenses/crates/base-1.0.0/LICENSE-MIT'), 'w') as f:
            f.write(bare)
        self.fails('package: base 1.0.0 (MIT): no choice of its licences has every text whole among its files (whole: none)')
        r = record()
        r['no-copyright'] = {'base 1.0.0': 'it names none'}
        self.assertEqual(self.misses(r), ['package: licenses/README.txt is not as recorded'])
        text = P.index_text(r, P.parse_index(P.read(self.at(P.INDEX))), self.t.path('repo'))
        with open(self.at(P.INDEX), 'w') as f:
            f.write(text)
        self.assertEqual(self.misses(r), [])
        r['no-copyright'] = {'base 1.0.0': ''}
        self.fails('record: base 1.0.0 names no copyright holder, saying nothing of why', rec=r)
        # One that does name one is no exception.
        r['no-copyright'] = {'eng 1.0.0': 'it names none'}
        self.fails('record: eng 1.0.0 names no copyright holder, but its licence files name one', rec=r)

    def test_a_copyright_line_in_another_of_its_files_counts_a_template_does_not(self):
        bare = MIT_TEXT.replace('Copyright (c) 2019 Someone', '')
        self.assertEqual(P.whole_licences([P.licence_norm(bare)]), set())
        self.assertIn('MIT', P.whole_licences([P.licence_norm(bare), P.licence_norm('// (C) 2022 Someone\n')]))
        self.assertIn('MIT', P.whole_licences([P.licence_norm(bare), '© 2022 Someone']))
        for template in ('Copyright [yyyy] [name of copyright owner]', 'Copyright <YEAR> <COPYRIGHT HOLDER>', 'Copyright {yyyy}'):
            self.assertNotIn('MIT', P.whole_licences([P.licence_norm(bare), template]), template)
        self.assertIn('MIT', P.whole_licences([P.licence_norm(bare)], copyright=False))
        self.assertIn('Apache-2.0', P.whole_licences([P.licence_norm(APACHE_TEXT)]))

    def test_a_licence_quoted_or_commented_is_read_as_its_text(self):
        quoted = ''.join('> ' + line + '\n' for line in MIT_TEXT.splitlines())
        self.assertEqual(P.lacks(P.licence_norm(quoted), 'MIT'), [])
        self.assertNotEqual(P.lacks(P.norm(quoted), 'MIT'), [])
        commented = ''.join('// ' + line + '\n' for line in MIT_TEXT.splitlines())
        self.assertEqual(P.lacks(P.licence_norm(commented), 'MIT'), [])

    def test_each_licence_whole_and_cut_short(self):
        for lic, (text, cut) in LICENCES.items():
            self.assertEqual(P.lacks(P.licence_norm(text), lic), [], lic)
            self.assertNotEqual(P.lacks(P.licence_norm(text.replace(cut, 'X')), lic), [], f'{lic} without {cut!r}')
        self.assertEqual(set(LICENCES), set(P.WHOLE))

    def test_a_tarball_of_more_than_the_package_fails(self):
        tar = self.t.path('two.tar.gz')
        with tarfile.open(tar, 'w:gz') as t:
            t.add(self.pkg, arcname=P.PKG)
            t.add(self.t.path('repo/NOTICE'), arcname='NOTICE')
        self.assertEqual(P.check_tarball(record(), self.t.path('repo'), tar),
                         [f"package: {tar} holds ['NOTICE', '{P.PKG}'], not one directory {P.PKG}"])
        self.assertTrue(P.check_tarball(record(), self.t.path('repo'), self.t.path('nope.tar.gz'))[0].startswith('package: '))

    def test_the_index_names_every_crate_its_licence_and_files(self):
        text = P.read(self.at(P.INDEX))
        for line in ('  helper 2.0.0  BSD-3-Clause AND MIT  LICENSE (not in its archive: from its repository), LICENSE.MIT\n',
                     '  base 1.0.0  MIT  LICENSE-MIT\n', "  cards 0.1.0  MIT  LICENSE (from its git repository's root)\n"):
            self.assertIn(line, text)
        self.assertIn('OFL-Sans.txt', text)
        self.assertIn('licenses/crates/  the licence files of every other crate the release build compiled (5)', text)
        self.assertEqual(P.index_text(record(), P.parse_index(text), self.t.path('repo')), text)
        r = record()
        r['no-copyright'] = {'base 1.0.0': 'why'}
        self.assertIn('  base 1.0.0  MIT  LICENSE-MIT  (its licence names no copyright holder)\n',
                      P.index_text(r, P.parse_index(text), self.t.path('repo')))
        self.assertEqual(P.parse_index(P.index_text(r, P.parse_index(text), self.t.path('repo'))), P.parse_index(text))
        # A line it can't read is left out (so the index no longer matches).
        self.assertNotIn('base 1.0.0', P.parse_index(text.replace('  base 1.0.0  MIT  LICENSE-MIT', '  base 1.0.0 MIT LICENSE-MIT')))
        self.assertNotIn('base 1.0.0', P.parse_index(text.replace('  base 1.0.0  MIT  LICENSE-MIT', '  base  MIT  LICENSE-MIT')))
        self.assertNotIn('base 1.0.0', P.parse_index(text.replace('  base 1.0.0  MIT  LICENSE-MIT', '  base 1.0.0  MIT  x  y')))


class TheRecord(unittest.TestCase):
    """The real record and the repository, on their own: every name it uses
    defined, every crate pinned whole, NOTICE holding every notice whole,
    every licence file the package needs at hand."""

    def setUp(self):
        with open(P.RECORD) as f:
            self.r = json.load(f)

    def test_every_added_crate_has_its_checksum_features_licence_and_files(self):
        built = {k for k, v in self.r['adds'].items() if v.get('built') is not False}
        self.assertLessEqual(built, set(self.r['licences']))
        self.assertFalse(set(self.r['licences']) & (set(self.r['adds']) - built))
        for k, v in self.r['adds'].items():
            self.assertRegex(v['checksum'], r'^[0-9a-f]{64}$', k)
            self.assertEqual(v['features'], sorted(v['features']), k)
            self.assertTrue(P.alternatives(v['licence']), k)
            self.assertTrue(self.r['licences'][k] if k in built else v['not-built'], k)

    def test_every_compiled_file_is_an_added_crates_and_names_defined_notices(self):
        for k, files in self.r['compiled'].items():
            self.assertIn(k, self.r['adds'])
            for f, v in files.items():
                for n in P.notices_of(v):
                    self.assertIn(n, self.r['notices'], f'{k} {f}')

    def test_every_notice_says_where_it_comes_from_and_is_whole_in_notice(self):
        for n, e in self.r['notices'].items():
            self.assertTrue(e['why'], n)
            self.assertIsInstance(e['text'], list, n)
            self.assertIn('licence', e, n)
        self.assertEqual(P.check_notice(self.r, P.read(os.path.join(P.ROOT, 'NOTICE'))), [])

    def test_every_crate_naming_no_copyright_holder_says_why(self):
        for k, why in self.r['no-copyright'].items():
            self.assertRegex(k, r'^\S+ \S+$')
            self.assertTrue(why, k)
        self.assertEqual(P.record_misses(self.r), [])

    def test_the_licence_files_from_elsewhere_are_here_as_recorded(self):
        for k, files in self.r['licences'].items():
            for f, v in files.items():
                h, src = P.licence_entry(v)
                if src:
                    self.assertEqual(P.sha256(os.path.join(P.ROOT, src)), h, f'{k} {f}')
                    self.assertTrue(v['why'], f'{k} {f}')

    def test_the_repositorys_licences_are_whole(self):
        self.assertEqual(P.lacks(P.norm(P.read(os.path.join(P.ROOT, 'LICENSE'))), 'MIT'), [])
        self.assertEqual(P.lacks(P.norm(P.read(os.path.join(P.ROOT, 'LICENSE-APACHE'))), 'Apache-2.0'), [])
        self.assertTrue(any(d.startswith('licenses/fonts/OFL') for d in P.repo_files(P.ROOT)))

    def test_hayro_is_pinned_exactly_with_its_defaults_off(self):
        h = self.r['manifest']['hayro']
        self.assertTrue(h['version'].startswith('='))
        self.assertIs(h['default-features'], False)
        self.assertEqual(sorted(h['features']), sorted(self.r['adds'][f"hayro {h['version'][1:]}"]['features']))


def quick(ms, n, rc=2):
    return [{'ms': ms, 'rc': rc} for _ in range(n)]


def run(n, start=10.0):
    return {'rc': 0, 'rows': [{'open': 'ok', 'rendered': 1, 'render_errors': [], 'start_ms': start, 'spawns': i + 1} for i in range(n)]}


def frame(launch_to=900.0, main_to=700.0, exec_to=20.0, rc=0):
    return {'rc': rc, 'launch_epoch_ms': 1.7e12, 'first_frame_epoch_ms': 1.7e12 + launch_to, 'main_to_first_frame_ms': main_to,
            'exec_to_main_ms': exec_to}


def evidence():
    return {
        'runner': {'image': 'ubuntu24 1', 'cpus': 4, 'cpu': 'x', 'kernel': '6'},
        'size': {'off': {'bytes': 30_000_000, 'sections': {'.text': 20_000_000, '.rodata': 5_000_000}},
                 'on': {'bytes': 36_000_000, 'sections': {'.text': 24_000_000, '.rodata': 6_500_000}}},
        'process_start': {'off': quick(5.0, P.RUNS), 'on': quick(5.5, P.RUNS)},
        'helper_first': [run(1, 20.0) for _ in range(P.FIRST_STARTS)],
        'helper_respawn': run(1 + P.RESPAWNS),
        'frame': {'display': 'Xvfb, lavapipe', 'off': [frame() for _ in range(P.FRAMES)],
                  'on': [frame(950.0, 740.0, 21.0) for _ in range(P.FRAMES)]},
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
        self.assertEqual(got['helper'], {'first': (20.0, 20.0), 'respawn': (10.0, 10.0), 'respawn_run_first': 10.0})
        self.assertEqual(got['frame'], {'off': (900.0, 700.0, 20.0), 'on': (950.0, 740.0, 21.0)})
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
        self.fails(e, 'process start to exit: the feature adds 5.01 ms')

    def test_the_process_start_is_judged_by_its_medians(self):
        e = evidence()
        # A few slow runs on, the median unmoved.
        e['process_start']['on'][:10] = quick(500.0, 10)
        self.assertEqual(self.misses(e), [])

    def test_process_runs_short_wrong_or_without_a_time_fail(self):
        e = evidence()
        e['process_start']['off'] = quick(5.0, P.RUNS - 1)
        self.fails(e, f'process start to exit, the feature off: {P.RUNS - 1} runs, {P.RUNS} expected')
        e = evidence()
        e['process_start']['on'][3] = {'ms': 5.0, 'rc': 0}
        self.fails(e, 'process start to exit, the feature on: 1 runs without a time or not exiting 2')
        e = evidence()
        e['process_start']['on'][3] = {'ms': math.nan, 'rc': 2}
        self.fails(e, 'process start to exit, the feature on: 1 runs')
        e = evidence()
        e['process_start'] = {}
        self.fails(e, 'process start to exit, the feature off: no runs')

    def test_each_helper_cohort_is_judged_at_its_thresholds(self):
        for name, label in (('first', 'helper first starts'), ('respawn', 'helper respawns')):
            def at(ms, one=None):
                e = evidence()
                if name == 'first':
                    e['helper_first'] = [run(1, ms) for _ in range(P.FIRST_STARTS)]
                    if one is not None:
                        e['helper_first'][7] = run(1, one)
                else:
                    e['helper_respawn'] = run(1 + P.RESPAWNS, ms)
                    if one is not None:
                        e['helper_respawn']['rows'][7]['start_ms'] = one
                return e
            self.assertEqual(self.misses(at(P.HELPER_START_MEDIAN_MAX_MS)), [], name)
            self.fails(at(P.HELPER_START_MEDIAN_MAX_MS + 0.1), f'{label}: median 50.1 ms')
            self.assertEqual(self.misses(at(10.0, P.HELPER_START_MAX_MS)), [], name)
            self.fails(at(10.0, P.HELPER_START_MAX_MS + 0.1), f'{label}: one took 250.1 ms')

    def test_cached_respawns_dont_outvote_slow_first_starts(self):
        e = evidence()
        e['helper_first'] = [run(1, 60.0) for _ in range(P.FIRST_STARTS)]
        e['helper_respawn'] = run(1 + P.RESPAWNS, 5.0)
        self.fails(e, 'helper first starts: median 60.0 ms')

    def test_the_respawn_runs_own_first_start_is_not_a_respawn(self):
        e = evidence()
        e['helper_respawn']['rows'][0]['start_ms'] = 240.0
        misses, got = P.check_cost(e)
        self.assertEqual(misses, [])
        self.assertEqual(got['helper']['respawn'], (10.0, 10.0))
        self.assertEqual(got['helper']['respawn_run_first'], 240.0)

    def test_spawn_counts_missing_or_not_advancing_fail(self):
        e = evidence()
        del e['helper_respawn']['rows'][9]['spawns']
        self.fails(e, 'helper respawns: file 9 reports no spawn count')
        e = evidence()
        e['helper_respawn']['rows'][9]['spawns'] = True
        self.fails(e, 'helper respawns: file 9 reports no spawn count')
        e = evidence()
        e['helper_respawn']['rows'][9]['spawns'] = 9
        self.fails(e, 'helper respawns: file 9 reports 9 spawns, 10 expected')
        e = evidence()
        e['helper_respawn']['rows'][9]['spawns'] = 12
        self.fails(e, 'helper respawns: file 9 reports 12 spawns, 10 expected')
        e = evidence()
        e['helper_first'][4]['rows'][0]['spawns'] = 2
        self.fails(e, 'helper first start 4: file 0 reports 2 spawns, 1 expected')
        e = evidence()
        e['cold']['helper'][2]['rows'][0]['spawns'] = 0
        self.fails(e, 'cold helper start 2: file 0 reports 0 spawns, 1 expected')

    def test_a_helper_run_short_failed_or_without_a_start_fails(self):
        e = evidence()
        e['helper_respawn'] = run(P.RESPAWNS)
        self.fails(e, f'helper respawns: {P.RESPAWNS} files reported, {P.RESPAWNS + 1} expected')
        e = evidence()
        e['helper_respawn']['rc'] = 1
        self.fails(e, 'helper respawns: the run exited 1')
        e = evidence()
        del e['helper_respawn']['rows'][4]['start_ms']
        self.fails(e, 'helper respawns: file 4 reports no start')
        e = evidence()
        e['helper_respawn']['rows'][4]['start_ms'] = 0
        self.fails(e, 'helper respawns: file 4 reports no start')
        e = evidence()
        e['helper_respawn']['rows'][2]['open'] = 'helper:deadline:open'
        self.fails(e, 'helper respawns: file 2 not opened and drawn')
        e = evidence()
        e['helper_respawn']['rows'][2]['render_errors'] = [[0, 'helper:gone:render']]
        self.fails(e, 'helper respawns: file 2 not opened and drawn')
        e = evidence()
        e['helper_respawn']['rows'][2]['rendered'] = 0
        self.fails(e, 'helper respawns: file 2 not opened and drawn')
        e = evidence()
        del e['helper_respawn']
        self.fails(e, 'helper respawns: the run exited None')
        e = evidence()
        e['helper_first'] = e['helper_first'][:-1]
        self.fails(e, f'helper first start: {P.FIRST_STARTS - 1} runs, {P.FIRST_STARTS} expected')
        e = evidence()
        e['helper_first'][3] = run(2)
        self.fails(e, 'helper first start 3: 2 files reported, 1 expected')
        e = evidence()
        del e['helper_first']
        self.fails(e, 'helper first start: no runs')

    def test_the_first_frame_is_reported_not_judged(self):
        e = evidence()
        e['frame']['on'] = [frame(9000.0, 8000.0) for _ in range(P.FRAMES)]
        misses, got = P.check_cost(e)
        self.assertEqual(misses, [])
        self.assertEqual(got['frame']['on'], (9000.0, 8000.0, 20.0))

    def test_first_frame_evidence_incomplete_fails(self):
        e = evidence()
        e['frame'] = None
        self.fails(e, 'first frame: not measured')
        e = evidence()
        e['frame']['off'] = e['frame']['off'][:-1]
        self.fails(e, f'first frame, the feature off: {P.FRAMES - 1} runs, {P.FRAMES} expected')
        e = evidence()
        del e['frame']['on']
        self.fails(e, 'first frame, the feature on: no runs')
        for k, v in (('rc', 2), ('rc', None), ('main_to_first_frame_ms', None), ('exec_to_main_ms', math.nan),
                     ('first_frame_epoch_ms', 0), ('launch_epoch_ms', None)):
            e = evidence()
            e['frame']['on'][5][k] = v
            self.fails(e, 'first frame, the feature on: run 5 reported no first frame')
        e = evidence()
        e['frame']['off'][1] = {'rc': 2, 'launch_epoch_ms': 1.0, 'stderr': 'unknown argument --bench-first-frame'}
        self.fails(e, 'first frame, the feature off: run 1 reported no first frame (exit 2)')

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
        self.fails(e, 'cold process start to exit, the feature off')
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
        self.assertIn("each a fresh desk process's first, warm: median / max of 21 | — | 20.0 / 20.0 ms |", t)
        self.assertIn("respawns within one process, warm: median / max of 50 (that process's first: 10.0 ms) | — | 10.0 / 10.0 ms |", t)
        self.assertIn('| launch to first frame presented (`--bench-first-frame`, Xvfb, lavapipe), median of 15 | 900.0 ms | 950.0 ms | +50.0 ms | reported | — |', t)
        self.assertIn('early-exit proxy', t)
        self.assertIn('ok: within every proposed threshold', t)
        # Partial evidence still makes a table, with its misses.
        e = evidence()
        del e['helper_respawn']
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
