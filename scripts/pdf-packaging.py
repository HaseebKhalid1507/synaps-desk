#!/usr/bin/env python3
"""G7 on Linux (file-viewer p3-pdf-spike.md §8): packaging.

    python3 scripts/pdf-packaging.py pins --build-json=F [--metadata-on=F --metadata-off=F]
    python3 scripts/pdf-packaging.py package --build-json=F --out=FILE.tar.gz
    python3 scripts/pdf-packaging.py package-check FILE.tar.gz --build-json=F [--bin-sha256=H]
    python3 scripts/pdf-packaging.py cost --off=BIN --on=BIN [--out=FILE.json]

--build-json is what `cargo build --release --message-format=json-render-diagnostics
-p synaps-desktop --features pdf` wrote to stdout: the build checked. Its
`compiler-artifact` messages name every unit that build used and where
rustc wrote it, and each library's dep-info sits beside it
(`<name>-<hash>.d`), whatever the build directory or its layout. It must
have finished, and built the desk with the feature.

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
- that build's dep-info: every file each added crate compiles that isn't
  Rust source (or Markdown, its docs) is recorded, every recorded file is
  compiled, and each names the notices it needs; a crate the lock has only
  through a weak optional feature (`dep?/feature`) is recorded as not
  built, and must not be compiled;
- NOTICE holds the whole text of every notice a compiled file names (its
  heading, copyrights, conditions and disclaimer; wrapping aside), and the
  record's text of each BSD-3-Clause notice is the whole licence.
Data compiled from Rust source (generated tables) can't be told from code
mechanically: those the audit found are recorded, and each must still be
compiled. This is no inventory of all third-party material: a change to
the engine's crates fails the version check first, which is the cue to
audit again.

`package`: the release package with the feature, FILE.tar.gz, one
directory (synaps-desktop-pdf-linux-x86_64/): the desk that build made,
NOTICE, the licences NOTICE names (LICENSE, LICENSE-APACHE, the bundled
fonts' OFL texts), and the licence files of every crate that build
compiled but the desk's own (crates/, which LICENSE covers): linked into
the desk or only run by its build, each as its published archive has
them, at any depth (a vendored component's below the crate's root, and
every file in a `LICENSES` directory; a git crate's: its directory's, or
else its checkout root's); those the record pins (`licences`: every added
crate's, and those an archive lacks: from the repository it was published
from, the licence's canonical text, a note, or the licence of data it
compiles in) as recorded; and, for XML in its sources with a <copyright>
(protocol descriptions its macros make bindings of), those made into one
file. With an index: each crate, its licence as its manifest states it,
its files. Then `package-check` on it, with that build's dep-info.

`package-check`: the package holds exactly that, every file byte for byte
as its source has it: the repository's own; each crate's from the crate's
sources where this runs (the build's JSON names each crate and its
directory: `cargo fetch --locked` puts registry and git sources there),
not from the package's index, and each the record pins as its sha256
says; the index as those sources make it; the desk executable (and the
build's, with --bin-sha256). Each crate's licence expression covered by
licence texts found whole within its files (the SPDX License List's
templates, scripts/licence-templates/: every word of the licence, only
what the template leaves open aside; a file may hold more than the
licence), a copyright line among them unless the record says it names
none (`no-copyright`); a licence file from elsewhere never the desk's
own, a canonical text naming no one. And the audit (`components`): each
crate whose sources or build hold what a licence besides its own may
cover (a `links` key; C, C++ or assembly sources; each library its build
script links, its kind as stated (static, dylib, none) apart from where
its search paths are; notices at its root; component declarations;
directories named for others' code; licence files below its root; XML
with a <copyright>; and, given the build's dep-info, the files besides
Rust and Markdown it compiles) is recorded, as found, with the licence
files that cover it. A crate with none had no findings from these checks:
no proof it holds no one else's work. How the desk has each library a
build script links, from the desk's ELF (`readelf -d --dyn-syms`, read
here): built in (stated static), a shared library of the system's
(needed, its symbols imported: a library of no stated kind is the
linker's choice, a static one where it found no shared one first, so
only the desk shows which), or not at all (no library, symbol or string
of it); and every library the desk needs recorded as the system's
(`external`), with no search path of its own.

`cost`: the binary's size and its starts, the release desk with the feature
off (--off, the shipped build) and on (--on), on this machine, against the
proposed thresholds below:
- size: the stripped release binaries' bytes and sections;
- the desk's process start to exit, warm: an entry that returns at once
  (`--md-survival` with no file, its usage error), the two binaries
  interleaved. A loader and process proxy, not the GUI's start: it runs
  little of the desk (nor the feature's allocator) before it exits;
- the helper's start (`--pdf-survival`'s `start_ms`: the helper's setup to
  its Hello accepted, the faces' choice included on a process's first; not
  Open or the first page), warm, as two cohorts judged apart: the first
  start in each of FIRST_STARTS fresh desk processes, and RESPAWNS respawns
  within one; each run's `spawns` must advance one per start;
- the first frame, paired, reported and not judged: launch to the first
  frame presented (`--bench-first-frame`), FRAMES runs of each binary
  interleaved, under the display this runs on (CI: Xvfb and lavapipe, a
  software renderer: not a physical display's numbers);
- cold, reported and not judged: the process and first helper starts again
  after dropping the page cache (it must drop), COLD times each.
The evidence must be complete (fails closed); it is written to --out, with
the thresholds and the misses, and a table goes to stdout (and
$GITHUB_STEP_SUMMARY)."""
import functools, hashlib, json, math, os, re, shutil, statistics, struct, subprocess, sys, tarfile, tempfile, textwrap, time, tomllib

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
# - What the feature adds to the desk's process start to exit, warm (the
#   early-exit proxy): the median, on minus off.
PROCESS_START_DELTA_MAX_MS = 5.0
# - A helper's start, warm, each cohort (a process's first; respawns): the
#   median under 50 ms leaves half of 100 ms (an answer that still feels at
#   once) for Open and the first page (A.5: first page, median 16 ms); none
#   past a quarter of Hello's 1 s deadline.
HELPER_START_MEDIAN_MAX_MS = 50.0
HELPER_START_MAX_MS = 250.0
RUNS = 101
FIRST_STARTS = 21
RESPAWNS = 50
FRAMES = 15
FRAME_WARMUP = 2
COLD = 10
# The desk's usage error for `--md-survival` with no file.
QUICK_ARGS = ['--md-survival']
QUICK_EXIT = 2
FRAME_ARGS = ['--bench-first-frame']
FRAME_FIELDS = ('exec_to_main_ms', 'main_to_first_frame_ms', 'first_frame_epoch_ms')


def key(name, version):
    return f'{name} {version}'


def norm(text):
    """Text as a notice is compared: whitespace and line breaks as one
    space, typographic quotes as plain ones."""
    return ' '.join(text.replace('\u201c', '"').replace('\u201d', '"').replace('\u2019', "'").split())


# ---- the build ------------------------------------------------------------

LIBRARY_KINDS = {'lib', 'rlib', 'dylib', 'cdylib', 'staticlib', 'proc-macro'}
LIBRARY_FILE = re.compile(r'^lib(.+)\.(rlib|rmeta|so|dylib|a)$')


def package_key(pid):
    """`name version` from a package id: `registry+URL#name@1.0`,
    `path+file:///…/name#1.0`, or the old `name 1.0 (source)`."""
    if ' (' in pid:
        n, v = pid.split(' ')[:2]
        return key(n, v)
    url, _, frag = pid.rpartition('#')
    if '@' in frag:
        n, v = frag.rsplit('@', 1)
    else:
        n, v = url.split('?')[0].rstrip('/').rsplit('/', 1)[-1], frag
    return key(n, v)


def package_source(pid):
    """Where a package id's package comes from: registry, git or path."""
    src = pid.split(' (', 1)[1] if ' (' in pid else pid
    return next((s for s in ('git', 'path') if src.startswith(s + '+')), 'registry')


def read_build(text):
    """cargo's JSON messages: the build's library units (key, crate
    directory, its dep-info file), the desk's binary, and the misses that
    make it no evidence."""
    units, desks, finished, misses = [], [], None, []
    for i, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        try:
            m = json.loads(line)
        except ValueError:
            misses.append(f'build: line {i} is not a JSON message')
            continue
        if not isinstance(m, dict):
            misses.append(f'build: line {i} is not a JSON message')
            continue
        if m.get('reason') == 'build-finished':
            finished = m.get('success')
        if m.get('reason') != 'compiler-artifact':
            continue
        try:
            k = package_key(m['package_id'])
            kinds = set(m['target']['kind'])
            crate_dir = os.path.dirname(m['manifest_path'])
            names = list(m['filenames'])
        except (KeyError, TypeError, ValueError) as e:
            misses.append(f'build: line {i}, a compiler-artifact message without {e}')
            continue
        if k.split(' ')[0] == DESK and 'bin' in kinds:
            desks.append({'executable': m.get('executable'), 'features': m.get('features') or []})
        if kinds & LIBRARY_KINDS:
            lib = next((f for f in names if LIBRARY_FILE.match(os.path.basename(f))), None)
            if lib is None:
                misses.append(f'build: {k} built a library with no library file: {names}')
                continue
            stem = LIBRARY_FILE.match(os.path.basename(lib)).group(1)
            units.append({'key': k, 'dir': crate_dir, 'dep_info': os.path.join(os.path.dirname(lib), stem + '.d'),
                          'source': package_source(m['package_id'])})
    if not units and not desks:
        misses.append('build: no compiler-artifact messages (not the output of `cargo build --message-format=json`?)')
    if finished is not True:
        misses.append('build: it did not finish successfully' if finished is False else 'build: no build-finished message')
    desk = None
    if len(desks) != 1:
        misses.append(f'build: {len(desks)} {DESK} binaries built, 1 expected')
    else:
        desk = desks[0]
        if 'pdf' not in desk['features']:
            misses.append(f"build: {DESK} built without the pdf feature (features {desk['features']})")
        if not desk['executable']:
            misses.append(f'build: {DESK} names no executable')
    return units, desk, misses


