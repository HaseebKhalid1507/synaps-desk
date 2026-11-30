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
  * a hand-back (the shelf task's edit: a plan's new last step), §3.3's
    two lines, `say` not in them;
  * an unknown op and another version, refused; the adapter's exit at EOF.

usage: b5-desk-e2e.py --cards SYNAPS_CARDS_CHECKOUT --desk CMD [--commit SHA]
"""

import argparse
import json
import re
import sys
from pathlib import Path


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

        # D8: the shelf task's edit.
        hb = d.hand_back(conv, {"block": {"id": "plan"}, "edit": {"append_step": "Also add Loans.queue(isbn)."},
                                "say": "Go ahead with the plan as I left it."}, got)
        lines = hb.get("text", "").split("\n")
        assert re.match(r"^\[block plan edited r[1-9][0-9]{0,3}\] ", lines[0]), hb
        patch = json.loads(lines[1])
        assert re.fullmatch(r"[0-9a-f]{32}", patch["of"]) and any(
            s.get("label") == "Also add Loans.queue(isbn)." for s in patch["append"]["steps"]), patch
        assert len(lines) == 2 and "Go ahead" not in hb["text"] and hb["say"]["carried"] is False, hb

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
