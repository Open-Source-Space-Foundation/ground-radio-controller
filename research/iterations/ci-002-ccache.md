# Iteration 002 — Cache The Compiler Output

- **Date (UTC):** 2026-12-04T18:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `4c0b8b5` | boards: both (CI only, no firmware change)

## What We Tried

After iteration 001 the build step was still 1 min 40 s per board, a full
compile every run, though Zephyr already compiles through ccache. The `build`
job now points `CCACHE_DIR` at `.ccache` (capped at 300 MB) and restores it
with `actions/cache`, keyed per board and commit with the board's latest cache
as the fallback.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_build_s` | 226 | 172 | -23.89% | ±10.9 | 10 | 0 | 0 |
| `ci_pr_s` | 840 | 725 | -13.69% | ±15.9 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

`research/stats.py` now treats a metric ending in `_s` as lower-is-better. It
reports the gain with a 95% interval of +36 to +72 s (build) and +68 to +138 s
(wall time), both above zero. Against the original baseline (926.5 s) the PR
run is 21.7% faster. All ten samples passed the whole bench suite.

The samples are reruns of one commit, so every compile hit the cache. A real
change recompiles the files it touches, so expect a smaller gain on firmware
PRs, and none on a run whose key has no earlier cache. Each cache is 16 MiB.

## Takeaways & Next Idea

- The build phase is now 172 s, of which setup is 37 s and generate 40 s.
  The bench jobs (about 550 s, 76% of the wall time) are the remaining target.
- Next: the hil jobs. Flash is 60 s per job, and the peer image download
  14 s per job could move to a job that runs while the builds do.
