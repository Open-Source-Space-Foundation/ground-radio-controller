# Patches

Local patches for submodules that cannot carry the change directly (the
`lib/zephyr-workspace/zephyr` submodule points at upstream
`zephyrproject-rtos/zephyr`).

## zephyr-sx126x-wakeup-busy-delay.patch

**Required for SX126x-based boards (`proves_radio_stick_v2`, and
`proves_flight_control_board_v5e` from #18).**

The Zephyr SX126x driver polls the BUSY line immediately after the wake-up
SPI transaction. The chip needs up to ~340us (datasheet warm-start time)
after the wake-up NSS edge before it is ready, and there is a window where
BUSY has not yet been asserted. When the poll wins that race, the next SPI
command is clocked into a chip that is still starting up and is silently
ignored. Since the driver re-enters sleep after every operation and the
first command after wake is always `SetRfFrequency`, the practical symptom
is that `SET_FREQ` intermittently does not retune the radio (~40% of
attempts measured on a Flight Control Board v5e in release builds; debug
builds mask the race because logging adds delay).

Apply with:

```sh
cd lib/zephyr-workspace/zephyr
git apply ../../../patches/zephyr-sx126x-wakeup-busy-delay.patch
```

This should be submitted to upstream Zephyr; the patch can be dropped once
the submodule advances past a release containing the fix. SX127x-based
boards (`ground_radio_controller`, v5) do not compile this file and are
unaffected.

## fprime-zephyr-zephyr-4.5.patch

**Required with Zephyr 4.5 or newer.** `nix run .#setup` applies it to the
`lib/fprime-zephyr` submodule. Drop it once the submodule carries both fixes
upstream.

- Zephyr 4.5 changed `uart_irq_update()` to return `void`. `ZephyrUartDriver`
  used its return value, so it failed to compile.
- Zephyr 4.5 also rebuilt the USB CDC ACM TX path around 64-byte buffers.
  `uart_poll_out()` writes only into the current buffer, and the next buffer
  arrives from a work item about 1 ms later. With flow control off, `poll_out`
  discards every byte that doesn't fit. `ZephyrUartDriver` sent each frame
  with a `poll_out` loop, so the host got about the first 128 bytes of every
  1024-byte frame, and the GDS could decode nothing.

The patch sends through the interrupt-driven API instead. `send` copies the
whole frame into a 2 KiB TX ring buffer, and the UART callback drains the ring
with `uart_fifo_fill()`. When no host reads the port, the ring fills and `send`
drops each new frame whole. It still reports success, because a failure status
would stop the downlink until reboot, and it never blocks the caller. If the
USB stack reports room but takes no bytes (for example while the bus is
suspended), the callback turns the TX interrupt off and retries after 1 ms, so
it can't spin on the work queue.

A workspace set up before this patch existed carries the older compile-only
patch, and setup stops with a message. Reset the submodule with
`git -C lib/fprime-zephyr checkout -- .` and run setup again.

## fprime-zephyr-uart-rx-backpressure.patch

**Required for uplink bursts over about 1 KiB.** `nix run .#setup` applies it
to the `lib/fprime-zephyr` submodule after `fprime-zephyr-zephyr-4.5.patch`.
It should go upstream to fprime-zephyr.

`ZephyrUartDriver`'s RX callback copied every byte the device had into a
1 KiB ring and dropped what didn't fit, with only a `printk`. `schedIn`
drains the ring 64 bytes at a time, so a host write of more than about four
max-size frames lost the rest without an F Prime event. The patch reads only
what the ring can hold and turns RX off when it is full. The bytes stay in
CDC ACM's buffers, which then stop taking OUT transfers, so the host waits
instead of losing data. `schedIn` turns RX back on every call.

## fprime-zephyr-uart-rx-buffer-size.patch

**Recommended for the LoRa relay.** `nix run .#setup` applies it to the
`lib/fprime-zephyr` submodule after `fprime-zephyr-uart-rx-backpressure.patch`.
It should go upstream to fprime-zephyr.

`schedIn` hands the RX ring on in `SERIAL_BUFFER_SIZE` chunks, 64 bytes by
default, so a 248-byte radio frame leaves the UART in four polls. At the 100 Hz
rate group that adds about 30 ms of latency, and at 25 Hz about 120 ms. The
patch raises the chunk to 256 bytes, so a frame leaves in one poll. The
data buffer manager's bin is 256 bytes, which is the most the data UART can
take. On the bench (SF7, 125 kHz) throughput reaches the radio's airtime limit,
about 538 B/s, and latency 0.46 s, at 100, 50 and 25 Hz. See #53.

## zephyr-sx126x-busy-spin.patch

**Speeds up the LoRa link by about 5%.** The Zephyr SX126x driver waits for
BUSY with `k_sleep(1 ms)`, so every command that holds BUSY for tens of
microseconds costs a whole tick. Reconfiguring the radio around each packet
(TX config, then RX re-arm) took 16 ms and 26 ms; with a 25 us spin for the
first millisecond they take 7 ms and 16 ms, and a 252-byte packet's cycle
drops from 458 ms to 436 ms (about 540 to 567 B/s). The sleeping loop still
follows, so a slow BUSY behaves as before. Apply with `nix run .#setup`.
Worth sending upstream.

## zephyr-sx12xx-xosc-idle.patch

**Speeds up the LoRa link by about 2.5% on SX126x boards.** The driver put the
radio to sleep after every TX and RX, and each wake from sleep made the next
SetTx or SetRx wait out the board's 10 ms TCXO start. This idles in
`STDBY_XOSC` instead and sets the TX/RX fallback mode to `STDBY_XOSC`, which
removes one of the two TCXO waits per frame (about 12 ms of a 436 ms cycle).
One wait remains in the RX re-arm and is not yet explained. The TCXO now stays
powered while idle, which raises idle current; measure it before a
battery-powered use. SX127x builds are unchanged.

## fprime-zephyr-lora-deferred-rx-rearm.patch

**Speeds up a sustained LoRa send by about 1.5%.** After every send the LoRa
component reconfigured the radio and re-armed receive (about 20 ms of a
400 ms frame), even when the next queued frame arrived within a millisecond.
Now the re-arm is a 5 ms delayed work item that the next send cancels, so only
an idle gap pays for it. `enableTx` skips releasing RX when it was never
re-armed. The radio does not listen during the 5 ms window after a send.

## zephyr-cdc-acm-resume-tx.patch

**Required with `fprime-zephyr-zephyr-4.5.patch`.** `nix run .#setup` applies
it to the Zephyr submodule.

While the USB bus is suspended, CDC ACM fills its current TX buffer but can't
queue it. On resume it only clears the suspended flag, so when no transfer was
in flight, nothing ever sends that buffer, and the port stays silent until the
stick re-enumerates. The old `poll_out` path hid this, because every
`poll_out` call scheduled the TX work. The patch schedules the leftover data
on resume. It should go upstream to Zephyr.

## fprime-comqueue-raw-buffer-apid.patch

**Required for the LoRa relay.** `nix run .#setup` applies it to the F Prime
submodule. Drop it once F Prime carries the change.

The stick is a relay: it queues whole radio frames in `ComQueue` both ways,
received LoRa frames in `downlinkComQueue` and host frames for the radio in
`uplinkComQueue`. `ComQueue` labels every queued buffer with an APID read from
its first two bytes. A radio frame starts with a CCSDS frame header (version
and spacecraft ID: 0x044x for an Electra TM frame, 0x2044 for a TC frame), not
an APID. Unpatched, storing that value fails `ComCfg::Apid`'s assert, and the
stick reboots on every frame it relays.

The patch reads the APID through `apidFromLeadingBytes()`. Bytes that are a
valid `ComCfg::Apid` keep their value, so queues of real F Prime packets (the
`ComCcsds` queue) behave as before. Anything else is labelled
`FW_PACKET_UNKNOWN` and passes through unchanged. This is the relay's normal
case for every spacecraft, not a legacy mode. The `Nominal.RawFrameApid` unit
test in `Svc/ComQueue/test/ut` covers both cases.

## fprime-zephyr-lora-send-failures.patch

**Recommended for the LoRa relay.** `nix run .#setup` applies it to the
`lib/fprime-zephyr` submodule. It should go upstream to fprime-zephyr.

A failed `lora_send` (such as a TX-done timeout, -11) raised `SendFailed`, an
event throttled to 2, so after two failures the log went quiet. The patch adds
a `SendFailures` telemetry channel that counts every failure, and prints each
one to the console with the bytes sent so far. This is for #29.

## fprime-zephyr-lora-send-failed-recover.patch

**Required for the LoRa relay.** `nix run .#setup` applies it to the
`lib/fprime-zephyr` submodule after `fprime-zephyr-lora-send-failures.patch`.
It should go upstream to fprime-zephyr.

`LoRa::dataIn_handler` answered a failed send (a TX-done timeout, -11) with a
FAILURE status. `ComQueue` waits after a FAILURE until it gets a SUCCESS, and
nothing else sends one, so one failed send stopped the uplink until reboot
(#29). While transmit is enabled, the patch drops the failed frame and still
reports SUCCESS, as `ZephyrUartDriver` does for a dropped frame. With transmit
disabled the driver still reports FAILURE, and `start()` sends the SUCCESS when
transmit is enabled again.

The failed frame is lost, so a test that sends a burst through a failed send
sees one frame missing. The cause of the timeout is not known: 80 runs of the
burst test on the bench never hit it. `SendFailures` counts every occurrence.
