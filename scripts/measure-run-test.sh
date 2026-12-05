#!/bin/bash
# The measuring runner's own tests (scripts/measure-run.py), with fake test binaries: no build.
# A principal test that fails, times out after printing rows, or isn't there fails the run; so
# does a cold process that fails before others pass, and a watcher that says nothing. Raw logs
# are kept, and a row on libtest's own line (`test ID ... ROW|`) is kept. Run by CI's `ci` job.
set -u
here=$(cd "$(dirname "$0")" && pwd)
t=${KEEP_T:-$(mktemp -d)}
[ -n "${KEEP_T:-}" ] || trap 'rm -rf "$t"' EXIT
bad=0

cat > "$t/fake" <<'FAKE'
#!/bin/bash
# A libtest binary's output for tests m::good, m::bad, m::slow, m::zero, m::cold, m::crash, m::nap.
if [ "$1" = --list ]; then
  printf 'm::good: test\nm::bad: test\nm::slow: test\nm::zero: test\nm::cold: test\nm::crash: test\nm::nap: test\n'
  exit 0
fi
ok() { printf 'ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.01s\n\n'; }
case "$1" in
  m::good) printf '\nrunning 1 test\ntest m::good ... ROW|good|first\nROW|good|second\n'; ok ;;
  m::bad)
    printf '\nrunning 1 test\ntest m::bad ... ROW|bad|first\n'
    printf "thread 'm::bad' panicked at src/m.rs:1:1:\nno\nFAILED\n\nfailures:\n    m::bad\n\n"
    printf 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.01s\n\n'
    exit 101 ;;
  m::slow) printf '\nrunning 1 test\ntest m::slow ... ROW|slow|first\n'; sleep 30; ok ;;
  m::nap) sleep 0.4; printf '\nrunning 1 test\ntest m::nap ... ROW|nap|first\n'; ok ;;
  m::crash) printf '\nrunning 1 test\ntest m::crash ... ROW|crash|first\n'; ok; kill -ABRT $$ ;;
  m::zero) printf '\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s\n\n' ;;
  m::cold)
    n=$(cat "$FAKE_COUNT" 2>/dev/null || echo 0); echo $((n + 1)) > "$FAKE_COUNT"
    if [ "$n" = 0 ]; then printf '\nrunning 1 test\ntest m::cold ... FAILED\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.01s\n\n'; exit 101; fi
    printf '\nrunning 1 test\ntest m::cold ... ROW|cold|%s\n' "$n"; ok ;;
  *) printf '\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s\n\n' ;;
esac
FAKE
cat > "$t/watch-ok" <<'W'
#!/bin/bash
while [ ! -e "$MEASURE_STOP" ]; do echo sample; sleep 0.1; done
echo "WATCH-END quiet"
W
cat > "$t/watch-none" <<'W'
#!/bin/bash
exit 0
W
# What the runner says is running (MEASURE_ACTIVE), as a watcher sees it.
cat > "$t/watch-active" <<'W'
#!/bin/bash
while [ ! -e "$MEASURE_STOP" ]; do cat "$MEASURE_ACTIVE" 2>/dev/null; echo; sleep 0.02; done
echo "at the end: $(cat "$MEASURE_ACTIVE")"
echo "WATCH-END active"
W
chmod +x "$t/fake" "$t/watch-ok" "$t/watch-none" "$t/watch-active"

k=0
# run <want: ok|fail> <what> <runner args...>: the runner's exit status as wanted.
run() {
  local want=$1 what=$2; shift 2
  k=$((k + 1)); out="$t/run$k"
  FAKE_COUNT="$t/count$k" python3 "$here/measure-run.py" --bin "$t/fake" --out "$out" "$@" > "$t/say$k" 2>&1
  local rc=$?
  if { [ "$want" = ok ] && [ $rc = 0 ]; } || { [ "$want" = fail ] && [ $rc = 1 ]; }; then
    echo "ok: $what (exit $rc)"
  else
    echo "FAIL: $what: exit $rc, wanted $want"; sed 's/^/    /' "$t/say$k"; bad=1
  fi
}
# has <file> <pattern> <what>
has() {
  if grep -q -- "$2" "$1" 2>/dev/null; then echo "ok: $3"; else echo "FAIL: $3: no '$2' in $1"; bad=1; fi
}
# fits <run.json> <what>: the record scripts/pages-gate-summary.py reads
# it as (its schema, RUN), nothing missing, unknown or malformed.
fits() {
  local why
  why=$(python3 - "$1" <<'PY'
import importlib.util, os, sys
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("summary", os.path.join(os.environ["HERE"], "pages-gate-summary.py"))
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)
try:
    print("; ".join(summary.shape(summary.read_json(sys.argv[1]), summary.RUN)))
except summary.Bad as e:
    print(e)
PY
)
  if [ -z "$why" ]; then echo "ok: $2"; else echo "FAIL: $2: $why"; bad=1; fi
}

