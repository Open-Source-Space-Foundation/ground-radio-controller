# Hardware-in-the-loop tests

These tests run the real firmware on real sticks: the build CI uploads is
flashed onto a bench, and pytest drives it through a GDS and the sticks' data
ports. Nothing is simulated, so they catch what a successful build cannot:
USB behaviour, the radio link, asserts that only fire on real traffic.

## Why

PR #33 (Zephyr 4.5) built on every board and merged without a hardware run.
On hardware it broke the stick three ways, fixed in 763424c:

<!-- markdownlint-disable MD013 -->

| Fault | Symptom | Caught by |
| --- | --- | --- |
| CDC ACM `poll_out` truncated TX to about 128 bytes | GDS decoded no 1024-byte TM frame | every GDS test: setup times out on `FrameworkVersion`; `test_downlinks_telemetry` |
| Same truncation on the data port | relayed 248-byte frames arrived cut short | `test_link_*_max_size_frame`, the frame-buffer and long tests |
| `ComQueue` asserted on a raw frame's leading bytes | the stick rebooted on every relayed frame | every two-board link test; on one stick, the reboot check on `test_accepts_valid_tc_frames` |
| CDC ACM never resumed TX queued while suspended | data port silent until re-enumeration | `test_link_delivers_after_usb_suspend` (Linux) |

<!-- markdownlint-enable MD013 -->

The first row was reproduced on the v3: with the `a88e90c` image every
one-board test errors in setup (`Timed out waiting for
CdhCore.version.FrameworkVersion`, GDS logging `Checksum validation failed`),
and with `763424c` the same tests pass. The existing `make bft1` would have
caught it; what was missing was a bench that runs it on every change.

Before this suite, `test_accepts_valid_tc_frames` passed on a stick that
rebooted: a reboot emits no WARNING event. Now every test fails if a stick it
uses re-enumerates on USB while it runs, which is how a reboot looks from the
host.

## The bench

```text
                 USB hub (one transaction translator per port)
      ┌─────────────────┬───────────────┬────────────────┐
      │                 │               │                │
 debug probe ──SWD── stick one     stick two       (probe two, when it arrives)
                   v3 STM32U575    v2 RP2350
                       │ RF            │ RF
                       └──[ ≥40 dB attenuation, ≥2 W ]──┘
```

- **Stick one** (near): the GDS runs on its control port. It has the probe,
  so it is reset before every test and can be flashed even when its image is
  broken.
- **Stick two** (far): the tests use only its data port. Without a probe it
  is flashed over USB: `scripts/remote-flash.sh` sends `ARM_BOOTLOADER` and
  `TRIGGER_BOOTLOADER` through a temporary GDS and loads the UF2 with
  picotool. It is not reset between tests, and an image that can't take
  commands needs a person to hold BOOTSEL once.
- **RF**: cable the antenna ports together through attenuators. The E22
  modules transmit up to 30 dBm and their receivers tolerate about +10 dBm,
  so a bare cable can destroy a front end. Use at least 40 dB total, with the
  first attenuator rated for 2 W; 50–60 dB puts the receiver near −20 dBm and
  keeps the link clean. The cable also keeps the bench off the air.

[`docs/hil-bench`](../docs/hil-bench/README.md) has the mounting plate (3D
print or laser cut) and the wiring between the boards.

`bench.toml` (from `bench.example.toml`) describes the bench. Each stick has a
role, its USB serial, its chip family, its CI build name, its Zephyr board,
and optionally a probe. `test/bench.py` is the one place that turns this into
ports, images, flashing and resets; the Makefile, CI and conftest all call it.

### Growing the bench

1. **Now:** v3 with the probe as stick one, v2 as stick two. Add attenuators
   before running two-board tests.
