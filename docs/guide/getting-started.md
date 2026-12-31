# Getting Started

## Installation

Install with [mise](https://mise.jdx.dev) (recommended):

```sh
mise use communique
```

Or with cargo:

```sh
cargo install communique
```

Pre-built binaries for macOS, Linux, and Windows are also available on the [GitHub releases page](https://github.com/jdx/communique/releases).

## Prerequisites

communiqué needs an API key for the LLM provider that will generate your release notes. Set one of the following:

```sh
# For Claude models (default)
export ANTHROPIC_API_KEY="sk-ant-..."

# For OpenAI-compatible providers
export OPENAI_API_KEY="sk-..."
```

The provider is auto-detected from the model name: `claude-*` models use Anthropic, everything else uses OpenAI-compatible endpoints.

In CI, Claude models can authenticate without a stored API key through [Anthropic workload identity federation](./github-actions#anthropic-workload-identity-federation).

### Claude Console login

On your own machine, communiqué can use your Claude Console login instead of an API key. [Install Anthropic's `ant` CLI](https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart), then sign in once:

```sh
ant auth login
communique generate --dry-run
```

communiqué gets a short-lived access token from `ant auth print-credentials --access-token` and doesn't store it. Usage is billed to the workspace that you chose when you signed in. To use another `ant` profile, set `ANTHROPIC_PROFILE`.

communiqué takes the first of these that is configured:

1. `ANTHROPIC_API_KEY`
2. [Workload identity federation](./github-actions#anthropic-workload-identity-federation)
3. `ANTHROPIC_AUTH_TOKEN`, sent as a bearer token
4. The Claude Console login

[Anthropic's own tools](https://platform.claude.com/docs/en/manage-claude/wif-reference#credential-precedence) use the same order, except that they put `ANTHROPIC_AUTH_TOKEN` and a profile set with `ANTHROPIC_PROFILE` before federation.

The login is only sent to `https://api.anthropic.com`. With another `base_url`, set `ANTHROPIC_API_KEY` or `ANTHROPIC_AUTH_TOKEN`.

### Claude subscription

communiqué can also generate notes with your Claude subscription. It runs the official [`claude` program](https://code.claude.com/docs/en/setup), which you sign in to once:

```sh
claude auth login
communique generate --dry-run --claude subscription
```

List both ways to pay, and the second one takes over when the first reaches a usage limit:

```toml
# communique.toml
[defaults]
claude = ["subscription", "api"]  # or ["api", "subscription"]
```

`api` is the default. It uses the credentials described above. To choose for one computer instead of a repository, set `COMMUNIQUE_CLAUDE=subscription,api` in its environment.

- **When it switches:** only at a limit that lasts. For the subscription that is a session, weekly or model limit, or the start of paid extra usage. For the API it is used-up credits or a spending limit, so turn off automatic credit reloads or set a [spending limit](https://platform.claude.com/docs/en/api/rate-limits#setting-your-own-spend-limit) if you want the subscription to take over. The notes are started over.
- **When it doesn't:** a short rate limit is retried, and other errors, such as a failed sign-in, are shown. Without `api` in the list, the API is never used.
- **What `claude` can do:** it gets only communiqué's own tools for reading the repository and its pull requests, and none of your `claude` settings or project instructions. API keys and other `ANTHROPIC_` variables are not passed on. communiqué never sees the subscription's credentials.
- **Limits:** it only applies to Claude models, and `base_url` only affects the API. For a machine without a browser, create a token with `claude setup-token` and set it as `CLAUDE_CODE_OAUTH_TOKEN`.

communiqué reports which one generated the notes.

For GitHub features (reading PR details, publishing releases), you also need a GitHub token:

```sh
export GITHUB_TOKEN="ghp_..."
```

The token needs the `repo` scope (or `public_repo` for public repositories). The easiest way to create one:

```sh
gh auth token  # if you use the GitHub CLI
```

Or create a [personal access token](https://github.com/settings/tokens) in GitHub settings.

## Quick Start

### 1. Initialize your config

Generate a `communique.toml` in your repository root:

```sh
communique init
```

### 2. Generate release notes

Generate release notes for a specific git tag:

```sh
communique generate v1.0.0
```

communiqué automatically finds the previous tag, gathers the git history and PR data, and produces editorialized release notes.

### 3. Publish to GitHub

Write the release notes directly to a GitHub Release:

```sh
communique generate v1.0.0 --github-release
```

## How It Works

1. Scans your git history between two tags
2. Extracts PR references from commit messages
3. Fetches PR details and diffs from GitHub (if token provided)
4. Sends context to an LLM equipped with codebase exploration tools
5. The agent reads files, searches code, and builds a mental model of the changes
6. Outputs a concise changelog entry and a detailed release narrative
