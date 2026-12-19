"""The judge's own tests: every way a run can test less than it was asked
to goes red; only a run that tried its whole selection, with every
expected mutant caught and nothing surviving unclaimed, is clean. Each red
case must be red for its own reason, not for a crash. The last ones judge
a real run, app-control D2b-1's kill run 50484442378, from its example
(examples/app-control-d2b-1/).

usage: python3 .github/mutants/judge_test.py"""
import json, pathlib, shutil, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
JUDGE = HERE / 'judge.py'
D2B1 = HERE / 'examples' / 'app-control-d2b-1'
A = 'crates/x/src/a.rs:10:9: replace f with ()'
B = 'crates/x/src/a.rs:20:33: replace += with -= in g'
C = 'crates/x/src/a.rs:30:9: replace h -> bool with true'


def word(name):
    """`name` whole at both ends, as select.sh makes a function's regex."""
    return f'(?:^|[^A-Za-z0-9_]){name}(?:$|[^A-Za-z0-9_])'


def write(p, lines):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(''.join(l + '\n' for l in lines))


def out(d, caught=(), missed=(), timeout=(), unviable=(), outcomes=True, total=None):
    m = d / 'mutants.out'
    m.mkdir(parents=True, exist_ok=True)
    kinds = dict(caught=caught, missed=missed, timeout=timeout, unviable=unviable)
    for k, v in kinds.items():
        write(m / f'{k}.txt', v)
    if outcomes:
        n = sum(len(v) for v in kinds.values())
        (m / 'outcomes.json').write_text(json.dumps(dict(total_mutants=n if total is None else total, **{k: len(v) for k, v in kinds.items()})))
    return m


def judge(*args):
    r = subprocess.run([sys.executable, str(JUDGE), *map(str, args)], capture_output=True, text=True)
    return r.returncode, r.stdout


CASES = []


def case(want, why):
    def wrap(f):
        CASES.append((f.__name__, want, why, f))
        return f
    return wrap


@case(1, 'no mutants selected')
def list_empty(t):
    write(t / 'list.txt', [])
    return judge('list', t / 'list.txt')


@case(1, 'no mutants selected')
def list_missing(t):
    write(t / 'list.txt', [])
    (t / 'list.txt').unlink()
    return judge('list', t / 'list.txt')


@case(1, 'expected, not selected')
def list_without_an_expected_one(t):
    write(t / 'list.txt', [A, C])
    write(t / 'expect.txt', ['crates/x/src/a.rs: replace += with -= in g'])
    return judge('list', t / 'list.txt', '--expect', t / 'expect.txt')


@case(1, 'names no mutant')
def an_empty_expect_file(t):
    write(t / 'list.txt', [A])
    write(t / 'expect.txt', ['# nothing'])
    return judge('list', t / 'list.txt', '--expect', t / 'expect.txt')


@case(0, '2 mutants selected')
def list_good(t):
    write(t / 'list.txt', [A, B])
    write(t / 'expect.txt', ['crates/x/src/a.rs: replace += with -= in g'])
    return judge('list', t / 'list.txt', '--expect', t / 'expect.txt')


# cargo-mutants 27.1.0 applies neither --re nor --exclude-re to its field
# deletions: a run naming one function got every field deletion of its
# package (the proof run on desk #224, 30 from four other files).
FIELD = 'crates/x/src/b.rs:5:13: delete field next from struct T expression in T::load'


@case(1, 'selected beyond the target')
def list_a_field_deletion_beyond_the_target(t):
    write(t / 'list.txt', [B, FIELD])
    return judge('list', t / 'list.txt', '--re', word('g'))


@case(1, 'selected though excluded')
def list_an_excluded_field_deletion(t):
    write(t / 'list.txt', [A, FIELD])
    return judge('list', t / 'list.txt', '--exclude-re', r'T::load')


@case(0, '3 mutants selected')
def list_every_one_in_the_target(t):
    write(t / 'list.txt', [A, B, C])
    return judge('list', t / 'list.txt', '--re', word('f'), '--re', word('g'), '--re', word('h'), '--exclude-re', r'T::load')


