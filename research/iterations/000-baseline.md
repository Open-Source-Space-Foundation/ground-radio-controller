# Iteration 000 — Baseline

- **Date (UTC):** 2026-12-04T00:05:00Z
- **Track:** `link-throughput`
- **Verdict:** **BASELINE**
- **Commit:** `64bb3ca6e350-dirty` | boards: both

<!-- markdownlint-disable MD013 MD060 -->

## What We Tried

Added `test/two-board/throughput_measure.py`: one test per direction writes 16
max-size frames back to back and prints `METRIC link_<dir>_Bps`, failing unless
every byte arrives. Measured unmodified `main` (v3 near) after `make recover`,
`make test1-main` (8 passed) and `make test2-main` (12 passed).

## Results

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 540.65 | 540.65 | 0% | ±1.2 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 538.25 | 538.25 | 0% | ±0.7 | 10 | 0 | 0 |

## Takeaways & Next Idea

- The link is SF7 / 125 kHz / CR 4/5: a 252-byte packet is about 395 ms on air,
  so the bound is about 628 B/s. Baseline sits 14% below it.
- RTT timing on the sender (v3), per frame: TX config 15.7 ms, `lora_send`
  416 ms, RX re-arm 26.4 ms, queue gap 0.1 ms. Reconfiguration is 42 ms (9%).
- Next: the SX126x BUSY wait sleeps a whole 1 ms tick per poll.
