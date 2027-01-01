# Changelog Entries

A title such as `feat(proxy): block the Keychain` says what was done, but not what
users have to do about it. `communique changelog check` lets every pull request say
that itself, in a short section of its description:

```md
## Changelog

- Changed: The macOS sandbox now blocks the Keychain, so tools that sign in through
  it appear signed out.
  Upgrade: To allow it again, set `sandbox_allow_keychain = true`.
```

The check needs no model and no API key. It works without the rest of communiqué.

[`communique changelog preview`](#see-the-next-release) shows what the next release
says, and [`communique changelog write`](#write-changelog-md) puts it into `CHANGELOG.md`.

## Set it up

Add a workflow:

```yaml
name: Changelog

on:
  pull_request:
    types: [opened, edited, synchronize, reopened]

permissions:
  contents: read

jobs:
  changelog:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          filter: blob:none
          persist-credentials: false
      - uses: jdx/communique/changelog-check@v1.19.0
        with:
          warn-only: true
```

- **`edited` is important.** GitHub doesn't run workflows for a changed description
  by default.
- **The whole history is needed** to know what is released already. `blob:none` leaves
  out the content of old files.
- **Remove `warn-only`** when everybody is used to it. Then a missing or wrong entry
  fails the check.
- **Pull requests from forks work too,** because the check needs no secret.

| Input | Description |
|-------|-------------|
| `version` | Exact communiqué version. The default is the version of the action |
| `warn-only` | `true` shows the problems without failing |

The outputs are `status`, which is `ok` or `failed`, and `result` with the entries and
problems as JSON.

In the settings of the repository, choose "Pull request title and description" as the
default message for squash commits. The entries are then in git.

## Which pull requests need an entry

| Pull request | Entry |
|--------------|-------|
| `feat`, `fix`, `perf` and `security` | Required |
| Any other conventional type, such as `chore` or `docs` | Optional, except for the advisories below |
| A title that isn't a conventional commit | Required |
| Scope `deps`, if only files such as `Cargo.lock` or `package.json` changed | Optional, unless the title names a security advisory. Then it's required for every type |
| A revert | Required if the reverted change is in a release |

`None` is a valid answer if users don't notice the change:

```md
## Changelog

None
```

The entry can also stand in [a file](#entries-in-files) that the pull request adds.
A pull request that only changes such files needs no entry.

## Kinds

| Kind | For |
|------|-----|
| `Breaking` | A normal setup stops working until the user acts |
| `Removed` | Something is gone, as an earlier release announced |
| `Security` | A weakness that affected users is closed |
| `Added` | Something new |
| `Changed` | Works differently, or faster |
| `Deprecated` | Still works, but will go away |
| `Fixed` | Works as it was meant to |

These lines can follow the text of an entry. Each starts on a new line:

| Line | Meaning |
|------|---------|
| `Upgrade:` | What to do. Required for `Breaking` and `Deprecated`. One code block can follow it |
| `Removal:` | The version or date from which a `Deprecated` thing may be gone |
| `Package:` | The package, if the change isn't in the main program |

### Breaking changes

`Breaking` and a `!` in the title belong together, and one without the other is an
error. A change of an experimental feature is `Breaking (experimental)`. The
title then has no `!`, unless the section also has a plain `Breaking` entry.

### Planned removals

A deprecation says when the old way ends:

```md
## Changelog

- Deprecated: `example run --all` is replaced by `example run --every`.
  Upgrade: Use `--every`. It takes the same values.
  Removal: 3.0.0
```

The later removal names that pull request, as in `- Removed #123: …`. The check looks
for its commit, which has to be in a release. It doesn't check yet whether the version
or date in `Removal:` has been reached.

### Several pull requests for one change

If a pull request belongs to a change that isn't released yet, it names the one with
the entry. That includes fixes for bugs that no release had:

```md
## Changelog

Part of #123
```

If #123 is in a release already, that's an error, because users have seen the bug.

A release is every tag that ends in a version, such as `v1.2.3` or `cli/v1.2.3`.
Prereleases and moving tags such as `v1` don't count.

## Check it before you open the pull request

```sh
communique changelog check description.md --title "fix(proxy): keep connections open"
```

`-` reads the description from standard input, and `--json` prints the result as JSON.

## Entries in files

After the merge, git has the description, so editing it on GitHub changes nothing. Until
the release, correct it with a file:

```sh
communique changelog edit 123
```

This creates `changes/123.md` with the present entries of #123, or with its title if it
has none. If the entries are in a file already, it names that file. Edit the file and commit it. It counts instead of the description, and has the
same lines without the heading:

```md
- Changed: The macOS sandbox now blocks the Keychain.
  Upgrade: To allow it again, set `sandbox_allow_keychain = true`.
```

`None` in the file takes the change out of the changelog. A file for something that is
released already is an error. Correct the changelog itself then.

**A file with any other name adds entries,** such as `changes/new-installer.md`. That
helps in two cases:

- **You merge without squashing,** or your forge doesn't copy the description into the
  commit. Then each pull request adds such a file. In a merge commit, the file speaks for
  the whole pull request, so its other commits aren't listed. After a rebase, git doesn't
  know which commits belonged together. The file only speaks for the commit that adds it,
  so give the others a `## Changelog` section with `None`.
- **An entry belongs to no pull request.**

Only Markdown files directly in `changes/` count, and `README.md` doesn't.
`changelog write` deletes the files that a release used. The preview names the ones that
are left.

## See the next release

```sh
communique changelog preview
```

This collects the entries of all commits since the last release and of the files in
`changes/`, also of those that aren't committed yet. It prints them as they would appear
in a changelog, and changes no file:

```md
## [Unreleased](https://github.com/example/app/compare/v1.4.0...HEAD)

### Before you upgrade

- The macOS sandbox now blocks the Keychain, so tools that sign in through it appear
  signed out. To allow it again, set `sandbox_allow_keychain = true`.
  ([#12](https://github.com/example/app/pull/12))

### Fixed

- Keep connections open ([#14](https://github.com/example/app/pull/14))
```

- **"Before you upgrade" comes first.** It has every `Breaking` and `Removed` entry, and
  all others with an `Upgrade:` line except deprecations.
- **A change without an entry is listed with its title,** as #14 is here. So the preview
  works before anybody has written an entry. The types `feat`, `fix`, `perf` and
  `security` are listed, and so are titles without a type. A title with `!` is listed as
  breaking, whatever its type. Other types and dependency updates are left out, unless
  the update names a security advisory.
- **`Part of #12` adds a number** to the entry of #12.
- **A revert removes both changes** if no release had the first one. If the revert has an
  entry of its own, that one stays. A revert of something released always needs one.
- **Removals that are due are named** on standard error. That's when the last release
  has reached the version in a `Removal:` line, or the last commit its date.

`--explain` lists what is left out and why. `--json` prints everything as data.

To see a release that exists already, name its tag. The release before it is found by
its tag, or named with `--from`:

```sh
communique changelog preview v1.4.0 --from v1.2.0
```

The command needs the full history. If the tags of your repository have names in front,
such as `cli/v1.2.3`, the next release is compared with the last tag without a name. If
every tag has a name, and it's the same one, the last of them is used. If the names
differ, use `--from`.

## Write `CHANGELOG.md` {#write-changelog-md}

```sh
communique changelog write 1.5.0
```

This puts what the preview shows into `CHANGELOG.md`, with the version and today's date.
The new section goes above the last release and below an `[Unreleased]` section.
Everything else in the file stays as it is. The files in `changes/` that the release used
are deleted. Nothing is committed.

- **It prints the section,** for example for the description of a release pull request.
- **Running it again changes nothing.** If the changelog has the version already, it only
  prints that section. To write it again, undo the first run with
  `git restore CHANGELOG.md`, and `git restore changes` if it deleted files. If it created
  the changelog, delete that instead. If the first run is committed, revert that commit.
- **The link gets the prefix of the last tag.** After `v1.4.0`, the version `1.5.0` links to
  `v1.5.0`. For a tag with a name, pass the whole tag, such as `cli/v1.5.0`.
- **It stops before it changes anything** if a file in `changes/` can't be read or isn't
  committed, or if the version isn't newer than the last release.
- **Prereleases such as `2.0.0-rc.1` can't be written.** Their changes belong to the
  finished version.

Commit the changelog and the deleted files together, in a commit of their own. The tag
can be on that commit or on a later one: `communique changelog preview v1.5.0` finds the
files there and shows the same entries again.

Don't add them to a merge commit, and don't remove the section and put it back by hand.
`CHANGELOG.md` stays right then, but a later preview of that release can miss a file or
show an older version of it.

With [release branches](/guide/release-branches), call it in the version command.

## Teach your coding agent

`communique changelog guide` prints rules for the title, the description and the
entries. Agents get the same text as the skill `communique-pr`, which comes with
communiqué's packslip:

```sh
mise use packslip:github.com/jdx/communique
mise skills sync --dir .agents/skills
```
