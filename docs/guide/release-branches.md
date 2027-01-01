# Release branches

A release pull request that follows `main` starts its checks again after every
merge. In a busy repository they may never finish. `communique release start` cuts
the release from a fixed commit instead, on a branch that later merges don't
change. After publishing, `communique release finish` merges it back.

```text
main           A --- B --- C --- D --- M
                      \               /
release/1.3.0          R ------------'
```

`R` is the release commit and carries the tag `v1.3.0`. `C` and `D` go into the next
release, and `M` merges this one back.

The commands are optional and work without the rest of communiqué. They never
call a model. They need GitHub, git 2.38 or newer, and `GITHUB_TOKEN`.

## Start a release

Tell communiqué in `communique.toml` how your repository sets its version. For a single
Rust crate, it can do that itself:

```toml
[release]
version = "cargo"
```

For everything else, name [a command of your own](#the-version-command):

```toml
[release]
version_command = "./scripts/prepare-release"
```

Then run it from a full clone:

```sh
communique release start --dry-run # show the version and the changed files
communique release start
```

It

1. takes the newest commit on `main` whose required checks passed
2. sets the version in a temporary checkout of that commit, or runs the version command there
3. makes one commit with everything that changed, and a
   `Release-source: <commit>` trailer
4. pushes it as `release/<version>` and opens a pull request into `main`

Your own checkout and branches stay as they are. Tags that you are missing are
fetched, because the version command may need them.

### The version of a crate

With `version = "cargo"`, `release start` works out the next version from the commits since the
last release. Then it changes `Cargo.toml` and `Cargo.lock`, and writes the section in
`CHANGELOG.md` like [`communique changelog write`](/guide/changelog#write-changelog-md).

Only commits that change a file of the crate count, as `cargo package --list` names them now or
did in the last release. If there are none, for example after changes to CI only, there is no
release. The changelog has the entries of all commits.

| Biggest change | From 1.2.3 | From 0.2.3 |
|----------------|------------|------------|
| Breaking: `!` in the title, a `BREAKING CHANGE:` footer or a `Breaking` entry | 2.0.0 | 0.3.0 |
| `feat` | 1.3.0 | 0.2.4 |
| Anything else | 1.2.4 | 0.2.4 |

- A `Breaking` entry in [`changes/`](/guide/changelog) counts too. One that takes a `!` back
  doesn't make the version smaller.
- A breaking change that nobody names isn't noticed. Let
  [cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks) check the release
  branch.
- The version in `Cargo.toml` has to be the one of the last release, and its tag has to exist.
  Make the first release by hand.
- It doesn't work after a prerelease. Use a version command there. For a single release,
  `--version-command` replaces the setting.
- `tag` has to end with `{version}`. If another number comes before it, put a `v` between them, as in `py3.12-v{version}`.
- It needs cargo.

In a workspace, all crates get the version under `[workspace.package]`, so each of them needs
`version.workspace = true`. Crates with `publish = false` can have a version of their own, and then
their changes don't count. If one crate needs another with a `path` and a `version`, the version
follows: `"=1.2.3"` becomes `"=1.3.0"`, while `"1"` stays until 2.0.0.

### A version without a crate

For a GitHub Action or anything else that isn't a crate, take the version from the last tag:

```toml
[release]
version = "tag"
version_files = ["package.json"]
moving_tags = ["v{major}"]
```

Without a list of files that belong to the release, the types of the commits decide: `feat`, `fix`,
`perf`, `revert`, `security` and everything breaking call for a release, and others such as `chore`
and `ci` don't, unless an entry in [`changes/`](/guide/changelog) says that something breaks. The
sizes are the ones in the table above.

### More files with the version

Both rules can do more than `Cargo.toml` and the changelog:

- `version_files` names JSON files with `version` at their top, such as `package.json` and
  `package-lock.json`, or files with nothing but the version. They must have the last version.
- `after_version` is a shell command that runs once all of these files have the new version, for
  example `"mise run render"` for the documentation of a command line. It finds the version in
  `COMMUNIQUE_VERSION`. Like a version command, it only changes files and makes no commit.

### The version command

The command decides the version and changes the files. It runs with `sh -c`
(`cmd /C` on Windows) and gets these variables:

| Variable | Use |
|----------|-----|
| `COMMUNIQUE_VERSION_FILE` | Write the new version to this file, without a `v`. Required |
| `COMMUNIQUE_NOTES_FILE` | Write text for the pull request to this file. Optional |
| `COMMUNIQUE_RELEASE_SOURCE` | The commit that the release is made from |

For example:

```sh
#!/bin/sh
set -eu
version=$(git cliff --bumped-version | sed 's/^v//')
cargo set-version "$version"
communique changelog write "$version" > "$COMMUNIQUE_NOTES_FILE"
echo "$version" > "$COMMUNIQUE_VERSION_FILE"
```

[`communique changelog write`](/guide/changelog#write-changelog-md) makes the section from the
[entries of your pull requests](/guide/changelog). Any other tool works too, for example
`git cliff --tag "v$version" --unreleased --prepend CHANGELOG.md`.


- It must not commit, push or tag anything.
- Ignored files such as `node_modules` are missing in the temporary checkout, so
  it has to install what it needs.
- If it changes nothing, there is no release, and `release start` succeeds.
  Use that to skip a release, for example when there were only documentation
  changes.
- It sees the environment of `release start`, including `GITHUB_TOKEN`.

### Which commit it takes

By default a commit needs every check that `main` requires. If some of them only
run on pull requests, name the ones that also run on `main`:

```toml
[release]
checks = ["test"]
```

The result has to be a success. A skipped check doesn't count, although GitHub
lets it through on pull requests. A check that `main` requires from a certain app has
to be a check run of that app, not a commit status. `release start` never goes back to a commit
that doesn't contain the last release yet.

### Running it again

| Situation | Result |
|-----------|--------|
| The release is open, and its checks pass or still run | Nothing changes |
| One of its checks failed, and a newer commit has passed | The branch is replaced |
| One of its checks failed, and there is no newer commit | Nothing changes |
| `--replace` is passed | The branch is replaced |
| The last release is published but not merged back | Error |
| Crates of a release are going out, and it has no tag yet | Error, also with `--replace` |
| The tag of the new version exists | Error |

So when a check fails, fix the problem on `main` and start again. To give up on a
release, close its pull request. Nothing was published then, so the next
`release start` makes the same version again, from the newest commit that passed. Only the tag tells communiqué that a release is
published.

**A release whose crates are going out can't be replaced.** crates.io never takes a
version twice, so the same version from another commit could never be finished.
`release publish` therefore creates the git ref `refs/communique/publishing/<version>`
before the first crate, and deletes it once the tag exists. If publishing stops in
between, `release start` fails until you repeat it. To give up on that version instead, close
the pull request, delete the ref, and choose a newer version:

```sh
git push origin --delete refs/communique/publishing/1.3.0
```

If you publish crates without `release publish`, only a ref that your own workflow makes
protects the release like this. Otherwise repeat a run that stopped, and don't replace
the branch.

### Release on a schedule

`communique release start --if-due` does nothing until a release is due, so it can
run every day:

```toml
[release]
every = "7d"
types = ["feat", "fix"]
```

- `every` is the shortest time since the last release commit, in hours (`h`), days
  (`d`) or weeks (`w`). Up to half a day is subtracted, and at most half of the time. A
  release that came out an hour after the daily run doesn't have to wait for day eight.
- `types` are types of conventional commits. One commit that has passed its checks and
  has such a type is enough. A `!` or a scope makes no difference.
- Set at least one of them. Without `--if-due`, both are ignored, so you can start a
  release by hand at any time.
- An older communiqué refuses a `communique.toml` with these settings. Update it
  everywhere in the repository first.

When no release is due, or when a check of the new commits is still running and none of
them has passed yet, the command succeeds, and `--json` prints the status `not-due`.

## Publish it

Publish from the release branch, and put the tag on the release commit. If your
release adds another commit to the branch first, for example with the checksums of
its files, the tag can go on that one. Don't merge the pull request first: a
conflict with `main` can't hold up the release that way.

How you publish is up to your own workflow. It must

- wait for the checks
- do nothing when the tag exists already, because the branch gets another push
  when somebody resolves a conflict on it

Two commands do the last part of that. `communique release stage` prepares a draft while
nothing is public, and `communique release publish` publishes the crates and that draft.

[Trusted publishing](https://crates.io/docs/trusted-publishing) on crates.io works
from a release branch too: it is set up for a repository, a workflow file and an
optional environment, not for a branch. Keep the name of the workflow file, and
don't publish on `workflow_run` or `pull_request_target`, which
[crates.io refuses](https://blog.rust-lang.org/2026/01/21/crates-io-development-update/).
If you use an environment, its rules have to allow the release branches.

### Prepare the draft

`communique release stage` puts all files of a release into a draft on GitHub.
Only people who can write to the repository see a draft, so everything can still be checked
or thrown away.

```sh
communique release stage release/1.3.0 \
  --commit "$COMMIT" \
  --dir dist \
  --files files.txt \
  --packslip packslip.sigstore.json \
  --signer .github/workflows/release.yml@refs/heads/main \
  --title "v1.3.0: faster builds" \
  --notes-file notes.md
```

- `--files` lists the files in `--dir`, with their checksums in the format of
  `sha256sum`. Make the list in the job that builds the files. If a file is missing,
  empty, changed or not in the list, nothing is uploaded.
- `--packslip` is the signed list of the files, made with
  [packslip](https://packslip.dev). Its signature, signer, commit and files are
  checked. For a release without one, pass `--no-packslip`.
- `--dry-run` checks everything and changes nothing. It also works before the packslip
  is signed.
- `--json` prints the result with the list of all files in the draft, for `release
  publish --files`.

After the upload, GitHub's own checksums have to match the list.

**A half-filled draft is never published.** If the command stops halfway, it leaves an
incomplete draft, which `release publish` refuses. Run `release stage` again: it
**deletes every draft with this tag** and makes a new one. Once the release is public, it
changes nothing and fails. Don't publish the draft while the command runs, by hand
or in another job: GitHub can't promise that only a draft is deleted. In GitHub Actions,
give both jobs the same `concurrency` group.

### Publish crates and a draft

`communique release publish` takes a release that is ready and makes it public:
first the crates on crates.io, then the draft on GitHub. Publishing the draft also
makes the tag, so there is never a tag without a release.

```sh
communique release publish release/1.3.0 \
  --commit "$COMMIT" \
  --crates crates.txt \
  --files files.txt \
  --signer .github/workflows/release.yml@refs/heads/main \
  --dry-run # check everything, publish nothing
```

- `--commit` is the full hash of the tested commit. It has to be checked out if there
  are crates to publish.
- `--crates` lists the crates and the checksums that they had when they were
  compiled. Without crates, pass `--no-crates`.
- `--files` lists the files of the release and their checksums. If the release has
  none, pass `--no-files`. Then no draft is needed either, only `--notes-file`.
- `--signer` names the workflow and branch that must have signed the
  [packslip](https://packslip.dev), if there is one. Without it, any workflow of the
  repository may have. This needs the `packslip` command.

Both lists have the format of `sha256sum`. An empty list is an error.

**Nothing is published until all of this holds:**

1. The release branch is still at the commit.
2. The tag doesn't exist yet.
3. There is one draft for the tag, made for this commit, for example by `release
   stage`. It has exactly the listed
   files, and GitHub's own checksums are the listed ones.
4. The packslip is valid, has the right signer, and names this commit. Every file that it
   lists is in the release with that checksum. Files that it doesn't list are no error,
   since some releases have them on purpose. The command prints their names, also when
   there is no packslip at all.
5. crates.io doesn't have these versions of the crates with other content.
6. The crates pack to the listed checksums here too.

**Dependencies never see the token for crates.io.** `cargo publish` normally
compiles each crate once more, which runs the build scripts of all dependencies.
Compile the crates in an earlier job without secrets instead:

```sh
cargo package --workspace --locked
(cd target/package && sha256sum -- *.crate) > crates.txt
```

`release publish` packs them again without compiling anything, compares the
checksums, and uploads with `--no-verify`. Both jobs need the same version of cargo,
at least 1.90 for more than one crate. List only crates whose version is new. A crate that
kept its version since an earlier release packs to another checksum, because cargo
records the commit in it.

**When something fails, repeat the command.** It continues where it stopped:

| Stopped | What is public | The next run |
|---------|----------------|--------------|
| Before the first crate | Nothing | Checks everything again |
| Between two crates | Some crates | Skips the ones that crates.io has with the same checksum |
| After the crates | All crates | Publishes the draft |
| After the release | Everything | Changes nothing and succeeds |

If crates.io has one of the versions with another checksum, the command stops, because a
version can't be published twice.

A version such as `1.3.0-beta.1` becomes a pre-release. For others, GitHub compares
the versions, so a fix for an old version doesn't become the latest release.

### Tags that move

`moving_tags = ["v{major}"]` lets `v5` follow the releases 5.x. `release publish` moves these tags
once the release is public, always to the newest one: after publishing 5.1.3 later than 5.2.0, or
repeating an old run, `v5` is at 5.2.0. Prereleases don't move them. A template without `{major}`, such as
`"latest"`, follows the highest version of all. Only public releases on GitHub count, not a tag
alone.

## Finish it

```sh
communique release finish # or: communique release finish 1.3.0
```

It checks that the tag is on the commit that `release start` made, or on a later
one on top of it, and that the tagged commit is on the release branch. Then it merges the pull request into the newest
`main` with a merge commit. When no release is waiting, it does nothing and
succeeds, so it can run on a schedule.

### Wait for the checks

`main` may require checks that are still running on the release pull request:

```sh
communique release finish --wait
```

It first checks the tag and looks for conflicts. Then it waits until every check that
`main` requires has finished, and merges. If `main` requires none, it waits for those
in `checks`. When a check fails, or after 30 minutes, it merges nothing and fails. Repeat it
once the checks have passed. `--wait-minutes 60` waits longer.

### Only merge what was tested

Without more options, `release finish` merges the newest commit on the release
branch, also one that was pushed after the checks ran. Name the commit that passed:

```sh
communique release finish --tested-commit "$GITHUB_SHA"
```

If the branch is at another commit, nothing is merged and the command fails. This
also holds for a push that arrives while the command runs. The release stays
published. Run the command for the newer commit once its checks have passed. In a
workflow that runs on `release/**`, the push starts that run by itself.

The value has to be the full hash. The `release-finish` action passes the commit of
its workflow run by itself when the workflow runs on a release branch.

### A real merge commit

**It has to be a merge commit.** After a squash or a rebase, the tag wouldn't be
part of `main`, and changelog tools would lose track of the last release. Allow
merge commits in the repository settings, and in the branch ruleset if it limits
the merge methods.

### Conflicts

If the release conflicts with `main`, `release finish` merges nothing, names the
files and fails. Resolve it on the release branch with a merge, so that the tagged
commit stays in its history:

```sh
git fetch origin
git switch release/1.3.0
git merge origin/main
# resolve the conflicts and commit
git push
```

Run `communique release finish` again once the checks have passed. The published
release doesn't change.

The same helps when the rules of `main` require branches to be up to date before
merging: GitHub then refuses to merge the release until `main` is merged into it.
Better leave that rule off, because each merge to `main` makes the release outdated
again.

## In GitHub Actions

For production workflows, use the pinned [`release-start`, `release-commit`, `release-crates`, `release-stage`, `release-publish`, and `release-finish` actions](./github-actions.md#release-branches) — or [Shared Workflows](./shared-workflows.md) if your project only publishes crates. You can also call the CLI directly:

```yaml
name: Release

on:
  schedule:
    - cron: "0 9 * * *"
  workflow_dispatch:

permissions: {}

concurrency:
  group: release-start
  cancel-in-progress: false

jobs:
  start:
    runs-on: ubuntu-latest
    permissions:
      contents: read
    steps:
      - uses: actions/create-github-app-token@v3
        id: app
        with:
          app-id: ${{ vars.RELEASE_APP_ID }}
          private-key: ${{ secrets.RELEASE_APP_KEY }}
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install communique --locked
      - run: |
          git config user.name "release-bot"
          git config user.email "release-bot@users.noreply.github.com"
          communique release start
        env:
          GITHUB_TOKEN: ${{ steps.app.outputs.token }}
```

**`release start` needs another token than the built-in `GITHUB_TOKEN`.** GitHub
[starts no workflows](https://docs.github.com/actions/using-workflows/triggering-a-workflow#triggering-a-workflow-from-a-workflow)
for a push or a pull request made with the built-in one, so the checks of the
release would never run. Use a token of a GitHub App, or a personal access token,
with write access to contents and pull requests. Reading the required checks needs
read access to checks, commit statuses and metadata.

With an HTTPS remote on github.com, communiqué pushes with `GITHUB_TOKEN` too,
whatever credentials the checkout stored.

`release finish` works with the built-in token and the permissions
`contents: write` and `pull-requests: write`. Then the merge starts no workflows on
`main`. Use the other token if it should.

## Limits

- One release at a time for each repository.
- Git can't store a branch `release` next to `release/1.3.0`. Rename or delete it
  first.
- Don't run two of these commands at once. In GitHub Actions, use a `concurrency`
  group as above.