def dep_infos(record, units, read_file, every=False):
    """Each added crate's units' dep-info (`every`: every unit's): (key,
    crate directory, text)."""
    infos, misses = [], []
    for u in units:
        if not every and u['key'] not in record['adds']:
            continue
        try:
            infos.append((u['key'], u['dir'], read_file(u['dep_info'])))
        except OSError as e:
            misses.append(f"dep-info: {u['key']}'s library has none beside it ({u['dep_info']}: {e.strerror})")
    return infos, misses


def load_build(record, path):
    """The build JSON at `path`: its units' dep-info, its desk, and every
    reason it isn't evidence."""
    if not path:
        return [], None, [], ['build: no --build-json given']
    try:
        text = read(path)
    except OSError as e:
        return [], None, [], [f'build: cannot read {path} ({e.strerror})']
    units, desk, misses = read_build(text)
    infos, m = dep_infos(record, units, read)
    return infos, desk, units, misses + m


# ---- pins ----------------------------------------------------------------


def check_manifest(record, manifest):
    misses = []
    deps = manifest.get('dependencies', {})
    for name, want in record['manifest'].items():
        got = deps.get(name)
        if not isinstance(got, dict):
            misses.append(f'manifest: {name} is {got!r}, not a table')
            continue
        norm_got = dict(got)
        if 'features' in norm_got:
            norm_got['features'] = sorted(norm_got['features'])
        w = dict(want)
        if 'features' in w:
            w['features'] = sorted(w['features'])
        if norm_got != w:
            misses.append(f'manifest: {name} is {got}, recorded {want}')
    return misses


def check_lock(record, lock):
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


# A build script's output, in either layout of the build directory:
# `build/<pkg>-<hash>/out/` (cargo's older) or `build/<pkg>/<hash>/out/`.
BUILD_OUT = re.compile(r'/build/(?:[^/]+-[0-9a-f]{16}|[^/]+/[0-9a-f]{16})/out/(.+)$')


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


def compiled_files(infos):
    """key -> the files its units' compiles named: relative to the crate,
    `OUT_DIR/...` for build output, or the whole path for anything else."""
    out = {}
    for k, crate_dir, text in infos:
        files = out.setdefault(k, set())
        root = os.path.normpath(crate_dir) + os.sep
        for p in dep_paths(text):
            b = BUILD_OUT.search(p)
            if p.startswith(root):
                files.add(p[len(root):])
            elif b:
                files.add('OUT_DIR/' + b.group(1))
            elif not p.endswith('.d'):
                files.add(p)
    return out


def is_source(f):
    return f.endswith('.rs') and not f.startswith('OUT_DIR/') and not f.startswith('/')


def notices_of(v):
    return [v] if isinstance(v, str) else list(v)


def check_compiled(record, infos):
    misses = []
    built = compiled_files(infos)
    for k in sorted(record['compiled']):
        if k not in record['adds']:
            misses.append(f'record: compiled files for {k}, not a crate the feature adds')
    for k, info in sorted(record['adds'].items()):
        if info.get('proc-macro'):
            continue
        files = built.get(k)
        if info.get('built') is False:
            if not info.get('not-built'):
                misses.append(f'record: {k} recorded as not built, saying nothing of why')
            if files is not None:
                misses.append(f'dep-info: {k} is compiled, recorded as not built')
            continue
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


# What makes a text a whole licence: the SPDX License List's matching
# template for it (scripts/licence-templates/), read over `licence_norm`ed
# text. Every word and mark of the licence, in order; only what a template
# leaves open (a holder's name, numbering, a title, an appendix) may differ.
TEMPLATES = os.path.join(HERE, 'licence-templates')
WHOLE = ('0BSD', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', 'BSL-1.0', 'CC0-1.0', 'ISC', 'MIT', 'MPL-2.0', 'Unicode-3.0',
         'Unlicense', 'Zlib')
# A copyright line: one that starts `Copyright` (after any comment or quote
# leader) and names someone or a year, not a template's `[yyyy]`, `<year>`
# or `[name of copyright owner]` (`[2021] [A Name]` is someone); or starts
# `(c)` or `©` and a year (not a list's item (c)).
# The licences that have one need one, among a crate's files.
COPYRIGHT = re.compile(r'(?m)^[ \t]*(?:[#*/>;-]+[ \t]*)?'
                       r'(?:Copyright(?:[ \t]+(?:\([Cc]\)|©))?+[ \t]+(?![\[{<](?i:yyyy|year|name|owner|copyright|author|fullname))\S'
                       r'|(?:\([Cc]\)|©)[ \t]*\d)')
COPYRIGHTED = {'0BSD', 'BSD-2-Clause', 'BSD-3-Clause', 'ISC', 'MIT', 'Unicode-3.0', 'Zlib'}


def names_copyright(text):
    return bool(COPYRIGHT.search(text))


def equivalent_words():
    with open(os.path.join(TEMPLATES, 'equivalentwords.txt')) as f:
        return [line.strip().split(',') for line in f if ',' in line]


EQUIVALENT = equivalent_words()


def licence_norm(text):
    """Text as a licence is matched: decoration (rules, box borders, comment
    and quote leaders, Markdown emphasis) dropped; quote and dash forms, `©`
    and `https` as one; lower case; white space as one space; the SPDX
    equivalent words (and their plurals; `licence` within a word too) as
    one."""
    t = re.sub(r'(?m)^[ \t]*[-=*_#]{3,}[ \t]*$', '', text)
    t = re.sub(r'(?m)[ \t]+\*+[ \t]*$', '', t)
    t = re.sub(r'(?m)^[ \t]*(?:>|//|#+|\*+(?=\s|$))[ \t]?', '', t)
    t = t.replace('\u00a9', '(c)')
    t = re.sub('[\u2010\u2011\u2012\u2013\u2014\u2015\u2212]', '-', t)
    t = re.sub('[\'"`\u00b4\u2018\u2019\u201a\u201b\u201c\u201d\u201e\u201f\u2032\u2033]+', '"', t)
    t = re.sub(r'\*\*|__', '', t)
    t = ' '.join(t.lower().replace('https://', 'http://').replace('licence', 'license').split())
    for word, *others in EQUIVALENT:
        for o in others:
            t = re.sub(r'(?<![a-z])' + re.escape(o) + r'(s?)(?![a-z])', lambda m: word + m.group(1), t)
    return t


TEMPLATE_TOKEN = re.compile(r'<<beginOptional>>|<<endOptional>>|<<var;(.*?)>>', re.S)


def template_items(text):
    """A template as items: ('lit', text), ('var', its attributes) or
    ('opt', items)."""
    pos, stack = 0, [[]]
    for m in TEMPLATE_TOKEN.finditer(text):
        if m.start() > pos:
            stack[-1].append(('lit', text[pos:m.start()]))
        if m.group(0) == '<<beginOptional>>':
            stack.append([])
        elif m.group(0) == '<<endOptional>>':
            inner = stack.pop()
            stack[-1].append(('opt', inner))
        else:
            stack[-1].append(('var', dict(re.findall(r'(\w[\w-]*)="((?:[^"\\]|\\.)*)"', m.group(1)))))
        pos = m.end()
    stack[-1].append(('lit', text[pos:]))
    if len(stack) != 1:
        raise ValueError('an optional part not closed')
    return stack[0]


def lazy(rx):
    """A var's regular expression with its repeats lazy: a var takes the
    least the text after it allows."""
    return re.sub(r'(?<!\\)(\+|\*|\{\d*,\d*\})(?![?+])', r'\1?', rx)


def template_steps(items):
    """Items as steps, each matched where the last ended: a regular
    expression (vars and the literal after them), or ('opt', steps)."""
    out, pending = [], ''
    for kind, v in items:
        if kind == 'lit':
            n = licence_norm(v)
            if n:
                out.append(('rx', pending + ' ?' + re.escape(n).replace('\\ ', ' ')))
                pending = ''
        elif kind == 'var':
            pending += ' ?(?:' + lazy(v['match'].replace('\\s+', ' ')) + ')'
        else:
            if pending:
                out.append(('rx', pending))
                pending = ''
            out.append(('opt', template_steps(v)))
    if pending:
        out.append(('rx', pending))
    return [(k, re.compile(v, re.I | re.S) if k == 'rx' else v) for k, v in out]


