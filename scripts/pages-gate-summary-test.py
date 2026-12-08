#!/usr/bin/env python3
"""Tests of scripts/pages-gate-summary.py on made-up runs: a whole campaign
within its budgets passes, and every way a run can fail to execute, be
valid or be complete, or a budget can fail (at its max, not only its
p99), keeps it from passing: a population a budget needs missing or not
what it must be, an update's step without fresh work, telemetry absent,
unavailable or a bare footer. Every population is reported, a slow one
seen, and the paired comparisons take the run as their unit.

The made-up runs are what the producers write: each FRAME row's fields
agree as the harness's do (its phases within its draw, its rest the
difference, the port's work within the phases, the view on screen its
population's), each process's log holds its rows as the runner takes
them, run.json is the runner's record (the binary bound to the one that
ran) and every watcher's log is its role's records
(scripts/measure-quiet.py, scripts/measure-env.py).

usage: python3 scripts/pages-gate-summary-test.py
"""

import collections
import contextlib
import importlib.util
import io
import itertools
import json
import os
import random
import re
import shutil
import subprocess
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
DASH = [1351837, 3269784]
MANIFEST = {
    "policy": "POLICY.md revision 4 (test)",
    "build": "gpui-pre 0.3.x (test)",
    "text": "real-text",
    "runs": 5,
    "order": ["A", "B", "A", "B", "A"],
    "candidate": {"sha256": SHA, "test": TEST, "cold": COLD, "cold_n": 12},
    "quiet": {"watch": "quiet", "other_max_pct": 20, "end_load_max": 2.0},
    "env": {"watch": "env", "cpu": 6},
    "dash": {"watch": "dash", "pids": DASH},
    "watchers": ["quiet", "env", "dash"],
}
MS = 1_000_000
REUSE_APP = "app1/pane0/uncached0/live0/page0"
FRESH = "app0/pane0/uncached0/live0/page1"
F = ["proc", "tag", "text", "drive", "win"] + summary.FIELDS


def fit(d):
    """A FRAME row's numbers made to agree as the harness's do: the app's
    element within its phases, the port's work within the phases, the
    phases within the draw (the draw grown where they aren't), the rest
    the difference."""
    n = {k: int(d[k]) for k in ("draw", "layout", "prepaint", "paint", "app_pre", "app_paint")}
    n["prepaint"] = max(n["prepaint"], n["app_pre"])
    n["paint"] = max(n["paint"], n["app_paint"])
    work = n["layout"] + n["prepaint"] + n["paint"]
    if d["port"] != "none" and int(d["port_total"]) > work:
        n["prepaint"] += int(d["port_total"]) - work
        work = int(d["port_total"])
    n["draw"] = max(n["draw"], work)
    n["rest"] = n["draw"] - work
    d.update({k: str(v) for k, v in n.items()})
    return d


