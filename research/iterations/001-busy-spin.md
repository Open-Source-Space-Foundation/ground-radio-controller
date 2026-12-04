# Iteration 001 — Spin on SX126x BUSY

- **Date (UTC):** 2026-12-04T00:40:00Z
- **Track:** `link-throughput`
- **Verdict:** **KEPT**
- **Commit:** `64bb3ca6e350-dirty` | boards: both (shared driver)

<!-- markdownlint-disable MD013 MD060 -->

## What We Tried

`SX126xWaitOnBusy` slept 1 ms per poll, so each short BUSY cost a full tick and
radio reconfiguration took 16 ms (TX) and 26 ms (RX). Candidate: spin with
`k_busy_wait(25)` for up to 1 ms, then the original sleeping loop. Shipped as
`patches/zephyr-sx126x-busy-spin.patch`, applied by `nix run .#setup`.

## Results

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 540.65 | 566.85 | +4.85% | ±0.6 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 538.25 | 563.70 | +4.73% | ±0.4 | 10 | 0 | 0 |

Confirmed on a fresh flash after `make recover` (first pass 567.25 / 563.40).
Per frame on the sender: TX config 6.8 ms, RX re-arm 16.0 ms, send 413.5 ms.
Passed with both NEAR choices: `test1`, `test2`, `test2-long`, `test2-linux`.

## Takeaways & Next Idea

- The remaining overhead per frame is about 41 ms: 23 ms config plus 18 ms in
  send beyond the 395 ms air time. Ceiling is still about 628 B/s.
- Next: avoid the RX re-arm between back-to-back sends, or find why the
  remaining config commands take 16 ms and 7 ms.
