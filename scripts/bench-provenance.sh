#!/bin/bash
# The machine and the build a benchmark ran on, printed by the measuring
# job itself and kept with its numbers (app-control D2's 8a and 8b; Shady
# #251 R251-04, #252 R252-02): another job's hardware is another machine.
#   bench-provenance.sh WHAT BUILD-COMMAND
# Set PR_HEAD_SHA on a pull request: the checkout is its merge commit.
set -u
echo "what: ${1:-}"
echo "build: ${2:-}"
echo "date (UTC): $(date -u +%FT%TZ)"
echo "checkout: $(git rev-parse HEAD 2>/dev/null)"
echo "PR head: ${PR_HEAD_SHA:-none (not a pull request)}"
echo "GitHub: ${GITHUB_EVENT_NAME:-} ${GITHUB_REF:-} run ${GITHUB_RUN_ID:-}/${GITHUB_RUN_ATTEMPT:-} job ${GITHUB_JOB:-}"
echo "runner: ${RUNNER_NAME:-} ${ImageOS:-} ${ImageVersion:-}"
echo "kernel: $(uname -srm)"
echo "rustc: $(rustc -vV | tr '\n' ' ')"
echo "cargo: $(cargo -V)"
echo "release profile: $(awk '/^\[profile.release\]/ { p = 1; next } /^\[/ { p = 0 } p && NF' Cargo.toml | tr '\n' ' ')"
echo "cpu model: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ *//')"
echo "cpus: $(nproc) usable, $(getconf _NPROCESSORS_CONF 2>/dev/null) configured"
gov=/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor
echo "governor: $(cat "$gov" 2>/dev/null || echo 'not exposed')"
echo "cpu MHz: $(awk '/cpu MHz/ { printf "%s ", $4 }' /proc/cpuinfo)"
echo "memory: $(awk '/MemTotal/ { t = $2 } /MemAvailable/ { a = $2 } END { printf "%d MiB total, %d MiB available", t / 1024, a / 1024 }' /proc/meminfo)"
echo "load before: $(cat /proc/loadavg)"
