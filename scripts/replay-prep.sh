#!/usr/bin/env bash
# Prepares the git-history replay that tests/replay.rs runs (design: "Core invariant:
# incremental equals full rebuild"). Dev-only, on a corpus checkout you pinned yourself:
# flowmap itself never runs git.
#
#   scripts/replay-prep.sh <corpus checkout> <out dir> [commits, default 50]
#
# Writes <out>/base, a worktree at HEAD~<commits> whose node_modules folders link to the
# checkout's, and <out>/steps/NNN/{changes.txt,files/...}: each first-parent commit up to
# HEAD as the files it adds (A), modifies (M) and deletes (D), renames split in two.
set -euo pipefail
corpus=$(cd "$1" && pwd)
out=$2
n=${3:-50}
mkdir -p "$out"
out=$(cd "$out" && pwd)
git -C "$corpus" worktree remove --force "$out/base" 2>/dev/null || true
rm -rf "$out/base" "$out/steps"
git -C "$corpus" worktree add --detach "$out/base" "HEAD~$n" >/dev/null
# Dependencies as the checkout has them installed (pnpm install --ignore-scripts).
(cd "$corpus" && find . -name node_modules -type d -prune -not -path '*/node_modules/*/*') |
  while read -r d; do
    [ -e "$out/base/$d" ] || { mkdir -p "$(dirname "$out/base/$d")"; ln -s "$corpus/$d" "$out/base/$d"; }
  done
i=0
for c in $(git -C "$corpus" rev-list --reverse --first-parent "HEAD~$n..HEAD"); do
  i=$((i + 1))
  step=$(printf '%s/steps/%03d' "$out" "$i")
  mkdir -p "$step/files"
  git -C "$corpus" diff --no-renames --name-status "$c^" "$c" >"$step/changes.txt"
  echo "$c" >"$step/commit"
  while IFS=$'\t' read -r kind path; do
    [ "$kind" = D ] && continue
    mkdir -p "$step/files/$(dirname "$path")"
    git -C "$corpus" show "$c:$path" >"$step/files/$path"
  done <"$step/changes.txt"
done
echo "$i steps in $out"
