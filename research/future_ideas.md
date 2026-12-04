# Future ideas

Status is `proposed`, `kept (iter NNN)` or `reverted (iter NNN)`.

## link-throughput

- **SX126x BUSY spin** — kept (iter 001). +4.8% both directions.
- **Skip the RX re-arm between queued sends** — proposed. After iter 001 the RX
  `lora_config` plus `Rx()` still costs 16 ms per frame and the TX config 7 ms.
  Re-arming only when the uplink queue is empty would save up to 16 ms (about
  3.6%). Must keep receive working for the peer and stay safe if a send fails.
- **Find the remaining config cost** — proposed. 23 ms per frame is still
  config; count SPI commands and BUSY time per `lora_config` to see if the
  mode changes (standby, packet type) can be skipped when unchanged.
- **Send overhead beyond air time** — proposed. `lora_send` takes 413.5 ms
  against a computed 395 ms air time: look at TX-start and TX-done latency.
- **SPI clock above 562.5 kHz** — reverted earlier (PR #69): frames lost at
  750 kHz and up. Do not repeat unless the cause of the loss changes.
- **TCXO startup delay 10 to 2 ms** — reverted (iter 002). +3.7%, but 1 ms
  corrupted a frame; needs a human decision on margin (2 or 3 ms).
- **Stay in STDBY_XOSC instead of sleeping between operations** — proposed.
  Removes the ~22 ms of TCXO wait per frame (two 10.9 ms BUSY waits) without
  shortening the delay. The stick is in RX most of the time, so the crystal is
  mostly on anyway.

## fault-recovery

- **Corrupted bytes delivered at a too-short TCXO delay** — proposed.
  With `tcxo-power-startup-delay-ms = <1>` one of 20 runs (two to one) delivered
  a frame whose bytes differed from what was sent. Check why a corrupt packet
  passed the LoRa CRC and reached the host, since a bad packet should be dropped.
- **Stay in STDBY_XOSC (retry)** — reverted (iter 003): +2.4% / +2.7%, one of the
  two TCXO waits removed. Diff: replace the three `Radio.Sleep()` in
  `sx12xx_common.c` with `SX126xSetStandby(STDBY_XOSC)` and call
  `SX126xSetRxTxFallbackMode(0x30)` after `Radio.Init`. Retry once the
  remaining 10.9 ms wait in the RX re-arm is explained; check idle current.
