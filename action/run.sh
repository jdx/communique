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

# A list of checksums, or the word none. An empty value more likely comes from a
# mistyped output of an earlier job, and would leave something out.
list() {
  case "$2" in
  none) args+=("--no-$1") ;;
  "")
    echo "::error::$1 is empty. Pass the list of checksums, or none"
    exit 1
    ;;
  *)
    # release-crates also names the version of cargo there.
    { grep -v '^#' || true; } <<<"$2" >"$dir/$1"
    args+=("--$1" "$dir/$1")
    ;;
  esac
}

notes() {
  if [[ -n ${NOTES_DIR:-} ]]; then
    args+=(--title "$(cat "$NOTES_DIR/title.txt")" --notes-file "$NOTES_DIR/notes.md")
  fi
}

# The version input can name an older communique.
needs() {
  local help
  help=$("$COMMUNIQUE" release "$command" --help)
  if [[ $help != *"$1"* ]]; then
    echo "::error::this communique is too old $2. Remove the version input, or set it to a version newer than $3"
    exit 1
  fi
}

command=$1
args=(--json)
flag dry-run "${INPUT_DRY_RUN:-}"
# The check before the real run is always a dry run. It still looks at the input,
# so that a mistyped one stops the action here.
if [[ ${CHECK_ONLY:-} == true && ${INPUT_DRY_RUN:-} != true ]]; then
  args+=(--dry-run)
fi
case "$command" in
start)
  if [[ $GITHUB_TOKEN == "$BUILT_IN_TOKEN" ]]; then
    echo "::warning::GitHub starts no workflows for what the built-in token pushes, so the release gets no checks. Use a token of a GitHub App instead."
  fi
  # Before the release exists, not after.
  if [[ -n ${INPUT_PUBLISH_WORKFLOW:-} && ! $INPUT_PUBLISH_WORKFLOW =~ ^[A-Za-z0-9_.][A-Za-z0-9_.-]*\.ya?ml$ ]]; then
    echo "::error::publish-workflow must be the name of a file in .github/workflows, got: $INPUT_PUBLISH_WORKFLOW"
    exit 1
  fi
  flag replace "${INPUT_REPLACE:-}"
  flag if-due "${INPUT_IF_DUE:-}"
  if [[ ${INPUT_IF_DUE:-} == true ]]; then
    needs --if-due "to know when a release is due" 1.15.0
  fi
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
stage)
  dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique-stage.XXXXXX")
  if [[ -z ${INPUT_FILES:-} || $INPUT_FILES == none ]]; then
    echo "::error::files is empty. Pass the list of checksums. A release without files needs no draft, release-publish makes it"
    exit 1
  fi
  list files "$INPUT_FILES"
  args+=(--dir "$FILES_DIR" --commit "$INPUT_COMMIT")
  if [[ -n ${PACKSLIP:-} ]]; then
    args+=(--packslip "$PACKSLIP")
  elif [[ ${INPUT_PACKSLIP:-} == false ]]; then
    args+=(--no-packslip)
  fi
  # Also before signing, so that a mistyped one stops the release in time.
  if [[ -n ${INPUT_SIGNER:-} && ${INPUT_PACKSLIP:-} != false ]]; then
    args+=(--signer "$INPUT_SIGNER")
  fi
  notes
  args+=(-- "$INPUT_BRANCH")
  ;;
publish)
  dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique-publish.XXXXXX")
  list crates "${INPUT_CRATES:-}"
  list files "${INPUT_FILES:-}"
  args+=(--commit "$INPUT_COMMIT")
  if [[ -n ${INPUT_SIGNER:-} ]]; then
    args+=(--signer "$INPUT_SIGNER")
  fi
  notes
  args+=(-- "$INPUT_BRANCH")
  ;;
finish)
  tested=${INPUT_TESTED_COMMIT:-}
  # A run on the release branch has tested its own commit. On another branch,
  # the commit of the run says nothing about the release.
  if [[ -z $tested && ${GITHUB_REF:-} == refs/heads/release/* ]]; then
    tested=$GITHUB_SHA
  fi
  if [[ -n $tested ]]; then
    needs --tested-commit "to check that only the tested commit is merged" 1.13.0
    args+=(--tested-commit "$tested")
  fi
  flag wait "${INPUT_WAIT:-}"
  if [[ ${INPUT_WAIT:-} == true ]]; then
    needs --wait-minutes "to wait for checks" 1.15.0
    args+=(--wait-minutes "${INPUT_WAIT_MINUTES:-30}")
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
# A value with several lines, such as a list of files, ends at a random word.
jq -r --arg end "end-$RANDOM$RANDOM$RANDOM" '
  to_entries[] | (.key | gsub("_"; "-")) as $key | (.value | tostring | gsub("\r"; " ")) as $value |
  if $value | contains("\n") then "\($key)<<\($end)\n\($value)\n\($end)" else "\($key)=\($value)" end
' <<<"$result" >>"$GITHUB_OUTPUT"
jq -r '"\(.status): \(.tag // "no release") \(.release_url // .pull_request // "")"' <<<"$result" >>"$GITHUB_STEP_SUMMARY"