def run_steps(steps, text, pos):
    for kind, v in steps:
        if kind == 'rx':
            m = v.match(text, pos)
            if not m:
                return None
            pos = m.end()
        else:
            end = run_steps(v, text, pos)
            if end is not None:
                pos = end
    return pos


class Template:
    """A licence's SPDX template, to find its whole text within a file's
    (`licence_norm`ed). What may stand before or after it (its title, a
    copyright line, an appendix) is the file's own."""

    def __init__(self, text):
        items = template_items(text)

        def free(it):
            return (it[0] == 'opt' or (it[0] == 'var' and re.fullmatch(r'\.\{0,\d+\}|\.\*', it[1]['match']))
                    or (it[0] == 'lit' and not licence_norm(it[1])))
        while items and free(items[0]):
            items = items[1:]
        while items and free(items[-1]):
            items = items[:-1]
        if not items or items[0][0] != 'lit':
            raise ValueError('a template must start with its text')
        self.anchor = licence_norm(items[0][1])
        self.steps = template_steps(items)
        self.items = template_items(text)

    def found_in(self, normed):
        i = normed.find(self.anchor)
        while i >= 0:
            if run_steps(self.steps, normed, i) is not None:
                return True
            i = normed.find(self.anchor, i + 1)
        return False

    def text(self):
        """The licence as its template's originals and optional parts write
        it: the whole licence (for tests)."""
        def emit(items):
            return ''.join(v if k == 'lit' else (v.get('original', '') if k == 'var' else emit(v)) for k, v in items)
        return emit(self.items)


_TEMPLATES = {}


def template(licence):
    if licence not in _TEMPLATES:
        with open(os.path.join(TEMPLATES, f'{licence}.template.txt')) as f:
            _TEMPLATES[licence] = Template(f.read())
    return _TEMPLATES[licence]


def is_whole(text, licence):
    """Whether `text` (as read from its file) holds the whole of `licence`
    (an id in WHOLE)."""
    return template(licence).found_in(licence_norm(text))


def whole_licences(texts, copyright=True):
    """The licences in WHOLE that the texts (as read from their files) have
    whole, each in one of them; those that have a copyright line only if
    one of the texts names one (or not `copyright`)."""
    normed = [licence_norm(t) for t in texts]
    named = any(names_copyright(t) for t in texts)
    return {lic for lic in WHOLE if any(template(lic).found_in(n) for n in normed)
            and (named or not copyright or lic not in COPYRIGHTED)}


def short(text, n=72):
    return text if len(text) <= n else text[:n] + '…'


def check_notice(record, notice):
    misses = []
    have = norm(notice)
    used = {n for files in record['compiled'].values() for v in files.values() for n in notices_of(v)}
    for n in sorted(used):
        entry = record['notices'].get(n)
        if entry is None:
            continue
        if not entry.get('why'):
            misses.append(f'record: notice {n!r} says nothing of where it comes from')
        text = entry.get('text')
        if not isinstance(text, list):
            misses.append(f'record: notice {n!r} has no text')
            continue
        for block in text:
            if norm(block) not in have:
                misses.append(f'NOTICE: notice {n!r} lacks {short(norm(block))!r}')
        if entry.get('licence') == 'BSD-3-Clause' and not is_whole('\n\n'.join(text), 'BSD-3-Clause'):
            misses.append(f"record: notice {n!r}'s text is not the whole BSD-3-Clause licence")
    return misses


def check_pins(record, manifest, lock, meta_on, meta_off, infos, notice):
    return (check_manifest(record, manifest) + check_lock(record, lock) + check_metadata(record, meta_on, meta_off)
            + check_compiled(record, infos) + check_notice(record, notice))


def pins_table(record, misses):
    lines = ['## PDF engine pinned, its notices (G7, Linux)', '']
    pinned = '; '.join(f"{n} `{m['version']}`" + (', default features off' if m.get('default-features') is False else '')
                       + (f", features {', '.join(m['features'])}" if m.get('features') else '') for n, m in record['manifest'].items())
    lines.append(f"{pinned}. {len(record['adds'])} crates added by the feature, each at its version, checksum and features; "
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


def usage(what):
    print(f'{what}\n\n' + __doc__.split('\n\n')[1], file=sys.stderr)
    return 2


def pins_main(args):
    build = opt(args, '--build-json')
    if not build:
        return usage('pins needs --build-json=FILE: what `cargo build --message-format=json` wrote for the build checked')
    on_f, off_f = opt(args, '--metadata-on'), opt(args, '--metadata-off')
    record = json.loads(read(opt(args, '--record') or RECORD))
    manifest = tomllib.loads(read(opt(args, '--manifest') or MANIFEST))
    lock = tomllib.loads(read(opt(args, '--lock') or os.path.join(ROOT, 'Cargo.lock')))
    notice = read(opt(args, '--notice') or os.path.join(ROOT, 'NOTICE'))
    meta_on = json.loads(read(on_f)) if on_f else metadata(f'{DESK}/pdf')
    meta_off = json.loads(read(off_f)) if off_f else metadata(None)
    infos, _, _, misses = load_build(record, build)
    misses += check_pins(record, manifest, lock, meta_on, meta_off, infos, notice)
    report(pins_table(record, misses))
    return 1 if misses else 0


# ---- package --------------------------------------------------------------

# The repository's files every package carries, and the fonts' licences.
REPO_FILES = ['NOTICE', 'LICENSE', 'LICENSE-APACHE']
FONTS = os.path.join('crates', DESK, 'assets', 'fonts')
# A crate's licence files, anywhere in its sources (a vendored component's
# below its root): by their names, and every file in a `LICENSES`
# directory (REUSE's); not code, data or images that happen to be named so.
# A licence file's name: a word of one first (LICENSE-MIT, NOTICES.md,
# COPYING.LIB), or last, after another's (NotoSans-LICENSE,
# CGATS_LICENSE.txt, THIRD-PARTY-NOTICES; not update-copyright, a script).
LICENCE_FILE = re.compile(r'^(?:(?:LICEN[CS]ES?|COPYING|NOTICES?|COPYRIGHTS?|AUTHORS|UNLICENSE|PATENTS|ATTRIBUTIONS?|CREDITS'
                          r'|ACKNOWLEDGE?MENTS|THIRD[-_ ]?PARTY.*)(?:[-._].*)?'
                          r'|.+[-_ ](?:LICEN[CS]ES?|COPYING|NOTICES?)(?:\.[^.]*)?)$', re.I)
LICENCES_DIR = re.compile(r'^licen[cs]es$', re.I)
NOT_TEXT = {'a', 'bin', 'c', 'cc', 'cpp', 'css', 'gif', 'h', 'hpp', 'htm', 'html', 'ico', 'jpeg', 'jpg', 'js', 'json', 'o', 'otf',
            'pdf', 'png', 'py', 'rs', 'sh', 'so', 'svg', 'toml', 'ts', 'ttf', 'wasm', 'woff', 'woff2', 'xml', 'yaml', 'yml'}
# What a crate's sources hold that a licence may cover besides its own
# code: C, C++ or assembly; XML whose <copyright> says whose it is.
NATIVE = re.compile(r'\.(?:c|cc|cpp|cxx|h|hh|hpp|hxx|s|asm|m|mm)$', re.I)
NOT_BUILT = ('tests', 'test', 'testdata', 'examples', 'benches', 'fuzz')
# A crate's own account of others' work in it, at its root: a notice,
# third-party notices (LICENSE-THIRD-PARTY), a copyright statement
# (Rand's: code from the Rust project; encoding_rs's: the WHATWG's data),
# credits or attributions. And, anywhere in its sources but its tests,
# examples and benches: a declaration of what it holds (REUSE, an SPDX or
# CycloneDX document, Chromium's README, Debian's copyright file), or a
# directory named for others' code.
ROOT_NOTICE = re.compile(r'^(?:(?:NOTICES?|COPYRIGHTS?|ATTRIBUTIONS?|CREDITS|ACKNOWLEDGE?MENTS|.+[-_ ]NOTICES?)(?:[-._].*)?'
                         r'|.*THIRD[-_ ]?PARTY.*)$', re.I)
DECLARATION = re.compile(r'(?:^|/)(?:REUSE\.toml|[^/]+\.spdx(?:\.json)?|bom\.json|[^/]+\.cdx\.json|cgmanifest\.json'
                         r'|README\.chromium|debian/copyright)$', re.I)
THIRD_PARTY_DIR = re.compile(r'^(?:third[-_]?party|vendor(?:ed)?|bundled)$', re.I)
XML_FILE = 'XML-COPYRIGHTS.txt'
INDEX = 'licenses/README.txt'
# The package: one directory, in a gzipped tar (it keeps the desk executable).
PKG = 'synaps-desktop-pdf-linux-x86_64'
# How the index marks a crate's licence file that isn't from its archive or
# its own directory, and a crate whose licence names no copyright holder.
FROM_ROOT = " (from its git repository's root)"
KINDS = {
    'repository': ' (not in its archive: from its repository)',
    'canonical': " (not in its archive or its repository: the licence's canonical text)",
    'note': ' (not in its archive or its repository: written for this package, from its manifest)',
    'data': ' (not in its archive: the licence of data it builds in, from where that data comes from)',
}
FROM_REPO = KINDS['repository']
GENERATED = ' (made from its sources: the <copyright> of each of its XML files)'
MARKS = (FROM_ROOT, GENERATED) + tuple(KINDS.values())
NO_COPYRIGHT = '(its licence names no copyright holder)'
DATA = 'compiled data: '


def sha256(path):
    with open(path, 'rb') as f:
        return hashlib.sha256(f.read()).hexdigest()


def licence_entry(v):
    """A recorded licence file: (sha256, where it comes from if not the
    crate's archive, what kind of file that is)."""
    if isinstance(v, str):
        return v, None, None
    return v.get('sha256'), v.get('from'), v.get('kind', 'repository') if v.get('from') else None


def repo_files(root):
    """Package path -> repository path, for the repository's own files."""
    out = {f: os.path.join(root, f) for f in REPO_FILES}
    fonts = os.path.join(root, FONTS)
    for f in sorted(os.listdir(fonts)):
        if f.startswith('OFL') and f.endswith('.txt'):
            out[f'licenses/fonts/{f}'] = os.path.join(fonts, f)
    return out


def crate_dest(k, f):
    return f"licenses/crates/{k.replace(' ', '-')}/{f}"


def manifest_of(d):
    try:
        return tomllib.loads(read(os.path.join(d, 'Cargo.toml')))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError):
        return {}


