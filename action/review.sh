#!/usr/bin/env bash
# Look for malware in the changes since the last release. The report never goes
# into the log or the summary, which are public in public repositories.
#   review.sh check   look at the inputs, before anything is checked out
#   review.sh run
set -euo pipefail

fail() {
  echo "::error::$1"
  exit 1
}

if [[ $1 == check ]]; then
  # A branch or a tag could move between the jobs of a release.
  [[ $INPUT_COMMIT =~ ^[0-9a-f]{40}$ ]] || fail "commit must be a full commit hash, got: $INPUT_COMMIT"
  subscription=false
  for way in ${INPUT_CLAUDE//,/ }; do
    case $way in
    api) ;;
    subscription) subscription=true ;;
    *) fail "claude must be api, subscription, or both separated by a comma, got: $INPUT_CLAUDE" ;;
    esac
  done
  echo "subscription=$subscription" >>"$GITHUB_OUTPUT"
  exit
fi

if [[ -n ${CLAUDE_DIR:-} ]]; then
  export PATH="$CLAUDE_DIR:$PATH" DISABLE_AUTOUPDATER=1
fi
dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique-review.XXXXXX")
echo "path=$dir/report.json" >>"$GITHUB_OUTPUT"

args=(--output "$dir/report.json" --claude "$INPUT_CLAUDE")
[[ -z ${INPUT_SITE:-} ]] || args+=(--site "$INPUT_SITE")
[[ -z ${INPUT_BASE:-} ]] || args+=("--base=$INPUT_BASE")
[[ -z ${INPUT_MODEL:-} ]] || args+=("--model=$INPUT_MODEL")
[[ -z ${INPUT_MAX_COST:-} ]] || args+=("--max-cost=$INPUT_MAX_COST")
"$COMMUNIQUE" review "${args[@]}" -- "$INPUT_COMMIT"
