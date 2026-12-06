# Step 1 findings: prototypes P1 and P2

Throwaway prototypes on the branch `spike/rust-p1-p2` (not merged), in
`research/rust-spike/proto/`. They ran on the v2 stick on the Pi bench, with
the v3 as the peer. Versions: `embassy-rp` 0.10, `embassy-usb` 0.6,
`lora-phy` 3.0.1, stable Rust.

## P2: bare SX126x send loop

One 252 B frame (4 zero header bytes plus a max-size TC frame) sent back to
back. "Gap" is TX done to the start of the next `tx()` call, after the frame
is loaded and the modem configured. "Overhead" is the period between two TX
done events minus the air time. Power 22 dBm, explicit header, CRC on.

<!-- markdownlint-disable MD013 MD060 -->

| SPI clock | Gap | Overhead | Budget (14 ms) |
| --- | --- | --- | --- |
| 562.5 kHz (today) | 5.76 ms | 16.3 ms | **over** |
| 2 MHz | 1.95 ms | 12.4 ms | within |
| 8 MHz | 0.84 ms | 11.2 ms | within |
| 16 MHz | 0.64 ms | 11.0 ms | within |

<!-- markdownlint-enable MD013 MD060 -->

- At today's SPI clock `lora-phy` is about 2 ms slower than the Zephyr link
  (14 ms), so the budget needs a faster clock. 2 MHz is enough, and 16 MHz ran
  with no errors in tens of frames. The wiring limit is not found yet. Test the
  clock at length before choosing one.
- About 11 ms of overhead stays at any clock. Most of it is likely the TCXO
  start on every TX (`lora-phy` idles in STDBY_RC and waits a fixed 10 ms).
  Staying in STDBY_XOSC would remove it, which needs a driver change.
- The SPI commands match what Zephyr's driver sends: sync word 0x1424 (read
  back), PA config 04 07 00 01, power 22, frequency 437.4 MHz.
- The v3 receives the frames, but **only at SF8**. See below.

### The bench link runs at SF8, not SF7

The v3 hears the Rust frames at SF8 and not at SF7. The Zephyr v2 to v3 link
also delivers one frame per 0.7 s, which is SF8 air time (697 ms), not SF7
(395 ms). The source default is `SF_7` (`LoRa.fpp` `DATA_RATE`), so this
bench runs an F Prime parameter that was set earlier and saved. Erasing the
v2 and reflashing did not change it, and the v3 could not be erased with
probe-rs. This needs checking before any rate measurement, because the 607 B/s
baseline and the 628.6 B/s ceiling in the plan are SF7 numbers. The overhead
above does not depend on the SF (10.9 ms at SF7, 11.0 ms at SF8, at 16 MHz).

### Another trap on the bench

The v3 forwards a frame to its data port late, or only in bursts, when frames
arrive with a gap of a few milliseconds. Early runs read zero bytes and later
runs read the earlier run's frames. Read the data port for a full minute, or
count frames by the receiver's telemetry, before calling a link dead.

## P1: two CDC ACM ports on `embassy-usb`

- Vendor 0x0028, product 0x000F, manufacturer "F Prime", product "Ground Radio
  Controller", composite device with two interface association descriptors.
- Linux names the ports
  `usb-F_Prime_Ground_Radio_Controller_<serial>-if00` and `-if02`, the same as
  today's, so `bench.wait_for_ports` finds them.
- The serial string is the OTP chip ID in upper-case hex
  (`embassy_rp::otp::get_chipid`): `297879DC695E88EE`, which **equals**
  `bench.toml` `usb_serial` for the v2. Zephyr's `DEVICE_ID` and `WAFER_ID`
  serial and the OTP chip ID are the same value and byte order. This closes the
  open question in the architecture.
- The control port printed ticks and the data port echoed.
- After a runtime suspend through sysfs (`runtime_status` read `suspended`)
  and a resume, the control port kept delivering ticks. A queued packet
  arriving on resume was not isolated from the continuing stream, so this
  does not yet prove Q5. Test it in step 3 with the real downlink.

## Checkpoint

Neither no-go finding applies. P2 meets the budget with a faster SPI clock,
and P1 resumes after suspend. Two things to settle first:

1. Find out why the bench runs SF8 and put both sticks back on SF7.
2. Choose the SPI clock after a longer soak test at 2 MHz and above.