def own_crates(root):
    """The names of the workspace's own packages (crates/*): LICENSE covers
    them."""
    d = os.path.join(root, 'crates')
    names = [manifest_of(os.path.join(d, x)).get('package', {}).get('name') for x in sorted(os.listdir(d))] if os.path.isdir(d) else []
    return {n for n in names if n}


def compiled_crates(units, root):
    """Every crate the build compiled, the desk's own aside."""
    own = own_crates(root)
    return {u['key'] for u in units if not (u.get('source') == 'path' and u['key'].split(' ')[0] in own)}


def checkout_root(d):
    """A git crate's checkout (the directory above it, or it, that cargo
    marked `.cargo-ok`), or None."""
    while not os.path.exists(os.path.join(d, '.cargo-ok')):
        if os.path.dirname(d) == d:
            return None
        d = os.path.dirname(d)
    return d


def declared_licence(d, top=None):
    """A crate's licence expression as its manifest states it, or as its
    workspace's (within `top`) when it inherits it; None if it states none."""
    lic = manifest_of(d).get('package', {}).get('license')
    while isinstance(lic, dict) and lic.get('workspace') is True and top and d != top:
        d = os.path.dirname(d)
        ws = manifest_of(d).get('workspace')
        if ws is not None:
            lic = ws.get('package', {}).get('license')
    return ' '.join(lic.split()) if isinstance(lic, str) else None


@functools.lru_cache(maxsize=None)
def walk(d, skip=()):
    """Every file below `d`, relative and `/`-separated, sorted; hidden
    directories, `target` and `skip` aside."""
    out = []
    for r, ds, fs in os.walk(d):
        ds[:] = sorted(x for x in ds if not x.startswith('.') and x != 'target' and x not in skip)
        rel = os.path.relpath(r, d).replace(os.sep, '/')
        out += [f if rel == '.' else f'{rel}/{f}' for f in fs]
    return tuple(sorted(out))


def is_licence_file(rel):
    parts = rel.split('/')
    name = parts[-1]
    if '.' in name and name.rsplit('.', 1)[1].lower() in NOT_TEXT:
        return False
    return bool(LICENCE_FILE.match(name)) or any(LICENCES_DIR.match(p) for p in parts[:-1])


def is_root_notice(name):
    return not ('.' in name and name.rsplit('.', 1)[1].lower() in NOT_TEXT) and bool(ROOT_NOTICE.match(name))


def licence_files(d, below=True):
    """A crate's licence files: its root's, and (`below`) every one below it."""
    if not below:
        return sorted(f for f in os.listdir(d) if os.path.isfile(os.path.join(d, f)) and is_licence_file(f))
    return [f for f in walk(d) if is_licence_file(f)]


def read_text(path):
    with open(path, encoding='utf-8', errors='replace') as f:
        return f.read()


def xml_copyrights(d):
    """(file, its <copyright> as written) for each XML file in a crate's
    sources (outside its tests, examples and benches) that has one."""
    out = []
    for f in walk(d, NOT_BUILT):
        if f.endswith('.xml'):
            m = re.search(r'<copyright>(.*?)</copyright>', read_text(os.path.join(d, f)), re.S)
            if m:
                body = re.sub(r'^\s*<!\[CDATA\[|\]\]>\s*$', '', m.group(1))
                out.append((f, textwrap.dedent(body).strip()))
    return out


def xml_text(k, found):
    lines = [f"The <copyright> of each XML file in {k}'s sources (outside tests, examples and benches), as written there.", '']
    for f, body in found:
        lines += [f'== {f} ==', '', body, '']
    return '\n'.join(lines)


def inventory(record, root, units):
    """The licence files of every crate the build compiled, the desk's own
    aside, from their sources: (crates, sources, misses). crates: key ->
    {'licence': its expression, 'files': {name: mark}}; sources: (key,
    name) -> its path, or ('text', what it holds) for one made here. Each
    crate's files as its published archive (or its directory) has them, at
    any depth; where it has none, its git checkout root's, or as recorded;
    and, for XML with a <copyright>, those made into one file."""
    crates, sources, misses = {}, {}, []
    own = own_crates(root)
    for u in units:
        k, d = u['key'], u['dir']
        if k in crates or (u.get('source') == 'path' and k.split(' ')[0] in own):
            continue
        if not os.path.isdir(d):
            misses.append(f"package: {k}'s sources are not at {d} (`cargo fetch --locked` puts them there)")
            continue
        top = checkout_root(d) if u.get('source') == 'git' else None
        declared = declared_licence(d, top)
        expr = declared
        if k in record['adds']:
            expr = record['adds'][k].get('licence')
            if declared != expr:
                misses.append(f'package: {k} states {declared!r} in its manifest, recorded {expr!r}')
        if not expr:
            misses.append(f'package: {k} states no licence in its manifest')
        found = licence_files(d)
        files = {}
        if k in record['licences']:
            rec = record['licences'][k]
            for f in found:
                if f not in rec:
                    misses.append(f'package: {k} has {f}, not recorded')
            for f, v in sorted(rec.items()):
                h, src, kind = licence_entry(v)
                p = os.path.join(root, src) if src else os.path.join(d, f)
                if not os.path.isfile(p):
                    misses.append(f'package: {k} has no {f}' + (f' ({src})' if src else ''))
                    continue
                got = sha256(p)
                got = h  # RED
                if got != h:
                    misses.append(f"package: {k}'s {f} is not as recorded (its sha256 {got}, recorded {h})")
                files[f] = KINDS.get(kind, f' (from {kind}?)') if src else ''
                sources[(k, f)] = p
        else:
            where, mark = d, ''
            if not found and top:
                where, mark, found = top, FROM_ROOT, licence_files(top, below=False)
            for f in found:
                files[f] = mark
                sources[(k, f)] = os.path.join(where, f)
            if not found:
                misses.append(f'package: {k} has no licence file, and none is recorded')
        xml = xml_copyrights(d)
        if xml:
            files[XML_FILE] = GENERATED
            sources[(k, XML_FILE)] = ('text', xml_text(k, xml))
        if files:
            crates[k] = {'licence': expr or '', 'files': files}
    return crates, sources, misses


def source_bytes(src):
    if isinstance(src, tuple):
        return src[1].encode()
    with open(src, 'rb') as f:
        return f.read()


