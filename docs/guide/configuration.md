# Configuration

communiqué reads its repository configuration from `communique.toml` in the repository root. Generate a starter file with:

```sh
communique init
```

Every section is optional — configure only the parts of communiqué you use.

## Resolution order

Settings are resolved in this order:

1. CLI flags (or `COMMUNIQUE_CLAUDE` for `--claude`) — highest priority
2. `communique.toml`
3. Built-in defaults

## `[release]` {#release}

Controls the `communique release` commands — primarily [`start`, `stage`, `publish`, and `finish`](./release-branches.md). Other commands don't use `[release]`, but still reject invalid settings in it.

```toml
[release]
version = "cargo"
labels = ["release"]
every = "7d"
types = ["feat", "fix"]
```

| Key | Description | Default |
|-----|-------------|---------|
| `version` | `"cargo"` bumps a [crate or workspace](./release-branches.md#the-version-of-a-crate) automatically; `"tag"` [counts from the last tag](./release-branches.md#a-version-without-a-crate) | None |
| `version_files` | [Extra files](./release-branches.md#more-files-with-the-version) where `version` updates the version, such as `["package.json"]` | None |
| `after_version` | Shell command run after `version` updates files, with the new version in `COMMUNIQUE_VERSION` | None |
| `version_command` | Shell command that updates the version, changelog, and generated files | `release start` requires this, `version`, or `--version-command` |
| `base` | Branch releases start from and merge back into | Repository default branch |
| `tag` | Release tag name | `v{version}` |
| `moving_tags` | [Tags that follow the newest release](./release-branches.md#tags-that-move), such as `["v{major}"]` | None |
| `title` | Release commit and pull request title | `chore: release {version}` |
| `labels` | Labels applied to the release pull request | None |
| `checks` | Required check names a commit must pass on `base`; `[]` takes the newest commit | Checks required by `base` |
| `every` | Minimum interval between scheduled releases (`"7d"`, `"12h"`, `"2w"`). Used with [`--if-due`](./release-branches.md#release-on-a-schedule) | None |
| `types` | Conventional commit types required to trigger a scheduled release, such as `["feat", "fix"]`. Used with `--if-due` | All types |

With `format = 0`, `communique.toml` can also declare builds, archives, signing, and publishing steps for [`communique release plan`](./release-plan.md). In `format = 0`, `tag`, `title`, and `moving_tags` use Tera syntax (`{{ version }}` and `{{ major }}`) and unknown keys are errors across the whole file. That schema is experimental.

## `[review]` {#review}

Settings for [`communique review`](./review.md). For security, communiqué reads `[review]` from the **baseline commit** where the review starts — never from the new commit being reviewed — so a malicious change cannot weaken its own review.

```toml
[review]
model = "claude-opus-5-6"
claude = ["api", "subscription"] # default: [defaults].claude
max_cost = 10
```

| Key | Description | Default |
|-----|-------------|---------|
| `model` | Claude model to run the review with | `claude-opus-5-6` |
| `claude` | Billing order: `["api"]`, `["subscription"]`, or both | `[defaults].claude` (`["api"]`) |
| `max_cost` | Approximate upper bound in USD (at API prices) | `10` |

## Directives (`context` and `system_extra`) {#directives}

Top-level strings that steer [`communique generate`](./release-notes.md):

### `context`

Domain knowledge and audience context included in every release-note generation request:

```toml
context = """
This is a Rust CLI tool for managing cloud infrastructure.
Our users are DevOps engineers and SREs.
"""
```

### `system_extra`

Additional writing and tone instructions appended to the system prompt:

```toml
system_extra = """
Write in a direct, practical tone.
Call out breaking changes and migration steps first.
"""
```

## `[defaults]`

Default parameters for [`communique generate`](./release-notes.md). All values can be overridden with CLI flags.

```toml
[defaults]
model = "claude-opus-5-6"
max_tokens = 16384
repo = "owner/repo"
```

| Key | Description | Default |
|-----|-------------|---------|
| `model` | Model identifier | `claude-opus-5-6` |
| `max_tokens` | Maximum tokens per model response (billed on actual usage) | `16384` |
| `claude` | Claude billing order: `["api"]`, `["subscription"]`, or both. See [Claude subscription](./getting-started.md#claude-subscription). `COMMUNIQUE_CLAUDE` and `--claude` take the same comma-separated values | `["api"]` |
| `base_url` | Custom LLM API base URL (overridden by `--base-url`; takes precedence over `OPENAI_BASE_URL` for OpenAI-compatible models) | Provider default |
| `repo` | GitHub `owner/repo`, or GitLab `group/subgroup/project` when `forge = "gitlab"` | Auto-detected from git remote |
| `forge` | `github` or `gitlab` | Auto-detected from GitLab CI or `origin` remote |
| `forge_url` | HTTPS URL of a self-managed GitLab instance, e.g. `https://gitlab.example.com` | `CI_SERVER_URL` in GitLab CI, otherwise `origin` host |
| `openai_api` | `auto`, `chat-completions`, or `responses`. `auto` uses Responses for `https://api.openai.com/v1` and Chat Completions for custom base URLs; never falls back silently | `auto` |
| `openai_reasoning` | `auto`, `always`, or `never`. `auto` detects `gpt-5`+ and o-series names; use `always` for aliases hiding a reasoning model | `auto` |
| `prefetch_prs` | Include title, author, labels, and description of every PR/MR in the initial prompt (requires a forge token). Set `false` to fetch only on demand | `true` |

The default model requires an Anthropic account with [30-day data retention](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention#model-specific-data-retention-requirements). If your organization uses zero data retention without approval for this model, set `model = "claude-opus-5-5"`.

See the [GitLab guide](./gitlab.md) for GitLab.com and self-managed GitLab setup.

## `[packages.<name>]` {#package-releases}

Define scoped release-note settings and changelog destinations in a monorepo:

```toml
[packages.cli]
paths = ["crates/cli", "crates/shared"]
tag_pattern = "cli/v*"
channel = "stable"
changelog_path = "crates/cli/CHANGELOG.md"
```

Run with `communique generate cli/v2.0.0 --package cli --changelog`. See [Monorepo packages & release channels](./release-notes.md#package-releases) for details on path filtering, tag globs, and channels.

## `[rules]` {#editorial-label-rules}

Include, exclude, or categorize PRs and MRs in generated release notes by label:

```toml
[rules]
include_labels = ["release-note:include"]
exclude_labels = ["release-note:skip", "internal"]

[rules.categories]
"bug" = "Fixed"
"enhancement" = "Added"
```

Requires `GITHUB_TOKEN` (or `GITLAB_TOKEN`). See [Editorial label rules](./release-notes.md#editorial-label-rules).

## Review, edit, and publish {#review-edit-and-publish}

Draft workflows (`--draft`, `--review-report`, `--migration-guide`, `communique publish`) are documented in the [AI Release Notes guide](./release-notes.md#review-edit-and-publish).

### Preserve hand-written release text {#preserve-hand-written-release-text}

Using `--preserve-sections` to manage only the `<!-- communique:start -->` / `<!-- communique:end -->` region of a release body is documented in [AI Release Notes — Preserve hand-written release text](./release-notes.md#preserve-hand-written-release-text).
