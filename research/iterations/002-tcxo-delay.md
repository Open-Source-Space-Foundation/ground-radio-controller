# Iteration 002 — Shorter TCXO startup delay

- **Date (UTC):** 2026-12-04T01:40:00Z
- **Track:** `link-throughput`
- **Verdict:** **REVERTED (guardrail)**
- **Commit:** `64bb3ca6e350-dirty` | boards: both (v3 and v2 device trees)

<!-- markdownlint-disable MD013 MD060 -->

## What We Tried

RTT timing showed two ~10.9 ms BUSY waits per frame (SetTx and SetRx from
standby). Both boards set `tcxo-power-startup-delay-ms = <10>`, the time the
radio waits for the TCXO each time. Swept that value on the v3 and v2 sticks
and measured 10 runs of each.

## Results

| Delay | one_to_two B/s | two_to_one B/s | vs BEST | Lost/corrupt |
|---|---:|---:|---:|---|
| 10 ms (BEST) | 566.85 | 563.70 | 0% | 0 |
| 4 ms | 582.5 | 579.55 | +2.8% | 0 |
| 2 ms | 588.0 | 585.15 | +3.7% / +3.8% | 0 in 20 runs |
| 1 ms | 589.6 | 587.3 | +4.0% | 1 run delivered corrupted bytes |

IQR ±0.5 throughout; no reboots.

## Takeaways & Next Idea

- 4 ms is safe but under the 3.5% bar. 2 ms clears it, but corruption appears
  at 1 ms, so 2 ms has only 2x margin on a hardware-timing value that may vary
  with temperature or module. Rule 5 prefers margin: reverted. A person should
  decide between 2 and 3 ms.
- Better lever: skip the TCXO wait instead of shortening it. Idle in standby
  with the crystal running (`STDBY_XOSC`) instead of sleeping after each
  operation, so SetTx and SetRx need no TCXO start.

_Note: the 4 ms row is re-evaluated under the new gate in a later iteration._
