# Iteration 007 — Deferred RX re-arm

- **Date (UTC):** 2026-12-04T08:10:00Z
- **Track:** `link-throughput`
- **Verdict:** **KEPT**
- **Commit:** `5b3a4bb` + patch | boards: both (shared component)

## What We Tried

After every send the LoRa component reconfigured the radio for RX and re-armed
receive, about 20 ms of a 400 ms frame, although the next queued frame reaches
`dataIn_handler` within a millisecond (measured gap 0.1 ms). Candidate: after a
send, schedule the re-arm 5 ms later as a Zephyr delayed work item; the next
send cancels it. `enableTx` only releases RX if it was armed. Shipped as
`patches/fprime-zephyr-lora-deferred-rx-rearm.patch`.

## Results

<!-- markdownlint-disable MD013 MD060 -->

| Metric | Before | After | Delta | IQR | Runs | Lost frames | Reboots |
|---|---:|---:|---:|---:|---:|---:|---:|
| `link_one_to_two_Bps` | 598.00 | 607.00 | +1.51% | ±0.5 | 10 | 0 | 0 |
| `link_two_to_one_Bps` | 594.90 | 604.35 | +1.59% | ±0.5 | 10 | 0 | 0 |

<!-- markdownlint-enable MD013 MD060 -->

95% interval of the median difference: [+8.7, +9.4] and [+8.9, +10.0] B/s.
First pass (606.9 / 604.6) and the fresh-flash confirmation agree. `test1`,
`test2` (12 main plus 3 long, including ping-pong, which needs RX re-armed
after a send) and `test2-linux` pass on both NEAR choices.

## Takeaways & Next Idea

- Now at 96.6% and 96.1% of the 628.6 B/s air-time ceiling.
- The radio is deaf for 5 ms after each send. Replies take far longer than
  that, but a test that sends a frame and expects an answer within 5 ms would
  be the one to write if the delay ever shrinks.
- The remaining gap is about 21 ms a frame: TX config 7 ms, two TCXO waits
  of about 4 ms, and send start-up.