2. **When the probes arrive:** put one on the v2, after updating its firmware
   to 2.2.0 or newer (probe-rs refuses older ones; hold the probe's BOOTSEL
   button and copy `debugprobe.uf2` from
   [raspberrypi/debugprobe](https://github.com/raspberrypi/debugprobe/releases)
   onto it). Both sticks are then reset
   before each test, and either can be flashed from any state. `NEAR=<build>`
   then makes either stick stick one, which is how CI tests each board in
   turn (see [CI](#ci)).
3. **Spare v2:** a third stick for an RP2350↔RP2350 link and a hot spare when
   a stick is suspect. More can be ordered.
4. **Flight Control Board v5e:** it runs this firmware as
   `proves_flight_control_board_v5e`; give it a bench file of its own as stick
   one so its board support gets the one-board suite.

The sticks and probes are full-speed devices, and a hub with one transaction
translator shares it among them all. The Pi 4's built-in hub is one, and on
it the probes now and then stop answering until `make recover` resets the USB
controller. Use a powered hub with a translator per port (multi-TT), such as
the [Waveshare USB-HUB-7U](https://www.waveshare.com/usb-hub-7u.htm) (FE2.1)
with a 5 V 4 A supply (5.5 × 2.1 mm, center positive), or the
[USB3.2-Gen1-HUB-2IN-4OUT](https://www.waveshare.com/product/usb3.2-gen1-hub-2in-4out.htm).
A probe can also stop enumerating, which only losing power fixes, so when the
resets are not enough `make recover` switches the bench's USB power off and
on. On a Pi 4 that restarts every stick and probe at once.

## Running the tests

```sh
cp bench.example.toml bench.toml   # then edit it for your sticks
make bft1          # build images, flash stick one, run the one-board tests
make bft2-main     # build, flash both sticks, run the main two-board tests
make test1         # run the one-board tests on already-flashed sticks
make test2-linux   # USB suspend test (Linux only)
PT_ARGS='-k oversized' make test1   # extra pytest arguments
NEAR=proves_radio_stick_v2 make test1   # the stick with that build as stick one
```

`make images` builds each stick's image into `hil-images/`, the same layout
the CI job installs Rust images into with `make install-images SRC=<dir>`.
Each `test*` target starts its own GDS on stick one's control port and stops it
afterwards. `make gds` starts one with the
web UI for interactive use.

Tests marked `@pytest.mark.family("rp2350")` or `("stm32")` only apply to that
chip family, and are deselected (not skipped) when stick one is the other.

## CI

The `hil` job in `.github/workflows/ci.yaml` runs once per board under test
(`proves_radio_stick_v3` and `proves_radio_stick_v2`), as `build` runs once
per board. Each run:

1. brings back the sticks and probes an earlier run left off USB or not
   answering (`make recover`): it resets a stick over its probe, then the
   runner's USB controller, then switches the USB power off and on, stopping
   as soon as the bench is whole, then resets once a stick it finds in
   BOOTSEL; it recovers again before each suite after the first, and before
   a test whose stick reset fails;
2. flashes the board under test with the Rust firmware the `firmware` job built
   from this commit;
3. flashes its peer, the other stick, with the Rust firmware of the latest
   release (`scripts/fetch-release-image.sh`), so a failure points at the
   change and not at both ends of the link;
4. runs the one-board and two-board suites with the board under test as stick
   one (`NEAR`), so the GDS watches it and the `family` tests follow it, plus
   the long suite on pushes to `main`;
5. runs the USB suspend suite with the board under test as stick two, since
   the GDS keeps stick one's USB awake.

The runs share the bench, so the runner takes them one at a time. They run
only on a runner labelled `grc-hil`, and never for pull requests from forks: a
self-hosted runner must not execute untrusted code.

### Runner setup (Linux)

On a Raspberry Pi, the playbook in [`ansible/`](../ansible/README.md) does
steps 1–4.

1. Install Nix with flakes, and register a runner with the label `grc-hil`.
   Also turn on *Require approval for all outside collaborators* in the
   repository's Actions settings.
2. Put the bench file outside the checkout and point the runner at it in the
   runner's `.env`: `BENCH=/home/runner/bench.toml`.
3. Give the runner user access to the sticks, the probes and the RP2350
   bootloader, and keep ModemManager off the sticks' CDC ports (it sends AT
   commands into them), with the rules in
   [`ansible/files/99-grc-hil.rules`](../ansible/files/99-grc-hil.rules)
   copied to `/etc/udev/rules.d/`. Add the runner user to `plugdev`, then
   `udevadm control --reload` and replug the sticks.
4. Optional: let the runner user run `make recover`'s USB controller reset
   and USB power cycle with sudo, as the playbook does when `usb_controller`
   and `usb_power_hubs` are set.
5. Flash each stick once by hand (`make flash2`) and run `make test1` to
   check the bench before enabling the job.
