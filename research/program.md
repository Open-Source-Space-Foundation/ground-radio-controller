# Ground Radio Controller Autoresearch Program

This document defines the autonomous optimization loop for the Ground Radio
Controller (GRC): a USB stick that lets any host send and receive data over a
LoRa link. The goal is radio control software that is **fast** (high link
throughput, low command latency), **efficient** (little CPU, RAM and bus time
per byte moved) and **fault tolerant** (a bad frame, a stalled host, a
suspended USB bus or a lost packet never wedges, reboots or silently corrupts
the stick).

An agent (or engineer) picks **one** track at a time, measures on the real
bench, tests one isolated hypothesis per iteration, keeps only wins that beat
the noise and pass every guardrail, and leaves a short, reproducible paper trail
in `results.csv`, `iterations/`, and `future_ideas.md`, plus an offline
progress view in `dashboard.html` (all under `research/`).

---

## 1. Ground Rules

Read [`AGENTS.md`](../AGENTS.md) and [`test/README.md`](../test/README.md)
first, then:

1. **One track, one change per iteration.** Never stack ideas into one
   measurement. We need to know what helped, what was noise, what regressed.
2. **Real hardware only.** Every number comes from the sticks on the bench
   (`bench.toml`). Nothing is simulated, and a build that merely compiles is
   not a result.
3. **Never weaken the RF safety setup.** Keep at least 40 dB of attenuation
   (first attenuator rated 2 W) between the sticks. Never run the link with a
   bare cable, and never raise transmit power to buy range or speed.
4. **A reboot is a failure.** Every test already fails if a stick re-enumerates
   on USB mid-test. A candidate that reboots a stick, asserts, or needs
   `make recover` to come back is reverted, whatever it did to the metric.
5. **Correctness before speed.** Never trade frame integrity, ordering, the
   frame-size limits, or the bootloader key check for throughput. A lost or
   corrupted frame in a run that previously had none is a regression, not
   noise.
6. **Minimal diff.** Smaller than the idea's upstream footprint wins ties. Avoid
   editing submodules unless the fix unambiguously belongs upstream.
7. **Tests stay small and honest.** One thing per test, as concise as
   possible, never skipped. Mark deliberate reboots with
   `@pytest.mark.reboots` and chip-specific tests with
   `@pytest.mark.family("rp2350")` or `("stm32")`.
8. **Log EVERY iteration, kept and reverted.** Negative results stop the next
   run repeating a dead end.
9. **Commits belong to the user.** The pre-commit hook needs the flake's tools
   and agents cannot reliably commit here. Stage the code, tests and log files,
   then hand the user the commit message (conventional commits, no
   attribution). Never put bench host details, serials or addresses in a
   commit or write-up.

---

## 2. Testbed & Tooling

### Bench

<!-- markdownlint-disable MD013 MD060 -->

| Role | Hardware | Purpose |
|---|---|---|
| Stick one (near) | v3 (STM32U575) with a debug probe | Runs the control-port host tool; reset before every test; flashable from any state |
| Stick two (far) | v2 (RP2350) | Data port only; flashed over USB; not reset between tests unless it has a probe |
| RF path | Two sticks cabled through ≥40 dB attenuators | Keeps the link clean and the bench off the air |
| Runner | Raspberry Pi with the CI runner and USB hub | One transaction translator shared by sticks and probes, which is a known flake source |

<!-- markdownlint-enable MD013 MD060 -->

`NEAR=<build>` makes either stick "stick one", so a change can be measured with
each board on the near side.

### Essential commands

```bash
# Build, flash and test (one-board / two-board):
make bft1                 # all one-board tests
make bft1-main            # one-board main suite only
make bft2                 # all two-board tests
make bft2-main            # two-board main suite
make bft2-long            # long suite (64-frame streams, ping-pong)
make test1 test2 test2-linux   # same tests, already-flashed sticks

# Narrow a run:
PT_ARGS='-k back_to_back' make test2
NEAR=proves_radio_stick_v2 make test2

# Bench care:
make recover              # bring back sticks/probes that are off USB
make attach1 attach2      # stream a stick's RTT log over its probe
make gdb1 gdb2            # debug over the probe

# Lint/format before handing over:
make fmt
```

If the build fails inexplicably after a lot of tree churn, run
`nix run .#generate` to force a clean generate. Use the
`confirm-crash-and-gather-logs` skill when a flash times out.

### Measuring beyond pass/fail

