#!/usr/bin/env bash
# Compile the crates as crates.io will get them, and give out their checksums.
#   crates.sh check   look at the inputs, before anything is checked out
#   crates.sh pack
set -euo pipefail

if [[ $1 == check ]]; then
  # A branch or a tag could move between the jobs of a release.
  if [[ ! $INPUT_COMMIT =~ ^[0-9a-f]{40}$ ]]; then
    echo "::error::commit must be a full commit hash, got: $INPUT_COMMIT"
    exit 1
  fi
  exit
fi

args=()
read -r -d '' -a packages <<<"${INPUT_PACKAGES:-}" || true
for package in "${packages[@]}"; do
  args+=("--package=$package")
done

cargo --version
# The repository can have crates from earlier in its own folder.
target=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique-crates.XXXXXX")
# release-publish packs them for crates.io too, whatever the default registry is.
cargo package --locked --registry crates-io --target-dir "$target" "${args[@]}"
cd "$target/package"
sums=$(sha256sum -- *.crate)
echo "$sums"
end="end-$RANDOM$RANDOM"
printf 'sums<<%s\n%s\n%s\n' "$end" "$sums" "$end" >>"$GITHUB_OUTPUT"
