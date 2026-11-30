#!/usr/bin/env python3
"""The B5 eval's desk seam, end to end: synaps-cards' own harness code
(`eval/b5/desk.py`: `Process`, `for_real_run`, `notices_in`, `received`,
`NOTICE`) driving the built `synaps-desktop --b5-desk` over its pipes, as
`eval/run.py --desk CMD` does. No daemon, no provider: the history is the
harness's own fixture (`eval/tests/fixtures/ops-history.json`, its first
call: a plan, bound), grown here as a session's would be.

  * the handshake a real run takes (`for_real_run`, D6b and D8), its
    protocol, and the commit (`--commit`, if given);
  * a dismissal, the notice riding the next message in D6b's form, once;
  * that message lost (the harness's settle), the notice riding again at
    the same version; delivered, settled, riding no more;
  * B5a's three frozen hand-backs (`crates/synaps-desktop/fixtures/b5/
    handbacks.json`, checked here to be every hand-back step of the pinned
    `eval/tasks/set.json`, verbatim), each on its block as the agent put
    it: §3.3's two lines, line 2 the task's edit, line 1 carrying its `say`
    whole (the unit tests read the same messages with B2's fold);
  * the runner's side of them (`harness.Runner.turn`, both arms, on a
    session offline): one message submitted for the hand-back, blocks on
    the desk's edit with its `say`, blocks off the task's `message`;
  * an unknown op and another version, refused; the adapter's exit at EOF.

usage: b5-desk-e2e.py --cards SYNAPS_CARDS_CHECKOUT --desk CMD [--commit SHA]
"""

import argparse
import json
import re
import sys
from pathlib import Path

FIXTURE = Path(__file__).resolve().parent.parent / "crates/synaps-desktop/fixtures/b5/handbacks.json"


def frozen_steps(cards):
    """Every hand-back step of the task set: `{task: step}`, one a task."""
    tasks = json.loads((cards / "eval/tasks/set.json").read_text())["tasks"]
    out = {}
    for t in tasks:
        for step in t["turns"]:
            if "hand_back" in step:
                assert t["id"] not in out, f"{t['id']}: one hand-back"
                out[t["id"]] = step["hand_back"]
    return out


def check_hand_back(t, text):
    """`text`, the desk's hand-back of fixture task `t`: §3.3's two lines,
    line 2 the task's edit of its block, line 1 its `say`, whole."""
    hb, put = t["hand_back"], t["history"][1]["content"][0]["input"]["ops"][0]
    lines = text.split("\n")
    assert len(lines) == 2, (t["task"], text)
    assert re.match(rf"^\[block {re.escape(t['block'])} edited r1\] ", lines[0]), (t["task"], text)
    patch, edit = json.loads(lines[1]), hb["edit"]
    if "append_step" in edit:
        assert patch["append"]["steps"][-1]["label"] == edit["append_step"], (t["task"], patch)
    elif "keep" in edit:
        assert patch["set"] == {f"hunks.{x['id']}.state": "kept" for x in put["body"]["hunks"]}, (t["task"], patch)
    else:
        assert patch["set"]["text"] == put["body"]["text"] + edit["append_text"], (t["task"], patch)
    assert f" → {hb['say']} · " in lines[0], (t["task"], "the say, whole, in line 1", text)


class Session:
    """A session of the eval's daemon, offline (as `eval/tests/
    test_harness.py`'s `_Session`): each message it's sent is recorded and
    plays a turn that starts and ends; its history is `history` and them."""

    def __init__(self, history):
        self.events, self.prompts, self.meta, self.id = [], [], {"journal_id": "j"}, "s"
        self.history, self.sent, self.queue = list(history), [], []

    def submit(self, text):
        self.sent.append(text)
        self.history.append({"role": "user", "content": text})
        self.queue += [{"ev": "turn_started", "trigger": "user", "user_text": text}, {"ev": "idle"}]

    steer = submit

    def cancel(self):
        self.queue = [{"ev": "aborted", "context_saved": True}, {"ev": "idle"}]

    def next(self, timeout):
        if self.queue:
            self.events.append((float(len(self.events)), self.queue.pop(0)))

    def until(self, pred, timeout):
        while self.queue:
            self.next(0)
            if pred(self.events[-1][1]):
                return self.events[-1][1]

    def messages(self):
        return list(self.history)


