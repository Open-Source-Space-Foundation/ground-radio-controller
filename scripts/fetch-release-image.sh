#!/usr/bin/env bash
# Downloads a board's Rust firmware from the latest GitHub release into
# hil-images/build-artifacts-<build>/, under the names test/bench.py looks for
# (zephyr.elf, zephyr.uf2 and the dictionary). CI flashes it onto the peer of
# the stick under test, so a failure points at the change and not at both ends
# of the link.
#
#   scripts/fetch-release-image.sh <build>
#
# Needs GH_TOKEN and GITHUB_REPOSITORY, as CI sets them. It fails when the
# latest release has no Rust image for the board.
set -euo pipefail

if [[ $# -ne 1 || ! $1 =~ ^[A-Za-z0-9_.-]+$ ]]; then
  echo "usage: $0 <build>, a board name such as proves_radio_stick_v2" >&2
  exit 2
fi
build=$1
repo=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must name the repository}

dir="hil-images/build-artifacts-$build"
download="$(mktemp -d)"
trap 'rm -rf "$download"' EXIT

# The release job names the files <build>-rust.elf and <build>-rust.uf2, and
# adds dictionary.json (the same for every board).
gh release download --repo "$repo" \
  --pattern "$build-rust.elf" --pattern "$build-rust.uf2" \
  --pattern dictionary.json --dir "$download"
if [[ ! -f $download/$build-rust.elf || ! -f $download/dictionary.json ]]; then
  echo "the latest release has no Rust image for $build" >&2
  exit 1
fi

rm -rf "$dir"
dictionary="$dir/zephyr/fprime-zephyr-deployment/dict/ReferenceDeploymentTopologyDictionary.json"
mkdir -p "$(dirname "$dictionary")"
cp "$download/$build-rust.elf" "$dir/zephyr.elf"
if [[ -f $download/$build-rust.uf2 ]]; then
  cp "$download/$build-rust.uf2" "$dir/zephyr.uf2"
fi
cp "$download/dictionary.json" "$dictionary"
echo "build-artifacts-$build from release $(gh release view --repo "$repo" --json tagName --jq .tagName)"
