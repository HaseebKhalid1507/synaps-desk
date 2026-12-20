# App control's turn budget

DESIGN §5.3 ("Budget") allows a control turn at most **1 ms typical and 4 ms worst**, on the 10k-item fixture and on 9 panes × 500 tabs. D2's item 8a measures it. Lynx ruled on it (on Shady's #245 B2):
- CI gates each case's median, never one pooled across cases, and reports the rest as telemetry.
- The 4 ms worst is the observed maximum of a manual run on an idle machine, before the flip. It is never measured on a shared runner.

## The harness

`src/control_budget.rs`, built only with the `control-budget` feature. No shipped build has the feature: it switches Any on and makes the verbs live with no hand at the palette. CI's release job checks the shipped binary has no `--control-budget` in it.

`synaps-desktop --control-budget` runs a release build (the shipped profile: `opt-level = 3`, thin LTO, one codegen unit):
- **Platform:** the desk runs on gpui's real headless platform, with its own dispatcher and main-thread queue, and a 2400 × 1400 window that lays out but never paints.
- **Relay:** a thread of the same process plays the relay over a real Unix socket. The lane's own thread handles the socket.
- **Turns:** the window's own pump takes every turn, woken by the lane.

**What is timed:** each pump turn that did something. The clock covers the whole `update_in` around `AppView::control_turn`, which includes:
- naming;
- the table's turn or wake;
- replay and dispatch;
- landings;
- the replies handed to the lane;
- the settle;
- the effects gpui flushes at the end of the update.

The socket's waits, the lane's thread and the frames drawn between calls are not timed; they have their own tests. The harness adds two `Instant::now()` calls and a thread-local push per turn. The `cfg(test)` oracle isn't built: this is a binary, not a test.

**How calls are sent:**
- Each case is one kind of call on one fixture. Calls go one at a time, each answered before the next, paced under the lane's arrival bucket.
- Each case starts with a warm-up (`--warm`, default 5) that isn't counted, then takes `--samples` (default 50).
- A turn is matched to its call by the lane's frame id, so nothing is dropped. A turn with another outcome (a reservation's `rate_limited`) is its own case, reported and gated like the rest. A turn that ran no call is the `wake` case.

| Fixture | What it is | Cases |
|---|---|---|
| items | one pane, its chat 10k items or more (`synaps_client::synthetic::history`) | `state`; `scroll.to` top and bottom in turn; a refusal (`pane.close p99`: `not_found`); a committed call's replay; a `pane.split` and then the `pane.close` of the pane it made, as two cases |
| tabs | then 9 panes × 500 tabs; the first pane keeps its 10k items | `state` (cut to its 64 KiB, checked); `scroll.to`; a refusal; a replay |

Each case reports how full the audit ring (512) was when it began. The ring is full for the later cases.

**Output:** a table on stderr (n, p50, p95, p99, maximum, in µs, nearest rank) and one JSON object on stdout (`--json PATH` writes it too). **Exit codes:** 0 within the budget, 1 past it (each case named), 2 if the run itself went wrong (a fixture short, an outcome other than the case's, a turn that matches no call).

**Not covered:**
- **The landing path.** With no daemon nothing attaches, so `ctl_landed` stays empty.
- **A call that waits and is woken later.** The `wake` case is only timer wakes.
- **The replay table at its cap.** That is #247's component test and the real pump's STOP.
- **Painting.** The window never paints. Frames are drawn between calls, outside the timed span.

## In CI

CI's `control-budget` job builds the harness in release. It then runs it with the defaults and fails if any case's p50 is over 1000 µs. p95, p99 and the maximum go in the job summary as telemetry.

Then it checks the gate itself: `--slow-turn-us 1500` spins every timed turn to 1.5 ms, and the run must exit 1, with every case over its median.

## The manual acceptance (before the flip)

On an idle machine (nothing else running, on mains power, the governor noted):

```sh
scripts/control-budget-manual.sh [OUT_DIR]
```

The script builds the harness and runs it once, with fixed settings: 20 warm-ups and 200 samples a case. It gates every case's median at 1 ms and its maximum at 4 ms (`--max-us 4000`).

It writes three files to `OUT_DIR`:
- `machine.txt`: host, kernel, CPU, governor, memory, the load before and after, rustc, the commit and whether the tree was dirty, the exact build and run lines, and the exit;
- `budget.json`: every case's n, p50, p95, p99 and maximum;
- `table.txt`.

Rules for the run:
- It refuses to run on CI.
- It warns, and records, when the 1-minute load is over 1 at the start.
- No sample is dropped, and a failed run is not repeated until one passes. A run spoiled by the machine (load, thermal limits) is reported as inconclusive, with its files.

Put the run's files in the evidence repo (`pr-<n>/control-budget/`, see `EVIDENCE.md`) and link them from the flip's PR.

**What a pass proves:** on that machine and build, in that run, no sampled turn of any case took more than 4 ms, and each case's median was at most 1 ms. The maximum is a sample maximum, not a bound; another machine, load or fixture can exceed it.
