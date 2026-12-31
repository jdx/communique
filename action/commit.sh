#!/usr/bin/env bash
# Find the commit of a release branch, and whether it still has to be published.
set -euo pipefail

fail() {
  echo "::error::$1"
  exit 1
}

[[ $INPUT_BRANCH =~ ^release/([0-9]+(\.[0-9]+)+([-+][0-9A-Za-z.+-]+)?)$ ]] ||
  fail "branch must be a release branch such as release/1.2.3, got: $INPUT_BRANCH"
version=${BASH_REMATCH[1]}
[[ $INPUT_TAG == *"{version}"* ]] || fail "tag must contain {version}, got: $INPUT_TAG"
tag=${INPUT_TAG/"{version}"/$version}

repo=repos/$GITHUB_REPOSITORY
encoded() { jq -rn --arg value "$1" '$value | @uri'; }
commit=$(gh api "$repo/git/ref/heads/release/$(encoded "$version")" --jq .object.sha) ||
  fail "can't read the branch $INPUT_BRANCH"
[[ $commit =~ ^[0-9a-f]{40}$ ]] || fail "$INPUT_BRANCH has no commit"

# GitHub also lists tags that only start with this name.
tags=$(gh api --paginate "$repo/git/matching-refs/tags/$(encoded "$tag")" --jq '.[].ref')
publish=true
if grep -qxF "refs/tags/$tag" <<<"$tags"; then
  publish=false
else
  # `release finish` couldn't merge anything else back. A copy of the release commit
  # has the line too, but another parent.
  gh api "$repo/commits/$commit" |
    jq -e '[.commit.message | scan("(?m)^Release-source: (.*?)\\s*$")[0]] as $sources
      | [.parents[].sha] as $parents
      | ($parents | length) == 1 and $sources == $parents' >/dev/null ||
    fail "$commit wasn't made by \`communique release start\`. Merge the change into the base branch, and start the release again with replace"
fi

printf 'version=%s\ntag=%s\ncommit=%s\npublish=%s\n' "$version" "$tag" "$commit" "$publish" |
  tee -a "$GITHUB_OUTPUT"
