# Iteration 001 — Cache The West Workspace

- **Date (UTC):** 2026-12-04T15:30:00Z
- **Track:** `ci-speed`
- **Verdict:** **KEPT**
- **Commit:** `d64c292` | boards: both (CI only, no firmware change)

## What We Tried

`nix run .#setup` took 2 min 10 s in each of the four build jobs, cloning the
submodules and west modules. The `build` job now restores `.git/modules`,
`.west` and the workspace directories from `actions/cache`, keyed on the
submodule SHAs, `west.yml` and `patches/`. A restored workspace is unpatched
first, because `setup` cannot re-apply patches that stack on one file (the
first attempt failed that way).

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_build_s` | 291 | 226 | -22.34% | ±16.5 | 10 | 0 | 0 |
| `ci_pr_s` | 926.5 | 840.0 | -9.34% | ±31.0 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

The ten candidate samples are reruns of one PR run; all ten passed the whole
bench suite. Baseline `ci_build_s` is nine past PR runs (a tenth was a rerun
whose start time made it negative and is dropped). `stats.py` assumes higher is
better, so its REVERT label is inverted for these lower-is-better metrics. Read
its interval: build phase [-91, -55] s, wholly below zero; wall time [-251, +9]
s, straddling zero because the historical baseline has slow outliers (1806 s,
1202 s). Decision rests on the build phase, where the mechanism acts, plus
wall time moving the same way.

## Takeaways & Next Idea

- Restore costs 25 to 40 s for a 2 GiB cache; `setup` still takes 37 to 50 s,
  mostly fetching 1 GiB of Nix closure (lint tools the build never uses).
- `ci_main_s` is unmeasured: main runs only on merge. Expect the same build
  saving, and a one-off cache miss on the first run after the key changes.
- Next: a build-only dev shell without the lint tools, then start `hil`
  after its own board's build.