@case(1, 'no outcomes.json')
def shard_without_outcomes(t):
    write(t / 'share.txt', [A])
    out(t, outcomes=False)
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'no outcomes.json')
def shard_no_artifact_at_all(t):
    write(t / 'share.txt', [A])
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'was given no mutants')
def shard_given_nothing(t):
    write(t / 'share.txt', [])
    out(t)
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'zero mutants tested')
def shard_zero_tested(t):
    write(t / 'share.txt', [A])
    out(t, total=0)
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'in its share, no outcome')
def shard_short_of_its_share(t):
    write(t / 'share.txt', [A, B])
    out(t, caught=[A])
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'total_mutants 3, its share 2')
def shard_total_not_its_share(t):
    write(t / 'share.txt', [A, B])
    out(t, caught=[A, B], total=3)
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'SURVIVED')
def shard_a_survivor(t):
    write(t / 'share.txt', [A, B])
    out(t, caught=[A], missed=[B])
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(1, 'TIMEOUT')
def shard_a_timeout(t):
    write(t / 'share.txt', [A, B])
    out(t, caught=[A], timeout=[B])
    return judge('shard', t / 'mutants.out', t / 'share.txt')


@case(0, 'clean')
def shard_good(t):
    write(t / 'share.txt', [A, B, C])
    out(t, caught=[A, B], unviable=[C])
    return judge('shard', t / 'mutants.out', t / 'share.txt')


def two_shards(t, second_caught=(B,), second_unviable=()):
    write(t / 'list.txt', [A, B, C])
    write(t / 'expect.txt', ['crates/x/src/a.rs: replace += with -= in g'])
    write(t / 's0' / 'share.txt', [A])
    out(t / 's0', caught=[A])
    write(t / 's1' / 'share.txt', [B, C])
    out(t / 's1', caught=[*second_caught, C], unviable=second_unviable)


@case(1, 'selected, never tried')
def all_a_shard_missing(t):
    two_shards(t)
    return judge('all', t / 'list.txt', t / 's0', '--expect', t / 'expect.txt')


@case(1, 'no shard artifacts')
def all_no_shards(t):
    two_shards(t)
    return judge('all', t / 'list.txt', '--expect', t / 'expect.txt')


@case(1, 'expected caught, was not')
def all_expected_unviable_not_caught(t):
    two_shards(t, second_caught=(), second_unviable=(B,))
    return judge('all', t / 'list.txt', t / 's0', t / 's1', '--expect', t / 'expect.txt')


@case(1, 'was given no mutants')
def all_an_empty_shard(t):
    two_shards(t)
    write(t / 's2' / 'share.txt', [])
    return judge('all', t / 'list.txt', t / 's0', t / 's1', t / 's2', '--expect', t / 'expect.txt')


@case(0, '1/1 expected caught')
def all_good(t):
    two_shards(t)
    return judge('all', t / 'list.txt', t / 's0', t / 's1', '--expect', t / 'expect.txt')


# The run's own equivalent file: named per run, read only when named.


@case(0, 'EQUIVALENT')
def shard_a_survivor_claimed(t):
    write(t / 'share.txt', [A, B])
    out(t, caught=[A], missed=[B])
    write(t / 'eq.txt', ['crates/x/src/a.rs: replace += with -= in g  # g is only ever 0 here'])
    return judge('shard', t / 'mutants.out', t / 'share.txt', '--list', t / 'share.txt', '--equivalent', t / 'eq.txt')


@case(1, 'claimed equivalent without a reason')
def a_claim_without_its_reason(t):
    write(t / 'share.txt', [A, B])
    out(t, caught=[A], missed=[B])
    write(t / 'eq.txt', ['crates/x/src/a.rs: replace += with -= in g  #   '])
    return judge('shard', t / 'mutants.out', t / 'share.txt', '--list', t / 'share.txt', '--equivalent', t / 'eq.txt')


@case(1, 'the equivalent file named does not exist')
def an_equivalent_file_missing(t):
    write(t / 'share.txt', [A])
    out(t, caught=[A])
    return judge('shard', t / 'mutants.out', t / 'share.txt', '--list', t / 'share.txt', '--equivalent', t / 'eq.txt')


@case(1, 'the expect file named does not exist')
def an_expect_file_missing(t):
    write(t / 'list.txt', [A])
    return judge('list', t / 'list.txt', '--expect', t / 'expect.txt')


@case(1, 'claimed equivalent, not a survivor in this run')
def all_a_claim_for_a_caught_one(t):
    two_shards(t)
    write(t / 'eq.txt', ['crates/x/src/a.rs: replace h -> bool with true  # stale: a test catches it now'])
    return judge('all', t / 'list.txt', t / 's0', t / 's1', '--expect', t / 'expect.txt', '--equivalent', t / 'eq.txt')


