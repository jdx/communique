<p align="center">
  <img src="docs/public/logo.svg" width="140" alt="communiqué logo">
</p>

# communique

AI-generated release notes for people who read release notes.

communique turns your git history, pull requests, and repository context into
polished release notes. It can print notes locally, update `CHANGELOG.md`, or
publish directly to a GitHub Release.

## Sponsors

<p align="center">
  Sponsored by<br><br>
  <a href="https://entire.io">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://jdx.dev/sponsors/entire-lockup.svg">
      <img src="https://jdx.dev/sponsors/entire-lockup-on-light.svg" alt="Entire" height="36">
    </picture>
  </a>
  &nbsp;&nbsp;&nbsp;
  <a href="https://omarchy.org/patrons/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://jdx.dev/sponsors/omacom-foundation.svg">
      <img src="https://jdx.dev/sponsors/omacom-foundation-on-light.svg" alt="Omacom Foundation" height="36">
    </picture>
  </a>
  <br><br>
  <a href="https://jdx.dev/sponsors.html">View all sponsors</a>
</p>

## Install

Install with [mise](https://mise.jdx.dev):

```sh
mise use communique
```

Or install with Cargo:

```sh
cargo install communique
```

Pre-built binaries for macOS, Linux, and Windows are available on the
[GitHub releases page](https://github.com/jdx/communique/releases).

## Agent skill

Packslip releases provide a [Communique skill](skills/communique/SKILL.md) for
release ranges, draft review, changelogs, and publishing. Install a release that
includes it and link the matching skill into your agent's directory:

```sh
mise use packslip:github.com/jdx/communique
mise skills sync --dir .agents/skills
```

The skill [communique-pr](skills/communique-pr/SKILL.md) is linked too. It explains how
to write a pull request description with
[changelog entries](https://communique.jdx.dev/guide/changelog).

The generated links are local to your installation; keep them out of version control
and run sync again after changing tool versions.

## Setup

communique needs an LLM API key. Claude models use Anthropic; other models use
the OpenAI-compatible provider path.

```sh
# Default Claude models
export ANTHROPIC_API_KEY="sk-ant-..."

# OpenAI-compatible models
export OPENAI_API_KEY="sk-..."
```

On your own machine, Claude models can also use your
[Claude Console login](https://communique.jdx.dev/guide/getting-started#claude-console-login)
instead of an API key, or your
[Claude subscription](https://communique.jdx.dev/guide/getting-started#claude-subscription)
with the API as a fallback, or the other way around. In CI, they can authenticate without a stored key through
[Anthropic workload identity federation](https://communique.jdx.dev/guide/github-actions#anthropic-workload-identity-federation).

To add custom headers to OpenAI-compatible requests, set `OPENAI_CUSTOM_HEADERS`
to a JSON object with string values. For example, to send the Copilot integration header:

```sh
export OPENAI_CUSTOM_HEADERS='{"copilot-integration-id":"copilot-developer-cli"}'
```

You can also pass repeatable `--header` flags:

```sh
communique generate v1.2.0 --provider openai --model gpt-4.1 \
  --header 'copilot-integration-id: copilot-developer-cli'
```

CLI headers override `OPENAI_CUSTOM_HEADERS` values with the same name (case-insensitive);
the last repeated header wins. Custom headers override default request headers, including `Authorization`.
An unset or empty value adds no headers; invalid JSON or HTTP headers cause an error
before the request is sent. This setting only applies to the OpenAI provider.

For a custom OpenAI-compatible endpoint, set `OPENAI_BASE_URL`:

```sh
export OPENAI_BASE_URL="http://localhost:11434/v1"
communique generate v1.2.0 --model llama3
```

This sends OpenAI-compatible requests to the local endpoint. `--base-url` takes
precedence over `defaults.base_url` in `communique.toml`, which takes precedence
over `OPENAI_BASE_URL`. Empty environment values are ignored, and this variable
does not affect the Anthropic provider.

Requests to OpenAI itself (`https://api.openai.com/v1`) use the Responses API,
which current reasoning models require for tool calls. Custom base URLs use the
Chat Completions API unless you select Responses with `--openai-api responses`
or `openai_api = "responses"` in `[defaults]`. For a deployment name that does
not identify a reasoning model, add `--openai-reasoning always` so communique
requests encrypted reasoning and replays it across tool calls:

```sh
communique generate v1.2.0 \
  --base-url https://gateway.example.com/openai/v1 \
  --model prod-reasoner \
  --openai-api responses \
  --openai-reasoning always
```

If the endpoint rejects `/responses`, communique reports the error instead of
falling back to Chat Completions.

GitHub context and GitHub Release publishing also need a token:

```sh
export GITHUB_TOKEN="$(gh auth token)"
```

Initialize a config file in your repository:

```sh
communique init
```

This creates `communique.toml`, where you can set the default model, repository,
style instructions, and project context.

## Generate Release Notes

Generate notes for a tag:

```sh
communique generate v1.2.0
```

communique automatically detects the previous tag. You can provide it explicitly
when needed:

```sh
communique generate v1.2.0 v1.1.0
```

Preview without publishing or verifying links:

```sh
communique generate v1.2.0 --dry-run
```

Write the output to a file:

```sh
communique generate v1.2.0 --output RELEASE_NOTES.md
```

## Review Before Publishing

Save an editable draft, a coverage report, and an upgrade guide:

```sh
communique generate v1.2.0 --draft release.json --review-report review.md --migration-guide upgrade.md
# Edit release.json, then preview and publish the edited content.
communique publish release.json --dry-run
communique publish release.json
```

Publishing a saved draft does not invoke the model again. Use
`--preserve-sections` when generating to keep hand-written release text outside
communiqué's marked section. [Configuration](docs/guide/configuration.md) covers
package scopes, tag patterns, release channels, and editorial label rules.

`communique review` is something else: before a release, it looks for
[obvious malware](https://communique.jdx.dev/guide/review) in everything that changed since
the last one.

## Update GitHub Releases

Publish generated notes to an existing GitHub Release:

```sh
communique generate v1.2.0 --github-release
```

communique reads commits and pull requests, lets the model inspect relevant
files and diffs, verifies links, then replaces the GitHub Release body with the
finished notes.

## Update CHANGELOG.md

Add or replace the version entry in `CHANGELOG.md`:

```sh
communique generate v1.2.0 --changelog
```

For release PRs, this keeps the `[Unreleased]` section in place and inserts the
new version entry immediately below it.

Use concise output when you do not want a full release narrative:

```sh
communique generate v1.2.0 --concise
```

You can combine concise output with changelog updates:

```sh
communique generate v1.2.0 --concise --changelog
```

## Configuration

`communique.toml` supports project-level defaults and writing guidance:

```toml
context = """
This is a Rust CLI used by platform engineers.
Call out breaking changes and migration steps clearly.
"""

system_extra = """
Write in a direct, practical tone.
Avoid marketing language.
"""

[defaults]
model = "claude-opus-5-6"
repo = "owner/repo"
max_tokens = 16384
```

CLI flags override config defaults.

The default model, `claude-opus-5-6`, needs an Anthropic account with
[30-day data retention](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention#model-specific-data-retention-requirements).
If your organization uses zero data retention and hasn't been approved for this
model, set `model = "claude-opus-5-5"`.

## GitHub Actions

Use `fetch-depth: 0` so communique can compare tags:

```yaml
name: Release Notes

on:
  push:
    tags:
      - v[0-9]+.*

permissions:
  contents: write

jobs:
  release-notes:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
      - uses: jdx/mise-action@v3
      - run: mise use communique
      - name: Generate release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
        run: communique generate "${{ github.ref_name }}" --github-release
```

See the [GitHub Actions guide](docs/guide/github-actions.md) for release-plz
examples and release PR workflows.

## GitLab

communique also supports GitLab.com and self-managed GitLab. In GitLab CI the
project is detected automatically; set `GITLAB_TOKEN` (an access token with the
`api` scope) and publish with `--gitlab-release`:

```sh
communique generate v1.2.0 --gitlab-release
```

For a self-managed instance outside CI, set `forge = "gitlab"` and
`forge_url = "https://gitlab.example.com"` under `[defaults]`. See the
[GitLab guide](docs/guide/gitlab.md).

## Common Options

```sh
communique generate v1.2.0 --repo owner/repo
communique generate v1.2.0 --model claude-opus-5-6
communique generate v1.2.0 --provider openai --base-url https://api.example.com/v1
communique generate v1.2.0 --quiet
communique generate v1.2.0 --verbose
```

## Troubleshooting

If PR details are missing, confirm `GITHUB_TOKEN` is set and can read the
repository.

If generation fails because tags cannot be compared, fetch full history and
tags:

```sh
git fetch --tags --unshallow
```

If `CHANGELOG.md` updates fail, make sure the file has an `## [Unreleased]` or
`## Unreleased` section.

## Documentation

- [Getting started](docs/guide/getting-started.md)
- [Configuration](docs/guide/configuration.md)
- [GitHub Actions](docs/guide/github-actions.md)
- [GitLab](docs/guide/gitlab.md)
- [Release site](docs/guide/release-site.md), which asks for your passkey before a release goes out
- [CLI reference](docs/cli/index.md)
