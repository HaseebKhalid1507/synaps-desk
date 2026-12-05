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
import shutil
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
    "watchers": ["quiet", "env"],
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
                # Its draws to rest: the trial's draws summed.
                out.append(f"{p}|FIRST|{text}|{kind}|{n}|300000|20000|{sum(t(kind, p, i - k) for k in (1, 2, 3))}")
            out += [f"{p}|STEPS|{text}|{kind}|-|first:open|{2 * trials}", f"{p}|STEPS|{text}|{kind}|-|first:next|{trials}", f"{p}|STEPS|{text}|{kind}|-|first:clock|0"]
    return out


STATIC = {"cpu": 6, "governor": "powersave", "epp": "balance_performance", "no_turbo": "0", "sibling": 7, "max_ghz": 4.6, "online": "0-11"}
PROCS = ["step2_real_text"] + [f"cold{k}" for k in range(1, 13)]
PID = 1000  # the runner's pids: the principal test's, then each cold process's


def ticked(a):
    """An affinity record's ticks: its gaps and every process's looks."""
    a["ticks"] = a["between"] + a["gone"] + a["starting"] + a["ledger_failed"] + sum(p["n"] for p in a["by_process"].values())
    return a


def envrun(procs=PROCS):
    """measure-env.py's ENV-RUN record of a whole run of `procs`."""
    by = {name: {"pid": PID + k, "n": 1600 if k == 0 else 15, "failed": 0, "why": None, "cpus": {"6": 1600 if k == 0 else 15}} for k, name in enumerate(procs)}
    return {
        "samples": 90,
        "freq": {"n": 90, "min": 4.4, "median": 4.6, "max": 4.6},
        "sibling_busy": {"n": 90, "max": 3.0, "mean": 0.5},
        "temp_pkg": {"n": 90, "max": 61.0},
        "temp_core": {"n": 90, "max": 58.0},
        "throttle": {"core": 0, "package": 0},
        "affinity": ticked({"tick": 0.1, "ticks": 0, "between": 13, "gone": 3, "starting": 2, "ledger_failed": 0, "ledger_why": None, "by_process": by}),
    }


ENVRUN = envrun()


def seen(**by):
    """ENVRUN's affinity with processes' looks replaced (None: not seen)."""
    a = json.loads(json.dumps(ENVRUN["affinity"]))
    for name, cpus in by.items():
        if cpus is None:
            del a["by_process"][name]
        else:
            pid = PID + PROCS.index(name) if name in PROCS else 2000
            a["by_process"][name] = {"pid": pid, "n": sum(cpus.values()), "failed": 0, "why": None, "cpus": cpus}
    return dict(ENVRUN, affinity=ticked(a))


def env_log(run=None, static=None, end=True):
    """The env watcher's log (scripts/measure-env.py's records)."""
    st = json.dumps(STATIC if static is None else static)
    out = [f"ENV-STATIC start {st}", f"ENV-RUN {json.dumps(ENVRUN if run is None else run)}"]
    if end:
        out.append(f"ENV-STATIC end {st}")
    return "\n".join(out + [f"WATCH-END env samples {(ENVRUN if run is None else run).get('samples')}"]) + "\n"


