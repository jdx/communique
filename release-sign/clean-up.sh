#!/usr/bin/env bash
# Delete what `release sign` left behind if it was killed. Normally that's nothing.
set -euo pipefail

dir="$RUNNER_TEMP/communique-sign"
[[ -d $dir ]] || exit 0
# Deleting it this way also takes it off the list of keychains.
find "$dir" -name '*.keychain-db' -exec security delete-keychain {} \;
rm -rf "$dir"
