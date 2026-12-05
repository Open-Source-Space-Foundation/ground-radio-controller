# Iteration 010 — Shorter Boot NO_OP Wait

- **Date (UTC):** 2026-12-05T10:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `ec26943` | boards: both (tests only)

## What We Tried

After each stick reset the fixture sends NO_OP until one is answered. The first
is often lost, since it goes out before the GDS has reopened its port, and the
next went out only after `NO_OP_TIMEOUT_S` = 2.0 s. It is now 0.5 s, and
`NO_OP_ATTEMPTS` follows from the unchanged 10 s deadline. NO_OP is safe to
send twice, and a late reply to the first still counts. The idea came from
another agent's analysis, which measured 7 to 11 full 2 s waits a run.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_one_board_s` | 31 | 26 | -16.13% | ±1.0 | 6 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

The one-board step took 28 to 39 s (median 31) in ten earlier runs of the same
tests, and 24 to 27 s (median 26) in six jobs after (three runs, two bench jobs
each), so the ranges do not overlap. Wall time (590, 577 and 555 s) is inside
the noise, as the saving is about 5 s a job. The estimate of 13 s a run was
too high: the two-board suite is unchanged, and the saving is about 10 s a run
across both jobs. All runs passed.

## Takeaways & Next Idea

- No test lost any check: only the wait between retries changed.
- Next: keep the Python bytecode cache between jobs (measured on the bench:
  a rebuilt venv starts a suite in 13.1 s against 22.5 s cold).
