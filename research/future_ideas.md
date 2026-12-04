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
- **TCXO startup delay** — 4 ms kept (iter 005). 2 ms was +3.7% over the
  old best, but 1 ms corrupted a frame; 2 or 3 ms needs a human decision.
- **Stay in STDBY_XOSC** — kept (iter 004; first reverted in iter 003 under
  the old 3.5% bar). +2.4% / +2.7%. One 10.9 ms TCXO wait remains in the RX
  re-arm: find the command that drops the chip to STDBY_RC.

## fault-recovery

- **Corrupted bytes delivered at a too-short TCXO delay** — proposed.
  With `tcxo-power-startup-delay-ms = <1>` one of 20 runs (two to one) delivered
  a frame whose bytes differed from what was sent. Check why a corrupt packet
  passed the LoRa CRC and reached the host, since a bad packet should be dropped.
