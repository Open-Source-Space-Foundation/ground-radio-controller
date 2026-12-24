# Contributing to the Rust workspace

This covers `crates/`, the firmware. For the hardware tests see `AGENTS.md`
and `test/README.md`. The design is in `research/rust-spike/`.

## Setup

Tooling and git hooks (`git-hooks.nix`) come from the Nix flake. Run
`direnv allow` or `nix develop`. The shell has the pinned toolchain
(`rust-toolchain.toml`), the cargo tools, and installs the `pre-commit` and
`commit-msg` hooks.

## Commands

- `make rust-check`: `cargo fmt --check`, clippy with `-Dwarnings`, and
  rustdoc with `-Dwarnings`.
- `make rust-test`: nextest and doctests on the host. `grc-board` runs on its
  own, against the fake radio.
- `make rust-build`: build the firmware of every stick (the commit hash is
  its version).
- `make rust-repro`: build each stick's firmware a second time with Nix and
  compare.
- `nix flake check`: the same checks as CI, in the Nix sandbox.
- `make fmt`: all `git-hooks.nix` hooks, including `rustfmt` and `taplo`.

`cargo build` on a host builds the portable crates only. The board crates
build for the sticks: `make rust-build` builds the v1, v2, v3 and v5e, or
`make rust-run BOARD=v2` (or `v1`, `v3`, `v5e`) to flash a stick on a probe
and show RTT.
`crates/boards.toml` holds what the tooling knows about each board: its crate,
its probe-rs chip and whether it has a UF2 image. Build one board crate per
cargo run: the RP2350 and STM32 HALs set different interrupt priority
features, and cargo would unify them.

## Rules

- **Supported compiler.** `rust-version` in `Cargo.toml` is the lowest
  compiler the portable crates build with. CI checks it. The firmware builds
  with the pinned toolchain.
- **Lints.** Shared lints, including panic-prevention rules (`unwrap_used`,
  `expect_used`, `panic`, `indexing_slicing`, with test exemptions in
  `clippy.toml`), are in `[workspace.lints]`. The portable crates
  (`grc-ccsds`, `grc-fprime`, `grc-stick`) also forbid `unsafe` and deny
  unchecked arithmetic and truncating casts in `lib.rs`, because input must
  never panic. Do not allow a lint to get past a failure; fix the code or name
  the rule and the reason in a comment at the site.
- **Nightly.** A pinned nightly runs Miri and `cargo-fuzz`. It never builds the
  firmware.
  It comes from the flake's `nightly` dev shell, not from rustup:
  `make rust-miri` runs the tests under Miri, `make rust-fuzz` runs each fuzz
  target (`FUZZ_SECONDS`, default 60), and `make rust-kani` runs the Kani
  proofs (Kani comes from the flake too).
  `make rust-no-panic` links the detector, the CRC and the command decoder
  with `#[no_panic]`; the build fails if a panic path remains.
- **Dependencies.** Add versions in `[workspace.dependencies]`, then inherit
  them with `.workspace = true`. `cargo deny check` and `cargo machete` must
  pass.
- **Commits.** Conventional commit subjects, as for the rest of the repo.

## Release notes

The CI release job publishes tags and release notes from conventional commit
messages through `semantic-release` using `.releaserc.json`. Include the
warning below at the top of v2.x GitHub release notes while operators are
upgrading from v1.x.

<!-- markdownlint-disable MD013 -->

```markdown
> [!WARNING]
> **Update the whole control stack when you upgrade from v1.x to v2.x.**
> The v2.x Rust firmware is not compatible with the v1.x F Prime GDS
> dictionary or with tools written against that dictionary. Flash the stick
> firmware from this release, update the GDS dictionary, and update any
> scripts or station software that command the stick over the control port.
> Load `dictionary.json` attached to this release, or
> `crates/grc-fprime/dictionary.json` if you build from source. The stick
> rejects unsupported commands from a v1.x dictionary and emits
> `CdhCore.cmdDisp.InvalidCommand`. See
> [issue #97](https://github.com/Open-Source-Space-Foundation/ground-radio-controller/issues/97)
> for the control-port capabilities being restored.
```

<!-- markdownlint-enable MD013 -->
