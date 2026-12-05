#!/usr/bin/env python3
"""Tests of scripts/measure-env.py on a made-up machine (MEASURE_ENV_ROOT):
what it reads is recorded, what it can't read is unavailable (never a
zero), each measured process (the one the runner says runs,
MEASURE_ACTIVE) is seen on the watched CPU alone, every thread of it, and
scripts/pages-gate-summary.py takes its records as telemetry only when
they are whole: Shady's step-3c reproductions among them (an unpinned
test beside a pinned watcher, a test unpinned midway, a cold process
unpinned, the online CPUs changed).

usage: python3 scripts/measure-env-test.py
"""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest

sys.dont_write_bytecode = True  # no __pycache__ beside the scripts

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("summary", os.path.join(here, "pages-gate-summary.py"))
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)
ENV = os.path.join(here, "measure-env.py")
PRINCIPAL = "step2_real_text"


def put(root, path, text):
    p = os.path.join(root, path.lstrip("/"))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p + ".new", "w") as f:
        f.write(text)
    os.replace(p + ".new", p)


def proc(root, pid, ppid, allowed, comm="synaps-desktop", threads=()):
    """A process: its stat, comm, status and each thread's status (its
    own first), each thread's allowed CPUs `allowed` unless given."""
    put(root, f"/proc/{pid}/stat", f"{pid} ({comm}) S {ppid} 0 0\n")
    put(root, f"/proc/{pid}/comm", f"{comm}\n")
    put(root, f"/proc/{pid}/status", f"Name:\t{comm}\nCpus_allowed_list:\t{allowed}\n")
    for tid, a in [(pid, allowed)] + list(threads):
        put(root, f"/proc/{pid}/task/{tid}/status", f"Name:\t{comm}\nCpus_allowed_list:\t{a}\n")


def machine(root, sensors=True, throttle=True, freq=True, epp=True):
    """avante's shape: cpu6 a P-core thread, its sibling cpu7, core 3."""
    c = "/sys/devices/system/cpu"
    put(root, f"{c}/online", "0-11\n")
    put(root, f"{c}/intel_pstate/no_turbo", "0\n")
    put(root, f"{c}/cpu6/cpufreq/scaling_governor", "powersave\n")
    if epp:
        put(root, f"{c}/cpu6/cpufreq/energy_performance_preference", "balance_performance\n")
    put(root, f"{c}/cpu6/cpufreq/cpuinfo_max_freq", "4600000\n")
    if freq:
        put(root, f"{c}/cpu6/cpufreq/scaling_cur_freq", "4500000\n")
    put(root, f"{c}/cpu6/topology/thread_siblings_list", "6-7\n")
    put(root, f"{c}/cpu6/topology/core_id", "3\n")
    if throttle:
        put(root, f"{c}/cpu6/thermal_throttle/core_throttle_count", "4\n")
        put(root, f"{c}/cpu6/thermal_throttle/package_throttle_count", "9\n")
    if sensors:
        put(root, "/sys/class/hwmon/hwmon2/temp1_label", "Package id 0\n")
        put(root, "/sys/class/hwmon/hwmon2/temp1_input", "61000\n")
        put(root, "/sys/class/hwmon/hwmon2/temp5_label", "Core 3\n")
        put(root, "/sys/class/hwmon/hwmon2/temp5_input", "58000\n")
    # The runner (100); the principal test (104, its thread 107) and two
    # cold processes (105, 106), each pinned to cpu6 by taskset; a watcher
    # (102) and its python (103), unpinned.
    proc(root, 100, 1, "0-11", "python3")
    proc(root, 104, 100, "6", threads=[(107, "6")])
    proc(root, 105, 100, "6")
    proc(root, 106, 100, "6")
    proc(root, 102, 100, "0-11", "bash")
    proc(root, 103, 102, "0-11", "python3")


