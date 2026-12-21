#!/usr/bin/env python3
"""App control's platform smoke (D2b-3's activation gate): the real desk,
built with `--features control-smoke` (a debug build), on this display
with its unmodified platform pump, driven over the real relay by the real
CLI, both from synaps-cards at the desk's `cards-spec` pin.

  * the daemon is played as the families play it (`control_harness`): the
    registration record, and `daemon.sock` answering `hello` with the
    pinned daemon's `welcome`, the connection then held;
  * `cards-ext`, this process's child, `initialize`d with `control` on;
  * the desk, its first window's Any preset (`SYNAPS_DESK_CONTROL_SMOKE=any`);
  * `synaps-desk state` until the relay routes it under the window's
    grant;
  * X11's probe (6b-3): Any started the window's watch on the pointer,
    and the watch asked this X server for the buttons. Its verdict, from
    the desk's log (`control_smoke::probed`): the server's answer, none
    held, handed over in order and seeding the buttons, and when the
    seed's lease ends (G5 holds every region a plan changes for LEASE
    from the seed: where the pointer is isn't asked);
  * before any pointer event, inside that lease: `pane split --side right
    --wait 0s` answered `busy: pointer` (exit 6), not `busy: gesture`
    (the buttons are known: none held);
  * still no pointer event, as a keyboard user's desk: `pane split --side
    right --wait 5s` waits the lease out and commits on its own (its
    receipt, with its `rev`, answered after the lease ended); `state`:
    two panes, at that `rev`;
  * the pointer moved over the window through the X server (XTEST,
    `xdotool mousemove`), as the user's hand does; `pane split --side
    down` (down: the window's width has two panes' minimum, not
    necessarily three): its receipt, and `state`: three panes, at its
    `rev`;
  * `help pane.split` (cards C1d, D2 item 13): the desk's own Spec, read
    live from its `commands --all`, with `off` as this window has it; the
    CLI's cache (`~/.cache/synaps-desk/commands.json` in the smoke's HOME)
    holds that listing from this desk, with no `off` in it;
  * STOP, as the user presses it: Ctrl+Alt+Q through the X server (XTEST,
    `xdotool`), to the focused window; then `state`, and the next verb,
    each answered exactly `no_desk` (exit 3) by the relay, which is still
    running. Any other answer fails the smoke: a refusal STOP didn't make
    is no evidence that STOP worked. Then `commands` and `help pane split`
    still exit 3 (`no_desk`), the cached listing beside, marked `cached`.

Every wait is bounded (Shady #235 B2): each step has its own deadline, so
does the smoke as a whole ([`SMOKE_S`]), and so does each operation inside
a step (a CLI call at most [`CALL_S`], the relay's `initialize` answer
read against the step's deadline). An answer that comes after its step's
deadline fails the step, even a good one.

usage: control-smoke.py --desk BIN --cards-bin DIR [--self-test relay-gone]
       (under X: DISPLAY set)

`--self-test relay-gone` is the smoke's own control: the relay is killed
just before STOP, so the refusals after it are the relay's absence, not
STOP's. The smoke must fail.
"""

import argparse
import json
import os
import re
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WELCOME = ROOT / "crates/synaps-client/tests/fixtures/pages/welcome.json"
STOP_KEY = "ctrl+alt+q"  # control_ui::stop_key(false), as X names it
# The whole smoke, from the relay's start to STOP's refusals (the build is
# CI's own budget).
SMOKE_S = 180
# One `synaps-desk` call, at most.
CALL_S = 10
# X11's probe's verdict, as the desk says it (`control_smoke::probed`):
# any, and one that seeded the buttons (what the server said, and the
# seed's lease's end in unix ms).
PROBED = re.compile(r"^control-smoke: X11's probe: .*$", re.M)
SEEDED = re.compile(r"control-smoke: X11's probe: (.*), ordered, seeded; the seed's lease ends at unix ms (\d+)")
# The lease's end is the desk's reading of the wall clock, an answer's
# arrival ours: one clock, read a moment apart. A commit before the end
# by more than this is one the lease didn't hold.
LEASE_SLACK_S = 0.05
# STOP's answer on the wire, as the pinned CLI gives it.
STOPPED = ("no_desk", 3)

SMOKE_BY = None


def fail(what):
    raise SystemExit(f"control-smoke: {what}")


def by_in(secs):
    """The deadline `secs` from now, never past the smoke's own."""
    return min(time.monotonic() + secs, SMOKE_BY)