def make(root, name, order="A", started="2027-01-01T03:00:00+0000", sha=SHA, cold_n=12, quiet="WATCH-END other-max rustc 4.0%; load-end 0.40; samples 90", env=True, lines=None, ok=True, pid=PID, manifest=MANIFEST):
    """A run's directory as scripts/measure-run.py writes it: run.json (the
    runner's whole record), rows.txt, its watchers' logs."""
    d = os.path.join(root, name)
    os.makedirs(d)
    c = manifest["candidate"]
    pin, b = ["taskset", "-c", "6"], "/b/deps/synaps_desktop-0123456789abcdef"
    names = [c["test"].rsplit("::", 1)[-1]] + [f"cold{k}" for k in range(1, cold_n + 1)]
    procs = []
    for k, pname in enumerate(names):
        test = c["test"] if k == 0 else c["cold"]
        bad = not ok and k == 0
        procs.append(
            {
                "name": pname,
                "test": test,
                "argv": pin + [b, test, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                "pid": pid + k,
                "log": f"{k + 1:02d}-{pname}.log",
                "rc": 101 if bad else 0,
                "timed_out": False,
                "seconds": 1.5,
                "ran": 1,
                "result": {"status": "FAILED", "passed": 0, "failed": 1} if bad else {"status": "ok", "passed": 1, "failed": 0},
                "ok": not bad,
                "why": ["exit status 101"] if bad else [],
            }
        )
    cmds = {"quiet": 'python3 quiet.py watch "$MEASURE_STOP" "$MEASURE_PID"', "env": 'python3 scripts/measure-env.py watch "$MEASURE_STOP" --cpu 6'}
    watched = [w for w in manifest["watchers"] if env or w != "env"]
    watchers = [{"name": w, "cmd": cmds.get(w, "true"), "log": f"watch-{w}.log", "rc": 0, "ok": True, "why": []} for w in watched]
    with open(os.path.join(d, "watch-quiet.log"), "w") as f:
        f.write(f"sample\n{quiet}\n" if quiet else "")
    if env:
        with open(os.path.join(d, "watch-env.log"), "w") as f:
            f.write(env_log() if env is True else env)
    lines = own(rows(cold_n=cold_n) if lines is None else lines, name)
    argv = ["/w/scripts/measure-run.py", "--bin", b, "--out", f"/runs/{name}", "--test", c["test"], "--cold", c["cold"], "--cold-n", str(cold_n)]
    argv += ["--pin", " ".join(pin), "--cwd", "/w/crates/synaps-desktop", "--env", "CARGO_PKG_NAME=synaps-desktop", "--env", f"STEP2_FIRST={order}"]
    for w in watchers:
        argv += ["--watch", f"{w['name']}={w['cmd']}"]
    argv += ["--rows", "FRAME,STEPS,FIRST,TRIAL"]
    run = {
        "argv": argv,
        "started": started,
        "why": [] if ok else [f"{names[0]} ({c['test']}): exit status 101"],
        "bin": {"path": b, "sha256": sha, "size": 123456789, "mtime": 1790000000},
        "expected": {"tests": [c["test"]], "cold": c["cold"], "cold_n": cold_n, "processes": cold_n + 1},
        "processes": procs,
        "watchers": watchers,
        "rows": len(lines),
        "ok": ok,
        "ended": started[:14] + "59:59" + started[19:],
    }
    with open(os.path.join(d, "run.json"), "w") as f:
        json.dump(run, f, indent=1)
    with open(os.path.join(d, "rows.txt"), "w") as f:
        f.write("".join(line + "\n" for line in lines))
    return d


def own(lines, name):
    """`lines` as run `name`'s own: no two runs' rows.txt the same (its
    first FRAME row's root layout, which nothing reads, its name's)."""
    k = next((k for k, line in enumerate(lines) if line.split("|")[1:2] == ["FRAME"]), None)
    if k is None:
        return lines
    p = lines[k].split("|")
    p[12] = str(100_000 + sum(map(ord, name)) * 7 % 99_991)
    return lines[:k] + ["|".join(p)] + lines[k + 1 :]


def edit(lines, match, **kw):
    """Every FRAME row `match` (its fields) accepts, rewritten with `kw`;
    each first show's FIRST row's draws to rest summed again."""
    out = []
    for line in lines:
        p = line.split("|")
        if p[1] == "FRAME":
            d = dict(zip(["proc", "tag", "text", "drive", "win"] + summary.FIELDS, p))
            if match(d):
                d.update({k: str(v) for k, v in kw.items()})
                line = "|".join(d[k] for k in ["proc", "tag", "text", "drive", "win"] + summary.FIELDS)
        out.append(line)
    rest = {}
    for line in out:
        p = line.split("|")
        if p[1] == "FRAME" and p[3].startswith("first_"):
            key = (p[0], p[2], p[3], p[7])
            rest[key] = rest.get(key, 0) + int(p[11])
    for k, line in enumerate(out):
        p = line.split("|")
        if p[1] == "FIRST":
            out[k] = "|".join(p[:7] + [str(rest.get((p[0], p[2], p[3], p[4]), 0))])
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
            kw = dict(order=order, started=f"2027-01-01T0{k}:00:00+0000")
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
            "renders with a part more": dict(renders="app1/pane0/uncached0/live0/page0/app0"),
            "a view that is no view": dict(dest="pagex"),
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
        self.telemetry_says("WATCH-END\n", "records WATCH-END; not ENV-STATIC start, ENV-RUN, ENV-STATIC end, WATCH-END")
        self.telemetry_says("WATCH-END env samples 90\n", "records WATCH-END; not ENV-STATIC start, ENV-RUN, ENV-STATIC end, WATCH-END")
        self.assertEqual(summary.telemetry([], 6, {})[0], ["records none; not ENV-STATIC start, ENV-RUN, ENV-STATIC end, WATCH-END"])

    def test_zero_samples_are_not_telemetry(self):
        self.telemetry_says(env_log(dict(ENVRUN, samples=0)), "0 samples, not one or more")

    def test_a_missing_field_is_not_telemetry(self):
        self.telemetry_says(env_log({k: v for k, v in ENVRUN.items() if k != "temp_core"}), "a malformed ENV-RUN record (temp_core missing)")
        self.telemetry_says(env_log(static={k: v for k, v in STATIC.items() if k != "epp"}), "a malformed ENV-STATIC start record (epp missing)")
        self.telemetry_says(env_log({k: v for k, v in ENVRUN.items() if k != "throttle"}), "a malformed ENV-RUN record (throttle missing)")
        self.telemetry_says(env_log(end=False), "records ENV-STATIC start, ENV-RUN, WATCH-END; not ENV-STATIC start, ENV-RUN, ENV-STATIC end, WATCH-END")
        # A field it doesn't know is not taken either.
        self.telemetry_says(env_log(dict(ENVRUN, extra=1)), "a malformed ENV-RUN record (extra not its field)")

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
        self.telemetry_says(env_log(seen(cold12={})), "a malformed ENV-RUN record (affinity.by_process.cold12.n 0)")

    def test_a_process_the_run_did_not_run_is_caught(self):
        self.telemetry_says(env_log(seen(cold13={"6": 4})), "cold13: a process the run did not run")

    def test_affinity_without_the_runners_ledger_is_caught(self):
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"unavailable": "no --active ledger (MEASURE_ACTIVE)"})), "affinity unavailable (no --active ledger (MEASURE_ACTIVE))")
        # Step 3c's shape (any pinned descendant) is no longer affinity.
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"n": 85, "cpus": {"6": 85}})), "a malformed ENV-RUN record (affinity.unavailable missing; affinity.n not its field; affinity.cpus not its field)")
        # Its looks without their counts: not a record.
        bare = {"by_process": ENVRUN["affinity"]["by_process"]}
        self.telemetry_says(env_log(dict(ENVRUN, affinity=bare)), "a malformed ENV-RUN record (affinity.unavailable missing; affinity.by_process not its field)")

    def test_a_manifest_without_its_cpu_is_refused(self):
        m = dict(MANIFEST, env={"watch": "env"})
        path = os.path.join(self.root, "nocpu.json")
        with open(path, "w") as f:
            json.dump(m, f)
        code, out = self.judge([], manifest=path)
        self.assertEqual(code, 2, out)
        self.assertIn("manifest: env.cpu missing", out)

    # ── S3c-P2-2: every field the telemetry promises, checked ──

    def test_a_static_fact_missing_is_caught(self):
        # Shady's reproduction: sibling gone from both static records.
        log = env_log(static={k: v for k, v in STATIC.items() if k != "sibling"})
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.telemetry_says(log, "a malformed ENV-STATIC start record (sibling missing)")
        self.telemetry_says(env_log(static={k: v for k, v in STATIC.items() if k != "online"}), "a malformed ENV-STATIC end record (online missing)")
        self.telemetry_says(env_log(static=dict(STATIC, max_ghz=None)), "max_ghz unavailable (start)")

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
        self.telemetry_says(log, "a malformed ENV-RUN record (NaN not JSON)")
        del run["temp_core"]["max"]
        self.telemetry_says(env_log(run), "a malformed ENV-RUN record (sibling_busy.mean missing; temp_core.max missing)")

    def test_a_frequency_without_its_median_is_invalid_not_a_crash(self):
        # Shady's reproduction: main() raised KeyError: 'median'.
        run = json.loads(json.dumps(ENVRUN))
        del run["freq"]["median"]
        log = env_log(run)
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.telemetry_says(log, "a malformed ENV-RUN record (freq.median missing)")

    def test_readings_out_of_order_or_range_are_caught(self):
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 90, "min": 4.6, "median": 4.5, "max": 4.4})), "freq not a reading: min 4.6, median 4.5, max 4.4")
        self.telemetry_says(env_log(dict(ENVRUN, sibling_busy={"n": 90, "max": 130.0, "mean": 2.0})), "sibling_busy not a reading: mean 2.0, max 130.0")
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg={"n": 90, "max": float("inf")})), "a malformed ENV-RUN record (Infinity not JSON)")
        self.telemetry_says(env_log().replace('"max": 61.0', '"max": 1e999'), "a malformed ENV-RUN record (1e999 not a finite number)")
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 80, "min": 4.4, "median": 4.6, "max": 4.6})), "freq unavailable in 10 of 90 samples")
        self.telemetry_says(env_log(dict(ENVRUN, freq={"n": 91, "min": 4.4, "median": 4.6, "max": 4.6})), "freq read in 91 samples, more than the 90 taken")
        self.telemetry_says(env_log().replace("ENV-RUN {", "ENV-RUN {,"), "a malformed ENV-RUN record (not JSON (Expecting property name enclosed in double quotes: line 1 column 2 (char 1)))")
        self.telemetry_says(re.sub(r"(?m)^ENV-RUN .*$", "ENV-RUN [1, 2]", env_log()), "a malformed ENV-RUN record (it [1, 2], not an object)")
        self.telemetry_says(re.sub(r"(?m)^ENV-STATIC end .*$", "ENV-STATIC end null", env_log()), "a malformed ENV-STATIC end record (it None, not an object)")
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"core": -1, "package": 0})), "a malformed ENV-RUN record (throttle.core -1)")
        self.telemetry_says(env_log(dict(ENVRUN, samples=True)), "a malformed ENV-RUN record (samples True)")
        self.telemetry_says(env_log().replace('{"samples": 90,', '{"samples": 90, "samples": 90,'), "a malformed ENV-RUN record (key 'samples' twice)")
        self.telemetry_says(env_log().replace("WATCH-END env samples 90", "WATCH-END env samples 89"), "its WATCH-END says 89 samples, its ENV-RUN 90")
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
        # Excused when unavailable, never when it says something else.
        m = dict(MANIFEST, env={"watch": "env", "cpu": 6, "exempt": ["epp", "no_turbo", "temp_core", "throttle"]})
        with open(path, "w") as f:
            json.dump(m, f)
        self.telemetry_says(env_log(static=dict(STATIC, no_turbo="7")), "no_turbo not a reading: '7' (start)", manifest=path)
        self.telemetry_says(env_log(dict(ENVRUN, temp_core={"n": 90, "max": 400.0})), "temp_core not a reading: max 400.0", manifest=path)
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"core": 1})), "a malformed ENV-RUN record (throttle.package missing)", manifest=path)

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
            dirs.append(make(self.root, f"r{k}", order=order, started=f"2027-01-01T0{k}:00:00+0000", lines=lines))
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
        # Its FIRST row's draws to rest, the two it drew.
        lines = edit(lines, lambda d: False)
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

    # ── S3d-P2-1: an observation of a measured process is whole, or nothing ──

    def telemetry_bad(self, run, says):
        """Five runs with ENV-RUN `run` are not a pass, and a run's telemetry
        says `says` (its start)."""
        log = env_log(run)
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}, name=f"b{len(os.listdir(self.root))}-"))
        self.assertEqual(code, 3, out)
        r = summary.Run(make(self.root, f"t{len(os.listdir(self.root))}", env=log), summary.load_manifest(self.manifest))
        self.assertTrue(any(w.startswith(f"machine telemetry: {says}") for w in r.env_why), r.env_why)

    def test_looks_without_the_watched_cpu_are_caught(self):
        # Shady's reproduction: every process's cpus {}, its looks counted.
        run = json.loads(json.dumps(ENVRUN))
        for p in run["affinity"]["by_process"].values():
            p["cpus"] = {}
        self.telemetry_bad(run, "step2_real_text seen on cpu6 in 0 of 1600 looks")
        # And {'6': 0}, no pid, no ticks.
        run = json.loads(json.dumps(ENVRUN))
        run["affinity"]["ticks"] = 0
        for p in run["affinity"]["by_process"].values():
            p["cpus"] = {"6": 0}
            del p["pid"]
        self.telemetry_bad(run, "a malformed ENV-RUN record")
        # Its looks not its ticks.
        run = json.loads(json.dumps(ENVRUN))
        run["affinity"]["ticks"] += 5
        self.telemetry_bad(run, f"{run['affinity']['ticks'] - 5} looks, not its {run['affinity']['ticks']} ticks")

    def test_a_process_seen_under_another_pid_is_caught(self):
        # Shady's reproduction: the runner's pids 9000.., the telemetry's 1000...
        code, out = self.judge(self.five({k: {"pid": 9000} for k in range(5)}))
        self.assertEqual(code, 3, out)
        r = self.one(make(self.root, "x", pid=9000))
        self.assertIn("machine telemetry: step2_real_text seen as pid 1000, not the runner's 9000", r.env_why)

    def test_malformed_affinity_counts_are_invalid_not_a_crash(self):
        # Shady's reproduction: TypeError in max(off.values()).
        run = json.loads(json.dumps(ENVRUN))
        run["affinity"]["by_process"]["cold1"]["cpus"] = {"7": 1, "8": "x"}
        self.telemetry_bad(run, "a malformed ENV-RUN record (affinity.by_process.cold1.cpus.8 'x')")

    # ── S3d-P2-2: one ENV-RUN, never the last of several ──

    def test_a_second_env_run_record_is_caught(self):
        # Shady's reproduction: a record proving cold1 unpinned, then a
        # good one; alone, the bad one is caught.
        bad = json.loads(json.dumps(ENVRUN))
        bad["affinity"]["by_process"]["cold1"]["cpus"] = {"0-11": 15}
        self.telemetry_bad(bad, "cold1 seen on cpus ['0-11'] in 15 of 15 looks, not on cpu6 alone")
        good = env_log().split("\n")
        for what, log in (
            ("bad then good", "\n".join(good[:1] + ["ENV-RUN " + json.dumps(bad)] + good[1:])),
            ("good then bad", "\n".join(good[:2] + ["ENV-RUN " + json.dumps(bad)] + good[2:])),
            ("good twice", "\n".join(good[:2] + good[1:])),
        ):
            with self.subTest(what):
                code, out = self.judge(self.five({k: {"env": log} for k in range(5)}, name=what.replace(" ", "-")))
                self.assertEqual(code, 3, out)
                self.telemetry_says(log, "records ENV-STATIC start, ENV-RUN, ENV-RUN, ENV-STATIC end, WATCH-END; not ENV-STATIC start, ENV-RUN, ENV-STATIC end, WATCH-END")

    # ── S3d-P2-3: every row read; every frame reported ──

    def test_a_frame_of_another_text_is_caught_and_reported(self):
        # Shady's reproduction 1: a test-text cold continuation at 50 ms
        # and its ledger row, the manifest's text real-text.
        lines = rows() + [frame("test-text", "cold1", "first_cold", "-", 3, "first:next", "reuse", draw=50 * MS), "cold1|TRIAL|test-text|first_cold|-|0|first:next|1"]
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.assertNotIn("PASS", out)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(r.data_why, ["2 rows of text 'test-text', not the manifest's 'real-text' (FRAME 1, TRIAL 1)"])
        raw = sum(1 for line in lines if line.split("|")[1] == "FRAME")
        self.assertEqual(raw, 8807)
        self.assertEqual(sum(v[0] for _, v in r.f13 if v), raw)
        self.assertIn("| cold1 first_cold (-) first:next (text test-text; undeclared) | " + " | ".join(["50.000 / 50.000 (1)"] * 5) + " | over: p99 50.000, max 50.000 |", out)

    def test_a_step_moved_to_another_text_is_caught(self):
        # Shady's reproduction 2: cold1's first:next draw now test-text at
        # 50 ms, the real-text STEPS and TRIAL rows for it zero; the raw
        # frame kept.
        lines = []
        for line in rows():
            p = line.split("|")
            if p[0] == "cold1" and p[1] == "FRAME" and p[6] == "first:next":
                p[2], p[11] = "test-text", str(50 * MS)
            elif p[0] == "cold1" and p[1] == "STEPS" and p[5] == "first:next":
                p[6] = "0"
            elif p[0] == "cold1" and p[1] == "TRIAL" and p[6] == "first:next":
                p[7] = "0"
            lines.append("|".join(p))
        code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}))
        self.assertEqual(code, 3, out)
        r = self.one(make(self.root, "x", lines=lines))
        self.assertIn("1 rows of text 'test-text', not the manifest's 'real-text' (FRAME 1)", r.data_why)
        self.assertIn("| cold1 first_cold (-) first:next (text test-text; undeclared) | " + " | ".join(["50.000 / 50.000 (1)"] * 5) + " | over: p99 50.000, max 50.000 |", out)
        self.assertIn("| first_cold first:next (the cold processes pooled) | " + " | ".join(["3.000 / 3.000 (11)"] * 5) + " | within |", out)

    def test_an_undeclared_first_row_is_caught(self):
        # Shady's reproduction 3: a ghost's FIRST row; and the principal's
        # in an undeclared kind.
        for what, row, says in (
            ("a ghost", "ghost|FIRST|real-text|first_unknown|999|3|4|5", "a FIRST row of a process the run did not run: 'ghost|FIRST|real-text|first_unknown|999|3|4|5'"),
            ("a kind", "step2_real_text|FIRST|real-text|first_unknown|0|3|4|5", "step2_real_text first_unknown: an undeclared FIRST population (1 rows)"),
        ):
            with self.subTest(what):
                lines = rows() + [row]
                code, out = self.judge(self.five({k: {"lines": lines} for k in range(5)}, name=what.replace(" ", "-")))
                self.assertEqual(code, 3, out)
                self.assertIn(says, self.one(make(self.root, what.replace(" ", "_"), lines=lines)).data_why)

    def test_a_first_rows_rest_is_its_draws(self):
        lines = [line.replace("|FIRST|real-text|first_new|4|300000|20000|9000000", "|FIRST|real-text|first_new|4|300000|20000|8000000") for line in rows()]
        r = self.one(make(self.root, "x", lines=lines))
        self.assertEqual(r.data_why, ["step2_real_text first_new trial 4: its FIRST row says 8000000 ns to rest, its FRAME rows 9000000"])

    def test_every_frame_row_is_reported_or_the_run_is_incomplete(self):
        r = self.one(make(self.root, "x"))
        self.assertEqual(r.raw_frames, sum(v[0] for _, v in r.f13 if v))
        lines = edit(rows(), lambda d: d["drive"] == "app" and d["win"] == "empty" and d["i"] == "5", layout="x")
        r = self.one(make(self.root, "y", lines=lines))
        self.assertIn("8806 FRAME rows in rows.txt, 8805 reported in F13", r.data_why)

    def test_a_row_the_gate_does_not_read_is_caught(self):
        # The campaign's rows are FRAME, STEPS, FIRST and TRIAL alone.
        for what, row in (("STEP2", "step2_real_text|STEP2|real-text|stream|layered|draw|550|3.0000|3.0000|3.0000"), ("blank", ""), ("bare", "nonsense")):
            with self.subTest(what):
                lines = rows() + [row]
                self.assertFalse(self.one(make(self.root, f"u-{what}", lines=lines)).ok())
        r = self.one(make(self.root, "z", lines=rows()[:-1] + ["step2_real_text|STEPS|real-text|value|layered|value|350"]))
        self.assertIn("a STEPS row twice: 'step2_real_text|STEPS|real-text|value|layered|value|350'", r.data_why)

    def test_rows_txt_cut_short_is_said(self):
        # Its last row whole but its newline missing: the write cut short.
        d = make(self.root, "x")
        with open(os.path.join(d, "rows.txt"), "rb+") as f:
            f.seek(-1, os.SEEK_END)
            f.truncate()
        self.assertEqual(self.one(d).data_why[0], "rows.txt its last line cut short")

    def test_the_runners_row_count_is_rows_txt(self):
        d = make(self.root, "x")
        with open(os.path.join(d, "rows.txt"), "a") as f:
            f.write(rows()[0] + "\n")
        self.assertFalse(self.one(d).ok())
        self.assertIn("rows.txt holds 10084 rows, the runner wrote 10083", self.one(d).data_why)

    def test_a_run_json_not_the_runners_record_is_invalid(self):
        def bent(fn):
            d = make(self.root, f"j{len(os.listdir(self.root))}")
            with open(os.path.join(d, "run.json")) as f:
                run = json.load(f)
            fn(run)
            with open(os.path.join(d, "run.json"), "w") as f:
                json.dump(run, f)
            return self.one(d).exec_why

        def env_twice(run):
            run["argv"] += ["--env", "STEP2_FIRST=B"]

        def rows_default(run):
            run["argv"][run["argv"].index("--rows") + 1] = "STEP2,BASE,SLOW,FRAME,STEPS,FIRST,TRIAL"

        def ended_first(run):
            run["ended"] = "2027-01-01T02:59:59+0000"

        def pid_twice(run):
            run["processes"][2]["pid"] = run["processes"][1]["pid"]

        def a_test_more(run):
            run["argv"] += ["--test", TEST]

        def a_watcher_more(run):
            # Its --watch flag and its record agree; the manifest names two.
            run["argv"] += ["--watch", "dash=true"]
            run["watchers"].append({"name": "dash", "cmd": "true", "log": "watch-dash.log", "rc": 0, "ok": True, "why": []})

        def a_watch_flag_not_its_watcher(run):
            k = next(k for k, x in enumerate(run["argv"]) if x.startswith("env="))
            run["argv"][k] = "env=python3 scripts/measure-env.py watch --cpu 3"

        for fn, says in (
            (env_twice, "argv: --env ['CARGO_PKG_NAME=synaps-desktop', 'STEP2_FIRST=A', 'STEP2_FIRST=B']: not each KEY=VALUE, each key once"),
            (rows_default, "argv: --rows 'STEP2,BASE,SLOW,FRAME,STEPS,FIRST,TRIAL', not FRAME,STEPS,FIRST,TRIAL"),
            (ended_first, "ended 2027-01-01T02:59:59+0000, before it started 2027-01-01T03:00:00+0000"),
            (pid_twice, "a pid twice among its processes"),
            (a_test_more, "argv: --test not given once"),
            (a_watcher_more, "watchers ['quiet', 'env', 'dash'], not the manifest's ['quiet', 'env']"),
            (a_watch_flag_not_its_watcher, "its --watch flags not its watchers"),
        ):
            with self.subTest(fn.__name__):
                self.assertIn(says, bent(fn))

    def test_the_same_run_twice_is_not_two_runs(self):
        dirs = self.five()
        shutil.copytree(dirs[0], os.path.join(self.root, "again"))
        code, out = self.judge(dirs[:4] + [os.path.join(self.root, "again")])
        self.assertEqual(code, 3, out)
        self.assertIn("the same run twice: r0, again", out)
        code, out = self.judge(dirs + [dirs[2]])
        self.assertEqual(code, 3, out)
        self.assertIn("the same run twice: r2, r2", out)
        # One run's rows.txt in another's directory.
        shutil.copy(os.path.join(dirs[1], "rows.txt"), os.path.join(dirs[3], "rows.txt"))
        code, out = self.judge(dirs)
        self.assertEqual(code, 3, out)
        self.assertIn("the same rows.txt in two runs: r1, r3", out)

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
        dirs = self.five() + [make(self.root, "r5", order="B", started="2027-01-01T09:00:00+0000")]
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
        self.assertIn("manifest: build missing", out)



