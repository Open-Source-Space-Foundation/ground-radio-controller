# Iteration 005 — Checkpoint

- **Date (UTC):** 2026-12-05T00:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **CHECKPOINT**
- **Commit:** `7d9bf87` | boards: both (CI only, no firmware change)

## What We Tried

Nothing new. Three kept changes are on the branch (001 workspace cache, 002
compiler cache, 004 dev shell evaluated once); 003 was reverted. This row
compares the branch with the original baseline and lists what remains.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Original baseline | Now | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_pr_s` | 926.5 | 574.0 | -38.04% | ±36.8 | 5 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Where a 574 s PR run goes now: builds 168 s (setup 37, generate 40, build 32),
then the two bench jobs about 200 s each (flash 51, one-board 28, two-board
72, suspend 10, the rest overhead). `ci_main_s` is unmeasured: it adds the
long suite (about 7 min over two jobs) and the release job, and only a merge
runs it. Slowest tests on one stick (junit): three air-time-bound
buffer tests take 45 s of the 93 s of test time.

## Takeaways & Next Idea

- Remaining bench cost is flash (about 100 s over two jobs) and per-test
  fixture cost (one-board tests take 3 to 4 s each, mostly stick reset and GDS
  start). Both are bench-harness changes with fault risk: needs a decision.
- A docs-only PR still builds and runs the bench. Skipping both on PRs that
  touch only docs and research would save the full run, but is a policy
  choice, and main must still build (the peer images come from main).
- Rust tests (issue 74) are not on the CI critical path.

Throwaway edit to test the docs-only skip.
Second throwaway line.
