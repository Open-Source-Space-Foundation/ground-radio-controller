# Iteration 011 — Keep The Bytecode Cache Between Bench Jobs

- **Date (UTC):** 2026-12-05T12:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `3875030` | boards: both (CI only)

## What We Tried

Each bench job rebuilds the Python venv, because the checkout's clean step
removes it, so the first suite also compiled bytecode for every library. The
`Evaluate the dev shell` step now sets `PYTHONPYCACHEPREFIX` to a folder
outside the checkout on the runner. On the bench, a venv rebuilt from nothing
started a suite in 13.1 s against 22.5 s cold, and the cache (15 MB) stayed
valid across the rebuild: uv keeps the library files' modification times. The
idea came from another agent's analysis.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_one_board_s` | 26 | 21 | -19.23% | ±1.0 | 6 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Six jobs (three runs, two jobs each): 27, 20, 20, 22, 22 and 20 s for the
one-board step, which runs first. The 27 s is the first job after the cache
was created, the one that pays for it. The two-board step is unchanged.
Wall time (572, 561 and 613 s) is inside the noise, as the saving is about
5 s a job. All runs passed.

## Takeaways & Next Idea

- A cold cache costs the old amount once, such as after a runner rebuild.
- Next: how often `wait_for_ports` polls (0.2 s), which adds about 0.1 s to
  every wait on average.