# Shady #224 B1: a claim or an expectation names one site. Two mutants
# whose names differ only by line and column (repeated operators in one
# function; the proof run's field deletions at transcript.rs:3199:25 and
# :3223:45) are two sites: a name without its location that fits both is
# ambiguous, never both.
S1 = 'crates/x/src/a.rs:40:21: replace += with -= in k'
S2 = 'crates/x/src/a.rs:44:21: replace += with -= in k'
BARE = 'crates/x/src/a.rs: replace += with -= in k'


def two_sites(t, first='missed', second='missed'):
    write(t / 'list.txt', [S1, S2])
    write(t / 's0' / 'share.txt', [S1])
    out(t / 's0', **{first: [S1]})
    write(t / 's1' / 'share.txt', [S2])
    out(t / 's1', **{second: [S2]})
    return [t / 's0', t / 's1']


@case(1, 'ambiguous: 2 sites')
def all_one_claim_for_two_sites(t):
    dirs = two_sites(t)
    write(t / 'eq.txt', [BARE + '  # the reason for one of them'])
    return judge('all', t / 'list.txt', *dirs, '--equivalent', t / 'eq.txt')


# The pair Shady found in proof run 50491778017's mutants-stray-list.
T1 = 'crates/synaps-client/src/transcript.rs:3199:25: delete field tool_id from struct ToolCall expression in Transcript::apply_stream'
T2 = 'crates/synaps-client/src/transcript.rs:3223:45: delete field tool_id from struct ToolCall expression in Transcript::apply_stream'


@case(1, 'ambiguous: 2 sites (3199:25, 3223:45)')
def all_the_proof_runs_two_field_deletions_one_claim(t):
    write(t / 'list.txt', [T1, T2])
    write(t / 's0' / 'share.txt', [T1, T2])
    out(t / 's0', missed=[T1, T2])
    write(t / 'eq.txt', [norm_name(T1) + '  # reviewed for 3199:25 only'])
    return judge('all', t / 'list.txt', t / 's0', '--equivalent', t / 'eq.txt')


def norm_name(n):
    """`n` without its line and column, as a shorthand entry writes it."""
    path, _, rest = n.partition(':')
    return path + ': ' + rest.split(': ', 1)[1]


@case(1, 'SURVIVED crates/x/src/a.rs:44:21')
def all_a_sited_claim_pardons_its_site_alone(t):
    dirs = two_sites(t)
    write(t / 'eq.txt', [S1 + '  # the reason for 40:21'])
    return judge('all', t / 'list.txt', *dirs, '--equivalent', t / 'eq.txt')


@case(0, '2 claimed equivalent')
def all_each_site_claimed_by_its_own(t):
    dirs = two_sites(t)
    write(t / 'eq.txt', [S1 + '  # the reason for 40:21', S2 + '  # the reason for 44:21'])
    return judge('all', t / 'list.txt', *dirs, '--equivalent', t / 'eq.txt')


@case(1, 'ambiguous: 2 sites')
def all_an_expectation_for_a_caught_site_and_an_unviable_namesake(t):
    dirs = two_sites(t, first='caught', second='unviable')
    write(t / 'expect.txt', [BARE])
    return judge('all', t / 'list.txt', *dirs, '--expect', t / 'expect.txt')


@case(1, 'expected caught, was not: crates/x/src/a.rs:44:21')
def all_an_expectation_by_site_on_the_unviable_one(t):
    dirs = two_sites(t, first='caught', second='unviable')
    write(t / 'expect.txt', [S2])
    return judge('all', t / 'list.txt', *dirs, '--expect', t / 'expect.txt')


@case(1, 'expected, not selected')
def list_a_sited_expectation_at_another_line(t):
    write(t / 'list.txt', [S1])
    write(t / 'expect.txt', ['crates/x/src/a.rs:41:21: replace += with -= in k'])
    return judge('list', t / 'list.txt', '--expect', t / 'expect.txt')


@case(1, 'more than once')
def all_one_site_claimed_twice(t):
    write(t / 'list.txt', [S1, A])
    write(t / 's0' / 'share.txt', [S1, A])
    out(t / 's0', caught=[A], missed=[S1])
    write(t / 'eq.txt', [S1 + '  # by its site', BARE + '  # by its name, unique here'])
    return judge('all', t / 'list.txt', t / 's0', '--equivalent', t / 'eq.txt')


@case(1, 'ambiguous: 2 sites')
def shard_a_claim_resolves_against_the_whole_selection(t):
    write(t / 'list.txt', [S1, S2])
    write(t / 'share.txt', [S1])
    out(t, missed=[S1])
    write(t / 'eq.txt', [BARE + '  # unique in this share, not in the run'])
    return judge('shard', t / 'mutants.out', t / 'share.txt', '--list', t / 'list.txt', '--equivalent', t / 'eq.txt')


