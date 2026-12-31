#!/usr/bin/env bash
# Install packslip, which checks the signed list of a release's files.
set -euo pipefail

version=1.13.0
case "$(uname -s)-$(uname -m)" in
Linux-x86_64) target=linux-x64 ;;
Linux-aarch64 | Linux-arm64) target=linux-arm64 ;;
Darwin-arm64) target=darwin-arm64 ;;
*)
  echo "::error::this action runs on Linux and on macOS with Apple silicon, not on $(uname -s) $(uname -m)"
  exit 1
  ;;
esac

dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/packslip.XXXXXX")
asset="packslip-v$version-$target.tar.xz"
gh release download "v$version" --repo jdx/packslip --pattern "$asset" --dir "$dir"
# Releases are immutable, and GitHub signs a list of their files.
gh release verify-asset "v$version" "$dir/$asset" --repo jdx/packslip
tar -xJf "$dir/$asset" -C "$dir" --strip-components=1
echo "$dir" >>"$GITHUB_PATH"