class Iso:
    cards_eval = "cards-eval"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--cards", required=True, help="a synaps-cards checkout with eval/ (B5a)")
    ap.add_argument("--desk", required=True, help="the adapter's command, as run.py's --desk takes it")
    ap.add_argument("--commit", help="the commit the adapter must name")
    a = ap.parse_args()
    sys.path.insert(0, str(Path(a.cards) / "eval"))
    from b5 import desk  # the harness's own seam

    conv = "20261130-000000-e2e0"
    history = json.loads((Path(a.cards) / "eval/tests/fixtures/ops-history.json").read_text())[:3]
    assert history[1]["content"][0]["input"]["ops"][0]["id"] == "plan", "the fixture's first call puts the plan"

    d = desk.Process(a.desk)
    try:
        desk.for_real_run(d, needs=("D6b", "D8"))
        hs = d.handshake
        assert hs["ok"] is True and hs["protocol"] == desk.PROTOCOL, hs
        assert desk.STAND_IN != d.impl, d.impl
        if a.commit:
            assert hs["commit"] == a.commit, f"the adapter names {hs['commit']!r}, not {a.commit}"
        print(f"handshake: {json.dumps(hs)}")

        r = d.dismiss(conv, "plan", history)
        assert r == {"ok": True, "version": 1}, r
        out = d.send(conv, "steer", "Go on.", history)
        assert desk.notices_in(out["text"]) == {("plan", "dismissed"): 1}, out
        assert out["text"].split("\n")[0] == "Go on.", out
        assert all(re.match(desk.NOTICE, ln) for ln in out["text"].split("\n")[1:]), out
        assert out["notices"] == [["plan", "dismissed", 1]] and isinstance(out["ticket"], int), out
        assert d.send(conv, "submit", "Next.", history)["text"] == "Next.", "a notice rides once"

        # The turn ended without it: lost. It rides again, at v1.
        turned = history + [{"role": "assistant", "content": [{"type": "text", "text": "Working."}]}]
        assert not desk.received(turned, out["text"])
        assert d.settle(conv, turned, lost=[out["ticket"]]) == {"ok": True, "feedback": []}
        again = d.send(conv, "submit", "Again.", turned)
        assert desk.notices_in(again["text"]) == {("plan", "dismissed"): 1}, again
        assert again["ticket"] != out["ticket"], again

        # Delivered: the history has it; settled, it rides no more.
        got = turned + [{"role": "user", "content": again["text"]}]
        assert desk.received(got, again["text"])
        assert d.settle(conv, got, lost=[]) == {"ok": True, "feedback": []}
        assert d.send(conv, "submit", "Next.", got + [{"role": "assistant", "content": "Ok."}]) == \
            {"text": "Next.", "notices": [], "ticket": None}

        # D8: B5a's three frozen hand-backs, as set.json has them at the pinned commit.
        fx = json.loads(FIXTURE.read_text())
        assert {t["task"]: t["hand_back"] for t in fx["tasks"]} == frozen_steps(Path(a.cards)), \
            f"the fixture is every hand-back of {a.cards}'s eval/tasks/set.json, verbatim"
        for n, t in enumerate(fx["tasks"]):
            hb = t["hand_back"]
            out = d.hand_back(f"20261130-000001-hb0{n}", {"block": {"id": t["block"]}, "edit": hb["edit"], "say": hb["say"]},
                              t["history"])
            check_hand_back(t, out.get("text", ""))
            assert set(out) == {"text", "notices", "ticket"} and out["notices"] == [], (t["task"], out)

        # The runner's side (harness.Runner.turn): one message for the hand-back, each arm's instruction in it.
        # Blocks on, the harness's fold (cards-eval) finds the live block of the kind: here, the task's own.
        from b5 import harness
        helper, grace = harness.helper, harness.QUEUED_GRACE
        try:
            harness.QUEUED_GRACE = 0
            for n, t in enumerate(fx["tasks"]):
                hb = t["hand_back"]
                live = {"blocks": [{"id": t["block"], "kind": hb["block"]["kind"], "dismissed": False, "pending": False}]}
                harness.helper = lambda cards_eval, cmd, payload, live=live: live if cmd == "fold" else None
                for arm in ("on", "off"):
                    s, rec = Session(t["history"]), {"steps": [], "sent": []}
                    r = harness.Runner(Iso(), "m", d, Path("/nonexistent"))
                    r.arm = arm
                    assert r.turn(s, f"20261130-000002-{arm}{n:02d}", {"hand_back": hb}, [], rec) == []
                    assert len(s.sent) == 1, (t["task"], arm, s.sent)
                    if arm == "on":
                        assert rec["steps"] == [{"step": "hand_back", "as": "block", "block": t["block"]}], (t["task"], rec)
                        check_hand_back(t, s.sent[0])
                    else:
                        assert rec["steps"] == [{"step": "hand_back", "as": "message"}], (t["task"], rec)
                        assert s.sent == [hb["message"]], (t["task"], s.sent)
                    assert [m.get("lost") for m in rec["sent"]] == [None], (t["task"], arm, rec["sent"])
        finally:
            harness.helper, harness.QUEUED_GRACE = helper, grace
        print(f"hand-backs: {', '.join(t['task'] for t in fx['tasks'])}: one message each, both arms; on, the say in line 1")

        r = d.request({"op": "undo", "conversation": conv, "history": got})
        assert r["ok"] is False and "undo" in r["refused"], r
        r = d.request({"op": "hello", "protocol": "b5-desk/2"})
        assert r["ok"] is False and r["protocol"] == desk.PROTOCOL, r
    finally:
        d.close()
    assert d.p.returncode == 0, f"the adapter exited {d.p.returncode}"
    print("b5-desk e2e: ok")


if __name__ == "__main__":
    main()
