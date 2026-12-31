#!/usr/bin/env bash
# Test run.sh with a stand-in for communique that shows its arguments.
set -euo pipefail
cd "$(dirname "$0")"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
if [[ $* == "release finish --help" ]]; then
  echo "${STUB_HELP:---tested-commit}"
  exit
fi
printf '[%s]' "$@" >"$ARGS_FILE"
[[ -z ${BUILT_IN_TOKEN:-} ]] || exit 9
echo '{"status":"started","version":"1.3.0","tag":"v1.3.0","pull_request":"https://example.com/1","merge_commit":"abc"}'
exit "${STUB_EXIT:-0}"
STUB
chmod +x "$dir/communique"

run() {
  local command=$1
  shift
  : >"$dir/output"
  env -u GITHUB_REF -u GITHUB_SHA COMMUNIQUE="$dir/communique" ARGS_FILE="$dir/args" GITHUB_OUTPUT="$dir/output" \
    GITHUB_STEP_SUMMARY="$dir/summary" GITHUB_TOKEN=app BUILT_IN_TOKEN=built-in "$@" \
    ./run.sh "$command" >"$dir/log" 2>&1
}
expect() {
  grep -Fq -- "$2" "$1" || {
    echo "expected $2 in:"
    cat "$1"
    exit 1
  }
}

run start INPUT_VERSION_COMMAND='./bump "a b"; true' INPUT_REPLACE=true
expect "$dir/args" '[release][start][--json][--replace][--version-command][./bump "a b"; true]'
expect "$dir/output" "status=started"
expect "$dir/output" "pull-request=https://example.com/1"
expect "$dir/output" "merge-commit=abc"

run start GITHUB_TOKEN=built-in
expect "$dir/log" "::warning::"

run finish INPUT_RELEASE=--help INPUT_DRY_RUN=true
expect "$dir/args" '[release][finish][--json][--dry-run][--][--help]'

run finish GITHUB_REF=refs/heads/release/1.3.0 GITHUB_SHA=abc
expect "$dir/args" '[release][finish][--json][--tested-commit][abc]'

run finish GITHUB_REF=refs/heads/release/1.3.0 GITHUB_SHA=abc INPUT_TESTED_COMMIT=def INPUT_RELEASE=1.3.0
expect "$dir/args" '[release][finish][--json][--tested-commit][def][--][1.3.0]'

if run finish GITHUB_REF=refs/heads/release/1.3.0 GITHUB_SHA=abc STUB_HELP=--dry-run; then
  echo "a communique without --tested-commit should be refused"
  exit 1
fi
expect "$dir/log" "::error::this communique is too old"

# The commit of a scheduled run on main isn't the release.
run finish GITHUB_REF=refs/heads/main GITHUB_SHA=abc
if grep -q tested-commit "$dir/args"; then
  echo "a run on main should not name a tested commit"
  exit 1
fi

sums="abc  a.crate
def  b.crate"
mkdir "$dir/notes"
echo "A title" >"$dir/notes/title.txt"
run publish RUNNER_TEMP="$dir" INPUT_BRANCH=release/1.3.0 INPUT_COMMIT=abc INPUT_CRATES="$sums" \
  INPUT_FILES=none INPUT_SIGNER=x INPUT_DRY_RUN=true NOTES_DIR="$dir/notes"
expect "$dir/args" '[release][publish][--json][--dry-run][--crates]['
expect "$dir/args" "[--no-files][--commit][abc][--signer][x][--title][A title][--notes-file][$dir/notes/notes.md][--][release/1.3.0]"
[[ $(cat "$dir"/communique-publish.*/crates) == "$sums" ]]

for dry_run in true false; do
  run publish RUNNER_TEMP="$dir" INPUT_BRANCH=release/1.3.0 INPUT_COMMIT=abc INPUT_CRATES=none \
    INPUT_FILES=none INPUT_DRY_RUN="$dry_run" CHECK_ONLY=true
  expect "$dir/args" '[release][publish][--json][--dry-run][--no-crates]'
done
if run publish RUNNER_TEMP="$dir" INPUT_BRANCH=release/1.3.0 INPUT_COMMIT=abc INPUT_CRATES=none \
  INPUT_FILES=none INPUT_DRY_RUN=yes CHECK_ONLY=true; then
  echo "the check should refuse a mistyped dry-run"
  exit 1
fi
expect "$dir/log" "::error::dry-run must be true or false"

if run publish RUNNER_TEMP="$dir" INPUT_BRANCH=release/1.3.0 INPUT_COMMIT=abc INPUT_CRATES= INPUT_FILES=none; then
  echo "an empty list should be refused"
  exit 1
fi
expect "$dir/log" "::error::crates is empty"

for bad in 'INPUT_DRY_RUN=yes' 'STUB_EXIT=1'; do
  if run start "$bad"; then
    echo "$bad should fail"
    exit 1
  fi
done
echo "ok"
