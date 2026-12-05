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
import shutil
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
spec = importlib.util.spec_from_file_location("collector", ENV)
collector = importlib.util.module_from_spec(spec)
spec.loader.exec_module(collector)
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


def watch(root, plan=((0.8, PRINCIPAL, 104),), bump=None, active=True, unreadable_stat=False):
    """A watch over a few samples while `plan`'s processes run in turn
    ((seconds, name, pid); name None: none runs); `bump` at its middle.
    Its records' lines."""
    stop = os.path.join(root, "stop")
    if os.path.exists(stop):
        os.remove(stop)
    running(root, None, None)
    tick = Ticker(root)
    if unreadable_stat:
        tick.stop()
        os.remove(os.path.join(root, "proc/stat"))
        os.makedirs(os.path.join(root, "proc/stat"))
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


def judged(lines, procs=None):
    """What the summary finds in the records, its evidence's faults then
    the host's: `procs`, the processes the run ran (name -> pid), the
    principal test alone unless given."""
    bad, noise, _ = summary.telemetry(lines, 6, procs or {PRINCIPAL: 104})
    return bad + noise


def faults(lines, procs=None):
    """The records' faults alone: what keeps them from being evidence."""
    return summary.telemetry(lines, 6, procs or {PRINCIPAL: 104})[0]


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
        self.assertEqual(st, {"cpu": 6, "governor": "powersave", "epp": "balance_performance", "no_turbo": "0", "sibling": 7, "max_ghz": 4.6, "online": "0-11", "failed": {}})
        run = record(lines, "ENV-RUN")
        n = run["samples"]
        self.assertGreaterEqual(n, 3)
        whole = {"absent": 0, "absent_why": None, "failed": 0, "why": None}
        self.assertEqual(run["freq"], {"n": n, **whole, "min": 4.5, "median": 4.5, "max": 4.5})
        self.assertEqual((run["temp_pkg"], run["temp_core"]), ({"n": n, **whole, "max": 61.0}, {"n": n, **whole, "max": 58.0}))
        self.assertEqual(run["sibling_busy"]["n"], n)
        self.assertAlmostEqual(run["sibling_busy"]["max"], 25.0, delta=5)
        self.assertEqual(run["throttle"], {"core": 2, "package": 0})
        a = run["affinity"]["by_process"]
        self.assertEqual(list(a), [PRINCIPAL])
        self.assertEqual(a[PRINCIPAL]["pid"], 104)
        self.assertGreaterEqual(a[PRINCIPAL]["n"], 10)
        self.assertEqual(a[PRINCIPAL]["cpus"], {"6": a[PRINCIPAL]["n"]})
        why, noise, rec = summary.telemetry(lines, 6, {PRINCIPAL: 104})
        self.assertEqual((why, noise), ([], []))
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
        why = judged(lines, {PRINCIPAL: 104, "cold1": 105, "cold2": 106})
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
        self.assertEqual(judged(lines, {PRINCIPAL: 104, "cold1": 105}), ["cold1 never seen running"])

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
        self.assertEqual(record(lines, "ENV-RUN")["affinity"], {"absent": "no --active ledger (MEASURE_ACTIVE)"})
        self.assertIn("affinity not watched (no --active ledger (MEASURE_ACTIVE))", judged(lines))

    # ── S3d-P2-1: a look that fails is not a gap ──

    def test_a_thread_unreadable_while_its_process_runs_is_caught(self):
        # Shady's reproduction 1: midway, the test unpinned and its
        # second thread's status unreadable; the process still named.
        machine(self.root)

        def unpin_and_hide():
            proc(self.root, 104, 100, "0-11", threads=[(107, "0-11")])
            os.unlink(os.path.join(self.root, "proc/104/task/107/status"))

        lines = watch(self.root, bump=unpin_and_hide)
        why = judged(lines)
        self.assertNotEqual(why, [])
        a = record(lines, "ENV-RUN")["affinity"]["by_process"][PRINCIPAL]
        self.assertGreater(a["failed"], 0)
        self.assertIn("0-11", a["cpus"])
        self.assertIn(f"{PRINCIPAL}: {a['failed']} of its {a['n']} looks failed (thread 107: No such file or directory)", why)
        self.assertTrue(any(w.startswith(f"{PRINCIPAL} seen on cpus ['0-11'] in ") for w in why), why)

    def test_a_process_without_its_threads_is_caught(self):
        # Shady's reproduction 2: /proc/104/task gone, its comm there.
        machine(self.root)
        shutil.rmtree(os.path.join(self.root, "proc/104/task"))
        lines = watch(self.root)
        a = record(lines, "ENV-RUN")["affinity"]["by_process"][PRINCIPAL]
        self.assertEqual((a["cpus"], a["failed"]), ({}, a["n"]))
        why = judged(lines)
        self.assertIn(f"{PRINCIPAL}: {a['n']} of its {a['n']} looks failed (task: No such file or directory)", why)

    def test_an_unreadable_ledger_is_caught(self):
        # The runner's ledger, not JSON midway: not "between processes".
        machine(self.root)
        for what, bad in (("not JSON", "{not json\n"), ("a key twice", '{"name": "x", "name": "step2_real_text", "pid": 104}\n'), ("not its fields", '{"name": "step2_real_text", "pid": 104, "x": 1}\n')):
            with self.subTest(what):
                lines = watch(self.root, bump=lambda: put(self.root, "/active", bad))
                a = record(lines, "ENV-RUN")["affinity"]
                self.assertGreater(a["ledger_failed"], 0)
                self.assertTrue(any(w.startswith(f"the runner's ledger not read in {a['ledger_failed']} of {a['ticks']} looks") for w in judged(lines)), judged(lines))

    def test_a_process_gone_is_a_gap_not_a_failure(self):
        # The runner still names a process that has exited: gone, a gap.
        machine(self.root)
        lines = watch(self.root, plan=((0.4, PRINCIPAL, 104), (0.6, "cold1", 105)), bump=lambda: shutil.rmtree(os.path.join(self.root, "proc/105")))
        a = record(lines, "ENV-RUN")["affinity"]
        self.assertGreater(a["gone"], 0)
        self.assertEqual(a["by_process"]["cold1"]["failed"], 0)
        self.assertEqual(judged(lines, {PRINCIPAL: 104, "cold1": 105}), [])

    def test_a_thread_listed_then_gone_is_not_a_failure(self):
        # The race: a thread listed, then exited before its status is read
        # (its task directory gone): skipped. Still there and unreadable:
        # a failure.
        machine(self.root)
        task = os.path.join(self.root, "proc/104/task")
        listed = [os.path.join(task, "104"), os.path.join(task, "107"), os.path.join(task, "108")]
        os.makedirs(os.path.join(task, "108"))
        real, collector.ROOT = os.listdir, self.root
        try:
            collector.os.listdir = lambda d: [os.path.basename(x) for x in listed] if d == task else real(d)
            shutil.rmtree(os.path.join(task, "107"))
            self.assertEqual(collector.look(104), (["6"], ["thread 108: No such file or directory"]))
            shutil.rmtree(os.path.join(task, "108"))
            self.assertEqual(collector.look(104), (["6"], []))
        finally:
            collector.os.listdir, collector.ROOT = real, "/"

    def test_a_thread_that_exits_is_not_a_failure(self):
        machine(self.root)
        lines = watch(self.root, bump=lambda: shutil.rmtree(os.path.join(self.root, "proc/104/task/107")))
        self.assertEqual(record(lines, "ENV-RUN")["affinity"]["by_process"][PRINCIPAL]["failed"], 0)
        self.assertEqual(judged(lines), [])

    # ── S3d-P3-1: the end's static facts read at the end ──

    def test_the_sibling_is_read_again_at_the_end(self):
        # Shady's reproduction: the sibling 7 -> 8 midway.
        machine(self.root)
        sib = "/sys/devices/system/cpu/cpu6/topology/thread_siblings_list"
        lines = watch(self.root, bump=lambda: put(self.root, sib, "6,8\n"))
        self.assertEqual((record(lines, "ENV-STATIC start")["sibling"], record(lines, "ENV-STATIC end")["sibling"]), (7, 8))
        self.assertIn("sibling changed during the run (7 to 8): its busy share sampled of cpu7 alone", faults(lines))
        # And gone.
        machine(self.root)
        lines = watch(self.root, bump=lambda: os.unlink(os.path.join(self.root, sib.lstrip("/"))))
        self.assertIsNone(record(lines, "ENV-STATIC end")["sibling"])
        self.assertIn("sibling read at one end, not there at the end", faults(lines))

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
        n = run["samples"]
        no = lambda why: {"n": 0, "absent": n, "absent_why": why, "failed": 0, "why": None}
        self.assertEqual(run["freq"], no("no /sys/devices/system/cpu/cpu6/cpufreq/scaling_cur_freq"))
        self.assertEqual(run["temp_pkg"], no("no Package id 0 sensor"))
        self.assertEqual(run["temp_core"], no("no Core 3 sensor"))
        no_t = "no /sys/devices/system/cpu/cpu6/thermal_throttle/core_throttle_count; no /sys/devices/system/cpu/cpu6/thermal_throttle/package_throttle_count"
        self.assertEqual(run["throttle"], {"absent": no_t})
        self.assertIsNone(record(lines, "ENV-STATIC start")["epp"])
        # Not there: the host's (a run re-taken), not damaged evidence.
        self.assertEqual(faults(lines), [])
        self.assertEqual(
            judged(lines),
            [
                "epp not there",
                f"freq not there in {n} of {n} samples (no /sys/devices/system/cpu/cpu6/cpufreq/scaling_cur_freq)",
                f"temp_pkg not there in {n} of {n} samples (no Package id 0 sensor)",
                f"temp_core not there in {n} of {n} samples (no Core 3 sensor)",
                f"throttle counters not there ({no_t})",
            ],
        )

    def test_a_sensor_twice_or_not_a_number_is_a_failed_read(self):
        # Two Package id 0 sensors: which is it? Neither is taken.
        machine(self.root)
        put(self.root, "/sys/class/hwmon/hwmon3/temp1_label", "Package id 0\n")
        put(self.root, "/sys/class/hwmon/hwmon3/temp1_input", "40000\n")
        # A reading that isn't ASCII digits ('²'.isdigit() is True; int() isn't).
        put(self.root, "/sys/class/hwmon/hwmon2/temp5_input", "5²000\n")
        put(self.root, "/sys/devices/system/cpu/cpu6/cpufreq/scaling_cur_freq", "45000²0\n")
        lines = watch(self.root)
        run = record(lines, "ENV-RUN")
        n = run["samples"]
        self.assertEqual((run["temp_pkg"]["failed"], run["temp_core"]["failed"], run["freq"]["failed"]), (n, n, n))
        why = judged(lines)
        self.assertIn(f"temp_pkg not read in {n} of {n} samples (Package id 0: 2 sensors)", why)
        self.assertIn(f"freq not read in {n} of {n} samples (/sys/devices/system/cpu/cpu6/cpufreq/scaling_cur_freq: '45000²0', not a number)", why)

    # ── S3e-P2-6: any read that fails is a failure, never a narrowing ──

    def test_a_sensor_label_unreadable_is_a_failed_read(self):
        # Shady's reproduction: a second "Package id 0" label unreadable
        # (a directory) left the first sensor the only one: valid.
        machine(self.root)
        os.makedirs(os.path.join(self.root, "sys/class/hwmon/hwmon3/temp1_label"))
        put(self.root, "/sys/class/hwmon/hwmon3/temp1_input", "90000\n")
        lines = watch(self.root)
        run = record(lines, "ENV-RUN")
        n = run["samples"]
        self.assertEqual((run["temp_pkg"]["n"], run["temp_pkg"]["failed"]), (0, n))
        self.assertEqual((run["temp_core"]["n"], run["temp_core"]["failed"]), (0, n))
        self.assertEqual(run["temp_pkg"]["why"], "an unreadable sensor label: /sys/class/hwmon/hwmon3/temp1_label: Is a directory")
        # Whole evidence of a read that failed: a run re-taken, not counted.
        self.assertEqual(faults(lines), [])
        self.assertIn(f"temp_pkg not read in {n} of {n} samples (an unreadable sensor label: /sys/class/hwmon/hwmon3/temp1_label: Is a directory)", judged(lines))

    def test_every_read_that_fails_is_a_failure(self):
        # Each source there but unreadable (a directory where its file
        # is): failed, never absent, never a narrowing.
        c = "/sys/devices/system/cpu/cpu6"
        for what, path, check in (
            ("the frequency", f"{c}/cpufreq/scaling_cur_freq", lambda run, st: run["freq"]["failed"] == run["samples"]),
            ("a throttle counter", f"{c}/thermal_throttle/package_throttle_count", lambda run, st: "failed" in run["throttle"]),
            ("the governor", f"{c}/cpufreq/scaling_governor", lambda run, st: st["governor"] is None and "governor" in st["failed"]),
            ("the sibling list", f"{c}/topology/thread_siblings_list", lambda run, st: st["sibling"] is None and "sibling" in st["failed"] and run["sibling_busy"]["failed"] == run["samples"]),
            ("the core id", f"{c}/topology/core_id", lambda run, st: run["temp_core"]["failed"] == run["samples"]),
            ("/proc/stat", "/proc/stat", lambda run, st: run["sibling_busy"]["failed"] == run["samples"]),
            ("the hwmon directory", "/sys/class/hwmon/hwmon2", lambda run, st: run["temp_pkg"]["failed"] == run["samples"]),
        ):
            if what == "the hwmon directory" and os.geteuid() == 0:
                continue  # root reads a directory whatever its mode
            with self.subTest(what):
                shutil.rmtree(self.root)
                os.makedirs(self.root)
                machine(self.root)
                p = os.path.join(self.root, path.lstrip("/"))
                if what == "the hwmon directory":
                    os.chmod(p, 0)
                elif what != "/proc/stat":
                    os.remove(p)
                    os.makedirs(p)
                try:
                    if what == "/proc/stat":
                        lines = watch(self.root, unreadable_stat=True)
                    else:
                        lines = watch(self.root)
                finally:
                    os.chmod(p, 0o755) if os.path.isdir(p) else None
                run, st = record(lines, "ENV-RUN"), record(lines, "ENV-STATIC start")
                self.assertTrue(check(run, st), (run, st))
                bad, noise, _ = summary.telemetry(lines, 6, {PRINCIPAL: 104})
                self.assertEqual(bad, [])
                self.assertTrue(any(" not read" in w for w in noise), noise)

    # ── S3f-P2-2: a failure dominates an absence; discovery never narrows ──

    def test_one_absent_counter_never_masks_the_others_failure(self):
        # Shady's reproduction: the core counter gone, the package's a
        # directory. The package read failed: the counters failed, not
        # absent; exempt, still a run re-taken, never counted.
        machine(self.root)
        c = os.path.join(self.root, "sys/devices/system/cpu/cpu6/thermal_throttle")
        os.remove(os.path.join(c, "core_throttle_count"))
        os.remove(os.path.join(c, "package_throttle_count"))
        os.makedirs(os.path.join(c, "package_throttle_count"))
        lines = watch(self.root)
        t = record(lines, "ENV-RUN")["throttle"]
        self.assertEqual(list(t), ["failed"], t)
        self.assertIn("package_throttle_count: Is a directory", t["failed"])
        bad, noise, _ = summary.telemetry(lines, 6, {PRINCIPAL: 104}, ["throttle"])
        self.assertEqual(bad, [])
        self.assertTrue(any(w.startswith("throttle counters not read") for w in noise), noise)

    def test_a_counter_failed_at_one_end_is_never_absent(self):
        # Shady's second: both counters absent at the start; midway the
        # core's readable and the package's a directory. The end failed.
        machine(self.root, throttle=False)
        c = "/sys/devices/system/cpu/cpu6/thermal_throttle"

        def bump():
            put(self.root, f"{c}/core_throttle_count", "4\n")
            os.makedirs(os.path.join(self.root, c.lstrip("/"), "package_throttle_count"))

        lines = watch(self.root, bump=bump)
        t = record(lines, "ENV-RUN")["throttle"]
        self.assertEqual(list(t), ["failed"], t)
        self.assertIn("package_throttle_count: Is a directory", t["failed"])
        bad, noise, _ = summary.telemetry(lines, 6, {PRINCIPAL: 104}, ["throttle"])
        self.assertTrue(any(w.startswith("throttle counters not read") for w in noise), (bad, noise))

    def test_the_counters_read_absent_or_failed_core_by_package_start_by_end(self):
        # Every core x package state at each end, each end's outcome
        # combined: any failure, failed (every why kept); else any absence,
        # absent, but read at one end and not the other, failed; else the
        # growth. Exempt or not, the summary: failed a run re-taken,
        # absent exempt nothing, read nothing.
        machine(self.root)
        lines = watch(self.root)
        c = "/sys/devices/system/cpu/cpu6/thermal_throttle"
        states = ("read", "absent", "failed")

        def at(core, pkg):
            for name, st in (("core_throttle_count", core), ("package_throttle_count", pkg)):
                p = os.path.join(self.root, c.lstrip("/"), name)
                if os.path.isdir(p):
                    os.rmdir(p)
                elif os.path.exists(p):
                    os.remove(p)
                if st == "read":
                    put(self.root, f"{c}/{name}", "5\n")
                elif st == "failed":
                    os.makedirs(p)
            return collector.Cpu(6).throttle()

        collector.ROOT = self.root
        try:
            for c0, p0, c1, p1 in __import__("itertools").product(states, repeat=4):
                with self.subTest(start=(c0, p0), end=(c1, p1)):
                    t0, t1 = at(c0, p0), at(c1, p1)
                    for g, (cs, ps) in ((t0, (c0, p0)), (t1, (c1, p1))):
                        if "failed" in (cs, ps):
                            self.assertIsNotNone(g.failed, g)
                            for name, st in (("core", cs), ("package", ps)):
                                if st == "failed":
                                    self.assertIn(f"{name}_throttle_count: Is a directory", g.failed)
                        elif "absent" in (cs, ps):
                            self.assertEqual((g.value, g.failed), (None, None), g)
                            self.assertTrue(g.absent)
                        else:
                            self.assertEqual(g.value, (5, 5))
                    rec = collector.throttle_growth(t0, t1)
                    ends = [(c0, p0), (c1, p1)]
                    if any("failed" in e for e in ends):
                        self.assertEqual(list(rec), ["failed"], rec)
                        for when_, g in (("start", t0), ("end", t1)):
                            if g.failed:
                                self.assertIn(g.failed, rec["failed"])
                    elif all("absent" in e for e in ends):
                        self.assertEqual(list(rec), ["absent"], rec)
                    elif any("absent" in e for e in ends):
                        self.assertEqual(list(rec), ["failed"], rec)
                    else:
                        self.assertEqual(rec, {"core": 0, "package": 0})
                    run = dict(record(lines, "ENV-RUN"), throttle=rec)
                    mine = [x if not x.startswith("ENV-RUN ") else "ENV-RUN " + json.dumps(run) for x in lines]
                    for exempt in ([], ["throttle"]):
                        bad, noise, got = summary.telemetry(mine, 6, {PRINCIPAL: 104}, exempt)
                        self.assertEqual(bad, [])
                        said = [w for w in noise if w.startswith("throttle")]
                        if "failed" in rec:
                            self.assertTrue(said and said[0].startswith("throttle counters not read"), noise)
                        elif "absent" in rec:
                            self.assertEqual(bool(said), not exempt, noise)
                        else:
                            self.assertEqual((said, got.get("throttle")), ([], rec))
        finally:
            collector.ROOT = "/"

    def test_a_sensor_directory_that_cannot_be_read_fails_discovery(self):
        # Shady's reproduction: a second "Package id 0" sensor, then its
        # hwmon directory an ordinary file: which was it? Failed, never
        # the first sensor's reading. And its hwmon base a file, a hwmon
        # listed then gone: each a discovery that failed.
        machine(self.root)
        put(self.root, "/sys/class/hwmon/hwmon3/temp1_label", "Package id 0\n")
        put(self.root, "/sys/class/hwmon/hwmon3/temp1_input", "40000\n")
        collector.ROOT = self.root
        real = os.listdir
        try:
            self.assertEqual(collector.Cpu(6).temps()[0].failed, "Package id 0: 2 sensors")
            shutil.rmtree(os.path.join(self.root, "sys/class/hwmon/hwmon3"))
            put(self.root, "/sys/class/hwmon/hwmon3", "not a directory\n")
            pkg, core = collector.Cpu(6).temps()
            self.assertIsNone(pkg.value, pkg)
            self.assertIn("/sys/class/hwmon/hwmon3: Not a directory", pkg.failed)
            self.assertIsNone(core.value, core)
            self.assertTrue(core.failed, core)
            # Listed, then gone before it's read: it might have been the
            # sensor. Failed, deliberately.
            os.remove(os.path.join(self.root, "sys/class/hwmon/hwmon3"))
            base = os.path.join(self.root, "sys/class/hwmon")
            collector.os.listdir = lambda d: ["hwmon2", "hwmon9"] if d == base else real(d)
            pkg, _ = collector.Cpu(6).temps()
            self.assertIn("/sys/class/hwmon/hwmon9", pkg.failed or "", pkg)
            collector.os.listdir = real
            # The base itself a file: not absent, failed.
            shutil.rmtree(base)
            put(self.root, "/sys/class/hwmon", "x\n")
            pkg, _ = collector.Cpu(6).temps()
            self.assertIn("/sys/class/hwmon: Not a directory", pkg.failed or "", pkg)
        finally:
            collector.os.listdir, collector.ROOT = real, "/"
        # A whole watch with the file where hwmon3 was: every sample failed.
        shutil.rmtree(self.root)
        os.makedirs(self.root)
        machine(self.root)
        put(self.root, "/sys/class/hwmon/hwmon3", "not a directory\n")
        lines = watch(self.root)
        run = record(lines, "ENV-RUN")
        self.assertEqual((run["temp_pkg"]["n"], run["temp_pkg"]["failed"]), (0, run["samples"]))
        self.assertTrue(any(w.startswith("temp_pkg not read") for w in judged(lines)), judged(lines))

    def test_a_path_through_a_file_is_a_failed_read(self):
        # A directory of the path a file (ENOTDIR): something's there and
        # it isn't what it should be. Failed, never absent.
        machine(self.root)
        c = os.path.join(self.root, "sys/devices/system/cpu/cpu6")
        shutil.rmtree(os.path.join(c, "cpufreq"))
        put(self.root, "/sys/devices/system/cpu/cpu6/cpufreq", "x\n")
        collector.ROOT = self.root
        try:
            g = collector.Cpu(6).freq()
            self.assertEqual((g.value, g.absent), (None, None), g)
            self.assertIn("Not a directory", g.failed)
            st = collector.Cpu(6).static()
            self.assertIn("governor", st["failed"])
        finally:
            collector.ROOT = "/"

    def test_a_sibling_it_cannot_read_is_unavailable(self):
        machine(self.root)
        put(self.root, "/sys/devices/system/cpu/cpu6/topology/thread_siblings_list", "6\n")
        lines = watch(self.root)
        n = record(lines, "ENV-RUN")["samples"]
        self.assertEqual(record(lines, "ENV-RUN")["sibling_busy"], {"n": 0, "absent": n, "absent_why": "no SMT sibling", "failed": 0, "why": None})
        why = judged(lines)
        self.assertIn("sibling not there", why)
        self.assertIn(f"sibling_busy not there in {n} of {n} samples (no SMT sibling)", why)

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
