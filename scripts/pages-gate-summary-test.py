#!/usr/bin/env python3
"""Tests of scripts/pages-gate-summary.py on made-up runs: a whole campaign
within its budgets passes, and every way a run can fail to execute, be
valid or be complete, or a budget can fail (at its max, not only its
p99), keeps it from passing: a population a budget needs missing or not
what it must be, an update's step without fresh work, telemetry absent,
unavailable or a bare footer. Every population is reported, a slow one
seen, and the paired comparisons take the run as their unit.

usage: python3 scripts/pages-gate-summary-test.py
"""

import contextlib
import importlib.util
import io
import json
import os
import re
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True  # no __pycache__ beside the scripts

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
    "env": {"watch": "env", "cpu": 6},
}
MS = 1_000_000
REUSE_APP = "app1/pane0/uncached0/live0/page0"
FRESH = "app0/pane0/uncached0/live0/page1"


def frame(text, proc, drive, win, i, step, port, total=100_000, draw=3 * MS, renders=REUSE_APP, app=MS, n=0):
    views = total * 4 // 5 if port != "none" else 0
    pt, pv = (str(total), str(views)) if port != "none" else ("-", "-")
    return f"{proc}|FRAME|{text}|{drive}|{win}|{i}|{step}|{n}|page|{renders}|{port}|{draw}|100000|{draw // 2}|{draw // 4}|100000|{pt}|{pv}|{app}|200000"


def rows(proc="step2_real_text", cold_n=12, text="real-text", draw=None):
    """A whole, passing run's rows: every population, step and trial.
    `draw`: (drive, window, i) -> that draw's time, where given."""
    out = []
    t = lambda drive, win, i: (draw or {}).get((drive, win, i), 3 * MS)
    for drive, (steps, wins, need) in summary.DRIVES.items():
        for win in wins:
            i = 0
            for n in range(steps):
                if drive == "i5" and win == "usage":
                    fs = [dict(port="none", app=MS)]
                elif need == "fresh page work":
                    # A fresh draw a step; a resize's step replays one after it.
                    fs = [dict(port="fresh", total=2 * MS, renders=FRESH)] + ([dict(port="reuse")] if drive == "resize" else [])
                else:
                    fs = [dict(port="reuse", renders="app0/pane0/uncached0/live0/page0" if drive == "beat" else REUSE_APP, app=MS + 10_000)]
                for kw in fs:
                    out.append(frame(text, proc, drive, win, i, drive, n=n, draw=t(drive, win, i), **kw))
                    i += 1
            out.append(f"{proc}|STEPS|{text}|{drive}|{win}|{drive}|{i}")
    for win in ("layered", "unlayered"):
        i = 0
        for n in range(summary.TRIPS):
            for step, port in (("usage:switch", "none"), ("usage:next", "none"), ("page:switch", "reuse"), ("page:next", "reuse")):
                out.append(frame(text, proc, "trip", win, i, step, port, n=n, draw=t("trip", win, i)))
                i += 1
            # The round trip's ledger: each step's draws, a zero too.
            for step in summary.TRIP:
                out.append(f"{proc}|TRIAL|{text}|trip|{win}|{n}|{step}|{0 if step == 'page:clock' else 1}")
        for step in summary.TRIP:
            out.append(f"{proc}|STEPS|{text}|trip|{win}|{step}|{0 if step == 'page:clock' else summary.TRIPS}")
    for kind, procs in (("first_new", [proc]), ("first_same", [proc]), ("first_cold", [f"cold{k}" for k in range(1, cold_n + 1)])):
        for p in procs:
            trials = 1 if kind == "first_cold" else summary.FIRST_TRIALS
            i = 0
            for n in range(trials):
                out.append(frame(text, p, kind, "-", i, "first:open", "fresh", total=2_500_000, renders=FRESH, n=n, draw=t(kind, p, i)))
                out.append(frame(text, p, kind, "-", i + 1, "first:open", "reuse", n=n, draw=t(kind, p, i + 1)))
                out.append(frame(text, p, kind, "-", i + 2, "first:next", "reuse", n=n, draw=t(kind, p, i + 2)))
                i += 3
                out += [f"{p}|TRIAL|{text}|{kind}|-|{n}|first:open|2", f"{p}|TRIAL|{text}|{kind}|-|{n}|first:next|1", f"{p}|TRIAL|{text}|{kind}|-|{n}|first:clock|0"]
                out.append(f"{p}|FIRST|{text}|{kind}|{n}|300000|20000|9000000")
            out += [f"{p}|STEPS|{text}|{kind}|-|first:open|{2 * trials}", f"{p}|STEPS|{text}|{kind}|-|first:next|{trials}", f"{p}|STEPS|{text}|{kind}|-|first:clock|0"]
    return out


