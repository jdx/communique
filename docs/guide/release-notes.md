# AI Release Notes

`communique generate` turns git history, pull requests, and repository context into editorialized release notes. Instead of pasting commit titles, it equips an LLM with read-only tools to inspect diffs, files, PRs, and issues so the notes explain what actually changed for users.

It can print notes locally, save an editable draft with a coverage report and upgrade guide, update `CHANGELOG.md`, or publish directly to a GitHub or GitLab Release.

## How it works

1. Compares your target tag against the previous tag (detected automatically or passed explicitly).
2. Extracts PR or MR references from commit messages and fetches metadata from GitHub or GitLab when a token is configured.
3. Runs an agentic loop where the model can inspect diffs, search code (via `rg` when installed), and read repository files (with path-traversal protection).
4. Verifies links in the generated notes (skipped in `--dry-run`).
5. Outputs a detailed release narrative, a concise changelog entry, or both.

## Generate notes

Create a `communique.toml` first if you want project context and style defaults:

```sh
communique init
```

Generate notes for a tag:

```sh
communique generate v1.2.0
```

Specify the baseline tag explicitly when automatic selection isn't what you want:

```sh
communique generate v1.2.0 v1.1.0
```

Preview without publishing or verifying links, or write the output to a file:

```sh
communique generate v1.2.0 --dry-run
communique generate v1.2.0 --output RELEASE_NOTES.md
```

## Review, edit, and publish drafts {#review-edit-and-publish}

Save an editable JSON draft alongside a coverage report and migration guide:

```sh
communique generate v1.2.0 \
  --draft release.json \
  --review-report review.md \
  --migration-guide upgrade.md
```

Edit `release_title`, `release_body`, or `changelog` in `release.json`, then preview and publish without invoking the model again:

```sh
communique publish release.json --dry-run
communique publish release.json
```

- **Tag integrity check:** the draft records the repository, forge, tag, and `target_commit`. Before publishing, `communique publish` checks that the remote tag still points at that exact commit. A moved or missing tag stops publication so you regenerate and review rather than publish stale notes.
- **Offline dry run:** `publish --dry-run` is offline unless `--preserve-sections` is used (which fetches the existing release body to show the merged result).
- **Coverage report (`--review-report`):** lists every scoped commit as `included`, `omitted`, or `uncertain` with a source link and reason. Assessments are advisory; missing, duplicate, or invalid entries are marked uncertain, and label exclusions are listed separately.
- **Migration guide (`--migration-guide`):** documents affected users, upgrade steps, and verified before/after examples (or explicitly states no migration is needed). If the model omits a requested guide, generation fails before publishing.
- **Scope:** `communique publish` updates an existing GitHub Release (`GITHUB_TOKEN`) or updates/creates a GitLab Release (`GITLAB_TOKEN`). It does not write the draft's `changelog` field to disk. `--draft` cannot be combined with `--github-release` or `--gitlab-release`.

## Publish to GitHub or GitLab

Replace an existing GitHub Release body directly:

```sh
communique generate v1.2.0 --github-release
```

Create or update a GitLab Release (see the [GitLab guide](./gitlab.md) for self-managed instances):

```sh
communique generate v1.2.0 --gitlab-release
```

### Preserve hand-written release text {#preserve-hand-written-release-text}

Pass `--preserve-sections` with `--github-release`, `--gitlab-release`, or `--draft` to manage only the marked region of a release body:

```markdown
Installation instructions and announcements stay here.

<!-- communique:start -->
Generated release notes go here.
<!-- communique:end -->

Maintainer notes stay here too.
```

The model receives only the managed section as existing context and leaves surrounding hand-written text untouched. If markers aren't present yet, a marked section is appended to the existing body. Invalid or repeated markers cause an error, and the existing release title is preserved.

## Update `CHANGELOG.md`

Insert or replace a version section in `CHANGELOG.md`:

```sh
communique generate v1.2.0 --changelog
```

When `CHANGELOG.md` has an `## [Unreleased]` or `## Unreleased` heading, communiqué keeps it in place and inserts the new version immediately below it.

Use `--concise` when you want a short changelog summary instead of a full release narrative:

```sh
communique generate v1.2.0 --concise --changelog
```

::: tip Deterministic changelogs without an LLM
If you prefer PR authors to write structured entries checked in CI with no LLM calls, see [Changelog Entries](./changelog.md) (`communique changelog check` and `communique changelog write`). You can use structured changelogs for `CHANGELOG.md` and AI release notes for GitHub Releases together.
:::

## Monorepo packages & release channels {#package-releases}

