# Iteration 014 — Flash At 4 MHz, With The Retry

- **Date (UTC):** 2026-12-05T20:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **REVERTED (guardrail)**
- **Commit:** `630e00b` | boards: both (bench harness)

## What We Tried

Iteration 008 flashed at a 4 MHz SWD clock and was reverted for a probe-open
failure. With `flash_recovering` in place (iteration 013), the clock went back
in: `--speed 4000` on the download only, verify kept. An idle-bench stress test
through the real `make flash2` path had passed 10 of 10 at each clock, with one
retry in the first 4 MHz round.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_flash_s` | 51.0 | 31.5 | -38.24% | ±0.5 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

All ten flash steps took 31 to 32 s and the retry never fired, so the flash
itself was reliable. Five runs: four wall times of 499 to 511 s (against about
560 s) and one failure. The faults came after the flash, mid-suite:

- attempt 1, v2 job: the two-board step failed after 185 s (the RCA'd case:
  a probe would not open, the USB controller reset left stick one
  unreachable, five tests failed).
- attempt 5: the v2 two-board step took 143 s (normally 71 s) and the v3
  one-board step 95 s (normally 20 s), the stalls of a fixture recovery.

That is 3 of 10 jobs with a mid-suite fault at 4 MHz, against 1 in the 30
jobs of iterations 010 to 013 at the default clock (one 92 s one-board stall),
roughly 30% against 3%. The cause is not shown: the sticks had also just been
through my stress test, and the same fault has been seen at the default clock.
But the program reverts a candidate that needs `make recover` or fails a job,
and the saving (about 40 s a run) does not cover a failed run.

## Takeaways & Next Idea

- The retry covers a flash that cannot open its probe, not a probe that
  fails later in a suite; the fault there is the open problem (see the GDS-lost
  entry in `future_ideas.md`).
- Retry 4 MHz only after the mid-suite recovery is solid, and compare fault
  counts over at least 20 jobs at each clock.
