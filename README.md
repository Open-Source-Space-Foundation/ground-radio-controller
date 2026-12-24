# GRC: Ground Radio Controller

The Ground Radio Controller is a device supporting ground stations for the
PROVES project that allows any USB host to use LoRa modulation to transmit and
receive data.

It is intended to connect directly to an antenna which is pointed at the
satellite and exchange data with the satellite. It can also be used for
testing the radio on new versions of PROVES flight software on the ground.

<!-- markdownlint-disable MD013 -->

> [!WARNING]
> **Update the whole control stack when you upgrade from v1.x to v2.x.**
> The v2.x Rust firmware replaces the v1.x F Prime firmware and is not
> compatible with the v1.x GDS dictionary or with tools written against that
> dictionary. When you flash v2.x firmware onto a stick, update these parts
> together:
>
> - The stick firmware from the v2.x release.
> - The `dictionary.json` file loaded into the GDS.
> - Any scripts or station software that command the stick.
>
> Load `dictionary.json` attached to that same v2.x release, or
> `crates/grc-fprime/dictionary.json` if you build from source. The stick
> rejects unsupported commands from a v1.x dictionary and emits
> `CdhCore.cmdDisp.InvalidCommand`. See
> [issue #97](https://github.com/Open-Source-Space-Foundation/ground-radio-controller/issues/97)
> for the control-port capabilities being restored.

<!-- markdownlint-enable MD013 -->

## Usage

The GRC presents two USB serial port devices to the host. One is for
commanding the GRC, and the other is for exchanging data via the LoRa link.

On Linux, the ports appear as TTY devices on the form `/dev/ttyACM*`. However,
because the number assigned to each device difficult to predict, refer to the
devices by their symlinks under `/dev/serial/by-id`. The names will be on the
form:

```text
/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_291E95CA969699F2-if00
/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_291E95CA969699F2-if02
```

`-if00` is the control port, and `-if02` is the data port. `291E95CA969699F2`
is the serial number unique to every RP2350 MCU.

### Using the Data Port

To send data out on the link, write to the data port:

```sh
DATA_PORT="/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_291E95CA969699F2-if02"
printf '\0' >"$DATA_PORT"
```

And to read data, read from the data port:

```sh
socat OPEN:"$DATA_PORT",rawer -
```

Do NOT read from the data port with `cat`. It doesn't turn off the `echo` tty
flag, so every byte you read is silently send back out as output too!

### Commanding

> [!WARNING]
> **The v2.x control port is not compatible with v1.x.** When you upgrade from
> v1.x to v2.x, update the whole control stack together. Update the stick
> firmware, the GDS dictionary, and any scripts or station software that
> command the stick. Load `dictionary.json` attached to the same v2.x release,
> or `crates/grc-fprime/dictionary.json` if you build from source. The stick
> rejects unsupported commands from a v1.x dictionary and emits
> `CdhCore.cmdDisp.InvalidCommand`.

Send commands over the control port with the F Prime GDS loaded with that
matching `dictionary.json`. The commands you use most:

- `SET_FREQ` sets the center frequency of the broadcast. It rejects a
  frequency outside the radio's band.
- `SET_SPREADING_FACTOR` picks SF7 or SF8. The stick boots at SF8 and does not
  remember the choice. Both ends of a link must use the same one.
- `CdhCore.fatalHandler.RESTART` warm-restarts the stick back to its boot
  defaults. It returns no command response because the stick resets.

<!-- markdownlint-disable MD013 -->

The v2.x Rust firmware implements a subset of the commands and telemetry from
the v1.x F Prime firmware. See
[issue #97](https://github.com/Open-Source-Space-Foundation/ground-radio-controller/issues/97)
for the control-port capabilities being restored.

<!-- markdownlint-enable MD013 -->

### Control-Port Parity (v2.x vs v1.x)

The v2.x Rust firmware exposes the commands, events, and telemetry channels
below via `crates/grc-fprime/dictionary.json`. Load the `dictionary.json` from
the same release into the GDS; v1.x dictionaries are not compatible.

#### Commands provided

<!-- markdownlint-disable MD013 -->

| Opcode | Command | Behavior |
| --- | --- | --- |
| `0x01000000` | `CdhCore.cmdDisp.CMD_NO_OP` | Emits `NoOpReceived` and completes `OK`. |
| `0x01001000` | `CdhCore.fatalHandler.RESTART` | Flushes `Rebooting` and warm-restarts the chip; returns no command response. |
| `0x01002000` | `CdhCore.version.VERSION` | Emits `FirmwareVersion`, `BoardName`, and the `FirmwareVersion` channel. |
| `0x10004000` | `ReferenceDeployment.uplinkComQueue.FLUSH` | Drops queued uplink frames and emits `QueueFlushed`. Does not abort an in-flight TX. |
| `0x10017009` | `ReferenceDeployment.uhf.SET_FREQ(freq_hz)` | Sets the center frequency in Hz inside the radio module's band. |
| `0x1001700A` | `ReferenceDeployment.uhf.SET_SPREADING_FACTOR(sf)` | Sets LoRa spreading factor (`7` or `8`). Boots at `8`; not persisted. |
| `0x1001700B` | `ReferenceDeployment.uhf.TRANSMIT(state)` | Enables or disables uplink TX (`ENABLED` / `DISABLED`). Boots `ENABLED`. Stops active CW when disabled. |
| `0x1001700C` | `ReferenceDeployment.uhf.CONTINUOUS_WAVE(state, duration_s)` | Starts an unmodulated carrier bounded by firmware max (`30 s`) or stops it. Refused while TX is disabled; a request during an uplink send starts once the send ends. |
| `0x1001E000` | `ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER(key)` | Opens the 30 s bootloader-entry window for the board matching `key`. |
| `0x1001E001` | `ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER(key)` | Reboots into the USB DFU bootloader if armed (all boards). |
| `0x1001E002` | `ReferenceDeployment.bootloaderTrigger.CONFIRM_BOOT(key)` | Confirms a trial-booted firmware image so the bootloader stops automatic rollback. |

#### Events provided

| ID | Event | Severity |
| --- | --- | --- |
| `0x01000001` | `CdhCore.cmdDisp.OpCodeDispatched` | `COMMAND` |
| `0x01000002` | `CdhCore.cmdDisp.OpCodeCompleted` | `COMMAND` |
| `0x01000003` | `CdhCore.cmdDisp.OpCodeError` | `COMMAND` |
| `0x01000004` | `CdhCore.cmdDisp.MalformedCommand` | `WARNING_HI` |
| `0x01000005` | `CdhCore.cmdDisp.InvalidCommand` | `WARNING_HI` |
| `0x01000007` | `CdhCore.cmdDisp.NoOpReceived` | `ACTIVITY_HI` |
| `0x01001000` | `CdhCore.fatalHandler.Rebooting` | `ACTIVITY_HI` |
| `0x01001001` | `CdhCore.fatalHandler.Booted(freq_hz, sf)` | `ACTIVITY_HI` |
| `0x01002000` | `CdhCore.version.FirmwareVersion(version)` | `ACTIVITY_HI` |
| `0x01002001` | `CdhCore.version.BoardName(board)` | `ACTIVITY_HI` |
| `0x01002002` | `CdhCore.version.BootVersion(board, version)` | `ACTIVITY_HI` |
| `0x10004000` | `ReferenceDeployment.uplinkComQueue.QueueOverflow(overflows)` | `WARNING_HI` |
| `0x10004001` | `ReferenceDeployment.uplinkComQueue.QueueFlushed(dropped)` | `ACTIVITY_HI` |
| `0x10017000` | `ReferenceDeployment.uhf.ConfigurationFailed(mode)` | `WARNING_HI` |
| `0x10017001` | `ReferenceDeployment.uhf.SendFailed(status)` | `WARNING_HI` |
| `0x10017002` | `ReferenceDeployment.uhf.AllocationFailed(allocation_size)` | `WARNING_HI` |
| `0x10017005` | `ReferenceDeployment.uhf.TransmitEnabled` | `ACTIVITY_HI` |
| `0x10017006` | `ReferenceDeployment.uhf.TransmitDisabled` | `ACTIVITY_HI` |
| `0x10017007` | `ReferenceDeployment.uhf.TransmitDropped(dropped)` | `WARNING_LO` |
| `0x10017008` | `ReferenceDeployment.uhf.ContinuousWaveChanged(state, duration_s)` | `ACTIVITY_HI` |
| `0x10017009` | `ReferenceDeployment.uhf.ContinuousWaveRejected(reason)` | `WARNING_LO` |
| `0x1001A000` | `ReferenceDeployment.dataFrameAccumulator.NoBufferAvailable` | `WARNING_HI` |
| `0x1001A001` | `ReferenceDeployment.dataFrameAccumulator.FrameDetectionSizeError(size_out)` | `WARNING_HI` |
| `0x1001E000` | `ReferenceDeployment.bootloaderTrigger.BootloaderArmed(window_s)` | `ACTIVITY_HI` |
| `0x1001E001` | `ReferenceDeployment.bootloaderTrigger.BootloaderKeyRejected(key, expected)` | `WARNING_LO` |
| `0x1001E002` | `ReferenceDeployment.bootloaderTrigger.BootloaderNotArmed` | `WARNING_LO` |
| `0x1001E003` | `ReferenceDeployment.bootloaderTrigger.EnteringBootloader` | `ACTIVITY_HI` |
| `0x1001E004` | `ReferenceDeployment.bootloaderTrigger.BootloaderUnsupported` | `WARNING_LO` |
| `0x1001E005` | `ReferenceDeployment.bootloaderTrigger.BootConfirmed` | `ACTIVITY_HI` |

#### Telemetry channels provided

| ID | Channel | Notes |
| --- | --- | --- |
| `0x01000000` | `CdhCore.cmdDisp.CommandsDispatched` | Emitted on change. |
| `0x01002000` | `CdhCore.version.FirmwareVersion` | Emitted at boot and on `VERSION`. |
| `0x10004001` | `ReferenceDeployment.uplinkComQueue.buffQueueDepth` | Queued uplink frames. |
| `0x10004002` | `ReferenceDeployment.uplinkComQueue.QueueOverflows` | Frames dropped when uplink queue was full. |
| `0x10017000` | `ReferenceDeployment.uhf.BytesReceived` | Cumulative received payload bytes. |
| `0x10017001` | `ReferenceDeployment.uhf.BytesSent` | Cumulative transmitted bytes. |
| `0x10017002` | `ReferenceDeployment.uhf.SendFailures` | Failed radio transmits. |
| `0x10017003` | `ReferenceDeployment.uhf.LastRssi` | Last packet RSSI (dBm). |
| `0x10017004` | `ReferenceDeployment.uhf.LastSnr` | Last packet SNR (dB). |
| `0x10017005` | `ReferenceDeployment.uhf.TransmitState` | `ENABLED` or `DISABLED`. |
| `0x10017006` | `ReferenceDeployment.uhf.ContinuousWaveActive` | `ON` or `OFF`. |
| `0x10017007` | `ReferenceDeployment.uhf.LastFreqError` | Last packet carrier offset (Hz), as the radio estimated it. v2.x only. |

<!-- markdownlint-enable MD013 -->

#### Intentional gaps from F Prime v1.x

v2.x intentionally omits these F Prime v1.x components and services:

- **Parameter database (`prmDb`) and radio parameters:** No `PRM_SET` or
  `PRM_SAVE`, and no runtime parameters for bandwidth, coding rate, preamble,
  sync word, or TX power. Bandwidth (`125 kHz`), coding rate (`4/5`), preamble
  (`8`), and private sync word stay fixed. Use `SET_SPREADING_FACTOR` for SF7
  or SF8 at run time (ADR 0007).
- **Command dispatcher extras:** No `CMD_NO_OP_STRING`, `CMD_TEST_CMD_1`, or
  `CMD_CLEAR_EVENT_THROTTLE`.
- **Event filters, periodic telemetry, and text logs:** No `CdhCore.events`
  filter commands, no `CdhCore.tlmSend` packet groups or `SEND_PKT` (telemetry
  is sent on change per ADR 0004), and no `CdhCore.textLogger` over USB (logs
  go to RTT only per ADR 0003).
- **Health, rate groups, LEDs, and buffer managers:** No `CdhCore.health` ping
  commands, no `rateGroup1Hz` or `rateGroup100Hz` cycle telemetry, no
  `activityLeds` commands, no `downlinkComQueue` depth channel, and no buffer
  manager high-water-mark channels.
- **File, sequencer, and wall-clock services:** No command sequencer, file
  transfer, or host-synced wall-clock time; timestamps use uptime since boot.

## Development

### Software Setup

The only prerequisites are [Nix](https://nixos.org/download/) with flakes
enabled (`experimental-features = nix-command flakes`) and, optionally,
[direnv](https://direnv.net/). The flake provides every tool: the
Rust toolchain, Python 3.14, uv, probe-rs, picotool, dfu-util, and the linters.
Nothing is downloaded outside Nix and the Python venv.

Enter the environment with `direnv allow` (uses `.envrc`) or `nix develop`.
The first entry creates `fprime-venv` and installs `requirements.txt`; it is
re-synced whenever the requirements change. The shell also installs the
pre-commit and commit-msg git hooks. Commit subjects, and PR titles, must be
[conventional commits](https://www.conventionalcommits.org/) such as
`fix: ...` or `feat(radio): ...`: every merge to `main` that is a `fix`,
`feat`, `perf` or breaking change is tagged `vX.Y.Z` and published as a GitHub
release with its firmware attached.

Build the firmware and bootloader of a board with Nix, which gives its ELF,
unsigned `.bin`, signed `.dfu.bin`, bootloader ELF, and combined factory image
(`factory.bin`, plus `factory.uf2` on RP2350 boards; `CONTRIBUTING.md` has the
other commands):

```sh
nix build .#firmware-v2    # or -v1, -v3, -v5e
```

For initial provisioning of a blank RP2350 board, hold BOOTSEL, press
RST, release BOOTSEL, and copy `result/factory.uf2` (or `<board>-factory.uf2`
from a release) onto the `RP2350` USB storage device. For initial provisioning
of a blank V3 (STM32U575), flash `result/factory.bin` over SWD (J22 or the
STDC14 header):

```sh
probe-rs download --chip STM32U575VI --probe <selector> \
    --binary-format bin --base-address 0x08000000 result/factory.bin
```

With a debug probe, `make rust-run BOARD=v2` flashes the active slot and shows
its RTT log.

### Remote Flashing (no buttons)

Every board (`v1`, `v2`, `v3`, `v5e`) runs a shared `embassy-boot` + USB DFU
bootloader (ADR 0008) with signed A/B updates and automatic rollback, so any
stick at a remote station can be reflashed over SSH using the same flow. It
takes two commands to enter DFU mode, each carrying the last 8 hex digits of
the stick's USB serial number as its key (`0x969699F2` for `291E95CA969699F2`):

1. `ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER(key)` opens a 30 s
   window.
2. `ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER(key)` reboots into
   USB DFU mode (`0028:0010`) with a 90 s idle timeout back to the active app.
3. After `dfu-util` writes a signed `.dfu.bin`, the bootloader verifies the
   Ed25519 signature, swaps slots, and starts a trial boot guarded by a 10 s
   hardware watchdog and a 60 s confirmation deadline.
4. `ReferenceDeployment.bootloaderTrigger.CONFIRM_BOOT(key)` commits the trial
   boot. If the new image crashes, hangs, or is not confirmed within 60 s, the
   bootloader automatically rolls back to the previous working slot.

`TRIGGER_BOOTLOADER` without a live arm, or any bootloader command with another
stick's key, is rejected with a warning event and disarms. The stick stops
receiving and transmitting the moment it reboots, so never run an update during
a pass.

`scripts/remote-flash.sh` runs the whole sequence on Linux or macOS for any
board:

```sh
scripts/remote-flash.sh --serial 291E95CA969699F2 \
    --gds http://127.0.0.1:5051 --image proves_radio_stick_v2-rust.dfu.bin
```

Before it reboots the stick, the script sends `CONFIRM_BOOT` and goes on only
if the stick answers with a `BootConfirmed` event. A stick that cannot answer
runs firmware from before the DFU bootloader (v3.0.0): `TRIGGER_BOOTLOADER`
would leave it in ROM BOOTSEL, which has no timeout, so it would stay off the
air. If a stick still lands in ROM BOOTSEL, the script reboots it into its old
image with `picotool` if installed (otherwise it prints the recovery steps)
and exits non-zero.

After the flash it resends `CONFIRM_BOOT` until `BootConfirmed` arrives, since
the GDS answers every command with HTTP 200 even when the frame never reaches
the stick. Then it reads `VERSION` and succeeds only if the firmware version
changed. A new image that resets before it confirms is rolled back, and the
old image answers `CONFIRM_BOOT` too. To reflash the same version, or when
the stick starts in USB DFU mode with no version to compare, pass
`--expect-version <hash>`. The script exits 0 when done, 2 on bad usage, 3
when it refused before sending anything that reboots the stick, and 1 when it
failed after the stick rebooted.

An RP2350 stick still on a pre-DFU (ROM BOOTSEL) image moves to the DFU
bootloader once, remotely, with `--migrate`:

```sh
scripts/remote-flash.sh --serial 291E95CA969699F2 \
    --gds http://127.0.0.1:5051 --migrate proves_radio_stick_v2-factory.uf2
```

It checks that the stick reports the board named in the file (`--assume-board`
for firmware that reports none), enters ROM BOOTSEL the old way, loads the
release's `<board>-factory.uf2` with `picotool` 2.x (on Linux a udev rule for
`2e8a:000f`), and succeeds only once the stick answers `CONFIRM_BOOT`, so the
GDS must load the new release's `dictionary.json`. This is one-way: the DFU
bootloader and its public key cannot be replaced over USB. So `--migrate`
refuses an image whose bootloader carries a dev key or a v3.0.0 production key,
which were exposed in the v3.0.0 release build (issue #128): no field stick
moves until the keys are rotated. A V3 (STM32U575) stick on pre-DFU firmware
cannot enter its bootloader remotely and needs SWD.

It refuses to start while any process holds the stick's data port open, since
that usually means a pass (`--allow-busy` skips this check). A pass that is
armed but has not opened the data port yet is not detected, so check the
station's schedule first.

With `--enter-only` the script stops in USB DFU mode (the bootloader's 90 s
idle timeout boots the active image again automatically). With `--no-confirm`
it skips `CONFIRM_BOOT` so the stick rolls back within 60 s; a second run in
that window confirms the pending image in its first step. The host needs
`curl`, `python3`, `dfu-util`, and `lsof` or `fuser`; on Linux it also needs a
udev rule for `0028:0010` (see `ansible/files/99-grc-hil.rules`) or root.

For the Make helpers described below, try:

```sh
make help
```

Screenshots from a bench run: [docs/remote-flash](docs/remote-flash)

### Supported Boards

CI builds every board below. `crates/boards.toml` names each one's crate,
chip and release name.

<!-- markdownlint-disable MD013 -->

| Board | `nix build` | Release files | MCU | LoRa radio |
| --- | --- | --- | --- | --- |
| Ground Radio Controller (V1) | `.#firmware-v1` | `proves_radio_stick_v1-*` | RP2350A | SX1276 |
| PROVES Radio Stick V2 | `.#firmware-v2` | `proves_radio_stick_v2-*` | RP2350A | SX1268 (E22-400M30S) |
| PROVES Radio Stick V3 | `.#firmware-v3` | `proves_radio_stick_v3-*` | STM32U575 | SX1268 (E22-400M30S) |
| PROVES Flight Control Board v5e | `.#firmware-v5e` | `proves_flight_control_board_v5e-*` | RP2350A | SX1268 (E22-400M30S) |

<!-- markdownlint-enable MD013 -->

### Hardware Setup & Configuration Files

The hardware-in-the-loop tests run on a bench of two sticks joined over RF,
described by a `bench.toml` in the root (copy `bench.example.toml`). Each stick
entry names its USB serial number, chip family, the board it runs and, if it
has one, its debug probe. See [`test/README.md`](test/README.md) for how to
wire the bench (the RF path needs attenuators) and what each test covers.

You can get a stick's USB serial number once it runs the firmware:

```console
$ ls /dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_*
/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_291E95CA969699F2-if00
/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_291E95CA969699F2-if02
```

and a debug probe's selector with `probe-rs list`. A bench with only stick
one runs the one-board tests.

### Workflow

Most important operations in this repo have a Make helper.

There are BFT (Build-Flash-Test) targets that build each stick's firmware, flash
the stick(s), then run the tests. They are:

- `bft1` for the one-board tests
- `bft2` for all the two-board-tests
- `bft2-main` for the main two-board-tests
- `bft2-long` for the long-running two-board tests
- `bft2-linux` for the USB suspend test (Linux only)

The `test1`, `test2`, `test2-main`, `test2-long` and `test2-linux` targets run
the same tests on sticks that are already flashed. Every test target starts its
own GDS on stick one and stops it afterwards; `make gds` starts one with the
web UI for interactive use. Pass extra pytest arguments with `PT_ARGS`.

There are debugging targets `gdb1` and `gdb2` for starting a debugging session
on each board. Although probe-rs bug
[#3965](https://github.com/probe-rs/probe-rs/issues/3965) means that it's a
bit janky. And I know it seems like a funny decision to use a debugger with
two inconvenient bugs, but pyOCD and OpenOCD were far worse. Apparently you
need SEGGER or Lauterbach tools for a smooth experience.

If you want to access the RTT logging backend for more reliable logging under
race conditions, crashes, etc. then you can use `make attach1` and `make
attach2` to connect to those streams.

## GDS Notes

With the default LoRa settings (`SF8`, `125 kHz`, `CR 4/5`, no payload header;
`crates/grc-stick/src/config.rs`), the Semtech LoRa calculator reports about
`901.63 ms` time on air for a `252`-byte payload. So to be safe you should set
the packet cooldown to about 1 second.

Also note that GDS data writes can be split up by the GRC arbitrarily before
radio transmission, so a single host-side write is not guaranteed to map to a
single LoRa packet.

## Coding Agent Workflow

I have got it set up so that you can throw an agent at the project and develop
automatically. This is possible due to the hands-free flashing via the debug
probe.

Since I don't want to run an agent with full permissions on my personal
account, I made a new `agent` user and put it in the `dialout` group for
access to tty ports and `plugdev` for access to debug adapter.

## PR Guidance

If you're submitting a larger PR, try to follow good practices. I like
[Godot's PR rules and
guidelines](https://contributing.godotengine.org/en/latest/pull_requests/pull_request_guidelines.html),
especially the sections, "Contribute one change at a time" and "Explain your
contributions".
