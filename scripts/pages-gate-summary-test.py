#!/usr/bin/env python3
"""Tests of scripts/pages-gate-summary.py on made-up runs: a whole campaign
within its budgets passes, and every way a run can fail to execute, be
valid or be complete, or a budget can fail (at its max, not only its
p99), keeps it from passing.

usage: python3 scripts/pages-gate-summary-test.py
"""

import contextlib
import importlib.util
import io
import json
import os
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("summary", os.path.join(os.path.dirname(__file__), "pages-gate-summary.py"))
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)

SHA = "ab" * 32
TEST = "test_kit::page_gate_tests::step2_real_text"
COLD = "test_kit::page_gate_tests::step3_first_cold_real_text"
MANIFEST = {
    "policy": "POLICY.md revision 4 (test)",
    "build": "gpui-pre 0.3.x (test)",
    "text": "real-text",
    "runs": 5,
    "order": ["A", "B", "A", "B", "A"],
    "candidate": {"sha256": SHA, "test": TEST, "cold": COLD, "cold_n": 12},
    "quiet": {"watch": "quiet", "other_max_pct": 20, "end_load_max": 2.0},
    "env": {"watch": "env"},
}
MS = 1_000_000


def frame(text, proc, drive, win, i, step, port, total=100_000, draw=3 * MS, renders="app1/pane0/uncached0/live0/page0", app=MS):
    views = total * 4 // 5 if port != "none" else 0
    pt, pv = (str(total), str(views)) if port != "none" else ("-", "-")
    return f"{proc}|FRAME|{text}|{drive}|{win}|{i}|{step}|page|{renders}|{port}|{draw}|100000|{draw // 2}|{draw // 4}|100000|{pt}|{pv}|{app}|200000"


def rows(proc="step2_real_text", cold_n=12, text="real-text"):
    """A whole, passing run's rows: every population, step and trial."""
    out = []
    for drive, (wins, least) in summary.DRIVES.items():
        for win in wins:
            for i in range(least):
                if drive == "i5" and win == "usage":
                    out.append(frame(text, proc, drive, win, i, drive, "none", app=MS))
                elif drive in ("value", "scroll", "resize") and i % 10 == 0:
                    out.append(frame(text, proc, drive, win, i, drive, "fresh", total=2 * MS, renders="app0/pane0/uncached0/live0/page1"))
                else:
                    app = "app0" if drive == "beat" else "app1"
                    out.append(frame(text, proc, drive, win, i, drive, "reuse", renders=f"{app}/pane0/uncached0/live0/page0", app=MS + 10_000))
            out.append(f"{proc}|STEPS|{text}|{drive}|{win}|{drive}|{least}")
    for win in ("layered", "unlayered"):
        i = 0
        for step, least in summary.TRIP.items():
            n = 100 if step != "page:clock" else 0
            for _ in range(n):
                out.append(frame(text, proc, "trip", win, i, step, "reuse" if step.startswith("page") else "none"))
                i += 1
            out.append(f"{proc}|STEPS|{text}|trip|{win}|{step}|{n}")
    for kind, procs in (("first_new", [proc]), ("first_same", [proc]), ("first_cold", [f"cold{k}" for k in range(1, cold_n + 1)])):
        for p in procs:
            trials = 1 if kind == "first_cold" else summary.FIRST_TRIALS
            i = 0
            for t in range(trials):
                out.append(frame(text, p, kind, "-", i, "first:open", "fresh", total=2_500_000))
                out.append(frame(text, p, kind, "-", i + 1, "first:open", "reuse"))
                out.append(frame(text, p, kind, "-", i + 2, "first:next", "reuse"))
                i += 3
                out.append(f"{p}|FIRST|{text}|{kind}|{t}|300000|20000|9000000")
            out += [f"{p}|STEPS|{text}|{kind}|-|first:open|{2 * trials}", f"{p}|STEPS|{text}|{kind}|-|first:next|{trials}", f"{p}|STEPS|{text}|{kind}|-|first:clock|0"]
    return out