def frame(text, proc, drive, win, i, step, port, total=100_000, draw=3 * MS, renders=REUSE_APP, app=MS, n=0, dest=None):
    views = total * 4 // 5 if port != "none" else 0
    pt, pv = (str(total), str(views)) if port != "none" else ("-", "-")
    d = dict(zip(F, [proc, "FRAME", text, drive, win, i, step, n, dest or summary.dest(drive, win, step), renders, port, draw, 100000, draw // 2, draw // 4, 0, pt, pv, app, 200000]))
    return "|".join(str(v) for v in fit({k: str(v) for k, v in d.items()}).values())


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
                rest = sum(int(x.split("|")[11]) for x in out[-6:-3])
                out.append(f"{p}|FIRST|{text}|{kind}|{n}|300000|20000|{rest}")
            out += [f"{p}|STEPS|{text}|{kind}|-|first:open|{2 * trials}", f"{p}|STEPS|{text}|{kind}|-|first:next|{trials}", f"{p}|STEPS|{text}|{kind}|-|first:clock|0"]
    return out


STATIC = {"cpu": 6, "governor": "powersave", "epp": "balance_performance", "no_turbo": "0", "sibling": 7, "max_ghz": 4.6, "online": "0-11", "failed": {}}
PROCS = ["step2_real_text"] + [f"cold{k}" for k in range(1, 13)]
PID = 1000  # the runner's pids: the principal test's, then each cold process's
RUNNER = 900  # the runner's own


def ticked(a):
    """An affinity record's ticks: its gaps and every process's looks."""
    a["ticks"] = a["between"] + a["gone"] + a["starting"] + a["ledger_failed"] + sum(p["n"] for p in a["by_process"].values())
    return a


def src(n=90, **fields):
    """A sampled source read in `n` samples of 90, with its spread."""
    return {"n": n, "absent": 0, "absent_why": None, "failed": 0, "why": None, **(fields if n else {})}


def envrun(procs=PROCS):
    """measure-env.py's ENV-RUN record of a whole run of `procs`."""
    by = {name: {"pid": PID + k, "n": 1600 if k == 0 else 15, "failed": 0, "why": None, "cpus": {"6": 1600 if k == 0 else 15}} for k, name in enumerate(procs)}
    return {
        "samples": 90,
        "freq": src(min=4.4, median=4.6, max=4.6),
        "sibling_busy": src(max=3.0, mean=0.5),
        "temp_pkg": src(max=61.0),
        "temp_core": src(max=58.0),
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


def quiet_log(tops=(("rustc", 4242, 4.0), None, ("rustc", 4242, 2.5)), load=0.4, exclude=RUNNER, excepted=DASH, failed=(), end_failed=()):
    """The quiet watcher's log (scripts/measure-quiet.py watch): a sample's
    busiest other process (None: none), then its end."""
    out, best = [], None
    for k, t in enumerate(tops, 1):
        top = None if t is None else {"name": t[0], "pid": t[1], "pct": t[2]}
        out.append("QUIET-SAMPLE " + json.dumps({"k": k, "top": top, "failed": list(failed) if k == 1 else []}))
        if top and (best is None or top["pct"] > best["pct"]):
            best = top
    end = {"samples": len(tops), "most": best, "load_end": load, "exclude": [exclude], "except": list(excepted), "failed": list(end_failed)}
    return "\n".join(out + ["WATCH-END quiet " + json.dumps(end)]) + "\n"


def dash_log(pcts=((12.0, 0.0), (55.0, None), (3.0, 0.5)), pids=DASH, failed=()):
    """The dashboard's log (scripts/measure-quiet.py pids)."""
    out, seen_ = [], []
    for k, vals in enumerate(pcts, 1):
        out.append("PIDS-SAMPLE " + json.dumps({"k": k, "pct": {str(p): v for p, v in zip(pids, vals)}, "failed": list(failed) if k == 1 else []}))
        seen_ += [{"pid": p, "pct": v} for p, v in zip(pids, vals) if v is not None]
    most = max(seen_, key=lambda s: s["pct"]) if seen_ else None
    return "\n".join(out + ["WATCH-END pids " + json.dumps({"samples": len(pcts), "pids": list(pids), "most": most, "failed": []})]) + "\n"


def log_of(test, lines):
    """A process's log as libtest writes it (--nocapture): its rows, the
    first on libtest's own line."""
    body = [f"test {test} ... " + (lines[0] if lines else "ok")] + lines[1:] + (["ok"] if lines else [])
    return "\n".join(["", "running 1 test"] + body + ["", "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2700 filtered out; finished in 1.50s", ""]) + "\n"


CWD, BIN_ARG = "/w/crates/synaps-desktop", "../../target/release/deps/synaps_desktop-0123456789abcdef"
BIN = os.path.normpath(os.path.join(CWD, BIN_ARG))
REAL = "/b/deps/synaps_desktop-0123456789abcdef"
# The runner's private copy of it, hashed and run (S3f-P2-4).
SNAP = "/b/deps/.measure-run-900-x1y2/synaps_desktop-0123456789abcdef"


def make(root, name, order="A", started="2027-01-01T03:00:00+0000", sha=SHA, cold_n=12, quiet=True, env=True, dash=True, lines=None, ok=True, pid=PID, manifest=MANIFEST, exec_=SNAP):
    """A run's directory as scripts/measure-run.py writes it: run.json (the
    runner's whole record), rows.txt, each process's log, its watchers'
    logs (`quiet`, `env`, `dash`: True, the good one; a str, that text;
    None or False, no log)."""
    d = os.path.join(root, name)
    os.makedirs(d)
    c = manifest["candidate"]
    pin = ["taskset", "-c", "6"]
    names = [c["test"].rsplit("::", 1)[-1]] + [f"cold{k}" for k in range(1, cold_n + 1)]
    lines = own(rows(cold_n=cold_n) if lines is None else lines, name)
    # As the runner writes them: each process's rows, in their order.
    at = {p: k for k, p in enumerate(names)}
    lines = sorted(lines, key=lambda x: at.get(x.split("|", 1)[0], len(names)))
    procs = []
    for k, pname in enumerate(names):
        test = c["test"] if k == 0 else c["cold"]
        bad = not ok and k == 0
        mine = [x.split("|", 1)[1] for x in lines if x.split("|", 1)[0] == pname]
        log = log_of(test, mine)
        if bad:
            log = log.replace("test result: ok. 1 passed; 0 failed;", "test result: FAILED. 0 passed; 1 failed;")
        with open(os.path.join(d, f"{k + 1:02d}-{pname}.log"), "w") as f:
            f.write(log)
        procs.append(
            {
                "name": pname,
                "test": test,
                "argv": pin + [exec_ or REAL, test, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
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
    cmds = {
        "quiet": 'python3 scripts/measure-quiet.py watch "$MEASURE_STOP" --exclude "$MEASURE_PID" --except 1351837 --except 3269784',
        "env": 'python3 scripts/measure-env.py watch "$MEASURE_STOP" --cpu 6',
        "dash": 'python3 scripts/measure-quiet.py pids "$MEASURE_STOP" 1351837 3269784',
    }
    logs = {"quiet": quiet_log(), "env": env_log(), "dash": dash_log()}
    given = {"quiet": quiet, "env": env, "dash": dash}
    watchers = []
    for w in manifest["watchers"]:
        role = manifest["roles"][w] if "roles" in manifest else {v["watch"]: k for k, v in manifest.items() if isinstance(v, dict) and "watch" in v}[w]
        text_ = logs[role] if given[role] is True else given[role]
        if text_:
            with open(os.path.join(d, f"watch-{w}.log"), "w") as f:
                f.write(text_)
        if given[role] is not False:
            watchers.append({"name": w, "cmd": cmds.get(role, "true"), "log": f"watch-{w}.log", "rc": 0, "ok": True, "why": []})
    argv = ["/w/scripts/measure-run.py", "--bin", BIN_ARG, "--out", f"/runs/{name}", "--test", c["test"], "--cold", c["cold"], "--cold-n", str(cold_n)]
    argv += ["--pin", " ".join(pin), "--cwd", CWD, "--env", "CARGO_PKG_NAME=synaps-desktop", "--env", f"STEP2_FIRST={order}"]
    for w in watchers:
        argv += ["--watch", f"{w['name']}={w['cmd']}"]
    argv += ["--rows", "FRAME,STEPS,FIRST,TRIAL"]
    run = {
        "argv": argv,
        "cwd": "/w",
        "pid": RUNNER,
        "started": started,
        "why": [] if ok else [f"{names[0]} ({c['test']}): exit status 101"],
        "bin": dict({"arg": BIN_ARG, "cwd": CWD, "path": BIN, "realpath": REAL}, **({"exec": exec_} if exec_ else {}), sha256=sha, size=123456789, mtime=1790000000),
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
    first FRAME row's root layout, which nothing reads, its name's; its
    rest the draw's less its phases)."""
    k = next((k for k, line in enumerate(lines) if line.split("|")[1:2] == ["FRAME"]), None)
    if k is None:
        return lines
    d = dict(zip(F, lines[k].split("|")))
    d["layout"] = str(100_000 + sum(map(ord, name)) * 7 % 99_991)
    return lines[:k] + ["|".join(fit(d).values())] + lines[k + 1 :]


def edit(lines, match, raw=False, **kw):
    """Every FRAME row `match` (its fields) accepts, rewritten with `kw`
    (its numbers then made to agree, unless `raw`); each first show's
    FIRST row's draws to rest summed again."""
    out = []
    for line in lines:
        p = line.split("|")
        if p[1] == "FRAME":
            d = dict(zip(F, p))
            if match(d):
                d.update({k: str(v) for k, v in kw.items()})
                if not raw:
                    fit(d)
                line = "|".join(d[k] for k in F)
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


def rewrite(d, name, fn):
    """File `name` of run `d` rewritten by `fn` (its text -> new text)."""
    path = os.path.join(d, name)
    with open(path) as f:
        s = f.read()
    with open(path, "w") as f:
        f.write(fn(s))


def set_rows(d, lines):
    """Run `d`'s rows replaced everywhere they are: rows.txt, each
    process's log and run.json's count (as the runner would have written
    them)."""
    with open(os.path.join(d, "run.json")) as f:
        run = json.load(f)
    for p in run["processes"]:
        mine = [x.split("|", 1)[1] for x in lines if x.split("|", 1)[0] == p["name"]]
        with open(os.path.join(d, p["log"]), "w") as f:
            f.write(log_of(p["test"], mine))
    run["rows"] = len(lines)
    with open(os.path.join(d, "run.json"), "w") as f:
        json.dump(run, f, indent=1)
    with open(os.path.join(d, "rows.txt"), "w") as f:
        f.write("".join(x + "\n" for x in lines))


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
        code, out = self.judge(self.five({0: {"quiet": quiet_log(tops=(("Web Content", 12, 3.0), None))}}))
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
        self.assertIn("0 counted runs, not the manifest's 5", out)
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
                "a FRAME row its own fields contradict (a fresh port, no page view rendered) (2 rows; the first 'step2_real_text|FRAME|real-text|resize|layered|18|resize|9|page|app1/pane0/uncached0/live0/page0|fre')",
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
                lines = edit(rows(), lambda d: d["drive"] == "value" and d["win"] == "layered" and d["i"] == "3", raw=True, **kw)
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

    def telemetry_says(self, env, says, manifest=None, kind="evidence"):
        """The env log `env` keeps a run from counting, saying `says`: of
        its evidence (blocking), or of the host (`kind` "host": excused)."""
        d = make(self.root, f"t{len(os.listdir(self.root))}", env=env)
        r = summary.Run(d, summary.load_manifest(manifest or self.manifest))
        self.assertEqual(r.status(), "blocking" if kind == "evidence" else "excused", (r.env_why, r.noise_why))
        self.assertIn(f"machine telemetry: {says}", r.env_why if kind == "evidence" else r.noise_why)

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
        # What measure-env.py writes for a sensor not there, or not read:
        # a run re-taken (the host's), never a reading.
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg=dict(src(0), absent=90, absent_why="no Package id 0 sensor"))), "temp_pkg not there in 90 of 90 samples (no Package id 0 sensor)", kind="host")
        self.telemetry_says(env_log(dict(ENVRUN, freq=dict(src(88, min=4.4, median=4.6, max=4.6), failed=2, why="scaling_cur_freq: Permission denied"))), "freq not read in 2 of 90 samples (scaling_cur_freq: Permission denied)", kind="host")
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"absent": "no thermal_throttle counters"})), "throttle counters not there (no thermal_throttle counters)", kind="host")
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"failed": "core_throttle_count: Permission denied"})), "throttle counters not read (core_throttle_count: Permission denied)", kind="host")
        self.telemetry_says(env_log(static=dict(STATIC, governor=None)), "governor not there", kind="host")
        self.telemetry_says(env_log(static=dict(STATIC, governor=None, failed={"governor": "scaling_governor: Permission denied"})), "governor not read: scaling_governor: Permission denied (start)", kind="host")

    # ── S3c-P2-1: each measured process's affinity, by its name ──

    def test_a_measured_process_off_the_cpu_is_caught(self):
        self.telemetry_says(env_log(seen(step2_real_text={"3": 1600})), "step2_real_text seen on cpus ['3'] in 1600 of 1600 looks, not on cpu6 alone", kind="host")
        # One cold process unpinned among twelve pinned.
        self.telemetry_says(env_log(seen(cold7={"6": 10, "0-11": 5})), "cold7 seen on cpus ['0-11'] in 5 of 15 looks, not on cpu6 alone", kind="host")

    def test_a_measured_process_never_seen_is_caught(self):
        self.telemetry_says(env_log(seen(cold12=None)), "cold12 never seen running", kind="host")
        self.telemetry_says(env_log(seen(cold12={})), "a malformed ENV-RUN record (affinity.by_process.cold12.n 0)")
        # Dropped, its looks no longer the ticks: damage, not the host's.
        a = json.loads(json.dumps(ENVRUN["affinity"]))
        del a["by_process"]["cold12"]
        self.telemetry_says(env_log(dict(ENVRUN, affinity=a)), f"{a['ticks'] - 15} looks, not its {a['ticks']} ticks")

    def test_a_process_the_run_did_not_run_is_caught(self):
        self.telemetry_says(env_log(seen(cold13={"6": 4})), "cold13: a process the run did not run")

    def test_affinity_without_the_runners_ledger_is_caught(self):
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"absent": "no --active ledger (MEASURE_ACTIVE)"})), "affinity not watched (no --active ledger (MEASURE_ACTIVE))", kind="host")
        # Step 3c's shape (any pinned descendant) is no longer affinity.
        self.telemetry_says(env_log(dict(ENVRUN, affinity={"n": 85, "cpus": {"6": 85}})), "a malformed ENV-RUN record (affinity.absent missing; affinity.n not its field; affinity.cpus not its field)")
        # Its looks without their counts: not a record.
        bare = {"by_process": ENVRUN["affinity"]["by_process"]}
        self.telemetry_says(env_log(dict(ENVRUN, affinity=bare)), "a malformed ENV-RUN record (affinity.absent missing; affinity.by_process not its field)")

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
        self.telemetry_says(env_log(static=dict(STATIC, max_ghz=None)), "max_ghz not there", kind="host")

    def test_static_facts_changed_or_another_cpu_are_caught(self):
        # Shady's reproduction: the end's cpu 0, sibling 1, online 0-3.
        st = json.dumps(STATIC)
        log = env_log().replace(f"ENV-STATIC end {st}", f"ENV-STATIC end {json.dumps(dict(STATIC, cpu=0, sibling=1, online='0-3'))}")
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}))
        self.assertEqual(code, 3, out)
        self.telemetry_says(log, "the CPU watched 0, not the manifest's cpu6 (end)")
        # On the manifest's CPU, a change is the host's: re-taken.
        log = env_log().replace(f"ENV-STATIC end {st}", f"ENV-STATIC end {json.dumps(dict(STATIC, sibling=1, online='0-3'))}")
        self.telemetry_says(log, "sibling changed during the run (7 to 1): its busy share sampled of cpu7 alone")
        log = env_log().replace(f"ENV-STATIC end {st}", f"ENV-STATIC end {json.dumps(dict(STATIC, online='0-3'))}")
        self.telemetry_says(log, "online changed during the run (0-11 to 0-3)", kind="host")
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
        self.telemetry_says(env_log(dict(ENVRUN, freq=src(min=4.6, median=4.5, max=4.4))), "freq not a reading: min 4.6, median 4.5, max 4.4")
        self.telemetry_says(env_log(dict(ENVRUN, sibling_busy=src(max=130.0, mean=2.0))), "sibling_busy not a reading: mean 2.0, max 130.0")
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg=src(max=float("inf")))), "a malformed ENV-RUN record (Infinity not JSON)")
        self.telemetry_says(env_log().replace('"max": 61.0', '"max": 1e999'), "a malformed ENV-RUN record (1e999 not a finite number)")
        self.telemetry_says(env_log(dict(ENVRUN, freq=src(80, min=4.4, median=4.6, max=4.6))), "freq: read 80, absent 0, failed 0: not its 90 samples")
        self.telemetry_says(env_log(dict(ENVRUN, freq=src(91, min=4.4, median=4.6, max=4.6))), "freq: read 91, absent 0, failed 0: not its 90 samples")
        self.telemetry_says(env_log(dict(ENVRUN, freq=dict(src(80, min=4.4, median=4.6, max=4.6), absent=10))), "freq: its counts and their whys disagree (absent 10: None; failed 0: None)")
        self.telemetry_says(env_log().replace("ENV-RUN {", "ENV-RUN {,"), "a malformed ENV-RUN record (not JSON (Expecting property name enclosed in double quotes: line 1 co))")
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
        self.telemetry_says(log, "governor changed during the run (powersave to performance)", kind="host")

    def test_a_source_the_manifest_exempts_may_be_unavailable(self):
        # A host without a core sensor: the manifest says so before the
        # first run (a prospective exception), and the report prints it.
        m = dict(MANIFEST, env={"watch": "env", "cpu": 6, "exempt": ["temp_core"]})
        path = os.path.join(self.root, "exempt.json")
        with open(path, "w") as f:
            json.dump(m, f)
        log = env_log(dict(ENVRUN, temp_core=dict(src(0), absent=90, absent_why="no Core 3 sensor")))
        code, out = self.judge(self.five({k: {"env": log} for k in range(5)}), manifest=path)
        self.assertEqual(code, 0, out)
        self.assertIn("Telemetry sources exempt by the manifest (a prospective exception: excused only where not there): temp_core.", out)
        # Only that one.
        self.telemetry_says(env_log(dict(ENVRUN, temp_pkg=dict(src(0), absent=90, absent_why="x"))), "temp_pkg not there in 90 of 90 samples (x)", manifest=path, kind="host")
        # Excused when not there, never when it says something else.
        m = dict(MANIFEST, env={"watch": "env", "cpu": 6, "exempt": ["epp", "no_turbo", "temp_core", "throttle"]})
        with open(path, "w") as f:
            json.dump(m, f)
        self.telemetry_says(env_log(static=dict(STATIC, no_turbo="7")), "no_turbo not a reading: '7' (start)", manifest=path)
        self.telemetry_says(env_log(dict(ENVRUN, temp_core=src(max=400.0))), "temp_core not a reading: max 400.0", manifest=path)
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"core": 1})), "a malformed ENV-RUN record (throttle.package missing)", manifest=path)
        self.telemetry_says(env_log(dict(ENVRUN, throttle={"failed": "x"})), "throttle counters not read (x)", manifest=path, kind="host")

    def test_a_quiet_watcher_without_a_sample_is_caught(self):
        r = self.one(make(self.root, "x", quiet=quiet_log(tops=())))
        self.assertIn("the quiet watcher's log: no sample", r.env_why)
        self.assertEqual(r.status(), "blocking")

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
        self.assertEqual(r.data_why, ["step2_real_text first_same/-: draws out of order (draw 12: trial 3 first:open after trial 4 first:next)"])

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
        r = self.one(make(self.root, "alone", env=env_log(bad)))
        self.assertIn("machine telemetry: cold1 seen on cpus ['0-11'] in 15 of 15 looks, not on cpu6 alone", r.noise_why)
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
        self.assertEqual(r.status(), "blocking")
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
        lines = edit(rows(), lambda d: d["drive"] == "app" and d["win"] == "empty" and d["i"] == "5", raw=True, layout="x")
        r = self.one(make(self.root, "y", lines=lines))
        self.assertIn("8806 FRAME rows, 8805 reported in F13", r.data_why)

    def test_a_row_the_gate_does_not_read_is_caught(self):
        # The campaign's rows are FRAME, STEPS, FIRST and TRIAL alone.
        for what, row in (("STEP2", "step2_real_text|STEP2|real-text|stream|layered|draw|550|3.0000|3.0000|3.0000"), ("blank", ""), ("bare", "nonsense")):
            with self.subTest(what):
                lines = rows() + [row]
                self.assertFalse(self.one(make(self.root, f"u-{what}", lines=lines)).status() == 'counted')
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
        self.assertFalse(self.one(d).status() == 'counted')
        self.assertIn("rows.txt holds 10084 rows, the runner wrote 10083", self.one(d).data_why)
        self.assertIn("rows.txt is not its logs' rows", self.one(d).data_why[1])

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
            # Its --watch flag and its record agree; the manifest names three.
            run["argv"] += ["--watch", "extra=true"]
            run["watchers"].append({"name": "extra", "cmd": "true", "log": "watch-extra.log", "rc": 0, "ok": True, "why": []})

        def a_watch_flag_not_its_watcher(run):
            k = next(k for k, x in enumerate(run["argv"]) if x.startswith("env="))
            run["argv"][k] = "env=python3 scripts/measure-env.py watch --cpu 3"

        for fn, says in (
            (env_twice, "argv: --env ['CARGO_PKG_NAME=synaps-desktop', 'STEP2_FIRST=A', 'STEP2_FIRST=B']: not each KEY=VALUE, each key once"),
            (rows_default, "argv: --rows 'STEP2,BASE,SLOW,FRAME,STEPS,FIRST,TRIAL', not FRAME,STEPS,FIRST,TRIAL"),
            (ended_first, "ended 2027-01-01T02:59:59+0000, before it started 2027-01-01T03:00:00+0000"),
            (pid_twice, "a pid twice among the runner and its processes"),
            (a_test_more, "argv: --test not given once"),
            (a_watcher_more, "watchers ['quiet', 'env', 'dash', 'extra'], not the manifest's ['quiet', 'env', 'dash']"),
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
        code, out = self.judge(self.five({3: {"quiet": quiet_log(tops=(("bun", 77, 30.0),))}}))
        self.assertEqual(code, 3, out)
        self.assertIn("bun(77) at 30% (limit 20%)", out)
        self.assertIn("| r3 | B | excused |", out)
        self.assertIn("4 counted runs, not the manifest's 5", out)

    def test_a_busy_end_invalidates_a_run(self):
        code, out = self.judge(self.five({1: {"quiet": quiet_log(load=2.5)}}))
        self.assertEqual(code, 3, out)
        self.assertIn("load 2.5 at the end (limit under 2.0)", out)

    def test_no_quiet_watcher_or_telemetry_invalidates_a_run(self):
        code, out = self.judge(self.five({0: {"quiet": None}, 4: {"env": False}}))
        self.assertEqual(code, 3, out)
        self.assertIn("the quiet watcher's log unreadable (No such file or directory)", out)
        self.assertIn("the env watcher's log unreadable (No such file or directory)", out)
        self.assertIn("watchers ['quiet', 'dash'], not the manifest's ['quiet', 'env', 'dash']", out)

    def test_a_failed_execution_or_another_binary_invalidates_a_run(self):
        code, out = self.judge(self.five({0: {"ok": False}, 1: {"sha": "cd" * 32}}))
        self.assertEqual(code, 3, out)
        self.assertIn("the runner failed it", out)
        self.assertIn("not the manifest's abababababab", out)

    def test_a_missing_cold_process_is_caught(self):
        # The manifest's twelve are read: the twelfth's log and rows missing.
        dirs = self.five({2: {"cold_n": 11}})
        code, out = self.judge(dirs)
        self.assertEqual(code, 3, out)
        r = self.one(dirs[2])
        self.assertIn("13-cold12.log unreadable (No such file or directory)", r.exec_why)
        self.assertIn("cold12: not one first show", r.data_why)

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
                self.assertFalse(r.status() == 'counted')

    def test_the_runs_order_is_the_manifests(self):
        code, out = self.judge(self.five({0: {"order": "B"}, 1: {"order": "A"}}))
        self.assertEqual(code, 3, out)
        self.assertIn("not the manifest's ['A', 'B', 'A', 'B', 'A']", out)

    def test_six_valid_runs_are_not_the_manifests_five(self):
        dirs = self.five() + [make(self.root, "r5", order="B", started="2027-01-01T09:00:00+0000")]
        code, out = self.judge(dirs)
        self.assertEqual(code, 3, out)
        self.assertIn("6 counted runs, not the manifest's 5", out)

    def test_a_manifest_without_its_build_is_refused(self):
        m = dict(MANIFEST)
        del m["build"]
        path = os.path.join(self.root, "bad.json")
        with open(path, "w") as f:
            json.dump(m, f)
        code, out = self.judge([], manifest=path)
        self.assertEqual(code, 2, out)
        self.assertIn("manifest: build missing", out)



class Step3f(unittest.TestCase):
    """Shady's step-3e findings (S3e-P2-1..6, S3e-P3-1), each his
    reproduction."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        self.manifest = os.path.join(self.root, "campaign.json")
        with open(self.manifest, "w") as f:
            json.dump(MANIFEST, f)

    def tearDown(self):
        self.tmp.cleanup()

    judge = Campaign.judge
    five = Campaign.five
    one = Campaign.one

    def manifest_with(self, **kw):
        path = os.path.join(self.root, f"m{len(os.listdir(self.root))}.json")
        with open(path, "w") as f:
            json.dump(dict(MANIFEST, **kw), f)
        return path

    # ── S3e-P2-1: a campaign's verdict never improves as evidence is lost ──

    def test_a_sixth_run_made_incomplete_does_not_pass_five(self):
        # Shady's reproduction: six complete runs (A/B/A/B/A/B) are not
        # five; the sixth's TRIAL row deleted (its count with it) left it
        # valid and incomplete, and the campaign passed.
        dirs = self.five() + [make(self.root, "r5", order="B", started="2027-01-01T05:00:00+0000")]
        code, out = self.judge(dirs)
        self.assertEqual(code, 3, out)
        with open(os.path.join(dirs[5], "rows.txt")) as f:
            lines = f.read().splitlines()
        lines.remove("step2_real_text|TRIAL|real-text|trip|layered|0|usage:switch|1")
        set_rows(dirs[5], lines)
        r = self.one(dirs[5])
        self.assertEqual((r.exec_why, r.env_why, r.status()), ([], [], "blocking"))
        self.assertIn("step2_real_text trip/layered trial 0 usage:switch: no ledger row", r.data_why)
        code, out = self.judge(dirs)
        self.assertEqual(code, 3, out)
        self.assertIn("r5: blocking (not counted and not excused", out)
        # rows.txt alone short a row (its logs whole): the same.
        d = make(self.root, "r6", order="B", started="2027-01-01T06:00:00+0000")
        rewrite(d, "rows.txt", lambda s: s.replace("step2_real_text|TRIAL|real-text|trip|layered|0|usage:switch|1\n", ""))
        rewrite(d, "run.json", lambda s: s.replace('"rows": 10083', '"rows": 10082'))
        self.assertEqual(self.one(d).status(), "blocking")
        self.assertEqual(self.judge(self.five(name="s") + [d])[0], 3)

    def test_an_excused_attempt_is_re_taken_and_its_damage_blocks(self):
        # POLICY: a run invalid by the host's measure is re-taken, not
        # counted. Its evidence must be whole to excuse it.
        noisy = make(self.root, "a0", order="A", started="2027-01-01T00:00:00+0000", quiet=quiet_log(tops=(("rustc", 77, 98.0),)))
        dirs = [noisy] + [make(self.root, f"a{k + 1}", order=o, started=f"2027-01-01T0{k + 1}:00:00+0000") for k, o in enumerate(MANIFEST["order"])]
        self.assertEqual(self.one(noisy).status(), "excused")
        code, out = self.judge(dirs)
        self.assertEqual(code, 0, out)
        self.assertIn("(excused and re-taken: a0)", out)
        # Its quiet log damaged: no longer an excuse.
        rewrite(noisy, "watch-quiet.log", lambda s: s.replace('"samples": 1', '"samples": 2'))
        self.assertEqual(self.one(noisy).status(), "blocking")
        self.assertEqual(self.judge(dirs)[0], 3)

    def test_a_budget_failed_in_a_damaged_run_still_fails(self):
        # Damage that blocks a run doesn't hide its budget failure: its
        # budgets are judged (every run but the excused).
        lines = edit(rows(), lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "7", port_total=400_000)
        dirs = self.five({2: {"lines": lines}})
        for name, fn in (
            ("run.json", lambda s: s[: len(s) // 2]),
            ("watch-quiet.log", lambda s: ""),
            ("rows.txt", lambda s: s.replace("|stream|layered|7|", "|stream|layered|x|")),
            ("01-step2_real_text.log", lambda s: s.replace("|stream|layered|7|", "|stream|layered|x|")),
        ):
            with self.subTest(name):
                path = os.path.join(dirs[2], name)
                with open(path) as f:
                    keep = f.read()
                rewrite(dirs[2], name, fn)
                code, out = self.judge(dirs)
                self.assertEqual(code, 1, out)
                self.assertIn("r2: I6 port reuse stream (layered) max 0.400", out)
                with open(path, "w") as f:
                    f.write(keep)
        # rows.txt gone: its logs' rows judged.
        os.remove(os.path.join(dirs[2], "rows.txt"))
        self.assertEqual(self.judge(dirs)[0], 1)

    # ── S3e-P2-2: every declared watcher's log read ──

    def test_the_dashboards_log_is_read(self):
        # Shady's reproduction: watch-dash.log absent, a directory, not
        # UTF-8, empty, cut short, or not its records: each passed.
        for what, fn in (
            ("absent", None),
            ("a directory", "dir"),
            ("not UTF-8", lambda s: s[:20] + "\udcff" + s[20:]),
            ("empty", lambda s: ""),
            ("cut short", lambda s: s[:-1]),
            ("not telemetry", lambda s: "not telemetry\n"),
            ("WATCH-END dash alone", lambda s: "WATCH-END dash\n"),
            ("its most not its samples'", lambda s: s.replace('"most": {"pid": 1351837, "pct": 55.0}', '"most": {"pid": 1351837, "pct": 5.0}')),
            ("another pid", lambda s: s.replace("3269784", "3269785")),
            ("a sample missing", lambda s: "\n".join(x for x in s.split("\n") if not x.startswith('PIDS-SAMPLE {"k": 2'))),
        ):
            with self.subTest(what):
                dirs = self.five(name=what.replace(" ", "-").replace("'", "") + "-")
                path = os.path.join(dirs[1], "watch-dash.log")
                os.remove(path)
                if fn == "dir":
                    os.mkdir(path)
                elif fn is not None:
                    with open(path, "w", encoding="utf-8", errors="surrogateescape") as f:
                        f.write(fn(dash_log()))
                r = self.one(dirs[1])
                self.assertEqual(r.status(), "blocking", (r.env_why, r.noise_why))
                code, out = self.judge(dirs)
                self.assertEqual(code, 3, out)
        # A read it says failed: whole evidence, a run re-taken.
        r = self.one(make(self.root, "dash-failed", dash=dash_log(failed=["/proc/77/stat: Permission denied"])))
        self.assertEqual(r.status(), "excused")
        self.assertIn("the dashboard's reads failed 1 ways (/proc/77/stat: Permission denied)", r.noise_why)

    def test_every_watcher_has_a_role(self):
        for kw, says in (
            (dict(watchers=["quiet", "env", "dash", "extra"]), "watcher extra has no role (quiet, env or dash): its log would have no contract"),
            (dict(watchers=["quiet", "env"]), "the dash watcher dash is not one of the manifest's watchers"),
            (dict(watchers=["quiet", "env", "dash", "env"]), "the manifest's watchers name one twice"),
            (dict(dash={"watch": "env", "pids": [1]}), "the manifest's quiet, env and dash watchers are not each another"),
            (dict(dash={"watch": "dash", "pids": [1, 1]}), "the manifest's dash names a pid twice"),
            (dict(dash={"watch": "dash", "pids": []}), "dash.pids: 0 items, not 1.."),
        ):
            with self.subTest(says):
                code, out = self.judge([], manifest=self.manifest_with(**kw))
                self.assertEqual(code, 2, out)
                self.assertIn(says, out)
        # Without a dashboard: two watchers, nothing excepted.
        m = {k: v for k, v in MANIFEST.items() if k != "dash"}
        m["watchers"] = ["quiet", "env"]
        path = os.path.join(self.root, "nodash.json")
        with open(path, "w") as f:
            json.dump(m, f)
        dirs = [make(self.root, f"n{k}", order=o, started=f"2027-01-01T0{k}:00:00+0000", manifest=m, quiet=quiet_log(excepted=[])) for k, o in enumerate(m["order"])]
        self.assertEqual(self.judge(dirs, manifest=path)[0], 0)

    def test_the_quiet_log_is_its_samples(self):
        for what, log, says in (
            ("its busiest raised", quiet_log().replace('"most": {"name": "rustc", "pid": 4242, "pct": 4.0}', '"most": {"name": "rustc", "pid": 4242, "pct": 40.0}'), "its busiest"),
            ("its busiest lowered", quiet_log(tops=(("bun", 7, 30.0),)).replace('"pct": 30.0}, "load_end"', '"pct": 3.0}, "load_end"'), "its busiest"),
            ("a sample gone", "\n".join(x for x in quiet_log().split("\n") if not x.startswith('QUIET-SAMPLE {"k": 1'))[: None] + "", "QUIET-SAMPLE 2 where sample 1 is"),
            ("another runner", quiet_log(exclude=77), "it excluded [77], not the runner's pid 900"),
            ("another pid excepted", quiet_log(excepted=[1351837, 4242]), "it excepted [1351837, 4242], not the dashboard's pids"),
            ("no load, no failure", quiet_log(load=None), "no load at the end, and no read failed"),
            ("the old footer", "sample\nWATCH-END other-max rustc 4.0%; load-end 0.40; samples 90\n", "line 1 not a QUIET-SAMPLE record"),
        ):
            with self.subTest(what):
                r = self.one(make(self.root, what.replace(" ", "-"), quiet=log))
                self.assertEqual(r.status(), "blocking", (r.env_why, r.noise_why))
                self.assertTrue(any(says in w for w in r.env_why), r.env_why)
        # Whole, and saying the host wasn't quiet: re-taken.
        for what, log, says in (
            ("busy", quiet_log(tops=(("bun", 7, 30.0),)), "bun(7) at 30% (limit 20%)"),
            ("loaded", quiet_log(load=2.0), "load 2.0 at the end (limit under 2.0)"),
            ("a read failed", quiet_log(load=None, end_failed=["/proc/loadavg: Permission denied"]), "the quiet watcher's reads failed 1 ways (/proc/loadavg: Permission denied)"),
        ):
            with self.subTest(what):
                r = self.one(make(self.root, what.replace(" ", "-"), quiet=log))
                self.assertEqual(r.status(), "excused", (r.env_why, r.noise_why))
                self.assertIn(says, r.noise_why)

    # ── S3e-P2-3: a value another field contradicts ──

    def norm(self):
        """Shady's normalised fixture: the rows already agree as the
        harness's do (fit), each view on screen its population's."""
        return rows()

    def test_a_slow_draw_zeroed_is_caught(self):
        # Shady's reproduction: run 2's stream/layered draw 7 at 50 ms
        # (1 + 30 + 18 ms phases, 1 ms rest), its F13 50 ms; then only its
        # draw set to 0.
        slow = edit(rows(), lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "7", raw=True, draw=50 * MS, layout=MS, prepaint=30 * MS, paint=18 * MS, rest=MS)
        dirs = self.five({2: {"lines": slow}})
        code, out = self.judge(dirs)
        self.assertEqual(code, 0, out)
        self.assertIn("| stream (layered) | 3.000 / 3.000 (550) | 3.000 / 3.000 (550) | 3.000 / 50.000 (550) |", out)
        zero = edit(slow, lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "7", raw=True, draw=0)
        set_rows(dirs[2], own(zero, "r2"))
        r = self.one(dirs[2])
        self.assertEqual(r.status(), "blocking")
        self.assertTrue(any("its phases 49000000 ns, more than its draw 0" in w for w in r.data_why), r.data_why)
        self.assertEqual(self.judge(dirs)[0], 3)

    def test_each_relation_the_harness_keeps_is_checked(self):
        at = lambda d: d["drive"] == "value" and d["win"] == "layered" and d["i"] == "3"
        for what, kw, says in (
            ("a rest not the draw's less its phases", dict(rest=1), "its rest 1 ns, not its draw less its phases"),
            ("phases over the draw", dict(draw=1), "more than its draw 1"),
            ("the app's prepaint over its phase", dict(app_pre=9 * MS), "the app's element 9000000/200000 ns, more than its phases"),
            ("the app's paint over its phase", dict(app_paint=9 * MS), "the app's element 1000000/9000000 ns, more than its phases"),
            ("the port's work over the phases", dict(port_total=9 * MS, port_views=MS), "the port's work 9000000 ns, more than the draw's phases"),
            ("a fresh port, no page view", dict(renders=REUSE_APP), "a fresh port, no page view rendered"),
        ):
            with self.subTest(what):
                r = self.one(make(self.root, what.replace(" ", "-").replace("'", ""), lines=edit(rows(), at, raw=True, **kw)))
                self.assertEqual(r.status(), "blocking")
                self.assertTrue(any(says in w for w in r.data_why), r.data_why)

    def test_a_view_on_screen_not_its_populations_is_caught(self):
        # Shady's probe: a stream draw's view changed to another (its
        # producer's is the session's: split_page focuses the session's
        # pane); and every one of them.
        for what, match in (("one", lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "9"), ("all", lambda d: d["drive"] == "stream")):
            for view in ("page", "usage", "view"):
                with self.subTest(f"{what} {view}"):
                    r = self.one(make(self.root, f"v-{what}-{view}", lines=edit(rows(), match, dest=view)))
                    self.assertEqual(r.status(), "blocking")
                    self.assertTrue(any(f"with {view} on screen, not session" in w for w in r.data_why), r.data_why)
        r = self.one(make(self.root, "v-trip", lines=edit(rows(), lambda d: d["drive"] == "trip" and d["step"] == "usage:next" and d["n"] == "5", dest="page")))
        self.assertTrue(any("with page on screen, not usage" in w for w in r.data_why), r.data_why)

    def test_a_trials_steps_out_of_order_are_caught(self):
        # Shady's probe: the first trip/layered trial's usage:switch and
        # usage:next labels swapped; indices, trials and counts intact.
        first = lambda step: lambda d: d["drive"] == "trip" and d["win"] == "layered" and d["n"] == "0" and d["step"] == step
        lines = edit(edit(edit(rows(), first("usage:switch"), step="x"), first("usage:next"), step="usage:switch"), first("x"), step="usage:next")
        r = self.one(make(self.root, "swap", lines=lines))
        self.assertEqual(r.status(), "blocking")
        self.assertIn("step2_real_text trip/layered: draws out of order (draw 1: trial 0 usage:switch after trial 0 usage:next)", r.data_why)
        # A first show's next before its open.
        lines = edit(edit(edit(rows(), lambda d: d["proc"] == "cold4" and d["i"] == "1", step="x"), lambda d: d["proc"] == "cold4" and d["i"] == "2", step="first:open"), lambda d: d["proc"] == "cold4" and d["step"] == "x", step="first:next")
        r = self.one(make(self.root, "swap2", lines=lines))
        self.assertIn("cold4 first_cold/-: draws out of order (draw 2: trial 0 first:open after trial 0 first:next)", r.data_why)

    # ── S3e-P2-4: the binary hashed is the binary run ──

    def test_the_binary_is_bound_to_what_ran(self):
        def bent(fn):
            d = make(self.root, f"b{len(os.listdir(self.root))}")
            with open(os.path.join(d, "run.json")) as f:
                run = json.load(f)
            fn(run)
            with open(os.path.join(d, "run.json"), "w") as f:
                json.dump(run, f)
            r = self.one(d)
            self.assertEqual(r.status(), "blocking")
            return r.exec_why

        def path(run):
            # Shady's reproduction A: bin.path another file's.
            run["bin"]["path"] = "/wrong/other_binary"

        def real(run):
            run["bin"]["realpath"] = "/b/deps/other"

        def cwd(run):
            run["bin"]["cwd"] = "/w"

        def arg(run):
            run["bin"]["arg"] = "./synaps_desktop"

        def proc(run):
            run["processes"][3]["argv"][3] = "/b/deps/other"

        for fn, says in (
            (path, "bin.path '/wrong/other_binary': not bin.arg"),
            (real, "bin.exec"),
            (cwd, "bin.arg '../../target/release/deps/synaps_desktop-0123456789abcdef' from '/w': not --bin"),
            (arg, "bin.arg './synaps_desktop' from '/w/crates/synaps-desktop': not --bin"),
            (proc, "cold3: its argv"),
        ):
            with self.subTest(fn.__name__):
                why = bent(fn)
                self.assertTrue(any(says in w for w in why), why)
        # A relative path that isn't normal isn't a path the runner wrote.
        self.assertTrue(any("bin.path" in w for w in bent(lambda run: run["bin"].update(path="/w/crates/../crates/x"))))

    # ── S3e-P2-5: an exemption excuses only a source not there ──

    def test_an_exemption_never_excuses_a_reading_there(self):
        # Shady's reproduction: exempt temp_core; {n: 90, max: 400} caught,
        # then n 89 hid it. And an exempt frequency read once, out of order.
        path = self.manifest_with(env={"watch": "env", "cpu": 6, "exempt": ["temp_core", "freq", "sibling_busy", "temp_pkg"]})
        for what, run, says in (
            ("temp_core 400 C, 89 of 90 read", dict(ENVRUN, temp_core=dict(src(89, max=400.0), absent=1, absent_why="x")), "temp_core not a reading: max 400.0"),
            ("freq once, out of order", dict(ENVRUN, freq=dict(src(1, min=9.0, median=4.0, max=3.0), absent=89, absent_why="x")), "freq not a reading: min 9.0, median 4.0, max 3.0"),
            ("sibling busy over 100", dict(ENVRUN, sibling_busy=dict(src(1, mean=101.0, max=2.0), absent=89, absent_why="x")), "sibling_busy not a reading"),
            ("a package at -8 C", dict(ENVRUN, temp_pkg=dict(src(1, max=-8.0), absent=89, absent_why="x")), "temp_pkg not a reading"),
            ("a core at 300 C", dict(ENVRUN, temp_core=dict(src(1, max=300.0), absent=89, absent_why="x")), "temp_core not a reading"),
        ):
            with self.subTest(what):
                r = summary.Run(make(self.root, what.replace(" ", "-"), env=env_log(run)), summary.load_manifest(path))
                self.assertEqual(r.status(), "blocking", (r.env_why, r.noise_why))
                self.assertTrue(any(says in w for w in r.env_why), r.env_why)
        # Not there in some samples, exempt: excused; read and failed: not.
        r = summary.Run(make(self.root, "exempt-absent", env=env_log(dict(ENVRUN, temp_core=dict(src(89, max=58.0), absent=1, absent_why="x")))), summary.load_manifest(path))
        self.assertEqual(r.status(), "counted", (r.env_why, r.noise_why))
        r = summary.Run(make(self.root, "exempt-failed", env=env_log(dict(ENVRUN, temp_core=dict(src(89, max=58.0), failed=1, why="Permission denied")))), summary.load_manifest(path))
        self.assertEqual(r.status(), "excused")
        self.assertIn("machine telemetry: temp_core not read in 1 of 90 samples (Permission denied)", r.noise_why)

    def test_every_source_n_and_value_and_exemption(self):
        # Each sampled source read in 0, 1, samples-1, samples and
        # samples+1 samples (the rest not there), its readings good or
        # contradictory, exempt or not.
        good = {"freq": dict(min=4.4, median=4.6, max=4.6), "sibling_busy": dict(max=3.0, mean=0.5), "temp_pkg": dict(max=61.0), "temp_core": dict(max=58.0)}
        badv = {"freq": dict(min=4.6, median=4.4, max=4.6), "sibling_busy": dict(max=3.0, mean=5.0), "temp_pkg": dict(max=0.0), "temp_core": dict(max=151.0)}
        m = {ex: summary.load_manifest(self.manifest_with(env={"watch": "env", "cpu": 6, **({"exempt": [k for k in good]} if ex else {})})) for ex in (False, True)}
        k_ = 0
        for k in good:
            for n in (0, 1, 89, 90, 91):
                for vals in (good, badv):
                    for ex in (False, True):
                        s = dict(src(n, **vals[k]), absent=max(0, 90 - n), absent_why="no such sensor" if n < 90 else None)
                        if n == 0:
                            s = {f: s[f] for f in ("n", "absent", "absent_why", "failed", "why")}
                        k_ += 1
                        r = summary.Run(make(self.root, f"e{k_}", env=env_log(dict(ENVRUN, **{k: s}))), m[ex])
                        want = "blocking" if n > 90 or (n and vals is badv) else "excused" if n < 90 and not ex else "counted"
                        self.assertEqual(r.status(), want, (k, n, vals is badv, ex, r.env_why, r.noise_why))

    # ── S3e-P3-1: malformed input is a verdict, never a crash ──

    def test_malformed_input_is_a_verdict(self):
        def bent(fn, name="run.json"):
            d = make(self.root, f"p{len(os.listdir(self.root))}")
            rewrite(d, name, fn)
            r = self.one(d)
            self.assertEqual(r.status(), "blocking")
            return r

        # Shady's reproductions: argv [], an integer of 401 digits, a draw
        # of 400 nines and of 4301 digits.
        r = bent(lambda s: re.sub(r'"argv": \[[^\]]*\]', '"argv": []', s, count=1))
        self.assertTrue(any("argv: 0 items" in w for w in r.exec_why), r.exec_why)
        r = bent(lambda s: s.replace('"seconds": 1.5', '"seconds": 1' + "0" * 400, 1))
        self.assertTrue(any("past 64 bits" in w for w in r.exec_why), r.exec_why)
        for digits in (400, 4301):
            for name in ("rows.txt", "01-step2_real_text.log"):
                r = bent(lambda s: s.replace("|stream|layered|3|stream|3|session|app1/pane0/uncached0/live0/page0|reuse|3000000|", "|stream|layered|3|stream|3|session|app1/pane0/uncached0/live0/page0|reuse|" + "9" * digits + "|", 1), name)
                self.assertTrue(r.data_why)
        self.assertEqual(self.judge(self.five({1: {"env": env_log().replace('"samples": 90', '"samples": 1' + "0" * 30)}}))[0], 3)
        # The runner is measure-run.py: the same flags after another
        # program are not its.
        r = bent(lambda s: s.replace("/measure-run.py", "/measure-runs.py", 1))
        self.assertTrue(any("not measure-run.py's flags" in w for w in r.exec_why), r.exec_why)
        # A row's natural is within 64 bits, to the last one: 2^64 - 1 is
        # one, 2^64 (as many digits) isn't, in a row or as a pid.
        self.assertEqual((summary.nat_text(str(2**64 - 1)), summary.nat_text(str(2**64)), summary.nat_text("9" * 20)), (True, False, False))
        for name in ("rows.txt", "01-step2_real_text.log"):
            r = bent(lambda s: s.replace("|stream|layered|3|stream|3|session|app1/pane0/uncached0/live0/page0|reuse|3000000|", "|stream|layered|3|stream|3|session|app1/pane0/uncached0/live0/page0|reuse|" + str(2**64) + "|", 1), name)
            self.assertTrue(r.data_why)


SLOW = "I6 port reuse stream (layered) max 0.400 ms (limit 0.25)"


def slow_rows(**kw):
    """A run's rows with its stream/layered draw 1's port 0.400 ms: over
    its 0.250 ms budget, in both copies of its rows."""
    return edit(rows(**kw), lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "1", port_total=400_000)


class Step3g(unittest.TestCase):
    """Shady's step-3f findings (S3f-P2-1, P2-3, P2-4's record, P3-1),
    each his reproduction. S3f-P2-2 is measure-env-test.py's; P2-4's
    runner, measure-run-test.sh's."""

    setUp = Step3f.setUp
    tearDown = Step3f.tearDown
    judge = Campaign.judge
    five = Campaign.five
    one = Campaign.one
    manifest_with = Step3f.manifest_with

    # ── S3f-P2-1: damaged metadata never erases an intact failure ──

    def test_a_damaged_process_name_keeps_its_runs_failure(self):
        # Shady's reproduction, at the real population sizes: five runs,
        # run 2's draw over its budget in both copies of its rows; then
        # one value of run 2's run.json, its principal's name.
        dirs = self.five({2: {"lines": slow_rows()}}, name="p")
        code, out = self.judge(dirs)
        self.assertEqual(code, 1, out)
        self.assertIn(f"p2: {SLOW}", out)
        raw = self.one(dirs[2]).raw_frames
        rewrite(dirs[2], "run.json", lambda s: s.replace('"name": "step2_real_text"', '"name": "step2_real_textx"', 1))
        code, out = self.judge(dirs)
        self.assertEqual(code, 1, out)
        self.assertIn(f"p2: {SLOW}", out)
        r = self.one(dirs[2])
        self.assertEqual(r.status(), "blocking")
        self.assertTrue(any("processes" in w for w in r.exec_why), r.exec_why)
        # Its execution's record damaged, not its other evidence: the
        # telemetry is judged against the manifest's processes, whole.
        self.assertEqual((r.env_why, r.noise_why), ([], []))
        # Every row read, under the manifest's names: none lost.
        self.assertEqual((r.raw_frames, sum(v[0] for _, v in r.f13 if v)), (raw, raw))
        self.assertFalse(any("did not run" in w for w in r.data_why), r.data_why)

    def test_every_process_identity_damaged_keeps_its_runs_failure(self):
        # Each process's name, test, pid and log in run.json, each another
        # process's or a fresh one: the failure in its intact rows stands.
        dirs = self.five({2: {"lines": slow_rows()}}, name="q")
        path = os.path.join(dirs[2], "run.json")
        with open(path) as f:
            keep = f.read()
        run = json.loads(keep)
        names = [p["name"] for p in run["processes"]]
        for k in (0, 1, 12):
            for field, vals in (
                ("name", [names[0] + "x", names[1], names[(k + 1) % 13], "cold13"]),
                ("test", [TEST, COLD, TEST + "x"]),
                ("pid", [RUNNER, PID + (k + 1) % 13, DASH[0]]),
                ("log", [run["processes"][(k + 1) % 13]["log"], "01-x.log"]),
            ):
                for v in vals:
                    if v == run["processes"][k][field]:
                        continue
                    with self.subTest(process=k, field=field, value=v):
                        bent = json.loads(keep)
                        bent["processes"][k][field] = v
                        with open(path, "w") as f:
                            json.dump(bent, f, indent=1)
                        code, out = self.judge(dirs)
                        self.assertEqual(code, 1, out)
                        self.assertIn(f"q2: {SLOW}", out)
                        self.assertEqual(self.one(dirs[2]).status(), "blocking")
        with open(path, "w") as f:
            f.write(keep)

    # ── S3f-P2-3: a known identity is never the quiet watcher's "other" ──

    def test_an_excluded_pid_in_a_quiet_sample_is_caught(self):
        # Shady's reproduction: five passing runs; run 0's third sample's
        # busiest (2.5%, below its most) given the runner's pid, 900.
        dirs = self.five(name="s")
        self.assertEqual(self.judge(dirs)[0], 0)
        rewrite(dirs[0], "watch-quiet.log", lambda s: s.replace('"k": 3, "top": {"name": "rustc", "pid": 4242', '"k": 3, "top": {"name": "rustc", "pid": 900', 1))
        r = self.one(dirs[0])
        self.assertEqual(r.status(), "blocking")
        self.assertTrue(any("900" in w and "runner" in w for w in r.env_why), r.env_why)
        self.assertEqual(self.judge(dirs)[0], 3)

    def test_a_known_identity_as_the_busiest_never_excuses_a_failure(self):
        # Shady's second: the producer's log, its 98% busiest the runner,
        # a measured process or a dashboard pid. Each blocks the run
        # (never excused); beside five passing runs, the campaign fails.
        dirs = self.five(name="t")
        for who, pid in (("the runner", RUNNER), ("the principal", PID), ("cold5", PID + 5), ("the dashboard", DASH[0]), ("the dashboard", DASH[1])):
            for pct in (98.0, 3.0):
                with self.subTest(who=who, pid=pid, pct=pct):
                    d = make(self.root, f"x{len(os.listdir(self.root))}", lines=slow_rows(), started="2026-12-31T23:00:00+0000", quiet=quiet_log(tops=(("rustc", 4242, 1.0), ("synaps", pid, pct))))
                    r = self.one(d)
                    self.assertEqual(r.status(), "blocking", (r.env_why, r.noise_why))
                    self.assertTrue(any(str(pid) in w for w in r.env_why), r.env_why)
                    code, out = self.judge([d] + dirs)
                    self.assertEqual(code, 1, out)
                    self.assertIn(SLOW, out)
        # Its busiest's footer too.
        d = make(self.root, "y", quiet=quiet_log(tops=(("synaps", PID + 2, 1.0),)))
        self.assertEqual(self.one(d).status(), "blocking")
        # run.json unreadable: the pids the watcher itself excluded and
        # excepted are still known.
        for pid, says in ((RUNNER, "the runner's, which it excluded (pid 900)"), (DASH[1], "the dashboard's, which it excepted (pid 3269784)")):
            d = make(self.root, f"y{pid}", quiet=quiet_log(tops=(("synaps", pid, 1.0), ("rustc", 4242, 2.0))))
            os.remove(os.path.join(d, "run.json"))
            r = self.one(d)
            self.assertTrue(any(says in w for w in r.env_why), r.env_why)

    # ── S3f-P2-4: the binary run is the snapshot hashed ──

    def test_every_process_ran_the_snapshot_hashed(self):
        def ran(path):
            def fn(run):
                run["bin"]["exec"] = path
                for p in run["processes"]:
                    p["argv"][3] = path
            return fn

        # The runner snapshots --bin (bin.exec), hashes and runs that copy:
        # a process that ran another file, the source's realpath among
        # them (an older runner, nothing snapshotted), blocks the run.
        d = make(self.root, "z", exec_=SNAP)
        self.assertEqual(self.one(d).status(), "counted", self.one(d).exec_why)
        for what, fn, says in (
            ("a process ran the source", lambda run: run["processes"][2]["argv"].__setitem__(3, REAL), "cold2: its argv"),
            ("every process ran the source", lambda run: [p["argv"].__setitem__(3, REAL) for p in run["processes"]], "its argv"),
            # bin.exec another file, every process's argv running it: its
            # own checks alone.
            ("no snapshot", ran(REAL), "not a copy of"),
            ("its path, no snapshot", ran(BIN), "not a copy of"),
            ("a copy of another name", ran("/b/deps/.measure-run-900-x1y2/other"), "not a copy of"),
            ("a copy elsewhere", ran("/tmp/.measure-run-900-x1y2/synaps_desktop-0123456789abcdef"), "not a copy of"),
            ("another runner's copy", ran("/b/deps/.measure-run-901-x1y2/synaps_desktop-0123456789abcdef"), "not a copy of"),
            ("not the runner's directory", ran("/b/deps/x/synaps_desktop-0123456789abcdef"), "not a copy of"),
            ("not absolute", ran("snap/synaps_desktop-0123456789abcdef"), "bin"),
            ("a NUL in it", ran("/b/deps/.measure-run-900-x\x00/synaps_desktop-0123456789abcdef"), "bin"),
            ("none recorded", lambda run: run["bin"].pop("exec"), "bin"),
        ):
            with self.subTest(what):
                e = make(self.root, f"z{len(os.listdir(self.root))}", exec_=SNAP)
                path = os.path.join(e, "run.json")
                with open(path) as f:
                    run = json.load(f)
                fn(run)
                with open(path, "w") as f:
                    json.dump(run, f)
                r = self.one(e)
                self.assertEqual(r.status(), "blocking")
                self.assertTrue(any(says in w for w in r.exec_why), r.exec_why)

    # ── S3f-P3-1: a name that can't be a file's is a verdict ──

    def test_a_nul_in_a_process_name_is_a_verdict(self):
        # Shady's reproduction: processes[0].name "bad\u0000name". A name,
        # a test, a log's name: its identifier's schema, not any text.
        fields = (
            (("processes", 0, "name"), "step2_real_text"),
            (("processes", 3, "test"), COLD),
            (("processes", 1, "log"), "02-cold1.log"),
            (("watchers", 0, "name"), "quiet"),
            (("watchers", 2, "log"), "watch-dash.log"),
            (("expected", "tests", 0), TEST),
            (("expected", "cold"), COLD),
        )
        for at, good in fields:
            for v in ("bad\u0000name", "a/b", "..", "", "x\ny", "bad\udcffname", good + " ", good.replace("_", "-", 1) + "-", "../" + good):
                with self.subTest(at=at, value=v):
                    d = make(self.root, f"n{len(os.listdir(self.root))}")
                    path = os.path.join(d, "run.json")
                    with open(path) as f:
                        run = json.load(f)
                    up = run
                    for k in at[:-1]:
                        up = up[k]
                    up[at[-1]] = v
                    with open(path, "w") as f:
                        json.dump(run, f)
                    r = self.one(d)
                    self.assertEqual(r.status(), "blocking")
                    # A lone surrogate is no text at all (S3g-P3-1): the
                    # record is refused as it's read, before its schema.
                    says = ("run.json a lone surrogate",) if "\udcff" in v else ("run.json run.json not the runner's record", "run.json not the runner's record")
                    self.assertTrue(any(w.startswith(says) for w in r.exec_why), r.exec_why)
        # A path no file can have is unreadable, said so: never a traceback.
        with self.assertRaises(summary.Bad):
            summary.read_text(os.path.join(self.root, "a\x00b"))
        with self.assertRaises(summary.Bad):
            summary.read_text(os.path.join(self.root, "a\udcffb"))
        # The manifest's tests: a test's path.
        for v in ("a\u0000b", "a/b", "", TEST + " "):
            with self.subTest(manifest=v):
                with self.assertRaises(ValueError):
                    summary.load_manifest(self.manifest_with(candidate=dict(MANIFEST["candidate"], test=v)))
                with self.assertRaises(ValueError):
                    summary.load_manifest(self.manifest_with(candidate=dict(MANIFEST["candidate"], cold=v)))


