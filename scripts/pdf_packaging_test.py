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
and checks a small engine's package (a crate vendoring C among its crates),
then each file of it missing, extra or changed against its source, an index
that agrees with a changed package, crates found and not audited, and
licences that aren't whole: each licence's text with a clause of its terms
taken out, or a word changed. `cost` is fed complete evidence
inside every threshold, then evidence at each threshold (it passes) and
past it, short, malformed or missing (it fails). The real record and NOTICE
are checked for their own consistency. No Rust build: the desk's linkage
is read from small executables the C compiler and linker make here (cc,
ar, strip; readelf to compare): a library built in, one needed, one of
no stated kind the linker took static, one recorded absent and there."""
import atexit, copy, functools, hashlib, importlib.util, json, math, os, re, shutil, subprocess, sys, tarfile, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, 'pdf-packaging.py')
spec = importlib.util.spec_from_file_location('pdf_packaging', SCRIPT)
P = importlib.util.module_from_spec(spec)
spec.loader.exec_module(P)

REG = '/home/u/.cargo/registry/src/index.crates.io-x'
DISCLAIMER = ('THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, '
              'INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE '
              'DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, '
              'SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR '
              'SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, '
              'WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE '
              'OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.')
LIC_TEXT = ('Copyright 2001 Lic. Redistribution and use in source and binary forms, with or without modification, '
            'are permitted provided that the following conditions are met: Redistributions of source code must retain '
            'the above copyright notice, this list of conditions and the following disclaimer. Redistributions in '
            'binary form must reproduce the above copyright notice, this list of conditions and the following '
            'disclaimer in the documentation and/or other materials provided with the distribution. Neither the name '
            'of Lic nor the names of its contributors may be used to endorse or promote products derived from this '
            'software without specific prior written permission. ' + DISCLAIMER)
ATTRIBUTION = 'Based on source code originally developed in the Old project. Copyright (c) 2002-2007, old.org'
MIT_TEXT = ('Copyright (c) 2019 Someone\n\nPermission is hereby granted, free of charge, to any person obtaining a copy of this\n'
            'software and associated documentation files (the “Software”), to deal in the Software without restriction,\n'
            'including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or\n'
            'sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the\n'
            'following conditions:\n\nThe above copyright notice and this permission notice shall be included in all\n'
            'copies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND,\n'
            'EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR\n'
            'PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES\n'
            'OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION\n'
            'WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.\n')
# The Apache License as the Apache Software Foundation publishes it.
with open(os.path.join(HERE, 'pdf-licences', 'apache.org', 'LICENSE-2.0.txt')) as f:
    APACHE_TEXT = f.read()
# What #243's checks took for whole until round 5: a heading, a copyright
# and a few phrases (R243-03, round 4: "the tests accept abbreviated texts").
ABRIDGED = {
    'MIT': ('Copyright (c) 2019 Someone\n\nPermission is hereby granted, free of charge, to any person obtaining a copy '
            'of this software.\n\nThe above copyright notice and this permission notice shall be included in all\n'
            'copies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF '
            'ANY KIND.\n'),
    'Apache-2.0': ('Apache License\n  Version 2.0, January 2004\n\nTERMS AND CONDITIONS FOR USE, REPRODUCTION, AND '
                   'DISTRIBUTION\n\n4. Redistribution. ...\n\n7. Disclaimer of Warranty. ...\n\nEND OF TERMS AND CONDITIONS\n'),
    'BSD-3-Clause': LIC_TEXT.replace(DISCLAIMER, 'THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND '
                                     'ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF '
                                     'MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE '
                                     'COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DAMAGES, EVEN IF ADVISED OF THE '
                                     'POSSIBILITY OF SUCH DAMAGE.'),
}


def canonical(lic, holder='2019 Someone'):
    """`lic`'s whole text as its SPDX template writes it (each part it may
    leave out in); one that has a copyright line names `holder`."""
    text = P.template(lic).text()
    if lic in P.COPYRIGHTED:
        text = re.sub(r'(?m)^[ \t]*Copyright[^\n]*$', f'Copyright (c) {holder}', text, count=1)
    return text


def without(text, start, end):
    """`text` with what runs from `start` to `end` (both included) taken out."""
    i = text.index(start)
    j = text.index(end, i) + len(end)
    return text[:i] + text[j:]


# Each licence the check knows, whole, and what may not be taken out of it:
# a sentence or clause that is part of its terms, each (start, end).
LICENCES = {
    'MIT': (MIT_TEXT, [('The above copyright notice', 'portions of the Software.'), ('IN NO EVENT SHALL', 'DEALINGS IN THE SOFTWARE.'),
                       ('to deal in the Software', 'without restriction,'), ('EXPRESS OR IMPLIED,', 'NONINFRINGEMENT.')]),
    'Apache-2.0': (APACHE_TEXT, [('3. Grant of Patent License.', 'date such litigation is filed.'),
                                 ('(d) If the Work includes a "NOTICE" text file', 'as modifying the License.'),
                                 ('8. Limitation of Liability.', 'possibility of such damages.'),
                                 ('7. Disclaimer of Warranty.', 'under this License.'),
                                 ('(b) You must cause any modified files', 'changed the files; and')]),
    'BSD-3-Clause': (LIC_TEXT, [('Neither the name', 'written permission. '), ('IN NO EVENT SHALL', 'SUCH DAMAGE.'),
                                ('Redistributions in binary form', 'with the distribution. ')]),
    'BSD-2-Clause': (canonical('BSD-2-Clause'), [('Redistributions in binary form', 'with the distribution.'),
                                                 ('IN NO EVENT SHALL', 'SUCH DAMAGE.')]),
    'ISC': (canonical('ISC'), [('provided that the above copyright notice', 'appear in all copies.'),
                               ('IN NO EVENT SHALL', 'PERFORMANCE OF THIS SOFTWARE.')]),
    '0BSD': (canonical('0BSD'), [('IN NO EVENT SHALL', 'PERFORMANCE OF THIS SOFTWARE.')]),
    'Zlib': (canonical('Zlib'), [('Altered source versions', 'the original software.'),
                                 ('This notice may not be removed', 'source distribution.')]),
    'Unicode-3.0': (canonical('Unicode-3.0'), [('Except as contained in this notice', 'authorization of the copyright holder.'),
                                               ('IN NO EVENT SHALL', 'DATA FILES OR SOFTWARE.')]),
    'Unlicense': (canonical('Unlicense'), [('In jurisdictions that recognize copyright laws', 'software under copyright law.')]),
    'CC0-1.0': (canonical('CC0-1.0'), [('3. Public License Fallback.', 'Affirmer\'s express Statement of Purpose.')]),
    'BSL-1.0': (canonical('BSL-1.0'), [('The copyright notices in the Software', 'source language processor.')]),
    'MPL-2.0': (canonical('MPL-2.0'), [('3.1. Distribution of Source Form', 'Source Code Form.'),
                                       ('6. Disclaimer of Warranty', 'disclaimer.')]),
}
# The Apache License as SynapsCLI's LICENSE had it, and with it the desk's
# LICENSE-APACHE until round 5: three words not the licence's.
SYNAPSCLI_APACHE = (APACHE_TEXT.replace('submitted to Licensor for inclusion', 'submitted to the Licensor for inclusion')
                    .replace('received by Licensor and', 'received by the Licensor and')
                    .replace('excluding those notices that do not', 'excluding any notices that do not'))


# A crate that vendors C (Vend, under its own licence), links what its build
# script builds of it, compiles in data, and has protocol XML: what the
# package's audit finds of it.
VEND_FOUND = ['links: vend', 'C, C++ or assembly sources: vendor/ (2)',
              'its build script links vend (static; search paths: its OUT_DIR and elsewhere)',
              'its build script links vdyn (kind unstated; search paths: its OUT_DIR and elsewhere)',
              'its build script links gone (kind unstated; search paths: its OUT_DIR and elsewhere)',
              "directories named for others' code: vendor/ (4)",
              'licence files below its root: vendor/COPYING, vendor/LICENSES/Zlib.txt', 'XML with a <copyright>: protocol/ (1)',
              'compiled data: data/table.bin']
VEND_LINKS = {'vend': {'mode': 'static', 'why': 'its build script builds it of vendor/'},
              'vdyn': {'mode': 'dynamic', 'needed': 'libvdyn.so.1', 'imports': ['vdyn_open'], 'why': "the system's"},
              'gone': {'mode': 'unused', 'library': 'libgone.so', 'symbols': 'gone_', 'marks': ['GONE_MARK'],
                       'why': 'nothing the desk calls uses it'}}
VEND_COPYING = canonical('BSD-2-Clause', '2010 Vend Authors')
PROTOCOL = ('<?xml version="1.0"?>\n<protocol name="p">\n  <copyright><![CDATA[\n    Copyright © 2012 Proto Authors\n\n'
            '    SPDX-License-Identifier: MIT\n  ]]></copyright>\n  <interface name="p" version="1"/>\n</protocol>\n')


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


# Real executables, as the C compiler and linker make them (the checker
# reads the desk's ELF): the small engine's desk builds Vend in (`vend`, a
# static library), needs Vdyn, a shared library (libvdyn.so.1), and has
# none of Gone. Each other kind, one way otherwise: Vdyn built in from its
# static library (no shared one where the linker looks: the fallback),
# Gone needed or built in, or the desk with a search path of its own.
ELF_DIR = tempfile.mkdtemp()
atexit.register(shutil.rmtree, ELF_DIR, True)
LIBS = {'vend': 'int vend(void) { return 2; }\n',
        'vdyn': 'static const char mark[] = "VDYN_MARK";\nint vdyn_open(void) { return mark[0]; }\n',
        'gone': 'static const char mark[] = "GONE_MARK";\nint gone_init(void) { return mark[0]; }\n'}


def cc(*args):
    subprocess.run(['cc', *args], cwd=ELF_DIR, check=True, capture_output=True, timeout=60)


@functools.lru_cache(maxsize=None)
def desk_elf(kind='desk'):
    """The path of an executable of that kind, made once."""
    if not os.path.exists(os.path.join(ELF_DIR, 'shared')):
        os.makedirs(os.path.join(ELF_DIR, 'shared'))
        for n, src in LIBS.items():
            with open(os.path.join(ELF_DIR, f'{n}.c'), 'w') as f:
                f.write(src)
            cc('-c', '-fPIC', f'{n}.c', '-o', f'{n}.o')
            os.makedirs(os.path.join(ELF_DIR, f'static-{n}'))
            subprocess.run(['ar', 'rcs', f'static-{n}/lib{n}.a', f'{n}.o'], cwd=ELF_DIR, check=True, capture_output=True)
            cc('-shared', f'-Wl,-soname,lib{n}.so.1', f'{n}.o', '-o', f'shared/lib{n}.so')
    gone = kind.startswith('gone')
    with open(os.path.join(ELF_DIR, f'{kind}.c'), 'w') as f:
        f.write('int vend(void); int vdyn_open(void); int gone_init(void);\n'
                f"int main(void) {{ return vend() + vdyn_open(){' + gone_init()' if gone else ''}; }}\n")
    # As a build script asks: `vend` static, `vdyn` (and `gone`) of no
    # stated kind, which the linker takes from the first directory that
    # has either a shared or a static library.
    paths = ['-Lstatic-vend'] + (['-Lstatic-gone'] if kind == 'gone-static' else [])
    paths += ['-Lstatic-vdyn' if kind == 'fallback' else '-Lshared']
    libs = ['-Wl,-Bstatic', '-lvend', '-Wl,-Bdynamic', '-lvdyn'] + (['-lgone'] if gone else [])
    cc(f'{kind}.c', '-o', kind, *paths, *libs, *(['-Wl,-rpath,$ORIGIN/lib'] if kind == 'runpath' else []))
    subprocess.run(['strip', kind], cwd=ELF_DIR, check=True, capture_output=True)
    return os.path.join(ELF_DIR, kind)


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
        'components': {'vend-sys 1.0.0': {'found': VEND_FOUND, 'what': 'Vend (C), bundled in vendor/, built into the library it links',
                                          'licences': ['vendor/COPYING', 'XML-COPYRIGHTS.txt'], 'links': copy.deepcopy(VEND_LINKS)},
                       'base 1.0.0': {'found': ['notices at its root: COPYRIGHT'], 'what': 'its own copyright statement: no one else\'s',
                                      'licences': ['COPYRIGHT']},
                       'eng 1.0.0': {'found': ['compiled data: assets/font.pfb'], 'what': 'the font: NOTICE carries its notice',
                                     'licences': ['LICENSE-MIT']}},
        'external': {'libvdyn.so.1': "Vdyn, the system's", 'libc.so.6': 'the C library'},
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
        for cut in LICENCES['BSD-3-Clause'][1] + [('Redistribution and use', 'conditions are met: '), ('INCIDENTAL,', 'EXEMPLARY,')]:
            r = record()
            r['notices']['lic']['text'] = ['Lic (the font):', without(LIC_TEXT, *cut)]
            self.fails("record: notice 'lic''s text is not the whole BSD-3-Clause licence", rec=r)
        r = record()
        r['notices']['lic']['text'] = ['Lic (the font):', 'Copyright 2001 Lic.']
        self.fails("record: notice 'lic''s text is not the whole BSD-3-Clause licence", rec=r)
        self.assertEqual(self.check(), [])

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
        w('repo/LICENSE', MIT_TEXT.replace('2019 Someone', '2026 The Desk'))
        w('repo/LICENSE-APACHE', APACHE_TEXT.replace('[yyyy] [name of copyright owner]', '2025 The Desk'))
        w('repo/crates/synaps-desktop/assets/fonts/OFL-Sans.txt', 'SIL Open Font License 1.1\n')
        w('repo/crates/synaps-desktop/assets/fonts/Sans.ttf', 'not a licence')
        w('repo/vendor/helper/LICENSE', LIC_TEXT)
        w('repo/crates/client/Cargo.toml', '[package]\nname = "client"\nversion = "0.0.1"\nlicense = "MIT"\n')
        reg = os.path.join(d, 'registry')
        self.crates = {k: os.path.join(reg, k.replace(' ', '-')) for k in list(r['adds']) + ['base 1.0.0', 'vend-sys 1.0.0']}
        # A crate the desk had before the feature (MIT, like Tokio); the
        # desk's own crate; a crate from git, its licence and licence file
        # its workspace's; a -sys crate vendoring C.
        w('registry/base-1.0.0/Cargo.toml', '[package]\nname = "base"\nversion = "1.0.0"\nlicense = "MIT"\n')
        w('registry/base-1.0.0/LICENSE-MIT', MIT_TEXT)
        w('registry/base-1.0.0/COPYRIGHT', 'Copyright (c) 2019 Someone, and its contributors.\n')
        w('registry/base-1.0.0/src/lib.rs', '')
        w('git/checkouts/cards-0123/e764803/.cargo-ok', '')
        w('git/checkouts/cards-0123/e764803/Cargo.toml', '[workspace]\nmembers = ["crates/*"]\n[workspace.package]\nlicense = "MIT"\n')
        w('git/checkouts/cards-0123/e764803/LICENSE', MIT_TEXT)
        w('git/checkouts/cards-0123/e764803/crates/other/LICENSE', 'not this crate\'s')
        w('git/checkouts/cards-0123/e764803/crates/cards/Cargo.toml', '[package]\nname = "cards"\nversion = "0.1.0"\nlicense.workspace = true\n')
        w('registry/vend-sys-1.0.0/Cargo.toml', '[package]\nname = "vend-sys"\nversion = "1.0.0"\nlicense = "MIT"\nlinks = "vend"\n')
        w('registry/vend-sys-1.0.0/LICENSE-MIT', MIT_TEXT)
        w('registry/vend-sys-1.0.0/src/lib.rs', '')
        w('registry/vend-sys-1.0.0/vendor/vend.c', 'int vend(void) { return 1; }\n')
        w('registry/vend-sys-1.0.0/vendor/vend.h', 'int vend(void);\n')
        w('registry/vend-sys-1.0.0/vendor/COPYING', VEND_COPYING)
        w('registry/vend-sys-1.0.0/vendor/LICENSES/Zlib.txt', canonical('Zlib', '2011 Vend Authors'))
        w('registry/vend-sys-1.0.0/protocol/p.xml', PROTOCOL)
        w('registry/vend-sys-1.0.0/tests/t.xml', PROTOCOL.replace('Proto Authors', 'Test Authors'))
        w('registry/vend-sys-1.0.0/assets/copyright.svg', '<svg/>')
        w('registry/vend-sys-1.0.0/data/table.bin', 'data')
        w('registry/vend-sys-1.0.0/.github/LICENSE', 'hidden')
        w('registry/eng-1.0.0/src/lib.rs', '')
        w('registry/eng-1.0.0/assets/font.pfb', '')
        w('registry/eng-1.0.0/LICENSE-APACHE', APACHE_TEXT)
        w('registry/eng-1.0.0/LICENSE-MIT', MIT_TEXT)
        w('registry/helper-2.0.0/Cargo.toml', '[package]\nname = "helper"\nversion = "2.0.0"\nlicense = "BSD-3-Clause AND MIT"\n')
        w('registry/helper-2.0.0/LICENSE.MIT', MIT_TEXT)
        w('registry/eng-1.0.0/Cargo.toml', '[package]\nname = "eng"\nversion = "1.0.0"\nlicense = "Apache-2.0 OR MIT"\n')
        w('registry/mac-1.0.0/Cargo.toml', '[package]\nname = "mac"\nversion = "1.0.0"\nlicense = "MIT/Apache-2.0"\n')
        w('registry/mac-1.0.0/LICENSE-MIT', MIT_TEXT)
        exe = self.path('elsewhere/out/release/synaps-desktop')
        os.makedirs(os.path.dirname(exe), exist_ok=True)
        shutil.copyfile(desk_elf(), exe)
        os.chmod(exe, 0o755)
        lines = []
        self.vend_out = self.path('elsewhere/bd/release/build/vend-sys/89abcdef01234567/out')
        for k, files in (('eng 1.0.0', ['src/lib.rs', 'src/gen/table.rs', 'assets/font.pfb']), ('helper 2.0.0', ['src/lib.rs']),
                         ('mac 1.0.0', ['src/lib.rs'])):
            n = k.split(' ')[0]
            out = (os.path.join(d, 'elsewhere', 'bd', 'release', 'build', n, '0123456789abcdef', 'out') if layout == 'new'
                   else os.path.join(d, 'elsewhere', 'target', 'release', 'deps'))
            lib = os.path.join(out, f'lib{n}-0123456789abcdef.' + ('so' if n == 'mac' else 'rlib'))
            w(os.path.relpath(lib, d), '')
            w(os.path.relpath(os.path.join(out, f'{n}-0123456789abcdef.d'), d), dtext(self.crates[k], files, out))
            lines.append(artifact(k, self.crates[k], lib, kind='proc-macro' if n == 'mac' else 'lib'))
        for k, pid, crate, files in (
                ('base 1.0.0', None, self.crates['base 1.0.0'], ['src/lib.rs', 'README.md']),
                ('client 0.0.1', f"path+file://{d}/repo/crates/client#0.0.1", self.path('repo/crates/client'), ['src/lib.rs']),
                ('cards 0.1.0', 'git+https://github.com/o/cards?rev=e76#cards@0.1.0',
                 self.path('git/checkouts/cards-0123/e764803/crates/cards'), ['src/lib.rs']),
                ('vend-sys 1.0.0', None, self.crates['vend-sys 1.0.0'], ['src/lib.rs', 'data/table.bin'])):
            n = k.split(' ')[0]
            deps = self.path('elsewhere/bd/release/deps')
            lib = os.path.join(deps, f'lib{n}-0123456789abcdef.rlib')
            w(os.path.relpath(lib, d), '')
            w(os.path.relpath(os.path.join(deps, f'{n}-0123456789abcdef.d'), d), dtext(crate, files, deps))
            lines.append(artifact(k, crate, lib, **({'package_id': pid} if pid else {})))
        lines.append(json.dumps({'reason': 'build-script-executed', 'package_id': 'registry+https://x#vend-sys@1.0.0',
                                 'linked_libs': ['static=vend', 'vdyn', 'gone'],
                                 'linked_paths': [f'native={self.vend_out}', 'native=/usr/lib/vdyn'], 'cfgs': [], 'env': [],
                                 'out_dir': self.vend_out}))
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

    def record(self, r):
        self.write('record.json', json.dumps(r))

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

    def units(self):
        text = P.read(self.path('build.jsonl'))
        units, desk, misses = P.read_build(text)
        assert misses == [], misses
        return units, desk, P.build_scripts(text), P.dep_infos(record(), units, P.read, every=True)[0]


# The package of the small engine: every file, as each source has it.
PACKAGE = sorted(['synaps-desktop', 'NOTICE', 'LICENSE', 'LICENSE-APACHE', 'licenses/README.txt', 'licenses/fonts/OFL-Sans.txt',
                  'licenses/crates/eng-1.0.0/LICENSE-APACHE', 'licenses/crates/eng-1.0.0/LICENSE-MIT',
                  'licenses/crates/helper-2.0.0/LICENSE', 'licenses/crates/helper-2.0.0/LICENSE.MIT',
                  'licenses/crates/mac-1.0.0/LICENSE-MIT', 'licenses/crates/base-1.0.0/COPYRIGHT', 'licenses/crates/base-1.0.0/LICENSE-MIT',
                  'licenses/crates/cards-0.1.0/LICENSE', 'licenses/crates/vend-sys-1.0.0/LICENSE-MIT',
                  'licenses/crates/vend-sys-1.0.0/vendor/COPYING', 'licenses/crates/vend-sys-1.0.0/vendor/LICENSES/Zlib.txt',
                  'licenses/crates/vend-sys-1.0.0/XML-COPYRIGHTS.txt'])


def repack(pkg, tar):
    with tarfile.open(tar, 'w:gz') as t:
        t.add(pkg, arcname=P.PKG)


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
        self.assertEqual(names, [f'{P.PKG}/{n}' for n in PACKAGE])
        self.assertIn("the licence files of the 6 other crates the build compiled (12 files: 2 below a crate's root, 1 not in its "
                      "archive, 1 from a git repository's root, 1 made of XML files' <copyright>)", out)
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
        self.assertIn('- package: licenses/crates/base-1.0.0/LICENSE-MIT, not expected\n', out)

    def test_package_check_reads_each_crates_sources_not_the_package(self):
        # Round 5 (R243-03): what the package must hold comes from the
        # crates' sources where the check runs, not from the package's index.
        tar = self.t.path('pkg.tar.gz')
        self.assertEqual(self.t.run('package', **{'--out': tar})[0], 0)
        shutil.move(self.t.path('registry/base-1.0.0'), self.t.path('away'))
        rc, out, err = self.t.run('package-check', tar)
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1)
        self.assertIn(f"- package: base 1.0.0's sources are not at {self.t.path('registry/base-1.0.0')} (`cargo fetch --locked` "
                      "puts them there)\n", out)
        shutil.move(self.t.path('away'), self.t.path('registry/base-1.0.0'))
        self.t.write('registry/base-1.0.0/LICENSE-MIT', MIT_TEXT.replace('2019 Someone', '2020 Someone Else'))
        rc, out, _ = self.t.run('package-check', tar)
        self.assertEqual(rc, 1)
        self.assertIn('- package: licenses/crates/base-1.0.0/LICENSE-MIT is not as its source has it\n', out)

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
        os.remove(self.t.path('registry/base-1.0.0/COPYRIGHT'))
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- package: base 1.0.0 has no licence file, and none is recorded\n', out)
        self.assertIn('- package: no licence files for base 1.0.0, which the build compiled\n', out)
        # Recorded, from its repository, it passes.
        r = record()
        r['licences']['base 1.0.0'] = {'LICENSE-MIT': {'sha256': sha(MIT_TEXT), 'from': 'vendor/helper/LICENSE.MIT', 'why': 'none in its archive'}}
        del r['components']['base 1.0.0']
        self.t.write('repo/vendor/helper/LICENSE.MIT', MIT_TEXT)
        self.t.record(r)
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 0, out + err)
        self.assertIn('  base 1.0.0  MIT  LICENSE-MIT (not in its archive: from its repository)\n',
                      tarfile.open(self.t.path('pkg.tar.gz')).extractfile(f'{P.PKG}/{P.INDEX}').read().decode())

    def old_package(self, edit):
        """The package, `edit`ed (a function of its directory), and its
        index rewritten to agree with it: what the checks before round 5
        took for the package, as they read the index."""
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 0, out + err)
        old = self.t.path('old')
        with tarfile.open(self.t.path('pkg.tar.gz')) as t:
            t.extractall(old, filter='data')
        pkg = os.path.join(old, P.PKG)
        edit(pkg)
        crates = {}
        for k in sorted(os.listdir(os.path.join(pkg, 'licenses', 'crates'))):
            files = P.walk(os.path.join(pkg, 'licenses', 'crates', k))
            n, v = k.rsplit('-', 1)
            crates[f'{n} {v}'] = {'licence': P.parse_index(P.read(os.path.join(pkg, P.INDEX))).get(f'{n} {v}', {}).get('licence', 'MIT'),
                                  'files': {f: '' for f in files}}
        with open(os.path.join(pkg, P.INDEX), 'w') as f:
            f.write(P.index_text(record(), crates, self.t.path('repo')))
        P.walk.cache_clear()
        repack(pkg, self.t.path('old.tar.gz'))
        rc, out, err = self.t.run('package-check', self.t.path('old.tar.gz'))
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1, out)
        return out

    def test_a_package_without_the_licence_files_below_a_crates_root_fails(self):
        # Round 5 (R243-03, 1): onig_sys's oniguruma/COPYING; here Vend's.
        out = self.old_package(lambda pkg: [os.remove(os.path.join(pkg, 'licenses/crates/vend-sys-1.0.0', f))
                                            for f in ('vendor/COPYING', 'vendor/LICENSES/Zlib.txt', 'XML-COPYRIGHTS.txt')])
        for f in ('vendor/COPYING', 'vendor/LICENSES/Zlib.txt', 'XML-COPYRIGHTS.txt'):
            self.assertIn(f'- package: no licenses/crates/vend-sys-1.0.0/{f}\n', out)

    def test_a_package_whose_index_agrees_with_a_file_gone_or_changed_fails(self):
        # Round 5 (R243-03, 3): the index no longer says what the package
        # must hold, nor a file unpinned go unchecked.
        def edit(pkg):
            os.remove(os.path.join(pkg, 'licenses/crates/base-1.0.0/COPYRIGHT'))
            with open(os.path.join(pkg, 'licenses/crates/eng-1.0.0/LICENSE-MIT'), 'w') as f:
                f.write(without(MIT_TEXT, 'IN NO EVENT SHALL', 'DEALINGS IN THE SOFTWARE.'))
        out = self.old_package(edit)
        self.assertIn('- package: no licenses/crates/base-1.0.0/COPYRIGHT\n', out)
        self.assertIn('- package: licenses/crates/eng-1.0.0/LICENSE-MIT is not as its source has it\n', out)
        self.assertIn('- package: licenses/README.txt is not as its source has it\n', out)

    def test_the_executable_alone_is_no_package(self):
        # What #243's first head uploaded: the desk, nothing else.
        d = self.t.path('only')
        os.makedirs(os.path.join(d, P.PKG))
        os.rename(self.t.exe, os.path.join(d, P.PKG, 'synaps-desktop'))
        tar = self.t.path('only.tar.gz')
        repack(os.path.join(d, P.PKG), tar)
        rc, out, err = self.t.run('package-check', tar)
        self.assertEqual(rc, 1)
        for f in [x for x in PACKAGE if x != 'synaps-desktop']:
            self.assertIn(f'- package: no {f}\n', out)

    def test_a_crate_with_an_unrecorded_licence_file_or_not_built_fails_the_package(self):
        self.t.write('registry/eng-1.0.0/NOTICE', 'more')
        self.t.write('registry/eng-1.0.0/assets/LICENSE-FONT', 'more')
        text = ''.join(line for line in P.read(self.t.path('build.jsonl')).splitlines(True) if 'mac@1.0.0' not in line)
        self.t.write('build.jsonl', text)
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- package: eng 1.0.0 has NOTICE, not recorded', out)
        self.assertIn('- package: eng 1.0.0 has assets/LICENSE-FONT, not recorded', out)
        self.assertIn('- package: no licence files for mac 1.0.0, which the feature adds', out)

    def test_a_crate_stating_no_licence_or_a_recorded_file_missing_fails_the_package(self):
        self.t.write('registry/base-1.0.0/Cargo.toml', '[package]\nname = "base"\nversion = "1.0.0"\n')
        self.t.write('registry/eng-1.0.0/Cargo.toml', '[package]\nname = "eng"\nversion = "1.0.0"\nlicense = "MIT"\n')
        os.remove(self.t.path('repo/vendor/helper/LICENSE'))
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1, out + err)
        self.assertIn('- package: base 1.0.0 states no licence in its manifest\n', out)
        self.assertIn('- package: base 1.0.0 (): no choice of its licences', out)
        self.assertIn("- package: eng 1.0.0 states 'MIT' in its manifest, recorded 'Apache-2.0 OR MIT'\n", out)
        self.assertIn('- package: helper 2.0.0 has no LICENSE (vendor/helper/LICENSE)\n', out)

    def test_package_reads_every_crates_dep_info_for_what_it_compiles(self):
        os.remove(self.t.path('elsewhere/bd/release/deps/vend-sys-0123456789abcdef.d'))
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertNoTraceback(out, err)
        self.assertEqual(rc, 1, out + err)
        self.assertIn("- dep-info: vend-sys 1.0.0's library has none beside it", out)
        self.assertIn(f"- components: vend-sys 1.0.0 found {VEND_FOUND[:-1]}, recorded", out)
        # The cost job's check has no dep-info: it leaves compiled data out.
        rc, out, _ = self.t.run('package-check', self.t.path('pkg.tar.gz'))
        self.assertEqual(rc, 0, out)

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
        self.units, desk, self.scripts, self.infos = self.t.units()
        self.pkg = self.t.path('pkg')
        self.assertEqual(P.assemble(record(), self.t.path('repo'), self.units, desk, self.pkg), [])
        self.compiled = P.compiled_crates(self.units, self.t.path('repo'))

    def tearDown(self):
        self.tmp.cleanup()

    def misses(self, rec=None, infos=True):
        return P.check_package(rec or record(), self.t.path('repo'), self.pkg, self.units, scripts=self.scripts,
                               infos=self.infos if infos else None)

    def fails(self, what, rec=None):
        m = self.misses(rec)
        self.assertTrue(any(what in x for x in m), f'no miss with {what!r}: {m}')
        return m

    def at(self, rel):
        return os.path.join(self.pkg, rel)

    def put(self, rel, text):
        with open(self.at(rel), 'w') as f:
            f.write(text)

    def test_the_package_passes(self):
        self.assertEqual(self.misses(), [])
        self.assertEqual(sorted(self.compiled), ['base 1.0.0', 'cards 0.1.0', 'eng 1.0.0', 'helper 2.0.0', 'mac 1.0.0', 'vend-sys 1.0.0'])
        self.assertEqual(sorted(P.walk(self.pkg)), PACKAGE)

    def test_a_pinned_licence_file_not_as_recorded_at_its_source_fails(self):
        # Round 5 checked the package against the sources and no longer
        # the sources against the record's hashes: a pinned file changed
        # where it comes from (the crate's archive, or the repository) went
        # into the package, and through its check, as changed.
        for rel in ('registry/eng-1.0.0/LICENSE-MIT', 'repo/vendor/helper/LICENSE'):
            with open(self.t.path(rel), 'a') as f:
                f.write('\nOne line more.\n')
        self.assertEqual(P.assemble(record(), self.t.path('repo'), self.units, None, self.pkg), [
            f"package: eng 1.0.0's LICENSE-MIT is not as recorded (its sha256 {sha(MIT_TEXT + chr(10) + 'One line more.' + chr(10))}, "
            f'recorded {sha(MIT_TEXT)})',
            f"package: helper 2.0.0's LICENSE is not as recorded (its sha256 {sha(LIC_TEXT + chr(10) + 'One line more.' + chr(10))}, "
            f'recorded {sha(LIC_TEXT)})'])
        m = self.misses()
        self.assertIn(f"package: eng 1.0.0's LICENSE-MIT is not as recorded (its sha256 "
                      f"{sha(MIT_TEXT + chr(10) + 'One line more.' + chr(10))}, recorded {sha(MIT_TEXT)})", m)
        self.assertEqual(len([x for x in m if 'is not as recorded' in x]), 2, m)

    def test_the_desks_own_crates_are_licensed_by_its_licence_a_vendored_one_is_not_its_own(self):
        units = [{'key': 'client 0.0.1', 'dir': self.t.path('repo/crates/client'), 'source': 'path'},
                 {'key': 'markdown 1.0.0', 'dir': self.t.path('repo/vendor/markdown'), 'source': 'path'},
                 {'key': 'client 0.0.1', 'dir': '/r/client-0.0.1', 'source': 'registry'}]
        self.assertEqual(P.compiled_crates(units, self.t.path('repo')), {'markdown 1.0.0', 'client 0.0.1'})
        self.assertEqual(P.own_crates(self.t.path('repo')), {'client'})
        self.assertEqual(P.own_crates(self.t.path('nowhere')), set())

    def test_a_crate_the_build_compiled_missing_from_the_package_fails(self):
        shutil.rmtree(self.at('licenses/crates/base-1.0.0'))
        self.assertEqual(self.misses(), ['package: no licenses/crates/base-1.0.0/COPYRIGHT',
                                         'package: no licenses/crates/base-1.0.0/LICENSE-MIT'])
        shutil.rmtree(self.at('licenses/crates/eng-1.0.0'))
        self.fails('package: no licenses/crates/eng-1.0.0/LICENSE-APACHE')

    def test_every_file_is_as_its_source_has_it_whatever_the_index_says(self):
        # Round 5 (R243-03, 3): an unpinned crate's file, and the index.
        self.put('licenses/crates/base-1.0.0/LICENSE-MIT', MIT_TEXT.replace('2019 Someone', '2019 Someone Else'))
        self.assertEqual(self.misses(), ['package: licenses/crates/base-1.0.0/LICENSE-MIT is not as its source has it'])
        self.put('licenses/crates/base-1.0.0/LICENSE-MIT', MIT_TEXT)
        self.put(P.INDEX, P.read(self.at(P.INDEX)).replace('  base 1.0.0  MIT  ', '  base 1.0.0  Unlicense OR MIT  '))
        self.assertEqual(self.misses(), ['package: licenses/README.txt is not as its source has it'])

    def test_a_file_missing_extra_or_changed_fails(self):
        os.remove(self.at('NOTICE'))
        self.fails('package: no NOTICE')
        with open(self.at('licenses/crates/eng-1.0.0/LICENSE-MIT'), 'a') as f:
            f.write('x')
        self.fails('package: licenses/crates/eng-1.0.0/LICENSE-MIT is not as its source has it')
        self.put('licenses/extra.txt', 'x')
        self.fails('package: licenses/extra.txt, not expected')
        self.put('licenses/crates/cards-0.1.0/LICENSE-APACHE', APACHE_TEXT)
        self.fails('package: licenses/crates/cards-0.1.0/LICENSE-APACHE, not expected')

    def test_the_repositorys_files_are_what_the_package_must_carry(self):
        with open(self.t.path('repo/NOTICE'), 'a') as f:
            f.write('more\n')
        self.fails('package: NOTICE is not as its source has it')

    def test_the_desk_missing_not_elf_or_not_executable_fails(self):
        os.chmod(self.at('synaps-desktop'), 0o644)
        self.fails('package: synaps-desktop is not executable')
        self.put('synaps-desktop', '#!/bin/sh\n')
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

    def test_a_licence_file_from_elsewhere_must_say_why_of_what_kind_and_be_hashed(self):
        r = record()
        del r['licences']['helper 2.0.0']['LICENSE']['why']
        self.fails('record: helper 2.0.0 LICENSE comes from vendor/helper/LICENSE, saying nothing of why', rec=r)
        r = record()
        r['licences']['helper 2.0.0']['LICENSE']['kind'] = 'found'
        self.fails("record: helper 2.0.0 LICENSE is of no kind of file the package knows ('found')", rec=r)
        r = record()
        r['licences']['eng 1.0.0']['LICENSE-MIT'] = 'abc'
        self.fails('record: eng 1.0.0 LICENSE-MIT has no sha256', rec=r)

    def test_each_kind_of_file_from_elsewhere_is_marked_as_such(self):
        for kind, mark in P.KINDS.items():
            r = record()
            r['licences']['helper 2.0.0']['LICENSE']['kind'] = kind
            crates = P.inventory(r, self.t.path('repo'), self.units)[0]
            self.assertEqual(crates['helper 2.0.0']['files'], {'LICENSE': mark, 'LICENSE.MIT': ''}, kind)
            self.assertIn(f'LICENSE{mark}, LICENSE.MIT\n', P.index_text(r, crates, self.t.path('repo')))

    def recorded(self, **entry):
        """The record with mac's licence file from elsewhere, as `entry`
        says, and the package made with it."""
        r = record()
        r['licences']['mac 1.0.0'] = {'LICENSE-APACHE': dict(entry, why='none in its archive or repository'), 'LICENSE-MIT': sha(MIT_TEXT)}
        shutil.rmtree(self.pkg)
        self.assertEqual(P.assemble(r, self.t.path('repo'), self.units, None, self.pkg), [])
        return r

    def test_a_crates_licence_text_is_never_the_desks_own(self):
        # Round 5 (R243-03, 2): mac's Apache text was the desk's
        # LICENSE-APACHE, the desk's copyright holder's.
        r = self.recorded(sha256=sha(P.read(self.t.path('repo/LICENSE-APACHE'))), **{'from': 'LICENSE-APACHE'})
        self.fails("package: mac 1.0.0's LICENSE-APACHE is the desk's own licence file (its copyright holder's), not mac 1.0.0's", rec=r)
        self.t.write('repo/canon/LICENSE-2.0.txt', APACHE_TEXT)
        r = self.recorded(sha256=sha(APACHE_TEXT), kind='canonical', **{'from': 'canon/LICENSE-2.0.txt'})
        self.assertEqual([m for m in self.misses(r) if 'mac' in m and 'no copyright' not in m], [])

    def test_a_licences_canonical_text_names_no_copyright_holder(self):
        self.t.write('repo/canon/LICENSE-2.0.txt', APACHE_TEXT.replace('[yyyy] [name of copyright owner]', '2025 Someone'))
        r = self.recorded(sha256=sha(P.read(self.t.path('repo/canon/LICENSE-2.0.txt'))), kind='canonical',
                          **{'from': 'canon/LICENSE-2.0.txt'})
        self.fails("package: mac 1.0.0's LICENSE-APACHE, a licence's canonical text, names a copyright holder", rec=r)

    def test_every_licence_an_and_needs_must_be_whole(self):
        cut = without(LIC_TEXT, 'Redistributions in binary form', 'with the distribution. ')
        self.t.write('repo/vendor/helper/LICENSE', cut)
        r = record()
        r['licences']['helper 2.0.0']['LICENSE']['sha256'] = sha(cut)
        self.fails("package: helper 2.0.0 (BSD-3-Clause AND MIT): no choice of its licences has every text whole among its files "
                   "(whole: ['MIT'])", rec=r)

    def test_one_choice_of_an_or_whole_is_enough_and_none_fails(self):
        for expr, ok in (('MIT OR BSD-3-Clause', True), ('(BSD-3-Clause OR Zlib) AND MIT', False), ('BSD-3-Clause', False),
                         ('MIT OR', False), ('MIT WITH Nothing', False), ('GPL-2.0-only', False), ('', False)):
            self.t.write('registry/base-1.0.0/Cargo.toml', f'[package]\nname = "base"\nversion = "1.0.0"\nlicense = "{expr}"\n')
            m = [x for x in self.misses() if 'licenses/README.txt' not in x and 'states no licence' not in x]
            if ok:
                self.assertEqual(m, [], expr)
            else:
                self.assertIn(f'package: base 1.0.0 ({expr}): no choice of its licences has every text whole among its files '
                              "(whole: ['MIT'])", m, expr)

    def test_a_licence_naming_no_copyright_holder_needs_the_record_to_say_so(self):
        bare = MIT_TEXT.replace('Copyright (c) 2019 Someone', '')
        for f in ('LICENSE-MIT', 'COPYRIGHT'):
            self.t.write(f'registry/base-1.0.0/{f}', bare)
            self.put(f'licenses/crates/base-1.0.0/{f}', bare)
        self.fails('package: base 1.0.0 (MIT): no choice of its licences has every text whole among its files (whole: none)')
        r = record()
        r['no-copyright'] = {'base 1.0.0': 'it names none'}
        self.assertEqual(self.misses(r), ['package: licenses/README.txt is not as its source has it'])
        self.put(P.INDEX, P.index_text(r, P.inventory(r, self.t.path('repo'), self.units)[0], self.t.path('repo')))
        self.assertEqual(self.misses(r), [])
        self.assertIn('  base 1.0.0  MIT  COPYRIGHT, LICENSE-MIT  (its licence names no copyright holder)\n', P.read(self.at(P.INDEX)))
        r['no-copyright'] = {'base 1.0.0': ''}
        self.fails('record: base 1.0.0 names no copyright holder, saying nothing of why', rec=r)
        # One that does name one is no exception.
        r['no-copyright'] = {'eng 1.0.0': 'it names none'}
        self.fails('record: eng 1.0.0 names no copyright holder, but its licence files name one', rec=r)

    def test_a_tarball_of_more_than_the_package_fails(self):
        tar = self.t.path('two.tar.gz')
        with tarfile.open(tar, 'w:gz') as t:
            t.add(self.pkg, arcname=P.PKG)
            t.add(self.t.path('repo/NOTICE'), arcname='NOTICE')
        self.assertEqual(P.check_tarball(record(), self.t.path('repo'), tar, self.units),
                         [f"package: {tar} holds ['NOTICE', '{P.PKG}'], not one directory {P.PKG}"])
        self.assertTrue(P.check_tarball(record(), self.t.path('repo'), self.t.path('nope.tar.gz'), self.units)[0].startswith('package: '))

    def test_the_index_names_every_crate_its_licence_and_files(self):
        text = P.read(self.at(P.INDEX))
        for line in ('  helper 2.0.0  BSD-3-Clause AND MIT  LICENSE (not in its archive: from its repository), LICENSE.MIT\n',
                     '  base 1.0.0  MIT  COPYRIGHT, LICENSE-MIT\n', "  cards 0.1.0  MIT  LICENSE (from its git repository's root)\n",
                     '  vend-sys 1.0.0  MIT  LICENSE-MIT, XML-COPYRIGHTS.txt (made from its sources: the <copyright> of each of its XML '
                     'files), vendor/COPYING, vendor/LICENSES/Zlib.txt\n'):
            self.assertIn(line, text)
        self.assertIn('OFL-Sans.txt', text)
        self.assertIn('licenses/crates/  the licence files of every other crate the release build compiled (6)', text)
        crates = P.parse_index(text)
        self.assertEqual(crates['vend-sys 1.0.0']['files']['XML-COPYRIGHTS.txt'], P.GENERATED)
        self.assertEqual(P.index_text(record(), crates, self.t.path('repo')), text)
        # A line it can't read is left out.
        self.assertNotIn('base 1.0.0', P.parse_index(text.replace('  base 1.0.0  MIT  ', '  base 1.0.0 MIT ')))
        self.assertNotIn('base 1.0.0', P.parse_index(text.replace('  base 1.0.0  MIT  ', '  base  MIT  ')))


class Licences(unittest.TestCase):
    """What makes a licence file the whole licence: its SPDX template, every
    word of it (round 5, R243-03: 'whole' checks that weren't)."""

    def test_each_licence_whole_and_without_any_clause_of_its_terms_not(self):
        self.assertEqual(set(LICENCES), set(P.WHOLE))
        for lic, (text, cuts) in LICENCES.items():
            self.assertTrue(P.is_whole(text, lic), lic)
            for start, end in cuts:
                self.assertFalse(P.is_whole(without(text, start, end), lic), f'{lic} without {start!r}…{end!r}')

    def test_a_word_changed_is_not_the_licence(self):
        # SynapsCLI's LICENSE, the desk's LICENSE-APACHE until round 5.
        self.assertFalse(P.is_whole(SYNAPSCLI_APACHE, 'Apache-2.0'))
        self.assertFalse(P.is_whole(MIT_TEXT.replace('without restriction', 'with restriction'), 'MIT'))
        self.assertFalse(P.is_whole(LIC_TEXT.replace('must retain', 'may retain'), 'BSD-3-Clause'))

    def test_the_texts_taken_for_whole_before_round_5_are_not(self):
        for lic, text in ABRIDGED.items():
            self.assertFalse(P.is_whole(text, lic), lic)

    def test_only_what_the_template_leaves_open_may_differ(self):
        # Its title, copyright line, numbering and appendix are the file's own.
        self.assertTrue(P.is_whole(APACHE_TEXT.split('APPENDIX: How to apply')[0], 'Apache-2.0'))
        self.assertTrue(P.is_whole(APACHE_TEXT.split('END OF TERMS AND CONDITIONS')[0], 'Apache-2.0'))
        self.assertTrue(P.is_whole(re.sub(r'(?m)^(\s*)\d\. ', r'\1', APACHE_TEXT), 'Apache-2.0'))
        self.assertTrue(P.is_whole('# The MIT License (MIT)\n\n' + MIT_TEXT.replace('2019 Someone', '2019-2024 A, B and C'), 'MIT'))
        self.assertTrue(P.is_whole(MIT_TEXT.replace('THE AUTHORS OR COPYRIGHT HOLDERS', 'SOMEONE'), 'MIT'))
        self.assertTrue(P.is_whole(MIT_TEXT + '\nAnd something else entirely.\n', 'MIT'))
        self.assertTrue(P.is_whole(LIC_TEXT.replace('Neither the name of Lic nor', 'Neither the name of the copyright holder nor'),
                                   'BSD-3-Clause'))

    def test_wording_aside_its_layout_and_spelling_are_free(self):
        quoted = ''.join('> ' + line + '\n' for line in MIT_TEXT.splitlines())
        commented = ''.join('// ' + line + '\n' for line in MIT_TEXT.splitlines())
        rewrapped = '\n'.join('    ' + ' '.join(MIT_TEXT.split()[i:i + 7]) for i in range(0, len(MIT_TEXT.split()), 7))
        for text in (quoted, commented, rewrapped, MIT_TEXT.replace('\n', '\r\n'), MIT_TEXT.replace('“', '"').replace('”', '"'),
                     MIT_TEXT.replace('“AS IS”', "'AS IS'"), MIT_TEXT.replace('sublicense', 'sub-license'),
                     '**MIT License**\n\n' + MIT_TEXT.replace('NONINFRINGEMENT', '**NONINFRINGEMENT**')):
            self.assertTrue(P.is_whole(text, 'MIT'), text[:80])
        boxed = APACHE_TEXT.replace('   7. Disclaimer of Warranty.', '*****\n*   7. Disclaimer of Warranty.   *\n*****')
        self.assertTrue(P.is_whole(boxed, 'Apache-2.0'))
        self.assertTrue(P.is_whole(APACHE_TEXT.replace('http://www.apache.org/licenses/', 'https://www.apache.org/licenses/'), 'Apache-2.0'))
        self.assertTrue(P.is_whole(APACHE_TEXT.replace('license', 'licence'), 'Apache-2.0'))

    def test_a_template_parses_into_its_parts(self):
        items = P.template_items('A <<var;name="x";original="o";match="a|b">> B <<beginOptional>>C <<beginOptional>>D<<endOptional>><<endOptional>> E')
        self.assertEqual(items, [('lit', 'A '), ('var', {'name': 'x', 'original': 'o', 'match': 'a|b'}), ('lit', ' B '),
                                 ('opt', [('lit', 'C '), ('opt', [('lit', 'D')])]), ('lit', ' E')])
        self.assertRaises(ValueError, P.template_items, 'A <<beginOptional>> B')
        self.assertEqual(P.lazy('.{0,20}'), '.{0,20}?')
        self.assertEqual(P.lazy('a.+b.*c\\+'), 'a.+?b.*?c\\+')
        self.assertEqual(P.lazy('.{0,5}?'), '.{0,5}?')
        t = P.Template('<<var;name="c";original="Copyright";match=".{0,100}">>The text <<var;name="w";original="here";match="here|there">> '
                       'ends.<<beginOptional>> Appendix.<<endOptional>>')
        self.assertTrue(t.found_in(P.licence_norm('Copyright 2020 X\nThe text there ends. More.')))
        self.assertFalse(t.found_in(P.licence_norm('The text where ends.')))
        self.assertEqual(t.text(), 'CopyrightThe text here ends. Appendix.')
        self.assertRaises(ValueError, P.Template, '<<var;name="a";original="";match="x">>')

    def test_a_copyright_line_counts_a_template_or_a_list_item_does_not(self):
        bare = MIT_TEXT.replace('Copyright (c) 2019 Someone', '')
        self.assertEqual(P.whole_licences([bare]), set())
        for line in ('// (C) 2022 Someone', '© 2022 Someone', 'Copyright 2015 The Project Developers', '> Copyright (c) 2020 A',
                     '  Copyright © WHATWG', 'Copyright (c) [2021] [Marvin Countryman]'):
            self.assertIn('MIT', P.whole_licences([bare, line + '\n']), line)
        for line in ('Copyright [yyyy] [name of copyright owner]', 'Copyright <YEAR> <COPYRIGHT HOLDER>', 'Copyright {yyyy}',
                     'Copyright (c) <year> <owner>', '      (c) You must retain, in the Source form', '2. Grant of Copyright License.',
                     'The above copyright notice'):
            self.assertNotIn('MIT', P.whole_licences([bare, line + '\n']), line)
        self.assertIn('MIT', P.whole_licences([bare], copyright=False))
        self.assertEqual(P.whole_licences([APACHE_TEXT]), {'Apache-2.0'})


class Components(unittest.TestCase):
    """What a crate vendors, builds, links or compiles in besides its own
    code, and the record's account of it (round 5, R243-03, 1)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = Tree(self.tmp.name)
        self.units, self.desk, self.scripts, self.infos = self.t.units()
        self.pkg = self.t.path('pkg')
        P.assemble(record(), self.t.path('repo'), self.units, self.desk, self.pkg)

    def tearDown(self):
        self.tmp.cleanup()

    def misses(self, rec=None, infos=True):
        return P.check_package(rec or record(), self.t.path('repo'), self.pkg, self.units, scripts=self.scripts,
                               infos=self.infos if infos else None)

    def test_what_the_audit_finds(self):
        d = self.t.crates['vend-sys 1.0.0']
        self.assertEqual(P.audit('vend-sys 1.0.0', d, self.scripts, P.compiled_files(self.infos)), VEND_FOUND)
        self.assertEqual(P.audit('vend-sys 1.0.0', d, self.scripts), VEND_FOUND[:-1])
        self.assertEqual(P.audit('base 1.0.0', self.t.crates['base 1.0.0'], self.scripts, P.compiled_files(self.infos)),
                         ['notices at its root: COPYRIGHT'])
        self.assertEqual(P.audit('eng 1.0.0', self.t.crates['eng 1.0.0'], self.scripts), [])
        self.assertEqual(P.licence_files(d), ['LICENSE-MIT', 'vendor/COPYING', 'vendor/LICENSES/Zlib.txt'])
        self.assertEqual(P.licence_files(d, below=False), ['LICENSE-MIT'])
        self.assertEqual(P.xml_copyrights(d), [('protocol/p.xml', 'Copyright © 2012 Proto Authors\n\nSPDX-License-Identifier: MIT')])

    def test_which_files_are_licence_files(self):
        for f in ('LICENSE', 'LICENCE.md', 'COPYING.LIB', 'license', 'LICENSE-APACHE', 'LICENSE.BSD-3-Clause', 'NOTICE', 'AUTHORS',
                  'COPYRIGHT', 'UNLICENSE', 'PATENTS', 'a/b/LICENSE_FOXIT', 'x/LICENSES/MIT.txt', 'x/licenses/anything',
                  # cfg_aliases's, cosmic-text's fonts', hayro-interpret's ICC profile's: round 4 had the first, not the others.
                  'NOTICES.md', 'fonts/NotoSans-LICENSE', 'assets/CGATS_LICENSE.txt', 'tests/fonts/colr_1_LICENSE',
                  'THIRD-PARTY-NOTICES', 'Third_Party_Licenses.txt'):
            self.assertTrue(P.is_licence_file(f), f)
        for f in ('assets/icons/copyright.svg', 'src/license.rs', 'LICENSES.json', 'README.md', 'licensing.md', 'x/LICENSES/logo.png',
                  'tools/update-copyright', 'tools/no-copyright', 'src/base/ftpatent.c', 'LICENSEE'):
            self.assertFalse(P.is_licence_file(f), f)

    def test_what_a_build_script_links_its_kind_as_stated_and_where_it_looks(self):
        # Round 5 gave `static=a` and `dylib=z` one classification (built
        # here), from where the search paths were: the kind each states is
        # kept, apart from where the script's search paths are.
        text = '\n'.join(json.dumps(m) for m in [
            {'reason': 'build-script-executed', 'package_id': 'registry+x#a-sys@1.0.0',
             'linked_libs': ['static=a', 'dylib=z', 'static:+whole-archive=w', 'framework=F', 'n:renamed'],
             'linked_paths': ['native=/t/build/a-sys-0123/out/lib'], 'out_dir': '/t/build/a-sys-0123/out'},
            {'reason': 'build-script-executed', 'package_id': 'registry+x#fc-sys@6.0.1', 'linked_libs': ['fontconfig', 'freetype'],
             'linked_paths': ['native=/usr/lib'], 'out_dir': '/t/build/fc-sys-4567/out'},
            {'reason': 'build-script-executed', 'package_id': 'registry+x#both@1.0.0', 'linked_libs': ['b'],
             'linked_paths': ['native=/t/build/both/out', 'all=/opt/b'], 'out_dir': '/t/build/both/out'},
            {'reason': 'build-script-executed', 'package_id': 'registry+x#bare@1.0.0', 'linked_libs': ['dylib=c'], 'linked_paths': [],
             'out_dir': '/t/build/bare/out'},
            {'reason': 'build-script-executed', 'package_id': 'registry+x#probe@1.0.0', 'linked_libs': [], 'linked_paths': [],
             'out_dir': '/t/build/probe/out'},
            {'reason': 'compiler-artifact'}, 'not json'])
        here = 'its OUT_DIR'
        self.assertEqual(P.build_scripts(text), {
            'a-sys 1.0.0': [('a', 'static', here), ('z', 'dylib', here), ('w', 'static', here), ('F', 'framework', here),
                            ('n:renamed', None, here)],
            'fc-sys 6.0.1': [('fontconfig', None, 'outside its OUT_DIR'), ('freetype', None, 'outside its OUT_DIR')],
            'both 1.0.0': [('b', None, 'its OUT_DIR and elsewhere')], 'bare 1.0.0': [('c', 'dylib', 'none')]})
        self.assertEqual(P.audit('a-sys 1.0.0', self.t.path('nowhere'), P.build_scripts(text))[:2],
                         ['its build script links a (static; search paths: its OUT_DIR)',
                          'its build script links z (dylib; search paths: its OUT_DIR)'])
        self.assertEqual(P.audit('fc-sys 6.0.1', self.t.path('nowhere'), P.build_scripts(text)),
                         ['its build script links fontconfig (kind unstated; search paths: outside its OUT_DIR)',
                          'its build script links freetype (kind unstated; search paths: outside its OUT_DIR)'])

    def test_a_root_notice_with_nothing_else_is_found_and_must_be_recorded(self):
        # cfg_aliases: a NOTICES.md at its root (its macro is largely
        # tectonic_cfg_support's), nothing else the audit looks for. Round
        # 5 carried it and never asked what it was. `base` has a COPYRIGHT
        # at its root and nothing else.
        r = record()
        del r['components']['base 1.0.0']
        self.assertEqual(self.misses(r), ['components: base 1.0.0 not audited (found: notices at its root: COPYRIGHT)'])
        self.t.write('registry/base-1.0.0/NOTICES.md', '# 3rd Party Notices\n\nThe macro is largely Tectonic\'s (MIT).\n')
        P.walk.cache_clear()
        P.assemble(record(), self.t.path('repo'), self.units, self.desk, self.pkg)
        self.assertEqual(self.misses(), ["components: base 1.0.0 found ['notices at its root: COPYRIGHT, NOTICES.md'], "
                                         "recorded ['notices at its root: COPYRIGHT']"])
        self.assertTrue(os.path.isfile(os.path.join(self.pkg, 'licenses/crates/base-1.0.0/NOTICES.md')))

    def test_which_files_at_a_crates_root_are_notices(self):
        for f in ('NOTICE', 'NOTICES.md', 'notice.txt', 'COPYRIGHT', 'COPYRIGHTS', 'ATTRIBUTION', 'ATTRIBUTIONS.md', 'CREDITS',
                  'CREDITS.md', 'ACKNOWLEDGEMENTS', 'Acknowledgments.md', 'THIRD-PARTY-NOTICES', 'THIRD_PARTY', 'ThirdPartyNotices.txt',
                  'THIRDPARTYNOTICES', 'third-party-licenses.md', 'Apache-NOTICE', 'LICENSE-THIRD-PARTY'):
            self.assertTrue(P.is_root_notice(f), f)
            self.assertTrue(P.is_licence_file(f), f)
        for f in ('LICENSE', 'LICENSE-MIT', 'COPYING', 'AUTHORS', 'README.md', 'Cargo.toml', 'notice.rs', 'copyright.svg',
                  'credits.json', 'build.rs', 'NOTICEABLE'):
            self.assertFalse(P.is_root_notice(f), f)

    def test_component_declarations_and_directories_named_for_others_code(self):
        for f in ('REUSE.toml', '.reuse/dep5', 'sbom/base.spdx.json', 'bom.json', 'src/vendor/x.rs', 'src/vendor/y/z.rs',
                  'src/bundled/y.rs', 'third-party/a.txt', 'tests/vendor/t.rs', 'tests/base.spdx', 'src/vendors.rs'):
            self.t.write(f'registry/base-1.0.0/{f}', '')
        P.walk.cache_clear()
        self.assertEqual(P.audit('base 1.0.0', self.t.crates['base 1.0.0'], {}), [
            'notices at its root: COPYRIGHT', 'component declarations: REUSE.toml, bom.json, sbom/base.spdx.json, .reuse/dep5',
            "directories named for others' code: src/bundled/ (1), src/vendor/ (2), third-party/ (1)"])

    def test_summaries(self):
        self.assertEqual(P.summary(['a/x.svg', 'a/y.svg', 'a/z.json', 'b.bin', 'OUT_DIR/g.rs']),
                         'b.bin, OUT_DIR/g.rs, a/z.json, a/*.svg (2)')
        self.assertEqual(P.tops(['vendor/a.c', 'vendor/b/c.h', 'x.c']), './ (1), vendor/ (2)')

    def test_the_audited_crate_passes_and_its_licence_files_are_in_the_package(self):
        self.assertEqual(self.misses(), [])
        self.assertEqual(P.read(os.path.join(self.pkg, 'licenses/crates/vend-sys-1.0.0/vendor/COPYING')), VEND_COPYING)
        xml = P.read(os.path.join(self.pkg, 'licenses/crates/vend-sys-1.0.0/XML-COPYRIGHTS.txt'))
        self.assertEqual(xml, "The <copyright> of each XML file in vend-sys 1.0.0's sources (outside tests, examples and benches), as "
                              "written there.\n\n== protocol/p.xml ==\n\nCopyright © 2012 Proto Authors\n\nSPDX-License-Identifier: MIT\n")

    def test_a_crate_found_and_not_audited_fails(self):
        r = record()
        del r['components']['vend-sys 1.0.0']
        self.assertEqual(self.misses(r), [f"components: vend-sys 1.0.0 not audited (found: {'; '.join(VEND_FOUND)})",
                                          'components: vend-sys 1.0.0: how the desk has gone (kind unstated) is unrecorded',
                                          'components: vend-sys 1.0.0: how the desk has vdyn (kind unstated) is unrecorded',
                                          'components: vend-sys 1.0.0: how the desk has vend (static) is unrecorded'])
        self.t.write('registry/mac-1.0.0/third_party/zlib/inflate.c', '')
        self.assertIn("components: mac 1.0.0 not audited (found: C, C++ or assembly sources: third_party/ (1); "
                      "directories named for others' code: third_party/ (1))", self.misses())

    def test_a_crate_found_otherwise_than_recorded_fails(self):
        self.t.write('registry/vend-sys-1.0.0/vendor/extra.S', '')
        got = [x.replace('vendor/ (2)', 'vendor/ (3)').replace('vendor/ (4)', 'vendor/ (5)') for x in VEND_FOUND]
        self.assertEqual(self.misses(), [f'components: vend-sys 1.0.0 found {got}, recorded {VEND_FOUND}'])

    def test_a_crate_recorded_and_not_compiled_or_found_fails(self):
        r = record()
        r['components']['gone 1.0.0'] = {'found': ['links: gone'], 'what': 'x', 'licences': []}
        r['components']['mac 1.0.0'] = {'found': ['links: mac'], 'what': 'x', 'licences': []}
        self.assertEqual(self.misses(r), ['components: gone 1.0.0, which the build did not compile',
                                          'components: mac 1.0.0 found [], recorded [\'links: mac\']'])

    def test_the_licence_files_that_cover_it_must_be_its_own(self):
        r = record()
        r['components']['vend-sys 1.0.0']['licences'] = ['vendor/COPYING', 'vendor/NOTICE']
        self.assertEqual(self.misses(r), ['components: vend-sys 1.0.0: vendor/NOTICE, which covers it, is not among its licence files'])
        r['components']['vend-sys 1.0.0']['what'] = ''
        self.assertIn('record: components: vend-sys 1.0.0 needs what was found, what it is and the licence files that cover it',
                      self.misses(r))

    def test_without_dep_info_compiled_data_is_left_out_on_both_sides(self):
        self.assertEqual(self.misses(infos=False), [])
        r = record()
        r['components']['vend-sys 1.0.0']['found'] = VEND_FOUND[:-1]
        self.assertEqual(self.misses(r, infos=False), [])
        self.assertEqual(self.misses(r), [f"components: vend-sys 1.0.0 found {VEND_FOUND}, recorded {VEND_FOUND[:-1]}"])

    def test_xml_in_tests_examples_or_benches_is_not_built(self):
        self.t.write('registry/vend-sys-1.0.0/examples/e.xml', PROTOCOL)
        self.t.write('registry/vend-sys-1.0.0/protocol/none.xml', '<protocol name="n"/>\n')
        self.assertEqual(self.misses(), [])


class Linkage(unittest.TestCase):
    """How the desk has each library a build script links (round 6,
    R243-03, 3), from the desk itself: what it needs, what it imports and
    what it holds; and everything it needs recorded as the system's."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.t = Tree(self.tmp.name)
        self.units, self.desk, self.scripts, _ = self.t.units()
        self.pkg = self.t.path('pkg')

    def tearDown(self):
        self.tmp.cleanup()

    def misses(self, kind='desk', rec=None):
        """The package's misses, its desk an executable of that kind."""
        shutil.copyfile(desk_elf(kind), self.t.exe)
        P.assemble(rec or record(), self.t.path('repo'), self.units, self.desk, self.pkg)
        return P.check_package(rec or record(), self.t.path('repo'), self.pkg, self.units, scripts=self.scripts)

    def test_the_desk_as_readelf_shows_it(self):
        d = P.desk_linkage(desk_elf())
        self.assertEqual((d['needed'], d['paths']), (['libvdyn.so.1', 'libc.so.6'], []))
        self.assertIs(d['symbols']['vdyn_open'], False)
        self.assertNotIn('vend', d['symbols'])
        self.assertEqual(P.desk_linkage(desk_elf('runpath'))['paths'], ['$ORIGIN/lib'])
        self.assertNotIn('libvdyn.so.1', P.desk_linkage(desk_elf('fallback'))['needed'])
        out = subprocess.run(['readelf', '-dW', '--dyn-syms', desk_elf()], capture_output=True, text=True, check=True).stdout
        self.assertEqual(re.findall(r'\(NEEDED\)\s+Shared library: \[(.+?)\]', out), d['needed'])
        und = {line.split()[7].split('@')[0] for line in out.splitlines() if len(line.split()) >= 8 and line.split()[6] == 'UND'}
        self.assertEqual(und, {s for s, defined in d['symbols'].items() if not defined and s})
        for bad in (b'#!/bin/sh\n', b'\x7fELF\x01\x01\x01', b'\x7fELF\x02\x01\x01' + b'\0' * 9, b'\x7fELF\x02\x01' + b'\xff' * 80):
            self.t.write('bad', '')
            with open(self.t.path('bad'), 'wb') as f:
                f.write(bad)
            with self.assertRaises(ValueError, msg=bad):
                P.desk_linkage(self.t.path('bad'))

    def test_each_library_as_recorded_passes(self):
        self.assertEqual(self.misses(), [])

    def test_a_library_of_no_stated_kind_the_linker_took_static_fails_as_dynamic(self):
        # The fallback: no shared Vdyn where the linker looked first, so it
        # built in the static one. Its search paths said nothing of that.
        self.assertEqual(self.misses('fallback'), [
            "desk: does not need libvdyn.so.1 (vend-sys 1.0.0's vdyn, recorded dynamic)",
            "desk: does not import vdyn_open (vend-sys 1.0.0's vdyn, recorded dynamic)",
            'record: external libvdyn.so.1, which the desk does not need'])

    def test_a_library_recorded_as_not_in_the_desk_fails_needed_or_built_in(self):
        self.assertEqual(self.misses('gone-shared'), [
            "desk: needs libgone.so.1 (vend-sys 1.0.0's gone, recorded as not in it)",
            "desk: has the symbol gone_init (vend-sys 1.0.0's gone, recorded as not in it)",
            'desk: needs libgone.so.1, not recorded in `external`'])
        self.assertEqual(self.misses('gone-static'), ["desk: holds 'GONE_MARK' (vend-sys 1.0.0's gone, recorded as not in it)"])

    def test_a_library_stated_static_is_recorded_static(self):
        r = record()
        r['components']['vend-sys 1.0.0']['links']['vend'] = dict(VEND_LINKS['vdyn'])
        self.assertEqual(self.misses(rec=r), ['components: vend-sys 1.0.0: vend is linked static, recorded dynamic'])

    def test_every_library_linked_is_recorded_and_nothing_else(self):
        r = record()
        links = r['components']['vend-sys 1.0.0']['links']
        del links['vdyn']
        links['old'] = {'mode': 'static', 'why': 'it was'}
        self.assertEqual(self.misses(rec=r), ['components: vend-sys 1.0.0: old, recorded, which its build script does not link',
                                              'components: vend-sys 1.0.0: how the desk has vdyn (kind unstated) is unrecorded'])

    def test_without_a_desk_to_read_each_library_is_unresolved(self):
        shutil.copyfile(desk_elf(), self.t.exe)
        P.assemble(record(), self.t.path('repo'), self.units, self.desk, self.pkg)
        with open(os.path.join(self.pkg, P.DESK), 'w') as f:
            f.write('#!/bin/sh\n')
        why = 'its desk: not a 64-bit little-endian ELF file'
        self.assertEqual(P.check_package(record(), self.t.path('repo'), self.pkg, self.units, scripts=self.scripts), [
            'package: synaps-desktop is not an ELF executable',
            f'components: vend-sys 1.0.0: how the desk has gone is unresolved ({why})',
            f'components: vend-sys 1.0.0: how the desk has vdyn is unresolved ({why})',
            f'components: vend-sys 1.0.0: how the desk has vend is unresolved ({why})'])

    def test_every_library_the_desk_needs_is_the_systems_as_recorded_and_none_beside_it(self):
        r = record()
        del r['external']['libc.so.6']
        r['external']['libold.so.2'] = 'gone'
        self.assertEqual(self.misses(rec=r), ['desk: needs libc.so.6, not recorded in `external`',
                                              'record: external libold.so.2, which the desk does not need'])
        self.assertEqual(self.misses('runpath'), ['desk: has a library search path of its own ($ORIGIN/lib)'])

    def test_the_record_says_how_the_desk_has_each_and_why(self):
        r = record()
        links = r['components']['vend-sys 1.0.0']['links']
        links['vend'] = {'mode': 'static'}
        links['vdyn'] = {'mode': 'dynamic', 'why': 'x', 'needed': 'libvdyn.so.1', 'imports': []}
        links['gone'] = {'mode': 'unused', 'why': 'x', 'library': 'libgone.so', 'symbols': 'gone_'}
        links['four'] = {'mode': 'shared', 'why': 'x'}
        r['external']['libc.so.6'] = ''
        self.assertEqual(P.record_misses(r), [
            'record: components: vend-sys 1.0.0: four needs how the desk has it (static, dynamic, unused) and why',
            "record: components: vend-sys 1.0.0: gone, not in the desk, needs its library's name, its symbols' prefix and strings its "
            'code holds',
            'record: components: vend-sys 1.0.0: vdyn, dynamic, needs the library the desk needs and symbols it imports',
            'record: components: vend-sys 1.0.0: vend needs how the desk has it (static, dynamic, unused) and why',
            'record: external libc.so.6 says nothing of what it is'])

    def test_the_package_table_shows_what_the_desk_needs(self):
        shutil.copyfile(desk_elf(), self.t.exe)
        rc, out, err = self.t.run('package', **{'--out': self.t.path('pkg.tar.gz')})
        self.assertEqual(rc, 0, out + err)
        self.assertIn('The desk needs (DT_NEEDED): libvdyn.so.1, libc.so.6; its own library search paths (RPATH, RUNPATH): none.\n', out)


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
                h, src, _ = P.licence_entry(v)
                if src:
                    self.assertEqual(P.sha256(os.path.join(P.ROOT, src)), h, f'{k} {f}')
                    self.assertTrue(v['why'], f'{k} {f}')

    def test_the_repositorys_licences_are_whole(self):
        self.assertEqual(P.whole_licences([P.read(os.path.join(P.ROOT, 'LICENSE'))]), {'MIT'})
        # Round 5: LICENSE-APACHE, SynapsCLI's, had three words not the
        # licence's; its terms are now the Apache Software Foundation's.
        apache = P.read(os.path.join(P.ROOT, 'LICENSE-APACHE'))
        self.assertTrue(P.is_whole(apache, 'Apache-2.0'))
        terms = APACHE_TEXT.split('END OF TERMS AND CONDITIONS')[0]
        self.assertEqual(apache.split('END OF TERMS AND CONDITIONS')[0], terms)
        self.assertTrue(any(d.startswith('licenses/fonts/OFL') for d in P.repo_files(P.ROOT)))

    def test_the_licence_texts_the_check_reads_are_spdxs(self):
        for lic in P.WHOLE:
            self.assertTrue(os.path.isfile(os.path.join(P.TEMPLATES, f'{lic}.template.txt')), lic)
        self.assertEqual(hashlib.sha256(APACHE_TEXT.encode()).hexdigest(),
                         'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30')

    def test_every_component_says_what_it_is_and_what_covers_it(self):
        comps = self.r['components']
        self.assertIn('onig_sys 69.9.3', comps)
        self.assertEqual(comps['onig_sys 69.9.3']['licences'], ['oniguruma/COPYING', 'oniguruma/AUTHORS'])
        for k, e in comps.items():
            self.assertRegex(k, r'^\S+ \S+$')
            self.assertTrue(e['found'] and e['what'], k)
            self.assertIsInstance(e['licences'], list, k)
            pinned = self.r['licences'].get(k, {})
            for f in e['licences']:
                if f in pinned or '/' not in f:
                    continue
                self.assertTrue(any(f.split('/')[-1] in x for x in e['found']) or f == 'XML-COPYRIGHTS.txt', f'{k} {f}')

    def test_macs_licence_is_the_canonical_text_and_its_attribution_apart(self):
        mac = self.r['licences']['mac 0.1.1']
        self.assertEqual((mac['LICENSE-APACHE']['kind'], mac['ATTRIBUTION']['kind']), ('canonical', 'note'))
        self.assertEqual(P.read(os.path.join(P.ROOT, mac['LICENSE-APACHE']['from'])), APACHE_TEXT)
        self.assertFalse(P.names_copyright(APACHE_TEXT))
        self.assertIn('mac 0.1.1', self.r['no-copyright'])
        self.assertIn('Jonathan Reem', P.read(os.path.join(P.ROOT, mac['ATTRIBUTION']['from'])))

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
