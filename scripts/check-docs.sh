#!/usr/bin/env bash
# Two rules of AGENTS.md, "Where documents go", for the commits between a base and a head:
# docs/vision.md changes in a commit of its own, and entries of docs/decisions.md are never edited.
# Usage: scripts/check-docs.sh [<base> [<head>]], by default origin/main and HEAD.
set -euo pipefail

base=${1:-origin/main}
head=${2:-HEAD}
failed=0

commits=$(git rev-list --no-merges "$base..$head")
for commit in $commits; do
  files=$(git diff-tree --root --no-commit-id --name-only -r "$commit")
  if grep -qx 'docs/vision.md' <<<"$files" && [ "$(wc -l <<<"$files")" -gt 1 ]; then
    echo "$(git show -s --format='%h %s' "$commit"): changes docs/vision.md together with other files"
    failed=1
  fi
done

removed=$(git diff --numstat "$base...$head" -- docs/decisions.md | cut -f2)
if [ "${removed:-0}" != 0 ]; then
  echo "docs/decisions.md: $removed lines of earlier entries changed or removed; add a dated entry that revises them"
  failed=1
fi

exit "$failed"
