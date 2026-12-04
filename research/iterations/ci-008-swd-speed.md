# Iteration 008 — Flash At A 4 MHz SWD Clock

- **Date (UTC):** 2026-12-05T05:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `b872893` | boards: both (bench harness)

## What We Tried

Each bench job flashes both sticks, 51 s in total, and `probe-rs download`
itself takes 23.6 s per stick at its default 1 MHz SWD clock. On the idle
bench, with `--verify` kept, the download took 13.0 s at 4000 kHz and 11.5 s at
6000 kHz and above, so the knee is 4000. `test/bench.py` now passes
`--speed 4000` to the download (only the download: reset, read and the debug
sessions are unchanged).

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_flash_s` | 51.5 | 31.5 | -38.83% | ±0.5 | 6 | 0 | 0 |
| `ci_pr_s` | 579 | 546 | -5.70% | ±16.5 | 3 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Six flash steps (two jobs in each of three runs): 31 to 32 s, against 51 to 52 s
before, with no overlap, so the step needs no more samples. Wall time is three
runs (532, 546 and 565 s) against three of the previous commit (562, 579 and
586 s). The verify read-back stayed on, and all three runs passed the whole
bench suite. About a dozen flashes at 4000 kHz or more, by hand and in CI,
verified clean.

## Takeaways & Next Idea

- Above 4000 kHz the time is flat (probe-rs overhead, not the clock), so there
  is nothing more in the clock.
- A mistake in the measurement: I sampled reruns of the wrong run first (a stale
  saved id), which cost two full bench runs and showed no gain; the correct
  runs are the ones above.
- Next: per-test setup (one-board tests take 3 to 4 s each) and the two-board
  suite (71 s, mostly air time).