The suite asserts correctness; the loop needs **numbers**. Throughput and
latency are measured by small bench tests that print one machine-readable line
per metric (for example `METRIC link_one_to_two_Bps 538.1`), which the loop
collects over **N ≥ 10 runs** per candidate and per baseline. If a track's
metric has no such test yet, writing it is iteration `000`'s first job (one
test, one metric, no assertions beyond "link delivered everything"). Keep it
small and keep it in `test/`.

Existing anchors to build from:

- `test_command_round_trip_is_fast` — median NO_OP round trip (about 0.12 s at
  a 100 Hz telemetry flush, 1.02 s at 1 Hz).
- `test_ping_pong_one_two` — 32 max-size exchanges, wall-clock bounded.
- `test_link_*_64_max_tc_frames` — sustained one-way stream of max-size
  frames, paced to the LoRa time-on-air.
- `test_link_delivers_gds_command_burst`,
  `test_link_delivers_burst_that_fills_uplink_buffers`,
  `test_link_one_to_two_back_to_back_packets` — queueing behaviour.

[`metrics.md`](metrics.md) lists every metric, how to measure it and its
baseline on `main` (`bench/baseline-main.json`), with the v3 or the v2 as stick
one (`NEAR=<build>`). The `*_measure.py` scripts under `test/` print the
`METRIC` lines; `research/summary.py` gives their median and IQR.
Throughput figures are only comparable at the same spreading factor: the
firmware default is SF8 (about 349 B/s), and the figures below were taken at
SF7. The dashboard keeps one track for each.

Prior measured results to treat as the starting baseline (re-measure at
`000`): about **538 B/s** v2→v3 and **541 B/s** v3→v2 at a 562.5 kHz radio SPI
clock, no lost frames in 29 runs; 750 kHz and above lost frames.

---

## 3. Focus Tracks (pick one)

<!-- markdownlint-disable MD013 MD060 -->

| Priority | Track slug | Primary metric(s) | Direction | Where to look |
|---|---|---|---|---|
| **1** | `link-throughput` (SF7), `link-throughput-sf8` | Sustained one-way B/s each direction, max-size frames (`link_*_Bps`); per-frame latency (`frame_latency_median_s`); burst delivery ratio (`delivery_ratio_burst*`) | higher / lower / higher | Radio SPI clock and transaction count per frame, DIO/BUSY wait strategy, RX→TX turnaround, packet-gap pacing, USB data-port read/write batching, per-frame copies, frame-buffer pool depth. LoRa modulation parameters are a link-budget decision: ask before changing them. Each spreading factor is its own track: rates are not comparable across them. |
| **2** | `command-latency` | Median and p95 command round trip (`cmd_rtt_*_s`); boot to ready (`boot_ready_s`); telemetry loss (`tlm_lost_updates`) | lower | Telemetry flush cadence, control-port TX chunking, queue hand-off between components, thread priorities and polling periods, USB CDC write flushing. |
| **3** | `cpu-and-ram` | CPU idle fraction streaming (`cpu_idle_*_streaming`, STM32 only); stack headroom (`stack_used_max_*_bytes`); peak buffer use (`uplink_queue_depth_peak`, `comms_buffers_peak`); rate-group time (`rg100_max_time_us`); flash and static RAM (`arm-none-eabi-size` on the CI ELF) | higher / lower / lower / lower / lower | Busy-waits that should be interrupts or events, polling periods, buffer sizes versus the max frame, stack sizes, logging cost on the hot path. Frees time for tracks 1–2 and lowers power. |
| **4** | `fault-recovery` | Time to a fresh frame after each fault (`resume_unread_port_s`, `resume_buffer_exhaustion_s`, `resume_unframed_bytes_s`, `resume_usb_fresh_frame_s`); frames lost at a retune (`frames_lost_at_freq_change`) | lower | Unread data port, USB suspend/resume, buffer exhaustion, unframed garbage, mid-stream frequency changes, failed radio sends, radio chip errors/timeouts, watchdog and reset paths. Every baseline sits within 45 ms of `frame_latency_median_s`, so these are guardrails until a fault shows a slow path. Each fix gets a test that fails before and passes after. |
| **5** | `soak-stability` | Zero reboots, zero lost frames over hours (`soak_reboots`) | lower | The long suite on repeat, mixed traffic and commands, repeated suspend/resume, repeated frequency changes. Look for leaks, counter overflow, and slow drifts. |
| **6** | `ci-speed` | Wall time of a passing `ci` run, on pull requests (`ci_pr_s`) and on main (`ci_main_s`) | lower | Job graph and `needs`, caching, per-step time (`gh run view <id> --json jobs`), the bench jobs one after the other on one runner. Measure with `research/ci_times.py`; each run takes minutes, so rerun a candidate's PR run to gather samples. |

<!-- markdownlint-enable MD013 MD060 -->

