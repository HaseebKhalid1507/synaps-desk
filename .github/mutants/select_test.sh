#!/usr/bin/env bash
# select.sh's own tests: each input reaches cargo-mutants as whole
# arguments, one per element, and a run that names nothing to target is
# refused. usage: bash .github/mutants/select_test.sh
set -u
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
failed=0 n=0

# check NAME WANT_STATUS EXPECTED_SELECT EXPECTED_TESTS [VAR=value ...]
# Runs select.sh in a clean shell with the given environment and compares
# SELECT and TESTS, one element per line, with what is expected.
check() {
  local name=$1 want=$2 sel=$3 tests=$4; shift 4
  local got status
  got="$(cd /tmp && env -i PATH="$PATH" "$@" bash -c '
    set -e
    . "$0"
    printf "S %s\n" "${SELECT[@]}"
    if [ ${#TESTS[@]} -gt 0 ]; then printf "T %s\n" "${TESTS[@]}"; fi
    # The judge gets exactly the regexes of the selection, in order.
    mutants_re=()
    for ((i = 0; i < ${#SELECT[@]}; i++)); do
      case ${SELECT[i]} in --re | --exclude-re) mutants_re+=("${SELECT[i]}" "${SELECT[i + 1]}") ;; esac
    done
    if [ "${#JUDGE[@]}" != "${#mutants_re[@]}" ] || [ "${JUDGE[*]-}" != "${mutants_re[*]-}" ]; then
      echo "JUDGE differs: <${JUDGE[*]-}>"
    fi
    case $- in *f*) echo "globbing left off" ;; esac
  ' "$here/select.sh" 2>&1)"
  status=$?
  local want_out
  want_out="$(printf '%s' "$sel" | sed 's/^/S /')"
  [ -z "$tests" ] || want_out="$want_out"$'\n'"$(printf '%s' "$tests" | sed 's/^/T /')"
  n=$((n + 1))
  if [ "$status" != "$want" ] || { [ "$want" = 0 ] && [ "$got" != "$want_out" ]; }; then
    failed=$((failed + 1))
    printf 'FAIL %s: exit %s, want %s\n--- got\n%s\n--- want\n%s\n' "$name" "$status" "$want" "$got" "$want_out"
  else
    printf 'ok   %s\n' "$name"
  fi
}

check files_and_a_function 0 "-p
synaps-desktop
-f
crates/synaps-desktop/src/app.rs
-f
crates/synaps-desktop/src/pane.rs
--re
(?:^|[^A-Za-z0-9_])AppView::split_at(?:\$|[^A-Za-z0-9_])" "" \
  MUTANTS_PACKAGE=synaps-desktop \
  MUTANTS_FILES="crates/synaps-desktop/src/app.rs
  crates/synaps-desktop/src/pane.rs" \
  MUTANTS_FUNCTIONS="  AppView::split_at  "

# A regex with quotes, spaces, a pipe and a backslash arrives as typed:
# the bug of run 50482446708 (quotes taken literally) can't recur.
check a_regex_whole 0 "-p
p
--re
AppView::(split_at|split_into)\\b
--re
replace '.*' with \"x\" in y" "" \
  MUTANTS_PACKAGE=p \
  MUTANTS_RE="AppView::(split_at|split_into)\\b
replace '.*' with \"x\" in y"

check a_function_is_literal 0 "-p
p
--re
(?:^|[^A-Za-z0-9_])weird\\.\\(x\\)\\[y\\]\\*\\+\\?\\{\\}\\|\\^\\\$(?:\$|[^A-Za-z0-9_])" "" \
  MUTANTS_PACKAGE=p \
  MUTANTS_FUNCTIONS='weird.(x)[y]*+?{}|^$'

# A glob is cargo-mutants' to expand, never the shell's (/tmp/* would
# expand to something here).
check a_glob_unexpanded 0 "-p
p
-f
/tmp/*" "" \
  MUTANTS_PACKAGE=p MUTANTS_FILES='/tmp/*'

check the_diff_excludes_and_tests 0 "-p
p
-f
a.rs
--exclude-re
tests?::
--in-diff
/tmp/m.diff" "--
-E
test(/^control::/) | test(bar_tests)" \
  MUTANTS_PACKAGE=p MUTANTS_FILES=a.rs MUTANTS_EXCLUDE_RE='tests?::' \
  MUTANTS_DIFF=/tmp/m.diff MUTANTS_TEST_ARGS='-E
test(/^control::/) | test(bar_tests)'

# Untargeted: an exclusion, a diff or test arguments alone select the
# whole package, which is not a targeted run.
check nothing_targeted 1 "" "" \
  MUTANTS_PACKAGE=p MUTANTS_EXCLUDE_RE=x MUTANTS_DIFF=/tmp/m.diff MUTANTS_TEST_ARGS=y
check only_blank_lines 1 "" "" \
  MUTANTS_PACKAGE=p MUTANTS_FILES='   ' MUTANTS_FUNCTIONS='

' MUTANTS_RE='  '
check no_package 1 "" "" MUTANTS_FILES=a.rs

printf '%s/%s select cases\n' $((n - failed)) "$n"
[ "$failed" = 0 ]
