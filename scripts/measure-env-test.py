#!/usr/bin/env python3
"""Tests of scripts/measure-env.py on a made-up machine (MEASURE_ENV_ROOT):
what it reads is recorded, what it can't read is unavailable (never a
zero), the test process is seen pinned, and scripts/pages-gate-summary.py
takes its records as telemetry only when they are whole.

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


def put(root, path, text):
    p = os.path.join(root, path.lstrip("/"))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(text)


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
    # The runner (100), a shell it started (101) and under it the test
    # process pinned to cpu6 (104: a grandchild), a watcher (102) and its
    # python (103), unpinned.
    for pid, ppid, allowed in ((100, 1, "0-11"), (101, 100, "0-11"), (104, 101, "6"), (102, 100, "0-11"), (103, 102, "0-11")):
        put(root, f"/proc/{pid}/stat", f"{pid} (x y) S {ppid} 0 0\n")
        put(root, f"/proc/{pid}/status", f"Name:\tx\nCpus_allowed_list:\t{allowed}\n")


class Ticker:
    """/proc/stat's cpu7 line moving on (a quarter busy) while a watch runs."""

    def __init__(self, root):
        self.root, self.go, self.k = root, True, 0
        self.tick()
        self.t = threading.Thread(target=self.run)
        self.t.start()

    def tick(self):
        # Whole lines only: written aside, then renamed over.
        self.k += 4
        put(self.root, "/proc/stat.new", f"cpu  1 2 3 4 5 6 7 0 0 0\ncpu7 {self.k // 4} 0 0 {3 * self.k // 4} 0 0 0 0 0 0\n")
        os.replace(os.path.join(self.root, "proc/stat.new"), os.path.join(self.root, "proc/stat"))

    def run(self):
        while self.go:
            time.sleep(0.01)
            self.tick()

    def stop(self):
        self.go = False
        self.t.join()


def watch(root, pid=100, bump=None):
    """A watch over a few samples; its records' lines."""
    stop = os.path.join(root, "stop")
    if os.path.exists(stop):
        os.remove(stop)
    tick = Ticker(root)
    # Samples 0.15 s apart, the sibling's line moving on every 0.01 s.
    env = dict(os.environ, MEASURE_ENV_ROOT=root, MEASURE_ENV_INTERVAL="0.15")
    args = [sys.executable, ENV, "watch", stop, "--cpu", "6"] + (["--pid", str(pid)] if pid else [])
    p = subprocess.Popen(args, stdout=subprocess.PIPE, text=True, env=env)
    first = p.stdout.readline()
    time.sleep(0.8)
    if bump:
        bump()
    put(root, "/stop", "")
    out, _ = p.communicate(timeout=10)
    out = first + out
    tick.stop()
    assert p.returncode == 0, out
    return out.splitlines()


def record(lines, tag):
    return json.loads(next(x for x in lines if x.startswith(tag + " ")).split(" ", len(tag.split()))[-1])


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
        self.assertEqual((st["cpu"], st["governor"], st["epp"], st["no_turbo"], st["sibling"], st["max_ghz"]), (6, "powersave", "balance_performance", "0", 7, 4.6))
        run = record(lines, "ENV-RUN")
        n = run["samples"]
        self.assertGreaterEqual(n, 3)
        self.assertEqual(run["freq"], {"n": n, "min": 4.5, "median": 4.5, "max": 4.5})
        self.assertEqual((run["temp_pkg"], run["temp_core"]), ({"n": n, "max": 61.0}, {"n": n, "max": 58.0}))
        self.assertEqual(run["sibling_busy"]["n"], n)
        self.assertAlmostEqual(run["sibling_busy"]["max"], 25.0, delta=5)
        self.assertEqual(run["throttle"], {"core": 2, "package": 0})
        self.assertEqual(run["affinity"], {"n": n, "cpus": {"6": n}})
        why, rec = summary.telemetry(lines)
        self.assertEqual(why, [])
        self.assertEqual(rec["governor"], "powersave")

    def test_what_it_cannot_read_is_unavailable_not_zero(self):
        machine(self.root, sensors=False, throttle=False, freq=False, epp=False)
        lines = watch(self.root)
        run = record(lines, "ENV-RUN")
        self.assertEqual(run["freq"], {"n": 0, "unavailable": "no cpu6 scaling_cur_freq"})
        self.assertEqual(run["temp_pkg"], {"n": 0, "unavailable": "no Package id 0 sensor"})
        self.assertEqual(run["temp_core"], {"n": 0, "unavailable": "no Core 3 sensor"})
        self.assertEqual(run["throttle"], {"unavailable": "no cpu6 thermal_throttle counters"})
        self.assertIsNone(record(lines, "ENV-STATIC start")["epp"])
        why, _ = summary.telemetry(lines)
        self.assertEqual(
            why,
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
        self.assertIn("sibling_busy unavailable (no SMT sibling)", summary.telemetry(lines)[0])

    def test_a_test_process_not_pinned_is_seen(self):
        machine(self.root)
        put(self.root, "/proc/104/status", "Name:\tx\nCpus_allowed_list:\t0-11\n")
        lines = watch(self.root)
        self.assertEqual(record(lines, "ENV-RUN")["affinity"], {"n": 0, "cpus": {}})
        self.assertIn("the test process never seen pinned", summary.telemetry(lines)[0])
        put(self.root, "/proc/104/status", "Name:\tx\nCpus_allowed_list:\t2\n")
        lines = watch(self.root)
        self.assertIn("the test process pinned to ['2'], not the watched cpu6", summary.telemetry(lines)[0])

    def test_no_sample_is_no_telemetry(self):
        machine(self.root)
        put(self.root, "/stop", "")
        out = subprocess.run(
            [sys.executable, ENV, "watch", os.path.join(self.root, "stop"), "--pid", "100"],
            capture_output=True,
            text=True,
            env=dict(os.environ, MEASURE_ENV_ROOT=self.root),
        ).stdout.splitlines()
        self.assertEqual(out[-1], "WATCH-END env samples 0")
        self.assertIn("0 samples, not one or more", summary.telemetry(out)[0])

    def test_a_snap_says_the_static_facts(self):
        machine(self.root)
        out = subprocess.run([sys.executable, ENV, "snap", "--cpu", "6"], capture_output=True, text=True, env=dict(os.environ, MEASURE_ENV_ROOT=self.root)).stdout
        s = record(out.splitlines(), "ENV-STATIC snap")
        self.assertEqual((s["governor"], s["epp"], s["no_turbo"], s["freq_ghz"], s["temp_pkg"], s["throttle"]), ("powersave", "balance_performance", "0", 4.5, 61.0, {"core": 4, "package": 9}))


if __name__ == "__main__":
    unittest.main()
