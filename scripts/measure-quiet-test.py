#!/usr/bin/env python3
"""Tests of scripts/measure-quiet.py on a made-up /proc (MEASURE_ENV_ROOT):
its records are what scripts/pages-gate-summary.py reads, whole (the
quiet watcher's busiest is its samples', the runner and its descendants
excluded, the dashboard excepted; the dashboard's pids each sample), and
a read that fails is said, never skipped (S3e-P2-2, S3e-P2-6).

usage: python3 scripts/measure-quiet-test.py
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
QUIET = os.path.join(here, "measure-quiet.py")
spec = importlib.util.spec_from_file_location("fixture", os.path.join(here, "pages-gate-summary-test.py"))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)
summary = fixture.summary
HZ = os.sysconf("SC_CLK_TCK")


def put(root, path, text):
    p = os.path.join(root, path.lstrip("/"))
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p + ".new", "w") as f:
        f.write(text)
    os.replace(p + ".new", p)


def stat(root, pid, name, ppid, ticks):
    put(root, f"/proc/{pid}/stat", f"{pid} ({name}) S {ppid} 0 0 0 0 0 0 0 0 0 {ticks} 0 0 0 20 0 1 0\n")


class Host:
    """A host: the runner (900) and its test (901, busy), a watcher
    (902), the dashboard (1351837, 3269784) and a stranger (4242), each
    its CPU share a second while it runs."""

    BUSY = {901: 90.0, 1351837: 50.0, 3269784: 10.0, 4242: 15.0}

    def __init__(self, root, load="0.40 0.30 0.20 1/100 1\n"):
        self.root, self.go, self.t0 = root, True, time.monotonic()
        self.procs = {900: ("python3", 1), 901: ("synaps-desktop", 900), 902: ("python3", 900), 1351837: ("bun", 1), 3269784: ("bun", 1), 4242: ("rustc", 1)}
        if load is not None:
            put(root, "/proc/loadavg", load)
        self.tick()
        self.t = threading.Thread(target=self.run)
        self.t.start()

    def tick(self):
        dt = time.monotonic() - self.t0
        for pid, (name, ppid) in list(self.procs.items()):
            stat(self.root, pid, name, ppid, int(self.BUSY.get(pid, 0) / 100 * HZ * dt))

    def run(self):
        while self.go:
            time.sleep(0.01)
            self.tick()

    def stop(self):
        self.go = False
        self.t.join()


def run(root, *args, secs=1.4, during=None):
    stop = os.path.join(root, "stop")
    env = dict(os.environ, MEASURE_ENV_ROOT=root, MEASURE_QUIET_INTERVAL="0.3")
    p = subprocess.Popen([sys.executable, QUIET, args[0], stop, *args[1:]], stdout=subprocess.PIPE, text=True, env=env)
    time.sleep(secs / 2)
    if during:
        during()
    time.sleep(secs / 2)
    with open(stop, "w"):
        pass
    out, _ = p.communicate(timeout=10)
    os.remove(stop)
    assert p.returncode == 0, out
    return out


class Quiet(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def judged(self, log, role):
        """The summary's run with this log as its `role` watcher's: its
        status, its evidence's faults, the host's."""
        d = fixture.make(self.root, f"r{len(os.listdir(self.root))}", **{role: log})
        m = summary.load_manifest(self.manifest())
        r = summary.Run(d, m)
        return r.status(), r.env_why, r.noise_why

    def manifest(self):
        path = os.path.join(self.root, "m.json")
        with open(path, "w") as f:
            json.dump(fixture.MANIFEST, f)
        return path

    def test_the_quiet_watchers_records_are_the_summarys(self):
        host = Host(self.root)
        try:
            log = run(self.root, "watch", "--exclude", "900", "--except", "1351837", "--except", "3269784")
        finally:
            host.stop()
        lines = log.splitlines()
        got, end, bad = summary.records(lines, summary.QUIET_SAMPLE, summary.QUIET_END, "QUIET-SAMPLE", "WATCH-END quiet")
        self.assertEqual(bad, [])
        self.assertGreaterEqual(end["samples"], 3)
        # The runner's test (a descendant) and the dashboard aren't the
        # busiest: the stranger is.
        self.assertEqual((end["most"]["name"], end["most"]["pid"]), ("rustc", 4242))
        self.assertAlmostEqual(end["most"]["pct"], 15.0, delta=4)
        self.assertEqual((end["load_end"], end["exclude"], end["except"], end["failed"]), (0.4, [900], [1351837, 3269784], []))
        self.assertEqual(self.judged(log, "quiet"), ("counted", [], []))

    def test_the_dashboards_records_are_the_summarys(self):
        host = Host(self.root)
        try:
            log = run(self.root, "pids", "1351837", "3269784")
        finally:
            host.stop()
        got, end, bad = summary.records(log.splitlines(), summary.PIDS_SAMPLE, summary.PIDS_END, "PIDS-SAMPLE", "WATCH-END pids")
        self.assertEqual(bad, [])
        self.assertEqual(end["pids"], [1351837, 3269784])
        self.assertEqual(end["most"]["pid"], 1351837)
        self.assertAlmostEqual(end["most"]["pct"], 50.0, delta=15)
        self.assertEqual(self.judged(log, "dash"), ("counted", [], []))

    def test_a_process_that_exits_is_gone_not_a_failure(self):
        host = Host(self.root)
        try:
            log = run(self.root, "watch", "--exclude", "900", "--except", "1351837", "--except", "3269784", during=lambda: (host.procs.pop(4242), os.remove(os.path.join(self.root, "proc/4242/stat"))))
        finally:
            host.stop()
        self.assertTrue(all(json.loads(x.split(" ", 1)[1])["failed"] == [] for x in log.splitlines()[:-1]))
        self.assertEqual(self.judged(log, "quiet")[:2], ("counted", []))

    def test_a_read_that_fails_is_said(self):
        # A process's stat unreadable (a directory where it is), the load
        # unreadable: each said; the run re-taken, never counted.
        host = Host(self.root, load=None)
        os.makedirs(os.path.join(self.root, "proc/loadavg"))
        try:
            def broken():
                host.procs.pop(4242)
                os.remove(os.path.join(self.root, "proc/4242/stat"))
                os.makedirs(os.path.join(self.root, "proc/4242/stat"))

            log = run(self.root, "watch", "--exclude", "900", "--except", "1351837", "--except", "3269784", during=broken)
            dash = run(self.root, "pids", "1351837", "4242")
        finally:
            host.stop()
        end = json.loads(log.splitlines()[-1].split(" ", 2)[2])
        self.assertIsNone(end["load_end"])
        self.assertEqual(end["failed"], ["/proc/loadavg: Is a directory"])
        self.assertTrue(any("/proc/4242/stat: Is a directory" in json.loads(x.split(" ", 1)[1])["failed"] for x in log.splitlines()[:-1]))
        status, bad, noise = self.judged(log, "quiet")
        self.assertEqual((status, bad), ("excused", []))
        self.assertTrue(noise[0].startswith("the quiet watcher's reads failed 2 ways"), noise)
        self.assertTrue(any("/proc/4242/stat: Is a directory" in json.loads(x.split(" ", 1)[1])["failed"] for x in dash.splitlines()[:-1]))

    def test_its_flags(self):
        for argv in (["watch", "/s"], ["watch", "/s", "--exclude", "1", "--exclude", "2"], ["pids", "/s"], ["pids", "/s", "1", "1"], ["pids", "/s", "0"], ["pids", "/s", "x"], ["pids", "/s", "1" * 5000], ["check", "/s"]):
            with self.subTest(argv):
                p = subprocess.run([sys.executable, QUIET, *argv], capture_output=True, text=True)
                self.assertEqual(p.returncode, 2, p.stderr)
                self.assertNotIn("Traceback", p.stderr)


if __name__ == "__main__":
    unittest.main()
