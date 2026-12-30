#!/usr/bin/env bash
# Test run.sh with a stand-in for communique that shows its arguments.
set -euo pipefail
cd "$(dirname "$0")"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
[[ -z ${BUILT_IN_TOKEN:-} ]] || exit 9
echo '{"status":"started","version":"1.3.0","tag":"v1.3.0","pull_request":"https://example.com/1","merge_commit":"abc"}'
exit "${STUB_EXIT:-0}"
STUB
chmod +x "$dir/communique"

run() {
  : >"$dir/output"
  env COMMUNIQUE="$dir/communique" ARGS_FILE="$dir/args" GITHUB_OUTPUT="$dir/output" \
    GITHUB_STEP_SUMMARY="$dir/summary" GITHUB_TOKEN=app BUILT_IN_TOKEN=built-in "$@" \
    ./run.sh >"$dir/log" 2>&1
}
expect() {
  grep -Fq -- "$2" "$1" || {
    echo "expected $2 in:"
    cat "$1"
    exit 1
  }
}

run INPUT_COMMAND="release start" INPUT_VERSION_COMMAND='./bump "a b"; true' INPUT_REPLACE=true
expect "$dir/args" '[release][start][--json][--replace][--version-command][./bump "a b"; true]'
expect "$dir/output" "status=started"
expect "$dir/output" "pull-request=https://example.com/1"
expect "$dir/output" "merge-commit=abc"

run INPUT_COMMAND="release start" GITHUB_TOKEN=built-in
expect "$dir/log" "::warning::"

run INPUT_COMMAND="release finish" INPUT_RELEASE=--help INPUT_DRY_RUN=true
expect "$dir/args" '[release][finish][--json][--dry-run][--][--help]'

for bad in 'INPUT_COMMAND=generate' 'INPUT_DRY_RUN=yes' 'STUB_EXIT=1'; do
  if run INPUT_COMMAND="release start" "$bad"; then
    echo "$bad should fail"
    exit 1
  fi
done
echo "ok"
