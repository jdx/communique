<p align="center">
  <img src="docs/public/logo.svg" width="140" alt="communiqué logo">
</p>

# communiqué

A security-first release toolkit — cut release branches, enforce PR changelogs, review changes and dependencies for malware, confirm releases with a passkey, sign macOS binaries, and generate AI release notes.

Every piece works on its own. Use the whole pipeline or adopt only the parts you need; changelogs, release branches, macOS signing, and the passkey release site need no LLM at all.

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

## What it includes

| Capability | What it does | Needs an LLM? | Guide |
|------------|--------------|---------------|-------|
| **Release branches & publishing** | Cut `release/<version>` from the newest passing commit on `main`, compile crates without publishing secrets, verify checksums & signed [packslips](https://packslip.dev), publish crates and GitHub Releases with resumable checks, and merge back | No | [Release Branches](https://communique.jdx.dev/guide/release-branches) · [Shared Workflows](https://communique.jdx.dev/guide/shared-workflows) |
| **Passkey release site** | Self-hosted Cloudflare Worker that holds GitHub Actions publishing jobs until you approve the exact commit, version, and workflow with a passkey | No | [Release Site](https://communique.jdx.dev/guide/release-site) |
| **Pre-release malware review** | Inspect every changed file (workflows & release scripts first) and the source of new crates.io dependencies before shipping, without executing code or leaking findings | Claude | [Release Review](https://communique.jdx.dev/guide/review) |
| **Structured PR changelogs** | Require user-facing `## Changelog` entries in PR descriptions, fix them post-merge with `changes/` files, and write `CHANGELOG.md` | No | [Changelog Entries](https://communique.jdx.dev/guide/changelog) |
| **AI release notes** | Turn git history, pull requests, and source code into editorialized notes for GitHub Releases, GitLab Releases, editable drafts, or `CHANGELOG.md` | Claude / OpenAI | [AI Release Notes](https://communique.jdx.dev/guide/release-notes) |
| **macOS signing & notarization** | Sign and notarize macOS binaries inside finished `.tar.gz` archives in a dedicated job isolated from your build | No | [Signing for macOS](https://communique.jdx.dev/guide/signing-macos) |
| **Declarative release plans** | Declare builds, archives, signing, and publishing steps in `communique.toml` (`format = 0`, experimental) and diff against earlier releases | No | [Release Plan](https://communique.jdx.dev/guide/release-plan) |

## Install

Install with [mise](https://mise.jdx.dev) (recommended):

```sh
mise use communique
```

Or with Cargo:

```sh
cargo install communique
```

Pre-built binaries for macOS, Linux, and Windows are on the [GitHub releases page](https://github.com/jdx/communique/releases). In GitHub Actions, communiqué also provides [pinned actions](https://communique.jdx.dev/guide/github-actions) and [shared workflows](https://communique.jdx.dev/guide/shared-workflows) that install verified release binaries directly.

### Agent skills

Packslip releases bundle two skills for coding agents — [`communique`](skills/communique/SKILL.md) (release ranges, drafts, changelogs, publishing) and [`communique-pr`](skills/communique-pr/SKILL.md) (PR titles, descriptions, and `## Changelog` entries). Link them into your agent's directory:

```sh
mise use packslip:github.com/jdx/communique
mise skills sync --dir .agents/skills
```

Keep the generated local links out of version control and re-run `mise skills sync` after upgrading communiqué.

## Quick tour

### Release branches & isolated publishing

Cut a release on its own branch from the newest passing commit on `main` so later merges don't keep resetting release PR checks:

```toml
# communique.toml
[release]
version = "cargo" # or "tag", or version_command = "./scripts/prepare-release"
every = "7d"
types = ["feat", "fix"]
```

```sh
communique release start --dry-run
communique release start
# After checks, staging, and publishing complete:
communique release finish --wait
```

In CI, `release-crates` compiles crates in an unprivileged job without secrets, `release-stage` verifies build checksums and signs a [packslip](https://packslip.dev), and `release-publish` re-checks every digest before publishing to crates.io and GitHub. Crate-only Rust repositories can wire the full pipeline in two short files using [Shared Workflows](https://communique.jdx.dev/guide/shared-workflows).

### Structured PR changelogs

Validate `## Changelog` sections on pull requests in CI with `jdx/communique/changelog-check` (no model or secrets needed), edit entries after merge, and generate `CHANGELOG.md`:

```sh
communique changelog check description.md --title "fix(proxy): keep connections open"
communique changelog edit 123
communique changelog preview
communique changelog write 1.5.0
```

See [Changelog Entries](https://communique.jdx.dev/guide/changelog) for entry kinds, `Upgrade:` and `Removal:` lines, and `changes/` files.

### Pre-release malware review

Run an AI smoke test over every changed file and every new crates.io dependency since the last confirmed release — reading everything as text, never running code, and never printing findings to public terminal logs:

```sh
communique review v1.5.0 --dry-run
communique review v1.5.0 --output review.md
```

In GitHub Actions, `jdx/communique/release-review` sends the report privately to your [release site](https://communique.jdx.dev/guide/release-site). See [Release Review](https://communique.jdx.dev/guide/review).

### Passkey-gated release site

Deploy the Cloudflare Worker in [`release-site/`](release-site/) as a GitHub custom deployment protection rule. Publishing jobs wait until you confirm the exact repository, commit, version, and workflow commit with a passkey on your phone — showing changed workflows and release scripts, new `Cargo.lock` dependencies, direct commits, release notes, and malware review findings.

See [Release Site](https://communique.jdx.dev/guide/release-site) for setup and security limits.

### macOS signing & notarization

Sign and notarize binaries inside finished `.tar.gz` archives in a dedicated macOS job so your build scripts and dependencies never see Apple signing keys:

```sh
communique release sign dist/mytool-macos.tar.gz \
  --bin mytool \
  --identity "Developer ID Application: Your Name (TEAMID)" \
  --identifier "com.example.{{ bin_name }}"
```

See [Signing for macOS](https://communique.jdx.dev/guide/signing-macos).

### AI release notes

Generate editorialized notes from git history, pull requests, and repository context — locally, as an editable draft with a coverage report and upgrade guide, in `CHANGELOG.md`, or directly on a GitHub or GitLab Release:

```sh
# Save an editable draft, coverage report, and migration guide
communique generate v1.5.0 --draft release.json \
  --review-report review.md --migration-guide upgrade.md
communique publish release.json --dry-run
communique publish release.json

# Or update a GitHub Release, GitLab Release, or CHANGELOG.md directly
communique generate v1.5.0 --github-release
communique generate v1.5.0 --gitlab-release
communique generate v1.5.0 --concise --changelog
```

Claude models (`claude-*`) authenticate via `ANTHROPIC_API_KEY`, [Anthropic workload identity federation](https://communique.jdx.dev/guide/github-actions#anthropic-workload-identity-federation) in CI, [Claude Console login](https://communique.jdx.dev/guide/getting-started#claude-console-login), or a [Claude subscription](https://communique.jdx.dev/guide/getting-started#claude-subscription) with automatic fallback. OpenAI-compatible endpoints (including GitHub Copilot and local gateways) use `OPENAI_API_KEY`, `OPENAI_BASE_URL`, and `--header` / `OPENAI_CUSTOM_HEADERS`.

See [AI Release Notes](https://communique.jdx.dev/guide/release-notes) and [GitLab](https://communique.jdx.dev/guide/gitlab).

## Configuration

`communique init` creates `communique.toml` in your repository root. Configure only the sections you use:

```toml
context = """
This is a Rust CLI used by platform engineers.
Call out breaking changes and migration steps clearly.
"""

[release]
version = "cargo"
labels = ["release"]
every = "7d"
types = ["feat", "fix"]

[review]
model = "claude-opus-5-6"
max_cost = 10

[defaults]
model = "claude-opus-5-6"
```

See [Configuration](https://communique.jdx.dev/guide/configuration) for all options, monorepo `[packages.*]` scopes, and `[rules]` label filtering.

## Documentation

Full docs live at [communique.jdx.dev](https://communique.jdx.dev):

- **Start Here:** [Getting Started](https://communique.jdx.dev/guide/getting-started) · [Configuration](https://communique.jdx.dev/guide/configuration)
- **Release Pipeline:** [Release Branches](https://communique.jdx.dev/guide/release-branches) · [Shared Workflows](https://communique.jdx.dev/guide/shared-workflows) · [Signing for macOS](https://communique.jdx.dev/guide/signing-macos) · [Release Plan (Experimental)](https://communique.jdx.dev/guide/release-plan)
- **Security & Approval:** [Release Review](https://communique.jdx.dev/guide/review) · [Release Site](https://communique.jdx.dev/guide/release-site)
- **Changelogs & Notes:** [Changelog Entries](https://communique.jdx.dev/guide/changelog) · [AI Release Notes](https://communique.jdx.dev/guide/release-notes)
- **CI & Forges:** [GitHub Actions](https://communique.jdx.dev/guide/github-actions) · [GitLab](https://communique.jdx.dev/guide/gitlab)
- **Reference:** [CLI Reference](https://communique.jdx.dev/cli/) · [Contributing](CONTRIBUTING.md)
