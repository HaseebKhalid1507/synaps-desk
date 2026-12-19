# Example: app-control D2b-1's kill run, and its one claim

This is a real run: desk #217's targeted kill run, [50484442378](https://github.com/HaseebKhalid1507/synaps-desk/actions/runs/50484442378), on head `f60bbbe0`. It ran on a throwaway branch with this judge's first version, before `mutants.yml` existed. The files here are what it was judged with, and `judge_test.py`'s last two cases judge it again from them.

- `list.txt`: the run's selection, its `--list`.
- `outcomes.tsv`: each mutant's outcome, from the run's shard artifacts.
- `expect.txt` and `equivalent.txt`: the run's files, as commit `574742d9` left them after the run.

## The run, with today's inputs

```yaml
uses: ./.github/workflows/mutants.yml
with:
  files: crates/synaps-desktop/src/app.rs crates/synaps-desktop/src/pane.rs
  functions: |
    AppView::split_at
    AppView::split_into
    AppView::detach_held
    AppView::release_live
  base: main          # then b9288fdd: D2b-1's changed lines
  expect: .github/mutants/examples/app-control-d2b-1/expect.txt
  equivalent: .github/mutants/examples/app-control-d2b-1/equivalent.txt
```

It had no `test_args`, so every desktop test ran.

## What happened

1. **Run 50475536525,** the broad run on `2205388b`, left six survivors on the human paths D2b-1 rerouted. New tests were written for each, and the six became the expect file.
2. **Run 50482446708 tested nothing, and the old judge called it clean.** Its `--re '…'` sat in an unquoted shell variable, so the quotes reached cargo-mutants as literal characters and the regex matched no mutant. The judge read the missing `outcomes.json` as "no mutants in this shard". Shady's round 2 on #217 caught it. Both halves are fixed: `select.sh` builds arrays, and the judge fails on an empty selection, a shard with no outcomes, or a share not tested.
3. **Run 50484105760 was the red proof.** A filter that selects nothing failed at the list, with `no mutants selected`.
4. **Run 50484104147** selected 10 mutants and was refused at the list. `CARGO_TERM_COLOR=always` had put colour codes into `--list`'s names, so none of them matched the expect file. Every list now uses `--colors never`.
5. **Run 50484442378** tested all 10, one per shard, each shard with its own baseline:

   | Function | Mutant | Outcome |
   |---|---|---|
   | `detach_held` | → `()` | caught (expected) |
   | `split_at` | → `None` | caught |
   | `split_at` | → `Some(Default::default())` | unviable |
   | `split_at` | `+=` → `-=` | caught (expected) |
   | `split_at` | `+=` → `*=` | **missed** (expected) |
   | `split_into` | → `Ok(Default::default())` | unviable |
   | `split_into` | guard → `true` | caught (expected) |
   | `split_into` | guard → `false` | caught (expected) |
   | `split_into` | `\|\|` → `&&` | caught (expected) |
   | `release_live` | → `()` | caught |

   Its verdict was **red**: `10 selected, 10 tried in 10 shards, 5/6 expected caught`, then `FAIL SURVIVED … pane.rs:1283:33: replace += with *= in crate::app::AppView::split_at`.
6. **The claim, `574742d9`.** `rail_gen *= 1` leaves the counter as it was, so the mutant amounts to deleting that bump. `split_at`'s `focus_pane(new)` has already bumped it (`mark_pane`): `new` is a free id that `split_into` just pushed. No reader runs between the two bumps, and every reader compares for equality with the last generation it saw, so one bump or two draws the same rail. `-=` isn't equivalent: the two bumps cancel and the rail sees the generation it drew, and `-=` was caught. The commit moved `*=` from `expect.txt` to `equivalent.txt`, with that reason. It was a claim, not a kill. The judge run on the run's own artifacts then gave `clean`.
7. **The ruling.** Shady accepted the claim (#217, MERGE 9/10) and kept the explicit bump, so `split_at` doesn't depend on `focus_pane` for its new tab's redraw.

The throwaway branches `mutants/app-control-d2b*` are gone. The runs keep their logs and artifacts.