class Ticker:
    """/proc/stat's cpu7 line moving on (a quarter busy) while a watch runs."""

    def __init__(self, root):
        self.root, self.go, self.k = root, True, 0
        self.tick()
        self.t = threading.Thread(target=self.run)
        self.t.start()

    def tick(self):
        self.k += 4
        put(self.root, "/proc/stat", f"cpu  1 2 3 4 5 6 7 0 0 0\ncpu7 {self.k // 4} 0 0 {3 * self.k // 4} 0 0 0 0 0 0\n")

    def run(self):
        while self.go:
            time.sleep(0.01)
            self.tick()

    def stop(self):
        self.go = False
        self.t.join()


def running(root, name, pid):
    """What the runner says runs now (its MEASURE_ACTIVE file)."""
    put(root, "/active", json.dumps({"name": name, "pid": pid}) + "\n")


def watch(root, plan=((0.8, PRINCIPAL, 104),), bump=None, active=True):
    """A watch over a few samples while `plan`'s processes run in turn
    ((seconds, name, pid); name None: none runs); `bump` at its middle.
    Its records' lines."""
    stop = os.path.join(root, "stop")
    if os.path.exists(stop):
        os.remove(stop)
    running(root, None, None)
    tick = Ticker(root)
    # Samples 0.15 s apart, looks at the running process 0.03 s apart.
    env = dict(os.environ, MEASURE_ENV_ROOT=root, MEASURE_ENV_INTERVAL="0.15", MEASURE_ENV_TICK="0.03")
    args = [sys.executable, ENV, "watch", stop, "--cpu", "6"] + (["--active", os.path.join(root, "active")] if active else [])
    p = subprocess.Popen(args, stdout=subprocess.PIPE, text=True, env=env)
    first = p.stdout.readline()
    total = sum(s for s, _, _ in plan)
    at = 0.0
    for secs, name, pid in plan:
        running(root, name, pid)
        if bump and at <= total / 2 < at + secs:
            time.sleep(total / 2 - at)
            bump()
            time.sleep(at + secs - total / 2)
        else:
            time.sleep(secs)
        at += secs
    running(root, None, None)
    time.sleep(0.1)
    put(root, "/stop", "")
    out, _ = p.communicate(timeout=10)
    tick.stop()
    assert p.returncode == 0, out
    return (first + out).splitlines()


def record(lines, tag):
    return json.loads(next(x for x in lines if x.startswith(tag + " ")).split(" ", len(tag.split()))[-1])


def judged(lines, procs=(PRINCIPAL,)):
    return summary.telemetry(lines, 6, list(procs))[0]


