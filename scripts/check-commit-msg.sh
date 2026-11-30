#!/usr/bin/env bash
# Rejects a commit message whose subject is not a conventional commit, the
# format the release job reads: type(scope)!: subject.
#
#   scripts/check-commit-msg.sh <message-file>
#
# Runs as the commit-msg hook (see .pre-commit-config.yaml). The types are the
# same set the pr-title workflow accepts.
set -euo pipefail

if [[ $# -ne 1 || ! -f $1 ]]; then
  echo "usage: $0 <commit-message-file>" >&2
  exit 2
fi

subject="$(grep -v '^#' "$1" | head -n 1)"

# Git writes these itself, and a squash merge or rebase rewrites them.
if [[ $subject =~ ^(Merge|Revert\ \"|fixup!|squash!|amend!) ]]; then
  exit 0
fi

types='feat|fix|perf|revert|docs|style|refactor|test|build|ci|chore'
if [[ ! $subject =~ ^($types)(\([^\)]+\))?!?:\ .+ ]]; then
  echo "commit subject is not a conventional commit: $subject" >&2
  echo "expected: <type>(<scope>)<!>: <subject>, with type one of: ${types//|/, }" >&2
  exit 1
fi
