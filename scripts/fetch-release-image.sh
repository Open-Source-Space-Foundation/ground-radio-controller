#!/usr/bin/env bash
# Downloads a board's Rust firmware from the latest GitHub release into a
# directory: <name>-rust.elf, <name>-rust.uf2 (RP2350 boards) and
# dictionary.json. `test/bench.py install` puts it where the bench looks. CI
# flashes it onto the peer of the stick under test, so a failure points at the
# change and not at both ends of the link.
#
#   scripts/fetch-release-image.sh <name> <directory>
#
# Needs GH_TOKEN and GITHUB_REPOSITORY, as CI sets them. It fails when the
# latest release has no Rust image for the board.
set -euo pipefail

if [[ $# -ne 2 || ! $1 =~ ^[A-Za-z0-9_.-]+$ ]]; then
  echo "usage: $0 <name> <directory>, a board name such as proves_radio_stick_v2" >&2
  exit 2
fi
name=$1
dir=$2
repo=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must name the repository}

mkdir -p "$dir"
gh release download --repo "$repo" --clobber --dir "$dir" \
  --pattern "$name-rust.elf" \
  --pattern "$name-rust.uf2" \
  --pattern "$name-factory.bin" \
  --pattern "$name-factory.uf2" \
  --pattern "$name-rust.dfu.bin" \
  --pattern dictionary.json
if [[ ! -f $dir/$name-rust.elf || ! -f $dir/dictionary.json ]]; then
  echo "the latest release has no Rust image for $name" >&2
  exit 1
fi
echo "$name-rust from release $(gh release view --repo "$repo" --json tagName --jq .tagName)"