run ok "a whole run passes" --test m::good --cold m::good --cold-n 2 --watch "w=$t/watch-ok" --rows ROW
has "$out/rows.txt" '^good|ROW|good|first$' "the row on libtest's own line is kept"
has "$out/rows.txt" '^cold2|ROW|good|second$' "every process's rows, each after its name"
has "$out/run.json" '"ok": true' "run.json says ok"
has "$out/run.json" '"sha256": "' "the binary named by its hash"
has "$out/watch-w.log" 'WATCH-END' "the watcher's output kept"
HERE="$here" fits "$out/run.json" "its run.json is the record the summary reads (pages-gate-summary.py's RUN)"

run ok "the runner says which process runs, and when none does" --test m::nap --cold m::nap --cold-n 2 --watch "a=$t/watch-active" --rows ROW
has "$out/watch-a.log" '"name": "nap", "pid": [0-9]' "the principal test named with its pid while it runs"
has "$out/watch-a.log" '"name": "cold2", "pid": [0-9]' "each cold process too"
has "$out/watch-a.log" '^at the end: {"name": null, "pid": null}$' "and none when they're done"
has "$out/run.json" '"pid": [0-9]' "run.json names each process's pid"

run fail "a failing principal test fails the run, though the cold processes after it pass" --test m::bad --cold m::good --cold-n 2 --rows ROW
has "$out/01-bad.log" "panicked" "its raw log kept"
has "$out/rows.txt" '^bad|ROW|bad|first$' "its rows kept, and the run still failed"

s0=$(date +%s)
run fail "a principal test timed out after printing rows fails the run" --test m::slow --timeout 1 --rows ROW
if [ $(( $(date +%s) - s0 )) -lt 15 ]; then echo "ok: it was killed at its timeout"; else echo "FAIL: the timed-out test ran on"; bad=1; fi
has "$out/01-slow.log" 'ROW|slow|first' "its partial output kept"
has "$out/run.json" '"timed_out": true' "run.json says it timed out"

run fail "a test killed by a signal after its result fails the run" --test m::crash
has "$out/run.json" "killed by signal 6" "and says so"
HERE="$here" fits "$out/run.json" "a failed run's run.json is the same record"

run fail "a test the binary doesn't have fails the run" --test m::typo
has "$out/run.json" "m::typo is not in the binary" "and says so"
run fail "a test that runs zero tests fails the run" --test m::zero
has "$out/run.json" "libtest ran 0 tests, not 1" "and says so"

run fail "a cold process failing before later ones pass fails the run" --test m::good --cold m::cold --cold-n 3 --rows ROW
has "$out/run.json" "cold1 (m::cold): exit status 101" "and names it"

run fail "a watcher that says nothing fails the run" --test m::good --watch "w=$t/watch-none"
has "$out/run.json" "watcher w: no WATCH-END line" "and says so"

# Shady S3e-P2-4: two binaries of one name, the runner in one's directory, --cwd the other's,
# --bin relative. What is hashed is what runs: the one --cwd names, by its realpath.
mkdir -p "$t/two/other"
for w in A B; do
  d="$t/two"; [ $w = B ] && d="$t/two/other"
  cat > "$d/fake" <<FAKE2
#!/bin/bash
if [ "\$1" = --list ]; then printf 'm::test: test\nm::cold: test\n'; exit 0; fi
printf '\nrunning 1 test\ntest \$1 ... EXECUTED_$w\nok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.01s\n\n'
FAKE2
  chmod +x "$d/fake"
