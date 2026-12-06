# Changelog

Changes to the Rust workspace (`crates/`) are listed here. The F Prime and
Zephyr firmware is versioned by its commit hash and releases.

## Unreleased

### Added

- Cargo workspace with the crates `grc-ccsds`, `grc-fprime`, `grc-stick`,
  `grc-radio` and `grc-board-v2`, pinned to Rust 1.96.0 (step 2 of the
  implementation plan in `research/rust-spike`).
- Nix flake outputs for the Rust build: `nix flake check` and
  `nix build .#grc-board-v2`.
- CI jobs for formatting, lints, tests, Miri, the `no_std` build, the
  reproducibility check and `cargo-deny`.
