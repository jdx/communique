#!/usr/bin/env bash
# Install Anthropic's claude program, which a Claude subscription needs.
set -euo pipefail

# The checksums are from downloads.claude.ai/claude-code-releases/<version>/manifest.json.
version=2.1.358
case "$(uname -s)-$(uname -m)" in
Linux-x86_64)
  platform=linux-x64
  checksum=b4867406bbf4053e627d466a46dde08b509962e4f0cd240deefc08ed440617d5
  ;;
Linux-aarch64 | Linux-arm64)
  platform=linux-arm64
  checksum=8e28298e689f84b8fbe66f09ecf9acade601a50383a2bf4631bb33dd1c21c401
  ;;
Darwin-arm64)
  platform=darwin-arm64
  checksum=82c0947e258f28cc8531d6d37fb367f06f2731c9bc06368a54038250c34b8d89
  ;;
*)
  echo "::error::this action runs on Linux and on macOS with Apple silicon, not on $(uname -s) $(uname -m)"
  exit 1
  ;;
esac

dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/claude.XXXXXX")
curl --proto '=https' --tlsv1.2 --retry 3 -fsSL -o "$dir/claude" \
  "https://downloads.claude.ai/claude-code-releases/$version/$platform/claude"
echo "$checksum  $dir/claude" | shasum -a 256 -c - >/dev/null || {
  echo "::error::the claude program doesn't match its checksum"
  exit 1
}
chmod +x "$dir/claude"
echo "path=$dir" >>"$GITHUB_OUTPUT"