Tracks 1–3 are speed and efficiency and trade against each other (a faster SPI
clock raises throughput and can lose frames). Track 4–5 findings are
guardrails for 1–3 and may be pulled forward when an iteration exposes a
fault.

---

## 4. The Loop

Run these strictly in order for each iteration `NNN` (`001`, `002`, ...).

### Step 0 — Track setup (once per track)

1. Start from up-to-date `main` and branch: `git checkout -b perf/<track>`.
2. Confirm the bench is whole: `make recover`, then `make bft1-main` and
   `make bft2-main` pass untouched. A dirty bench invalidates every later
   number.
3. Capture the track baseline: the primary metric over **≥10 runs** on
   unmodified `main`, with the median and IQR. Save it as `BEST` (a small JSON
   or CSV under `research/bench/`). Re-capture whenever `main` moves or the
   bench changes (cabling, attenuators, hub, firmware of a probe).

### Step 1 — Observe first (never guess)

Find the single largest concrete time or resource sink before editing:

- RTT logs (`make attach1` / `attach2`) with timestamps around the hot path.
- Time-on-air versus achieved rate: the gap between them is the overhead to
  attack. (A 252-byte frame at SF8 / 125 kHz / CR 4/5 is about 902 ms on air.)
- SPI, UART and USB transaction counts per frame, and idle gaps between a
  packet-done event and the next transmit start.
- CPU idle time and the queue depths while streaming.
- A logic analyser or scope on SPI/BUSY/DIO when the host-side view is not
  enough.

Record the **bottleneck observed** in concrete units (µs, bytes, transactions,
%).

### Step 2 — Form one isolated hypothesis

Check `future_ideas.md` for `proposed` ideas matching the track and the
bottleneck just observed. Do not pull an idea blindly if observation shows the
bottleneck has moved, and never re-run one marked `reverted` unless its blocking
constraint changed. Write down:

- **Bottleneck observed:** the number from Step 1.
- **Hypothesis:** the single change, and why it should beat the noise band
  without breaking a guardrail.
- **Boards affected:** v3, v2, or both.

### Step 3 — Implement and validate locally

1. Make the minimal change for this one hypothesis.
2. Add or update a test for any changed invariant, especially for fault
   handling (see ground rule 7).
3. `make fmt`, then build both boards' images with `make images` so a v2-only
   or v3-only build break shows up before flashing.

### Step 4 — Flash and measure

1. Run `make bft1-main` and `make bft2-main`. Both must pass **before** any
   performance number counts.
2. Run the track's metric test **≥10 times** for the candidate. Alternate
   candidate and baseline runs when the bench allows (to cancel drift in
   temperature, USB state and RF), otherwise run baseline immediately before
   and after the candidate.
3. Compute the candidate median and IQR, and the delta against `BEST`.
4. Measure **both link directions** and, when it matters, **both boards as
   NEAR**. A win on one direction that costs the other is a trade-off to
   report, not a keep.

### Step 5 — Confirm apparent wins

Run `python research/stats.py <metric> <baseline runs> <candidate runs>` on the
two sets of ≥10 runs. If it says `KEEP-eligible` (the 95 % bootstrap interval of
the median difference is above zero **and** the median gain exceeds the effect
floor `max(1.0 %, 5 × between-session spread)`), repeat the full ≥10-run
measurement once more on a fresh flash, preferably after a `make recover`.
Require the improvement to hold. This removes single-session jitter. Interleave
candidate and baseline runs when the bench allows: drift is the real noise
source, not run-to-run scatter.

### Step 6 — Decide: KEEP or REVERT

<!-- markdownlint-disable MD013 MD060 -->

| Criterion | Required for KEEP |
|---|---|
| Correctness | Every test in `bft1` and `bft2` passes; no stick reboot; **zero lost or corrupted frames** in all measurement runs |
| Primary metric | `research/stats.py` says `KEEP-eligible` (interval above zero and gain above `max(1.0 %, 5 × between-session spread)`), confirmed on a second pass |
| Cross-metric | Other throughput directions and command latency not worse than their noise band; free RAM and flash not worse by more than 5 % without a stated reason |
| Fault tolerance | `make bft2-long` and `make test2-linux` pass on both NEAR choices when the change touches the radio, USB or buffering paths |
| Stability | No new warnings in the RTT log; no `make recover` needed during the iteration |
| Diff | Smaller is better; a large diff for a marginal win is reverted |

<!-- markdownlint-enable MD013 MD060 -->

**KEEP:** stage code, tests, docs and log files (including the regenerated
`dashboard.html`) together; update `BEST`; log it (Step 7); give the user the
commit message.

