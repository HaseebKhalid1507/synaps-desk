# Retained output: the daemon's framing, as it sent it

What SynapsCLI `013d1c47` (`dev`, release 0.13.0) sent for one real call per
case: its live `ToolResult` (`<case>.live.txt`: the event's `result`), its
history `tool_result` (`<case>.history.txt`: the block's `content`), and a
worker journal's copy of the live one (`<case>.journal.txt`, only where it
differs from the live one). Byte for byte, pinned by `MANIFEST` (name,
SHA-256, bytes). `.gitattributes` keeps them byte for byte on every platform.
`cases.json` lists each case's settings.

Nothing here is hand-made, and no helper was called on its own. A throwaway
test module (`generator.rs.txt`, appended to the end of
`crates/agent-engine/src/runtime/stream.rs` at that commit, inside its
`rich_output_tests`) drives the stream loop's own test harness:
`spawn_mock` plays the provider, `harness_session` sets the session as the
daemon's tests do (`max_tool_output` 30,000 unless a case says otherwise),
and `run_stream_internal` runs one real call through the gate, the
`after_tool_call` hook, the inner cut, the 256 KiB preview, history
selection, virtualisation and cancellation. The journal's copy is the
journal's own conversion (`subagent_watch::WatchEvent::from_stream`) of that
live event. `bash` is the real tool, run by the real shell.

A virtualised note names the spill file where the generator ran
(`/home/haseeb/work/o1fx/out/o1fx-spill/…`): a recorded reference, which
the desk never opens.

To make them again:

```sh
git -C SynapsCLI archive 013d1c47 | tar -x -C src
python3 - <<'EOF'
p = "src/crates/agent-engine/src/runtime/stream.rs"
s = open(p).read()
open(p, "w").write(s[:-2] + open("generator.rs.txt").read() + "}\n")
EOF
cd src && O1_FIXTURE_DIR=$PWD/../out \
  cargo test -p synaps-engine --lib --locked o1_fixture_gen -- --nocapture --test-threads=1
```

then copy `out/*.txt` and `out/cases.json` here, leaving out
`o1fx-not-a-dir` and `o1fx-spill/`, and rewrite `MANIFEST`.
