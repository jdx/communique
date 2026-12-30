#!/usr/bin/env bash
# Run `communique release $1` and turn its JSON into outputs.
set -euo pipefail

flag() {
  case "$2" in
  true) args+=("--$1") ;;
  false | "") ;;
  *)
    echo "::error::$1 must be true or false, got: $2"
    exit 1
    ;;
  esac
}

command=$1
args=(--json)
flag dry-run "${INPUT_DRY_RUN:-}"
case "$command" in
start)
  if [[ $GITHUB_TOKEN == "$BUILT_IN_TOKEN" ]]; then
    echo "::warning::GitHub starts no workflows for what the built-in token pushes, so the release gets no checks. Use a token of a GitHub App instead."
  fi
  flag replace "${INPUT_REPLACE:-}"
  if [[ -n ${INPUT_VERSION_COMMAND:-} ]]; then
    args+=(--version-command "$INPUT_VERSION_COMMAND")
  fi
  # A runner has no git identity. Keep one that an earlier step has set.
  if ! git config user.name >/dev/null; then
    export GIT_AUTHOR_NAME="github-actions[bot]" GIT_COMMITTER_NAME="github-actions[bot]"
  fi
  if ! git config user.email >/dev/null; then
    export GIT_AUTHOR_EMAIL="41898282+github-actions[bot]@users.noreply.github.com"
    export GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
  fi
  ;;
finish)
  tested=${INPUT_TESTED_COMMIT:-}
  # A run on the release branch has tested its own commit. On another branch,
  # the commit of the run says nothing about the release.
  if [[ -z $tested && ${GITHUB_REF:-} == refs/heads/release/* ]]; then
    tested=$GITHUB_SHA
  fi
  if [[ -n $tested ]]; then
    # The version input can name an older communique.
    help=$("$COMMUNIQUE" release finish --help)
    if [[ $help != *--tested-commit* ]]; then
      echo "::error::this communique is too old to check that only the tested commit is merged. Remove the version input, or set it to a version newer than 1.13.0"
      exit 1
    fi
    args+=(--tested-commit "$tested")
  fi
  if [[ -n ${INPUT_RELEASE:-} ]]; then
    args+=(-- "$INPUT_RELEASE")
  fi
  ;;
*)
  echo "::error::unknown command: $command"
  exit 1
  ;;
esac
# The version command must not see it.
unset BUILT_IN_TOKEN

result=$("$COMMUNIQUE" release "$command" "${args[@]}")
jq -r '
  to_entries[] | "\(.key | gsub("_"; "-"))=\(.value | tostring | gsub("[\r\n]"; " "))"
' <<<"$result" >>"$GITHUB_OUTPUT"
jq -r '"\(.status): \(.tag // "no release") \(.pull_request // "")"' <<<"$result" >>"$GITHUB_STEP_SUMMARY"
