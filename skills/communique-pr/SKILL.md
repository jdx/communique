---
name: communique-pr
description: Write the title and description of a pull request, with its `## Changelog` section, in a repository that uses communique. Use before opening a pull request, when editing its title or description, after new commits change what it does, and when the changelog check fails.
---

# Pull request descriptions

The description becomes the commit message, the changelog entry and the source for
the release notes. Write it for a user of the project who has seen neither the diff
nor the conversation that led to it. The repository's own rules, for example in
`AGENTS.md`, come first.

## Title

`<type>[optional scope][!]: <description>`, for example
`fix(proxy): keep connections open during a reload`.

- Name what changes for users, not the work: not "address feedback" or "fix CI".
- `!` means that something breaks. It belongs together with a `Breaking` entry.

## Description

1. Start with the problem or use case, and what users can do now.
2. Make it concrete. For something new, show a small working example and its
   result. For a fix, say what triggered the bug, and what happens before and after.
3. Name new settings, their defaults, supported platforms and other limits.
4. Say briefly how it was tested and what wasn't. Never invent output or numbers.

Leave out work logs, lists of commits and abandoned approaches. Compare the title
and the description with the whole diff before you ask for a review, and again after
every push that changes what the pull request does.

## The changelog section

`feat`, `fix`, `perf` and `security` need one. Other types can have one.

```md
## Changelog

- Added: `example run --watch` starts again whenever a file changes.
- Changed: The sandbox now blocks the Keychain, so tools that sign in through it
  appear signed out.
  Upgrade: To allow it again, set `sandbox_allow_keychain = true`.
```

| Kind | For |
| --- | --- |
| `Breaking` | A normal setup stops working until the user acts. Use it sparingly: it makes a major version |
| `Removed` | Something is gone, as an earlier release announced |
| `Security` | A weakness that affected users is closed |
| `Added` | Something new |
| `Changed` | Works differently, or faster |
| `Deprecated` | Still works, but will go away |
| `Fixed` | Works as it was meant to |

- Say what is different for the user, in one to three sentences. Name the command,
  setting or file. Leave out how the code does it.
- Several changes get several entries.
- A new default, a stricter check or different output is `Changed` with an
  `Upgrade:` line, not `Breaking`.

### Lines that can follow the text

Each starts on a new line:

- `Upgrade:` says what to do. `Breaking` and `Deprecated` need it. One code block can
  follow it, indented like the text.
- `Removal:` names the version or date from which a `Deprecated` thing may be gone,
  such as `3.0.0` or `2027-06-01`.
- `Package:` names the package, if the change isn't in the main program.

### Experimental features

Add `(experimental)` to the kind if the documentation already calls the feature
experimental. The title then has no `!`, unless the section also has a plain `Breaking`
entry:

```md
## Changelog

- Breaking (experimental): `[groups]` no longer accepts `schedule`.
  Upgrade: Move it to the workflow that runs the command.
```

### Planned removals

Announce the removal in one release:

```md
## Changelog

- Deprecated: `example run --all` is replaced by `example run --every`.
  Upgrade: Use `--every`. It takes the same values.
  Removal: 3.0.0
```

Later, name the pull request that announced it. Without an announcement that was
released, a removal is `Breaking`.

```md
## Changelog

- Removed #123: `example run --all` is gone.
```

### Without an entry

`None` means that users don't notice the change:

```md
## Changelog

None
```

`Part of` means that it belongs to a change that isn't released yet. That includes
fixes for bugs that no release had. Name the pull request with the entry:

```md
## Changelog

Part of #123
```

### Keep it readable for the check

- The section ends at the next heading, horizontal line, comment or paragraph. None of
  them can stand inside an entry.
- An entry is one paragraph, without lists or empty lines inside.

## Correct it after the merge

Git has the description then, so editing it changes nothing. Before the release, run
`communique changelog edit 123`, change the entries in `changes/123.md`, and open a pull
request with that file. After the release, correct the changelog itself.

If the repository keeps its entries in files, add one with a name of your own, such as
`changes/new-installer.md`, instead of the section. It has the same lines without the
heading.

## Check it

Write the description to a file, and check it before you open or edit the pull
request:

```sh
communique changelog check description.md --title "fix(proxy): keep connections open during a reload"
```

Fix every error. Read the warnings too: they point to changes that users may have
to act on. If you aren't sure whether something breaks for users, ask instead of
guessing.
