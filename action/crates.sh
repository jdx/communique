#!/usr/bin/env bash
# Compile the crates as crates.io will get them, and give out their checksums.
#   crates.sh check   look at the inputs, before anything is checked out
#   crates.sh pack
#   crates.sh toolchain   use the Rust that packed the crates, to publish them
set -euo pipefail

if [[ $1 == check ]]; then
  # A branch or a tag could move between the jobs of a release.
  if [[ ! $INPUT_COMMIT =~ ^[0-9a-f]{40}$ ]]; then
    echo "::error::commit must be a full commit hash, got: $INPUT_COMMIT"
    exit 1
  fi
  exit
fi

if [[ $1 == toolchain ]]; then
  # Another cargo can pack the same crate to another checksum, and a release can wait
  # for days between the jobs.
  if [[ ! $INPUT_CRATES =~ (^|$'\n')"# cargo "([0-9]+\.[0-9]+\.[0-9]+)($'\n'|$) ]]; then
    exit
  fi
  rust=${BASH_REMATCH[2]}
  if [[ $(cargo --version) == "cargo $rust "* ]]; then
    exit
  fi
  if ! command -v rustup >/dev/null; then
    echo "::error::the crates were packed with cargo $rust, which this job needs too, and there is no rustup to install it"
    exit 1
  fi
  rustup toolchain install "$rust" --profile minimal --no-self-update
  # This comes before a rust-toolchain.toml and the default.
  echo "RUSTUP_TOOLCHAIN=$rust" >>"$GITHUB_ENV"
  exit
fi

args=()
read -r -d '' -a packages <<<"${INPUT_PACKAGES:-}" || true
for package in "${packages[@]}"; do
  args+=("--package=$package")
done

cargo=$(cargo --version)
echo "$cargo"
# The repository can have crates from earlier in its own folder.
target=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique-crates.XXXXXX")
# release-publish packs them for crates.io too, whatever the default registry is.
cargo package --locked --registry crates-io --target-dir "$target" "${args[@]}"
cd "$target/package"
sums=$(sha256sum -- *.crate)
if [[ $cargo =~ ^cargo\ ([0-9]+\.[0-9]+\.[0-9]+)\  ]]; then
  sums="# cargo ${BASH_REMATCH[1]}"$'\n'"$sums"
fi
echo "$sums"
end="end-$RANDOM$RANDOM"
printf 'sums<<%s\n%s\n%s\n' "$end" "$sums" "$end" >>"$GITHUB_OUTPUT"