done
( cd "$t/two" && python3 "$here/measure-run.py" --bin ./fake --cwd other --out "$t/two/out" --test m::test --cold m::cold --cold-n 1 --env STEP2_FIRST=A --watch "quiet=echo WATCH-END quiet" --rows FRAME > /dev/null 2>&1 )
echo "rc $?" > "$t/two/rc"
has "$t/two/rc" '^rc 0$' "a relative --bin under another --cwd runs"
has "$t/two/out/01-test.log" 'EXECUTED_B' "the binary run is the one --cwd names"
python3 - "$t/two" <<'PY' > "$t/two/check" 2>&1
import hashlib, json, os, sys
t = sys.argv[1]
r = json.load(open(os.path.join(t, "out", "run.json")))
b, want = r["bin"], os.path.realpath(os.path.join(t, "other", "fake"))
sha = hashlib.sha256(open(want, "rb").read()).hexdigest()
ok = (b["arg"], b["cwd"], b["path"], b["realpath"], b["sha256"], r["cwd"]) == ("./fake", os.path.join(r["cwd"], "other"), os.path.join(r["cwd"], "other", "fake"), want, sha, os.path.realpath(t) if r["cwd"] == os.path.realpath(t) else t)
# Run as its snapshot (S3f-P2-4): bin.exec, a copy of it of its name, not the file at its path.
ok = ok and b.get("exec") not in (None, want) and os.path.basename(b["exec"]) == "fake"
ok = ok and all(p["argv"][0] == b["exec"] for p in r["processes"])
print("bound" if ok else f"NOT BOUND: {b} {r['cwd']} {[p['argv'][0] for p in r['processes']]}")
PY
has "$t/two/check" '^bound$' "what is hashed is what ran: its hash, its realpath, every process's argv"
HERE="$here" fits "$t/two/out/run.json" "and its run.json is the record the summary reads"