@case(2, 'usage')
def shard_a_claim_without_the_selection(t):
    write(t / 'share.txt', [S1])
    out(t, missed=[S1])
    write(t / 'eq.txt', [S1 + '  # a reason'])
    return judge('shard', t / 'mutants.out', t / 'share.txt', '--equivalent', t / 'eq.txt')


# Shady #224 P2: the judge checks the target with Python's `re`, cargo-
# mutants with Rust's `regex`. Only their common subset is accepted, and
# anything else fails the list before it could be read two ways.
NOT_PORTABLE = [r'\bf\b', r'\d+', r'\w', r'\s', r'\<f', r'\p{L}+', '[[:alpha:]]', '(?i)foo', 'a{,3}', 'x*+', r'\Afoo', '(?=f)', '[a&&b]', r'(f)\1', '[a--b]', 'f{2', r'(?P<n>f)']
PORTABLE = [word('AppView::split_at'), r'AppView::(split_at|split_into)(?:$|[^A-Za-z0-9_])', r'replace [a-z_]+ with \(\)', r'(?:f|g)$', 'x{2,3}|f', r'^crates/[^:]+\.rs:[0-9]+:', 'a+?b*?c??d{1,2}?', '[^ ]+ -> Option<PaneId>', r'\$\.\*\+\?\{\}\[\]\|\^\\']


def regex_case(i, pat, ok):
    def f(t):
        write(t / 'list.txt', [A])
        return judge('list', t / 'list.txt', '--re', pat, '--re', 'replace f with')
    f.__name__ = f'list_regex_{"portable" if ok else "not_portable"}_{i}'
    case(0 if ok else 1, '1 mutants selected' if ok else 'outside the portable regex subset')(f)


for i, pat in enumerate(NOT_PORTABLE):
    regex_case(i, pat, False)
for i, pat in enumerate(PORTABLE):
    regex_case(i, pat, True)


# A function's regex as select.sh makes it is portable, metacharacters
# and all (select_test.sh checks select.sh makes exactly this).
@case(0, '1 mutants selected')
def list_a_functions_regex_is_portable(t):
    write(t / 'list.txt', ['crates/x/src/a.rs:1:1: replace weird.(x)[y]*+?{}|^$ with ()'])
    return judge('list', t / 'list.txt', '--re', word(r'weird\.\(x\)\[y\]\*\+\?\{\}\|\^\$'))


@case(1, 'outside the portable regex subset')
def list_an_exclusion_not_portable(t):
    write(t / 'list.txt', [A])
    return judge('list', t / 'list.txt', '--exclude-re', r'\p{Lu}')


def d2b1(t):
    """Run 50484442378's ten mutants, one shard each, with their outcomes."""
    shutil.copy(D2B1 / 'list.txt', t / 'list.txt')
    for k, line in enumerate(names(D2B1 / 'outcomes.tsv')):
        kind, name = line.split('\t')
        write(t / f's{k}' / 'share.txt', [name])
        out(t / f's{k}', **{kind: [name]})
    return [t / f's{k}' for k in range(len(names(D2B1 / 'list.txt')))]


@case(1, 'SURVIVED crates/synaps-desktop/src/pane.rs:1283:33: replace += with *=')
def d2b1_before_the_claim(t):
    dirs = d2b1(t)
    return judge('all', t / 'list.txt', *dirs, '--expect', D2B1 / 'expect.txt')


@case(0, '10 selected, 10 tried in 10 shards, 5/5 expected caught, 1 claimed equivalent')
def d2b1_with_the_claim(t):
    dirs = d2b1(t)
    return judge('all', t / 'list.txt', *dirs, '--expect', D2B1 / 'expect.txt', '--equivalent', D2B1 / 'equivalent.txt')


def names(p):
    return [l for l in pathlib.Path(p).read_text().splitlines() if l.strip() and not l.startswith('#')]


def main():
    failed = 0
    for name, want, why, f in CASES:
        with tempfile.TemporaryDirectory() as d:
            code, text = f(pathlib.Path(d))
        # Red for its reason, not for a crash (a traceback exits 1 too).
        ok = code == want and why in text and 'Traceback' not in text
        failed += not ok
        print(f'{"ok  " if ok else "FAIL"} {name}: exit {code}, want {want} ({why})')
        if not ok:
            print(text)
    print(f'{len(CASES) - failed}/{len(CASES)} judge cases')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
