# Iteration 008 — Skip the TX reconfiguration between sends

- **Date (UTC):** 2026-12-04T09:30:00Z
- **Track:** `link-throughput`
- **Verdict:** **REVERTED (guardrail)**
- **Commit:** `ad961d1-dirty` | boards: both (shared component)

## What We Tried

With the deferred RX re-arm (iteration 007), back-to-back sends never leave TX
mode, yet `enableTx` still ran the full TX `lora_config` (about 31 SPI
commands, 7 ms) before every packet. Candidate: cache the TX config last
applied and skip `lora_config` when it is unchanged and RX was not re-armed in
between. `enableRx` invalidates the cache.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 607.00 | 615.60 | +1.42% | ±0.5 | 10 | 1 test | 0 |
| `link_two_to_one_Bps` | 604.35 | 613.75 | +1.56% | ±0.7 | 10 | 1 test | 0 |

<!-- markdownlint-enable MD013 MD060 -->

Both pass the stats gate, and the throughput test never lost a byte. But
`test_link_one_to_two_back_to_back_packets` fails every time with the v2 as
near stick (the v3 receives): the second packet of a pair of small frames
never arrives (`assert b'' == ...back-to-back-3`). It passes with the v3
sending, and passed on iteration 007.

## Takeaways & Next Idea

- The skipped config shrank the gap between two packets from about 7 ms to
  under 1 ms. The likely cause is that the v3 receiver cannot take a packet
  that starts that soon after the previous one (not confirmed on the receiver).
  Rule 5: a packet lost in a run that had none is a regression.
- Next: bound the gap, for example a few ms of idle before a skipped-config
  send, and re-test; the net gain is likely under the 1% floor.
- Add to fault-recovery: a v3 receiver drops a packet that follows another by
  under about 1 ms.
