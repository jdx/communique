# Configuration

communiqué is configured via a `communique.toml` manifest in your repository root. Generate one with:

```sh
communique init
```

## Directives

### `system_extra`

Additional instructions injected into the system prompt. Use this to shape the tone, style, or conventions of your output.

```toml
system_extra = """
Write in a casual, friendly tone.
Always mention breaking changes prominently.
"""
```

### `context`

Supplemental context included in every generation request. Useful for project descriptions or domain knowledge the agent should always have access to.

```toml
context = """
This is a Rust CLI tool for managing cloud infrastructure.
Our users are DevOps engineers and SREs.
"""
```

### `[defaults]`

Default parameters for generation. All values can be overridden via CLI flags.

```toml
[defaults]
model = "claude-opus-5-6"
max_tokens = 16384
repo = "owner/repo"
```

| Key | Description | Default |
|-----|-------------|---------|
| `model` | Model identifier | `claude-opus-5-6` |
| `max_tokens` | Maximum tokens permitted per model response (billing is based on actual usage) | `16384` |
| `claude` | How to pay for Claude models: `["api"]`, `["subscription"]`, or both in the order to use them. The second takes over when the first reaches a usage limit. See [Claude subscription](./getting-started#claude-subscription). `COMMUNIQUE_CLAUDE` and `--claude` take the same names separated by a comma | `["api"]` |
| `repo` | GitHub `owner/repo`, or a GitLab `group/subgroup/project` path when `forge = "gitlab"` (a `repo` without `forge` is treated as GitHub) | Auto-detected from git remote |
| `forge` | `github` or `gitlab` | Auto-detected from GitLab CI or the git remote |
| `forge_url` | HTTPS web URL of a self-managed GitLab instance, e.g. `https://gitlab.example.com` | `CI_SERVER_URL` in GitLab CI, otherwise the `origin` remote's host (required when that remote is not on the GitLab instance) |
| `openai_api` | OpenAI API to call: `auto`, `chat-completions`, or `responses`. `auto` uses Responses for `https://api.openai.com/v1` and Chat Completions for custom base URLs. Errors from the selected API are reported, never retried on the other | `auto` |
| `openai_reasoning` | Whether the OpenAI model is a reasoning model: `auto`, `always`, or `never`. `auto` detects `gpt-5`+ and o-series model names; set `always` for deployment names or aliases that hide a reasoning model. Reasoning models get encrypted reasoning on Responses and `max_completion_tokens` on Chat Completions | `auto` |
| `prefetch_prs` | Include the title, author, labels and description of every pull or merge request in the release in the first prompt, so the model does not spend a turn fetching each one. Needs a forge token. Set to `false` to have the model fetch only the ones it asks for | `true` |

The default model needs an Anthropic account with [30-day data retention](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention#model-specific-data-retention-requirements). If your organization uses zero data retention and hasn't been approved for this model, the API returns a 400 error; set `model = "claude-opus-5-5"` instead.

See the [GitLab guide](./gitlab.md) for GitLab.com and self-managed GitLab.

### `[review]`

Settings of [`communique review`](./review.md): `model`, `claude` and `max_cost` in dollars. It takes
them from the commit where the review starts, not from the one that it reads.

```toml
[review]
model = "claude-opus-5-6"
claude = ["api", "subscription"]  # default: `claude` in [defaults]
max_cost = 10
```

### `[release]`

Settings of the `communique release` commands, mainly of
[`start` and `finish`](./release-branches.md). Other commands don't use them, but
also stop at a mistake in them.

```toml
[release]
version_command = "./scripts/prepare-release"
labels = ["release"]
```

| Key | Description | Default |
|-----|-------------|---------|
| `version` | `"cargo"` lets communiqué [set the version of a crate or a workspace](./release-branches.md#the-version-of-a-crate), `"tag"` [counts from the last tag](./release-branches.md#a-version-without-a-crate) | None |
| `version_files` | [More files](./release-branches.md#more-files-with-the-version) in which `version` replaces the version, such as `["package.json"]` | None |
| `after_version` | Shell command that runs after `version` has changed the files, with the new version in `COMMUNIQUE_VERSION` | None |
| `version_command` | Shell command that updates the version, changelog and generated files | `release start` needs this, `version` or `--version-command` |
| `base` | Branch that releases start from and are merged back into | The repository's default branch |
| `tag` | Name of the release tag | `v{version}` |
| `moving_tags` | [Tags that follow the newest release](./release-branches.md#tags-that-move), such as `["v{major}"]` | None |
| `title` | Title of the release commit and pull request | `chore: release {version}` |
| `labels` | Labels for the release pull request | None |
| `checks` | Names of the checks that a commit must have passed. An empty list takes the newest commit | The checks that `base` requires |
| `every` | Shortest time between two scheduled releases, such as `"7d"`, `"12h"` or `"2w"`. Only for [`--if-due`](./release-branches.md#release-on-a-schedule) | None |
| `types` | A scheduled release needs at least one commit of these types, such as `["feat", "fix"]`. Only for `--if-due` | All types |

With `format = 0`, the file can also say what a release builds and publishes. See
[Planning a release](./release-plan.md). `tag` and `title` are then written with
`{{ version }}` instead of `{version}`, and `moving_tags` with `{{ major }}` instead of
`{major}`. That part isn't stable yet.

## Resolution Order

Configuration is resolved with the following precedence:

1. CLI flags, or `COMMUNIQUE_CLAUDE` for `--claude` (highest priority)
2. `communique.toml` defaults
3. Built-in defaults

## Package releases

Define separate scopes and changelog destinations in a monorepo:

```toml
[packages.cli]
paths = ["crates/cli", "crates/shared"]
tag_pattern = "cli/v*"
channel = "stable"
changelog_path = "crates/cli/CHANGELOG.md"
```

Run `communique generate cli/v2.0.0 --package cli --changelog`.
CLI `--path` values replace the configured paths; other explicit flags override
individual package defaults. Paths are literal repository-relative files or
directories, not glob patterns. The model can inspect other files for context,
but is instructed to describe only changes in the filtered commit list.

`--tag-pattern 'cli/v*'` filters candidate baseline tags using Git's glob syntax.
Candidates must be reachable from the target commit. `--channel stable` excludes
prerelease tags (such as `v2.0.0-beta.1`); `--channel all` includes them
and is the default. An explicit previous reference takes precedence over automatic
selection. The selected range is printed before generation.

## Editorial label rules

```toml
[rules]
include_labels = ["release-note:include"]
exclude_labels = ["release-note:skip", "internal"]

[rules.categories]
"bug" = "Fixed"
"enhancement" = "Added"
```

Rules use labels from PR references in commit subjects (`(#123)`). They require
`GITHUB_TOKEN`; inaccessible PRs cause generation to fail rather than silently
ignore the rules. Include labels override exclude labels and the default filter
for internal changes. Excluded commits are removed from the initial change list;
inclusion and category rules are supplied as explicit model instructions.
Commits without recognized PR references use the normal editorial policy.

## Review, edit, and publish

```sh
communique generate v2.0.0 --draft release.json --review-report review.md \
  --migration-guide upgrade.md
# Edit release_title, release_body, or changelog in release.json.
communique publish release.json --dry-run
communique publish release.json
```

The JSON draft records the repository, tag, target commit, previous reference,
title, body, changelog, and review. Publishing uses the edited title and body
without another model request. Before updating, it resolves the remote tag and
requires it to match the commit recorded when generation began. A moved or missing
tag stops publication; regenerate and review the draft before trying again.
The plain `--dry-run` preview is offline and does not check the remote tag.
Publishing updates an existing GitHub Release and requires
`GITHUB_TOKEN`; on GitLab it updates or creates the tag's release and requires
`GITLAB_TOKEN`. It does not write the saved changelog to disk. Draft generation
cannot be combined with `--github-release` or `--gitlab-release`.

Coverage reports list each scoped commit as included, omitted, or uncertain with
a source link and reason. Model assessments are advisory; missing, duplicate, or
invalid assessments become uncertain, and explicit label exclusions are recorded
separately. A requested migration guide contains affected users, upgrade steps,
and verified examples, or an explicit statement that no migration is needed.
If the model fails to return a requested guide, generation fails before publishing.

### Preserve hand-written release text

Use `--preserve-sections` with `--github-release`, `--gitlab-release`, or `--draft` to manage only this
part of a release:

```markdown
Installation instructions and announcements stay here.

<!-- communique:start -->
Generated release notes go here.
<!-- communique:end -->

Maintainer notes stay here too.
```

The model receives only managed content as existing-release and style context,
and is instructed to omit markers and surrounding hand-written text.
If markers are absent, a marked section is appended to the existing body. Invalid
or repeated markers cause an error. The existing release title is preserved in
this mode. `publish --dry-run` fetches the existing release when merging a marked
section, so that preview requires GitHub or GitLab authentication too.
