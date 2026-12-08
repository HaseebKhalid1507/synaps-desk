# Agent pages' timing gate: POLICY revision 6, set S

**Frozen by the commit that adds this file, before any sample under it.** It amends revisions 1 to 5 of the measurement policy (the workspace's `agent-pages/r3-step2/POLICY.md`, which records this commit). No number has been taken under revision 6.

## The decision

- **Haseeb chose set S, "strict", on 2026-12-07 at 23:03 EST** (card `c5tx70w`). The draft offered three sets, S, P and L, or none.
- **Shady's review** (`review-pr-desk159-shady.md`, "Rev 6 draft, round 2") found the draft ready to freeze once Haseeb picked: P0 0, P1 0, P2 0, P3 0.
  - He recommended P. He accepts S as a stricter optimisation target, not as today's result and not as the original 0.25 contract.
  - That review approves a scoped contract and its gate code. It is not a performance PASS, a merge approval, or certification of R3 or of the product's F13.
- **P and L were not chosen,** so they aren't in the gate code. A manifest naming them is refused.
- **The Usage switch stays reported, not gated** (§3). Binding it as a transition was the draft's alternative; it wasn't chosen.

## 0. What stays

- **The revision-5 campaign stays FAIL, permanently** (2026-12-07; candidate `a46f949`, sha256 `492c62e8…`).
  - All eight I6 rows and all three F6 first-show rows failed in every one of its five runs.
  - It is the calibration evidence for this revision. No sample of it is ever re-judged or relabelled PASS.
  - S was chosen after seeing it. A revision-6 PASS would confirm a contract chosen knowing that result; it isn't an independent test of the design.
- **Every rule of revisions 1 to 5 except the pass rules below is unchanged:**
  - the runner, the watchers, the quiet-host start rule and the excused and blocking classes;
  - cpu6 pinning, five runs in A, B, A, B, A order with 12 cold processes each, and at most 10 attempts per binary;
  - nearest rank (`round((n-1)q)`), with no trimming;
  - "missing evidence never passes", and the summary's honest-failure model (`THREAT-MODEL.md`).
- **I5 is unchanged:** the port's own work at p99 ≤ 0.05 ms, and the AppView difference (page minus Usage) ≤ 0.05 ms at both p50 and p99.
  - I5 bounds only a timer boundary, the port's wrapper. It doesn't bound all the work the page owns.

## 1. The frame budget at 144 Hz: an allocation, not a proof

Every limit in §2 is computed from this table. The arithmetic is exact, but most of its inputs are choices:
- R, W, k, the 1.25 tail and T are **policy allocations.**
- S is **calibrated** on revision 5's campaign.
- The set was chosen **after** revision 5's result was known.

The limits aren't the observed value plus a margin, but they aren't independent of that result either. What keeps this honest is the permanent revision-5 FAIL, the owner's choice, the freeze before any sample and no retuning afterwards (§5). The equation doesn't.

| Symbol | Value | What it is | Status |
|---|---|---|---|
| **F** | 6.94 ms | One frame at 144 Hz | The spec (§8) |
| **R** | 1.94 ms (28% of F) | **The reserve:** what avante's test platform doesn't time. That covers the real renderer's encode, submit and present, input dispatch, executor work between draws, and OS jitter | **An allocation, not a measurement.** No avante campaign can show that R is enough. The renderer run that product F13 needs decides that |
| **W** | F − R = 5.00 ms | **The window's CPU draw budget** for a steady frame (`Window::draw` on the test platform) | An allocation: what is left once R is kept |
| **S** | 3.3 ms | **The session's share of W:** a streaming session and the whole window around it, beside an empty page | **Calibrated on revision 5's campaign.** Its `stream (empty)` window p99 was 3.129–3.258 ms over five runs; S rounds the worst up to 0.1. It is an empirical input, not an independent requirement, and not main's work alone (it includes the empty page and the whole window). Frozen so it can't be retuned campaign by campaign, but freezing doesn't make it an upper bound on a future session's cost |
| **k** | 4 | **How many ways the page budget is divided,** beside one streaming session | **An allocation.** A capacity aspiration, not an enforced page-count limit and not a measured composite (§2.1) |
| **P** | (W − S) / k | **A resting page's reuse budget at p99** | A budget worksheet, not a bound on any composite (§2.1) |
| **tail** | 1.25 | **A row with both a p99 and a max** (I6, updates, F13-CPU steady): its max is at most 1.25 × its p99 | **A tail-tolerance choice,** not a consequence of 144 Hz or a measured noise bound. First shows and transitions have a max only; I5 and revision 5 are unchanged. A steady max of 6.25 ms leaves 0.69 ms of F, not R's 1.94, so **the reserve isn't kept on every frame the tail allows** |
| **T** | W = 5.00 ms | **A transition's window draw:** a first show, or a page shown again (`page:switch`) | **An allocation:** a per-draw CPU ceiling (§2.2) |
| rounding | down to 0.01 ms | Never in the page's favour | **The order:** the p99 is rounded down first. Its max is 1.25 × that **published** p99, rounded down again. Updates are built the other way: F6 fixes the max at 4.0 and the p99 is 4.0 / 1.25 = 3.2 exactly, so the same relation holds |

At 144 draws a second, a resting page's p99 budget costs 0.42 × 144 ≈ 60 ms of CPU a second (6.1% of each frame).

## 2. Set S

| Row | Limit (ms) | Derivation |
|---|---|---|
| **I6 reuse, each population, p99 / max** | **0.42 / 0.52** | (5.00 − 3.3) / 4 = 0.425, so 0.42; 1.25 × 0.42 = 0.525, so 0.52 |
| **F6 first show (new, same, cold), the page's max** | **4.0** | F6, unchanged |
| **F13-CPU, transition window max** | **5.00** | T = W: a transition's draw gets a steady frame's budget, nothing more |
| F6 fresh update (value, scroll, resize), p99 / max | 3.2 / 4.0 | F6's and F2's "at most 4 ms" kept as the max; 4.0 / 1.25 |
| F13-CPU, steady window, p99 / max | 5.00 / 6.25 | W; 1.25 × W |
| I5 | unchanged | |

**What S is, and what it doesn't promise:**
- **It's the stricter target, but not the original contract.** The I6 p99 goes from 0.25 to 0.42, 68% more. The original 0.25 plus the empty port's p99 of about 0.08 would be about 0.33, not 0.42 (Shady's figures).
- It keeps the first show at 4.0, and holds a transition's draw to W.
- **It fails today's scene** (§2.3), so meeting it needs optimisation and a new candidate binary first.
- **It doesn't promise** that four pages and a session fit, or that a switch never drops a frame.
- k = 4 stands for four dense pages at rest and one streaming session in one window (five panes). That topology is **not certified**, and it isn't a §8.5 composite: §8.5's **Four** is four pages on screen with no session, and its **All** is the six cases together (Dense, Four, Narrow, Flapping, Neighbour and Own dock).

### 2.1 The composite is an allocation, not a measurement

(W − S) / k divides a budget. **It doesn't show that four pages and a session fit W.** There are three reasons:
- **Quantiles don't add.** Take a session that draws at a constant 3.3 ms, and pages that each meet their p99 but put their 1% tails on different draws. The sum can be over W on several percent of window draws, before any other work is added. No independence assumption rescues that. A percentile guarantee from per-part budgets would need an explicit split of the tail probability among the parts, and the work outside the parts counted.
- **The scopes don't add.** S is a whole window with an empty page in it, while I6 is the port's prepaint-and-paint timer.
  - Window work outside that timer isn't counted. Shady's review found 0.22–0.23 ms of dense-minus-empty `rest` in the beat population, outside the port's phases.
  - Neither are more pane shells, layout, docks, health or a different geometry.
- **Pane size isn't shown to be monotonic.** Width, reflow, clipping, virtualization and pane overhead needn't scale with pixel area, so a session in a smaller pane isn't shown to cost less than in the half pane it was measured in.

**What would measure it** (not in this revision): a fixture of the intended topology on the same build, with four dense pages and a streaming session in one window, their docks, health and real geometry, and a gate on the **whole window's draw** at p99 and max against W. Then the real renderer, for product F13. Until then every composite, k's included, stays uncertified.

### 2.2 A transition limit is a per-draw ceiling

**T, and the first show's max, are per-draw CPU ceilings, with no per-open latency or missed-vsync guarantee.**
- **The gate reads each draw on its own.** It compares the largest single window draw in the step's population to T.
- **A trial may draw more than once in the step.** The harness requires exactly one fresh page draw on a first open, not exactly one draw. Revision 5's first_new trial 0 drew twice in `first:open`, at 6.38 and 2.15 ms, and the report counts 40 open draws for 20 trials. Each draw gets the full allowance.
- **Nothing counts per open.** The gate doesn't count an open's draws over W, add up its draws, timestamp it through to presentation, or see a present at all. A CPU test platform without presents can't certify a vsync count.
- **What an event guarantee would need** (not in this revision): an event ledger per open, counting every draw and continuation; a per-open rule on it; and end-to-end deadlines and presents checked on the real renderer.

### 2.3 Calibration against revision 5's data

This is not a verdict: those runs stay FAIL under revision 5. Ranges are over the five runs, in ms.

| Row | Revision-5 data | S |
|---|---|---|
| I6 p99 (four populations) | 0.459–0.526 | **every row over** |
| I6 max | 0.474–0.604 | **over in 12 of 20 cells**, every row in at least one run |
| F6 first show max (new / same / cold) | 4.62–4.98 / 4.22–4.55 / 5.05–5.33 | **all over** |
| Transition window max (page:switch / first_new / first_same / first_cold) | 5.66–6.10 / 5.96–6.38 / 5.55–5.90 / 6.39–6.75 | **all over** |
| Steady window p99 / max (worst: stream) | 3.95–4.11 / 4.05–4.42 | within |
| Updates p99 / max (worst: resize p99 2.22; value max 2.35) | | within |

So **no campaign is taken on revision 5's binaries under S:** it would only restate the FAIL. The next campaign needs a new candidate.

**Revision 5's rule** (I6 at 0.25 for p99 and max, first show at 4.0) is still what a manifest without `gates` is judged by.

## 3. The gates

Every row is judged in every run that isn't excused, from every copy of its rows. A failure in any of them fails the campaign, as in revisions 4.1 to 4.4. Populations are never pooled across drives; the cold processes' first shows are pooled, as before.

- **I5:** unchanged.
- **I6, the port's reused frames:** p99 and max in each of stream (layered), app (layered), beat (layered) and i5 (page).
- **F6, updates, the port's fresh frames:** p99 and max in each of value, scroll and resize (layered).
- **F6, first show, the port's fresh frame at `first:open`:** max only, in first_new, first_same and first_cold (12 processes, pooled). With 20 trials (or 12 cold ones), nearest-rank p99 is the max, so the max is the only distinct gate.
- **F13-CPU is binding.** It is the whole window's `Window::draw` on avante's test platform, CPU side only.
  - **It is a necessary condition, not a sufficient one.** It isn't the product's F13 (§4).
  - **Its scope is the frames the page draws in, in the topology that ships (layered).** The rule is structural and stated before any run; it isn't a named exception.
  - **Steady (p99 ≤ 5.00, max ≤ 6.25):** stream, app, beat, value, scroll and resize (layered); i5 (page); trip (layered) `page:next` and `page:clock`; and `first:next` and `first:clock` of first_new, first_same and first_cold (pooled).
    - A step whose declared minimum is 0 may have no draws. Then there is nothing to judge, and that isn't a pass by absence. Completeness is checked exactly as before (for example, `page:clock` drew nothing in every revision-5 trial).
  - **Transition (max ≤ 5.00):** trip (layered) `page:switch`, and `first:open` of first_new, first_same and first_cold (pooled). Each draw is held to T on its own (§2.2).
  - **Not gated, but reported as in revision 5:** the unlayered and empty controls (not the topology that ships); i5 (usage); trip (layered) `usage:switch` and `usage:next`, and every trip (unlayered) step.
- **The known Usage-switch miss.** Revision 5's candidate's trip (layered) `usage:switch` is 9.87–10.48 ms at p99, max 11.28, over F.
  - It draws no page (port `none`), so the scope rule leaves it outside F13-CPU.
  - **It stays in the report, and it stays an open failure of the product's F13.** A revision-6 PASS doesn't accept it, and the PASS line says so.
  - Main's baseline doesn't run the round trip, so nothing here says the miss predates the page. That needs a matched main measurement (a harness change and a build), which isn't in this revision.
- **No baseline comparator gates anything.** Main's baseline is reported exactly as in revision 5 and never enters the verdict: neither of its scopes is the port's timer, a moving reference gets easier as main gets slower, and its validator isn't held to the candidate's honest-failure standard.

## 4. What a PASS certifies, and what it doesn't

The PASS line names its scope:

> PASS (revision 6, set rev6-S): the gated rows (I5, I6, F6, and F13-CPU on the frames the page draws in) in every run, for the measured scene only, on this host's CPU test platform. Not the renderer or the present, not F8's cap, not the product's F13: the frames the page isn't drawn in (the Usage switch among them) are reported, not gated.

The measured scene is the stand-in dense page at the candidate's commit: 24 blocks, real text, 1440 × 900, layered, on avante's CPU test platform (cpu6).
- **F8 is a cap, not a scene.** Its "at most 12,000 primitives a page" isn't certified by a revision-6 PASS. The scene's ~8,920 comes from a historical census (step 2: gpui-pre 0.3.12), never re-counted on this build. Certifying a capacity needs a scene at that cap and a same-build census.
- **No composite is certified** (§2.1), and no per-open latency, late-frame count or vsync count (§2.2).
- **The renderer isn't measured:** GPU raster, atlas uploads, present and vsync. The test platform's `HeadlessAtlas` uploads no pixels, so its "atlas" work is CPU tile allocation and rasterization only.
- **The product's F13** (the whole window at p99 ≤ 6.94 in every §8.5 composite, on the real renderer) stays open, and so does R's adequacy. A revision-6 PASS isn't shorthand for "R3 meets product performance".

## 5. A campaign under revision 6

- **Its build is named first.** A later dated revision (6.1, as revision 5 named revision 4's build) names the candidate's commit and its release test binary's SHA-256, before its first run. That revision also holds the campaign's manifest.
- **The manifest** is revision 5's, with `"policy"` naming revision 6 and that build, and `"gates": "rev6-S"`.
- **The selectors.** The summary supports exactly two: `rev5` and `rev6-S`. A manifest without `gates` is judged by revision 5, as is one with `"gates": "rev5"` (kept on purpose, for revision 5's campaigns). A revision-6 campaign's manifest must select `rev6-S` explicitly. P, L, any other name, and a `gates` that isn't a string are refused (exit 2).
- **Every attempt is published.** Excused runs are re-taken with the same letter; a blocking run stops the job; at most 10 attempts per binary; the window rule is revision 5's.
- **A revision-6 FAIL stays a FAIL.** No number in this file changes after any revision-6 sample is seen, unless a new dated revision that Haseeb approves comes before its first run. No retuning.

## 6. Heat

- **Unchanged.** The machine's frequency, temperatures and throttle counters are recorded and reported, and no thermal threshold excuses a run.
- Revision 5's heat reading is a sensitivity check, not a cause. Nothing shows heat explains the I6 gap; normalizing to the median frequency doesn't rescue it; heat's part in the tails and in the smaller F6 misses isn't isolated.
- Any future causal claim needs a regime declared in advance: matched cooldowns, or an effective-frequency trace aligned to frames, with an interleaved comparison.

## 7. Spec rows that change (for Shady's spec review)

| Row | Changes to |
|---|---|
| **I6** "at most 0.25 ms a frame" | 0.42 p99 / 0.52 max, per population |
| **F9** "at most 0.25 ms for the dense page" | The same |
| **F6** | Unchanged in its numbers: first show 4.0 (max); resize, value and scroll 4.0 max with a 3.2 p99. "0.5 ms for one block again" is unchanged |
| **F13** | Unchanged as the product gate. Add: the avante CPU gate on the frames the page draws in (steady 5.00 / 6.25, transition 5.00) is necessary, not sufficient. The Usage-switch miss is recorded as open |
| **F8** | Unchanged (a cap, not certified by any campaign so far) |

## 8. The implementation

`scripts/pages-gate-summary.py` and its test, in the same commit as this file.
- **Selecting the set:** the manifest's optional `gates` must be the string `rev6-S` (or `rev5`). Anything else (another name, P's or L's among them, an array, an object, a number, a boolean, JSON null) is refused with `manifest: gates …` and exit 2, never a traceback. Without the key, revision 5's rows, limits and PASS line apply unchanged; on revision 5's saved campaign the script's output is byte-identical to its `report.md`.
- **The set** is literal numbers in `GATES`. A test re-derives them from §1 in exact fractions, in §1's rounding order, and another holds the 1.25 rule between the published numbers.
- **What it gates:** I6, F6 and the first show at S's limits; an update's p99 (3.2) beside its max (4.0); F13-CPU on the page's frames as in §3, which is 30 steady rows (p99 and max for each of 15 populations and steps) and 4 transition rows (max, per draw). A row whose steps' declared minimum is 0 may be empty, and says so; every other row with no draws makes the run incomplete, as before.
- **The report:** the PASS line is §4's; the F13 table marks the populations F13-CPU gates with "(gated)"; every population is still reported, the Usage switch included.
- **Tests:** the 18 of the `Rev6` class, cut to S: S's table and its derivation, the sets not chosen refused, every manifest field replaced by each of 16 JSON values (refused or taken, never another exception), nearest rank, each first-show kind at 4.0 both ways, each transition at 5.00 both ways, a continuation held as steady and not as a transition, the scope, empty rows, the other copy of a run's rows, and the report's scope line and markers. The 98 tests from before revision 6 are unchanged.
