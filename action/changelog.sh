#!/usr/bin/env bash
# Run `communique changelog check` and show its problems on the pull request.
#
# The description comes from whoever opened the pull request. Nothing of it may
# reach the log unescaped, because a line that starts with `::` is a command.
set -euo pipefail

args=(--json)
case "${INPUT_WARN_ONLY:-}" in
true) args+=(--warn-only) ;;
false | "") ;;
*)
  echo "::error::warn-only must be true or false, got: $INPUT_WARN_ONLY"
  exit 1
  ;;
esac

code=0
log=$(mktemp "${RUNNER_TEMP:-/tmp}/communique.XXXXXX")
result=$("$COMMUNIQUE" changelog check "${args[@]}" 2>"$log") || code=$?
if ! jq -e .status <<<"$result" >/dev/null 2>&1; then
  jq -Rrs '"::error::" + (gsub("%"; "%25") | gsub("\r"; "%0D") | gsub("\n"; "%0A"))' "$log"
  exit 1
fi

jq -r '
  def escape: gsub("%"; "%25") | gsub("\r"; "%0D") | gsub("\n"; "%0A");
  .problems[]
  | "::\(.level) title=Changelog::\(.message + (if .help then "\n\n" + .help else "" end) | escape)"
' <<<"$result"
jq -r '
  "### Changelog", "", .message, "",
  (.problems[] | "**\(.level):** \(.message)", "", (.help // empty), "")
' <<<"$result" >>"$GITHUB_STEP_SUMMARY"
# The JSON is a single line, so it can't add another output.
jq -r '"status=\(.status)"' <<<"$result" >>"$GITHUB_OUTPUT"
jq -c '.' <<<"$result" | sed 's/^/result=/' >>"$GITHUB_OUTPUT"
exit "$code"
