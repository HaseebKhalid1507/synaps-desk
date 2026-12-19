# The selection, sourced by every step of .github/workflows/mutants.yml that
# runs cargo-mutants. It reads the run's inputs from the environment, never
# from the workflow's text, so nothing in them is ever shell code:
#   MUTANTS_PACKAGE     the package (`-p`)
#   MUTANTS_FILES       paths or globs, separated by spaces or new lines (`-f`)
#   MUTANTS_FUNCTIONS   function paths, one per line, matched literally and
#                       whole at both ends (`AppView::split_at` matches
#                       `crate::app::AppView::split_at`, not `split_at_x`
#                       or `MyAppView::split_at`)
#   MUTANTS_RE          regexes, one per line (`--re`), in the subset Rust's
#                       `regex` and Python's `re` read alike (judge.py's
#                       `portable`: no \b \d \w \s, flags or look-arounds)
#   MUTANTS_EXCLUDE_RE  regexes, one per line (`--exclude-re`), likewise
#   MUTANTS_DIFF        a diff file: only the lines it touches (`--in-diff`)
#   MUTANTS_TEST_ARGS   the test tool's own arguments, one per line (after `--`)
# A mutant is selected when it is in one of the files (any file, if none is
# named) and matches one of the functions or regexes (any, if none is
# named). At least one file, function or regex must be named: the run is
# targeted.
#
# It sets three bash arrays: SELECT, the selection's arguments; TESTS, `--`
# and the test arguments (empty when there are none); and JUDGE, the same
# regexes for the judge's list (`--re R`, `--exclude-re R`), which checks
# that nothing beyond them was selected: cargo-mutants 27.1.0 applies
# neither to its field deletions. Each holds one
# argument per element, so a regex reaches cargo-mutants whole: no quote
# characters inside an argument, no word splitting, no eval. A run whose
# regex sat in an unquoted variable took its quotes literally and selected
# nothing (desk #217, run 50482446708).

# Each line of $1 that isn't blank, trimmed.
mutants_lines() {
  local l
  while IFS= read -r l || [ -n "$l" ]; do
    l="${l#"${l%%[![:space:]]*}"}"
    l="${l%"${l##*[![:space:]]}"}"
    [ -n "$l" ] && printf '%s\n' "$l"
  done <<< "$1"
}

: "${MUTANTS_PACKAGE:?the package to mutate (MUTANTS_PACKAGE)}"
SELECT=(-p "$MUTANTS_PACKAGE")
TESTS=()
JUDGE=()
mutants_targeted=0

# Files: split on white space, never globbed here (cargo-mutants reads the
# globs itself).
mutants_noglob=0
case $- in *f*) mutants_noglob=1 ;; esac
set -f
for mutants_f in ${MUTANTS_FILES:-}; do
  SELECT+=(-f "$mutants_f")
  mutants_targeted=1
done
[ "$mutants_noglob" = 1 ] || set +f

while IFS= read -r mutants_f; do
  # Literal: every regex metacharacter escaped; whole at both ends, by an
  # ASCII class spelled out, not `\b`: Rust's and Python's Unicode word
  # classes differ, and judge.py reads the regex with Python's
  # (`portable`). A function's name is ASCII, as every one here is.
  mutants_f="$(printf '%s' "$mutants_f" | sed -e 's/[][\\.*^$()+?{}|]/\\&/g')"
  mutants_f="(?:^|[^A-Za-z0-9_])${mutants_f}(?:\$|[^A-Za-z0-9_])"
  SELECT+=(--re "$mutants_f")
  JUDGE+=(--re "$mutants_f")
  mutants_targeted=1
done < <(mutants_lines "${MUTANTS_FUNCTIONS:-}")

while IFS= read -r mutants_f; do
  SELECT+=(--re "$mutants_f")
  JUDGE+=(--re "$mutants_f")
  mutants_targeted=1
done < <(mutants_lines "${MUTANTS_RE:-}")

while IFS= read -r mutants_f; do
  SELECT+=(--exclude-re "$mutants_f")
  JUDGE+=(--exclude-re "$mutants_f")
done < <(mutants_lines "${MUTANTS_EXCLUDE_RE:-}")

if [ -n "${MUTANTS_DIFF:-}" ]; then
  SELECT+=(--in-diff "$MUTANTS_DIFF")
fi

while IFS= read -r mutants_f; do
  [ ${#TESTS[@]} -gt 0 ] || TESTS=(--)
  TESTS+=("$mutants_f")
done < <(mutants_lines "${MUTANTS_TEST_ARGS:-}")

unset mutants_f mutants_noglob
if [ "$mutants_targeted" != 1 ]; then
  echo "mutants: name at least one file, function or regex (a strict run is targeted)" >&2
  unset mutants_targeted
  return 1 2> /dev/null || exit 1
fi
unset mutants_targeted
