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
matching `dictionary.json`. Two commands control radio settings:

- `SET_FREQ` sets the center frequency of the broadcast. It rejects a
  frequency outside the radio's band.
- `SET_SPREADING_FACTOR` picks SF7 or SF8. The stick boots at SF8 and does not
  remember the choice. Both ends of a link must use the same one.

<!-- markdownlint-disable MD013 -->

The v2.x Rust firmware implements a subset of the commands and telemetry from
the v1.x F Prime firmware. See
[issue #97](https://github.com/Open-Source-Space-Foundation/ground-radio-controller/issues/97)
for the control-port capabilities being restored.

<!-- markdownlint-enable MD013 -->

## Development

### Software Setup

The only prerequisites are [Nix](https://nixos.org/download/) with flakes
enabled (`experimental-features = nix-command flakes`) and, optionally,
[direnv](https://direnv.net/). The flake provides every tool: the
Rust toolchain, Python 3.14, uv, probe-rs, picotool, and the linters.
Nothing is downloaded outside Nix and the Python venv.

Enter the environment with `direnv allow` (uses `.envrc`) or `nix develop`.
The first entry creates `fprime-venv` and installs `requirements.txt`; it is
re-synced whenever the requirements change. The shell also installs the
pre-commit and commit-msg git hooks. Commit subjects, and PR titles, must be
[conventional commits](https://www.conventionalcommits.org/) such as
`fix: ...` or `feat(radio): ...`: every merge to `main` that is a `fix`,
`feat`, `perf` or breaking change is tagged `vX.Y.Z` and published as a GitHub
release with its firmware attached.

Build the firmware of a board with Nix, which gives its ELF and, on the
RP2350 boards, a UF2 (`CONTRIBUTING.md` has the other commands):

```sh
nix build .#firmware-v2    # or -v1, -v3, -v5e
```

To flash an RP2350 board, plug it in via USB, hold BOOTSEL, press RST, release
BOOTSEL, then copy the UF2 (`result/grc-board-v2.uf2`, or `<board>-rust.uf2`
from a release) onto the `RP2350` USB storage device that appeared on your PC.
With a debug probe, `make rust-run BOARD=v2` flashes the board and shows its
RTT log. The V3 (STM32U575) has no USB bootloader until firmware is on it, so
flash it over SWD (J22 or the STDC14 header):

```sh
probe-rs download --chip STM32U575VI --probe <selector> result/grc-board-v3.elf
```

### Remote Flashing (no buttons)

An RP2350 board that runs this firmware can reboot itself into the ROM USB
bootloader (BOOTSEL) on command, so a stick at a remote station can be
reflashed over SSH. It takes two commands, each carrying the last 8 hex
digits of the stick's USB serial number as its key (`0x969699F2` for
`291E95CA969699F2`):

1. `ReferenceDeployment.bootloaderTrigger.ARM_BOOTLOADER` opens a 30 s window.
2. `ReferenceDeployment.bootloaderTrigger.TRIGGER_BOOTLOADER` reboots into BOOTSEL.

`TRIGGER_BOOTLOADER` without a live arm, or either command with another
stick's key, is rejected with a warning event and disarms. A single stray or
replayed command can't drop the stick off the air, and a command sent to the
wrong stick's GDS does nothing. The stick stops receiving and transmitting
the moment it reboots, so never send them during a pass.

`scripts/remote-flash.sh` runs the whole sequence on the host the stick is
plugged into, Linux or macOS:

```sh
scripts/remote-flash.sh --serial 291E95CA969699F2 \
    --gds http://127.0.0.1:5051 --uf2 proves_radio_stick_v2-rust.uf2
```

It refuses to start while any process holds the stick's data port open,
since that usually means a pass, and refuses a UF2 that lacks this feature,
since the next update would then need hands on the stick.
`--allow-busy` and `--allow-any-image` skip those checks. A pass that is
armed but has not opened the data port yet is not detected, so check the
station's schedule first.

Then it sends both commands through the GDS at `--gds` (the web address of
the GDS on this stick's control port), waits for the stick in
BOOTSEL under the same serial number, flashes, verifies and boots the new
image with `picotool`, and waits for the control port to come back.

That GDS must load a dictionary that has the two commands, and the stick must
already run firmware that has them, so the first update to this firmware
still needs BOOTSEL by hand or a debug probe.

With `--enter-only` the script stops in BOOTSEL; from there
`picotool reboot --ser <serial>` boots the old image again. The host needs
`curl`, `python3`, `lsof` or `fuser`, and `picotool` 2.x (Homebrew packages
it; older distro packages are 1.x, which can't target a serial number). On
Linux it also needs picotool's udev rules or root. The Radio Stick
V3 (STM32U575) answers `TRIGGER_BOOTLOADER` with `BootloaderUnsupported` for
now.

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
| Ground Radio Controller (V1) | `.#firmware-v1` | `proves_radio_stick_v1-rust.*` | RP2350A | SX1276 |
| PROVES Radio Stick V2 | `.#firmware-v2` | `proves_radio_stick_v2-rust.*` | RP2350A | SX1268 (E22-400M30S) |
| PROVES Radio Stick V3 | `.#firmware-v3` | `proves_radio_stick_v3-rust.elf` | STM32U575 | SX1268 (E22-400M30S) |
| PROVES Flight Control Board v5e | `.#firmware-v5e` | `proves_flight_control_board_v5e-rust.*` | RP2350A | SX1268 (E22-400M30S) |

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
