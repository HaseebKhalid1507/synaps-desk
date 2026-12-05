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
    "env": {"watch": "env"},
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
                out.append(f"{p}|FIRST|{text}|{kind}|{n}|300000|20000|9000000")
            out += [f"{p}|STEPS|{text}|{kind}|-|first:open|{2 * trials}", f"{p}|STEPS|{text}|{kind}|-|first:next|{trials}", f"{p}|STEPS|{text}|{kind}|-|first:clock|0"]
    return out


STATIC = {"cpu": 6, "governor": "powersave", "epp": "balance_performance", "no_turbo": "0", "sibling": 7}
ENVRUN = {
    "samples": 90,
    "freq": {"n": 90, "min": 4.4, "median": 4.6, "max": 4.6},
    "sibling_busy": {"n": 90, "max": 3.0, "mean": 0.5},
    "temp_pkg": {"n": 90, "max": 61.0},
    "temp_core": {"n": 90, "max": 58.0},
    "throttle": {"core": 0, "package": 0},
    "affinity": {"n": 85, "cpus": {"6": 85}},
}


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

    def five(self, at=None):
        """Five runs in the manifest's order; `at`: run index -> make()'s overrides."""
        at = at or {}
        dirs = []
        for k, order in enumerate(MANIFEST["order"]):
            kw = dict(order=order, started=f"2027-01-01T0{k}:00:00")
            kw.update(at.get(k, {}))
            dirs.append(make(self.root, f"r{k}", **kw))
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

    def test_the_test_process_pinned_elsewhere_or_never_is_caught(self):
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"n": 85, "cpus": {"3": 85}})), "the test process pinned to ['3'], not the watched cpu6")
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"n": 0, "cpus": {}})), "the test process never seen pinned")

    def test_a_governor_changed_during_the_run_is_caught(self):
        st = json.dumps(STATIC)
        log = env_log().replace(f"ENV-STATIC end {st}", f"ENV-STATIC end {json.dumps(dict(STATIC, governor='performance'))}")
        self.telemetry_says(log, "governor changed during the run (powersave to performance)")

    def test_a_source_the_manifest_exempts_may_be_unavailable(self):
        # A host without a core sensor: the manifest says so before the
        # first run (a prospective exception), and the report prints it.
        m = dict(MANIFEST, env={"watch": "env", "exempt": ["temp_core"]})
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
