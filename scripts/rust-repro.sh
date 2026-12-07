#!/usr/bin/env bash
# Builds the v2 and v3 firmware twice, from two copies of the tree in different
# directories, and fails if the two binaries differ (architecture section 10).
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
version="${GRC_VERSION:-$(git -C "$root" rev-parse HEAD)}"
work="$(mktemp -d)"
trap '[ -n "${KEEP:-}" ] || rm -rf "$work"' EXIT
[ -z "${KEEP:-}" ] || echo "work: $work"

build() {
  local dir="$1"
  mkdir -p "$dir"
  dir="$(cd "$dir" && pwd -P)" # the canonical path is what rustc records
  git -C "$root" ls-files -z --cached --others --exclude-standard -- \
    Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml .cargo crates \
    | tar -C "$root" --null -T - -cf - | tar -C "$dir" -xf -
  # The checkout path and the cargo home must not end up in the binary.
  local cargo_home="${CARGO_HOME:-$HOME/.cargo}" sep=$'\x1f'
  local flags=(
    -Clink-arg=--nmagic -Clink-arg=-Tlink.x -Clink-arg=-Tdefmt.x
    "--remap-path-prefix=$dir=/src" "--remap-path-prefix=$cargo_home=/cargo"
  )
  (
    cd "$dir"
    GRC_VERSION="$version" \
      CARGO_ENCODED_RUSTFLAGS="$(IFS="$sep"; echo "${flags[*]}")" \
      cargo build --release --locked -p grc-board-v2 \
      --target thumbv8m.main-none-eabihf
    # One build per chip: the HALs' features cannot be unified in one run.
    GRC_VERSION="$version" \
      CARGO_ENCODED_RUSTFLAGS="$(IFS="$sep"; echo "${flags[*]}")" \
      cargo build --release --locked -p grc-board-v3 \
      --target thumbv8m.main-none-eabihf
  )
  local release="$dir/target/thumbv8m.main-none-eabihf/release"
  sha256sum "$release/grc-board-v2" "$release/grc-board-v3" \
    | cut -d' ' -f1
}

first="$(build "$work/one/checkout")"
second="$(build "$work/two/other-name")"
echo "build one: $first"
echo "build two: $second"
if [ "$first" != "$second" ]; then
  echo "rust-repro: the two builds differ" >&2
  exit 1
fi
echo "rust-repro: identical"
