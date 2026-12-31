#!/usr/bin/env bash
# Test the scripts with stand-ins for communique and gh that show their arguments.
set -euo pipefail
cd "$(dirname "$0")"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

# GitHub only notices when somebody uses the action.
if grep -nE "^ *[a-z-]+: [^\"'|>{[].*: " ../*/action.yml; then
  echo "a value with a colon and a space needs quotes"
  exit 1
fi

cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
if [[ $* == "release start --help" || $* == "release finish --help" ]]; then
  echo "${STUB_HELP:---tested-commit --if-due --wait-minutes}"
  exit
fi
printf '[%s]' "$@" >"$ARGS_FILE"
[[ -z ${BUILT_IN_TOKEN:-} ]] || exit 9
echo '{"status":"started","version":"1.3.0","tag":"v1.3.0","pull_request":"https://example.com/1","merge_commit":"abc","files":"abc  a\ndef  b"}'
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
[[ $(grep -A 2 '^files<<end-' "$dir/output" | tail -n +2) == $'abc  a\ndef  b' ]]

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
sums_with_cargo="# cargo 1.90.0
$sums"
mkdir "$dir/notes"
echo "A title" >"$dir/notes/title.txt"
run publish RUNNER_TEMP="$dir" INPUT_BRANCH=release/1.3.0 INPUT_COMMIT=abc INPUT_CRATES="$sums_with_cargo" \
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

stage=(RUNNER_TEMP="$dir" INPUT_BRANCH=release/1.3.0 INPUT_COMMIT=abc FILES_DIR=dist INPUT_SIGNER=x)
run stage "${stage[@]}" INPUT_FILES="$sums" INPUT_PACKSLIP=true INPUT_DRY_RUN=true
expect "$dir/args" "[--dir][dist][--commit][abc][--signer][x][--][release/1.3.0]"
run stage "${stage[@]}" INPUT_FILES="$sums" INPUT_PACKSLIP=true PACKSLIP=out/packslip.sigstore.json
expect "$dir/args" "[--packslip][out/packslip.sigstore.json][--signer][x][--][release/1.3.0]"
run stage "${stage[@]}" INPUT_FILES="$sums" INPUT_PACKSLIP=false
expect "$dir/args" "[--no-packslip][--][release/1.3.0]"
if run stage "${stage[@]}" INPUT_FILES=; then
  echo "an empty list should be refused"
  exit 1
fi

packslip_inputs() {
  : >"$dir/output"
  env FILES_DIR=/tmp/files GITHUB_OUTPUT="$dir/output" "$@" ./packslip-inputs.sh >"$dir/log" 2>&1
}
packslip_inputs IN_ARCHIVES='*.tar.gz tool-*.zip' IN_RESOURCES='completion/bash=asset:tool.bash
man@linux=archive:tool.1
skill/tool=repo:skills/tool' IN_PACKSLIP=true
expect "$dir/output" 'artifacts=/tmp/files/*.tar.gz /tmp/files/tool-*.zip'
expect "$dir/output" 'completion/bash=asset:/tmp/files/tool.bash'
expect "$dir/output" 'man@linux=archive:tool.1'
expect "$dir/output" 'skill/tool=repo:skills/tool'
if packslip_inputs IN_ARCHIVES='*.zip' IN_RESOURCES= IN_PACKSLIP=no; then
  echo "packslip should be true or false"
  exit 1
fi

run start INPUT_IF_DUE=true INPUT_PUBLISH_WORKFLOW=release-plz.yml
expect "$dir/args" '[release][start][--json][--if-due]'

run finish INPUT_WAIT=true INPUT_WAIT_MINUTES=45 INPUT_RELEASE=v1
expect "$dir/args" '[release][finish][--json][--wait][--wait-minutes][45][--][v1]'

run finish INPUT_WAIT=false INPUT_WAIT_MINUTES=45
[[ $(cat "$dir/args") == '[release][finish][--json]' ]]

for old in 'start INPUT_IF_DUE=true' 'finish INPUT_WAIT=true'; do
  # shellcheck disable=SC2086
  if run $old STUB_HELP=--tested-commit; then
    echo "a communique without the option should be refused: $old"
    exit 1
  fi
  expect "$dir/log" "::error::this communique is too old"
done

for bad in 'INPUT_DRY_RUN=yes' 'INPUT_IF_DUE=yes' 'INPUT_PUBLISH_WORKFLOW=release' 'INPUT_PUBLISH_WORKFLOW=--help.yml' \
  'INPUT_PUBLISH_WORKFLOW=../release.yml' 'STUB_EXIT=1'; do
  if run start "$bad"; then
    echo "$bad should fail"
    exit 1
  fi
done

# changelog.sh
# The stand-in for the changelog check prints a result with text from outside.
cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
echo "::error::from stderr" >&2
[[ -z ${STUB_RESULT-} ]] || echo "$STUB_RESULT"
exit "${STUB_EXIT:-0}"
STUB

changelog() {
  : >"$dir/output"
  : >"$dir/summary"
  env COMMUNIQUE="$dir/communique" ARGS_FILE="$dir/args" GITHUB_OUTPUT="$dir/output" \
    GITHUB_STEP_SUMMARY="$dir/summary" "$@" ./changelog.sh >"$dir/log" 2>&1
}
failed='{"status":"failed","message":"Needs a change.","problems":[{"level":"error","message":"100% bad\n::warning::x","help":"Do this"}]}'

changelog STUB_RESULT='{"status":"ok","message":"Fine.","problems":[]}'
expect "$dir/args" '[changelog][check][--json]'
expect "$dir/output" "status=ok"
expect "$dir/summary" "Fine."
[[ ! -s $dir/log ]] || {
  echo "nothing should be in the log:"
  cat "$dir/log"
  exit 1
}

changelog STUB_RESULT='{"status":"ok","message":"","problems":[]}' INPUT_WARN_ONLY=true
expect "$dir/args" '[changelog][check][--json][--warn-only]'

if changelog STUB_RESULT="$failed" STUB_EXIT=1; then
  echo "a failed check should fail"
  exit 1
fi
expect "$dir/log" "::error title=Changelog::100%25 bad%0A::warning::x%0A%0ADo this"
expect "$dir/output" 'result={"status":"failed"'
if grep -q '^::warning' "$dir/log"; then
  echo "a description must not be able to run workflow commands"
  exit 1
fi

for bad in 'STUB_EXIT=1' 'INPUT_WARN_ONLY=yes'; do
  if changelog "$bad"; then
    echo "$bad should fail"
    exit 1
  fi
  expect "$dir/log" "::error::"
done

# publish.sh
mkdir "$dir/bin"
cat >"$dir/bin/gh" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
exit "${STUB_EXIT:-0}"
STUB
chmod +x "$dir/bin/gh"
publish() {
  : >"$dir/args"
  env PATH="$dir/bin:$PATH" ARGS_FILE="$dir/args" GITHUB_STEP_SUMMARY="$dir/summary" GITHUB_REF=refs/heads/main \
    INPUT_PUBLISH_WORKFLOW=release.yml BRANCH=release/1.3.0 GITHUB_EVENT_NAME=schedule GITHUB_RUN_ATTEMPT=1 "$@" \
    ./publish.sh >"$dir/log" 2>&1
}
started='[workflow][run][release.yml][--ref][refs/heads/main][--field][branch=release/1.3.0]'
for yes in STATUS=started STATUS=replaced 'STATUS=exists GITHUB_EVENT_NAME=workflow_dispatch' \
  'STATUS=exists GITHUB_RUN_ATTEMPT=2'; do
  # shellcheck disable=SC2086
  publish $yes
  expect "$dir/args" "$started"
done
for no in STATUS=exists STATUS=nothing STATUS=not-due STATUS=dry-run; do
  publish "$no"
  if [[ -s $dir/args ]]; then
    echo "$no should start nothing"
    exit 1
  fi
done
if publish STATUS=started STUB_EXIT=1; then
  echo "a workflow that doesn't start should fail the step"
  exit 1
fi
expect "$dir/log" "actions: write"

# notes.sh
scripts=$PWD
git init -q "$dir/repo"
cd "$dir/repo"
for tag in v1.2.0 v1.3.0; do
  git -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false commit -q --allow-empty -m "$tag"
  git -c tag.gpgsign=false tag "$tag"
done
commit=$(git rev-parse HEAD)
cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
while (($#)); do
  case $1 in
  --draft) draft=$2 ;;
  --review-report) echo "all commits" >"$2" ;;
  esac
  shift
done
jq -n --arg commit "$STUB_COMMIT" --arg title "${STUB_TITLE-v1.3.0: Better}" --arg body "$STUB_BODY" \
  '{target_commit: $commit, release_title: $title, release_body: $body}' >"$draft"
echo "the notes again"
STUB
notes() {
  : >"$dir/output"
  : >"$dir/summary"
  env COMMUNIQUE="$dir/communique" ARGS_FILE="$dir/args" GITHUB_OUTPUT="$dir/output" RUNNER_TEMP="$dir" \
    GITHUB_STEP_SUMMARY="$dir/summary" INPUT_TAG=v1.3.0 INPUT_COMMIT="$commit" STUB_COMMIT="$commit" "$@" >"$dir/log" 2>&1
}
printf '## 💚 Sponsor tool\n\nPlease do.\n\n### More\n\nThanks.\n' >"$dir/footer.md"
body=$'## Added\n\n- `tool sponsor` ü\n\n## Sponsor tool\n\nOld text.'

notes "$scripts/notes.sh" check
for bad in INPUT_COMMIT=main INPUT_COMMIT=0123456 INPUT_TAG=; do
  if notes "$bad" "$scripts/notes.sh" check; then
    echo "$bad should be refused"
    exit 1
  fi
done

notes STUB_BODY="$body" INPUT_FOOTER="$dir/footer.md" INPUT_PACKAGE=tool "$scripts/notes.sh" write
expect "$dir/args" '[--package][tool][--][v1.3.0]'
expect "$dir/output" "title=v1.3.0: Better"
expect "$dir/summary" "all commits"
out=$(sed -n 's/^path=//p' "$dir/output")
[[ $(ls "$out") == $'notes.md\ntitle.txt' ]]
[[ $(cat "$out/title.txt") == "v1.3.0: Better" ]]
diff - "$out/notes.md" <<'EXPECTED'
## Added

- `tool sponsor` ü

## 💚 Sponsor tool

Please do.

### More

Thanks.
EXPECTED

notes STUB_BODY="$body" "$scripts/notes.sh" write
expect "$(sed -n 's/^path=//p' "$dir/output")/notes.md" "Old text."

# A heading in an example isn't the footer.
notes STUB_BODY=$'## Added\n\n````md\n```\n## Sponsor tool\n````\n\n## Fixed\n\n- x\n\n## Sponsor tool\n\nOld.' \
  INPUT_FOOTER="$dir/footer.md" "$scripts/notes.sh" write
out=$(sed -n 's/^path=//p' "$dir/output")
expect "$out/notes.md" "## Fixed"
[[ $(grep -c "Sponsor tool" "$out/notes.md") == 2 ]]
if grep -q "Old." "$out/notes.md"; then exit 1; fi

# Up to three spaces before a heading are allowed. With four, it is code.
notes STUB_BODY=$'## Added\n\n    ## Sponsor tool\n\n- x\n\n   ## Sponsor tool\n\nOld.' \
  INPUT_FOOTER="$dir/footer.md" "$scripts/notes.sh" write
out=$(sed -n 's/^path=//p' "$dir/output")
expect "$out/notes.md" "- x"
[[ $(grep -c "Sponsor tool" "$out/notes.md") == 2 ]]
if grep -q "Old." "$out/notes.md"; then exit 1; fi

# A footer without a heading.
printf 'Please sponsor (tool).\n' >"$dir/plain.md"
for body_with in $'- x' $'- x\n\nPlease sponsor (tool).\n'; do
  notes STUB_BODY="$body_with" INPUT_FOOTER="$dir/plain.md" "$scripts/notes.sh" write
  [[ $(cat "$(sed -n 's/^path=//p' "$dir/output")/notes.md") == $'- x\n\nPlease sponsor (tool).' ]]
done

for bad in STUB_COMMIT=other STUB_TITLE= INPUT_FOOTER=missing.md; do
  if notes STUB_BODY="$body" "$bad" "$scripts/notes.sh" write; then
    echo "$bad should fail"
    exit 1
  fi
  expect "$dir/log" "::error::"
done
rm "$dir/args"
if notes STUB_BODY="$body" INPUT_TAG=v1.2.0 "$scripts/notes.sh" write || [[ -e $dir/args ]]; then
  echo "a tag on another commit should be refused before calling communique"
  exit 1
fi
# A tag that doesn't exist yet is fine.
notes STUB_BODY="$body" INPUT_TAG=v9.0.0 "$scripts/notes.sh" write
if notes STUB_BODY=$'## Sponsor tool\n\nx' INPUT_FOOTER="$dir/footer.md" "$scripts/notes.sh" write; then
  echo "notes that are only the footer should fail"
  exit 1
fi

# review.sh
cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
command -v claude >>"$ARGS_FILE" || true
echo '{"findings":[{"text":"a leak"}]}' >"$3"
exit "${STUB_EXIT:-0}"
STUB
review() {
  : >"$dir/output"
  : >"$dir/summary"
  env COMMUNIQUE="$dir/communique" ARGS_FILE="$dir/args" GITHUB_OUTPUT="$dir/output" RUNNER_TEMP="$dir" \
    GITHUB_STEP_SUMMARY="$dir/summary" INPUT_COMMIT="$commit" INPUT_CLAUDE=api "$@" >"$dir/log" 2>&1
}

review "$scripts/review.sh" check
expect "$dir/output" "subscription=false"
for order in subscription api,subscription "api, subscription"; do
  review INPUT_CLAUDE="$order" "$scripts/review.sh" check
  expect "$dir/output" "subscription=true"
done
for bad in INPUT_COMMIT=main INPUT_COMMIT=0123456 INPUT_CLAUDE=other; do
  if review "$bad" "$scripts/review.sh" check; then
    echo "$bad should be refused"
    exit 1
  fi
done

review "$scripts/review.sh" run
report=$(sed -n 's/^path=//p' "$dir/output")
[[ $(cat "$dir/args") == "[review][--output][$report][--claude][api][--][$commit]"* ]]
expect "$report" "a leak"

mkdir "$dir/claude"
printf '#!/bin/sh\n' >"$dir/claude/claude"
chmod +x "$dir/claude/claude"
if review STUB_EXIT=3 CLAUDE_DIR="$dir/claude" INPUT_SITE=https://releases.example.org INPUT_BASE=v1.2.0 \
  INPUT_MODEL=claude-x INPUT_MAX_COST=5 "$scripts/review.sh" run; then
  echo "a failed review should fail the step"
  exit 1
fi
expect "$dir/args" "[--site][https://releases.example.org][--base=v1.2.0][--model=claude-x][--max-cost=5][--][$commit]"
expect "$dir/args" "$dir/claude/claude"
# The report of a stopped review is there too, and findings are never shown.
expect "$(sed -n 's/^path=//p' "$dir/output")" "a leak"
if grep -q "a leak" "$dir/log" "$dir/summary" "$dir/output"; then
  echo "a finding was shown"
  exit 1
fi

# site.sh, and notes.sh show
cat >"$dir/bin/curl" <<'STUB'
#!/usr/bin/env bash
url=${!#}
if [[ $url == https://token.example/* ]]; then
  echo "$url $*" >>"$ARGS_FILE"
  echo '{"value":"signed-in"}'
else
  echo "$url $*" >>"$ARGS_FILE"
  cat >"$BODY_FILE"
  printf '{"answer":true}\n%s' "${STUB_STATUS:-201}"
  exit "${STUB_EXIT:-0}"
fi
STUB
chmod +x "$dir/bin/curl"
site() {
  : >"$dir/args"
  env PATH="$dir/bin:$PATH" ARGS_FILE="$dir/args" BODY_FILE="$dir/body" INPUT_SITE=https://releases.example.org \
    ACTIONS_ID_TOKEN_REQUEST_URL='https://token.example/?a=b' ACTIONS_ID_TOKEN_REQUEST_TOKEN=runner "$@" >"$dir/log" 2>&1
}
site "$scripts/site.sh" check
[[ ! -s $dir/args ]]
for bad in INPUT_SITE=http://releases.example.org INPUT_SITE=https://releases.example.org/x INPUT_SITE= \
  ACTIONS_ID_TOKEN_REQUEST_URL= ACTIONS_ID_TOKEN_REQUEST_TOKEN=; do
  if site "$bad" "$scripts/site.sh" check; then
    echo "$bad should be refused"
    exit 1
  fi
  expect "$dir/log" "::error::"
done

mkdir "$dir/shown"
echo 'v1.3.0: "Better"' >"$dir/shown/title.txt"
printf -- '- one\n- two\n' >"$dir/shown/notes.md"
site INPUT_SITE=https://releases.example.org/ INPUT_COMMIT="$commit" NOTES_DIR="$dir/shown" "$scripts/notes.sh" show
expect "$dir/args" "https://token.example/?a=b&audience=https://releases.example.org "
expect "$dir/args" "https://releases.example.org/api/v1/reports "
expect "$dir/args" "Bearer signed-in"
expect "$dir/log" "::add-mask::signed-in"
jq -e --arg commit "$commit" '. == {kind: "notes", commit: $commit, state: "done",
  title: "v1.3.0: \"Better\"", text: "- one\n- two\n"}' "$dir/body" >/dev/null
for bad in STUB_EXIT=7 STUB_STATUS=403 STUB_STATUS=302 STUB_STATUS=200; do
  if site "$bad" "$scripts/site.sh" send releases <<<'{}'; then
    echo "$bad should fail the step"
    exit 1
  fi
  expect "$dir/log" "::error::"
done

# commit.sh
cat >"$dir/bin/gh" <<'STUB'
#!/usr/bin/env bash
case $* in
*/git/ref/heads/release/1.3.0*) echo "$STUB_COMMIT" ;;
*/git/matching-refs/tags/*) printf '%b' "${STUB_TAGS:-}" ;;
*"/commits/$STUB_COMMIT"*)
  jq -n --arg message "${STUB_MESSAGE-$'chore: release\n\nRelease-source: abc\n'}" --arg parents "${STUB_PARENTS-abc}" \
    '{commit: {message: $message}, parents: ($parents | split(" ") | map({sha: .}))}'
  ;;
*) exit 1 ;;
esac
STUB
chmod +x "$dir/bin/gh"
commit_of() {
  : >"$dir/output"
  env PATH="$dir/bin:$PATH" GITHUB_REPOSITORY=o/r GITHUB_OUTPUT="$dir/output" STUB_COMMIT="$commit" \
    INPUT_BRANCH=release/1.3.0 INPUT_TAG='v{version}' "$@" "$scripts/commit.sh" >"$dir/log" 2>&1
}
commit_of STUB_TAGS='refs/tags/v1.3.0-beta.1\n'
[[ $(cat "$dir/output") == $'version=1.3.0\ntag=v1.3.0\ncommit='"$commit"$'\npublish=true' ]]
# After the release, only the merge is left. Somebody may have solved a conflict.
commit_of STUB_TAGS='refs/tags/tool-1.3.0\n' INPUT_TAG='tool-{version}' STUB_MESSAGE='Merge main'
expect "$dir/output" "tag=tool-1.3.0"
expect "$dir/output" "publish=false"
for bad in STUB_PARENTS=def STUB_PARENTS='abc def' INPUT_BRANCH=main INPUT_BRANCH=release/1 INPUT_BRANCH='release/1.3.0;x' INPUT_BRANCH=release/9.9.9 \
  INPUT_TAG=v1 STUB_MESSAGE='Merge main' STUB_COMMIT=; do
  if commit_of "$bad"; then
    echo "$bad should be refused"
    exit 1
  fi
  [[ ! -s $dir/output ]]
done

# crates.sh
cat >"$dir/bin/cargo" <<'STUB'
#!/usr/bin/env bash
if [[ $1 == --version ]]; then
  echo "cargo ${STUB_CARGO:-1.90.0} (840b83a10 2025-07-30)"
  exit
fi
printf '[%s]' "$@" >"$ARGS_FILE"
while [[ $1 != --target-dir ]]; do shift; done
mkdir -p "$2/package"
echo one >"$2/package/one-1.0.0.crate"
echo two >"$2/package/two-1.0.0.crate"
STUB
chmod +x "$dir/bin/cargo"
crates() {
  : >"$dir/output"
  env PATH="$dir/bin:$PATH" ARGS_FILE="$dir/args" GITHUB_OUTPUT="$dir/output" RUNNER_TEMP="$dir" "$@" >"$dir/log" 2>&1
}
crates INPUT_COMMIT="$commit" "$scripts/crates.sh" check
if crates INPUT_COMMIT=main "$scripts/crates.sh" check; then
  echo "a branch should be refused"
  exit 1
fi
crates "$scripts/crates.sh" pack
if grep -q -- --package= "$dir/args"; then
  echo "no package was named"
  exit 1
fi
[[ $(grep -c '  \(one\|two\)-1.0.0.crate$' "$dir/output") == 2 ]]
crates INPUT_PACKAGES=$'one  two\nthree' "$scripts/crates.sh" pack
expect "$dir/args" '[--package=one][--package=two][--package=three]'

# The same Rust publishes the crates.
expect "$dir/output" "# cargo 1.90.0"
crates STUB_CARGO=1.91.0-nightly "$scripts/crates.sh" pack
if grep -q "# cargo" "$dir/output"; then
  echo "rustup can't install a nightly by this version"
  exit 1
fi
cat >"$dir/bin/rustup" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
STUB
chmod +x "$dir/bin/rustup"
toolchain() {
  : >"$dir/env"
  : >"$dir/args"
  crates GITHUB_ENV="$dir/env" "$@" "$scripts/crates.sh" toolchain
}
toolchain INPUT_CRATES="$sums_with_cargo" STUB_CARGO=1.91.0
expect "$dir/args" "[toolchain][install][1.90.0]"
expect "$dir/env" "RUSTUP_TOOLCHAIN=1.90.0"
for same in "$sums_with_cargo" "$sums" "# cargo 1.90.0; x"; do
  toolchain INPUT_CRATES="$same"
  if [[ -s $dir/args || -s $dir/env ]]; then
    echo "nothing should be installed for: $same"
    exit 1
  fi
done
echo "ok"