Scope release notes to specific directories, tag patterns, channels, and changelog paths in `communique.toml`:

```toml
[packages.cli]
paths = ["crates/cli", "crates/shared"]
tag_pattern = "cli/v*"
channel = "stable"
changelog_path = "crates/cli/CHANGELOG.md"
```

```sh
communique generate cli/v2.0.0 --package cli --changelog
```

- `--path` replaces configured package paths and takes literal repository-relative files or directories (not globs). It filters the commits sent to the model; the model can still inspect other files for context and is instructed (not guaranteed) to describe only changes within the selected paths, so review the generated output before publishing.
- `--tag-pattern 'cli/v*'` filters baseline tags with Git glob syntax (candidates must be reachable from the target commit).
- `--channel stable` excludes prerelease tags such as `v2.0.0-beta.1`; `--channel all` (default) includes them.
- Explicit CLI flags override package defaults, and an explicit `PREV_TAG` overrides automatic baseline detection.

## Editorial label rules {#editorial-label-rules}

Control which pull or merge requests are included, excluded, or grouped by label in `communique.toml`:

```toml
[rules]
include_labels = ["release-note:include"]
exclude_labels = ["release-note:skip", "internal"]

[rules.categories]
"bug" = "Fixed"
"enhancement" = "Added"
```

Label rules match PR/MR references in commit subjects (`(#123)` on GitHub, `!123` on GitLab) and require `GITHUB_TOKEN` or `GITLAB_TOKEN`. Inaccessible PRs fail generation rather than silently ignoring rules. Include labels override exclude labels and the default internal-change filter; excluded commits are removed before prompting.

## Models & OpenAI-compatible gateways

Claude models (`claude-*`) use Anthropic (API key, [workload identity federation](./github-actions.md#anthropic-workload-identity-federation), [Claude Console login](./getting-started.md#claude-console-login), or [Claude subscription](./getting-started.md#claude-subscription)). All other models use the OpenAI-compatible provider.

::: info Default model data retention
The default model (`claude-opus-5-6`) requires an Anthropic account with [30-day data retention](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention#model-specific-data-retention-requirements). If your organization uses zero data retention without approval for this model, set `model = "claude-opus-5-5"` in `[defaults]`.
:::

### Custom base URLs

Point OpenAI-compatible requests at a local server or gateway with `OPENAI_BASE_URL`, `defaults.base_url`, or `--base-url` (CLI > config > env):

```sh
export OPENAI_BASE_URL="http://localhost:11434/v1"
communique generate v1.2.0 --model llama3
```

Empty environment values are ignored, and `OPENAI_BASE_URL` does not affect Anthropic requests.

### Custom HTTP headers

Send extra headers to OpenAI-compatible gateways via `OPENAI_CUSTOM_HEADERS` (a JSON object with string values) or repeatable `--header` flags:

```sh
export OPENAI_CUSTOM_HEADERS='{"copilot-integration-id":"copilot-developer-cli"}'

communique generate v1.2.0 --provider openai --model gpt-4.1 \
  --header 'copilot-integration-id: copilot-developer-cli'
```

CLI `--header` flags override `OPENAI_CUSTOM_HEADERS` case-insensitively (last repeated header wins), and custom headers can override default headers including `Authorization`. Invalid JSON or header syntax errors before sending a request. This applies only to the OpenAI provider.

### Responses API & reasoning models

Requests to `https://api.openai.com/v1` use the Responses API (`openai_api = "auto"`), which current reasoning models require for tool calls. Custom base URLs default to Chat Completions unless you pass `--openai-api responses` (or set `openai_api = "responses"` in `[defaults]`).

For a gateway deployment alias whose name doesn't reveal that it is a reasoning model, pass `--openai-reasoning always` so communiqué requests encrypted reasoning and replays it across tool calls:

```sh
communique generate v1.2.0 \
  --base-url https://gateway.example.com/openai/v1 \
  --model prod-reasoner \
  --openai-api responses \
  --openai-reasoning always
```

If an endpoint rejects `/responses`, communiqué reports the error instead of silently falling back to Chat Completions.

## Troubleshooting

- **Missing PR details:** confirm `GITHUB_TOKEN` (or `GITLAB_TOKEN`) is set and can read the repository.
- **Tags cannot be compared:** shallow clones miss tag history — fetch full history and tags with `git fetch --tags --unshallow` (or `fetch-depth: 0` in CI).
- **`CHANGELOG.md` update fails:** ensure the file has an `## [Unreleased]` or `## Unreleased` heading.
- **Model cannot search the repo:** install `ripgrep` (`rg`) on the runner or machine.
