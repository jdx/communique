#!/usr/bin/env bash
# Test run.sh and clean-up.sh with stand-ins for communique and Apple's tools.
set -euo pipefail
cd "$(dirname "$0")"
here=$PWD
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin" "$dir/work"

cat >"$dir/communique" <<'STUB'
#!/usr/bin/env bash
printf '[%s]' "$@" >"$ARGS_FILE"
[[ $APPLE_CERTIFICATE == secret && $TMPDIR == "$RUNNER_TEMP/communique-sign" ]] || exit 9
[[ -z ${STUB_EXIT:-} ]] || exit "$STUB_EXIT"
echo '{"submission":"1234","archives":[
  {"path":"dist/a b.tar.gz","sha256":"aaa","programs":[{"path":"tool","identifier":"com.example.tool","cdhash":"c"}]},
  {"path":"dist/c.tar.gz","sha256":"bbb","programs":[]}]}'
STUB
echo 'echo "${STUB_OS:-Darwin}"' >"$dir/bin/uname"
echo 'echo "$*" >>"$SECURITY_LOG"; rm "$2"' >"$dir/bin/security"
sed -i.bak '1s|^|#!/usr/bin/env bash\n|' "$dir/bin/uname" "$dir/bin/security"
chmod +x "$dir/communique" "$dir"/bin/*
mkdir -p "$dir/work/dist/two"
touch "$dir/work/dist/a b.tar.gz" "$dir/work/dist/c.tar.gz" "$dir/work/dist/c.zip" "$dir/work/dist/two/c.tar.gz"

run() {
  : >"$dir/output"
  : >"$dir/args"
  (cd "$dir/work" && env PATH="$dir/bin:$PATH" COMMUNIQUE="$dir/communique" ARGS_FILE="$dir/args" \
    GITHUB_OUTPUT="$dir/output" GITHUB_STEP_SUMMARY="$dir/summary" RUNNER_TEMP="$dir/temp" \
    INPUT_ARCHIVES="dist/*.tar.gz" INPUT_BINS=tool INPUT_IDENTITY="Developer ID" \
    INPUT_IDENTIFIER="com.example.{{ bin_name }}" INPUT_NOTARIZE=true INPUT_TIMEOUT=30m \
    APPLE_CERTIFICATE=secret "$@" "$here/run.sh") >"$dir/log" 2>&1
}
expect() {
  grep -Fq -- "$2" "$1" || {
    echo "expected $2 in:"
    cat "$1"
    exit 1
  }
}

run INPUT_BINS=$'tool\n\n  bin/two  \n' INPUT_ENTITLEMENTS=e.plist INPUT_NOTARIZE=false || { cat "$dir/log"; exit 1; }
expect "$dir/args" '[release][sign][--json][--identity][Developer ID][--identifier][com.example.{{ bin_name }}][--timeout][30m][--entitlements][e.plist][--no-notarize][--bin][tool][--bin][bin/two][--][dist/a b.tar.gz][dist/c.tar.gz]'
expect "$dir/output" "submission=1234"
expect "$dir/output" 'files<<end-of-files'
expect "$dir/output" $'aaa  a b.tar.gz'
expect "$dir/output" $'bbb  c.tar.gz'
expect "$dir/output" 'result={"submission":"1234"'
expect "$dir/summary" 'Signed `tool` in `dist/a b.tar.gz` as `com.example.tool`'

run INPUT_ARCHIVES=$'dist/c.tar.gz\n  dist/a b.tar.gz'
expect "$dir/args" '[--bin][tool][--][dist/c.tar.gz][dist/a b.tar.gz]'

for bad in 'INPUT_NOTARIZE=yes' 'INPUT_ARCHIVES=dist/*.txt' 'INPUT_ARCHIVES=missing.tar.gz' 'STUB_EXIT=1' $'INPUT_ARCHIVES=dist/c.tar.gz\ndist/two/c.tar.gz' 'STUB_OS=Linux'; do
  if run "$bad"; then
    echo "$bad should fail"
    exit 1
  fi
done

odd="$dir/work/dist/x"$'\nend-of-files\nresult=fake.tar.gz'
touch "$odd"
if run; then
  echo "a line break in a name should fail"
  exit 1
fi
expect "$dir/log" "line break"
rm "$odd"

mkdir -p "$dir/temp/communique-sign/communique-sign.x"
touch "$dir/temp/communique-sign/communique-sign.x/communique.keychain-db"
for _ in 1 2; do
  env PATH="$dir/bin:$PATH" SECURITY_LOG="$dir/security" RUNNER_TEMP="$dir/temp" ./clean-up.sh
done
expect "$dir/security" "delete-keychain $dir/temp/communique-sign/communique-sign.x/communique.keychain-db"
[[ ! -e $dir/temp/communique-sign ]]
echo "ok"