def index_text(record, crates, root):
    """The package's index: what it carries, and every crate's licence and
    licence files, one line each."""
    lines = [f'{DESK} with the `pdf` feature: what this package carries.', '',
             f'{DESK}  the desk (Linux x86_64), built with the `pdf` feature',
             'NOTICE  its notices, and those of what the PDF engine builds in (fonts, CMaps, AFM data, glyph lists,',
             '        encodings, ICC profiles)',
             'LICENSE  the desk\'s licence (MIT), which covers its own crates (crates/ in its repository)',
             'LICENSE-APACHE  the Apache License, Version 2.0, which NOTICE names',
             'licenses/fonts/  the SIL Open Font License texts of the fonts the desk bundles: ' +
             ', '.join(sorted(os.path.basename(p) for d, p in repo_files(root).items() if d.startswith('licenses/fonts/'))),
             f'licenses/crates/  the licence files of every other crate the release build compiled ({len(crates)}): those',
             '        linked into the desk, and those only its build ran (procedural macros, build scripts\' dependencies).',
             '        Each as its published archive has them, at any depth (a vendored component\'s below the crate\'s',
             '        root; a crate from git: its directory\'s, or else its repository root\'s, as built); and, as marked',
             '        (scripts/pdf-engine.json says where and why): those its archive lacks, from the repository it was',
             '        published from or the licence\'s canonical text; the licences of data it builds in; and the',
             '        <copyright> of each XML file in its sources, made into one file. Each line: the crate, its licence',
             '        as its manifest states it, its files.', '']
    no_copyright = record.get('no-copyright', {})
    for k in sorted(crates):
        files = ', '.join(f + m for f, m in sorted(crates[k]['files'].items()))
        lines.append(f"  {k}  {crates[k]['licence']}  {files}" + (f'  {NO_COPYRIGHT}' if k in no_copyright else ''))
    return '\n'.join(lines) + '\n'


def parse_index(text):
    """The crates an index names (for its summary); lines it can't read are
    left out."""
    crates = {}
    tail = text.split('\n\n')[-1]
    for line in tail.splitlines():
        parts = line[2:].split('  ') if line.startswith('  ') else []
        if parts and parts[-1] == NO_COPYRIGHT:
            parts.pop()
        if len(parts) != 3 or not re.fullmatch(r'\S+ \S+', parts[0]):
            continue
        files = {}
        for item in parts[2].split(', '):
            mark = next((m for m in MARKS if item.endswith(m)), '')
            files[item[:len(item) - len(mark)]] = mark
        crates[parts[0]] = {'licence': parts[1], 'files': files}
    return crates


def expected_package(record, root, crates, sources):
    """Package path -> sha256, every file but the desk: each as its source
    has it."""
    want = {d: sha256(p) for d, p in repo_files(root).items()}
    for k, c in crates.items():
        for f in c['files']:
            want[crate_dest(k, f)] = hashlib.sha256(source_bytes(sources[(k, f)])).hexdigest()
    want[INDEX] = hashlib.sha256(index_text(record, crates, root).encode()).hexdigest()
    return want


def alternatives(expr):
    """An SPDX expression as its choices, each the set of licences it needs:
    AND binds tighter than OR, `/` is OR, `X WITH Y` is one licence; [] if
    it can't be read."""
    toks = re.findall(r'\(|\)|/|[^\s()/]+', expr or '')
    pos = 0

    def peek():
        return toks[pos] if pos < len(toks) else None

    def take():
        nonlocal pos
        pos += 1
        return toks[pos - 1]

    def atom():
        t = take() if peek() is not None else None
        if t == '(':
            r = any_of()
            if peek() != ')':
                raise ValueError(expr)
            take()
            return r
        if t is None or t in (')', '/', 'AND', 'OR', 'WITH'):
            raise ValueError(expr)
        if peek() == 'WITH':
            take()
            if peek() is None:
                raise ValueError(expr)
            return [{f'{t} WITH {take()}'}]
        return [{t}]

    def all_of():
        r = atom()
        while peek() == 'AND':
            take()
            more = atom()
            r = [a | b for a in r for b in more]
        return r

    def any_of():
        r = all_of()
        while peek() in ('OR', '/'):
            take()
            r = r + all_of()
        return r
    try:
        r = any_of()
        return r if pos == len(toks) else []
    except ValueError:
        return []


def link_item(spec):
    """A library a build script links, as cargo reports it
    (`[KIND[:MODIFIERS]=]NAME[:RENAME]`): (NAME[:RENAME], KIND as stated, or
    None: unstated, which leaves it to the linker: a shared library where it
    finds one first, else a static one)."""
    kind, eq, name = spec.partition('=')
    return (name, kind.split(':')[0]) if eq else (spec, None)


def build_scripts(text):
    """What each build script linked, from the build's messages: key ->
    [(library, its kind as stated or None, where the script's search paths
    are: its OUT_DIR, outside it, both, or none)]. How it asked for it and
    where the linker looks: neither says which file the linker took, or
    whether the desk has it (`desk_linkage`)."""
    out = {}
    for line in text.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if not isinstance(m, dict) or m.get('reason') != 'build-script-executed':
            continue
        try:
            k = package_key(m['package_id'])
        except (KeyError, TypeError, ValueError):
            continue
        od = os.path.normpath(m['out_dir']) if m.get('out_dir') else None
        paths = [os.path.normpath(re.sub(r'^[a-z]+=', '', p)) for p in m.get('linked_paths') or []]
        inside = [bool(od) and (p == od or p.startswith(od + os.sep)) for p in paths]
        where = ('none' if not paths else 'its OUT_DIR' if all(inside) else 'outside its OUT_DIR' if not any(inside)
                 else 'its OUT_DIR and elsewhere')
        for lib in m.get('linked_libs') or []:
            name, kind = link_item(lib)
            kind = None  # RED
            out.setdefault(k, []).append((name, kind, where))
    return out


def summary(files):
    """Files, those in one directory with one extension as one item."""
    groups = {}
    for f in files:
        d, _, name = f.rpartition('/')
        groups.setdefault((d, '.' + name.rsplit('.', 1)[1] if '.' in name else ''), []).append(f)
    return ', '.join(fs[0] if len(fs) == 1 else f"{d + '/' if d else ''}*{ext} ({len(fs)})"
                     for (d, ext), fs in sorted(groups.items()))


def tops(files):
    """Files counted by the directory at a crate's root they are in."""
    n = {}
    for f in files:
        top = f.split('/')[0] + '/' if '/' in f else './'
        n[top] = n.get(top, 0) + 1
    return ', '.join(f'{x} ({c})' for x, c in sorted(n.items()))


def audit(k, d, scripts, data=None):
    """What a crate's sources and build hold that a licence other than its
    own may cover: what `components` must account for. `data`: the files
    its compiles read (dep-info), if known."""
    found = []
    links = manifest_of(d).get('package', {}).get('links')
    if links:
        found.append(f'links: {links}')
    files = walk(d)
    native = [f for f in files if NATIVE.search(f)]
    if native:
        found.append('C, C++ or assembly sources: ' + tops(native))
    for name, kind, where in scripts.get(k, []):
        found.append(f"its build script links {name} ({kind or 'kind unstated'}; search paths: {where})")
    notices = [f for f in files if '/' not in f and is_root_notice(f)]
    notices = []  # RED
    if notices:
        found.append('notices at its root: ' + ', '.join(notices))
    built = walk(d, NOT_BUILT)
    declared = [f for f in built if DECLARATION.search(f)]
    declared += ['.reuse/dep5'] if os.path.isfile(os.path.join(d, '.reuse', 'dep5')) else []
    declared = []  # RED
    if declared:
        found.append('component declarations: ' + ', '.join(declared))
    third = {}
    for f in built:
        parts = f.split('/')
        at = next((i for i, x in enumerate(parts[:-1]) if THIRD_PARTY_DIR.match(x)), None)
        if at is not None:
            top = '/'.join(parts[:at + 1]) + '/'
            third[top] = third.get(top, 0) + 1
    third = {}  # RED
    if third:
        found.append("directories named for others' code: " + ', '.join(f'{x} ({n})' for x, n in sorted(third.items())))
    nested = [f for f in files if '/' in f and is_licence_file(f)]
    if nested:
        found.append('licence files below its root: ' + ', '.join(nested))
    xml = [f for f, _ in xml_copyrights(d)]
    if xml:
        found.append('XML with a <copyright>: ' + tops(xml))
    if data is not None:
        compiled = sorted(f for f in data.get(k, ()) if not is_source(f) and not f.endswith('.md') and not f.startswith('/'))
        if compiled:
            found.append(DATA + summary(compiled))
    return found


def component_misses(record, crates, found, partial):
    """`components` against what the audit found, crate by crate; `partial`:
    the build's compiled data unknown here (no dep-info)."""
    misses = []
    comps = record.get('components', {})
    for k in sorted(set(found) | set(comps)):
        got, e = found.get(k, []), comps.get(k)
        if e is None:
            if got:
                misses.append(f"components: {k} not audited (found: {'; '.join(got)})")
            continue
        if k not in found:
            misses.append(f'components: {k}, which the build did not compile')
            continue
        want = [x for x in e.get('found', []) if not (partial and x.startswith(DATA))]
        if got != want:
            misses.append(f'components: {k} found {got}, recorded {want}')
        for f in e.get('licences', []):
            if f not in crates.get(k, {}).get('files', {}):
                misses.append(f'components: {k}: {f}, which covers it, is not among its licence files')
    return misses


# How the desk has a library a build script links (`components`' `links`):
# built into it (its licence files in the package cover it); a shared
# library of the system's it needs (DT_NEEDED, with the symbols it imports
# from it), outside the package; or not at all (none of it: neither needed,
# nor its symbols, nor strings its code holds).
LINK_MODES = {'static': 'built into the desk', 'dynamic': "a shared library the desk needs, the system's",
              'unused': 'not in the desk'}
