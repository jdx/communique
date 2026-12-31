#!/usr/bin/env bash
# Run `communique release sign` and turn its JSON into outputs.
# macOS has bash 3.2, so no mapfile here.
set -euo pipefail

if [[ $(uname -s) != Darwin ]]; then
  echo "::error::release-sign uses Apple's tools and needs a macOS runner"
  exit 1
fi

# In the folder that clean-up.sh looks at.
export TMPDIR="$RUNNER_TEMP/communique-sign"
mkdir -p "$TMPDIR"
chmod 700 "$TMPDIR"

args=(--json --identity "$INPUT_IDENTITY" --identifier "$INPUT_IDENTIFIER" --timeout "$INPUT_TIMEOUT")
if [[ -n ${INPUT_ENTITLEMENTS:-} ]]; then
  args+=(--entitlements "$INPUT_ENTITLEMENTS")
fi
case "$INPUT_NOTARIZE" in
true) ;;
false) args+=(--no-notarize) ;;
*)
  echo "::error::notarize must be true or false, got: $INPUT_NOTARIZE"
  exit 1
  ;;
esac

# Without spaces around it, and nothing for an empty line.
trimmed() {
  local text=${1%$'\r'}
  text=${text#"${text%%[![:space:]]*}"}
  printf '%s' "${text%"${text##*[![:space:]]}"}"
}

while IFS= read -r line; do
  line=$(trimmed "$line")
  [[ -z $line ]] || args+=(--bin "$line")
done <<<"$INPUT_BINS"

args+=(--)
first=${#args[@]}
shopt -s nullglob
while IFS= read -r line; do
  line=$(trimmed "$line")
  [[ -n $line ]] || continue
  # Without a separator only globs are expanded, and a name with spaces stays whole.
  IFS=
  # shellcheck disable=SC2206
  found=($line)
  unset IFS
  if [[ ${#found[@]} -eq 0 || ! -e ${found[0]} ]]; then
    echo "::error::no archive matches $line"
    exit 1
  fi
  args+=("${found[@]}")
done <<<"$INPUT_ARCHIVES"

# A line break in a name could add outputs of its own.
for path in "${args[@]:$first}"; do
  if [[ $path == *[$'\n\r']* ]]; then
    echo "::error::the name of an archive has a line break"
    exit 1
  fi
done
# The list of files has only names, without folders.
twice=$(for path in "${args[@]:$first}"; do printf '%s\n' "${path##*/}"; done | sort | uniq -d)
if [[ -n $twice ]]; then
  echo "::error::two archives have the same name: $twice"
  exit 1
fi

result=$("$COMMUNIQUE" release sign "${args[@]}")

files=$(jq -r '.archives[] | "\(.sha256)  \(.path | split("/") | last)"' <<<"$result")
{
  echo "submission=$(jq -r '.submission // ""' <<<"$result")"
  echo "result=$(jq -c . <<<"$result")"
  # A line of the list always starts with a checksum, so this can't be one.
  printf 'files<<end-of-files\n%s\nend-of-files\n' "$files"
} >>"$GITHUB_OUTPUT"
{
  jq -r '.archives[] | .path as $archive | .programs[] | "- Signed `\(.path)` in `\($archive)` as `\(.identifier)`"' <<<"$result"
  jq -r 'if .submission then "- Apple accepted the programs, submission `\(.submission)`" else "- Not checked by Apple" end' <<<"$result"
} >>"$GITHUB_STEP_SUMMARY"
