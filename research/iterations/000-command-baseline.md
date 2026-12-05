# Iteration 000 — Command Latency Baseline

- **Date (UTC):** 2026-12-05T17:00:00Z
- **Track:** `command-latency`
- **Verdict:** **BASELINE**
- **Commit:** `b7dba1e700ae` | boards: v3 near

## What We Tried

`test/one-board/command_measure.py` sends 100 NO_OPs over the control port and
prints the median and p95 round trip. Ten runs on main's CI image, each from a
fresh reset.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `cmd_rtt_median_s` | 0.1230 | 0.1230 | 0% | ±0.0003 | 10 | 0 | 0 |
| `cmd_rtt_p95_s` | 0.1258 | 0.1258 | 0% | ±0.0004 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

## Takeaways & Next Idea

- The round trip is tight: p95 is 2% above the median, so it tracks the 100 Hz
  telemetry flush (about 10 ms period) plus a few ticks.
- Telemetry drop rate has no metric yet; see `research/metrics.md`.