**REVERT:** discard the code change, reflash the baseline image before the next
iteration (never measure against a reverted image), and still log it and
regenerate the dashboard, with a verdict of `reverted_noise`,
`reverted_regressed`, or `reverted_guardrail`.

A reverted run that exposed a **fault** (a reboot, a stuck link, a corrupt
frame) is the most valuable output: add it to `future_ideas.md` under
`fault-recovery` with the reproduction, and consider a regression test.

### Step 7 — Record

#### `future_ideas.md`

- If the iteration tested an entry, set its status to `kept (iter NNN)` or
  `reverted (iter NNN)`.
- If observation found a promising bottleneck or fault for another iteration or
  track, append it as `proposed` with the measured evidence.

#### `results.csv`

One row per tracked metric per iteration:

```text
iter,date_utc,track,metric,unit,direction,baseline_val,candidate_val,delta_pct,iqr,runs,lost_frames,reboots,verdict,commit,writeup,summary
```

- `iter`: zero-padded three digits (`000`, `001`, ...).
- `direction`: `lower` (latency, size) or `higher` (B/s, idle %).
- `delta_pct`: `((candidate - baseline) / baseline) * 100`, two decimals.
- `runs`: number of measurement runs behind the median.
- `lost_frames` and `reboots`: totals across those runs; both must be `0` to
  keep.
- `verdict`: `baseline`, `kept`, `reverted_noise`, `reverted_regressed`,
  `reverted_guardrail`, or `checkpoint`.
- `commit`: 12-character SHA of the evaluated tree (`<sha>-dirty` if reverted
  before committing).
- `summary`: one line, no unescaped commas.

#### `iterations/NNN-<slug>.md` (15–30 lines)

```markdown
# Iteration NNN — <Short Title>

- **Date (UTC):** YYYY-MM-DDTHH:MM:SSZ
- **Track:** `<track>`
- **Verdict:** **KEPT** | **REVERTED (noise / regressed / guardrail)**
- **Commit:** `<12-hex>` | boards: v3 / v2 / both

## What We Tried
2–4 sentences: the observation that motivated the change and the exact
isolated edit.

## Results
| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `<metric>` | ... | ... | ...% | ±... | 10 | 0 | 0 |

## Takeaways & Next Idea
1–3 bullets: why it worked (or did not), side effects on other directions or
resources, and the next concrete hypothesis.
```

#### `dashboard.html`

A single self-contained page (inline CSS and JS, no network, no external
libraries) generated from `results.csv` by `research/dashboard.py`. Iteration
`000` writes the script; after that, regenerate the page at the end of every
iteration and commit it with the other log files. Never edit it by hand.

It shows, per track:

- each primary metric over iterations, with the baseline, the best kept value
  and the IQR band, kept and reverted points drawn differently;
- the current delta against the track's first baseline;
- lost frames and reboots per iteration, so a fault is visible at a glance;
- a table of iterations linking to their `iterations/NNN-<slug>.md` write-ups.

It must render from `file://` and stay readable at phone width and in dark
mode.

### Step 8 — Checkpoints and landing

- Every **3–5 kept iterations**, and before a PR, run the whole suite on both
  NEAR choices (`make bft1`, `make bft2`, `make bft2-long`, `make test2-linux`)
  plus a fresh ≥10-run measurement of every metric, and log a `checkpoint`
  row.
- Open a PR (CI's `hil` job repeats the suites per board against the latest
  `main` image of the peer). The body carries the before/after table, iteration
  numbers, and which boards, directions and NEAR choices were exercised.

---

## 5. Known Limits & Traps

- **Frame loss is the ceiling, not the clock.** The SPI clock sweep found loss
  at 750 kHz and above on this hardware; the safe point is the highest rate
  with zero loss across many runs, not the highest that sometimes works. Prefer
  margin.
- **Air time dominates.** Throughput near time-on-air cannot be beaten by
  firmware; remaining gains are gaps between packets and turnaround. Once
  measured throughput is within the noise band of the air-time bound, move to
  another track.
- **The bench itself flakes.** A shared USB hub transaction translator can make
  probes stop answering. Run `make recover` rather than debugging a "regression"
  caused by a dead probe, and discard runs taken while it was unwell.
- **Reboots can hide.** A reboot emits no warning event. Trust the
  re-enumeration check, not the absence of events.
- **Two ends, two chips.** The v2 and v3 differ in family, SPI controller and
  USB stack. A change measured on one pair direction is unproven on the other.
- **Pacing hides bugs.** The long tests sleep about a frame's air time between
  writes. Faults that need a back-to-back or bursty host need their own test.