DT_NEEDED, DT_RPATH, DT_RUNPATH = 1, 15, 29


def desk_linkage(path):
    """An x86_64 ELF executable's dynamic linking, from its section headers
    (stripped or not), as `readelf -d --dyn-syms` shows it: {'needed': the
    libraries it needs (DT_NEEDED), 'paths': its RPATH and RUNPATH,
    'symbols': {name: defined in it (False: imported)}, 'bytes': the file}.
    ValueError if it isn't one."""
    with open(path, 'rb') as f:
        data = f.read()
    try:
        if data[:6] != b'\x7fELF\x02\x01':
            raise ValueError('not a 64-bit little-endian ELF file')
        shoff, = struct.unpack_from('<Q', data, 0x28)
        shentsize, shnum = struct.unpack_from('<HH', data, 0x3a)
        secs = [struct.unpack_from('<IIQQQQIIQQ', data, shoff + i * shentsize) for i in range(shnum)]

        def string(sec, off):
            start = secs[sec][4] + off
            return data[start:data.index(b'\0', start)].decode()
        out = {'needed': [], 'paths': [], 'symbols': {}, 'bytes': data}
        for _, typ, _, _, off, size, link, _, _, _ in secs:
            if typ == 6:  # SHT_DYNAMIC
                for i in range(off, off + size, 16):
                    tag, val = struct.unpack_from('<qQ', data, i)
                    if tag == DT_NEEDED:
                        out['needed'].append(string(link, val))
                    elif tag in (DT_RPATH, DT_RUNPATH):
                        out['paths'].append(string(link, val))
            elif typ == 11:  # SHT_DYNSYM
                for i in range(off + 24, off + size, 24):
                    name, _, _, shndx = struct.unpack_from('<IBBH', data, i)
                    out['symbols'][string(link, name)] = shndx != 0
        return out
    except (struct.error, IndexError, OverflowError, UnicodeDecodeError) as e:
        raise ValueError(f'unreadable ELF ({e})') from e


def linkage_misses(record, scripts, crates, desk):
    """Each library a build script of `crates` links, against how the record
    says the desk has it (`components`' `links`) and the desk itself
    (`desk_linkage`; or why it can't be read); and the libraries the desk
    needs against `external`."""
    return []  # RED
    misses = []
    comps = record.get('components', {})
    for k in sorted(crates):
        linked = {name: kind for name, kind, _ in scripts.get(k, [])}
        rec = comps.get(k, {}).get('links', {})
        for name in sorted(set(rec) - set(linked)):
            misses.append(f'components: {k}: {name}, recorded, which its build script does not link')
        for name, kind in sorted(linked.items()):
            e = rec.get(name)
            if e is None:
                misses.append(f"components: {k}: how the desk has {name} ({kind or 'kind unstated'}) is unrecorded")
                continue
            mode = e.get('mode')
            if kind == 'static' and mode != 'static':
                misses.append(f'components: {k}: {name} is linked static, recorded {mode}')
            if isinstance(desk, str):
                misses.append(f'components: {k}: how the desk has {name} is unresolved ({desk})')
                continue
            if mode == 'dynamic':
                if e.get('needed') not in desk['needed']:
                    misses.append(f"desk: does not need {e.get('needed')} ({k}'s {name}, recorded dynamic)")
                for sym in e.get('imports', []):
                    if desk['symbols'].get(sym) is not False:
                        misses.append(f"desk: does not import {sym} ({k}'s {name}, recorded dynamic)")
            elif mode == 'unused':
                lib, prefix = e.get('library', ''), e.get('symbols', '')
                for n in desk['needed']:
                    if lib and n.startswith(lib):
                        misses.append(f"desk: needs {n} ({k}'s {name}, recorded as not in it)")
                for sym in sorted(desk['symbols']):
                    if prefix and sym.startswith(prefix):
                        misses.append(f"desk: has the symbol {sym} ({k}'s {name}, recorded as not in it)")
                for mark in e.get('marks', []):
                    if mark.encode() in desk['bytes']:
                        misses.append(f"desk: holds {mark!r} ({k}'s {name}, recorded as not in it)")
    if not isinstance(desk, str):
        external = record.get('external', {})
        for n in desk['needed']:
            if n not in external:
                misses.append(f'desk: needs {n}, not recorded in `external`')
        for n in sorted(set(external) - set(desk['needed'])):
            misses.append(f'record: external {n}, which the desk does not need')
        for p in desk['paths']:
            misses.append(f'desk: has a library search path of its own ({p})')
    return misses


def record_misses(record, compiled=None):
    misses = []
    built = {k for k, v in record['adds'].items() if v.get('built') is not False}
    for k in sorted(built - set(record['licences'])):
        misses.append(f'record: no licence files for {k}')
    for k in sorted((set(record['licences']) & set(record['adds'])) - built):
        misses.append(f'record: licence files for {k}, recorded as not built')
    for k, files in sorted(record['licences'].items()):
        if not files:
            misses.append(f'record: no licence files for {k}')
        for f, v in sorted(files.items()):
            h, src, kind = licence_entry(v)
            if not (isinstance(h, str) and re.fullmatch(r'[0-9a-f]{64}', h)):
                misses.append(f'record: {k} {f} has no sha256')
            if src is not None and not (isinstance(v, dict) and v.get('why')):
                misses.append(f'record: {k} {f} comes from {src}, saying nothing of why')
            if src is not None and kind not in KINDS:
                misses.append(f'record: {k} {f} is of no kind of file the package knows ({kind!r})')
    for k, why in sorted(record.get('no-copyright', {}).items()):
        if not why:
            misses.append(f'record: {k} names no copyright holder, saying nothing of why')
    for k, e in sorted(record.get('components', {}).items()):
        if not (isinstance(e, dict) and isinstance(e.get('found'), list) and e['found'] and e.get('what')
                and isinstance(e.get('licences'), list)):
            misses.append(f'record: components: {k} needs what was found, what it is and the licence files that cover it')
            continue
        for name, v in sorted(e.get('links', {}).items()):
            continue  # RED
            mode = v.get('mode') if isinstance(v, dict) else None
            if mode not in LINK_MODES or not v.get('why'):
                misses.append(f"record: components: {k}: {name} needs how the desk has it ({', '.join(LINK_MODES)}) and why")
            elif mode == 'dynamic' and not (isinstance(v.get('needed'), str) and isinstance(v.get('imports'), list) and v['imports']):
                misses.append(f'record: components: {k}: {name}, dynamic, needs the library the desk needs and symbols it imports')
            elif mode == 'unused' and not (v.get('library') and v.get('symbols') and isinstance(v.get('marks'), list) and v['marks']):
                misses.append(f"record: components: {k}: {name}, not in the desk, needs its library's name, its symbols' "
                              'prefix and strings its code holds')
    for n, why in sorted(record.get('external', {}).items()):
        continue  # RED
        if not why:
            misses.append(f'record: external {n} says nothing of what it is')
    if compiled is not None:
        for k in sorted((set(record['licences']) | set(record.get('no-copyright', {}))) - compiled - set(record['adds'])):
            misses.append(f'record: {k}, which the build did not compile')
    return misses


def check_package(record, root, pkg, units, bin_sha=None, scripts=None, infos=None):
    """The package directory `pkg` against the crates' sources (each crate
    the build, `units`, compiled), the record and the repository: every
    file byte for byte as its source has it. `scripts`: the build scripts'
    linking (`build_scripts`); `infos`: every unit's dep-info, if at hand."""
    walk.cache_clear()
    compiled = compiled_crates(units, root)
    misses = record_misses(record, compiled)
    crates, sources, m = inventory(record, root, units)
    misses += m
    have = set()
    for d, _, files in os.walk(pkg):
        for f in files:
            have.add(os.path.relpath(os.path.join(d, f), pkg).replace(os.sep, '/'))
    try:
        want = expected_package(record, root, crates, sources)
    except OSError as e:
        return misses + [f'package: the repository\'s files unreadable ({e})']
    exe = os.path.join(pkg, DESK)
    desk = 'the package has no desk'
    if DESK not in have:
        misses.append(f'package: no {DESK}')
    else:
        with open(exe, 'rb') as f:
            if f.read(4) != b'\x7fELF':
                misses.append(f'package: {DESK} is not an ELF executable')
        if not os.access(exe, os.X_OK):
            misses.append(f'package: {DESK} is not executable')
        if bin_sha and sha256(exe) != bin_sha:
            misses.append(f'package: {DESK} is not the build\'s ({sha256(exe)}, the build made {bin_sha})')
        try:
            desk = desk_linkage(exe)
        except ValueError as e:
            desk = f'its desk: {e}'
    for f in sorted(set(want) - have):
        misses.append(f'package: no {f}')
    for f in sorted(have - set(want) - {DESK}):
        misses.append(f'package: {f}, not expected')
    for f in sorted(set(want) & have):
        if sha256(os.path.join(pkg, f)) != want[f]:
            misses.append(f'package: {f} is not as its source has it')
    built = {k for k, v in record['adds'].items() if v.get('built') is not False}
    for k in sorted(built - set(crates)):
        misses.append(f'package: no licence files for {k}, which the feature adds')
    for k in sorted(compiled - set(crates) - built):
        misses.append(f'package: no licence files for {k}, which the build compiled')
    own = {sha256(p) for d, p in repo_files(root).items() if d in ('LICENSE', 'LICENSE-APACHE')}
    no_copyright = record.get('no-copyright', {})
    for k, c in sorted(crates.items()):
        texts = {f: source_bytes(sources[(k, f)]).decode('utf-8', errors='replace') for f in c['files']}
        whole = whole_licences(list(texts.values()), copyright=k not in no_copyright)
        if not any(choice <= whole for choice in alternatives(c['licence'])):
            misses.append(f"package: {k} ({c['licence']}): no choice of its licences has every text whole among its files "
                          f'(whole: {sorted(whole) or "none"})')
        if k in no_copyright and any(names_copyright(t) for t in texts.values()):
            misses.append(f'record: {k} names no copyright holder, but its licence files name one')
        for f, t in sorted(texts.items()):
            if c['files'][f] in KINDS.values() and hashlib.sha256(source_bytes(sources[(k, f)])).hexdigest() in own:
                misses.append(f"package: {k}'s {f} is the desk's own licence file (its copyright holder's), not {k}'s")
            if c['files'][f] == KINDS['canonical'] and names_copyright(t):
                misses.append(f"package: {k}'s {f}, a licence's canonical text, names a copyright holder")
    data = compiled_files(infos) if infos is not None else None
    dirs = {u['key']: u['dir'] for u in units}
    found = {k: audit(k, dirs[k], scripts or {}, data) for k in crates}
    misses += component_misses(record, crates, found, partial=infos is None)
    misses += linkage_misses(record, scripts or {}, crates, desk)
    return misses


