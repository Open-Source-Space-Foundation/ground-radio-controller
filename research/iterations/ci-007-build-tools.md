# Iteration 007 — Build Jobs Get Only The Build Tools

- **Date (UTC):** 2026-12-05T03:00:00Z
- **Track:** `ci-speed`
- **Verdict:** **REVERTED (noise)**
- **Commit:** `8b9350e` | boards: both (CI only, no firmware change)

## What We Tried

The build jobs fetch about 1 GiB of Nix store paths for the dev shell's
linters, ansible and runner tools, none of which `setup`, `generate` or `build`
use. The flake split its tool list in two, and the apps took only the build
half. The dev shell kept the full list.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `ci_build_s` | 168 | 179 | +6.55% | ±15.0 | 5 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Five samples: 171, 206, 192, 164 and 179 s. The runs were cancelled once the
builds finished, so the bench saw none of them. The first sample's steps
moved both ways (setup 37 to 44 s, generate 40 to 27 s, build 32 to 20 s), which
adds up to no gain.

## Takeaways & Next Idea

- The closure was not the cost: the downloads run in parallel with the
  workspace restore, and the setup step is mostly `west update` and the venv.
- A build job's steps now total about 90 s; the Nix install, the cache
  restores and the archive step are the rest. The bench jobs (about 400 s of
  574 s) remain the target, and flash is the largest step in them.
