#!/usr/bin/env bash
# Builds the firmware of every stick twice, from two copies of the tree in different
# directories, and fails if the two binaries differ (architecture section 10).
set -euo pipefail

# The board crates, one cargo run each: the HALs' features cannot be unified.
boards=(grc-board-v1 grc-board-v2 grc-board-v3 grc-board-v5e)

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
    for board in "${boards[@]}"; do
      GRC_VERSION="$version" \
        CARGO_ENCODED_RUSTFLAGS="$(IFS="$sep"; echo "${flags[*]}")" \
        cargo build --release --locked -p "$board" \
        --target thumbv8m.main-none-eabihf
    done
  )
  local release="$dir/target/thumbv8m.main-none-eabihf/release"
  (cd "$release" && sha256sum "${boards[@]}") | cut -d' ' -f1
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
