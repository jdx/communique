#!/usr/bin/env bash
# Turn file names of a release into the paths that jdx/packslip needs.
set -euo pipefail
# The patterns are for jdx/packslip, not for the folder that this runs in.
set -f

case "$IN_PACKSLIP" in
true | false) ;;
*)
  echo "::error::packslip must be true or false, got: $IN_PACKSLIP"
  exit 1
  ;;
esac

artifacts=
for pattern in $IN_ARCHIVES; do
  artifacts+=" $FILES_DIR/$pattern"
done
end="end-$RANDOM$RANDOM$RANDOM"
{
  echo "artifacts=${artifacts# }"
  echo "resources<<$end"
  while IFS= read -r line; do
    printf '%s\n' "${line/=asset:/=asset:$FILES_DIR/}"
  done <<<"$IN_RESOURCES"
  echo "$end"
} >>"$GITHUB_OUTPUT"
