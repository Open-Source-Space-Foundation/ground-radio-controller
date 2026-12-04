# Iteration 003 — Idle in STDBY_XOSC

- **Date (UTC):** 2026-12-04T02:30:00Z
- **Track:** `link-throughput`
- **Verdict:** **REVERTED under the old 3.5% bar; superseded by iteration 004 (kept)**
- **Commit:** `64bb3ca6e350-dirty` | boards: both (shared driver)

<!-- markdownlint-disable MD013 MD060 -->

## What We Tried

Iteration 002 found two ~10.9 ms TCXO waits per frame. Instead of shortening
the delay, `sx12xx_common.c` idled with `SX126xSetStandby(STDBY_XOSC)` in
place of `Radio.Sleep()` (3 sites) and set the RX/TX fallback mode to
`STDBY_XOSC` after `Radio.Init`, so SetTx and SetRx need no TCXO start.

## Results

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 566.85 | 580.45 | +2.40% | ±0.9 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 563.70 | 578.95 | +2.71% | ±0.4 | 10 | 0 | 0 |

`test2-main` passed (12). Not run through the long suites: reverted first.

## Takeaways & Next Idea

- It removed one of the two waits (about 12 ms) but one 10.9 ms BUSY wait is
  still there, near the end of the frame (call 74 of 82, in the RX re-arm).
  Expected gain with both gone is about +5% over BEST.
- Next: find which RX-arm command still restarts the TCXO (something drops the
  chip to STDBY_RC), then retry. The idea also raises idle current (TCXO stays
  on), which should be checked before keeping.