# ── One property: no single corruption of a good run's evidence passes ──

SMALL = dict(MANIFEST, candidate=dict(MANIFEST["candidate"], cold_n=2))
SMALL_PROCS = ["step2_real_text", "cold1", "cold2"]


@contextlib.contextmanager
def small():
    """The campaign at two steps a drive and two trials a transition: the
    property's runs, each judged in a few ms."""
    saved = {k: getattr(summary, k) for k in ("DRIVES", "TRIP", "TRIPS", "FIRST_TRIALS")}
    summary.DRIVES = {k: (2,) + v[1:] for k, v in saved["DRIVES"].items()}
    summary.TRIPS, summary.FIRST_TRIALS = 2, 2
    summary.TRIP = {k: min(v, 2) for k, v in saved["TRIP"].items()}
    try:
        yield
    finally:
        for k, v in saved.items():
            setattr(summary, k, v)


TWICE = "\x00twice"


def dumps(v):
    """JSON, a key ending TWICE written a second time under its own name."""
    if isinstance(v, dict):
        return "{" + ", ".join(f"{json.dumps(k.replace(TWICE, ''))}: {dumps(x)}" for k, x in v.items()) + "}"
    if isinstance(v, list):
        return "[" + ", ".join(dumps(x) for x in v) + "]"
    return json.dumps(v)


