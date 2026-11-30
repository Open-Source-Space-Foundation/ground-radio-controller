#!/usr/bin/env bash
# Downloads a board's image from the latest ci run on main that passed, into
# hil-images/build-artifacts-<build>/, where test/bench.py looks for it. CI
# flashes it onto the peer of the stick under test.
#
#   scripts/fetch-main-image.sh <build>
#
# Needs GH_TOKEN (with actions: read) and GITHUB_REPOSITORY, as CI sets them.
set -euo pipefail

if [[ $# -ne 1 || ! $1 =~ ^[A-Za-z0-9_.-]+$ ]]; then
  echo "usage: $0 <build>, a CI build name such as proves_radio_stick_v2" >&2
  exit 2
fi
build=$1
repo=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must name the repository}

run_id="$(gh run list --repo "$repo" --workflow ci.yaml --branch main --event push \
  --status success --limit 1 --json databaseId --jq '.[].databaseId')"
if [[ -z $run_id ]]; then
  echo "no ci run on main has passed, so there is no image for the peer" >&2
  exit 1
fi

dir="hil-images/build-artifacts-$build"
rm -rf "$dir"
gh run download "$run_id" --repo "$repo" --name "build-artifacts-$build" --dir "$dir"
echo "build-artifacts-$build from run $run_id"
