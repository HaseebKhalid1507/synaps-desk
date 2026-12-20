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

The socket's waits, the lane's thread and the frames drawn between calls are not timed; they have their own tests. One exception is said beside the turns, never gated: `state`'s answer is made on the lane's thread as it takes it (#254 round 4: its export, read in the turn, fitted to its room and made JSON there, off the window's turn). The lane's thread times each one, and each `state` case reports their p50 and maximum after its warm-up (the table's `lane` columns, the JSON's `lane`), so the work moved off the window's thread is shown, not hidden. Each successful `state` call must have exactly one such sample, or the run stops with exit 2. **What those columns measure:** only `StateRead::value`, the export fitted to its room and made a JSON value. Not the time the answer waits in the lane's queue, its framing, its socket write, the lane's total cost, or the reply's latency. The harness adds two `Instant::now()` calls and a thread-local push per turn. The `cfg(test)` oracle isn't built: this is a binary, not a test.

**How calls are sent:**
- Each case is one kind of call on one fixture. Calls go one at a time, each answered before the next, paced under the lane's arrival bucket.
- Each case starts with a warm-up (`--warm`, default 5) that isn't counted, then takes `--samples` (default 50).
- A turn is matched to its call by the lane's frame id, so nothing is dropped. A turn with another outcome (a reservation's `rate_limited`) is its own case, reported and gated like the rest.
- Every call of a case must answer the case's outcome (`CASES`: `ok`, `not_found` for the refusal, `replayed` for the replay). The first call that doesn't, the phase's first above all, stops the run with exit 2 and its answer, a refusal's code and why included. A `rate_limited` (the reservation bucket's: 20 new ids, then 2 a second) is sent again once its time is up.
- At least 90 % of `--samples` of each case must pair with their turns, and the run must report exactly the twelve cases in `CASES`: none missing, and none besides them but a case's own `rate_limited`. Otherwise the run is an error (exit 2), so a case can't disappear and pass, nor a refusal hide in one.
- Pump turns that took no call are counted and reported (`pump_turns_without_a_call`). They are not a case and not timer work.

**The user, idle, before the first call:** the window draws a frame, the pointer moves once outside it (no button held, so no press for G4 and no lease on any region for G5), which also ends the watch's start knowing no button (6b-3: until every button is known, G4 answers `gesture`), and frames are drawn until nothing is under way (G4). The harness checks that the window's pointer watch saw the move and that nothing is still under way, or it exits 2 naming what is. On gpui's headless platform, GPUI names the compositor `headless` whatever `DISPLAY` says, so the watch reads its events as synthetic ones: the move says all five buttons released. No X11 probe is asked, so no lease is seeded on every region (G5) for any case to measure. The harness checks every button known and released, and that the watch isn't X11's and has no seeded lease. The frames matter on gpui's headless platform too: nothing draws a frame unless asked, so the user's split in the items fixture would never land its flight, and G4 would answer every call `busy: gesture`. Between calls the harness draws frames the same way and checks the same thing.

| Fixture | What it is | Cases |
|---|---|---|
| items | two panes, as the user split them: the first holds the chat of 10k items or more (`synaps_client::synthetic::history`) and is the agent's target; the second, empty, has the focus. G1 refuses an agent's call that touches the focused pane, so the target is never the focused one (the harness checks). | `state`; `scroll.to` top and bottom of the first pane in turn, each checked to have moved its list there with the chat unchanged; a refusal (`pane.close p99`: `not_found`); the replay of a `scroll.to` checked to have committed; a `pane.split` of the first pane and then the `pane.close` of the pane it made, as two cases |
| tabs | then 9 panes, each given 500 tabs on top of what it had (at least 500 a pane; the harness checks at least 4,500 in all, and the JSON's `tabs_per_pane` is that minimum, not a count); the first pane still shows its 10k items (checked); the focus stays where the user left it | `state` (cut to its 64 KiB, checked); `scroll.to` (checked as above); a refusal; a replay |

**The worst parked turn (`parked`, on each fixture; Shady's #244 R3).** A pump turn with calls parked first judges each one again, dry: its plan and the gates, nothing run (`control_turn` → `control_verdict`). If any verdict changed, every parked call is poked, and the desk then attempts one for real. The case times the worst such turn at this head: the window's every waiting call parked (`WAITING_PER_WINDOW`, 8), all eight judged changed, and one attempt that commits. Each round:
1. The user presses a button outside the window (G4: a gesture). Eight `scroll.to` calls on the target are sent, each with a 20 s wait, each held on `busy: gesture` (parked: no `busy` goes back on the wire while it waits). The harness checks that the watch knows the left button held and every other released, so the calls park on the press and never on buttons not known (6b-3). Before each next call, it checks that call parked, nothing due on the desk, and the window's note for buttons not known off.
2. The timed turns so far are dropped, and the user lets go (a mouse-up, which nudges the pump). The harness checks the watch then knows every button released.
3. The pump's next turn judges all eight again, finds them changed, and attempts one: it commits. That turn is the sample. The next seven, each with one parked call fewer, are not.
4. Every call must answer `ok`, and exactly one turn after the release must have judged eight parked calls (the harness's hook records how many each turn judged). Otherwise the run is an error (exit 2).

Each round's eight calls are new ids, and the reservation bucket allows 2 a second, so a round waits 4.5 s first. `--parked N` sets the rounds (default 20, after one not counted); the manual acceptance runs 50.

Each case reports how full the audit ring (512) was when it began. That is reported, not a claim of the ring at its cap.

**Isolated:** before the app starts, the harness points `HOME` and the XDG directories into its own temporary directory and checks that the settings path, and the audit file beside it, are in there. The audit's real work (lines serialised and handed to the file's thread, the file written and rotated) runs on that copy, never on the user's. The run fails if the audit wrote nothing. The JSON names the audit file and its line count.

**Output:** a table on stderr (n, p50, p95, p99, maximum, in µs, nearest rank) and one JSON object on stdout (`--json PATH` writes it too). **Exit codes:** 0 within the budget, 1 past it (each case named), 2 if the run itself went wrong (a fixture short, an outcome other than the case's, a turn that matches no call).

**Not covered (open under 8a):**
- **The control timer's work** (`control_timer`, `Desk::tick`, expiry). It runs in its own update, outside the pump's stopwatch.
- **The landing path.** With no daemon nothing attaches, so `ctl_landed` stays empty.
- **The rest of a parked call's life:** a pump look whose verdicts are unchanged (it judges every parked call, dry, then runs nothing and returns false, so the stopwatch doesn't count it), the sweep's later turns, one verdict changing among unchanged ones, a new call arriving while eight are parked (its `overloaded`), and a call woken by its time (the lease's end, or its wait's) rather than by the user.
- **The replay table at its cap.** #247's component test and the real pump's STOP cover its correctness, not its turn cost.
- **Painting.** The window never paints. Frames are drawn between calls, outside the timed span.

Five warm-ups and 50 samples a case make a warm smoke distribution, not a tail study: at 50 samples the nearest-rank p99 is the maximum, and each case reports its real `n`.

## In CI

CI's `control-budget` job builds the harness in release. It then runs it with the defaults and fails if any case's p50 is over 1000 µs. p95, p99 and the maximum go in the job summary as telemetry.

The job itself records its machine and build (`scripts/bench-provenance.sh`): the checkout (a PR's merge commit) and the PR head, the toolchain, the release profile and build command, the CPU model and count, the governor if exposed, memory, and the load before and after. These go into the summary and the `control-budget` artifact with the JSON and both logs, whether the run passed or failed. Before the run it writes a sentinel where the user's audit would be, and fails if the harness changed it or rotated it.

Then it checks the gate itself: `--slow-turn-us 1500` spins every timed turn to 1.5 ms, and the run must exit 1, with every case over its median. Last, clippy on the release binary with the feature.

Two more checks build the feature in debug, which no test lane does:
- the `control-budget-tests` job runs `control_budget::tests` with the feature, and fails unless each of its seven tests, by name, ran once and passed, and no others ran;
- the lint job runs clippy on all targets with the feature.

## The manual acceptance (before the flip)

On an idle machine (nothing else running, on mains power, the governor noted):

```sh
scripts/control-budget-manual.sh [OUT_DIR]
```

The script builds the harness and runs it once, with fixed settings: 20 warm-ups and 200 samples a case. It gates every case's median at 1 ms and its maximum at 4 ms (`--max-us 4000`).

It writes three files to `OUT_DIR`:
- `machine.txt`: host, kernel, CPU, governor, memory, the load before and after, rustc, the commit and whether the tree was dirty, the exact build and run lines, the user's real audit files' hashes before and whether they changed (exit 3 if they did), and the exit;
- `budget.json`: every case's n, p50, p95, p99 and maximum, and where the run kept its isolated audit;
- `table.txt`.

Rules for the run:
- It refuses to run on CI.
- It warns, and records, when the 1-minute load is over 1 at the start.
- No sample is dropped, and a failed run is not repeated until one passes. A run spoiled by the machine (load, thermal limits) is reported as inconclusive, with its files.

Put the run's files in the evidence repo (`pr-<n>/control-budget/`, see `EVIDENCE.md`) and link them from the flip's PR.

**What a pass proves:** on that machine and build, in that run, no sampled turn of any case took more than 4 ms, and each case's median was at most 1 ms. The maximum is a sample maximum, not a bound; another machine, load or fixture can exceed it.
