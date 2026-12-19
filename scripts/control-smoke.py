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
    grant; `pane split --side right`: a committed receipt with its `rev`;
    `state`: two panes, at that `rev`;
  * STOP, as the user presses it: Ctrl+Alt+Q through the X server (XTEST,
    `xdotool`), to the focused window; the next verb is refused, and
    nothing ran.

usage: control-smoke.py --desk BIN --cards-bin DIR [--self-test relay-gone]
       (under X: DISPLAY set)

`--self-test relay-gone` is the smoke's own control: the relay is killed
just before STOP, so the refusals after it are the relay's absence, not
STOP's. The smoke must fail.
"""

import argparse
import json
import os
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


def within(secs, what, f):
    """`f()` until it gives something, at most `secs`; else fail with `what`."""
    by = time.monotonic() + secs
    while True:
        v = f()
        if v is not None:
            return v
        if time.monotonic() >= by:
            sys.exit(f"control-smoke: {what}: not within {secs} s")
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
    """`cards-ext` in a cleared environment with the host's variables,
    `initialize`d with `control` on; its control socket bound."""

    def __init__(self, home, exe):
        env = {"PATH": os.environ.get("PATH", ""), "LANG": "C.UTF-8", "TERM": "dumb", "HOME": str(home.dir), "XDG_RUNTIME_DIR": str(home.dir / "xdg")}
        self.p = subprocess.Popen([exe], cwd=home.dir, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        r = self.request("initialize", {
            "synaps_version": "0.13.0", "extension_protocol_version": 1, "plugin_id": "cards",
            "plugin_root": str(home.dir / ".synaps-cli/plugins/cards"), "config": {"control": True}, "features": [],
        })
        assert "result" in r, f"initialize: {r}"
        within(15, "the control socket bound", lambda: True if home.sock.exists() else None)

    def request(self, method, params):
        body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
        self.p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
        self.p.stdin.flush()
        n = 0
        while True:
            line = self.p.stdout.readline()
            assert line, "cards-ext closed its output"
            line = line.strip()
            if not line:
                break
            if line.startswith(b"Content-Length: "):
                n = int(line.split(b": ")[1])
        return json.loads(self.p.stdout.read(n))

    def stop(self):
        self.p.stdin.close()
        try:
            self.p.wait(10)
        except subprocess.TimeoutExpired:
            self.p.kill()


class Cli:
    def __init__(self, exe, home):
        self.exe, self.env = exe, {"PATH": os.environ.get("PATH", ""), "HOME": str(home.dir), "SYNAPS_DESK_CONTROL_SOCKET": str(home.sock)}

    def __call__(self, *args):
        """One `synaps-desk` process: its exit and its JSON."""
        p = subprocess.run([self.exe, *args], env=self.env, capture_output=True, text=True, timeout=60)
        try:
            out = json.loads(p.stdout)
        except json.JSONDecodeError:
            sys.exit(f"control-smoke: synaps-desk {' '.join(args)}: not JSON (exit {p.returncode}): {p.stdout!r} {p.stderr!r}")
        print(f"  synaps-desk {' '.join(args)} -> exit {p.returncode}: {json.dumps(out)[:300]}")
        return p.returncode, out


def said(out):
    """`ok`, or the error's code with its reason."""
    if out.get("ok") is True:
        return "ok"
    e = out.get("error", {})
    why = e.get("why") or e.get("detail")
    return f"{e.get('code')}: {why}" if why else str(e.get("code"))


def window_of(pid):
    """The desk's X window (`xdotool search --pid`)."""
    def find():
        r = subprocess.run(["xdotool", "search", "--pid", str(pid)], capture_output=True, text=True)
        ids = r.stdout.split()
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
    bins = Path(a.cards_bin)
    home = Home()
    desk = None
    ext = None
    ok = False
    try:
        daemon(home)
        ext = Ext(home, str(bins / "cards-ext"))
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
        def routed():
            _, out = cli("state")
            return out if out.get("ok") is True and out.get("grant") else None
        st = within(60, "the relay routing state under the window's grant", routed)
        grant, r0 = st["grant"], st["result"]["window"]["rev"]
        assert st["result"]["window"]["grant"] == grant, st
        assert len(st["result"]["panes"]) == 1, st

        # A verb: its committed receipt, with the view's rev.
        code, out = cli("pane", "split", "--side", "right")
        assert (code, said(out)) == (0, "ok"), out
        assert out["result"] == {"pane": "p2"}, out
        assert out["rev"] == r0 + 1, f"rev {out['rev']} after {r0}"
        assert out.get("replayed") is None, out
        rev = out["rev"]
        _, st = cli("state")
        assert said(st) == "ok", st
        panes = [p["id"] for p in st["result"]["panes"]]
        assert panes == ["p1", "p2"], st
        assert st["result"]["window"]["rev"] == rev, st

        if a.self_test == "relay-gone":
            print("control-smoke: self-test: the relay killed before STOP")
            ext.p.kill()
            ext.p.wait(10)
        # STOP, as the user presses it.
        subprocess.run(["xdotool", "windowfocus", "--sync", wid], check=True, timeout=10)
        subprocess.run(["xdotool", "key", "--clearmodifiers", STOP_KEY], check=True, timeout=10)

        def refused():
            c, out = cli("state")
            return (c, out) if out.get("ok") is not True else None
        c, out = within(10, "STOP ending the window's grant", refused)
        print(f"control-smoke: after STOP, state is {said(out)} (exit {c})")
        code, out = cli("pane", "split", "--side", "right")
        assert code != 0 and out.get("ok") is not True, f"a verb ran after STOP: {out}"
        print(f"control-smoke: after STOP, a verb is {said(out)} (exit {code})")
        assert desk.poll() is None, "the desk is still running"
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
        text = (home.dir / "desk.log").read_text(errors="replace") if (home.dir / "desk.log").exists() else ""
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
