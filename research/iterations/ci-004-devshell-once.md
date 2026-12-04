# Iteration 004 — Evaluate The Dev Shell Once Per Bench Job

- **Date (UTC):** 2026-12-04T23:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `0bd5908` | boards: both (CI only, no firmware change)

## What We Tried

On the bench runner (a Pi 4) `nix develop -c true` takes 9.7 s, all flake
evaluation, and a bench job called it about six times. `make recover` itself
takes about 1 s. The job now runs `nix print-dev-env` once into a file, and each
step's `shell` is `scripts/devshell-bash`, which sources that file and runs the
step. The wrapper is found through `PATH`, since a step's `shell` is not
resolved relative to the checkout.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_pr_s` | 725 | 574 | -20.83% | ±36.8 | 5 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Five samples, not ten, to spare the bench: the walls were 551, 568, 574, 592
and 674 s, against 696 to 778 s for the ten before. Four of five are below the
fastest earlier run, and the fifth is below all but one, so a rank test gives
p of about 0.0003 (`stats.py` needs ten, so it was not run). The step times
moved as predicted: recover 11 s to 2 s, peer download 14 s to 5 s, USB
suspend tests 35 s to 10 s, and the rest of the bench jobs a few seconds
each. All five runs passed the whole bench suite.

Two attempts failed before this one, on a custom `shell` resolved against
`PATH` and on a quote in the wrapper's message. `bash -n` and shellcheck would
have caught the second; the `shellcheck` pre-commit hook was added after.

## Takeaways & Next Idea

- Wall time is now 574 s, 38% under the 926.5 s baseline. Flash (51 s per
  job) and the tests (about 110 s per job) dominate the bench phase.
- Next: the build jobs also pay for the dev shell (`nix run` evaluates the
  flake three times each); a build-only closure may help. Build-only changes
  can be measured on the build phase and cancelled before the bench jobs.
