# Getting Started

communiqué is a security-first release toolkit. It covers the full path from pull request to published release:

| Capability | Commands / Actions | Needs an LLM? | Guide |
|------------|-------------------|---------------|-------|
| **Structured PR changelogs** | `changelog check`, `edit`, `preview`, `write`; `changelog-check` | No | [Changelog Entries](./changelog.md) |
| **Release branches & publishing** | `release start`, `stage`, `publish`, `finish`; `release-*`, shared workflows | No | [Release Branches](./release-branches.md) |
| **macOS signing & notarization** | `release sign`; `release-sign` | No | [Signing for macOS](./signing-macos.md) |
| **Passkey release site** | Self-hosted Cloudflare Worker (`release-site/`) | No | [Release Site](./release-site.md) |
| **Declarative release plans** | `release plan`, `release compare` (`format = 0`, experimental) | No | [Release Plan](./release-plan.md) |
| **Pre-release malware review** | `review`; `release-review` | Claude | [Release Review](./review.md) |
| **AI release notes** | `generate`, `publish`; `release-notes` | Claude or OpenAI-compatible | [AI Release Notes](./release-notes.md) |

Every piece works on its own. You can adopt just PR changelog checks, just AI release notes, just macOS signing, just the passkey release site, or wire the whole pipeline together.

## Installation

