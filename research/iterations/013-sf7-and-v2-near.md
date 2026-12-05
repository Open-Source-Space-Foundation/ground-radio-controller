# Iteration 013 — SF7 on Main and the v2 as Stick One

- **Date (UTC):** 2026-12-05T21:30:00Z
- **Track:** `link-throughput`, `link-throughput-sf8`, and the others (see `results.csv`)
- **Verdict:** **BASELINE**
- **Commit:** `b7dba1e700ae` | boards: both

## What We Tried

Built `main` locally with only the local `SF_7` default edit and measured it at
SF7 (v3 as stick one, 10 runs), to give the dashboard an SF7 track beside the
SF8 one. Then reran every measure script with the v2 as stick one
(`NEAR=proves_radio_stick_v2`), since #74 ports that board. Recorded image
sizes, line counts, build times and a raw GDS session for the same spike.

<!-- markdownlint-disable MD013 MD060 -->

## Results

| Metric | Value | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|
| SF7 `link_one_to_two_Bps` | 606.8 | ±0.26 | 10 | 0 | 0 |
| SF7 `link_two_to_one_Bps` | 604.3 | ±0.25 | 10 | 0 | 0 |
| SF7 `frame_latency_median_s` | 0.422 | 0 | 10 | 0 | 0 |
| v2 near `link_one_to_two_Bps` (SF8) | 348.2 | ±0.11 | 10 | 0 | 0 |
| v2 near `cmd_rtt_median_s` | 0.1229 | ±0.0003 | 10 | 0 | 0 |
| v2 near `boot_ready_s` | 0.509 | ±0.25 | 10 | 0 | 0 |
| v2 near `stack_used_max_one_bytes` | 4576 | ±1 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

## Takeaways & Next Idea

- SF7 on `main` reproduces the earlier 607.0 / 604.4 B/s, so the only
  difference between those runs and CI is the spreading factor.
- The v2 as stick one matches the v3 except boot to ready (half the time).
- On-target cycle counts could not be taken (see `metrics.md`); the RP2350's
  `DWT_CYCCNT` does not count when enabled over the probe.
- `ci_build_v2_job_s` is 153 s but a clean local build is 45 s: CI time is
  setup, not compilation.
