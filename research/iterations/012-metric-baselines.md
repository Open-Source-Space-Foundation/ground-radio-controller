# Iteration 012 — Metric Baselines

- **Date (UTC):** 2026-12-05T20:00:00Z
- **Track:** all five (see `results.csv`)
- **Verdict:** **BASELINE**
- **Commit:** `b7dba1e700ae` | boards: both

## What We Tried

Added a measure script for every metric in #73 the bench can reach, ran each 10
times on main's CI images, then soaked the suites for 48.7 minutes. Metrics that
need firmware or hardware the bench lacks are classified in `metrics.md`.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Value | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|
| `rssi_dbm` / `snr_db` | -13 / 15 | 0 | 10 | 0 | 0 |
| `cmd_rtt_median_s` | 0.1227 | ±0.0008 | 10 | 0 | 0 |
| `boot_ready_s` | 1.018 | ±0.25 | 10 | 0 | 0 |
| `resume_unread_port_s` | 0.7335 | ±0.007 | 10 | 0 | 0 |
| `resume_buffer_exhaustion_s` | 0.7425 | ±0.0006 | 10 | 0 | 0 |
| `resume_unframed_bytes_s` | 0.772 | ±0.003 | 10 | 0 | 0 |
| `resume_usb_fresh_frame_s` | 0.735 | ±0.007 | 10 | 0 | 0 |
| `cpu_idle_one_streaming` | 0.923 | ±0.012 | 10 | 0 | 0 |
| `stack_used_max_one_bytes` | 4604 | ±0.5 | 10 | 0 | 0 |
| soak: 13 rounds, 48.7 min | 0 failures | | 13 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

## Takeaways & Next Idea

- Every fault resumes within 45 ms of the 0.7285 s frame latency: the faults the
  suite injects cost nothing measurable, so recovery speed is not a lever yet.
- The v3 is 92% idle while streaming at SF8; a 14 ms gap is all that separates
  throughput from the airtime bound. Only a faster radio setting moves it.
- Not measurable yet: CRC counts, RP2350 CPU idle, watchdog, injected radio
  errors, heap drift. Each needs a small firmware change first.
