#!/bin/bash
# App control's turn budget, the manual acceptance (D2's 8a, as Lynx ruled
# on Shady #245 B2; docs/control-budget.md). The release desk's harness on
# an idle machine, run once: every case's median at most 1 ms and its
# observed maximum at most 4 ms. The maximum is a measured sample maximum
# on this machine, not a proven bound, and never a shared runner's: this
# refuses to run on CI. Warm-ups and repetitions are fixed here (20 and
# 200 a case); no sample is dropped, and a failed run is a failed run, not
# one to repeat until it passes.
#
#   scripts/control-budget-manual.sh [OUT_DIR]
#
# OUT_DIR (default control-budget-manual-<UTC time>) gets machine.txt (the
# machine, its load before and after, the toolchain and the commit),
# budget.json (every case: n, p50, p95, p99, max; and where the run kept
# its own settings and audit) and table.txt. Exit 0 within both budgets,
# 1 past one, 2 if the run itself went wrong, 3 if the user's own audit
# changed during it.
#
# Isolated: the harness points HOME and the XDG directories into its own
# temporary directory before the app starts, and keeps its audit there
# (Shady #251 R251-03). This script checks it: the user's real audit
# files are hashed before and after (never created or written here).
set -euo pipefail
if [ -n "${CI:-}" ] || [ -n "${GITHUB_ACTIONS:-}" ]; then
  echo "control-budget-manual: not on CI: the 4 ms maximum is an idle machine's, never a shared runner's" >&2
  exit 64
fi
cd "$(dirname "$0")/.."
WARM=20
SAMPLES=200
# The parked case (Shady #244 R3): its rounds take 8 new ids each, at the
# reservation bucket's 2 a second, about 5 s a round.
PARKED=50
MAX_US=4000
out="${1:-control-budget-manual-$(date -u +%Y%m%dT%H%M%SZ)}"
mkdir -p "$out"
cargo build --release --locked -p synaps-desktop --features control-budget
real="${XDG_CONFIG_HOME:-$HOME/.config}/synaps-desktop"
audit_state() {
  for f in "$real/control-audit.jsonl" "$real/control-audit.jsonl.1"; do
    if [ -e "$f" ]; then echo "$f $(sha256sum < "$f" | cut -d' ' -f1) $(stat -c %s "$f")"; else echo "$f absent"; fi
  done
}
audit_before=$(audit_state)
{
  echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "host: $(hostname)"
  echo "kernel: $(uname -srmv)"
  if command -v lscpu > /dev/null; then lscpu | grep -E '^(Model name|CPU\(s\)|Thread|Core|Socket|CPU max MHz|CPU min MHz)'; fi
  echo "nproc: $(nproc)"
  for g in /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor; do [ -r "$g" ] && echo "governor: $(cat "$g")"; done
  if command -v free > /dev/null; then free -m | sed -n 2p | awk '{print "memory: " $2 " MiB, " $7 " available"}'; fi
  echo "load before: $(cat /proc/loadavg)"
  echo "rustc: $(rustc -V)"
  echo "cargo: $(cargo -V)"
  echo "commit: $(git rev-parse HEAD)$(git diff --quiet HEAD -- . || echo ' (dirty)')"
  echo "build: cargo build --release --locked -p synaps-desktop --features control-budget"
  echo "run: --control-budget --samples $SAMPLES --warm $WARM --parked $PARKED --max-us $MAX_US"
} > "$out/machine.txt"
load=$(cut -d' ' -f1 /proc/loadavg)
if awk -v l="$load" 'BEGIN { exit !(l > 1.0) }'; then
  echo "control-budget-manual: load $load: this machine isn't idle; the run goes on, and machine.txt says so" >&2
  echo "not idle: 1-minute load $load at the start" >> "$out/machine.txt"
fi
set +e
target/release/synaps-desktop --control-budget --samples "$SAMPLES" --warm "$WARM" --parked "$PARKED" --max-us "$MAX_US" \
  --json "$out/budget.json" > /dev/null 2> "$out/table.txt"
rc=$?
set -e
echo "load after: $(cat /proc/loadavg)" >> "$out/machine.txt"
echo "the user's audit before: $audit_before" >> "$out/machine.txt"
if [ "$audit_before" != "$(audit_state)" ]; then
  echo "the user's audit CHANGED during the run: $(audit_state)" >> "$out/machine.txt"
  echo "control-budget-manual: the user's audit in $real changed during the run" >&2
  rc=3
else
  echo "the user's audit: untouched" >> "$out/machine.txt"
fi
echo "exit: $rc" >> "$out/machine.txt"
cat "$out/machine.txt" "$out/table.txt"
echo "control-budget-manual: $out (exit $rc)"
exit "$rc"
