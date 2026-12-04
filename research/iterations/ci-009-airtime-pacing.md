# Iteration 009 — Pace The Paced Tests At The SF7 Airtime

- **Date (UTC):** 2026-12-05T08:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `8fba566` | boards: both (tests only)

## What We Tried

`MAX_FRAME_AIRTIME_S` in `test/common.py` was 1.0, written when the link was
SF8. The link is SF7: a max-size frame is about 395 ms on air and a frame
cycle takes about 0.41 s (iteration 000 and the throughput work). Tests that
sleep in frame units therefore waited twice the needed time: the buffer
exhaustion test (17 frames), the unread data port test (10 frames) and the long
suite (128 frames, with a literal `1.0`). The constant is now 0.5 s, still above
the frame cycle, and the long suite uses it.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_two_board_s` | 64.0 | 43.7 | -31.72% | ±0.2 | 3 | 0 | 0 |
| `ci_long_s` | 209 | 102 | -51.20% | ±0.3 | 3 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Both are on the bench, three rounds of `make test2-main` and `make test2-long`
on the measurement checkout: 12 passed in 43.5 to 43.9 s, and 3 passed in
96 s (102 s with start-up). Before, from the junit reports and the last main run's
step time: 64 s and 209 s. The long suite runs only on pushes to main, so CI
cannot exercise it on a pull request; the bench run is the evidence, with older
images than main's. No frame was lost in any round.

## Takeaways & Next Idea

- Expect about 20 s a job on pull requests (two bench jobs, about 40 s a run)
  and about 107 s a job on main (about 3.5 min a run).
- The pace is 0.5 s against a 0.41 s frame cycle. A slower radio setting
  (SF8 and up) would need the constant raised again.
- Next: per-suite pytest start-up (7 to 12 s each, three a job).