class Env(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_whole_machine_is_telemetry(self):
        machine(self.root)
        lines = watch(self.root, bump=lambda: put(self.root, "/sys/devices/system/cpu/cpu6/thermal_throttle/core_throttle_count", "6\n"))
        self.assertEqual(lines[0].split(" {")[0], "ENV-STATIC start")
        self.assertEqual(lines[-1].split()[:3], ["WATCH-END", "env", "samples"])
        st = record(lines, "ENV-STATIC start")
        self.assertEqual(st, {"cpu": 6, "governor": "powersave", "epp": "balance_performance", "no_turbo": "0", "sibling": 7, "max_ghz": 4.6, "online": "0-11"})
        run = record(lines, "ENV-RUN")
        n = run["samples"]
        self.assertGreaterEqual(n, 3)
        self.assertEqual(run["freq"], {"n": n, "min": 4.5, "median": 4.5, "max": 4.5})
        self.assertEqual((run["temp_pkg"], run["temp_core"]), ({"n": n, "max": 61.0}, {"n": n, "max": 58.0}))
        self.assertEqual(run["sibling_busy"]["n"], n)
        self.assertAlmostEqual(run["sibling_busy"]["max"], 25.0, delta=5)
        self.assertEqual(run["throttle"], {"core": 2, "package": 0})
        a = run["affinity"]["by_process"]
        self.assertEqual(list(a), [PRINCIPAL])
        self.assertEqual(a[PRINCIPAL]["pid"], 104)
        self.assertGreaterEqual(a[PRINCIPAL]["n"], 10)
        self.assertEqual(a[PRINCIPAL]["cpus"], {"6": a[PRINCIPAL]["n"]})
        why, rec = summary.telemetry(lines, 6, [PRINCIPAL])
        self.assertEqual(why, [])
        self.assertEqual(rec["governor"], "powersave")

    # ── S3c-P2-1: the measured process's affinity, not a bystander's ──

    def test_an_unpinned_test_beside_a_pinned_watcher_is_caught(self):
        # Shady's reproduction 1: the test (104) unpinned, the watcher's
        # python (103) pinned to cpu6.
        machine(self.root)
        proc(self.root, 104, 100, "0-11", threads=[(107, "0-11")])
        proc(self.root, 103, 102, "6", "python3")
        lines = watch(self.root)
        a = record(lines, "ENV-RUN")["affinity"]["by_process"][PRINCIPAL]
        self.assertEqual(list(a["cpus"]), ["0-11"])
        self.assertIn(f"{PRINCIPAL} seen on cpus ['0-11'] in {a['n']} of {a['n']} looks, not on cpu6 alone", judged(lines))

    def test_a_test_unpinned_midway_is_caught(self):
        # Shady's reproduction 2: pinned, then (midway) not.
        machine(self.root)
        lines = watch(self.root, bump=lambda: proc(self.root, 104, 100, "0-11", threads=[(107, "0-11")]))
        a = record(lines, "ENV-RUN")["affinity"]["by_process"][PRINCIPAL]
        self.assertEqual(set(a["cpus"]), {"6", "0-11"})
        why = judged(lines)
        self.assertEqual(len(why), 1, why)
        self.assertTrue(why[0].startswith(f"{PRINCIPAL} seen on cpus ['0-11'] in "), why)

    def test_a_cold_process_unpinned_is_caught(self):
        machine(self.root)
        proc(self.root, 106, 100, "0-11")
        lines = watch(self.root, plan=((0.4, PRINCIPAL, 104), (0.05, None, None), (0.3, "cold1", 105), (0.05, None, None), (0.3, "cold2", 106)))
        by = record(lines, "ENV-RUN")["affinity"]["by_process"]
        self.assertEqual(list(by), [PRINCIPAL, "cold1", "cold2"])
        why = judged(lines, [PRINCIPAL, "cold1", "cold2"])
        self.assertEqual(len(why), 1, why)
        self.assertTrue(why[0].startswith("cold2 seen on cpus ['0-11'] in "), why)
        self.assertGreater(record(lines, "ENV-RUN")["affinity"]["between"], 0)

    def test_a_thread_off_the_cpu_is_caught(self):
        machine(self.root)
        proc(self.root, 104, 100, "6", threads=[(107, "0-11")])
        self.assertTrue(judged(watch(self.root))[0].startswith(f"{PRINCIPAL} seen on cpus ['0-11'] in "))
        # A thread pinned to another one CPU: every list a look sees kept.
        proc(self.root, 104, 100, "6", threads=[(107, "7")])
        lines = watch(self.root)
        a = record(lines, "ENV-RUN")["affinity"]["by_process"][PRINCIPAL]
        self.assertEqual(a["cpus"], {"6": a["n"], "7": a["n"]})
        self.assertTrue(judged(lines)[0].startswith(f"{PRINCIPAL} seen on cpus ['7'] in "))

    def test_a_process_never_seen_is_caught(self):
        machine(self.root)
        lines = watch(self.root)
        self.assertEqual(judged(lines, [PRINCIPAL, "cold1"]), ["cold1 never seen running"])

    def test_a_process_not_yet_pinned_by_its_taskset_is_not_judged(self):
        # Between the runner's fork and taskset's exec, the process is
        # taskset, not yet pinned: its looks are "starting", not errors.
        machine(self.root)
        proc(self.root, 104, 100, "0-11", "taskset")
        lines = watch(self.root)
        a = record(lines, "ENV-RUN")["affinity"]
        self.assertEqual(a["by_process"], {})
        self.assertGreater(a["starting"], 0)
        self.assertEqual(judged(lines), [f"{PRINCIPAL} never seen running"])

    def test_without_the_runners_ledger_no_affinity(self):
        machine(self.root)
        lines = watch(self.root, active=False)
        self.assertEqual(record(lines, "ENV-RUN")["affinity"], {"unavailable": "no --active ledger (MEASURE_ACTIVE)"})
        self.assertIn("affinity unavailable (no --active ledger (MEASURE_ACTIVE))", judged(lines))

    # ── S3c-P2-2: the static facts compared, start to end ──

    def test_online_cpus_changed_during_the_run_are_caught(self):
        # Shady's reproduction: the real collector says start 0-11, end
        # 0-7; the summary must not take it.
        machine(self.root)
        lines = watch(self.root, bump=lambda: put(self.root, "/sys/devices/system/cpu/online", "0-7\n"))
        self.assertEqual((record(lines, "ENV-STATIC start")["online"], record(lines, "ENV-STATIC end")["online"]), ("0-11", "0-7"))
        self.assertIn("online changed during the run (0-11 to 0-7)", judged(lines))

    # ── what was there before ──

    def test_what_it_cannot_read_is_unavailable_not_zero(self):
        machine(self.root, sensors=False, throttle=False, freq=False, epp=False)
        lines = watch(self.root)
        run = record(lines, "ENV-RUN")
        self.assertEqual(run["freq"], {"n": 0, "unavailable": "no cpu6 scaling_cur_freq"})
        self.assertEqual(run["temp_pkg"], {"n": 0, "unavailable": "no Package id 0 sensor"})
        self.assertEqual(run["temp_core"], {"n": 0, "unavailable": "no Core 3 sensor"})
        self.assertEqual(run["throttle"], {"unavailable": "no cpu6 thermal_throttle counters"})
        self.assertIsNone(record(lines, "ENV-STATIC start")["epp"])
        self.assertEqual(
            judged(lines),
            [
                "epp unavailable (start)",
                "epp unavailable (end)",
                "freq unavailable (no cpu6 scaling_cur_freq)",
                "temp_pkg unavailable (no Package id 0 sensor)",
                "temp_core unavailable (no Core 3 sensor)",
                "throttle counters unavailable (no cpu6 thermal_throttle counters)",
            ],
        )

    def test_a_sibling_it_cannot_read_is_unavailable(self):
        machine(self.root)
        put(self.root, "/sys/devices/system/cpu/cpu6/topology/thread_siblings_list", "6\n")
        lines = watch(self.root)
        self.assertEqual(record(lines, "ENV-RUN")["sibling_busy"], {"n": 0, "unavailable": "no SMT sibling"})
        why = judged(lines)
        self.assertIn("sibling unavailable (start)", why)
        self.assertIn("sibling_busy unavailable (no SMT sibling)", why)

    def test_no_sample_is_no_telemetry(self):
        machine(self.root)
        put(self.root, "/stop", "")
        out = subprocess.run(
            [sys.executable, ENV, "watch", os.path.join(self.root, "stop"), "--active", os.path.join(self.root, "active")],
            capture_output=True,
            text=True,
            env=dict(os.environ, MEASURE_ENV_ROOT=self.root),
        ).stdout.splitlines()
        self.assertEqual(out[-1], "WATCH-END env samples 0")
        self.assertIn("0 samples, not one or more", judged(out))

    def test_a_snap_says_the_static_facts(self):
        machine(self.root)
        out = subprocess.run([sys.executable, ENV, "snap", "--cpu", "6"], capture_output=True, text=True, env=dict(os.environ, MEASURE_ENV_ROOT=self.root)).stdout
        s = record(out.splitlines(), "ENV-STATIC snap")
        self.assertEqual((s["governor"], s["epp"], s["no_turbo"], s["freq_ghz"], s["temp_pkg"], s["throttle"]), ("powersave", "balance_performance", "0", 4.5, 61.0, {"core": 4, "package": 9}))


if __name__ == "__main__":
    unittest.main()