# Values outside a field's type or range, by its good value's type.
JUNK = {
    str: ["", None, 7, True, [], {}],
    int: [None, "x", -1, 1.5, True, [], {}, float("nan")],
    float: [None, "x", -1.0, True, [], {}, float("nan"), float("inf")],
    bool: [None, 0, 1, "true", [], {}],
    type(None): ["x", 0, True, [], {}],
    list: [None, "x", {}, 1],
    dict: [None, "x", [], 1],
}
# The fields that name what a record is: a rename's. The others are values.
NAMES = ("name", "test", "cold")


def json_corruptions(doc):
    """(what, its text) for each single corruption of JSON document `doc`:
    every value dropped and replaced by one outside its type or range;
    every list's element duplicated and moved past its neighbour; every
    key written twice and renamed; every name (and argv's every flag)
    renamed; and the whole not its record."""

    def walk(v, path):
        for k, x in v.items() if isinstance(v, dict) else enumerate(v) if isinstance(v, list) else ():
            yield path + (k,), x
            yield from walk(x, path + (k,))

    def at(v, path):
        for k in path:
            v = v[k]
        return v

    def variant(path, fn):
        d = json.loads(json.dumps(doc))
        fn(at(d, path[:-1]), path[-1])
        return dumps(d)

    def put(val):
        return lambda p, k: p.__setitem__(k, val)

    for path, val in list(walk(doc, ())):
        name, k, up = "/".join(map(str, path)), path[-1], at(doc, path[:-1])
        yield f"{name} dropped", variant(path, lambda p, k: p.pop(k))
        if isinstance(k, int):
            yield f"{name} duplicated", variant(path, lambda p, k: p.insert(k, p[k]))
            if k + 1 < len(up) and up[k + 1] != val:
                yield f"{name} moved past its neighbour", variant(path, lambda p, k: p.insert(k + 1, p.pop(k)))
            if isinstance(val, str) and val.startswith("--"):
                yield f"{name} renamed", variant(path, put(val + "x"))
        else:
            yield f"{name} twice", variant(path, lambda p, k: p.__setitem__(k + TWICE, p[k]))
            yield f"{name} renamed", variant(path, lambda p, k: p.__setitem__(k + "x", p.pop(k)))
            if k in NAMES and isinstance(val, str):
                yield f"{name} {val!r} renamed", variant(path, put(val + "x"))
        for junk in JUNK[type(val)]:
            yield f"{name} {junk!r}", variant(path, put(junk))
    text = dumps(doc)
    for what, junk in (("empty", ""), ("a list", "[]"), ("null", "null"), ("cut short", text[: len(text) // 2])):
        yield f"the record {what}", junk


def line_corruptions(lines, ids, kin, junk):
    """(what, lines) for each single corruption of a line file: every
    line dropped, duplicated, moved past the next line of its kind
    (`kin`: line -> its kind, or None), each field `ids` names renamed,
    each other field replaced by each of `junk`, a field dropped and one
    added. Fields are |-separated."""
    for k, line in enumerate(lines):
        p = line.split("|")
        yield f"line {k} dropped", lines[:k] + lines[k + 1 :]
        yield f"line {k} duplicated", lines[: k + 1] + lines[k:]
        j = next((j for j in range(k + 1, len(lines)) if kin(lines[j]) == kin(line)), None) if kin(line) else None
        if j is not None and lines[j] != line:
            yield f"line {k} moved past line {j}", lines[:k] + lines[k + 1 : j + 1] + [line] + lines[j + 1 :]
        for f in range(len(p)):
            for v in ids(p, f):
                yield f"line {k} field {f} {p[f]!r} renamed {v!r}", lines[:k] + ["|".join(p[:f] + [v] + p[f + 1 :])] + lines[k + 1 :]
            for v in junk(p, f):
                if v != p[f]:
                    yield f"line {k} field {f} {v!r}", lines[:k] + ["|".join(p[:f] + [v] + p[f + 1 :])] + lines[k + 1 :]
        if len(p) > 1:
            yield f"line {k} a field short", lines[:k] + ["|".join(p[:-1])] + lines[k + 1 :]
            yield f"line {k} a field more", lines[:k] + [line + "|0"] + lines[k + 1 :]


# A rows.txt row's fields that name it (a rename's), by its tag.
ROW_IDS = {"FRAME": (0, 1, 2, 3, 4, 6), "STEPS": (0, 1, 2, 3, 4, 5), "TRIAL": (0, 1, 2, 3, 4, 6), "FIRST": (0, 1, 2, 3)}


def row_ids(p, f):
    if f in ROW_IDS.get(p[1], ()):
        return [{1: p[1].lower(), 2: "test-text"}.get(f, p[f] + "x")]
    return []


def row_kin(line):
    """A row's kind for a move: its tag and population."""
    p = line.split("|")
    return (p[0], p[1], p[3]) if p[1] == "FIRST" else (p[0], p[1], p[3], p[4])


def corruptions(files):
    """(file, what, its new text: None if gone, a list: a directory) for
    every single corruption of a good run's files."""
    rows_ = files["rows.txt"].splitlines()
    run = json.loads(files["run.json"])
    for what, new in line_corruptions(rows_, row_ids, row_kin, lambda p, f: ["", "x", "1.5", "-1"] if f >= 3 else []):
        # As the runner would have written it: its row count the file's.
        yield "rows.txt", what, "".join(x + "\n" for x in new), dict(run, rows=len(new))
    for what, text in json_corruptions(run):
        yield "run.json", what, text, None
    env = files["watch-env.log"].splitlines()
    tags = {0: "ENV-STATIC start", 1: "ENV-RUN", 2: "ENV-STATIC end"}
    for what, new in line_corruptions(env, lambda p, f: [], lambda x: "env", lambda p, f: []):
        yield "watch-env.log", what, "".join(x + "\n" for x in new), None
    for k, tag in tags.items():
        rec = json.loads(env[k][len(tag) + 1 :])
        for what, text in json_corruptions(rec):
            yield "watch-env.log", f"{tag}: {what}", "".join(x + "\n" for x in env[:k] + [f"{tag} {text}"] + env[k + 1 :]), None
        yield "watch-env.log", f"{tag} renamed", "".join(x + "\n" for x in env[:k] + [env[k].replace(tag, tag + "x", 1)] + env[k + 1 :]), None
    n = env[3].rsplit(" ", 1)[1]
    for v in ("", "x", "-1", "1.5", str(int(n) + 1), str(int(n) - 1)):
        yield "watch-env.log", f"WATCH-END samples {v!r}", "".join(x + "\n" for x in env[:3] + [f"WATCH-END env samples {v}"]), None
    yield "watch-env.log", "WATCH-END renamed", "".join(x + "\n" for x in env[:3] + [env[3].replace("WATCH-END", "WATCH-ENDS")]), None
    # The quiet watcher's record: its WATCH-END line (its lines before it
    # are the watcher's notes, read by no one).
    quiet = files["watch-quiet.log"].splitlines()
    end = quiet[-1]
    for what, new in (
        ("WATCH-END dropped", quiet[:-1]),
        ("WATCH-END duplicated", quiet + [end]),
        ("WATCH-END moved past a note", [end] + quiet[:-1]),
        ("WATCH-END renamed", quiet[:-1] + [end.replace("WATCH-END", "WATCH-ENDS")]),
        ("WATCH-END cut short", quiet[:-1] + [end[: len(end) // 2]]),
    ):
        yield "watch-quiet.log", what, "".join(x + "\n" for x in new), None
    for num in re.findall(r"[0-9.]+", end):
        for v in ("", "x", "-1", "1.2.3"):
            yield "watch-quiet.log", f"WATCH-END {num} {v!r}", "".join(x + "\n" for x in quiet[:-1] + [end.replace(num, v, 1)]), None
    yield "watch-quiet.log", "WATCH-END samples 0", "".join(x + "\n" for x in quiet[:-1] + [re.sub(r"samples [0-9]+$", "samples 0", end)]), None
    # Each file unreadable: gone, a directory, not UTF-8, cut short, empty.
    for name, text in files.items():
        yield name, "gone", None, None
        yield name, "a directory", [], None
        yield name, "not UTF-8", text[: len(text) // 2] + "\udcff" + text[len(text) // 2 :], None
        yield name, "its last line cut short", text[:-2], None
        yield name, "empty", "", None


def passes(r):
    """A run a campaign passes with: valid, complete, every gate row within."""
    return r.ok() and all(v is not None and v <= limit for _, limit, v in r.gates)


class Corruption(unittest.TestCase):
    def test_no_single_corruption_of_a_good_run_passes(self):
        """Each kind (drop, duplicate, reorder, rename, malform, fail to
        read) injected into every record and field of a good run's every
        file: run.json, rows.txt, the env and quiet watchers' logs. A
        campaign passes only with every run passing, so a run that never
        passes keeps it from passing."""
        with small(), tempfile.TemporaryDirectory() as root:
            mpath = os.path.join(root, "small.json")
            with open(mpath, "w") as f:
                json.dump(SMALL, f)
            m = summary.load_manifest(mpath)
            good = make(root, "good", manifest=SMALL, cold_n=2, env=env_log(envrun(SMALL_PROCS)))
            self.assertTrue(passes(summary.Run(good, m)), summary.Run(good, m).__dict__)
            files = {}
            for name in sorted(os.listdir(good)):
                with open(os.path.join(good, name)) as f:
                    files[name] = f.read()
            taken, n = [], 0
            for name, what, new, run in corruptions(files):
                n += 1
                path = os.path.join(good, name)
                os.remove(path)
                if isinstance(new, list):
                    os.mkdir(path)
                elif new is not None:
                    with open(path, "w", encoding="utf-8", errors="surrogateescape") as f:
                        f.write(new)
                if run is not None:
                    with open(os.path.join(good, "run.json"), "w") as f:
                        json.dump(run, f)
                try:
                    if passes(summary.Run(good, m)):
                        taken.append(f"{name}: {what}: passes")
                except Exception as e:  # a crash is not a verdict either
                    taken.append(f"{name}: {what}: {type(e).__name__}: {e}")
                if os.path.isdir(path):
                    os.rmdir(path)
                for fname in (name, "run.json"):
                    with open(os.path.join(good, fname), "w") as f:
                        f.write(files[fname])
            self.assertTrue(passes(summary.Run(good, m)))
            self.assertGreater(n, 5000)
            self.assertEqual(taken, [], f"{len(taken)} of {n} corruptions taken:\n" + "\n".join(taken[:60]))


if __name__ == "__main__":
    unittest.main()