STATIC = {"cpu": 6, "governor": "powersave", "epp": "balance_performance", "no_turbo": "0", "sibling": 7, "max_ghz": 4.6, "online": "0-11"}
PROCS = ["step2_real_text"] + [f"cold{k}" for k in range(1, 13)]
ENVRUN = {
    "samples": 90,
    "freq": {"n": 90, "min": 4.4, "median": 4.6, "max": 4.6},
    "sibling_busy": {"n": 90, "max": 3.0, "mean": 0.5},
    "temp_pkg": {"n": 90, "max": 61.0},
    "temp_core": {"n": 90, "max": 58.0},
    "throttle": {"core": 0, "package": 0},
    "affinity": {"tick": 0.1, "ticks": 1800, "between": 13, "starting": 2, "by_process": {name: {"pid": 1000 + k, "n": 1600 if k == 0 else 15, "cpus": {"6": 1600 if k == 0 else 15}} for k, name in enumerate(PROCS)}},
}


def seen(**by):
    """ENVRUN's affinity with processes' looks replaced (None: not seen)."""
    a = json.loads(json.dumps(ENVRUN["affinity"]))
    for name, cpus in by.items():
        if cpus is None:
            del a["by_process"][name]
        else:
            a["by_process"][name] = {"pid": 2000, "n": sum(cpus.values()), "cpus": cpus}
    return dict(ENVRUN, affinity=a)


def env_log(run=None, static=None, end=True):
    """The env watcher's log (scripts/measure-env.py's records)."""
    st = json.dumps(STATIC if static is None else static)
    out = [f"ENV-STATIC start {st}", f"ENV-RUN {json.dumps(ENVRUN if run is None else run)}"]
    if end:
        out.append(f"ENV-STATIC end {st}")
    return "\n".join(out + [f"WATCH-END env samples {(ENVRUN if run is None else run).get('samples')}"]) + "\n"


def make(root, name, order="A", started="2027-01-01T03:00:00", sha=SHA, cold_n=12, quiet="WATCH-END other-max rustc 4.0%; load-end 0.40; samples 90", env=True, lines=None, ok=True):
    d = os.path.join(root, name)
    os.makedirs(d)
    procs = [{"name": "step2_real_text", "test": TEST, "ok": ok}] + [{"name": f"cold{k}", "test": COLD, "ok": True} for k in range(1, cold_n + 1)]
    watchers = [{"name": "quiet", "log": "watch-quiet.log", "ok": True}]
    with open(os.path.join(d, "watch-quiet.log"), "w") as f:
        f.write(f"sample\n{quiet}\n" if quiet else "")
    if env:
        watchers.append({"name": "env", "log": "watch-env.log", "ok": True})
        with open(os.path.join(d, "watch-env.log"), "w") as f:
            f.write(env_log() if env is True else env)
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