def make(root, name, order="A", started="2027-01-01T03:00:00", sha=SHA, cold_n=12, quiet="WATCH-END other-max rustc 4.0%; load-end 0.40", env=True, lines=None, ok=True):
    d = os.path.join(root, name)
    os.makedirs(d)
    procs = [{"name": "step2_real_text", "test": TEST, "ok": ok}] + [{"name": f"cold{k}", "test": COLD, "ok": True} for k in range(1, cold_n + 1)]
    watchers = [{"name": "quiet", "log": "watch-quiet.log", "ok": True}]
    with open(os.path.join(d, "watch-quiet.log"), "w") as f:
        f.write(f"sample\n{quiet}\n" if quiet else "")
    if env:
        watchers.append({"name": "env", "log": "watch-env.log", "ok": True})
        with open(os.path.join(d, "watch-env.log"), "w") as f:
            f.write("WATCH-END freq 4.5/4.6/4.6 GHz; sibling 3%; package 61 C; throttle +0\n")
    run = {
        "ok": ok,
        "why": [] if ok else ["step2_real_text: exit status 101"],
        "started": started,
        "bin": {"sha256": sha},
        "argv": ["measure-run.py", "--env", f"STEP2_FIRST={order}"],
        "processes": procs,
        "watchers": watchers,
    }
    with open(os.path.join(d, "run.json"), "w") as f:
        json.dump(run, f)
    with open(os.path.join(d, "rows.txt"), "w") as f:
        f.write("\n".join(rows(cold_n=cold_n) if lines is None else lines) + "\n")
    return d