def within(secs, what, f):
    """`f(by)` until it gives something, `by` being `secs` from now (or the
    smoke's own deadline, if sooner): `f` bounds what it does by `by`. A
    value given after `by` fails, as nothing by then does."""
    by = by_in(secs)
    while True:
        if time.monotonic() >= by:
            fail(f"{what}: not within {secs} s")
        v = f(by)
        if time.monotonic() > by:
            fail(f"{what}: answered after its {secs} s")
        if v is not None:
            return v
        time.sleep(0.05)


class Home:
    """A home of its own: `.synaps-cli/run` (0700), the cards plugin's
    folder, a runtime folder."""

    def __init__(self):
        self.dir = Path(tempfile.mkdtemp(prefix="synaps-smoke-"))
        self.run = self.dir / ".synaps-cli/run"
        for d in (self.run, self.dir / ".synaps-cli/plugins/cards", self.dir / "xdg"):
            d.mkdir(parents=True)
        self.run.chmod(0o700)
        self.sock = self.run / "synaps-desk-control.sock"


def daemon(home):
    """The registration record naming this process, and `daemon.sock`
    answering each `hello` with the pinned `welcome` (as this pid), each
    connection then held open and read to its end: the desk's client stays
    welcomed."""
    me = os.getpid()
    sock = home.run / "daemon.sock"
    rec = {
        "pid": me, "protocol_version": 3, "daemon_version": "0.13.0", "profile": None,
        "started_at": "2026-12-04T15:27:42.518409509Z", "socket": str(sock), "exe": "/usr/bin/synaps", "generation": 1,
    }
    tmp = home.run / ".daemon.json.tmp"
    tmp.write_text(json.dumps(rec, indent=2))
    tmp.chmod(0o600)
    tmp.rename(home.run / "daemon.json")
    raw = WELCOME.read_text().strip()
    w = json.loads(raw)
    raw = raw.replace(f'"pid":{w["pid"]}', f'"pid":{me}', 1) + "\n"
    assert json.loads(raw)["pid"] == me, "the welcome names this pid"
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(str(sock))
    srv.listen(16)

    def serve(c):
        with c, c.makefile("rb") as r:
            if r.readline():
                c.sendall(raw.encode())
                while r.readline():
                    pass

    def accept():
        while True:
            c, _ = srv.accept()
            threading.Thread(target=serve, args=(c,), daemon=True).start()

    threading.Thread(target=accept, daemon=True).start()


