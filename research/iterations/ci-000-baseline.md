# Iteration 000 — CI Speed Baseline

- **Date (UTC):** 2026-12-04T13:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **BASELINE**
- **Commit:** `0c0b302` | boards: both

## What We Tried

Nothing changed. `research/ci_times.py` reads the passing `ci` runs through `gh`
and prints each run's wall time (first job start to last job end). Per-job and
per-step times of the latest PR run and main run give the critical path.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_pr_s` | 926.5 | 926.5 | 0.00% | ±110.8 | 10 | 0 | 0 |
| `ci_main_s` | 1399.0 | 1399.0 | 0.00% | ±80.6 | 6 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Critical path of a PR run (about 14 min): the four builds in parallel
(4.8 min, of which `nix run .#setup` is 2 min 10 s and the build itself 1 to
1.7 min), then the two `hil` jobs one after the other on the single runner
(about 4.5 min each: flash 60 s, one-board 35 s, two-board 90 s, suspend
30 s, the rest overhead). Main adds the long suite (3.5 min per job) and the
35 s release job. `fmt` (1 min) is off the path. The runner is a 4-core Pi.

## Takeaways & Next Idea

- `hil` waits for all four builds, but each `hil` job needs only its own
  board's image. The v1 and v5e builds finish last and delay the bench by
  about 50 s.
- The workspace setup repeats 2 min 10 s in each of four jobs. A cache is the
  largest single target.
- Rewriting the tests in Rust (issue 74): not pursued. The suite's time is air
  time and flashing, not the Python host. See `future_ideas.md`.
