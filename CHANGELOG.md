# Changelog

Changes to the Rust workspace (`crates/`) are listed here. The F Prime and
Zephyr firmware is versioned by its commit hash and releases.

## Unreleased

### Fixed

- `make rust-repro` and CI now check reproducibility with `nix build
  --rebuild` instead of cargo outside Nix, and `scripts/rust-repro.sh` is
  gone. The firmware build remaps its build directory, because on a Mac it
  differed per build and ended up in the debug info. The `firmware` job no
  longer repeats `nix flake check` (now in `basics`, in place of the plain
  cargo checks) or builds v2 and v3 again for `cargo size`.
- CI found four faults. The root workspace now excludes `lib/`, because
  cargo took the F Prime Wasm sequencer for a member and broke the Zephyr
  builds. `rust-version` is 1.88, which the let chains need. `serde_json` is
  1.0.157, past two advisories. `deny.toml` lists the three unmaintained
  notices that have no fix, each with its reason. `cargo size` names its
  binary.
- A `SET_FREQ` that timed out could have its late reply taken as the next
  `SET_FREQ`'s answer; replies now carry the command's sequence number.
- A `SET_FREQ` that timed out was still run when the radio reached it; the
  command now carries its deadline and the radio refuses it once it has passed.

- A `SET_FREQ` that finished after its deadline, or whose RX start failed,
  left the radio on the new carrier although the operator was told it failed;
  the radio now returns to the last carrier it reported as set, and a restore
  that fails is retried before RX restarts.
- A failed packet read was dropped silently and could leave the radio task
  spinning on a stuck interrupt line; it now reports `ConfigurationFailed` and
  restarts RX (ten reads in a row that fail reset the stick, even when RX
  restarts), and the SX126x driver clears pending events when RX starts.
  Driver errors the task acted on are logged.
- A frame could be sent on the refused `SET_FREQ` carrier when putting the
  radio back failed; a frame now waits for the carrier to be put back, and is
  dropped as a failed send if that fails again. The carrier a failed
  `SET_FREQ` returns to is the one the board configured the radio for, which
  the board now passes to the radio task.
- A radio that stayed in FSK mode after init reported success; the SX1276 now
  enters sleep first and reads the mode back. A failed interrupt pin is
  returned by `Radio::irq` and counted like a failed read, not ignored.
- Failed reads that were far apart added up and reset the stick; any read of
  the chip that works now clears the count.
- Events drained for the bootloader reset were timed on another clock than the
  rest of their frame, and a `SET_FREQ`'s deadline was worked out twice; both
  now take one value.
- `nix flake check` and the nightly coverage and mutation jobs skipped the
  `grc-board` tests; they now run them. The crates left out of a plain cargo
  run are named once, in `default-members`. `make rust-repro` builds every
  board. The CPU-idle measure counts only the executor's `wfe`, not its poll
  loop. A `bench.toml` build naming no known board is a clear error, not a
  `KeyError`.
- The `rust-nextest-board` flake check failed on a Mac ("Too many sections"):
  the release profile's fat LTO puts every defmt string of the test binary in
  one object, past the 255 sections macOS allows. The `grc-board` checks now
  use the debug profile, as `make rust-test` does.
- The bootloader drain stopped at the first telemetry report and could leave
  `EnteringBootloader` out of the last frame.
- The SX1276 driver wrote 0x03 to `RegDetectOptimize` without programming the
  intermediate frequency; it now applies the errata 2.3 workaround (automatic
  IF off, `RegIfFreq` 0x4000). It also uses the right RSSI offset above
  525 MHz, treats 525 MHz as the low band, waits 20 s for TX done, and the v1
  pulls DIO0 down. Its RSSI and SNR now follow Semtech's driver (the 1/16
  slope, the SNR rounded to the nearest dB), as Zephyr reports them.

### Added

- `grc-board` host tests against the fake radio, `ChipId`, `LoraPhy`, a
  `Board` value, and `fault_handlers!`, `version!` and `board_tasks!` macros.
  `crates/boards.toml` and `make rust-run BOARD=v1|v2|v3|v5e`.
- `grc-board-v3`, the v3 stick firmware (STM32U575, SX1268): the same tasks
  and portable crates as the v2, on `embassy-stm32`. `grc-board` holds what
  the boards share (the tasks, the USB identity, the `tracing`
  subscriber). The v3 reports `BootloaderUnsupported` for a bootloader
  trigger, as the Zephyr v3 does. `nix build .#firmware-v3` (and
  `-v3-sf8`), and a `rust-v3` bench build.
- `grc-rp2350`: the watchdog reset, BOOTSEL reboot, USB interrupt, chip
  identity, image block, fault handlers, USB tasks and `memory.x` the three
  RP2350 board crates share.
- `grc-board-v5e` (the flight control board v5e as a ground station: the v2's
  SX126x driver on its own pins and a 10 ms TCXO start) and `grc-board-v1`
  (the v1 stick: an SX1276, with a new `grc_radio::sx127x` driver and the
  `hope_rf` module settings). `nix build .#firmware-v1` and `-v5e` (and
  `-sf8`). Neither is run on hardware yet; the pins come from the Zephyr board
  definitions and the 433 MHz range of the v1's module is unconfirmed.

- Cargo workspace with the crates `grc-ccsds`, `grc-fprime`, `grc-stick`,
  `grc-radio` and `grc-board-v2`, pinned to Rust 1.96.0 (step 2 of the
  implementation plan in `research/rust-spike`).
- Nix flake outputs for the Rust build: `nix flake check` and
  `nix build .#grc-board-v2`.
- `grc-board-v2` bring-up: the version over RTT and in flash, a `tracing`
  subscriber over `defmt-rtt`, a panic and hard fault handler that reset, the
  stack limit, and the two CDC ACM ports with the Zephyr stick's identity.
- `nix build .#firmware-v2` builds the ELF and UF2, and `test/bench.py` builds
  a `rust-*` bench build with it.
- CI jobs for formatting, lints, tests, Miri, the `no_std` build, the
  reproducibility check and `cargo-deny`.
