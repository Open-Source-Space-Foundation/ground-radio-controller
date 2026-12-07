# Changelog

Changes to the Rust workspace (`crates/`) are listed here. The F Prime and
Zephyr firmware is versioned by its commit hash and releases.

## Unreleased

### Fixed

- A `SET_FREQ` that timed out could have its late reply taken as the next
  `SET_FREQ`'s answer; replies now carry the command's sequence number.
- A `SET_FREQ` that timed out was still run when the radio reached it; the
  command now carries its deadline and the radio refuses it once it has passed.

### Added

- `grc-board` host tests against the fake radio, `ChipId`, `LoraPhy`, a
  `Board` value, and `fault_handlers!`, `version!` and `board_tasks!` macros.
  `crates/boards.toml` and `make rust-run BOARD=v2|v3`.
- `grc-board-v3`, the v3 stick firmware (STM32U575, SX1262): the same tasks
  and portable crates as the v2, on `embassy-stm32`. `grc-board` holds what
  the two boards share (the tasks, the USB identity, the `tracing`
  subscriber). The v3 reports `BootloaderUnsupported` for a bootloader
  trigger, as the Zephyr v3 does. `nix build .#firmware-v3` (and
  `-v3-sf8`), and a `rust-v3` bench build.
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
