#!/usr/bin/env bash
# Write the title and the notes of a release into a new folder.
#   notes.sh check   look at the inputs, before anything is checked out
#   notes.sh write
#   notes.sh show    send the notes in NOTES_DIR to the release site
set -euo pipefail

fail() {
  echo "::error::$1"
  exit 1
}

if [[ $1 == check ]]; then
  [[ -n $INPUT_TAG ]] || fail "tag is required"
  # A branch or a tag could move between the jobs of a release.
  [[ $INPUT_COMMIT =~ ^[0-9a-f]{40}$ ]] || fail "commit must be a full commit hash, got: $INPUT_COMMIT"
  exit
fi

if [[ $1 == show ]]; then
  jq -n --arg commit "$INPUT_COMMIT" --rawfile title "$NOTES_DIR/title.txt" --rawfile text "$NOTES_DIR/notes.md" \
    '{kind: "notes", commit: $commit, state: "done", title: ($title | rtrimstr("\n")), text: $text}' |
    "$(dirname "$0")/site.sh" send reports
  exit
fi

footer=""
if [[ -n ${INPUT_FOOTER:-} ]]; then
  # Before the model is paid for.
  [[ -f $INPUT_FOOTER ]] || fail "the footer $INPUT_FOOTER doesn't exist in the release commit"
  footer=$(cat -- "$INPUT_FOOTER")
fi

# An existing tag has to fit. The draft is compared again below.
tagged=$(git rev-parse --verify --quiet "refs/tags/$INPUT_TAG^{commit}" || true)
if [[ -n $tagged && $tagged != "$INPUT_COMMIT" ]]; then
  fail "$INPUT_TAG is on $tagged, not on $INPUT_COMMIT"
fi

dir=$(mktemp -d "${RUNNER_TEMP:-/tmp}/communique-notes.XXXXXX")
draft=$dir/draft.json
coverage=$dir/coverage.md
mkdir "$dir/notes"

args=(--draft "$draft" --review-report "$coverage")
if [[ -n ${INPUT_PACKAGE:-} ]]; then
  args+=(--package "$INPUT_PACKAGE")
fi
# The draft holds the same text as the output.
"$COMMUNIQUE" generate "${args[@]}" -- "$INPUT_TAG" >/dev/null

if ! jq -e --arg commit "$INPUT_COMMIT" '.target_commit == $commit' "$draft" >/dev/null; then
  fail "$INPUT_TAG is on $(jq -r .target_commit "$draft"), not on $INPUT_COMMIT"
fi
jq -er '.release_title | gsub("[\r\n]+"; " ") | select(test("\\S"))' "$draft" >"$dir/notes/title.txt" ||
  fail "communique wrote no title"
jq -er '.release_body | select(test("\\S"))' "$draft" >"$dir/body.md" || fail "communique wrote no notes"

# Earlier notes are the model's example, so it may have copied the footer from
# them. Everything from the footer's first heading on is dropped. Only letters and
# digits are compared, because the model may leave out an emoji. A footer without a
# heading is dropped if the notes end with exactly that text.
FOOTER=$footer perl -0777 -ne '
  sub words { my $line = lc shift; $line =~ s/[^\p{L}\p{N}]+/ /g; $line =~ s/^ | $//g; $line }
  BEGIN { binmode STDIN, ":utf8"; binmode STDOUT, ":utf8" }
  my $footer = $ENV{FOOTER};
  utf8::decode($footer);
  my ($heading) = $footer =~ /^( {0,3}#+[ \t].*)$/m;
  $heading = defined $heading ? words($heading) : "";
  if ($heading eq "" && $footer =~ /\S/) {
    s/\s*\z//;
    $footer =~ s/^\s+|\s+\z//g;
    s/(?:\A|\n)\Q$footer\E\z//;
  }
  my (@kept, $fence);
  for my $line (split /\n/) {
    # A heading inside a code block is an example.
    if (defined $fence) {
      undef $fence if $line =~ /^ {0,3}(`{3,}|~{3,})\s*$/ && index($1, $fence) == 0;
    } elsif ($line =~ /^ {0,3}(`{3,}|~{3,})/) {
      $fence = $1;
    } elsif ($heading ne "" && $line =~ /^ {0,3}#+[ \t]/ && words($line) eq $heading) {
      last;
    }
    push @kept, $line;
  }
  pop @kept while @kept && $kept[-1] !~ /\S/;
  print map { "$_\n" } @kept;
' <"$dir/body.md" >"$dir/notes/notes.md"
[[ -s $dir/notes/notes.md ]] || fail "communique wrote no notes besides the footer"
if [[ -n $footer ]]; then
  printf '\n%s\n' "$footer" >>"$dir/notes/notes.md"
fi

{
  echo "title=$(cat "$dir/notes/title.txt")"
  echo "path=$dir/notes"
} >>"$GITHUB_OUTPUT"
{
  printf '# %s\n\n' "$(cat "$dir/notes/title.txt")"
  cat "$dir/notes/notes.md"
  if [[ -f $coverage ]]; then
    printf '\n<details><summary>Commits and whether the notes mention them</summary>\n\n'
    cat "$coverage"
    printf '\n</details>\n'
  fi
} >>"$GITHUB_STEP_SUMMARY"
