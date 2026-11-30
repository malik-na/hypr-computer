#!/usr/bin/env bash
# The release gate (#36): passes only if commit SHA has a passing live run on every Hyprland
# version in tests/live/required, as recorded by tests/live/record.sh: a GitHub commit status
# "live suite (Hyprland <version>)" whose latest state is success.
#
#   tests/live/gate.sh SHA
#
# Env: HC_LIVE_REPO (owner/name; default: gh's repo for this checkout). Needs gh, logged in.
# Exits 0 if the gate passes, 1 if it doesn't (saying what is missing), 2 if it can't tell.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sha=${1:?usage: tests/live/gate.sh SHA}
command -v gh >/dev/null || { echo "the live gate needs the GitHub CLI (gh), logged in" >&2; exit 2; }
repo=${HC_LIVE_REPO:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)} || { echo "can't tell the GitHub repo" >&2; exit 2; }
# The latest state of each status context of the commit, one "context<TAB>state" per line.
states=$(gh api "repos/$repo/commits/$sha/status" --jq '.statuses[] | "\(.context)\t\(.state)"') \
  || { echo "can't read the commit statuses of ${sha:0:12}" >&2; exit 2; }
missing=()
while IFS= read -r version; do
  version=${version%%#*}; version=${version//[[:space:]]/}
  [ -n "$version" ] || continue
  context="live suite (Hyprland $version)"
  state=$(printf '%s\n' "$states" | awk -F'\t' -v c="$context" '$1 == c { print $2; exit }')
  if [ "$state" = success ]; then echo "ok: $context"; else missing+=("$context: ${state:-no run}"); fi
done < "$here/required"
if [ ${#missing[@]} -gt 0 ]; then
  echo "${sha:0:12} has no passing live run for:"
  printf '  %s\n' "${missing[@]}"
  echo "Run tests/live/run.sh on each machine at this commit, and record each summary with tests/live/record.sh."
  exit 1
fi
echo "the live gate passes for ${sha:0:12}"
