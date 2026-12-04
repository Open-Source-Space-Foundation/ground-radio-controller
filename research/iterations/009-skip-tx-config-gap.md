# Iteration 009 — Skip the TX reconfiguration with a minimum gap

- **Date (UTC):** 2026-12-04T11:00:00Z
- **Track:** `link-throughput`
- **Verdict:** **REVERTED (guardrail: thin margin, gain at the floor)**
- **Commit:** `f7bd5dd-dirty` | boards: both (shared component)

## What We Tried

Iteration 008 skipped the TX `lora_config` between queued sends and lost a
packet at the v3 receiver because the gap fell under about 1 ms. Same change,
plus a minimum idle gap before a skipped-config send (`k_msleep` for the
remainder of the gap since the last send ended). Tried 4 ms and 2 ms.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Gap | one_to_two B/s | two_to_one B/s | vs 007 | back-to-back test |
|---|---:|---:|---|---|
| none (iter 008) | 615.6 | 613.75 | +1.4% / +1.6% | fails with v2 near |
| 4 ms | 610.25 | 609.9 | +0.5% / +0.9% | 10 of 10 pass |
| 2 ms | 613.2 | 612.2 | +1.0% / +1.3% | 12 of 12 pass |

<!-- markdownlint-enable MD013 MD060 -->

Baseline (iteration 007) is 607.0 and 604.35 B/s; IQR ±0.5, no lost bytes.

## Takeaways & Next Idea

- 4 ms is below the 1% floor. 2 ms is at it (+1.02% one way) with only about
  2x margin over the sub-millisecond gaps that lose packets, on a receiver
  timing whose cause is not understood. Reverted for margin, as with the
  2 ms TCXO delay.
- The receiver, not the sender, is the limit: find why the v3 drops a packet
  that follows another within about 1 ms, then the gap can be set from data.
- The link is at 96.6% of the 628.6 B/s air-time ceiling; what is left is
  about 21 ms a frame, most of it the TX configuration and its TCXO restart.
