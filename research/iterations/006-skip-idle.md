# Iteration 006 — Skip the idle after lora_config

- **Date (UTC):** 2026-12-04T06:20:00Z
- **Track:** `link-throughput`
- **Verdict:** **REVERTED (noise)**
- **Commit:** `5b3a4bb-dirty` | boards: both (shared driver)

## What We Tried

With the 4 ms TCXO delay, BUSY tracing on the v3 sender showed two ~4.3 ms
waits per frame, both after `SetStandby` commands, so the chip still returns
to STDBY_RC somewhere and the TCXO restarts. Two screens: skip the idle at
TX-done, then also skip it at the end of `lora_config`.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Variant | one_to_two B/s | Runs |
|---|---:|---:|
| Baseline (iter 005) | 598.0 | 10 |
| Skip idle at TX done | 598.3 / 597.9 | 2 |
| Also skip idle after config | 599.16 / 599.17 | 2 |

<!-- markdownlint-enable MD013 MD060 -->

Only two screening runs each, so this is not a 10-run measurement; both stay
under the 1% floor, so it was not taken further.

## Takeaways & Next Idea

- The wait moves to the next command (SetTx or SetRx), so what restarts the
  TCXO is the chip dropping to RC, not the SetStandby itself.
- Finding the command that drops the chip to RC needs the chip's mode read
  back after each command, which the driver does not do.
- Next: skip the RX re-arm between queued sends.