def edit(lines, match, **kw):
    """Every FRAME row `match` (its fields) accepts, rewritten with `kw`."""
    out = []
    for line in lines:
        p = line.split("|")
        if p[1] == "FRAME":
            d = dict(zip(["proc", "tag", "text", "drive", "win"] + summary.FIELDS, p))
            if match(d):
                d.update({k: str(v) for k, v in kw.items()})
                line = "|".join(d[k] for k in ["proc", "tag", "text", "drive", "win"] + summary.FIELDS)
        out.append(line)
    return out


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

    def five(self, at=None, name="r"):
        """Five runs in the manifest's order; `at`: run index -> make()'s overrides."""
        at = at or {}
        dirs = []
        for k, order in enumerate(MANIFEST["order"]):
            kw = dict(order=order, started=f"2027-01-01T0{k}:00:00")
            kw.update(at.get(k, {}))
            dirs.append(make(self.root, f"{name}{k}", **kw))
        return dirs

    def one(self, d):
        return summary.Run(d, summary.load_manifest(self.manifest))

    def test_a_whole_campaign_within_its_budgets_passes(self):
        # A process's name may hold a space.
        code, out = self.judge(self.five({0: {"quiet": "WATCH-END other-max Web Content(12) 3.0%; load-end 0.40; samples 90"}}))
        self.assertEqual(code, 0, out)
        # A PASS is the gated rows', said so.
        self.assertIn("**Campaign: PASS: the gated rows (I5, I6, F6) in every run; F13 and the comparisons are reported, not gated. Not an approval of the product's whole performance**", out)

    def test_one_quiet_run_with_one_row_p99_3_max_8_fails(self):
        # Shady's example: a nominally quiet run holding only the value
        # drive's fresh frames, 350 of them, p99 3 ms, max 8 ms.
        lines = [frame("real-text", "step2_real_text", "value", "layered", i, "value", "fresh", total=(8 * MS if i == 0 else 3 * MS if i < 5 else 2 * MS), renders=FRESH, n=i) for i in range(350)]
        d = make(self.root, "one", lines=lines)
        code, out = self.judge([d])
        self.assertEqual(code, 1, out)
        self.assertIn("**Campaign: FAIL**", out)
        self.assertIn("F6 port fresh value (layered) max 8.000", out)
        self.assertIn("0 valid, complete runs, not the manifest's 5", out)
        self.assertTrue(self.one(d).data_why, "and it is incomplete")

    def test_an_8_ms_fresh_frame_behind_a_small_p99_fails(self):
        lines = edit(rows(), lambda d: d["drive"] == "value" and d["win"] == "layered" and d["i"] == "10", port_total=8 * MS, port_views=MS)
        code, out = self.judge(self.five({2: {"lines": lines}}))
        self.assertEqual(code, 1, out)
        self.assertIn("r2: F6 port fresh value (layered) max 8.000", out)

    def test_an_i6_max_over_its_budget_fails_though_its_p99_holds(self):
        lines = edit(rows(), lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "7", port_total=400_000)
        code, out = self.judge(self.five({0: {"lines": lines}}))
        self.assertEqual(code, 1, out)
        self.assertIn("r0: I6 port reuse stream (layered) max 0.400", out)

    # ── S3b-P2-1: a population a budget needs, missing, is not a pass ──

    def test_an_update_drive_without_fresh_work_is_incomplete(self):
        # Shady's reproduction 1: every value, scroll and resize draw
        # reused the page, no page view rendered; every frame number and
        # step count intact.
        lines = edit(rows(), lambda d: d["drive"] in ("value", "scroll", "resize"), port="reuse", renders=REUSE_APP, port_total=100_000, port_views=80_000)
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.assertNotIn("PASS", out)
        r = self.one(make(self.root, "x", lines=lines))
        for drive, steps in (("value", 350), ("scroll", 350), ("resize", 100)):
            self.assertIn(f"{drive}/layered: {steps} of {steps} steps without fresh page work (step 0 the first)", r.data_why)
            self.assertIn(f"F6 port fresh {drive} (layered) max: no draws to judge", r.data_why)
        self.assertIn("| F6 port fresh value (layered) max | 4.0 | – | – | – | – | – | **no draws** in r0, r1, r2, r3, r4 |", out)

    def test_one_update_step_without_fresh_work_is_incomplete(self):
        # Plenty of fresh draws, but step 17 of the scroll only replayed.
        lines = edit(rows(), lambda d: d["drive"] == "scroll" and d["win"] == "unlayered" and d["n"] == "17", port="reuse", renders=REUSE_APP)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(r.data_why, ["scroll/unlayered: 1 of 350 steps without fresh page work (step 17 the first)"])

    def test_a_fresh_port_without_a_page_view_rendered_is_not_fresh_work(self):
        # The port says fresh, but no page view rendered in its draw.
        lines = edit(rows(), lambda d: d["drive"] == "resize" and d["win"] == "layered" and d["n"] == "9" and d["port"] == "fresh", renders=REUSE_APP)
        lines = edit(lines, lambda d: d["drive"] == "first_new" and d["n"] == "2" and d["port"] == "fresh", renders=REUSE_APP)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(
            r.data_why,
            [
                "resize/layered: 1 of 100 steps without fresh page work (step 9 the first)",
                "first_new: 19 of 20 trials with one fresh first:open draw (trial 2 not)",
            ],
        )

    def test_an_update_step_that_also_replays_is_whole(self):
        # A step may add replayed draws (a resize's does): every step of
        # value gets one more, reused, after its fresh one.
        base = rows()
        lines, i = [], 0
        for line in base:
            p = line.split("|")
            if p[1] == "FRAME" and p[3] == "value" and p[4] == "layered":
                lines.append(frame("real-text", p[0], "value", "layered", i, "value", "fresh", total=2 * MS, renders=FRESH, n=int(p[7])))
                lines.append(frame("real-text", p[0], "value", "layered", i + 1, "value", "reuse", n=int(p[7])))
                i += 2
            elif p[1] == "STEPS" and p[3] == "value" and p[4] == "layered":
                lines.append(f"{p[0]}|STEPS|real-text|value|layered|value|{i}")
            else:
                lines.append(line)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(r.data_why, [])

    def test_populations_without_their_reused_port_are_incomplete(self):
        # Shady's reproduction 2: no reused port in stream, app, beat and
        # I5's page, I5's app flags off; frame and step counts intact.
        lines = edit(rows(), lambda d: d["drive"] in ("stream", "app", "beat") or (d["drive"] == "i5" and d["win"] == "page"), port="none", port_total="-", port_views="-")
        lines = edit(lines, lambda d: d["drive"] == "i5", renders="app0/pane0/uncached0/live0/page0")
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        r = self.one(make(self.root, "x", lines=lines))
        for row in ("I5 port own work (i5 page) p99", "I5 AppView page - Usage p50", "I6 port reuse stream (layered) max", "I6 port reuse i5 (page) p99"):
            self.assertIn(f"{row}: no draws to judge", r.data_why)
        self.assertIn("stream/layered: 550 draws not reused, the app rendered (draw 0: port none, app1/pane0/uncached0/live0/page0)", r.data_why)
        self.assertIn("i5/usage: 550 draws not no port, the app rendered (draw 0: port none, app0/pane0/uncached0/live0/page0)", r.data_why)

    def test_a_missing_step_is_caught(self):
        # A stream step that drew nothing: its draws renumbered, the
        # count right, step 40 absent.
        base = rows()
        lines, i = [], 0
        for line in base:
            p = line.split("|")
            if p[1] == "FRAME" and p[3] == "stream" and p[4] == "empty":
                if p[7] == "40":
                    continue
                p[5] = str(i)
                i += 1
                line = "|".join(p)
            elif p[1] == "STEPS" and p[3] == "stream" and p[4] == "empty":
                line = f"{p[0]}|STEPS|real-text|stream|empty|stream|549"
            lines.append(line)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertIn("stream/empty: 549 draws, not 550 or more", r.data_why)
        self.assertIn("stream/empty: 1 of 550 steps without a draw (step 40 the first)", r.data_why)

    def test_a_first_show_without_its_fresh_draw_is_caught(self):
        lines = edit(rows(), lambda d: d["proc"] == "cold3" and d["step"] == "first:open", port="reuse", renders=REUSE_APP)
        lines = edit(lines, lambda d: d["drive"] == "first_same" and d["n"] == "4" and d["step"] == "first:open", port="reuse", renders=REUSE_APP)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertIn("cold3: 0 of 1 trials with one fresh first:open draw (trial 0 not)", r.data_why)
        self.assertIn("first_same: 19 of 20 trials with one fresh first:open draw (trial 4 not)", r.data_why)

    def test_a_malformed_frame_is_caught(self):
        cases = {
            "a fresh port without its times": dict(port_total="-", port_views="-"),
            "a port's views over its total": dict(port_views=5 * MS),
            "renders not a draw's": dict(renders="app1/page0"),
            "a port that is no port": dict(port="stale"),
            "no step number": dict(n="x"),
        }
        for what, kw in cases.items():
            with self.subTest(what):
                lines = edit(rows(), lambda d: d["drive"] == "value" and d["win"] == "layered" and d["i"] == "3", **kw)
                r = self.one(make(self.root, f"m-{what}".replace(" ", "-").replace("'", ""), lines=lines))
                self.assertTrue(any(w.startswith("a malformed FRAME row") for w in r.data_why), r.data_why)

    def test_an_over_budget_frame_fails_an_incomplete_campaign(self):
        # Incomplete (a population gone) does not hide a budget failed.
        lines = [l for l in rows() if "|scroll|unlayered|" not in l]
        lines = edit(lines, lambda d: d["drive"] == "resize" and d["win"] == "layered" and d["i"] == "4", port_total=9 * MS, port_views=MS)
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 1, out)
        self.assertIn("r0: F6 port fresh resize (layered) max 9.000 ms (limit 4.0)", out)

    # ── S3b-P2-2: the machine's telemetry, not a footer ──

    def telemetry_says(self, env, says, manifest=None):
        d = make(self.root, f"t{len(os.listdir(self.root))}", env=env)
        r = summary.Run(d, summary.load_manifest(manifest or self.manifest))
        self.assertFalse(r.valid(), r.env_why)
        self.assertIn(f"machine telemetry: {says}", r.env_why)

    def test_a_bare_watch_end_is_not_telemetry(self):
        # Shady's example: the env log just `WATCH-END`.
        code, out = self.judge(self.five({k: {"env": "WATCH-END\n"} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.assertNotIn("PASS", out)
        self.telemetry_says("WATCH-END\n", "no ENV-RUN record")
        self.telemetry_says("WATCH-END env samples 90\n", "static facts at no point, not the watcher's start and end")

    def test_zero_samples_are_not_telemetry(self):
        self.telemetry_says(env_log(dict(ENVRUN, samples=0)), "0 samples, not one or more")

    def test_a_missing_field_is_not_telemetry(self):
        self.telemetry_says(env_log({k: v for k, v in ENVRUN.items() if k != "temp_core"}), "temp_core unavailable")
        self.telemetry_says(env_log(static={k: v for k, v in STATIC.items() if k != "epp"}), "epp unavailable (start)")
        self.telemetry_says(env_log({k: v for k, v in ENVRUN.items() if k != "throttle"}), "throttle counters unavailable")
        self.telemetry_says(env_log(end=False), "static facts at ['start'], not the watcher's start and end")

    def test_an_unavailable_source_is_not_a_zero(self):
        # What measure-env.py writes for a sensor it can't read.
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg={"n": 0, "unavailable": "no Package id 0 sensor"})), "temp_pkg unavailable (no Package id 0 sensor)")
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 88, "min": 4.4, "median": 4.6, "max": 4.6})), "freq unavailable in 2 of 90 samples")
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"unavailable": "no thermal_throttle counters"})), "throttle counters unavailable (no thermal_throttle counters)")
        self.telemetry_says(env_log(static=dict(STATIC, governor=None)), "governor unavailable (start)")

    # ── S3c-P2-1: each measured process's affinity, by its name ──

    def test_a_measured_process_off_the_cpu_is_caught(self):
        self.telemetry_says(env_log(seen(step2_real_text={"3": 1600})), "step2_real_text seen on cpus ['3'] in 1600 of 1600 looks, not on cpu6 alone")
        # One cold process unpinned among twelve pinned.
        self.telemetry_says(env_log(seen(cold7={"6": 10, "0-11": 5})), "cold7 seen on cpus ['0-11'] in 5 of 15 looks, not on cpu6 alone")

    def test_a_measured_process_never_seen_is_caught(self):
        self.telemetry_says(env_log(seen(cold12=None)), "cold12 never seen running")
        self.telemetry_says(env_log(seen(cold12={})), "cold12 never seen running")

    def test_a_process_the_run_did_not_run_is_caught(self):
        self.telemetry_says(env_log(seen(cold13={"6": 4})), "cold13: a process the run did not run")

    def test_affinity_without_the_runners_ledger_is_caught(self):
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"unavailable": "no --active ledger (MEASURE_ACTIVE)"})), "affinity unavailable (no --active ledger (MEASURE_ACTIVE))")
        # Step 3c's shape (any pinned descendant) is no longer affinity.
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"n": 85, "cpus": {"6": 85}})), "affinity unavailable")
        # Its looks without their counts: not a record.
        bare = {"by_process": ENVRUN["affinity"]["by_process"]}
        self.telemetry_says(env_log(dict(ENVRUN, affinity=bare)), "affinity unavailable")

    def test_a_manifest_without_its_cpu_is_refused(self):
        m = dict(MANIFEST, env={"watch": "env"})
        path = os.path.join(self.root, "nocpu.json")
        with open(path, "w") as f:
            json.dump(m, f)
        code, out = self.judge([], manifest=path)
        self.assertEqual(code, 2, out)
        self.assertIn("the manifest's env has no cpu", out)

    # ── S3c-P2-2: every field the telemetry promises, checked ──

    def test_a_static_fact_missing_is_caught(self):
        # Shady's reproduction: sibling gone from both static records.
        log = env_log(static={k: v for k, v in STATIC.items() if k != "sibling"})
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.telemetry_says(log, "sibling unavailable (start)")
        self.telemetry_says(env_log(static={k: v for k, v in STATIC.items() if k != "online"}), "online unavailable (end)")
        self.telemetry_says(env_log(static={k: v for k, v in STATIC.items() if k != "max_ghz"}), "max_ghz unavailable (start)")

    def test_static_facts_changed_or_another_cpu_are_caught(self):
        # Shady's reproduction: the end's cpu 0, sibling 1, online 0-3.
        st = json.dumps(STATIC)
        log = env_log().replace(f"ENV-STATIC end {st}", f"ENV-STATIC end {json.dumps(dict(STATIC, cpu=0, sibling=1, online='0-3'))}")
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        for says in ("the CPU watched 0, not the manifest's cpu6 (end)", "sibling changed during the run (7 to 1)", "online changed during the run (0-11 to 0-3)"):
            self.telemetry_says(log, says)
        # Bound to the manifest's CPU, not to the record's own first word.
        both = env_log(static=dict(STATIC, cpu=2))
        self.telemetry_says(both, "the CPU watched 2, not the manifest's cpu6 (start)")

    def test_a_reading_missing_a_field_or_not_finite_is_caught(self):
        # Shady's reproduction: sibling_busy's mean gone, temp_core's max NaN.
        run = json.loads(json.dumps(ENVRUN))
        del run["sibling_busy"]["mean"]
        run["temp_core"]["max"] = float("nan")
        log = env_log(run)
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.telemetry_says(log, "sibling_busy not a reading: mean None, max 3.0")
        self.telemetry_says(log, "temp_core not a reading: max nan")

    def test_a_frequency_without_its_median_is_invalid_not_a_crash(self):
        # Shady's reproduction: main() raised KeyError: 'median'.
        run = json.loads(json.dumps(ENVRUN))
        del run["freq"]["median"]
        log = env_log(run)
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.telemetry_says(log, "freq not a reading: min 4.4, median None, max 4.6")

    def test_readings_out_of_order_or_range_are_caught(self):
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 90, "min": 4.6, "median": 4.5, "max": 4.4})), "freq not a reading: min 4.6, median 4.5, max 4.4")
        self.telemetry_says(env_log(dict(ENVRUN, sibling_busy={"n": 90, "max": 130.0, "mean": 2.0})), "sibling_busy not a reading: mean 2.0, max 130.0")
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg={"n": 90, "max": float("inf")})), "temp_pkg not a reading: max inf")
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 90, "min": 4.4, "median": 4.6, "max": float("inf")})), "freq not a reading: min 4.4, median 4.6, max inf")
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 80, "min": 4.4, "median": 4.6, "max": 4.6})), "freq unavailable in 10 of 90 samples")
        self.telemetry_says(env_log().replace("ENV-RUN {", "ENV-RUN {,"), "a malformed ENV-RUN record")
        self.telemetry_says(re.sub(r"(?m)^ENV-RUN .*$", "ENV-RUN [1, 2]", env_log()), "a malformed ENV-RUN record")
        self.telemetry_says(re.sub(r"(?m)^ENV-STATIC end .*$", "ENV-STATIC end null", env_log()), "a malformed ENV-STATIC end record")
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"core": -1, "package": 0})), "throttle counters unavailable")
        self.telemetry_says(env_log(dict(ENVRUN, samples=True)), "True samples, not one or more")
        self.telemetry_says(env_log(static=dict(STATIC, no_turbo="maybe")), "no_turbo not a reading: 'maybe' (start)")

    def test_a_governor_changed_during_the_run_is_caught(self):
        st = json.dumps(STATIC)
        log = env_log().replace(f"ENV-STATIC end {st}", f"ENV-STATIC end {json.dumps(dict(STATIC, governor='performance'))}")
        self.telemetry_says(log, "governor changed during the run (powersave to performance)")

    def test_a_source_the_manifest_exempts_may_be_unavailable(self):
        # A host without a core sensor: the manifest says so before the
        # first run (a prospective exception), and the report prints it.
        m = dict(MANIFEST, env={"watch": "env", "cpu": 6, "exempt": ["temp_core"]})
        path = os.path.join(self.root, "exempt.json")
        with open(path, "w") as f:
            json.dump(m, f)
        log = env_log(dict(ENVRUN, temp_core={"n": 0, "unavailable": "no Core 3 sensor"}))
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}), manifest=path)
        self.assertEqual(code, 0, out)
        self.assertIn("Telemetry sources exempt by the manifest (a prospective exception): temp_core.", out)
        # Only that one.
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg={"n": 0, "unavailable": "x"})), "temp_pkg unavailable (x)", manifest=path)

    def test_a_quiet_watcher_without_a_sample_is_caught(self):
        r = self.one(make(self.root, "x", quiet="WATCH-END other-max none(0) 0.0%; load-end 0.40; samples 0"))
        self.assertIn("the quiet watcher took no sample", r.env_why)
        r = self.one(make(self.root, "y", quiet="WATCH-END other-max none(0) 0.0%; load-end 0.40"))
        self.assertFalse(r.valid())

    # ── S3b-P2-3: every population reported ──

    def test_a_slow_cold_continuation_is_reported(self):
        # Shady's example: the twelve cold processes' first:next at 50 ms.
        lines = edit(rows(), lambda d: d["drive"] == "first_cold" and d["step"] == "first:next", draw=50 * MS)
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 0, out)  # F13 is reported, not gated
        self.assertIn("| first_cold first:next (the cold processes pooled) | " + " | ".join(["50.000 / 50.000 (12)"] * 5) + " | over: p99 50.000, max 50.000 |", out)

    def test_a_slow_i5_frame_is_reported(self):
        lines = rows(draw={("i5", "page", 300): 40 * MS})
        code, out = self.judge(self.five({1: {"lines": lines}}))
        self.assertEqual(code, 0, out)
        self.assertIn("| i5 (page) | 3.000 / 3.000 (550) | 3.000 / 40.000 (550) | 3.000 / 3.000 (550) | 3.000 / 3.000 (550) | 3.000 / 3.000 (550) | over: p99 3.000, max 40.000 |", out)

    def test_every_population_and_step_is_reported_a_step_without_draws_said_so(self):
        code, out = self.judge(self.five())
        self.assertEqual(code, 0, out)
        self.assertIn("| trip (layered) page:clock | " + " | ".join(["0 draws"] * 5) + " | no draws |", out)
        for name in ["i5 (usage)", "stream (empty)", "value (unlayered)", "trip (unlayered) usage:next", "first_same first:next", "first_cold first:open (the cold processes pooled)"]:
            self.assertIn(f"| {name} | 3.000 / 3.000 (", out)

    def test_the_paired_comparisons_take_the_run_as_their_unit(self):
        # The unlayered value 1 ms slower in each run, 3 ms in run r3.
        dirs = []
        for k, order in enumerate(MANIFEST["order"]):
            slower = 3 * MS if k == 3 else MS
            lines = edit(rows(), lambda d: d["drive"] == "value" and d["win"] == "unlayered", port_total=2 * MS + slower, port_views=MS)
            dirs.append(make(self.root, f"r{k}", order=order, started=f"2027-01-01T0{k}:00:00", lines=lines))
        code, out = self.judge(dirs)
        self.assertEqual(code, 0, out)
        self.assertIn("| value: layered - unlayered, port fresh p50 | -1.000 | -1.000 | -1.000 | -3.000 | -1.000 | -1.000 | -3.000 | -1.000 |", out)
        for name in ("stream: dense - empty, port reuse p99", "i5: page - Usage, AppView p50", "beat: layered - unlayered, draw p99", "resize: layered - unlayered, port fresh p99"):
            self.assertIn(f"| {name} | ", out)

    # ── S3c-P2-3: every trial's every step in a ledger; nothing undeclared ──

    def test_a_continuation_missing_is_caught(self):
        # Shady's reproduction 1: trial 17's first_same first:next draw
        # gone, the population renumbered, STEPS 20 -> 19. The trial's
        # ledger row says it drew once.
        base = rows()
        lines, i = [], 0
        for line in base:
            p = line.split("|")
            if p[1] == "FRAME" and p[3] == "first_same":
                if p[6] == "first:next" and p[7] == "17":
                    continue
                p[5] = str(i)
                i += 1
                line = "|".join(p)
            elif p[1] == "STEPS" and p[3] == "first_same" and p[5] == "first:next":
                line = f"{p[0]}|STEPS|real-text|first_same|-|first:next|19"
            lines.append(line)
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.assertNotIn("PASS", out)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(r.data_why, ["step2_real_text first_same/- trial 17 first:next: its ledger says 1 draws, 0 FRAME rows"])
        # Its ledger row gone too: the step not recorded at all.
        gone = [l for l in lines if l != "step2_real_text|TRIAL|real-text|first_same|-|17|first:next|1"]
        r = self.one(make(self.root, "y", lines=gone))
        self.assertEqual(r.data_why, ["step2_real_text first_same/- trial 17 first:next: no ledger row"])
        # Said as an explicit zero, it is a legitimate continuation that drew nothing.
        zero = [l.replace("|first_same|-|17|first:next|1", "|first_same|-|17|first:next|0") for l in lines]
        self.assertEqual(self.one(make(self.root, "z", lines=zero)).data_why, [])

    def test_continuations_in_trials_not_declared_are_caught(self):
        # Shady's reproduction 2: every first_same first:next draw in trial 999.
        lines = edit(rows(), lambda d: d["drive"] == "first_same" and d["step"] == "first:next", n=999)
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertIn("step2_real_text first_same/-: 20 draws in trials not 0..19 (999)", r.data_why)
        self.assertIn("step2_real_text first_same/- trial 0 first:next: its ledger says 1 draws, 0 FRAME rows", r.data_why)

    def test_continuations_out_of_trial_order_are_caught(self):
        # Two first_same trials' draws swapped: every count still the
        # ledger's, the order not.
        same = lambda n: lambda d: d["drive"] == "first_same" and d["n"] == n
        lines = edit(edit(edit(rows(), same("3"), n=99), same("4"), n=3), same("99"), n=4)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(r.data_why, ["step2_real_text first_same/-: trials out of order (draw 12: trial 3 after 4)"])

    def test_a_ledger_row_for_an_undeclared_trial_or_step_is_caught(self):
        lines = rows() + ["step2_real_text|TRIAL|real-text|trip|layered|100|usage:switch|0", "cold3|TRIAL|real-text|first_cold|-|0|first:later|0"]
        r = self.one(make(self.root, "x", lines=lines))
        self.assertIn("step2_real_text trip/layered: a ledger row for trial 100 usage:switch, not a declared trial and step", r.data_why)
        self.assertIn("cold3 first_cold/-: a ledger row for trial 0 first:later, not a declared trial and step", r.data_why)
        twice = rows() + ["step2_real_text|TRIAL|real-text|trip|layered|4|usage:next|1"]
        r = self.one(make(self.root, "y", lines=twice))
        self.assertIn("a TRIAL row twice: 'step2_real_text|TRIAL|real-text|trip|layered|4|usage:next|1'", r.data_why)

    def test_an_undeclared_step_is_caught_and_reported(self):
        # Shady's reproduction 3: each cold first:next draw renamed
        # first:nex at 50 ms; STEPS first:nex 1, first:next 0.
        lines = edit(rows(), lambda d: d["drive"] == "first_cold" and d["step"] == "first:next", step="first:nex", draw=50 * MS)
        out_lines = []
        for line in lines:
            p = line.split("|")
            if p[1] == "STEPS" and p[3] == "first_cold" and p[5] == "first:next":
                out_lines += [f"{p[0]}|STEPS|real-text|first_cold|-|first:nex|1", f"{p[0]}|STEPS|real-text|first_cold|-|first:next|0"]
            else:
                out_lines.append(line)
        code, out = self.judge(self.five({k: {"lines": out_lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.assertNotIn("PASS", out)
        r = self.one(make(self.root, "x", lines=out_lines))
        self.assertIn("cold1 first_cold/-: 1 draws of an undeclared step first:nex", r.data_why)
        self.assertIn("cold1 first_cold/-: a STEPS row for an undeclared step first:nex", r.data_why)
        # The 50 ms draws are in F13, not lost.
        self.assertIn("| first_cold first:nex (the cold processes pooled; undeclared) | " + " | ".join(["50.000 / 50.000 (12)"] * 5) + " | over: p99 50.000, max 50.000 |", out)

    def test_an_undeclared_population_is_caught_and_reported(self):
        lines = rows() + [frame("real-text", "step2_real_text", "stream", "dense", i, "stream", "reuse", n=i, draw=40 * MS) for i in range(3)]
        lines.append("step2_real_text|STEPS|real-text|stream|dense|stream|3")
        r = self.one(make(self.root, "x", lines=lines))
        self.assertIn("step2_real_text stream/dense: an undeclared population (3 draws)", r.data_why)
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.assertIn("| step2_real_text stream (dense) stream (undeclared) | " + " | ".join(["40.000 / 40.000 (3)"] * 5) + " | over: p99 40.000, max 40.000 |", out)
        # In one run only: its row is there, the others' cells 0 draws.
        code, out = self.judge(self.five({2: {"lines": lines}}, name="once"))
        self.assertEqual(code, 3, out)
        self.assertIn("| step2_real_text stream (dense) stream (undeclared) | 0 draws | 0 draws | 40.000 / 40.000 (3) | 0 draws | 0 draws | over: p99 40.000, max 40.000 |", out)

    def test_every_frame_is_in_one_f13_row(self):
        r = self.one(make(self.root, "x"))
        frames = sum(len(fs) for fs in r.frames.values())
        self.assertEqual(sum(v[0] for _, v in r.f13 if v), frames)

    # ── what was there before ──

    def test_four_valid_runs_are_not_a_campaign(self):
        code, out = self.judge(self.five({3: {"quiet": "WATCH-END other-max bun 30.0%; load-end 0.40; samples 90"}}))
        self.assertEqual(code, 3, out)
        self.assertIn("bun at 30%", out)
        self.assertIn("4 valid, complete runs, not the manifest's 5", out)

    def test_a_busy_end_invalidates_a_run(self):
        code, out = self.judge(self.five({1: {"quiet": "WATCH-END other-max x 3.0%; load-end 2.50; samples 90"}}))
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
                d = make(self.root, f"m-{what}".replace(" ", "-").replace("'", ""), lines=lines)
                r = self.one(d)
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
