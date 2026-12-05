# Iteration 011 — Main Baseline (SF8)

- **Date (UTC):** 2026-12-05T17:00:00Z
- **Track:** `link-throughput`
- **Verdict:** **BASELINE**
- **Commit:** `b7dba1e700ae` | boards: both

## What We Tried

Re-measured `main` from its CI images (flashed over the probes, `make bft`
steps skipped, `test1-main` 8 and `test2-main` 12 passed first). Throughput came
out at 349 B/s, not the 604 to 607 in `BEST.json`. The old Dec 4 images gave the
same, so the firmware was not the cause. The built dictionary's `DATA_RATE`
default is `SF_8`: that is the upstream fprime-zephyr default. The earlier runs
used a local, untracked `SF_7` edit in `lib/fprime-zephyr`. Setting stick one to
SF_7 at runtime breaks the link (stick two stays SF8), and SF_8 delivers.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 348.9 | 348.9 | 0% | ±0.05 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 348.3 | 348.3 | 0% | ±0.1 | 10 | 0 | 0 |
| `frame_latency_median_s` | 0.7285 | 0.7285 | 0% | ±0.003 | 10 | 0 | 0 |
| `delivery_ratio_burst16` | 1.000 | 1.000 | 0% | 0 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

## Takeaways & Next Idea

- The SF7 gains (iterations 001 to 007) are not in a CI build: SF7 is not in any
  tracked patch. Decide whether main ships SF7 (a link-budget call, ask first).
- SF8 airtime of a 252-byte frame is about 697 ms, so 3968 B over 16 frames is
  near its ceiling (about 355 B/s).
- Throughput numbers are only comparable at the same spreading factor.