class Fuzz(unittest.TestCase):
    """S3e-P3-1: every parser fails closed on any input, with a message,
    never a traceback: random inputs (seeded) to the JSON reader, the
    schemas, the CPU lists (the summary's and the collector's), the times,
    the naturals, the runner's argv and a FRAME row."""

    R = random.Random(1593)
    ALPHABET = "0123456789-,.eE+x []{}\":'\\n\t²٣ \u00a0abcnulltruefalseNaNInfinity"

    def text(self, n=None):
        n = self.R.randint(0, 40) if n is None else n
        return "".join(self.R.choice(self.ALPHABET) for _ in range(n))

    def value(self, depth=0):
        k = self.R.randint(0, 9 if depth < 3 else 7)
        return [
            lambda: None,
            lambda: self.R.choice([True, False]),
            lambda: self.R.randint(-(2**70), 2**70),
            lambda: self.R.choice([self.R.random() * 10.0 ** self.R.randint(-5, 300), float("nan"), float("inf"), -0.0]),
            lambda: self.text(),
            lambda: "1" * self.R.randint(1, 5000),
            lambda: [],
            lambda: {},
            lambda: [self.value(depth + 1) for _ in range(self.R.randint(1, 4))],
            lambda: {self.text(5): self.value(depth + 1) for _ in range(self.R.randint(1, 4))},
        ][k]()

    def mutate(self, s):
        s = list(s)
        for _ in range(self.R.randint(1, 4)):
            at = self.R.randint(0, len(s))
            op = self.R.randint(0, 2)
            if op == 0:
                s.insert(at, self.text(self.R.randint(1, 6)))
            elif op == 1 and at < len(s):
                del s[at]
            elif at < len(s):
                s[at] = self.text(1)
        return "".join(s)

    def test_the_json_reader(self):
        docs = [json.dumps(ENVRUN), json.dumps(STATIC), quiet_log().split("\n")[0][13:], "[" * 100_000 + "]" * 100_000, "1" * 5000, "-" + "9" * 21, "1e999", "[NaN]"]
        for k in range(1500):
            doc = self.mutate(self.R.choice(docs)) if k else docs[3]
            try:
                summary.strict_json(doc)
            except summary.Bad as e:
                self.assertTrue(str(e))

    def test_the_schemas_and_predicates(self):
        schemas = [summary.RUN, summary.ENV_RUN, summary.ENV_STATIC, summary.QUIET_SAMPLE, summary.QUIET_END, summary.PIDS_SAMPLE, summary.PIDS_END, summary.MANIFEST]
        for _ in range(800):
            v = self.value()
            for s in schemas:
                self.assertIsInstance(summary.shape(v, s), list)
            for p in (summary.cpu_list, summary.count, summary.finite, summary.pct, summary.abspath, summary.hex64, summary.word):
                self.assertIn(p(v), (True, False))
            self.assertIsNone(summary.when(v)) if not isinstance(v, str) else summary.when(v)

    def test_the_cpu_lists_naturals_and_times(self):
        for k in range(8000):
            s = self.text() if k % 3 else self.mutate(self.R.choice(["0-11", "6", "0-3,6,8-11", "4095", "2024-01-01T03:00:00+0000"]))
            got = summary.cpu_list(s)
            self.assertIn(got, (True, False))
            c = collector_cpus(s)
            self.assertTrue(c is None or isinstance(c, set))
            # The two agree: a list to one is a list to the other.
            self.assertEqual(got, c is not None, s)
            self.assertIn(summary.nat_text(s), (True, False))
            w = summary.when(s)
            self.assertTrue(w is None or w.tzinfo is not None)

    def test_the_runners_argv(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        mpath = os.path.join(tmp.name, "m.json")
        with open(mpath, "w") as f:
            json.dump(MANIFEST, f)
        m = summary.load_manifest(mpath)
        d = make(tmp.name, "x")
        with open(os.path.join(d, "run.json")) as f:
            run = json.load(f)
        flags = list(summary.FLAGS) + ["--bogus", "-", "--"]
        for k in range(150):
            argv = list(run["argv"])
            for _ in range(self.R.randint(1, 4)):
                op = self.R.randint(0, 3)
                at = self.R.randint(0, len(argv))
                if op == 0:
                    argv.insert(at, self.R.choice(flags + [self.text(), self.value()]))
                elif op == 1 and argv:
                    del argv[min(at, len(argv) - 1)]
                elif op == 2 and argv:
                    argv[min(at, len(argv) - 1)] = self.R.choice([self.text(), "1" * 5000, "nan", "1e999", "-1", "=", "STEP2_FIRST=", self.value()])
                else:
                    argv = argv[: self.R.randint(0, len(argv))]
            with open(os.path.join(d, "run.json"), "w") as f:
                json.dump(dict(run, argv=argv), f)
            r = summary.Run(d, m)
            # Where the run's output went and its timeouts are its own:
            # another value is another honest run's. Anything else blocks.
            if same(argv) != same(run["argv"]):
                self.assertEqual(r.status(), "blocking", argv)
                self.assertTrue(r.exec_why)
            else:
                self.assertIn(r.status(), ("counted", "blocking"))

    def test_any_string_in_any_field_of_a_record(self):
        # S3f-P3-1: every string of run.json and of every watcher's record
        # given characters no file's name may hold (NUL, a lone surrogate,
        # '/', '..', controls): a verdict, never a traceback.
        odd = ["\x00", "a\x00b", "/", "..", "a/../b", "\n", "\udcff", "\u2028", "\x7f", " ", "\t"]
        with small():
            tmp = tempfile.TemporaryDirectory()
            self.addCleanup(tmp.cleanup)
            mpath = os.path.join(tmp.name, "m.json")
            with open(mpath, "w") as f:
                json.dump(SMALL, f)
            m = summary.load_manifest(mpath)
            d = make(tmp.name, "x", manifest=SMALL, cold_n=2, env=env_log(envrun(SMALL_PROCS)))
            files = read_dir(d)
            n = 0
            for name, text in files.items():
                docs = [(None, json.loads(text))] if name == "run.json" else [(k, json.loads(x.partition(" {")[1] + x.partition(" {")[2])) for k, x in enumerate(text.splitlines()) if " {" in x] if name.startswith("watch-") else []
                for k, doc in docs:
                    def walk(v, path):
                        for key, x in v.items() if isinstance(v, dict) else enumerate(v) if isinstance(v, list) else ():
                            if isinstance(x, str):
                                yield path + (key,)
                            yield from walk(x, path + (key,))
                    for path, o in [(path, o) for path in walk(doc, ()) for o in odd]:
                        bent = json.loads(json.dumps(doc))
                        at = bent
                        for key in path[:-1]:
                            at = at[key]
                        at[path[-1]] = at[path[-1]][: self.R.randint(0, 3)] + o + self.text(self.R.randint(0, 3))
                        if k is None:
                            new = json.dumps(bent)
                        else:
                            lines = text.splitlines()
                            lines[k] = lines[k].partition(" {")[0] + " " + json.dumps(bent)
                            new = "".join(x + "\n" for x in lines)
                        damaged(d, files, name, new, {})
                        n += 1
                        try:
                            r = summary.Run(d, m)
                            self.assertIn(r.status(), ("counted", "excused", "blocking"))
                        except Exception as e:
                            self.fail(f"{name} {path}: {type(e).__name__}: {e}")
            self.assertGreater(n, 1000)

    def test_a_frame_row(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        mpath = os.path.join(tmp.name, "m.json")
        with open(mpath, "w") as f:
            json.dump(MANIFEST, f)
        m = summary.load_manifest(mpath)
        base = rows()
        k0 = next(k for k, x in enumerate(base) if "|stream|layered|3|" in x)
        for k in range(80):
            p = base[k0].split("|")
            for _ in range(self.R.randint(1, 3)):
                p[self.R.randint(3, len(p) - 1)] = self.R.choice([self.text(), "1" * self.R.choice([19, 20, 21, 400, 4301]), "-0", "0" + str(self.R.randint(1, 9)), "٣", "²"])
            d = make(tmp.name, f"f{k}", lines=base[:k0] + ["|".join(p)] + base[k0 + 1 :])
            self.assertEqual(summary.Run(d, m).status(), "blocking", p)
            shutil.rmtree(d)


def same(argv):
    """The runner's argv as what the summary binds: its flags and values
    but --out's and the timeouts'."""
    if not argv or not all(isinstance(x, str) for x in argv) or len(argv) % 2 == 0:
        return argv
    pairs = list(zip(argv[1::2], argv[2::2]))
    return [argv[0]] + [p for p in pairs if p[0] not in ("--out", "--timeout", "--cold-timeout")] + [p[0] for p in pairs]


def collector_cpus(s):
    return COLLECTOR.cpus(s)


_spec = importlib.util.spec_from_file_location("collector", os.path.join(os.path.dirname(__file__), "measure-env.py"))
COLLECTOR = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(COLLECTOR)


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


def json_corruptions(doc, near=True):
    """(what, its text) for each single corruption of JSON document `doc`:
    every value dropped and replaced by one outside its type or range;
    every integer one more and one less (`near`: what a record it agrees
    with contradicts); every list's element duplicated and moved past its
    neighbour; every key written twice and renamed; every name (and
    argv's every flag) renamed; and the whole not its record."""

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
        if near and type(val) is int and name not in INDEPENDENT:
            for d in (1, -1):
                if val + d >= 0:
                    yield f"{name} {val + d} (near)", variant(path, put(val + d))
    text = dumps(doc)
    for what, junk in (("empty", ""), ("a list", "[]"), ("null", "null"), ("cut short", text[: len(text) // 2])):
        yield f"the record {what}", junk


# The integers no other record agrees with: a value one off is another
# honest run's (THREAT-MODEL.md: out of scope), not damage.
INDEPENDENT = {"bin/size", "bin/mtime", "throttle/core", "throttle/package"} | {f"processes/{k}/seconds" for k in range(13)}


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


def row_junk(p, f):
    return ["", "x", "1.5", "-1", "1" + "0" * 30] if f >= 3 else []


# A FRAME row's fields another of its fields, its population or its
# trial's order contradicts, by index (summary.FIELDS after proc, tag,
# text, drive, win): i, step, n, dest, renders, port, draw, layout,
# prepaint, paint, rest. Its own measures within their bounds (the port's
# work, the app's element) are independent: one off is another honest
# draw's.
FRAME_DEPENDENT = {F.index(k) for k in ("i", "step", "n", "dest", "renders", "port", "draw", "layout", "prepaint", "paint", "rest")}
LABELS = {"step": ["usage:next", "page:switch", "first:next", "first:open", "stream"], "dest": ["page", "usage", "session"], "port": ["fresh", "reuse", "none"]}


def frame_contradictions(lines):
    """(what, lines) for each FRAME row's dependent field one off (a
    number) or another of its labels, everywhere the row is: as the
    harness itself would have written it wrong. A drive's step (n) has no
    ledger of its own: there, a step past its last; a page view's renders,
    the other side of its port's (a page rendered or not)."""
    for k, line in enumerate(lines):
        p = line.split("|")
        if p[1] != "FRAME":
            continue
        for f in sorted(FRAME_DEPENDENT):
            name = F[f]
            if name == "n" and p[3] in summary.DRIVES:
                vals = [str(summary.DRIVES[p[3]][0])]
            elif name == "renders":
                vals = [p[f][:-1] + ("0" if p[f].endswith("page1") else "1")]
            else:
                vals = [x for x in LABELS[name] if x != p[f]] if name in LABELS else [str(int(p[f]) + d) for d in (1, -1) if int(p[f]) + d >= 0]
            for v in vals:
                yield f"line {k} {name} {p[f]!r} -> {v!r}", lines[:k] + ["|".join(p[:f] + [v] + p[f + 1 :])] + lines[k + 1 :]


def record_lines(lines, kinds, near=True):
    """(what, lines) for each single corruption of a record log: each
    line dropped, duplicated, moved; each record's JSON corrupted; each
    record's tag renamed; `kinds`: line index -> its tag."""
    for what, new in line_corruptions(lines, lambda p, f: [], lambda x: "rec", lambda p, f: []):
        yield what, new
    for k, tag in kinds.items():
        rec = json.loads(lines[k][len(tag) + 1 :])
        for what, text in json_corruptions(rec, near):
            yield f"{tag} {k}: {what}", lines[:k] + [f"{tag} {text}"] + lines[k + 1 :]
        yield f"{tag} {k} renamed", lines[:k] + [lines[k].replace(tag, tag + "S", 1)] + lines[k + 1 :]


def corruptions(files):
    """(file, what, its new text: None if gone, a list: a directory, and
    the files it rewrote with it) for every single corruption of a good
    run's files."""
    rows_ = files["rows.txt"].splitlines()
    run = json.loads(files["run.json"])
    lines_of = lambda text: "".join(x + "\n" for x in text)
    for what, new in line_corruptions(rows_, row_ids, row_kin, row_junk):
        # As the runner would have written it: its row count the file's.
        yield "rows.txt", what, lines_of(new), {"run.json": json.dumps(dict(run, rows=len(new)))}
    for what, new in frame_contradictions(rows_):
        # The harness's own row wrong: rows.txt and its log agree.
        procs = {p["name"]: p for p in run["processes"]}
        log = {}
        for p in procs.values():
            mine = [x.split("|", 1)[1] for x in new if x.split("|", 1)[0] == p["name"]]
            log[p["log"]] = log_of(p["test"], mine)
        yield "rows.txt", f"everywhere: {what}", lines_of(new), log
    for what, text in json_corruptions(run):
        yield "run.json", what, text, {}
    for p in run["processes"]:
        log = files[p["log"]].split("\n")
        rows_at = [k for k, x in enumerate(log) if "|" in x]
        for k in rows_at[:4] + rows_at[-2:]:
            for what, new in ((f"row {k} dropped", log[:k] + log[k + 1 :]), (f"row {k} duplicated", log[: k + 1] + log[k:]), (f"row {k} a field 'x'", log[:k] + [log[k].rsplit("|", 1)[0] + "|x"] + log[k + 1 :])):
                yield p["log"], what, "\n".join(new), {}
        for k, x in enumerate(log):
            if x.startswith(("running ", "test result:")):
                yield p["log"], f"line {k} dropped", "\n".join(log[:k] + log[k + 1 :]), {}
                yield p["log"], f"line {k} duplicated", "\n".join(log[: k + 1] + log[k:]), {}
    env = files["watch-env.log"].splitlines()
    for what, new in record_lines(env[:3] + ["WATCH-END"], {0: "ENV-STATIC start", 1: "ENV-RUN", 2: "ENV-STATIC end"}):
        yield "watch-env.log", what, lines_of(new[:-1] + [env[3]] if new[-1:] == ["WATCH-END"] else new), {}
    n = env[3].rsplit(" ", 1)[1]
    for v in ("", "x", "-1", "1.5", str(int(n) + 1), str(int(n) - 1), "1" + "0" * 30):
        yield "watch-env.log", f"WATCH-END samples {v!r}", lines_of(env[:3] + [f"WATCH-END env samples {v}"]), {}
    yield "watch-env.log", "WATCH-END renamed", lines_of(env[:3] + [env[3].replace("WATCH-END", "WATCH-ENDS")]), {}
    for name, sample, end in (("watch-quiet.log", "QUIET-SAMPLE", "WATCH-END quiet"), ("watch-dash.log", "PIDS-SAMPLE", "WATCH-END pids")):
        log = files[name].splitlines()
        kinds = {k: sample if x.startswith(sample) else end for k, x in enumerate(log)}
        for what, new in record_lines(log, kinds):
            yield name, what, lines_of(new), {}
    # Each file unreadable: gone, a directory, not UTF-8, cut short, empty.
    for name, text in files.items():
        yield name, "gone", None, {}
        yield name, "a directory", [], {}
        yield name, "not UTF-8", text[: len(text) // 2] + "\udcff" + text[len(text) // 2 :], {}
        yield name, "its last line cut short", text[:-2], {}
        yield name, "empty", "", {}


def damaged(root, files, name, new, more):
    """Run `root`'s files as `files`, then `name` as `new` and `more`."""
    for fname, text in files.items():
        path = os.path.join(root, fname)
        if os.path.isdir(path):
            os.rmdir(path)
        with open(path, "w") as f:
            f.write(text)
    path = os.path.join(root, name)
    os.remove(path)
    if isinstance(new, list):
        os.mkdir(path)
    elif new is not None:
        with open(path, "w", encoding="utf-8", errors="surrogateescape") as f:
            f.write(new)
    for fname, text in more.items():
        with open(os.path.join(root, fname), "w") as f:
            f.write(text)


def read_dir(d):
    out = {}
    for name in sorted(os.listdir(d)):
        with open(os.path.join(d, name)) as f:
            out[name] = f.read()
    return out


def campaign_of(runs, m):
    """summary.judge's verdict on Run objects, sorted as main sorts them."""
    runs = sorted(runs, key=lambda r: (r.started is None, r.started.timestamp() if r.started else 0))
    return summary.judge(runs, m)[0]


# Corruptions that leave a whole record another honest run could have
# written, no record contradicting it (THREAT-MODEL.md: out of scope): a
# sample's reading below its log's most, and a set's order. Each may be
# counted (never excused).
PLAUSIBLE = {
    ("watch-quiet.log", "QUIET-SAMPLE 2: top None"),
    ("watch-quiet.log", "QUIET-SAMPLE 2: top/name 'rustc' renamed"),
    ("watch-quiet.log", "QUIET-SAMPLE 2: top/pid 4243 (near)"),
    ("watch-quiet.log", "QUIET-SAMPLE 2: top/pid 4241 (near)"),
    ("watch-quiet.log", "WATCH-END quiet 3: except/0 moved past its neighbour"),
    ("watch-dash.log", "PIDS-SAMPLE 0: pct/1351837 None"),
    ("watch-dash.log", "PIDS-SAMPLE 0: pct/3269784 None"),
    ("watch-dash.log", "PIDS-SAMPLE 1: pct/3269784 0"),
    ("watch-dash.log", "PIDS-SAMPLE 2: pct/1351837 None"),
    ("watch-dash.log", "PIDS-SAMPLE 2: pct/3269784 None"),
}


# A verdict's rank: damage may lower it, never raise it.
RANK = {1: 0, 3: 1, 0: 2}


def identity_mutations(files):
    """(file, what, its new text) for every known identity in a run's files
    replaced by each other of its kind and by a fresh one (S3f-P2-1,
    P2-3): a process's name, test, pid and log; the runner's pid and the
    dashboard's; the binary's paths and hash; a watcher's name, log and
    command; wherever each is (run.json, every watcher's records, a key
    or a value), rows.txt's process of each row, and two logs' places
    swapped. A quiet sample's busiest, a fresh pid, is another process
    (THREAT-MODEL.md): its known identities only."""
    run = json.loads(files["run.json"])
    procs, b = run["processes"], run["bin"]
    kinds = [
        [p["name"] for p in procs] + ["cold99"],
        sorted({p["test"] for p in procs}),
        [run["pid"]] + [p["pid"] for p in procs] + DASH,
        [p["log"] for p in procs] + [w["log"] for w in run["watchers"]],
        sorted({b[k] for k in ("arg", "path", "realpath", "exec") if k in b}),
        [b["cwd"]],
        [w["name"] for w in run["watchers"]],
        [w["cmd"] for w in run["watchers"]],
        [b["sha256"], "cd" * 32],
    ]

    def others(v, quiet_top, pid_slot=False):
        if pid_slot and type(v) is int and v not in kinds[2]:
            # A pid no record names (a quiet sample's busiest): each known.
            yield from kinds[2]
            return
        for kind in kinds:
            if type(v) in (str, int) and not isinstance(v, bool) and v in kind:
                for o in kind:
                    if o != v:
                        yield o
                if not quiet_top:
                    yield v + 7 if isinstance(v, int) else v + "x"
                return
            if isinstance(v, str) and v.isdigit() and int(v) in kind:  # a pid as a key
                for o in kind:
                    if o != int(v):
                        yield str(o)
                if not quiet_top:
                    yield str(int(v) + 7)
                return

    def json_mutations(doc, top_path=()):
        def walk(v, path):
            for k, x in v.items() if isinstance(v, dict) else enumerate(v) if isinstance(v, list) else ():
                yield path, k, x
                yield from walk(x, path + (k,))

        for path, k, x in list(walk(doc, ())):
            quiet_top = "top" in path
            for o in others(x, quiet_top, k == "pid"):
                d = json.loads(json.dumps(doc))
                at = d
                for p in path:
                    at = at[p]
                at[k] = o
                yield f"{'/'.join(map(str, path + (k,)))} {x!r} -> {o!r}", d
            if isinstance(k, str):
                for o in others(k, quiet_top):
                    if o in at_(doc, path):
                        continue
                    d = json.loads(json.dumps(doc))
                    up = at_(d, path)
                    items = [(o if kk == k else kk, vv) for kk, vv in up.items()]
                    up.clear()
                    up.update(items)
                    yield f"{'/'.join(map(str, path))} key {k!r} -> {o!r}", d

    def at_(d, path):
        for p in path:
            d = d[p]
        return d

    for what, d in json_mutations(run):
        yield "run.json", what, json.dumps(d, indent=1)
    for name, text in files.items():
        if not name.startswith("watch-"):
            continue
        lines = text.splitlines()
        for i, line in enumerate(lines):
            tag, _, body = line.partition(" {")
            if not body:
                continue
            rec = json.loads("{" + body)
            for what, d in json_mutations(rec):
                yield name, f"line {i} {what}", "".join(x + "\n" for x in lines[:i] + [f"{tag} {json.dumps(d)}"] + lines[i + 1 :])
    rows_ = files["rows.txt"].splitlines()
    for p in procs:
        for o in kinds[0]:
            if o != p["name"]:
                new = [o + x[len(p["name"]) :] if x.split("|", 1)[0] == p["name"] else x for x in rows_]
                yield "rows.txt", f"{p['name']}'s rows -> {o!r}'s", "".join(x + "\n" for x in new)
    logs = [p["log"] for p in procs] + sorted(n for n in files if n.startswith("watch-"))
    for i, a in enumerate(logs):
        for c in logs[i + 1 :]:
            if files[a] != files[c]:
                yield (a, c), f"{a} and {c} swapped", None


class Corruption(unittest.TestCase):
    def setUp(self):
        self.small = small()
        self.small.__enter__()
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()
        self.small.__exit__(None, None, None)

    def manifest(self, **kw):
        path = os.path.join(self.root, f"m{len(os.listdir(self.root))}.json")
        with open(path, "w") as f:
            json.dump(dict(SMALL, **kw), f)
        return summary.load_manifest(path)

    def good(self, name, **kw):
        return make(self.root, name, manifest=SMALL, cold_n=2, env=env_log(envrun(SMALL_PROCS)), **kw)

    def test_no_single_corruption_of_a_good_run_is_counted_or_excused(self):
        """Each kind (drop, duplicate, reorder, rename, malform, one off
        against what it agrees with, fail to read) injected into every
        record and field of a whole run's every file: run.json, rows.txt
        (and a FRAME row wrong everywhere it is), each process's log,
        every declared watcher's log (quiet, env, dash). Each leaves the
        run blocking: never counted, never excused (its budgets still
        judged), never a crash. The env log's under a manifest exempting
        every source, too: an exemption excuses no damage. And the run
        has one draw over its budget (S3f-P2-1): wherever that draw's row
        is still whole in either copy of its rows, the run's failure is
        found, so the campaign fails: no damage elsewhere hides it."""
        m = self.manifest()
        exempt = self.manifest(env={"watch": "env", "cpu": 6, "exempt": sorted(summary.SOURCES)})
        good = self.good("good", lines=slow_rows(cold_n=2))
        files = read_dir(good)
        self.assertEqual(summary.Run(good, m).status(), "counted")
        self.assertEqual(summary.Run(good, exempt).status(), "counted")
        self.assertIn(f"good: {SLOW}", summary.judge([summary.Run(good, m)], m)[1])
        # The slow draw's row, as rows.txt and its process's log hold it.
        slow = next(x for x in files["rows.txt"].splitlines() if "|FRAME|real-text|stream|layered|1|" in x)
        log = "01-step2_real_text.log"
        self.assertIn(slow.split("|", 1)[1], files[log].splitlines())
        taken, n, kinds, seen, kept = [], 0, collections.Counter(), set(), 0
        for name, what, new, more in corruptions(files):
            damaged(good, files, name, new, more)
            now = dict(files, **more)
            now[name] = new
            whole = any(isinstance(now[f], str) and x in now[f].split("\n") for f, x in (("rows.txt", slow), (log, slow.split("|", 1)[1])))
            for mm in (m, exempt) if name == "watch-env.log" else (m,):
                n += 1
                kinds[name] += 1
                try:
                    r = summary.Run(good, mm)
                    if (name, what) in PLAUSIBLE:
                        seen.add((name, what))
                        if r.status() == "excused":
                            taken.append(f"{name}: {what}: excused")
                    elif r.status() != "blocking":
                        taken.append(f"{name}: {what}{' (exempt)' if mm is exempt else ''}: {r.status()} {r.noise_why[:1]}")
                    elif not r.judged():
                        taken.append(f"{name}: {what}: not judged")
                    if whole:
                        kept += 1
                        if f"good: {SLOW}" not in summary.judge([r], mm)[1] and f"good: {SLOW} (in its other copy of its rows)" not in summary.judge([r], mm)[1]:
                            taken.append(f"{name}: {what}: its failure lost ({r.status()}; {(r.exec_why + r.data_why)[:2]})")
                except Exception as e:  # a crash is not a verdict either
                    taken.append(f"{name}: {what}: {type(e).__name__}: {e}")
        damaged(good, files, "run.json", files["run.json"], {})
        self.assertEqual(summary.Run(good, m).status(), "counted")
        self.assertGreater(n, 15000)
        self.assertGreater(kept, 14000)
        self.assertEqual(set(kinds), set(files))
        self.assertEqual(seen, PLAUSIBLE)
        self.assertEqual(taken, [], f"{len(taken)} of {n} corruptions taken:\n" + "\n".join(taken[:60]))

    def test_no_damage_to_a_campaign_improves_its_verdict(self):
        """Campaigns PASS (five), INCOMPLETE (six), FAIL (a budget failed in
        run 2) and PASS (an attempt excused, then five): any one run given
        twice, left out or damaged (a sample of every file's every kind),
        and the verdict is never better. Left out, a FAIL may become
        INCOMPLETE (a run not given is no evidence), never PASS."""
        m = self.manifest()
        starts = lambda k: f"2027-01-01T0{k}:00:00+0000"
        slow = edit(rows(cold_n=2), lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "1", port_total=400_000)
        five = [self.good(f"p{k}", order=o, started=starts(k)) for k, o in enumerate(SMALL["order"])]
        six = five + [self.good("p5", order="B", started=starts(5))]
        fail = five[:2] + [self.good("f2", order="A", started=starts(2), lines=slow)] + five[3:]
        noisy = self.good("e0", order="A", started="2026-12-31T23:00:00+0000", quiet=quiet_log(tops=(("rustc", 77, 98.0),)))
        retake = [noisy] + five
        def sample(files):
            """Two of each file's each kind of corruption."""
            out = collections.defaultdict(list)
            for name, what, new, more in corruptions(files):
                kind = (name, what.split(":")[0].split(" ")[-1] if ":" in what else what.rsplit(" ", 1)[-1])
                if len(out[kind]) < 2:
                    out[kind].append((name, what, new, more))
            return [x for xs in out.values() for x in xs]

        cases = [("five", five, 0, (0, 4)), ("six", six, 3, (5, 0)), ("fail", fail, 1, (2, 0)), ("retake", retake, 0, (0, 1))]
        bad, n = [], 0
        for label, dirs, want, at in cases:
            runs = [summary.Run(d, m) for d in dirs]
            self.assertEqual(campaign_of(runs, m), want, label)
            for k in range(len(dirs)):
                left = campaign_of(runs[:k] + runs[k + 1 :], m)
                if label == "six" and k == 5:
                    # The one more than five left out: five, a campaign.
                    self.assertEqual(left, 0)
                elif RANK[left] > RANK[want] and not (want == 1 and left == 3):
                    bad.append(f"{label}: run {k} left out: {left}")
                if RANK[campaign_of(runs + [runs[k]], m)] > RANK[want]:
                    bad.append(f"{label}: run {k} twice")
            for k in at:
                files = read_dir(dirs[k])
                for name, what, new, more in sample(files):
                    n += 1
                    damaged(dirs[k], files, name, new, more)
                    try:
                        got = campaign_of(runs[:k] + [summary.Run(dirs[k], m)] + runs[k + 1 :], m)
                        if RANK[got] > RANK[want]:
                            bad.append(f"{label}: run {k} {name}: {what}: {got}, not {want} or worse")
                    except Exception as e:
                        bad.append(f"{label}: run {k} {name}: {what}: {type(e).__name__}: {e}")
                damaged(dirs[k], files, "run.json", files["run.json"], {})
        self.assertGreater(n, 1500)
        self.assertEqual(bad, [], f"{len(bad)} of {n}:\n" + "\n".join(bad[:40]))


class Identity(unittest.TestCase):
    setUp = Corruption.setUp
    tearDown = Corruption.tearDown
    manifest = Corruption.manifest
    good = Corruption.good

    def test_no_identity_mutation_improves_a_verdict(self):
        """S3f-P2-1, P2-3: every known identity of every run of four
        campaigns (PASS, INCOMPLETE, FAIL: a budget failed in run 2, PASS
        after an excused attempt) replaced by each other of its kind and
        by a fresh one, everywhere it is: the verdict is never better, and
        the run is never counted or excused (a record contradicts it)."""
        m = self.manifest()
        starts = lambda k: f"2027-01-01T0{k}:00:00+0000"
        five = [self.good(f"p{k}", order=o, started=starts(k)) for k, o in enumerate(SMALL["order"])]
        six = five + [self.good("p5", order="B", started=starts(5))]
        fail = five[:2] + [self.good("f2", order="A", started=starts(2), lines=slow_rows(cold_n=2))] + five[3:]
        noisy = self.good("e0", order="A", started="2026-12-31T23:00:00+0000", quiet=quiet_log(tops=(("rustc", 77, 98.0),)))
        cases = [("five", five, 0), ("six", six, 3), ("fail", fail, 1), ("retake", [noisy] + five, 0)]
        bad, n = [], 0
        for label, dirs, want in cases:
            runs = [summary.Run(d, m) for d in dirs]
            self.assertEqual(campaign_of(runs, m), want, label)
            for k, d in enumerate(dirs):
                files = read_dir(d)
                for name, what, new in identity_mutations(files):
                    n += 1
                    if isinstance(name, tuple):
                        a, c = name
                        damaged(d, files, a, files[c], {c: files[a]})
                    else:
                        damaged(d, files, name, new, {})
                    try:
                        r = summary.Run(d, m)
                        got = campaign_of(runs[:k] + [r] + runs[k + 1 :], m)
                        if RANK[got] > RANK[want]:
                            bad.append(f"{label}: run {k} {name}: {what}: {got}, not {want} or worse")
                        if r.status() != "blocking":
                            bad.append(f"{label}: run {k} {name}: {what}: {r.status()}")
                    except Exception as e:
                        bad.append(f"{label}: run {k} {name}: {what}: {type(e).__name__}: {e}")
                damaged(d, files, "run.json", files["run.json"], {})
        self.assertGreater(n, 5000)
        self.assertEqual(bad, [], f"{len(bad)} of {n}:\n" + "\n".join(bad[:60]))


# ── Step 3h: Shady's step-3g findings (S3g-P2-1, S3g-P3-1) ──

HERE = os.path.dirname(os.path.abspath(__file__))


def failure_of(failed, name):
    """Run `name`'s SLOW failure in judge's list, from any copy of its rows."""
    return [f for f in failed if f.startswith(f"{name}: {SLOW}")]


def whole_lines(b):
    """A file's lines as evidence keeps them: each ended, each UTF-8."""
    out = []
    for x in b.split(b"\n")[:-1]:
        try:
            out.append(x.decode("utf-8"))
        except UnicodeDecodeError:
            pass
    return out


def damage_of(b, how):
    """File bytes `b` damaged `how`: intact, gone (None), cut (its first
    half, its last line half a line) or a byte not UTF-8 in its middle."""
    if how == "intact":
        return b
    if how == "gone":
        return None
    mid = len(b) // 2
    while b[mid - 1 : mid + 1].count(b"\n"):
        mid += 1
    return b[:mid] if how == "cut" else b[:mid] + b"\xff" + b[mid + 1 :]


def got(d, name):
    with open(os.path.join(d, name), "rb") as f:
        return f.read()


def put(d, name, b):
    path = os.path.join(d, name)
    if b is None:
        if os.path.exists(path):
            os.unlink(path)
        return
    with open(path, "wb") as f:
        f.write(b)


class Step3h(unittest.TestCase):
    """Shady's step-3g findings: S3g-P2-1 (one damaged log erased every
    other log's evidence: his fixture and runner-crash reproductions, and
    the property they break) and S3g-P3-1 (a lone surrogate crashed the
    report: each source, at the CLI, its output a pipe)."""

    setUp = Step3f.setUp
    tearDown = Step3f.tearDown
    judge = Campaign.judge
    five = Campaign.five
    one = Campaign.one
    manifest_with = Step3f.manifest_with

    def small_manifest(self):
        path = os.path.join(self.root, "small.json")
        with open(path, "w") as f:
            json.dump(SMALL, f)
        return summary.load_manifest(path)

    # ── S3g-P2-1: missing evidence blocks; it never erases a surviving failure ──

    def test_a_lost_or_partial_cold_log_keeps_the_intact_logs_failure(self):
        # Shady's reproduction, full size: run 2's draw over its budget;
        # its rows.txt gone, its logs still fail it (8,806 frames).
        dirs = self.five({2: {"lines": slow_rows()}}, name="p")
        os.unlink(os.path.join(dirs[2], "rows.txt"))
        code, out = self.judge(dirs)
        self.assertEqual(code, 1, out)
        self.assertIn(f"p2: {SLOW}", out)
        whole = self.one(dirs[2]).raw_frames
        self.assertEqual(whole, 8806)
        cold12 = os.path.join(dirs[2], "13-cold12.log")
        with open(cold12, "rb") as f:
            kept = f.read()
        frames12 = sum(1 for x in slow_rows() if x.startswith("cold12|FRAME|"))
        self.assertGreater(frames12, 0)
        # Then one unrelated cold log gone, or cut short (as a crash
        # leaves it), or one of its FRAME rows not UTF-8. Either order of
        # the two losses is this state.
        at = kept.index(b"\nFRAME|") + 1
        for what, text, lost, says in (
            ("gone", None, frames12, "unreadable (No such file or directory)"),
            ("cut short", b"\nrunning 1 test", frames12, "its last line cut short"),
            ("a line not UTF-8", kept[:at] + b"\xff" + kept[at + 1 :], 1, "1 of its lines not UTF-8"),
        ):
            with self.subTest(what):
                put(dirs[2], "13-cold12.log", text)
                code, out = self.judge(dirs)
                self.assertEqual(code, 1, out)
                self.assertIn(f"p2: {SLOW} (in what survives of its rows: not whole)", out)
                r = self.one(dirs[2])
                self.assertEqual(r.status(), "blocking")
                self.assertIn(f"13-cold12.log {says}", " ".join(r.exec_why))
                self.assertEqual(r.raw_frames, whole - lost)
                self.assertFalse(any("no rows" in w for w in r.data_why), r.data_why)
                put(dirs[2], "13-cold12.log", kept)

    def test_a_whole_copy_is_judged_first_and_a_partial_copys_failure_is_said(self):
        """Of a run's two copies of its rows, a whole one is the first (its
        frames the ones reported); a failure found in a copy not whole is
        said to be."""
        with small():
            m = self.small_manifest()
            good, slow = rows(cold_n=2), slow_rows(cold_n=2)
            env = env_log(envrun(SMALL_PROCS))
            full = sum(1 for x in slow if x.split("|")[1] == "FRAME")
            P = "01-step2_real_text.log"

            def run(name, lines=slow):
                return make(self.root, name, manifest=SMALL, cold_n=2, env=env, lines=lines)

            def cut_after_slow(b):
                k = b.index(b"FRAME|real-text|stream|layered|1|")
                return b[: b.index(b"\n", k) + 6]

            def failed(d):
                r = summary.Run(d, m)
                return r, summary.judge([r], m)[1]

            # rows.txt cut short, its logs whole: the logs are the first.
            d = run("t")
            put(d, "rows.txt", damage_of(got(d, "rows.txt"), "cut"))
            r, f = failed(d)
            self.assertEqual((r.status(), r.raw_frames, r.part), ("blocking", full, False))
            self.assertIn(f"t: {SLOW}", f)
            # Its logs cut short, rows.txt whole: rows.txt the first.
            d = run("l")
            put(d, P, cut_after_slow(got(d, P)))
            r, f = failed(d)
            self.assertEqual((r.status(), r.raw_frames, r.part, r.alt_part), ("blocking", full, False, True))
            self.assertIn(f"l: {SLOW}", f)
            # rows.txt whole but the good run's; the failing draw only in
            # what survives of its principal's log: its other copy.
            d = run("o")
            alt = make(os.path.join(self.root, "alt"), "o", manifest=SMALL, cold_n=2, env=env, lines=good)
            shutil.copy(os.path.join(alt, "rows.txt"), os.path.join(d, "rows.txt"))
            put(d, P, cut_after_slow(got(d, P)))
            r, f = failed(d)
            self.assertEqual(failure_of(f, "o"), [f"o: {SLOW} (in what survives of its other copy of its rows: not whole)"])
            # Neither whole: what survives of rows.txt the first; the
            # failure in each copy, each said not whole.
            d = run("n")
            txt = got(d, "rows.txt")
            put(d, "rows.txt", txt[: txt.index(b"|FRAME|", len(txt) // 2) + 12])
            put(d, "03-cold2.log", None)
            r, f = failed(d)
            self.assertEqual((r.part, r.alt_part, 0 < r.raw_frames < full), (True, True, True))
            # Its frames its whole lines': the FRAME row cut short is none.
            self.assertEqual(r.raw_frames, sum(1 for x in whole_lines(got(d, "rows.txt")) if x.split("|")[1] == "FRAME"))
            self.assertEqual(failure_of(f, "n"), [f"n: {SLOW} (in what survives of its rows: not whole)", f"n: {SLOW} (in what survives of its other copy of its rows: not whole)"])
            # Every log gone: rows.txt alone, whole, judged. Then it too:
            # no rows at all, said so.
            d = run("z")
            for x in (P, "02-cold1.log", "03-cold2.log"):
                put(d, x, None)
            r, f = failed(d)
            self.assertEqual((r.part, r.raw_frames), (False, full))
            self.assertIn(f"z: {SLOW}", f)
            put(d, "rows.txt", None)
            r, f = failed(d)
            self.assertEqual((r.raw_frames, failure_of(f, "z")), (0, []))
            self.assertIn("no rows: neither rows.txt nor any of its logs read", r.data_why)

    def test_a_runner_crash_keeps_the_principals_failure(self):
        """Shady's crash, with the real runner: its principal writes its
        rows (one draw over budget) and passes; its first cold process
        writes half a line and kills the runner. No rows.txt, no run.json,
        no second cold log: the principal's whole log still fails it."""
        with small():
            m = self.small_manifest()
            mine = [x.split("|", 1)[1] for x in slow_rows(cold_n=2) if x.split("|", 1)[0] == "step2_real_text"]
            data = os.path.join(self.root, "principal.out")
            with open(data, "w") as f:
                f.write(log_of(TEST, mine))
            os.makedirs(os.path.join(self.root, "bin"))
            fake = os.path.join(self.root, "bin", "fake")
            with open(fake, "w") as f:
                f.write(
                    f"#!{sys.executable}\n"
                    "import os, signal, sys\n"
                    "if sys.argv[1] == '--list':\n"
                    f"    print({TEST!r} + ': test')\n"
                    f"    print({COLD!r} + ': test')\n"
                    f"elif sys.argv[1] == {TEST!r}:\n"
                    f"    sys.stdout.write(open({data!r}).read())\n"
                    "else:\n"
                    "    sys.stdout.write('\\nrunning 1 test')\n"
                    "    sys.stdout.flush()\n"
                    "    os.kill(os.getppid(), signal.SIGKILL)\n"
                )
            os.chmod(fake, 0o755)
            watch = []
            for w, text in (("quiet", quiet_log()), ("env", env_log(envrun(SMALL_PROCS))), ("dash", dash_log())):
                path = os.path.join(self.root, f"{w}.out")
                with open(path, "w") as f:
                    f.write(text)
                watch += ["--watch", f"{w}=cat {path}"]
            out = os.path.join(self.root, "crash")
            p = subprocess.run(
                [sys.executable, os.path.join(HERE, "measure-run.py"), "--bin", fake, "--out", out, "--test", TEST, "--cold", COLD, "--cold-n", "2", "--rows", "FRAME,STEPS,FIRST,TRIAL"] + watch,
                capture_output=True,
                timeout=120,
            )
            self.assertEqual(p.returncode, -9, p.stderr)
            left = set(os.listdir(out))
            self.assertTrue({"01-step2_real_text.log", "02-cold1.log"} <= left, left)
            self.assertFalse({"rows.txt", "run.json", "03-cold2.log"} & left, left)
            with open(os.path.join(out, "02-cold1.log"), "rb") as f:
                self.assertEqual(f.read(), b"\nrunning 1 test")
            r = summary.Run(out, m)
            code, failed, _ = summary.judge([r], m)
            self.assertEqual(code, 1, (failed, r.exec_why, r.data_why))
            self.assertTrue(failure_of(failed, "crash"), failed)
            self.assertEqual(r.status(), "blocking")
            self.assertEqual(r.raw_frames, sum(1 for x in mine if x.startswith("FRAME|")))

    def test_losing_any_of_a_runs_files_keeps_a_surviving_failure(self):
        """S3g-P2-1's property. Four runs: the failing draw in both copies
        of its rows; only in its principal's log (rows.txt the good run's:
        the run blocking, failing); only in rows.txt; nowhere. Every
        combination of its files lost: run.json and each watcher's log
        there or gone; rows.txt and each process's log intact, gone, cut
        short (its first half, as a crash leaves it) or a byte not UTF-8
        in its middle. Wherever a whole line of the failing draw survives,
        in either copy, the run fails; whatever is lost, the run blocks
        (never counted or excused); nothing crashes. A loss never erases
        what another file still holds."""
        rows_files = ["rows.txt", "01-step2_real_text.log", "02-cold1.log", "03-cold2.log"]
        other_files = ["run.json", "watch-quiet.log", "watch-env.log", "watch-dash.log"]
        with small():
            m = self.small_manifest()
            good, slow = rows(cold_n=2), slow_rows(cold_n=2)
            env = env_log(envrun(SMALL_PROCS))

            def base(name, txt, logs):
                d = make(self.root, name, manifest=SMALL, cold_n=2, env=env, lines=logs)
                if txt is not logs:
                    alt = os.path.join(self.root, "alt")
                    shutil.copy(os.path.join(make(alt, name, manifest=SMALL, cold_n=2, env=env, lines=txt), "rows.txt"), os.path.join(d, "rows.txt"))
                return d

            bases = [("both", base("both", slow, slow), True, True), ("log", base("log", good, slow), False, True), ("txt", base("txt", slow, good), True, False), ("none", base("none", good, good), False, False)]
            bad, n, kept = [], 0, 0
            for name, d, in_txt, in_log in bases:
                files = {}
                for f in rows_files + other_files:
                    with open(os.path.join(d, f), "rb") as fh:
                        files[f] = fh.read()
                at_txt = next(x for x in whole_lines(files["rows.txt"]) if x.split("|", 1)[1].startswith("FRAME|real-text|stream|layered|1|"))
                at_log = next(summary.PREFIX.sub("", x, count=1) for x in whole_lines(files["01-step2_real_text.log"]) if "FRAME|real-text|stream|layered|1|" in x)
                r0 = summary.Run(d, m)
                failing0 = bool(failure_of(summary.judge([r0], m)[1], name))
                self.assertEqual(failing0, in_txt or in_log, name)
                self.assertEqual(r0.status(), "counted" if in_txt == in_log else "blocking", name)
                for hows in itertools.product(*([("intact", "gone", "cut", "not UTF-8")] * len(rows_files) + [("intact", "gone")] * len(other_files))):
                    n += 1
                    now = {f: damage_of(files[f], how) for f, how in zip(rows_files + other_files, hows)}
                    for f, b in now.items():
                        put(d, f, b)
                    survives = (in_txt and now["rows.txt"] is not None and at_txt in whole_lines(now["rows.txt"])) or (
                        in_log and now["01-step2_real_text.log"] is not None and at_log in [summary.PREFIX.sub("", x, count=1) for x in whole_lines(now["01-step2_real_text.log"])]
                    )
                    lost = [f"{f} {how}" for f, how in zip(rows_files + other_files, hows) if how != "intact"]
                    try:
                        r = summary.Run(d, m)
                        failed = summary.judge([r], m)[1]
                        if lost and r.status() != "blocking":
                            bad.append(f"{name}: {', '.join(lost)}: {r.status()}")
                        if survives:
                            kept += 1
                            if not failure_of(failed, name):
                                bad.append(f"{name}: {', '.join(lost)}: its failure lost ({r.status()}; {(r.exec_why + r.data_why)[:2]})")
                    except Exception as e:
                        bad.append(f"{name}: {', '.join(lost)}: {type(e).__name__}: {e}")
                for f, b in files.items():
                    put(d, f, b)
            self.assertEqual(n, 4 * 4**4 * 2**4)
            self.assertGreater(kept, 4000)
            self.assertEqual(bad, [], f"{len(bad)} of {n}:\n" + "\n".join(bad[:40]))

    # ── S3g-P3-1: a lone surrogate is invalid evidence, never a traceback ──

    def cli(self, *args):
        """The summary's CLI, its output pipes, the host's own encoding."""
        env = {k: v for k, v in os.environ.items() if k not in ("PYTHONIOENCODING", "PYTHONUTF8")}
        p = subprocess.run([sys.executable, "-W", "error", os.path.join(HERE, "pages-gate-summary.py"), *args], capture_output=True, env=env, timeout=300)
        return p.returncode, p.stdout.decode("utf-8"), p.stderr.decode("utf-8", "replace")

    def test_a_lone_surrogate_anywhere_is_a_verdict_not_a_traceback(self):
        def run_json(fn):
            def go(d):
                path = os.path.join(d, "run.json")
                with open(path) as f:
                    run = json.load(f)
                fn(run)
                with open(path, "w") as f:
                    json.dump(run, f)

            return go

        def log(name, old, new):
            def go(d):
                def fn(s):
                    self.assertEqual(s.count(old), 1, name)
                    return s.replace(old, new)

                rewrite(d, name, fn)

            return go

        def junk_file(d):
            with open(os.path.join(os.fsencode(d), b"stray-\xff"), "w") as f:
                f.write("x\n")

        cases = [
            ("run.json's why", run_json(lambda r: r.__setitem__("why", ["\ud800"])), True),
            ("an unknown key in run.json", run_json(lambda r: r.__setitem__("\ud800", 1)), True),
            ("a process's why in run.json", run_json(lambda r: r["processes"][1].__setitem__("why", ["\udfff"])), True),
            ("a quiet sample's failed read", log("watch-quiet.log", '"top": null, "failed": []', '"top": null, "failed": ["\\ud800"]'), True),
            ("the dashboard's failed read", log("watch-dash.log", '"3269784": null}, "failed": []', '"3269784": null}, "failed": ["\\udc80"]'), True),
            ("a telemetry source's why", log("watch-env.log", '"failed": 0, "why": null, "min": 4.4', '"failed": 1, "why": "\\ud800", "min": 4.4'), True),
            ("a file name not UTF-8", junk_file, False),
        ]
        for k, (what, fn, says) in enumerate(cases):
            with self.subTest(what):
                d = make(self.root, f"s{k}")
                fn(d)
                code, out, err = self.cli("--manifest", self.manifest, d)
                self.assertEqual((code, err), (3, ""), out)
                self.assertIn("**Campaign: INCOMPLETE", out)
                self.assertRegex(out, rf"\n\| s{k} \| [A?] \| blocking \|")
                if says:
                    self.assertIn("lone surrogate", out)
        with self.subTest("a run directory's name not UTF-8 (argv as the shell gives it)"):
            d = make(self.root, "named")
            bad = os.fsencode(self.root) + b"/named-\xff"
            os.rename(os.fsencode(d), bad)
            code, out, err = self.cli("--manifest", self.manifest, bad.decode("utf-8", "surrogateescape"))
            self.assertEqual((code, err), (3, ""), out)
            self.assertIn("**Campaign: INCOMPLETE", out)
            self.assertIn("| named-\\udcff |", out)
        # The manifest's free text, and an unknown key of it: refused, said.
        for what, fn in (("its build", lambda mm: mm.__setitem__("build", "x\ud800")), ("an unknown key", lambda mm: mm.__setitem__("\udbff", 1))):
            with self.subTest(what):
                mm = json.loads(json.dumps(MANIFEST))
                fn(mm)
                path = os.path.join(self.root, "bad-manifest.json")
                with open(path, "w") as f:
                    json.dump(mm, f)
                code, out, err = self.cli("--manifest", path, make(self.root, f"m-{len(os.listdir(self.root))}"))
                self.assertEqual((code, err), (2, ""), out)
                self.assertIn("manifest:", out)
                self.assertIn("lone surrogate", out)



# ── POLICY revision 6: set S, F13-CPU on the page's frames ─────────────

# Haseeb chose S (2026-12-07 23:03 EST). P and L were the draft's other
# sets: not chosen, so not a set a manifest may name.
SETS = ("rev6-S",)
NOT_CHOSEN = ("rev6-P", "rev6-L")


def one(match):
    """The first row `match` takes, and no other."""
    seen = []
    return lambda d: match(d) and (seen.append(1) or len(seen) == 1)


def stream_reuse(ms):
    """The layered stream's reused draws, the port's total at `ms`."""
    return lambda lines: edit(lines, lambda d: d["drive"] == "stream" and d["win"] == "layered", port_total=round(ms * MS), port_views=0)


class Rev6(unittest.TestCase):
    setUp, tearDown, judge, five = Campaign.setUp, Campaign.tearDown, Campaign.judge, Campaign.five

    def manifest_of(self, gates):
        m = json.loads(json.dumps(MANIFEST))
        if gates is not None:
            m["gates"] = gates
            m["policy"] = "POLICY.md revision 6 (test)"
        path = os.path.join(self.root, f"campaign-{gates}.json")
        with open(path, "w") as f:
            json.dump(m, f)
        return path

    def campaign(self, gates, lines=None, at=0, name=None):
        """Five runs judged by `gates`' set; run `at` with `lines`."""
        name = name or f"{gates}-{len(os.listdir(self.root))}-"
        return self.judge(self.five({at: {"lines": lines}} if lines is not None else None, name=name), self.manifest_of(gates))

    def test_the_set_is_revision_6s_allocation(self):
        # Revision 6 §1: F, R, W = F - R, S, k = 4, tail 1.25, every limit
        # rounded down to 0.01 ms (never in the page's favour).
        # The order (R6-P3-2): a p99 is rounded down first; its max is the
        # tail of that published p99, rounded down again.
        from fractions import Fraction as Q

        down = lambda x: Q(int(x * 100), 100)
        F, R, S, tail = Q("6.94"), Q("1.94"), Q("3.3"), Q("1.25")
        W = F - R
        self.assertEqual(W, 5)
        both = lambda p99: (float(down(p99)), float(down(tail * down(p99))))
        want = {
            "rev5": {"i6": (0.25, 0.25), "update": (None, 4.0), "first": 4.0, "steady": None, "transition": None},
            "rev6-S": {"i6": both((W - S) / 4), "update": both(4 / tail), "first": 4.0, "steady": both(W), "transition": float(W)},
        }
        self.assertEqual(summary.GATES, want)
        # The policy's table, spelled out.
        self.assertEqual(summary.GATES["rev6-S"], {"i6": (0.42, 0.52), "update": (3.2, 4.0), "first": 4.0, "steady": (5.0, 6.25), "transition": 5.0})

    def test_every_max_beside_a_p99_is_the_tail_of_the_published_p99(self):
        # R6-P3-2: the 1.25 rule holds between the numbers as published,
        # in every revision-6 row with both budgets (I6, an update, F13-CPU
        # steady); max-only rows (a first show, a transition) have no tail.
        from fractions import Fraction as Q

        for gates in SETS:
            for key in ("i6", "update", "steady"):
                with self.subTest(gates=gates, row=key):
                    p99, mx = (Q(str(v)) for v in summary.GATES[gates][key])
                    self.assertLessEqual(mx, Q("1.25") * p99)
                    self.assertGreater(mx + Q(1, 100), Q("1.25") * p99)  # rounded down, by less than 0.01
        # A lone reuse at S's old 0.53 with every p99 within: S's max fails it.
        lines = edit(rows(), lambda d: d["drive"] == "stream" and d["win"] == "layered", port_total=400_000)
        lines = edit(lines, lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "3", port_total=530_000)
        code, out = self.campaign("rev6-S", lines)
        self.assertEqual(code, 1, out)
        self.assertIn("| I6 port reuse stream (layered) max | 0.52 | 0.530 | " + " | ".join(["0.100"] * 4) + " | **FAIL** (0.530, 1.0×) |", out)
        self.assertIn("| I6 port reuse stream (layered) p99 | 0.42 | 0.400 | " + " | ".join(["0.100"] * 4) + " | pass |", out)

    def test_a_set_that_isnt_a_name_is_refused_not_a_traceback(self):
        # R6-P3-1: `gates` is a string naming a set; any other JSON value is
        # the manifest refused, said, exit 2: in the process and at the CLI.
        d = make(self.root, "m")
        for gates in ([], {}, ["rev6-S"], {"rev6-S": 1}, [[]], 1, 0, 1.5, True, False, "", "REV6-S", " rev6-S", "rev6-S\n") + NOT_CHOSEN:
            with self.subTest(gates=gates):
                path = self.manifest_of(gates)
                code, out = self.judge([d], path)
                self.assertEqual(code, 2, out)
                self.assertIn("manifest: gates ", out)
                code, out, err = Step3h.cli(self, "--manifest", path, d)
                self.assertEqual((code, err), (2, ""), out)
                self.assertIn("manifest: gates ", out)
        # JSON null: not "no set" (the key absent), a malformed one.
        m = json.loads(json.dumps(MANIFEST))
        m["gates"] = None
        path = os.path.join(self.root, "null.json")
        with open(path, "w") as f:
            json.dump(m, f)
        code, out = self.judge([d], path)
        self.assertEqual(code, 2, out)
        self.assertIn("manifest: gates None", out)

    def test_every_manifest_field_as_any_json_value_is_refused_or_taken(self):
        # R6-P3-1's class: each field of a valid manifest (a set named),
        # each in turn replaced by each JSON type: load_manifest refuses it
        # (ValueError) or takes it; never another exception.
        base = json.loads(json.dumps(MANIFEST))
        base["gates"] = "rev6-S"
        values = (None, True, False, 0, 1, -1, 1.5, "", "x", [], [[]], [{}], ["x"], {}, {"x": 1}, {"": []})

        def paths(v, at=()):
            yield at
            if isinstance(v, dict):
                for k, x in v.items():
                    yield from paths(x, at + (k,))
            elif isinstance(v, list):
                for k, x in enumerate(v):
                    yield from paths(x, at + (k,))

        path = os.path.join(self.root, "field.json")
        seen = 0
        for at in paths(base):
            for v in values:
                m = json.loads(json.dumps(base))
                if at:
                    o = m
                    for k in at[:-1]:
                        o = o[k]
                    o[at[-1]] = v
                else:
                    m = v
                with open(path, "w") as f:
                    json.dump(m, f)
                with self.subTest(at=at, value=v):
                    try:
                        summary.load_manifest(path)
                    except ValueError:
                        pass
                seen += 1
        self.assertGreater(seen, 400)

    def test_a_manifest_names_a_set_it_has_or_none(self):
        d = make(self.root, "m")
        for gates in ("rev6-X",) + NOT_CHOSEN:
            with self.subTest(gates):
                code, out = self.judge([d], self.manifest_of(gates))
                self.assertEqual(code, 2, out)
                self.assertIn(f"manifest: gates {gates!r}", out)
        for gates in (None, "rev5") + SETS:
            with self.subTest(gates):
                code, out = self.judge([d], self.manifest_of(gates))
                self.assertEqual(code, 3, out)  # one run: incomplete, not refused

    def test_without_a_set_the_rows_and_the_pass_are_revision_5s(self):
        code, out = self.campaign(None)
        self.assertEqual(code, 0, out)
        self.assertNotIn("F13-CPU", out)
        self.assertNotIn("F6 port fresh value (layered) p99", out)
        self.assertIn("| I6 port reuse stream (layered) p99 | 0.25 |", out)
        self.assertIn("**Campaign: PASS: the gated rows (I5, I6, F6) in every run; F13 and the comparisons are reported, not gated. Not an approval of the product's whole performance**", out)
        self.assertIn("## F13, whole-window draw (CPU side only): reported, not gated", out)

    def test_each_set_passes_a_whole_campaign_and_says_its_scope(self):
        for gates in SETS:
            with self.subTest(gates):
                code, out = self.campaign(gates)
                self.assertEqual(code, 0, out)
                self.assertIn(
                    f"**Campaign: PASS (revision 6, set {gates}): the gated rows (I5, I6, F6, and F13-CPU on the frames the page draws in) in every run, for the measured scene only, on this host's CPU test platform. Not the renderer or the present, not F8's cap, not the product's F13: the frames the page isn't drawn in (the Usage switch among them) are reported, not gated**",
                    out,
                )
                g = summary.GATES[gates]
                self.assertIn(f"| I6 port reuse stream (layered) p99 | {g['i6'][0]} |", out)
                self.assertIn(f"| I6 port reuse stream (layered) max | {g['i6'][1]} |", out)
                self.assertIn(f"| F6 first show first_cold max (the cold processes pooled) | {g['first']} |", out)
                self.assertIn(f"| F13-CPU trip (layered) page:switch max | {g['transition']} |", out)
                self.assertIn("| F6 port fresh value (layered) p99 | 3.2 |", out)
                self.assertIn("| F13-CPU stream (layered) p99 | 5.0 |", out)
                self.assertIn("| F13-CPU stream (layered) max | 6.25 |", out)

    def test_i6_is_held_at_the_sets_p99_and_max(self):
        for gates in SETS:
            p99, mx = summary.GATES[gates]["i6"]
            with self.subTest(gates, at="under"):
                code, out = self.campaign(gates, stream_reuse(p99 - 0.005)(rows()))
                self.assertEqual(code, 0, out)
            with self.subTest(gates, at="p99 over"):
                code, out = self.campaign(gates, stream_reuse(p99 + 0.005)(rows()))
                self.assertEqual(code, 1, out)
                self.assertIn(f"I6 port reuse stream (layered) p99 {p99 + 0.005:.3f} ms (limit {p99})", out)
                self.assertNotIn("I6 port reuse stream (layered) max", out.split("**Campaign")[1])
            with self.subTest(gates, at="max over"):
                lines = edit(rows(), lambda d: d["drive"] == "stream" and d["win"] == "layered" and d["i"] == "9", port_total=round((mx + 0.005) * MS), port_views=0)
                code, out = self.campaign(gates, lines)
                self.assertEqual(code, 1, out)
                self.assertIn(f"I6 port reuse stream (layered) max {mx + 0.005:.3f} ms (limit {mx})", out)

    def test_each_p99_is_the_nearest_rank_not_the_median_or_the_max(self):
        # Nearest rank round((n-1) 0.99): the top 6 of 550 draws (stream),
        # the top 4 of 350 (value), over the limit move the p99 past it; one
        # draw over moves only the max (still within its own limit).
        p99, mx = summary.GATES["rev6-S"]["i6"]
        cases = (
            ("I6 port reuse stream (layered) p99", 6, lambda d: d["drive"] == "stream" and d["win"] == "layered", dict(port_total=round((p99 + 0.005) * MS), port_views=0), p99 + 0.005),
            ("F6 port fresh value (layered) p99", 4, lambda d: d["drive"] == "value" and d["win"] == "layered" and d["port"] == "fresh", dict(port_total=3_300_000, port_views=MS), 3.3),
            ("F13-CPU stream (layered) p99", 6, lambda d: d["drive"] == "stream" and d["win"] == "layered", dict(draw=5_500_000), 5.5),
        )
        for row, top, match, kw, v in cases:
            for n, fails in ((top, True), (1, False)):
                with self.subTest(row, over=n):
                    seen = []
                    pick = lambda d: match(d) and (seen.append(1) or len(seen) <= n)
                    code, out = self.campaign("rev6-S", edit(rows(), pick, **kw))
                    self.assertEqual(code, 1 if fails else 0, out)
                    if fails:
                        self.assertIn(f"{row} {v:.3f} ms", out)

    def test_an_updates_p99_is_gated_in_revision_6_only(self):
        lines = edit(rows(), lambda d: d["drive"] == "value" and d["win"] == "layered" and d["port"] == "fresh", port_total=3_300_000, port_views=MS)
        code, out = self.campaign(None, lines)
        self.assertEqual(code, 0, out)  # revision 5: its max, 3.3, within 4
        for gates in SETS:
            with self.subTest(gates):
                code, out = self.campaign(gates, lines)
                self.assertEqual(code, 1, out)
                self.assertIn("F6 port fresh value (layered) p99 3.300 ms (limit 3.2)", out)
        # And its max, 4, as before.
        lines = edit(rows(), lambda d: d["drive"] == "scroll" and d["win"] == "layered" and d["port"] == "fresh" and d["i"] == "4", port_total=4_100_000, port_views=MS)
        code, out = self.campaign("rev6-S", lines)
        self.assertEqual(code, 1, out)
        self.assertIn("F6 port fresh scroll (layered) max 4.100 ms (limit 4.0)", out)

    def test_a_first_show_is_held_at_its_sets_max(self):
        # One cold process's first show: its page's draw 5 ms, the window's 5.2.
        lines = edit(rows(), lambda d: d["proc"] == "cold7" and d["step"] == "first:open" and d["port"] == "fresh", port_total=5 * MS, port_views=MS, draw=5_200_000)
        code, out = self.campaign("rev6-S", lines)
        self.assertEqual(code, 1, out)
        self.assertIn("F6 first show first_cold max (the cold processes pooled) 5.000 ms (limit 4.0)", out)
        self.assertIn("F13-CPU first_cold first:open (the cold processes pooled) max 5.200 ms (limit 5.0)", out)
        # Each kind at its page's 4.0: 4.01 over; 3.99 in a 4.99 window within.
        for kind in ("first_new", "first_same", "first_cold"):
            fresh = one(lambda d: d["drive"] == kind and d["step"] == "first:open" and d["port"] == "fresh")
            name = f"F6 first show {kind} max" + (" (the cold processes pooled)" if kind == "first_cold" else "")
            with self.subTest(kind, at="over"):
                code, out = self.campaign("rev6-S", edit(rows(), fresh, port_total=4_010_000, port_views=MS))
                self.assertEqual(code, 1, out)
                self.assertIn(f"{name} 4.010 ms (limit 4.0)", out)
            fresh = one(lambda d: d["drive"] == kind and d["step"] == "first:open" and d["port"] == "fresh")
            with self.subTest(kind, at="within"):
                code, out = self.campaign("rev6-S", edit(rows(), fresh, port_total=3_990_000, port_views=MS, draw=4_990_000))
                self.assertEqual(code, 0, out)
                self.assertIn(f"| {name} | 4.0 | ", out)

    def test_f13_cpu_holds_the_pages_steady_frames(self):
        slow = lambda drive, win: edit(rows(), lambda d: d["drive"] == drive and d["win"] == win, draw=5_500_000)
        for gates in SETS:
            with self.subTest(gates):
                code, out = self.campaign(gates, slow("stream", "layered"))
                self.assertEqual(code, 1, out)
                self.assertIn("F13-CPU stream (layered) p99 5.500 ms (limit 5.0)", out)
                for drive, win in (("app", "layered"), ("beat", "layered"), ("value", "layered"), ("scroll", "layered"), ("resize", "layered"), ("i5", "page")):
                    code, out = self.campaign(gates, slow(drive, win))
                    self.assertEqual(code, 1, out)
                    self.assertIn(f"F13-CPU {drive} ({win}) p99 5.500 ms (limit 5.0)", out)
        # Revision 5: reported, not gated.
        self.assertEqual(self.campaign(None, slow("stream", "layered"))[0], 0)
        # One steady draw over 1.25 W: its max, its p99 holding.
        lines = edit(rows(), lambda d: d["drive"] == "beat" and d["win"] == "layered" and d["i"] == "77", draw=6_300_000)
        code, out = self.campaign("rev6-S", lines)
        self.assertEqual(code, 1, out)
        self.assertIn("F13-CPU beat (layered) max 6.300 ms (limit 6.25)", out)
        self.assertNotIn("F13-CPU beat (layered) p99", out.split("**Campaign")[1])

    def test_f13_cpu_holds_a_transitions_continuation(self):
        # A continuation is steady (p99 5.0, max 6.25), not a transition
        # (max 5.0): one draw at 6 is within the trip's 100 (its p99 the
        # 99th of them), and over only the p99 of a first show's 20 (nearest
        # rank: their p99 is their max), never a max of 5.0; one at 7 is over
        # the steady max.
        for drive, step, row in (
            ("trip", "page:next", "F13-CPU trip (layered) page:next"),
            ("first_new", "first:next", "F13-CPU first_new first:next"),
            ("first_same", "first:next", "F13-CPU first_same first:next"),
            ("first_cold", "first:next", "F13-CPU first_cold first:next (the cold processes pooled)"),
        ):
            match = lambda d: d["drive"] == drive and d["step"] == step and d["win"] in ("layered", "-")
            with self.subTest(row, at=6):
                code, out = self.campaign("rev6-S", edit(rows(), one(match), draw=6 * MS))
                verdict = out.split("**Campaign")[1]
                if drive == "trip":
                    self.assertEqual(code, 0, out)
                else:
                    self.assertEqual(code, 1, out)
                    self.assertIn(f"{row} p99 6.000 ms (limit 5.0)", verdict)
                self.assertNotIn(f"{row} max", verdict)
            with self.subTest(row, at=7):
                code, out = self.campaign("rev6-S", edit(rows(), one(match), draw=7 * MS))
                self.assertEqual(code, 1, out)
                self.assertIn(f"{row} max 7.000 ms (limit 6.25)", out)

    def test_f13_cpu_holds_a_transition_at_its_sets_max(self):
        # Each transition's window draw at T = W = 5.0, a ceiling on one draw:
        # 5.01 over, 4.99 within.
        for drive, step, row in (
            ("trip", "page:switch", "F13-CPU trip (layered) page:switch"),
            ("first_new", "first:open", "F13-CPU first_new first:open"),
            ("first_same", "first:open", "F13-CPU first_same first:open"),
            ("first_cold", "first:open", "F13-CPU first_cold first:open (the cold processes pooled)"),
        ):
            match = lambda d: d["drive"] == drive and d["step"] == step and d["win"] in ("layered", "-")
            with self.subTest(row, at="over"):
                code, out = self.campaign("rev6-S", edit(rows(), one(match), draw=5_010_000))
                self.assertEqual(code, 1, out)
                self.assertIn(f"{row} max 5.010 ms (limit 5.0)", out)
            with self.subTest(row, at="within"):
                code, out = self.campaign("rev6-S", edit(rows(), one(match), draw=4_990_000))
                self.assertEqual(code, 0, out)
        # Not 6.25, the steady max: a draw at 6 is over.
        lines = edit(rows(), lambda d: d["drive"] == "trip" and d["win"] == "layered" and d["step"] == "page:switch" and d["n"] == "40", draw=6 * MS)
        code, out = self.campaign("rev6-S", lines)
        self.assertEqual(code, 1, out)
        self.assertIn("F13-CPU trip (layered) page:switch max 6.000 ms (limit 5.0)", out)

    def test_f13_cpu_is_the_frames_the_page_draws_in_alone(self):
        # The Usage switch (no page drawn), the controls (not the topology
        # that ships) and Usage's I5 window: over, reported, never gated.
        lines = edit(
            rows(),
            lambda d: (d["drive"] == "trip" and d["step"].startswith("usage:")) or d["win"] in ("unlayered", "empty", "usage"),
            draw=12 * MS,
        )
        for gates in SETS:
            with self.subTest(gates):
                code, out = self.campaign(gates, lines)
                self.assertEqual(code, 0, out)
                self.assertIn("| trip (layered) usage:switch | 12.000 / 12.000 (100) | " + " | ".join(["3.000 / 3.000 (100)"] * 4) + " | over: p99 12.000, max 12.000 |", out)
                self.assertIn("| stream (unlayered) | 12.000 / 12.000 (550) | ", out)
                self.assertNotIn("F13-CPU trip (layered) usage", out)
                self.assertNotIn("F13-CPU stream (unlayered)", out)
                self.assertNotIn("F13-CPU i5 (usage)", out)

    def test_a_gate_row_whose_steps_may_draw_nothing_may_be_empty(self):
        # The made-up runs draw nothing at page:clock and first:clock (their
        # minimum is 0): nothing to judge, and the run whole.
        code, out = self.campaign("rev6-S")
        self.assertEqual(code, 0, out)
        self.assertIn("| F13-CPU trip (layered) page:clock p99 | 5.0 | – | – | – | – | – | no draws (its steps may draw none) |", out)
        self.assertIn("| F13-CPU first_cold first:clock (the cold processes pooled) max | 6.25 | – | – | – | – | – | no draws (its steps may draw none) |", out)
        # A row whose steps must draw, without draws: incomplete, as before.
        lines = [x for x in rows() if not (x.split("|")[1] == "FRAME" and x.split("|")[3] == "trip" and x.split("|")[4] == "layered" and x.split("|")[6] == "page:switch")]
        run = summary.Run(make(self.root, "no-switch", lines=lines), summary.load_manifest(self.manifest_of("rev6-S")))
        self.assertIn("F13-CPU trip (layered) page:switch max: no draws to judge", run.data_why)
        self.assertFalse([w for w in run.data_why if "page:clock" in w and "no draws to judge" in w], run.data_why)

    def test_the_f13_report_says_which_rows_are_gated(self):
        code, out = self.campaign("rev6-S")
        self.assertEqual(code, 0, out)
        self.assertIn("## F13, whole-window draw (CPU side only): every population reported; F13-CPU gates the frames the page draws in (layered), above", out)
        self.assertIn("| stream (layered) | " + " | ".join(["3.000 / 3.000 (550)"] * 5) + " | within (gated) |", out)
        self.assertIn("| stream (unlayered) | " + " | ".join(["3.000 / 3.000 (550)"] * 5) + " | within |", out)
        self.assertIn("| trip (layered) page:switch | " + " | ".join(["3.000 / 3.000 (100)"] * 5) + " | within (gated) |", out)
        self.assertIn("| trip (layered) usage:switch | " + " | ".join(["3.000 / 3.000 (100)"] * 5) + " | within |", out)

    def test_a_failure_in_the_other_copy_of_the_rows_fails_under_revision_6(self):
        # The F13-CPU rows are budgets like the rest: judged in both copies
        # (rows.txt whole and within; its logs' rows over).
        dirs = self.five(name="alt")
        bad = edit(rows(), lambda d: d["drive"] == "stream" and d["win"] == "layered", draw=5_500_000)
        set_rows(dirs[1], own(bad, "alt1"))
        with open(os.path.join(dirs[1], "rows.txt"), "w") as f:
            f.write("".join(x + "\n" for x in own(rows(), "alt1")))
        code, out = self.judge(dirs, self.manifest_of("rev6-S"))
        self.assertEqual(code, 1, out)
        self.assertIn("alt1: F13-CPU stream (layered) p99 5.500 ms (limit 5.0) (in its other copy of its rows)", out)


if __name__ == "__main__":
    unittest.main()
