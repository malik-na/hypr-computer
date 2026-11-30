#!/usr/bin/env bash
# Records a live run (#36) for the release gate: reads the `summary` that tests/live/run.sh wrote
# and sets the commit status "live suite (<machine>)" on the commit it ran at, with the run's
# Hyprland version in its description: success only for a whole, clean, passing run; failure
# otherwise.
#
#   HC_LIVE_MACHINE=<label> tests/live/record.sh SUMMARY
#
# Run it where gh is logged in (the summary is copied there from the test machine). Env:
# HC_LIVE_MACHINE (required: the label of the machine the run was on, as in tests/live/required);
# HC_LIVE_REPO (owner/name; default: gh's repo for this checkout). The summary is only read,
# never run.
set -uo pipefail
file=${1:?usage: HC_LIVE_MACHINE=<label> tests/live/record.sh SUMMARY}
machine=${HC_LIVE_MACHINE:-}
[ -n "$machine" ] || { echo "set HC_LIVE_MACHINE to the label of the machine the run was on (see tests/live/required)" >&2; exit 2; }
[[ $machine =~ ^[A-Za-z0-9._-]+$ ]] || { echo "HC_LIVE_MACHINE must be letters, digits, '.', '_' or '-'" >&2; exit 2; }
[ -f "$file" ] || { echo "no summary at $file" >&2; exit 2; }
get() { sed -n "s/^$1=\\(.*\\)\$/\\1/p" "$file" | head -n1; }
[ "$(get suite)" = hypr-computer-live ] || { echo "$file isn't a live suite summary" >&2; exit 2; }
commit=$(get commit)
[[ $commit =~ ^[0-9a-f]{40}$ ]] || { echo "the summary has no commit" >&2; exit 2; }
version=$(get hyprland | sed -n 's/^\([0-9][0-9]*\.[0-9][0-9]*\(\.[0-9][0-9]*\)\{0,1\}\).*/\1/p')
[ -n "$version" ] || { echo "the summary has no Hyprland version" >&2; exit 2; }
passed=$(get passed | tr -cd 0-9) scenarios=$(get scenarios | tr -cd 0-9)
claude=$(get claude | tr -cd '0-9A-Za-z.+-') arch=$(get arch | tr -cd '0-9A-Za-z_-')
state=failure why=""
if [ "$(get result)" != pass ]; then why="failed"
elif [ "$(get clean)" != yes ]; then why="not a clean checkout"
elif [ "$(get filtered)" != no ]; then why="only some scenarios ran"
else state=success; fi
description="${passed:-0}/${scenarios:-0} scenarios passed${why:+, $why}; Hyprland $version, Claude Code ${claude:-?}, ${arch:-?}"
command -v gh >/dev/null || { echo "recording needs the GitHub CLI (gh), logged in" >&2; exit 2; }
repo=${HC_LIVE_REPO:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)} || exit 2
context="live suite ($machine)"
gh api -X POST "repos/$repo/statuses/$commit" -f state="$state" -f context="$context" \
  -f description="${description:0:140}" >/dev/null || { echo "can't set the status" >&2; exit 2; }
echo "recorded on ${commit:0:12}: $context: $state ($description)"
