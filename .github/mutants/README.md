# Targeted mutants, strict

`.github/workflows/mutants.yml` mutates the functions or files a branch names, on the lines it changed, and tests each mutant against the branch's tests. It fails unless the run tested what it was asked to:

- **The selection isn't empty.** An empty list tests nothing, and nothing tested is never clean.
- **The selection holds nothing beyond the target:** no mutant that matches none of the functions or regexes, and none that an `exclude_re` matches. cargo-mutants 27.1.0 doesn't apply `--re` or `--exclude-re` to its field deletions (`delete field x from struct Y expression`: `visit_expr_struct` adds them without `allows_mutant`). A run naming one function that doesn't exist got all 30 of the package's field deletions. Its `-f` and `--in-diff` do apply to them. When a field deletion inside the target's files and diff is listed, name its function too, or narrow the files or the base.
- **Every shard's outcomes are present**, and they are exactly that shard's share.
- **Every mutant is accounted for:** caught, or unviable (it doesn't build), or claimed equivalent in the run's equivalent file, with its reason. A survivor or a timeout that isn't claimed fails the run.
- **Every claim and every expectation names exactly one site of this run's selection** (below). One that names none, or more than one, fails the run, and so do two that name the same site.
- **Every claim names a survivor of this run.** A claim for a mutant that was caught fails it.
- **Every mutant in the run's expect file was caught.** Unviable doesn't count, and neither does missing.

Each shard runs its own baseline first. A failing baseline fails the shard.

## Running it

Start it by hand on any branch, once this workflow is on main:

```sh
gh workflow run mutants.yml --ref feat/my-branch \
  -f package=synaps-desktop \
  -f files=crates/synaps-desktop/src/control/policy.rs \
  -f functions='admit
AppView::agent' \
  -f test_args='-E
test(/^control::/)' \
  -f expect=.github/mutants/runs/my-branch/expect.txt
```

Or call it from a workflow on the branch. Give a `name` when one workflow calls it more than once, so the artifacts don't collide:

```yaml
jobs:
  gates:
    uses: ./.github/workflows/mutants.yml
    with:
      name: gates
      files: crates/synaps-desktop/src/control.rs crates/synaps-desktop/src/control/policy.rs
      test_args: |
        -E
        test(/^control::/)
      equivalent: .github/mutants/runs/my-branch/equivalent.txt
```

| Input | What it is | Default |
|---|---|---|
| `package` | The package to mutate (`-p`) | `synaps-desktop` |
| `files` | Paths or globs, separated by spaces or new lines (`-f`) | none: every file of the package |
| `functions` | Function paths, one per line, matched literally and whole at both ends: `AppView::split_at` matches `crate::app::AppView::split_at`, not `split_at_x` | none |
| `re` | Regexes over the mutants' names as `--list` shows them, one per line (`--re`), in the portable subset (below) | none |
| `exclude_re` | Regexes to leave out, one per line (`--exclude-re`), in the portable subset | none |
| `base` | Only the lines changed since the merge base with `origin/<base>` (`--in-diff`). Empty: whole functions. No change at all fails the run | `main` |
| `test_args` | The test tool's own arguments (nextest's), one per line. One line is one argument | none: every test of the package |
| `expect` | The run's expect file: mutants that must be caught | none |
| `equivalent` | The run's equivalent file: survivors claimed equivalent | none: no claim |
| `max_shards` | At most this many shards, each on its own runner (one per mutant below that). The mutants are dealt round-robin, so no shard is empty | 16 |
| `name` | `workflow_call` only: this call's name, for its artifacts | `run` |

A mutant is selected when two things hold:
- it is in one of the files (any file, if none is named);
- it matches one of the functions or regexes (any, if none is named).

At least one file, function or regex must be named, because the run is targeted.

The inputs reach the shell only as environment variables, read by `select.sh`, never as workflow text. A regex arrives as typed. The bug that made run 50482446708 select nothing came from a regex kept in an unquoted variable: the shell passed its quote characters through literally. It can't recur here.

### The portable regex subset

cargo-mutants reads a regex with Rust's `regex`; the judge checks the list against the same regex with Python's `re`. So a regex must mean the same to both, and the judge's `list` fails on any that might not (`portable` in `judge.py`). Allowed:
- printable ASCII; literals, and `.`;
- `^` and `$`;
- groups `( )` and `(?: )`, and `|`;
- `*`, `+`, `?`, `{n}`, `{n,}` and `{n,m}`, each optionally lazy (`?`);
- classes `[...]` and `[^...]` of literals and ranges between two letters or two digits;
- a backslash, only before a metacharacter (`\.`, `\(`, `\$` and so on).

Everything else fails, including:
- `\b`, `\d`, `\w` and `\s`: Unicode classes in both engines, each defined its own way. Spell the ASCII class out: `[0-9]` for `\d`, and `(?:^|[^A-Za-z0-9_])NAME(?:$|[^A-Za-z0-9_])` for `\bNAME\b`. That is how `select.sh` makes a function's regex.
- `\<`, a word start in Rust and a literal `<` in Python;
- `\p{..}` and other escapes, flags such as `(?i)`, look-arounds, named groups and back-references;
- `[[:alpha:]]`, nested classes and set operations (`&&`, `--`, `~~`);
- `{,m}`, and a `{` that isn't a repetition: literal in Python, an error in Rust. Escape a literal one;
- possessive and doubled repetitions (`x*+`, `x**`).
## The run's files

Both files belong to the run, and each run names its own. Nothing here is global, and the judge reads no file it isn't given. Keep them with the branch they judge, for example under `.github/mutants/runs/<branch>/`, so the claims are reviewed with the change.

Write one mutant per line. A `#` starts a comment. Each entry names exactly one site of the run's selection:
- **with its line and column**, as `--list` shows it (`file:line:col: what`): that site, which must be in the selection;
- **without them** (`file: what`), as a shorthand: the one site of the selection with that name.

Two sites can share a name, such as one operator repeated in a function, or two field deletions in one expression. A shorthand that fits both is ambiguous, and fails the run, naming the sites to choose from. Name each site with its line and column instead. A claim then pardons its own site, and an expectation is met by its own site only.

A shard judges its claims against the whole selection (the list job's `list.txt`), so a shorthand that is unique within its share but not across the run still fails.

```
# expect.txt: these must be caught
crates/synaps-desktop/src/pane.rs: replace += with -= in crate::app::AppView::split_at
crates/synaps-client/src/transcript.rs:3199:25: delete field tool_id from struct ToolCall expression in Transcript::apply_stream
```

Every claim in the equivalent file ends with its reason after a `#`. A claim with no reason fails the run. The reviewer rules on each claim.

```
# equivalent.txt
crates/synaps-desktop/src/pane.rs: replace += with *= in crate::app::AppView::split_at  # why no test can tell it apart
```

`examples/app-control-d2b-1/` is a real run: its files, its outcomes and the history of its one claim.

## The files here

- `select.sh` builds the selection from the inputs as bash arrays, one argument per element. `select_test.sh` holds its own tests.
- `judge.py` is the judge, with `list`, `shard` and `all` modes. `judge_test.py` holds its own tests; the last two judge the example's real run.

The workflow's `list` job runs both sets of tests before anything else, and CI's `ci` job runs them on every push.