# Shady S3f-P2-4: a fixed path is not a fixed file. The runner copies --bin to a snapshot of
# its own, hashes the copy and runs it (--list and every process): the file at the path replaced
# or rewritten midway changes nothing that runs; the snapshot itself changed midway fails the run.
# mkfake <path> <WORD>: a test binary whose row says WORD. Its --list waits for $FAKE_GO once it
# has said so ($FAKE_LISTING); m::good runs $FAKE_ON_RUN first.
mkfake() {
  cat > "$1" <<FAKE3
#!/bin/bash
if [ "\$1" = --list ]; then
  echo "\$0" > "\$(dirname "\$FAKE_SRC")/listed"
  if [ -n "\$FAKE_LISTING" ]; then touch "\$FAKE_LISTING"; while [ ! -e "\$FAKE_GO" ]; do sleep 0.02; done; fi
  printf 'm::good: test\nm::cold: test\n'; exit 0
fi
if [ "\$1" = m::good ] && [ -n "\$FAKE_ON_RUN" ]; then eval "\$FAKE_ON_RUN"; fi
printf '\nrunning 1 test\ntest \$1 ... FRAME|$2\nok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.01s\n\n'
FAKE3
  chmod +x "$1"
}
# snap <dir> <what> <runner env...>: a run of <dir>/test-bin (OLD; <dir>/new is NEW) under env,
# the principal then 2 cold processes ($COLD_N if set).
snap() {
  local s=$1 what=$2; shift 2
  mkdir -p "$s"; mkfake "$s/test-bin" OLD; mkfake "$s/new" NEW
  sha256sum "$s/test-bin" | cut -d' ' -f1 > "$s/old.sha"
  local cold=(--cold m::cold --cold-n "${COLD_N:-2}"); [ "${COLD_N:-2}" = 0 ] && cold=()
  env FAKE_SRC="$s/test-bin" FAKE_NEW="$s/new" "$@" python3 "$here/measure-run.py" --bin "$s/test-bin" --out "$s/out" --test m::good "${cold[@]}" --rows FRAME > "$s/say" 2>&1
}
# ran <dir> <rc> <what>: its exit status, and every process ran OLD (none NEW), hashed as OLD.
ran() {
  local s=$1
  python3 - "$s" "$2" <<'PY' > "$s/check" 2>&1
import json, os, sys
s, want = sys.argv[1], int(sys.argv[2])
r = json.load(open(os.path.join(s, "out", "run.json")))
rows = open(os.path.join(s, "out", "rows.txt")).read().split()
sha = open(os.path.join(s, "old.sha")).read().strip()
b = r["bin"]
ok = rows == ["good|FRAME|OLD", "cold1|FRAME|OLD", "cold2|FRAME|OLD"] and b["sha256"] == sha
ok = ok and b.get("exec") not in (None, b["realpath"]) and all(p["argv"][0] == b["exec"] for p in r["processes"])
# Its own copy: of its name, in a directory of the runner's own beside it; listed as run; gone at the end.
snap = os.path.dirname(b["exec"])
ok = ok and os.path.basename(b["exec"]) == "test-bin" and os.path.dirname(snap) == s and os.path.basename(snap).startswith(f".measure-run-{r['pid']}-")
ok = ok and open(os.path.join(s, "listed")).read().strip() == b["exec"]
ok = ok and not os.path.exists(b["exec"]) and not os.path.exists(snap)
ok = ok and sorted(os.listdir(os.path.join(s, "out"))) == ["01-good.log", "02-cold1.log", "03-cold2.log", "rows.txt", "run.json"]
print("old" if ok and r["ok"] == (want == 0) else f"NOT: {rows} {b} ok={r['ok']} {r['why']}")
PY
  has "$s/check" '^old$' "$3"
}
( snap "$t/s1" "replaced while listed" FAKE_LISTING="$t/s1/listing" FAKE_GO="$t/s1/go" ) &
for i in $(seq 1 500); do [ -e "$t/s1/listing" ] && break; sleep 0.02; done
mv "$t/s1/new" "$t/s1/test-bin"
touch "$t/s1/go"
wait
ran "$t/s1" 0 "the file replaced at its path while it's listed: what runs is what was listed and hashed"
snap "$t/s2" "replaced between launches" FAKE_ON_RUN='mv "$FAKE_NEW" "$FAKE_SRC"'
ran "$t/s2" 0 "the file replaced at its path between launches: every process runs the snapshot"
snap "$t/s3" "rewritten in place" FAKE_ON_RUN='cat "$FAKE_NEW" > "$FAKE_SRC"'
ran "$t/s3" 0 "the file rewritten in place (its inode) between launches: every process runs the snapshot"
snap "$t/s4" "the snapshot changed" FAKE_ON_RUN='chmod u+w "$0"; printf "\n# changed\n" >> "$0"'
echo "rc $?" > "$t/s4/rc"
has "$t/s4/rc" '^rc 1$' "the snapshot itself changed during the run fails the run"
has "$t/s4/out/run.json" 'changed during the run (before cold1)' "and says so, and runs nothing more"
has "$t/s4/out/rows.txt" '^good|FRAME|OLD$' "what ran before it changed is kept"
if [ "$(ls "$t/s4/out")" = "$(printf '01-good.log\nrows.txt\nrun.json')" ]; then echo "ok: no cold process ran on the changed copy"; else echo "FAIL: a process ran after its copy changed: $(ls "$t/s4/out" | tr '\n' ' ')"; bad=1; fi
# Rewritten in place, its size and mtime kept (as cp -p or rsync would): its ctime says so.
snap "$t/s6" "the snapshot rewritten, its mtime kept" FAKE_ON_RUN='m=$(stat -c %y "$0"); printf "#" | dd of="$0" bs=1 seek=2 conv=notrunc 2>/dev/null; touch -d "$m" "$0"'
echo "rc $?" > "$t/s6/rc"
has "$t/s6/rc" '^rc 1$' "the snapshot rewritten in place, its size and mtime kept, fails the run"
has "$t/s6/out/run.json" 'changed during the run (before cold1)' "and says so"
COLD_N=0 snap "$t/s5" "the snapshot changed in the last process" FAKE_ON_RUN='chmod u+w "$0"; printf "\n# changed\n" >> "$0"'
echo "rc $?" > "$t/s5/rc"
has "$t/s5/rc" '^rc 1$' "the snapshot changed while the last process runs fails the run"
has "$t/s5/out/run.json" 'changed during the run (at the end)' "and says so"

mkdir -p "$t/full" && touch "$t/full/x"
FAKE_COUNT="$t/c" python3 "$here/measure-run.py" --bin "$t/fake" --out "$t/full" --test m::good > /dev/null 2>&1
if [ $? = 2 ]; then echo "ok: a run never writes over another"; else echo "FAIL: a non-empty out directory was taken"; bad=1; fi

[ $bad = 0 ] && echo "measure-run: all tests passed" || echo "measure-run: TESTS FAILED"
exit $bad
