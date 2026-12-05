---
status: proposed
---
# Cargo workspace, built through Nix

The Rust code is a Cargo workspace of small crates, with the portable logic in
`no_std` crates that run on the host. The flake pins the toolchain from `rust-
toolchain.toml` and builds the firmware with `crane`, so `nix build` and CI
produce the same binary. Plain `cargo` stays usable for development.
Considered: a Nix-only build (poor editor and tool support) and Cargo only (no
byte-identical builds).