class Campaign(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        self.manifest = os.path.join(self.root, "campaign.json")
        with open(self.manifest, "w") as f:
            json.dump(MANIFEST, f)

    def tearDown(self):
        self.tmp.cleanup()

    def judge(self, dirs, manifest=None):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = summary.main(["--manifest", manifest or self.manifest, *dirs])
        return code, out.getvalue()

    def five(self, at=None):
        """Five runs in the manifest's order; `at`: run index -> make()'s overrides."""
        at = at or {}
        dirs = []
        for k, order in enumerate(MANIFEST["order"]):
            kw = dict(order=order, started=f"2027-01-01T0{k}:00:00")
            kw.update(at.get(k, {}))
            dirs.append(make(self.root, f"r{k}", **kw))
        return dirs

    def test_a_whole_campaign_within_its_budgets_passes(self):
        # A process's name may hold a space.
        code, out = self.judge(self.five({0: {"quiet": "WATCH-END other-max Web Content(12) 3.0%; load-end 0.40"}}))
        self.assertEqual(code, 0, out)
        self.assertIn("**Campaign: PASS**", out)

    def test_one_quiet_run_with_one_row_p99_3_max_8_fails(self):
        # Shady's example: a nominally quiet run holding only the value
        # drive's fresh frames, 350 of them, p99 3 ms, max 8 ms.
        lines = [frame("real-text", "step2_real_text", "value", "layered", i, "value", "fresh", total=(8 * MS if i == 0 else 3 * MS if i < 5 else 2 * MS)) for i in range(350)]
        d = make(self.root, "one", lines=lines)
        code, out = self.judge([d])
        self.assertEqual(code, 1, out)
        self.assertIn("**Campaign: FAIL**", out)
        self.assertIn("F6 port fresh value (layered) max 8.000", out)
        self.assertIn("0 valid, complete runs, not the manifest's 5", out)
        r = summary.Run(d, summary.load_manifest(self.manifest))
        self.assertTrue(r.data_why, "and it is incomplete")

    def test_an_8_ms_fresh_frame_behind_a_small_p99_fails(self):
        lines = rows()
        k = next(i for i, l in enumerate(lines) if "|FRAME|real-text|value|layered|10|value|page|" in l)
        lines[k] = frame("real-text", "step2_real_text", "value", "layered", 10, "value", "fresh", total=8 * MS, renders="app0/pane0/uncached0/live0/page1")
        code, out = self.judge(self.five({2: {"lines": lines}}))
        self.assertEqual(code, 1, out)
        self.assertIn("r2: F6 port fresh value (layered) max 8.000", out)

    def test_an_i6_max_over_its_budget_fails_though_its_p99_holds(self):
        lines = rows()
        k = next(i for i, l in enumerate(lines) if "|FRAME|real-text|stream|layered|7|" in l)
        lines[k] = frame("real-text", "step2_real_text", "stream", "layered", 7, "stream", "reuse", total=400_000)
        code, out = self.judge(self.five({0: {"lines": lines}}))
        self.assertEqual(code, 1, out)
        self.assertIn("r0: I6 port reuse stream (layered) max 0.400", out)

    def test_four_valid_runs_are_not_a_campaign(self):
        code, out = self.judge(self.five({3: {"quiet": "WATCH-END other-max bun 30.0%; load-end 0.40"}}))
        self.assertEqual(code, 3, out)
        self.assertIn("bun at 30%", out)
        self.assertIn("4 valid, complete runs, not the manifest's 5", out)

    def test_a_busy_end_invalidates_a_run(self):
        code, out = self.judge(self.five({1: {"quiet": "WATCH-END other-max x 3.0%; load-end 2.50"}}))
        self.assertEqual(code, 3, out)
        self.assertIn("load 2.5 at the end", out)

    def test_no_quiet_watcher_or_telemetry_invalidates_a_run(self):
        code, out = self.judge(self.five({0: {"quiet": None}, 4: {"env": False}}))
        self.assertEqual(code, 3, out)
        self.assertIn("no quiet watcher", out)
        self.assertIn("no machine telemetry", out)

    def test_a_failed_execution_or_another_binary_invalidates_a_run(self):
        code, out = self.judge(self.five({0: {"ok": False}, 1: {"sha": "cd" * 32}}))
        self.assertEqual(code, 3, out)
        self.assertIn("the runner failed it", out)
        self.assertIn("not the manifest's abababababab", out)

    def test_a_missing_cold_process_is_caught(self):
        code, out = self.judge(self.five({2: {"cold_n": 11}}))
        self.assertEqual(code, 3, out)
        self.assertIn("11 cold processes, not 12", out)

    def test_a_missing_trial_population_step_or_draw_is_caught(self):
        base = rows()
        cases = {
            "a first show trial": ([l for l in base if "|FIRST|real-text|first_same|19|" not in l], "first_same: trials"),
            "a population": ([l for l in base if "|scroll|unlayered|" not in l], "scroll/unlayered: 0 draws"),
            "a zero step's record": ([l for l in base if "|STEPS|real-text|trip|layered|page:clock|" not in l], "page:clock: no STEPS row"),
            "a draw": ([l for l in base if "|FRAME|real-text|app|empty|17|" not in l], "app/empty: draws numbered"),
        }
        for what, (lines, says) in cases.items():
            with self.subTest(what):
                d = make(self.root, f"m-{what}".replace(" ", "-"), lines=lines)
                r = summary.Run(d, summary.load_manifest(self.manifest))
                self.assertTrue(any(says in w for w in r.data_why), f"{says!r} in {r.data_why}")
                self.assertFalse(r.ok())

    def test_the_runs_order_is_the_manifests(self):
        code, out = self.judge(self.five({0: {"order": "B"}, 1: {"order": "A"}}))
        self.assertEqual(code, 3, out)
        self.assertIn("not the manifest's ['A', 'B', 'A', 'B', 'A']", out)

    def test_six_valid_runs_are_not_the_manifests_five(self):
        dirs = self.five() + [make(self.root, "r5", order="B", started="2027-01-01T09:00:00")]
        code, out = self.judge(dirs)
        self.assertEqual(code, 3, out)
        self.assertIn("6 valid, complete runs, not the manifest's 5", out)

    def test_a_manifest_without_its_build_is_refused(self):
        m = dict(MANIFEST)
        del m["build"]
        path = os.path.join(self.root, "bad.json")
        with open(path, "w") as f:
            json.dump(m, f)
        code, out = self.judge([], manifest=path)
        self.assertEqual(code, 2, out)
        self.assertIn("no build", out)


if __name__ == "__main__":
    unittest.main()