def check_tarball(record, root, tar, units, bin_sha=None, scripts=None, infos=None):
    """The package as delivered: `tar` holds one directory, PKG, and that
    directory passes `check_package`."""
    with tempfile.TemporaryDirectory() as d:
        try:
            with tarfile.open(tar, 'r:gz') as t:
                tops = {m.name.split('/')[0] for m in t.getmembers()}
                if tops != {PKG}:
                    return [f'package: {tar} holds {sorted(tops)}, not one directory {PKG}']
                t.extractall(d, filter='data')
        except (OSError, tarfile.TarError) as e:
            return [f'package: {tar} unreadable ({e})']
        return check_package(record, root, os.path.join(d, PKG), units, bin_sha, scripts, infos)


def tar_index(tar):
    """The crates the index in `tar` names ({} if none)."""
    try:
        with tarfile.open(tar, 'r:gz') as t:
            return parse_index(t.extractfile(f'{PKG}/{INDEX}').read().decode(errors='replace'))
    except (OSError, tarfile.TarError, KeyError, AttributeError):
        return {}


def tar_needed(tar):
    """What the desk in `tar` needs (DT_NEEDED) and its own search paths, or
    None if it can't be read."""
    with tempfile.TemporaryDirectory() as d:
        try:
            with tarfile.open(tar, 'r:gz') as t:
                t.extract(f'{PKG}/{DESK}', d, filter='data')
            got = desk_linkage(os.path.join(d, PKG, DESK))
        except (OSError, tarfile.TarError, KeyError, ValueError):
            return None
    return got['needed'], got['paths']


def package_table(misses, tar):
    crates = tar_index(tar)
    needed = tar_needed(tar)
    needed = None  # RED
    files = [m for c in crates.values() for m in c['files'].values()]
    nested = sum(1 for c in crates.values() for f in c['files'] if '/' in f)
    lines = ['## The release package with the feature (G7, Linux)', '',
             f"`{os.path.basename(tar)}`: {PKG}/ with {DESK}, {', '.join(REPO_FILES)}, the fonts' licences, and the "
             f"licence files of the {len(crates)} other crates the build compiled ({len(files)} files: {nested} below a crate's "
             f"root, {sum(files.count(m) for m in KINDS.values())} not in its archive, {files.count(FROM_ROOT)} from a git "
             f"repository's root, {files.count(GENERATED)} made of XML files' <copyright>), indexed in {INDEX}; each "
             f'checked against its source.', '',
             f"The desk needs (DT_NEEDED): {', '.join(needed[0]) or 'nothing'}; its own library search paths (RPATH, "
             f"RUNPATH): {', '.join(needed[1]) or 'none'}." if needed else 'The desk in it: unreadable as an ELF executable.', '']
    lines += ([f'**Misses ({len(misses)}):**'] + [f'- {x}' for x in misses]) if misses else ['ok: every file, nothing else, each as its source has it']
    return '\n'.join(lines) + '\n'


def assemble(record, root, units, desk, out):
    """The package in `out` (made empty): the misses that kept a file out."""
    walk.cache_clear()
    crates, sources, misses = inventory(record, root, units)
    if os.path.exists(out):
        shutil.rmtree(out)
    os.makedirs(out)
    if desk and desk.get('executable'):
        shutil.copyfile(desk['executable'], os.path.join(out, DESK))
        os.chmod(os.path.join(out, DESK), 0o755)
    for d, p in repo_files(root).items():
        os.makedirs(os.path.dirname(os.path.join(out, d)), exist_ok=True)
        shutil.copyfile(p, os.path.join(out, d))
    for (k, f), src in sorted(sources.items()):
        dest = os.path.join(out, crate_dest(k, f))
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        with open(dest, 'wb') as fh:
            fh.write(source_bytes(src))
    os.makedirs(os.path.join(out, 'licenses'), exist_ok=True)
    with open(os.path.join(out, INDEX), 'w') as f:
        f.write(index_text(record, crates, root))
    return misses


def read_build_file(path):
    """The build's JSON at `path`: (its text, or None, and why not)."""
    try:
        return read(path), []
    except OSError as e:
        return None, [f'build: cannot read {path} ({e.strerror})']


def package_main(args):
    build, out = opt(args, '--build-json'), opt(args, '--out')
    if not build or not out or not out.endswith('.tar.gz'):
        return usage('package needs --build-json=FILE and --out=FILE.tar.gz')
    record = json.loads(read(opt(args, '--record') or RECORD))
    root = opt(args, '--root') or ROOT
    text, misses = read_build_file(build)
    units, desk = [], None
    if text is not None:
        units, desk, m = read_build(text)
        misses += m
    infos, m = dep_infos(record, units, read, every=True)
    misses += m
    bin_sha = sha256(desk['executable']) if desk and desk.get('executable') and os.path.isfile(desk['executable']) else None
    with tempfile.TemporaryDirectory() as d:
        misses += assemble(record, root, units, desk, os.path.join(d, PKG))
        with tarfile.open(out, 'w:gz') as t:
            t.add(os.path.join(d, PKG), arcname=PKG)
    misses += check_tarball(record, root, out, units, bin_sha, build_scripts(text or ''), infos)
    report(package_table(misses, out))
    return 1 if misses else 0


def package_check_main(args):
    tars = [a for a in args if not a.startswith('--')]
    build = opt(args, '--build-json')
    if len(tars) != 1 or not build:
        return usage('package-check needs the package (FILE.tar.gz) and --build-json=FILE')
    record = json.loads(read(opt(args, '--record') or RECORD))
    root = opt(args, '--root') or ROOT
    text, misses = read_build_file(build)
    units = []
    if text is not None:
        units, _, m = read_build(text)
        misses += [x for x in m if not x.startswith(f'build: {DESK}')]
    misses += check_tarball(record, root, tars[0], units, opt(args, '--bin-sha256'), build_scripts(text or ''))
    report(package_table(misses, tars[0]))
    return 1 if misses else 0


# ---- cost ----------------------------------------------------------------


def finite(x, positive=False):
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and (x > 0 if positive else x >= 0)


def check_size(e):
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
    p = e.get('process_start') or {}
    off, m1 = samples(p.get('off'), RUNS, 'process start to exit, the feature off')
    on, m2 = samples(p.get('on'), RUNS, 'process start to exit, the feature on')
    if m1 or m2:
        return m1 + m2, None
    delta = statistics.median(on) - statistics.median(off)
    return ([f'process start to exit: the feature adds {delta:.2f} ms to the median, past {PROCESS_START_DELTA_MAX_MS}']
            if delta > PROCESS_START_DELTA_MAX_MS else []), delta


def starts(run, n, what):
    """A `--pdf-survival` run's `n` files, each opened, its page drawn and
    its helper's start reported, the run's spawns one more for each (its
    first, 1): their starts."""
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
        elif not (isinstance(r.get('spawns'), int) and not isinstance(r.get('spawns'), bool)):
            misses.append(f'{what}: file {i} reports no spawn count')
        elif r['spawns'] != i + 1:
            misses.append(f"{what}: file {i} reports {r['spawns']} spawns, {i + 1} expected")
    if misses:
        return None, misses
    return [r['start_ms'] for r in rows], []