class Ext:
    """`cards-ext` in a cleared environment with the host's variables. Its
    process is held from the start, so a failed `initialize` still ends it."""

    def __init__(self, home, exe):
        env = {"PATH": os.environ.get("PATH", ""), "LANG": "C.UTF-8", "TERM": "dumb", "HOME": str(home.dir), "XDG_RUNTIME_DIR": str(home.dir / "xdg")}
        self.home = home
        self.p = subprocess.Popen([exe], cwd=home.dir, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
        self.buf = b""

    def initialize(self):
        """`initialize`d with `control` on, its answer read within 15 s;
        then its control socket bound, within 15 s more."""
        params = {
            "synaps_version": "0.13.0", "extension_protocol_version": 1, "plugin_id": "cards",
            "plugin_root": str(self.home.dir / ".synaps-cli/plugins/cards"), "config": {"control": True}, "features": [],
        }
        r = self.request("initialize", params, by_in(15))
        if "result" not in r:
            fail(f"initialize: {r}")
        within(15, "the control socket bound", lambda by: True if self.home.sock.exists() else None)

    def request(self, method, params, by):
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
        self.p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        self.p.stdin.flush()
        while True:
            m = self.message(by)
            if m.get("id") == 1:
                return m

    def message(self, by):
        """Its next message, read by `by` (a pipe read waits on nothing
        past it)."""
        fd = self.p.stdout.fileno()
        while True:
            head = re.search(rb"\r?\n\r?\n", self.buf)
            if head:
                n = re.search(rb"Content-Length: *(\d+)", self.buf[: head.start()])
                if not n:
                    fail(f"cards-ext: a message with no length: {self.buf[:200]!r}")
                end = head.end() + int(n.group(1))
                if len(self.buf) >= end:
                    m, self.buf = self.buf[head.end() : end], self.buf[end:]
                    return json.loads(m)
            left = by - time.monotonic()
            if left <= 0:
                fail("cards-ext: no answer to initialize in time")
            ready, _, _ = select.select([fd], [], [], left)
            if ready:
                chunk = os.read(fd, 65536)
                if not chunk:
                    fail("cards-ext closed its output")
                self.buf += chunk

    def alive(self):
        return self.p.poll() is None

    def stop(self):
        try:
            self.p.stdin.close()
        except OSError:
            pass
        try:
            self.p.wait(10)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait(10)


class Cli:
    def __init__(self, exe, home):
        self.exe, self.env = exe, {"PATH": os.environ.get("PATH", ""), "HOME": str(home.dir), "SYNAPS_DESK_CONTROL_SOCKET": str(home.sock)}

    def __call__(self, *args, by=None, poll=False):
        """One `synaps-desk` process, given at most [`CALL_S`] and never past
        `by` (default: [`CALL_S`] from now): its exit and its JSON. Not done
        in time: `None` if `poll` (the caller tries again while it may),
        else the smoke fails. An answer after `by` fails it either way."""
        what = f"synaps-desk {' '.join(args)}"
        by = by_in(CALL_S) if by is None else by
        left = min(CALL_S, by - time.monotonic())
        if left <= 0:
            fail(f"{what}: no time left")
        try:
            p = subprocess.run([self.exe, *args], env=self.env, capture_output=True, text=True, timeout=left)
        except subprocess.TimeoutExpired:
            if poll:
                print(f"  {what} -> no answer in {left:.1f} s")
                return None
            fail(f"{what}: no answer in {left:.1f} s")
        if time.monotonic() > by:
            fail(f"{what}: answered after its deadline")
        try:
            out = json.loads(p.stdout)
        except json.JSONDecodeError:
            fail(f"{what}: not JSON (exit {p.returncode}): {p.stdout!r} {p.stderr!r}")
        print(f"  {what} -> exit {p.returncode}: {json.dumps(out)[:300]}")
        return p.returncode, out


def said(out):
    """`ok`, or the error's code with its reason."""
    if out.get("ok") is True:
        return "ok"
    e = out.get("error", {})
    why = e.get("why") or e.get("detail")
    return f"{e.get('code')}: {why}" if why else str(e.get("code"))


def code_of(code, out):
    """An answer as (its error code, its exit); `ok` for a success."""
    return ("ok", code) if out.get("ok") is True else (out.get("error", {}).get("code"), code)


def log_text(home):
    """The desk's output so far (its stdout and stderr)."""
    p = home.dir / "desk.log"
    return p.read_text(errors="replace") if p.exists() else ""


def x(args, by):
    """An `xdotool` command, done by `by`."""
    left = min(10, by - time.monotonic())
    if left <= 0:
        fail(f"xdotool {' '.join(args)}: no time left")
    try:
        return subprocess.run(["xdotool", *args], capture_output=True, text=True, timeout=left)
    except subprocess.TimeoutExpired:
        fail(f"xdotool {' '.join(args)}: not done in {left:.1f} s")


def window_of(pid):
    """The desk's X window (`xdotool search --pid`), within 60 s."""
    def find(by):
        ids = x(["search", "--pid", str(pid)], by).stdout.split()
        return ids[-1] if ids else None
    return within(60, f"a window for pid {pid}", find)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--desk", required=True, help="synaps-desktop built with --features control-smoke")
    ap.add_argument("--cards-bin", required=True, help="the folder with cards-ext and synaps-desk, at the pin")
    ap.add_argument("--self-test", choices=["relay-gone"], default=None)
    ap.add_argument("mode", nargs="?", default="")
    a = ap.parse_args()
    # cards-ext's parent must be a daemon by its argv (Linux's courtesy
    # check, `page/roots.rs`): this script again, as `… daemon`.
    if a.mode != "daemon":
        again = [sys.executable, __file__, "--desk", a.desk, "--cards-bin", a.cards_bin]
        if a.self_test:
            again += ["--self-test", a.self_test]
        os.execv(sys.executable, again + ["daemon"])
    assert os.environ.get("DISPLAY"), "run under X (xvfb-run)"
    global SMOKE_BY
    SMOKE_BY = time.monotonic() + SMOKE_S
    bins = Path(a.cards_bin)
    home = Home()
    desk = None
    ext = None
    ok = False
    try:
        daemon(home)
        ext = Ext(home, str(bins / "cards-ext"))
        ext.initialize()
        cli = Cli(str(bins / "synaps-desk"), home)
        env = dict(os.environ)
        env.update({
            "HOME": str(home.dir), "XDG_CONFIG_HOME": str(home.dir / ".config"), "XDG_DATA_HOME": str(home.dir / ".local/share"),
            "SYNAPS_DESK_CONTROL_SMOKE": "any", "SYNAPS_DESK_CONTROL_SOCKET": str(home.sock),
        })
        env.pop("SYNAPS_BASE_DIR", None)
        env.pop("SYNAPS_RUNTIME_DIR", None)
        log = open(home.dir / "desk.log", "w")
        desk = subprocess.Popen([a.desk], env=env, stdout=log, stderr=subprocess.STDOUT)
        wid = window_of(desk.pid)
        print(f"control-smoke: the desk's window {wid}")

        # Any on, and the relay routes under its grant.
        def routed(by):
            r = cli("state", by=by, poll=True)
            return r[1] if r and r[1].get("ok") is True and r[1].get("grant") else None
        st = within(60, "the relay routing state under the window's grant", routed)
        grant, r0 = st["grant"], st["result"]["window"]["rev"]
        assert st["result"]["window"]["grant"] == grant, st
        assert len(st["result"]["panes"]) == 1, st

        # X11's probe (6b-3): the watch Any started asked this server for
        # the buttons. Its verdict, as the desk said it: the server's
        # answer, none held (no hand on this display), seeding the
        # buttons, and when the seed's lease ends (wall clock, the desk's
        # and ours).
        def probed(by):
            m = PROBED.search(log_text(home))
            return m.group(0) if m else None
        verdict = within(20, "X11's probe's verdict in the desk's log", probed)
        print(f"control-smoke: the desk said: {verdict.removeprefix('control-smoke: ')}")
        m = SEEDED.fullmatch(verdict)
        if not m or m.group(1) != "Known(Buttons(0))":
            fail(f"X11's probe: not the server's answer with none held, seeding the buttons: {verdict}")
        lease_end = int(m.group(2)) / 1000

        # Before any pointer event, inside the seed's lease: a verb is
        # held for the pointer (G5 everywhere), not as a gesture: the
        # buttons are known, none held.
        code, out = cli("pane", "split", "--side", "right", "--wait", "0s")
        at = time.time()
        if (code, said(out)) != (6, "busy: pointer"):
            fail(
                f"before any pointer event: split answered {said(out)} (exit {code}), not busy: pointer (exit 6), "
                f"{at - lease_end:+.2f} s from the seed's lease's end: {out}"
            )
        print(f"control-smoke: before any pointer event, {lease_end - at:.2f} s before the seed's lease ends, a verb is busy: pointer (exit 6)")

        # Still no pointer event, as a keyboard user's desk: the call waits
        # the lease out, and commits on its own once it ends (6b-3: no hand
        # on the mouse needed).
        code, out = cli("pane", "split", "--side", "right", "--wait", "5s")
        at = time.time()
        assert (code, said(out)) == (0, "ok"), out
        if at < lease_end - LEASE_SLACK_S:
            fail(f"with no pointer event, the split committed {lease_end - at:.2f} s before the seed's lease ended: {out}")
        assert out["result"] == {"pane": "p2"}, out
        assert out["rev"] == r0 + 1, f"rev {out['rev']} after {r0}"
        assert out.get("replayed") is None, out
        rev = out["rev"]
        print(f"control-smoke: with no pointer event at all, the waiting split committed {at - lease_end:.2f} s after the seed's lease ended")
        _, st = cli("state")
        assert said(st) == "ok", st
        panes = [p["id"] for p in st["result"]["panes"]]
        assert panes == ["p1", "p2"], st
        assert st["result"]["window"]["rev"] == rev, st

        # The user's hand: two moves over the window, so at least one is a
        # move wherever the pointer was.
        by = by_in(20)
        for keys in (["mousemove", "--window", wid, "3", "3"], ["mousemove", "--window", wid, "6", "6"]):
            r = x(keys, by)
            if r.returncode != 0:
                fail(f"xdotool {' '.join(keys)}: exit {r.returncode}: {r.stderr.strip()}")

        # A verb after it: its committed receipt, with the view's rev.
        code, out = cli("pane", "split", "--side", "down")
        assert (code, said(out)) == (0, "ok"), out
        assert out["result"] == {"pane": "p3"}, out
        assert out["rev"] == rev + 1, f"rev {out['rev']} after {rev}"
        assert out.get("replayed") is None, out
        rev = out["rev"]
        _, st = cli("state")
        assert said(st) == "ok", st
        panes = [p["id"] for p in st["result"]["panes"]]
        assert sorted(panes) == ["p1", "p2", "p3"], st
        assert st["result"]["window"]["rev"] == rev, st

        # help <cmd>: the desk's Spec, live, and the listing cached
        # without off (cards C1d).
        code, out = cli("help", "pane.split")
        assert (code, said(out)) == (0, "ok"), out
        spec = out["result"]
        assert spec["id"] == "pane.split" and "off" in spec and spec["agent"] is not None, out
        instance = out["target"]["desk"]
        cache = home.dir / ".cache/synaps-desk/commands.json"
        kept = json.loads(cache.read_text())
        ids = [x["id"] for x in kept["specs"]]
        assert (kept["version"], kept["desk"], kept["all"]) == (1, instance, True), kept
        assert "pane.split" in ids and "commands" in ids, kept
        assert all("off" not in x for x in kept["specs"]), "off is the window's now: never cached"
        print(f"control-smoke: help pane.split is the desk's; {len(ids)} Specs cached without off")

        if a.self_test == "relay-gone":
            print("control-smoke: self-test: the relay killed before STOP")
            ext.p.kill()
            ext.p.wait(10)
        # STOP, as the user presses it.
        by = by_in(20)
        for keys in (["windowfocus", "--sync", wid], ["key", "--clearmodifiers", STOP_KEY]):
            r = x(keys, by)
            if r.returncode != 0:
                fail(f"xdotool {' '.join(keys)}: exit {r.returncode}: {r.stderr.strip()}")

        # `state` until it is refused (an answer that's still `ok` is STOP
        # not yet seen); that refusal, exactly STOP's.
        def refused(by):
            r = cli("state", by=by, poll=True)
            return r if r and r[1].get("ok") is not True else None
        got = code_of(*within(10, "STOP ending the window's grant", refused))
        if got != STOPPED:
            fail(f"after STOP: state answered {got[0]} (exit {got[1]}), not no_desk (exit 3)")
        print("control-smoke: after STOP, state is no_desk (exit 3)")
        got = code_of(*cli("pane", "split", "--side", "right"))
        if got != STOPPED:
            fail(f"after STOP: a verb answered {got[0]} (exit {got[1]}), not no_desk (exit 3)")
        print("control-smoke: after STOP, a verb is no_desk (exit 3)")
        if not ext.alive():
            fail("after STOP: the relay is gone, so its refusals prove nothing")
        # No desk: the cached listing beside the refusal, never success.
        code, out = cli("commands")
        cached = out.get("cached") or {}
        if code_of(code, out) != STOPPED or cached.get("at") != kept["at"] or cached.get("desk") != instance:
            fail(f"after STOP: commands isn't no_desk (exit 3) with the cache beside it: {json.dumps(out)[:400]}")
        if not cached.get("result") or any("off" in x for x in cached["result"]):
            fail(f"after STOP: commands' cached listing: {json.dumps(cached)[:400]}")
        code, out = cli("help", "pane", "split")
        cached = (out.get("cached") or {}).get("result") or {}
        if code_of(code, out) != STOPPED or cached.get("id") != "pane.split" or "off" in cached:
            fail(f"after STOP: help pane split isn't no_desk (exit 3) with the cached Spec: {json.dumps(out)[:400]}")
        print("control-smoke: after STOP, commands and help are no_desk (exit 3), the cache beside, without off")
        if desk.poll() is not None:
            fail(f"after STOP: the desk exited ({desk.returncode})")
        ok = True
    finally:
        if desk is not None:
            desk.terminate()
            try:
                desk.wait(10)
            except subprocess.TimeoutExpired:
                desk.kill()
        if ext is not None:
            ext.stop()
        text = log_text(home)
        print("---- the desk's output (tail) ----")
        print("\n".join(text.splitlines()[-60:]))
        assert "control-smoke: Any on, grant" in text or not ok, "the preset said nothing"
        if "panicked" in text:
            ok = False
            print("control-smoke: the desk panicked")
        shutil.rmtree(home.dir, ignore_errors=True)
    print("control-smoke: ok" if ok else "control-smoke: FAILED")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
