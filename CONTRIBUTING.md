# Contributing to the Rust workspace

This covers `crates/`. For the F Prime and Zephyr firmware see `AGENTS.md` and
`test/README.md`. The design is in `research/rust-spike/`.

## Setup

Tooling comes from the Nix flake. Run `direnv allow` or `nix develop`. The
shell has the pinned toolchain (`rust-toolchain.toml`) and the cargo tools.

## Commands

- `make rust-check`: `cargo fmt --check`, clippy with `-Dwarnings`, and
  rustdoc with `-Dwarnings`.
- `make rust-test`: nextest and doctests on the host.
- `make rust-build`: build the v2 firmware (the commit hash is its version).
- `make rust-repro`: build twice in different directories and compare.
- `nix flake check`: the same checks as CI, in the Nix sandbox.
- `make fmt`: all hooks, including `cargo fmt` and `taplo`.

`cargo build` on a host builds the portable crates only. The board crate
builds for the stick: `make rust-build`, or
`cargo run --release -p grc-board-v2 --target thumbv8m.main-none-eabihf` to
flash a stick on a probe and show RTT.

## Rules

- **Supported compiler.** `rust-version` in `Cargo.toml` is the lowest
  compiler the portable crates build with. CI checks it. The firmware builds
  with the pinned toolchain.
- **Lints.** Shared lints are in `[workspace.lints]`. The portable crates
  (`grc-ccsds`, `grc-fprime`, `grc-stick`) also forbid `unsafe` and deny
  panicking code in `lib.rs`, because input must never panic. Do not allow a
  lint to get past a failure; fix the code or name the rule and the reason in
  a comment at the site.
- **Nightly.** A pinned nightly runs Miri and `cargo-fuzz`. It never builds the
  firmware.
  `cargo +nightly miri test -p grc-ccsds -p grc-fprime -p grc-stick` runs the
  portable tests under Miri. `cd fuzz && cargo +nightly fuzz run tc_detector`
  (or `decode_command`) runs a fuzz target. `cargo kani -p grc-stick` runs the
  Kani proofs; Kani comes from the flake.
  `make rust-no-panic` links the detector, the CRC and the command decoder
  with `#[no_panic]`; the build fails if a panic path remains.
- **Dependencies.** Add versions in `[workspace.dependencies]`, then inherit
  them with `.workspace = true`. `cargo deny check` and `cargo machete` must
  pass.
- **Commits.** Conventional commit subjects, as for the rest of the repo.