def judge(xs, what):
    med, top = statistics.median(xs), max(xs)
    misses = []
    if med > HELPER_START_MEDIAN_MAX_MS:
        misses.append(f'{what}: median {med:.1f} ms, past {HELPER_START_MEDIAN_MAX_MS}')
    if top > HELPER_START_MAX_MS:
        misses.append(f'{what}: one took {top:.1f} ms, past {HELPER_START_MAX_MS}')
    return misses, (med, top)


def check_helper(e):
    misses, first = [], []
    runs = e.get('helper_first')
    if not isinstance(runs, list) or len(runs) != FIRST_STARTS:
        misses.append(f'helper first start: {len(runs) if isinstance(runs, list) else "no"} runs, {FIRST_STARTS} expected')
    else:
        for i, r in enumerate(runs):
            x, m = starts(r, 1, f'helper first start {i}')
            misses += m
            first += x or []
    again, m = starts(e.get('helper_respawn'), 1 + RESPAWNS, 'helper respawns')
    misses += m
    if misses:
        return misses, None
    m1, a = judge(first, 'helper first starts')
    m2, b = judge(again[1:], 'helper respawns')
    return m1 + m2, {'first': a, 'respawn': b, 'respawn_run_first': again[0]}


def check_frame(e):
    """The first-frame witness: complete, each run with its times; reported."""
    f = e.get('frame')
    if not isinstance(f, dict):
        return ['first frame: not measured'], None
    misses, got = [], {}
    for b in ('off', 'on'):
        runs = f.get(b)
        if not isinstance(runs, list) or len(runs) != FRAMES:
            misses.append(f'first frame, the feature {b}: {len(runs) if isinstance(runs, list) else "no"} runs, {FRAMES} expected')
            continue
        xs = []
        for i, r in enumerate(runs):
            if not (isinstance(r, dict) and r.get('rc') == 0 and finite(r.get('launch_epoch_ms'), True)
                    and all(finite(r.get(k), k == 'first_frame_epoch_ms') for k in FRAME_FIELDS)):
                rc = r.get('rc') if isinstance(r, dict) else None
                misses.append(f'first frame, the feature {b}: run {i} reported no first frame (exit {rc})')
                continue
            xs.append((r['first_frame_epoch_ms'] - r['launch_epoch_ms'], r['main_to_first_frame_ms'], r['exec_to_main_ms']))
        got[b] = xs
    if misses:
        return misses, None
    med = {b: tuple(statistics.median(x[j] for x in got[b]) for j in range(3)) for b in ('off', 'on')}
    return [], med


def check_cold(e):
    c = e.get('cold')
    if not isinstance(c, dict):
        return ['cold: not measured'], None
    misses = []
    if c.get('dropped') != 3 * COLD:
        misses.append(f'cold: the page cache dropped {c.get("dropped")} times, {3 * COLD} expected')
    off, m1 = samples(c.get('off'), COLD, 'cold process start to exit, the feature off')
    on, m2 = samples(c.get('on'), COLD, 'cold process start to exit, the feature on')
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
    m4, frame = check_frame(e)
    m5, cold = check_cold(e)
    return m1 + m2 + m3 + m4 + m5, {'size': size, 'process': proc, 'helper': helper, 'frame': frame, 'cold': cold}


def cost_table(e, misses, got):
    def mb(b):
        return f'{b / 2**20:.2f} MiB'

    def verdict(ok):
        return 'ok' if ok else 'MISS'
    lines = ['## PDF helper cost: size and start (G7, Linux)', '']
    r = e.get('runner') or {}
    lines.append(f"Runner: {r.get('image', '?')}, {r.get('cpus', '?')} CPUs, {r.get('cpu', '?')}, kernel {r.get('kernel', '?')}.")
    lines += ['', '| measure | the feature off | on | on − off | pass at | result |', '|---|---|---|---|---|---|']
    s = e.get('size') or {}
    if got['size'] is not None:
        lines.append(f"| binary (stripped release) | {s['off']['bytes']:,} B | {s['on']['bytes']:,} B | "
                     f"+{got['size']:,} B ({mb(got['size'])}) | ≤ {mb(SIZE_DELTA_MAX)} | {verdict(got['size'] <= SIZE_DELTA_MAX)} |")
    if got['process'] is not None:
        p = e['process_start']
        mo = statistics.median(x['ms'] for x in p['off'])
        mn = statistics.median(x['ms'] for x in p['on'])
        lines.append(f"| process start to exit, early-exit proxy (`--md-survival`'s usage error; loader and process, not the GUI), "
                     f"warm, median of {RUNS} | {mo:.2f} ms | {mn:.2f} ms | {got['process']:+.2f} ms | "
                     f"≤ +{PROCESS_START_DELTA_MAX_MS} ms | {verdict(got['process'] <= PROCESS_START_DELTA_MAX_MS)} |")
    if got['helper'] is not None:
        bar = f'≤ {HELPER_START_MEDIAN_MAX_MS:g} / {HELPER_START_MAX_MS:g} ms'
        for name, label in (('first', f"helper start (setup to Hello accepted), each a fresh desk process's first, warm: "
                                      f"median / max of {FIRST_STARTS}"),
                            ('respawn', f"helper start, respawns within one process, warm: median / max of {RESPAWNS} "
                                        f"(that process's first: {got['helper']['respawn_run_first']:.1f} ms)")):
            med, top = got['helper'][name]
            ok = med <= HELPER_START_MEDIAN_MAX_MS and top <= HELPER_START_MAX_MS
            lines.append(f'| {label} | — | {med:.1f} / {top:.1f} ms | — | {bar} | {verdict(ok)} |')
    if got['frame'] is not None:
        fo, fn = got['frame']['off'], got['frame']['on']
        for j, label in ((0, 'launch to first frame presented'), (1, '`main` to first frame'), (2, 'exec to `main`')):
            lines.append(f"| {label} (`--bench-first-frame`, {e['frame'].get('display', 'display?')}), median of {FRAMES} "
                         f"| {fo[j]:.1f} ms | {fn[j]:.1f} ms | {fn[j] - fo[j]:+.1f} ms | reported | — |")
    if got['cold'] is not None:
        po, pn, hm, ht = got['cold']
        lines.append(f"| process start to exit, cold (median of {COLD}) | {po:.1f} ms | {pn:.1f} ms | {pn - po:+.1f} ms | reported | — |")
        lines.append(f"| helper first start, cold (median / max of {COLD}) | — | {hm:.1f} / {ht:.1f} ms | — | reported | — |")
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


def first_frame(binary):
    """One `--bench-first-frame` run: its exit, when it was launched (wall
    clock, just before the exec) and the times it reports."""
    t = time.time_ns()
    try:
        p = subprocess.run([binary] + FRAME_ARGS, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
    except subprocess.TimeoutExpired:
        return {'rc': None, 'launch_epoch_ms': t / 1e6, 'stderr': 'timed out'}
    out = {'rc': p.returncode, 'launch_epoch_ms': t / 1e6, 'stderr': p.stderr[-500:]}
    for line in p.stdout.splitlines():
        try:
            o = json.loads(line)
        except ValueError:
            continue
        if isinstance(o, dict) and o.get('bench') == DESK:
            out.update({k: o.get(k) for k in FRAME_FIELDS})
    return out


def frames(off, on):
    f = {'display': os.environ.get('G7_DISPLAY') or f"DISPLAY={os.environ.get('DISPLAY')}", 'packages': packages(),
         'warmup': FRAME_WARMUP, 'off': [], 'on': []}
    for _ in range(FRAME_WARMUP):
        first_frame(off), first_frame(on)
    for i in range(FRAMES):
        for b in (('off', 'on') if i % 2 == 0 else ('on', 'off')):
            f[b].append(first_frame(off if b == 'off' else on))
    return f


def packages():
    """The display stack's packages, where dpkg knows them."""
    try:
        p = subprocess.run(['dpkg-query', '-W', '-f', '${Package} ${Version}\\n', 'xvfb', 'mesa-vulkan-drivers', 'libvulkan1'],
                           capture_output=True, text=True)
        return p.stdout.split('\n')[:-1]
    except OSError:
        return []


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
        # Warm: one run first, not counted.
        survival(on, pdf, 1, fresh=False)
        e['helper_first'] = [survival(on, pdf, 1, fresh=False) for _ in range(FIRST_STARTS)]
        e['helper_respawn'] = survival(on, pdf, 1 + RESPAWNS, fresh=True)
        e['frame'] = frames(off, on) if os.environ.get('DISPLAY') else None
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
        return usage('cost needs --off=BIN and --on=BIN')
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
            'runs': RUNS, 'first_starts': FIRST_STARTS, 'respawns': RESPAWNS, 'frames': FRAMES, 'cold': COLD}


# ---- all -------------------------------------------------------------------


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


COMMANDS = {'pins': pins_main, 'package': package_main, 'package-check': package_check_main, 'cost': cost_main}


def main(argv):
    if argv and argv[0] in COMMANDS:
        return COMMANDS[argv[0]](argv[1:])
    return usage('a command: pins, package, package-check or cost')


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