Install with [mise](https://mise.jdx.dev) (recommended):

```sh
mise use communique
```

Or with Cargo:

```sh
cargo install communique
```

Pre-built binaries for macOS, Linux, and Windows are available on the [GitHub releases page](https://github.com/jdx/communique/releases).

In GitHub Actions, prefer communiqué's [dedicated actions](./github-actions.md) or [shared workflows](./shared-workflows.md) — each installs a pinned release binary verified against GitHub's signed file list instead of compiling from source.

### Agent skills

Packslip releases bundle two skills for coding agents:

- `communique` — release ranges, drafts, changelogs, and publishing
- `communique-pr` — writing PR titles, descriptions, and `## Changelog` sections

Install via packslip and sync them into your agent's skill directory:

```sh
mise use packslip:github.com/jdx/communique
mise skills sync --dir .agents/skills
```

The generated links are local to your installation; keep them out of version control and run `mise skills sync` again after upgrading communiqué.

## Pick your starting point {#quick-start}

### Automate releases on GitHub

Add `[release]` to `communique.toml` (or run `communique init` to create one):

```toml
[release]
version = "cargo" # or "tag", or version_command = "./scripts/prepare-release"
every = "7d"
types = ["feat", "fix"]
```

Preview and cut a release branch from the latest passing commit on `main`:

```sh
communique release start --dry-run
communique release start
```

- For crate-only Rust repos, [Shared Workflows](./shared-workflows.md) wire up start, compile, notes, review, publish, and merge-back in two short workflow files.
- For binaries, custom builds, or macOS signing, see [Release Branches](./release-branches.md), [Signing for macOS](./signing-macos.md), and [GitHub Actions](./github-actions.md).

### Enforce PR changelog entries

Add `jdx/communique/changelog-check` to pull requests with no API keys or secrets, then build `CHANGELOG.md` from merged PRs and `changes/` files:

```sh
communique changelog preview
communique changelog write 1.2.0
```

See [Changelog Entries](./changelog.md).

### Review changes & gate publishing with a passkey

Run a pre-release malware smoke test over changed text files and new crates.io dependencies (binary, oversized, or unreadable material is skipped and listed under **Not read** in the report — always inspect that section):

```sh
communique review v1.2.0 --dry-run
communique review v1.2.0 --output review.md
```

See [Release Review](./review.md) for coverage details and limits. Deploy the self-hosted [Release Site](./release-site.md) on Cloudflare Workers to hold GitHub Actions publishing jobs until you confirm the exact commit, version, and workflow with a passkey on your phone.

### Generate AI release notes

<span id="1-initialize-your-config"></span><span id="2-generate-release-notes"></span><span id="3-publish-to-github"></span><span id="how-it-works"></span>Draft editorialized notes for a tag, inspect them locally, or publish to GitHub or GitLab:

```sh
communique init
communique generate v1.2.0 --draft release.json
communique publish release.json --dry-run
communique publish release.json
```

On GitHub, `communique publish` updates an existing GitHub Release for the tag (create the release first — a plain `--dry-run` does not check whether one exists). On GitLab, `publish` updates an existing release or creates one for the tag.

See [AI Release Notes](./release-notes.md) for drafts, coverage reports, migration guides, `--preserve-sections`, monorepos, and provider options.

## Prerequisites {#prerequisites}

What you need depends on which commands you run:

- **`changelog` commands** and **`release plan`**: local git history only, no tokens or LLM keys.
- **`release start / stage / publish / finish`**: `GITHUB_TOKEN` (and git 2.38+). In CI, `release start` needs a GitHub App token or PAT so GitHub runs checks on the release branch.
- **`release sign`**: macOS with Apple Developer ID certificate and App Store Connect notary credentials (see [Signing for macOS](./signing-macos.md)).
- **`review`**: Claude credentials (API key, workload identity federation, Console login, or Claude subscription) and optionally `GITHUB_TOKEN`.
- **`generate`**: LLM credentials (Anthropic or OpenAI-compatible), plus `GITHUB_TOKEN` or `GITLAB_TOKEN` for PR/MR context and release publishing.
- **`publish`**: `GITHUB_TOKEN` or `GITLAB_TOKEN` to publish a saved draft — no LLM credentials. A plain `--dry-run` needs no credentials unless the draft uses `--preserve-sections`.

### GitHub & GitLab tokens

For GitHub features (reading PR details, release branches, publishing releases):

```sh
export GITHUB_TOKEN="$(gh auth token)"
```

Or create a [personal access token](https://github.com/settings/tokens) with `repo` (or `public_repo` for public repositories).

For GitLab.com and self-managed GitLab (release notes only), set `GITLAB_TOKEN` with the `api` scope. See the [GitLab guide](./gitlab.md).

### LLM provider credentials

For `communique generate` (and `communique review`, which uses Claude):

```sh
# For Claude models (default)
export ANTHROPIC_API_KEY="sk-ant-..."

# For OpenAI-compatible providers (`generate` only)
export OPENAI_API_KEY="sk-..."
```

The provider is auto-detected from the model name: `claude-*` models use Anthropic; everything else uses the OpenAI-compatible provider path.

In GitHub Actions, Claude models can authenticate without storing a long-lived API key via [Anthropic workload identity federation](./github-actions.md#anthropic-workload-identity-federation).

### Claude Console login {#claude-console-login}

On your own machine, communiqué can use your Claude Console login instead of an API key. [Install Anthropic's `ant` CLI](https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart), then sign in once:

```sh
ant auth login
communique generate v1.2.0 --dry-run
```

communiqué gets a short-lived access token from `ant auth print-credentials --access-token` and doesn't store it. Usage is billed to the workspace you chose when signing in. To use another `ant` profile, set `ANTHROPIC_PROFILE`.

communiqué uses the first Anthropic credential it finds:

1. `ANTHROPIC_API_KEY`
2. [Workload identity federation](./github-actions.md#anthropic-workload-identity-federation)
3. `ANTHROPIC_AUTH_TOKEN`, sent as a bearer token
4. The Claude Console login

[Anthropic's own tools](https://platform.claude.com/docs/en/manage-claude/wif-reference#credential-precedence) use the same order, except they put `ANTHROPIC_AUTH_TOKEN` and an explicit `ANTHROPIC_PROFILE` before federation.

The Console login is only sent to `https://api.anthropic.com`. With a custom `base_url`, set `ANTHROPIC_API_KEY` or `ANTHROPIC_AUTH_TOKEN`.

### Claude subscription {#claude-subscription}

communiqué can also run `generate` and `review` using your Claude subscription through the official [`claude` program](https://code.claude.com/docs/en/setup):

```sh
claude auth login
communique generate v1.2.0 --dry-run --claude subscription
```

List both billing paths so the second takes over automatically when the first hits a usage limit:

```toml
# communique.toml
[defaults]
claude = ["subscription", "api"]  # or ["api", "subscription"]
```

`api` is the default. To override per machine instead of in `communique.toml`, set `COMMUNIQUE_CLAUDE=subscription,api`. For `communique review`, config settings are read from the **baseline release** (not the current checkout), so adding `claude` to `communique.toml` takes effect starting with the next release; pass `--claude` for an immediate override.

- **When it switches:** only at a lasting limit — a session, weekly, or model limit (or the start of paid extra usage) for the subscription, or exhausted credits / a spending limit for the API. Turn off automatic credit reloads or set a [spending limit](https://platform.claude.com/docs/en/api/rate-limits#setting-your-own-spend-limit) if you want the subscription to take over from the API. In `generate`, notes restart from scratch; in `review`, finished parts are not reread.
- **When it doesn't:** transient rate limits are retried, and sign-in or other errors fail directly. Without `api` in the list, the API is never called.
- **Isolation:** `claude` receives only communiqué's own read-only tools (none for `review`), none of your local `claude` settings or project instructions, and no `ANTHROPIC_*` variables. communiqué never sees the subscription's credentials.
- **Limits:** applies only to Claude models, and `base_url` affects only the API. On headless machines or in CI, create a token with `claude setup-token` and pass it as `CLAUDE_CODE_OAUTH_TOKEN`.

communiqué reports which billing path produced the output.
