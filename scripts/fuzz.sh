#!/usr/bin/env bash
# Runs every libFuzzer target in fuzz/fuzz_targets in parallel for the given
# number of seconds (default 60) under the flake's nightly dev shell.
#
#   scripts/fuzz.sh [seconds]
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fuzz_dir="$repo_root/fuzz"

usage() {
  echo "usage: $0 [seconds]" >&2
  exit 2
}

if [[ ${1:-} == --run ]]; then
  [[ $# -eq 2 ]] || usage
  seconds=$2
else
  [[ $# -le 1 ]] || usage
  seconds=${1:-60}
  if [[ ! $seconds =~ ^[1-9][0-9]*$ ]]; then
    echo "seconds must be a positive integer, got: $seconds" >&2
    exit 2
  fi
  exec nix develop "$repo_root#nightly" -c "$repo_root/scripts/fuzz.sh" --run "$seconds"
fi

if [[ ! $seconds =~ ^[1-9][0-9]*$ ]]; then
  echo "seconds must be a positive integer, got: $seconds" >&2
  exit 2
fi

targets=()
for path in "$fuzz_dir"/fuzz_targets/*.rs; do
  [[ -f $path ]] || continue
  targets+=("$(basename "$path" .rs)")
done
if [[ ${#targets[@]} -eq 0 ]]; then
  echo "no fuzz targets found in $fuzz_dir/fuzz_targets" >&2
  exit 1
fi

log_dir="$(mktemp -d)"
pids=()
# shellcheck disable=SC2329
cleanup() {
  if [[ ${#pids[@]} -gt 0 ]]; then
    kill "${pids[@]}" 2>/dev/null || true
  fi
  rm -rf "$log_dir"
}
trap cleanup EXIT

echo "fuzzing ${#targets[@]} targets in parallel for ${seconds}s: ${targets[*]}"
for target in "${targets[@]}"; do
  (
    cd "$fuzz_dir"
    cargo fuzz run "$target" -- -max_total_time="$seconds"
  ) >"$log_dir/$target.log" 2>&1 &
  pids+=("$!")
done

status=0
for i in "${!targets[@]}"; do
  target="${targets[$i]}"
  rc=0
  wait "${pids[$i]}" || rc=$?
  if [[ $rc -eq 0 ]]; then
    echo "=== [PASS] $target ==="
    tail -n 20 "$log_dir/$target.log"
  else
    echo "=== [FAIL] $target (exit $rc) ==="
    tail -n 100 "$log_dir/$target.log"
    status=1
  fi
done

exit "$status"
