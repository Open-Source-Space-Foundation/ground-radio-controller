# Iteration 003 — Fetch The Peer Images Beside The Builds

- **Date (UTC):** 2026-12-04T21:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **REVERTED (noise)**
- **Commit:** `9650a6f` | boards: both (CI only, no firmware change)

## What We Tried

Each `hil` job spent 14 s downloading the peer's image from main on the single
bench runner. A new hosted `peer` job fetched both images while the builds ran
and uploaded them as artifacts; the `hil` jobs downloaded those instead.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_pr_s` | 725 | 697 | -3.86% | ±27.8 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

`stats.py` gives a 95% interval on the gain of -8 to +55 s: not significant.
The bench phase moved the expected way (median 549 s to 521 s, about the two
saved downloads), but the run-to-run spread of the bench jobs (±29 s) is as big
as the effect. All runs passed.

## Takeaways & Next Idea

- A 4% gain at this noise level needs more than 10 samples to confirm; not
  worth the extra job and artifact plumbing in the diff.
- The bench jobs still cost about 520 s of 700 s. Look inside them for a
  larger step: flash (60 s per job), recover (15 s, run three times a job).
