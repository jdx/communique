#!/usr/bin/env bash
# Install one exact communique version and report its path.
set -euo pipefail

version=${INPUT_VERSION:-}
if [[ -z $version ]]; then
  # The version that this copy of the action was released with.
  version=$(awk -F '"' '/^version = / {print $2; exit}' "$(dirname "$0")/../Cargo.toml")
fi
version=${version#v}
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "::error::version must be exact, such as 1.13.0, got: $version"
  exit 1
fi

case "$(uname -s)-$(uname -m)" in
Linux-x86_64) target=x86_64-unknown-linux-musl ;;
Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
Darwin-arm64) target=aarch64-apple-darwin ;;
*)
  echo "::error::this action runs on Linux and on macOS with Apple silicon, not on $(uname -s) $(uname -m)"
  exit 1
  ;;
esac

dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique.XXXXXX")
asset="communique-$target.tar.gz"
gh release download "v$version" --repo jdx/communique --pattern "$asset" --dir "$dir"
# Releases are immutable, and GitHub signs a list of their files.
gh release verify-asset "v$version" "$dir/$asset" --repo jdx/communique
tar -xzf "$dir/$asset" -C "$dir" communique
echo "path=$dir/communique" >>"$GITHUB_OUTPUT"
