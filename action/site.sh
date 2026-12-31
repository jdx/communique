#!/usr/bin/env bash
# Talk to the release site of INPUT_SITE as this workflow run.
#   site.sh check         look at the address and the permission
#   site.sh send PATH     send the JSON from stdin to /api/v1/PATH
set -euo pipefail

fail() {
  echo "::error::$1"
  exit 1
}

# It is also the audience of the token, so it has to be exact.
site=${INPUT_SITE%/}
[[ $site =~ ^https://[A-Za-z0-9.-]+(:[0-9]+)?$ ]] ||
  fail "site must be an address such as https://releases.example.org, without a path, got: $INPUT_SITE"
[[ -n ${ACTIONS_ID_TOKEN_REQUEST_URL:-} && -n ${ACTIONS_ID_TOKEN_REQUEST_TOKEN:-} ]] ||
  fail "the job needs the permission id-token: write to sign in to the release site"
[[ $1 != check ]] || exit 0

token=$(curl -fsS --retry 3 -H "Authorization: Bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" \
  "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$site" | jq -er .value) || fail "GitHub gave no token for $site"
echo "::add-mask::$token"
answer=$(curl -sS --retry 3 -w '\n%{http_code}' -H "Authorization: Bearer $token" \
  --data-binary @- "$site/api/v1/$2") || fail "can't reach $site"
echo "${answer%$'\n'*}"
# A login page in front of the site can answer with 200 or a redirect.
[[ ${answer##*$'\n'} == 201 ]] || fail "$site didn't take this. It answered ${answer##*$'\n'}, and what is above"
