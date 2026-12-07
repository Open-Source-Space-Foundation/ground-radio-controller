#!/usr/bin/env bash
# Writes crates/grc-fprime/dictionary.json from the FPP model in this
# directory: the dictionary the GDS loads and the Rust firmware's ids come
# from. Needs fpp-to-dict (`nix develop` has it). Run it after editing a .fpp
# file; the pre-commit hook does, and a commit with a stale dictionary fails.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT

fpp-to-dict --directory "$out" \
  --imports "$here/Framework.fpp,$here/Components.fpp" \
  "$here/Topology.fpp"
cp "$out/ReferenceDeploymentTopologyDictionary.json" \
  "$here/../crates/grc-fprime/dictionary.json"
