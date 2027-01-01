# GitHub Actions

communiqué ships pinned GitHub Actions for every stage of a release pipeline — from checking PR changelogs to cutting release branches, running pre-release malware reviews, signing macOS binaries, staging packslips, publishing crates and releases, and merging back.

Actions that run communiqué download one exact released binary and verify it against GitHub's signed release attestation rather than compiling communiqué from source (`release-commit` and `release-crates` don't install communiqué; `release-crates` compiles and packages your crates in a secret-free job). The actions run on Linux and Apple silicon macOS.

::: tip Crate-only Rust repositories
If your project only publishes Rust crates, [Shared Workflows](./shared-workflows.md) wire these actions together for you in two short workflow files.
:::

## Prerequisites {#prerequisites}

What each workflow needs depends on which actions you run:

- **`changelog-check`**: no secrets and no LLM keys.
- **Release branch actions** (`release-start`, `release-commit`, `release-crates`, `release-stage`, `release-publish`, `release-finish`): GitHub permissions or a GitHub App token / PAT (detailed per action below); no LLM keys.
- **`release-sign`**: Apple Developer ID certificate in a protected environment, plus App Store Connect notary credentials when notarization is enabled (not needed with `notarize: false`; see [Signing for macOS](./signing-macos.md)).
- **`release-notes`**: LLM provider credentials (`ANTHROPIC_API_KEY` or `OPENAI_API_KEY` as repository/environment secrets, or authenticate Claude without a stored key via [Anthropic workload identity federation](#anthropic-workload-identity-federation)).
- **`release-review`**: Claude credentials only — `ANTHROPIC_API_KEY`, [Anthropic workload identity federation](#anthropic-workload-identity-federation), or a Claude subscription token (`CLAUDE_CODE_OAUTH_TOKEN` with `claude: subscription`, since `claude` defaults to `api`; `claude: api,subscription` also requires API credentials and falls back to the subscription only when an API limit is reached). `OPENAI_API_KEY` is not supported.

## Actions overview

| Action | Purpose | Needs an LLM? |
|--------|---------|---------------|
| `jdx/communique/changelog-check` | Validate `## Changelog` entries on pull requests | No |
| `jdx/communique/release-start` | Cut `release/<version>` from the latest passing commit and trigger publishing | No |
| `jdx/communique/release-commit` | Resolve the release commit, decide whether to publish, and register with a release site | No |
| `jdx/communique/release-crates` | Compile and checksum crates in a secret-free job | No |
| `jdx/communique/release-sign` | Sign and notarize macOS binaries inside finished `.tar.gz` archives | No |
| `jdx/communique/release-stage` | Verify build checksums, sign a [packslip](https://packslip.dev), and upload a GitHub draft | No |
| `jdx/communique/release-publish` | Re-verify checksums, publish crates to crates.io, and publish the GitHub Release | No |
| `jdx/communique/release-finish` | Wait for required checks and merge the release PR back with a merge commit | No |
| `jdx/communique/release-notes` | Generate AI release notes as a workflow artifact (and send them to a release site) | Yes |
| `jdx/communique/release-review` | Scan diffs and new crates.io dependencies for obvious malware | Claude |

Pin actions to a full commit SHA (with the version tag in a comment) for supply-chain safety; the examples below use `@v1.19.0` for readability.

## Changelog entries in pull requests

The `changelog-check` action checks that every pull request describes what changed for users. It calls no model and needs no secrets. See [Changelog Entries](./changelog.md) for the workflow and format.

## Release branches

`communique release start` cuts a release on its own branch, `release stage` prepares the verified draft, `release publish` publishes crates and the draft, and `release finish` merges it back. See [Release Branches](./release-branches.md) for the full design. Two additional actions handle small publishing steps without installing communiqué: `release-commit` and `release-crates`.

### `release-start`

Start a release on a daily schedule (only when due) or on demand:

```yaml
name: Start release

on:
  schedule:
    - cron: "0 9 * * *"
  workflow_dispatch:

permissions: {}

concurrency:
  group: release-branch
  cancel-in-progress: false
  queue: max # a waiting job is never pushed out

jobs:
  start:
    if: github.ref == 'refs/heads/main'
    runs-on: ubuntu-latest
    permissions:
      contents: read
      actions: write # starts release.yml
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
      - uses: jdx/communique/release-start@v1.19.0
        with:
          token: ${{ steps.app.outputs.token }}
          if-due: ${{ github.event_name == 'schedule' }}
          publish-workflow: release.yml
```

On a schedule this checks [`every` and `types`](./release-branches.md#release-on-a-schedule) in `communique.toml`; manual dispatch always cuts a release. When a release starts, it triggers `release.yml` to test and publish the release branch.

**Token and permissions:** without `publish-workflow`, the job only needs `contents: read`. The `token` input must come from a GitHub App or personal access token — pushes made with the built-in `GITHUB_TOKEN` [trigger no workflows](https://docs.github.com/actions/using-workflows/triggering-a-workflow#triggering-a-workflow-from-a-workflow), so release checks would never run. Grant the App write access to contents and pull requests, read access to checks and commit statuses, and write access to workflows if releases touch `.github/workflows`.

| Input | Description |
|-------|-------------|
| `token` | Token for the API and for pushing. Required |
| `version` | Exact communiqué version. Defaults to the action's version, so pinning the action pins both |
| `version-command` | Overrides `release.version` and `release.version_command` |
| `replace` | `true` replaces an unpublished release even if none of its checks failed |
| `if-due` | `true` does nothing unless a release is due |
| `publish-workflow` | File in `.github/workflows` to dispatch for the release branch. Needs `actions: write` |
| `dry-run` | `true` changes nothing on GitHub |

Outputs: `status` (`started`, `replaced`, `exists`, `nothing`, `not-due`, or `dry-run`), `version`, `tag`, `branch`, `source`, `commit`, and `pull-request`.

**The publishing workflow** must accept `workflow_dispatch` with a `branch` input:

```yaml
on:
  workflow_dispatch:
    inputs:
      branch:
        description: Release branch, such as release/1.3.0
        required: true
        type: string
```

It runs on the starting workflow's branch (usually `main`), dispatched using the built-in token so `token` needs no `actions` permission. It runs when a release was started or replaced, or when an existing release is re-triggered manually (to resume a release whose publishing never started). Your publishing workflow must be idempotent.

### `release-commit`

The first job of a workflow that publishes a release branch. It resolves the commit, reports whether publishing is still needed, and registers the run with your [release site](./release-site.md) when `site` is set:

```yaml
  plan:
    if: github.ref == 'refs/heads/main'
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write # signs in to the release site
    outputs:
      tag: ${{ steps.release.outputs.tag }}
      commit: ${{ steps.release.outputs.commit }}
      publish: ${{ steps.release.outputs.publish }}
    steps:
      - uses: jdx/communique/release-commit@v1.19.0
        id: release
        with:
          branch: ${{ inputs.branch }}
          site: https://releases.example.org
```

Have all later jobs depend on `plan` and check out its `commit` rather than the moving branch. Guard publishing jobs with `if: needs.plan.outputs.publish == 'true'` — `publish` is `false` once the tag exists (for example, after resolving a merge conflict on the branch), so the run only tests and merges back.

The step fails if the branch tip is not the commit `release start` created or if the release site rejects it (so it does not fit workflows that push an extra commit onto the release branch).

| Input | Description |
|-------|-------------|
| `branch` | The release branch. Required |
| `site` | Address of the release site, without a trailing path. Needs `id-token: write` |
| `tag` | Tag template if `release.tag` differs from the default. Write the version as `{version}` |
| `token` | Token for reading the branch and tags. Defaults to the built-in token |

Outputs: `version`, `tag`, `commit`, and `publish`.

### `release-notes`

Generate release notes before publishing and pass them as an artifact to the publishing job:

```yaml
  notes:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      issues: read
      pull-requests: read
      id-token: write # signs in to Claude without a stored key
    steps:
      - uses: jdx/communique/release-notes@v1.19.0
        with:
          tag: v1.3.0
          commit: ${{ github.sha }}
          footer: .github/release-footer.md
        env:
          ANTHROPIC_FEDERATION_RULE_ID: ${{ vars.ANTHROPIC_FEDERATION_RULE_ID }}
          ANTHROPIC_ORGANIZATION_ID: ${{ vars.ANTHROPIC_ORGANIZATION_ID }}

  publish:
    needs: notes
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - uses: actions/download-artifact@v8
        with:
          name: notes
          path: notes
      - run: |
          gh release create "$TAG" --target "$GITHUB_SHA" \
            --title "$(cat notes/title.txt)" --notes-file notes/notes.md
        env:
          GH_TOKEN: ${{ github.token }}
          GH_REPO: ${{ github.repository }}
          TAG: v1.3.0
```

The action checks out the commit with full history, so omit `actions/checkout` (it would overwrite an earlier checkout). The artifact keeps `title.txt` and `notes.md` for 35 days, and the job summary displays the notes along with any omitted commits.

**Keep this job dedicated to notes.** With `id-token: write`, anything running in the job can authenticate as your workflow. The action runs only a released communiqué binary and compiles nothing.

**Provider credentials:** pass your provider's [environment variables](#environment-variables) via `env`. Omit `id-token: write` if you use `ANTHROPIC_API_KEY` or `OPENAI_API_KEY` without a release site.

| Input | Description |
|-------|-------------|
| `tag` | Release tag (need not exist yet). Required |
| `commit` | Full hash of the release commit (defaults to the run's commit; fails if the tag points elsewhere) |
| `package` | [Package](./configuration.md#package-releases) to write notes for |
| `site` | Address of your [release site](./release-site.md) to display the notes. Needs `id-token: write` |
| `footer` | Markdown file from the release commit appended to the notes (strips duplicated footer headings if copied from previous releases) |
| `artifact` | Artifact name. Defaults to `notes` |
| `token` | Token for reading commits, issues, and pull requests. Defaults to the built-in token |
| `version` | Exact communiqué version. Defaults to the action's version |

Outputs: `title` and `path` (directory containing `title.txt` and `notes.md`).

communiqué searches repositories using [ripgrep](https://github.com/BurntSushi/ripgrep). Without `rg` on the runner it still writes notes, but the model cannot grep; install `rg` in an earlier step if you want code search.

### `release-review`

Run a pre-release malware smoke test with Claude and send findings privately to your release site. See [Release Review — In a workflow](./review.md#in-a-workflow).

### `release-sign`

Sign and notarize macOS binaries inside finished `.tar.gz` archives in a dedicated macOS job isolated from your build. See [Signing for macOS](./signing-macos.md).

### `release-stage`

Verify build checksums, sign a [packslip](https://packslip.dev), and populate a private GitHub draft before anything goes public:

```yaml
  build:
    runs-on: ubuntu-latest
    permissions:
      contents: read
    outputs:
      sums: ${{ steps.sums.outputs.sums }}
    steps:
      # ... build and pack into dist/ ...
      - id: sums
        run: |
          {
            echo 'sums<<END'
            (cd dist && sha256sum -- *)
            echo END
          } >> "$GITHUB_OUTPUT"
      - uses: actions/upload-artifact@v7
        with:
          name: files
          path: dist/*

  stage:
    needs: [plan, test, build, notes]
    # Shared with release-publish: staging deletes older drafts of the same release.
    concurrency:
      group: release-branch
      cancel-in-progress: false
      queue: max # a waiting job is never pushed out
    runs-on: ubuntu-latest
    permissions:
      contents: write # the draft
      id-token: write # signs the packslip
      attestations: write
    outputs:
      files: ${{ steps.stage.outputs.files }}
    steps:
      - uses: jdx/communique/release-stage@v1.19.0
        id: stage
        with:
          branch: ${{ inputs.branch }}
          commit: ${{ needs.plan.outputs.commit }}
          artifacts: files
          files: ${{ needs.build.outputs.sums }}
          notes: notes # from release-notes
          bin: mytool
          resources: |
            completion/bash=asset:mytool.bash
          signer: .github/workflows/release.yml@refs/heads/main
```

The packslip is a signed inventory of release files, digests, and executables generated with [`jdx/packslip`](https://github.com/jdx/packslip) and verified by installers like mise. Because the containing workflow file becomes the packslip signer, keep this job isolated from build code — no repository code runs inside `release-stage`.

| Input | Description |
|-------|-------------|
| `branch` | Release branch. Required |
| `commit` | Full hash of the tested commit (checked out by the action). Required |
| `artifacts` | Name or glob pattern of workflow artifacts containing release files. Required |
| `files` | Expected file checksums in `sha256sum` format. Required |
| `notes` | Workflow artifact containing `title.txt` and `notes.md`. Omit only if `release-publish` supplies them |
| `packslip` | `false` disables packslip generation |
| `signer` | Workflow and ref that must have signed the packslip (defaults to any workflow in the repo) |
| `archives` | Archive patterns containing binaries (default: `*.tar.gz *.tgz *.tar.xz *.tar.zst *.zip`) |
| `bin`, `resources`, `require`, `manifest`, `variants` | Passed to `jdx/packslip`. In `resources`, `asset:` references a file in the release |
| `attest` | `false` skips GitHub artifact attestations (useful for private repositories) |
| `token` | Token for creating the draft. Defaults to the built-in token |
| `version` | Exact communiqué version. Defaults to the action's version |
| `dry-run` | `true` validates files and branch without signing or creating a draft |

**Combining files from multiple jobs** (such as unsigned Linux/Windows builds plus signed macOS archives from `release-sign`):

```yaml
          artifacts: release-*
          files: |
            ${{ needs.build.outputs.sums }}
            ${{ needs.sign.outputs.files }}
```

Each file may appear in only one list. Exclude unsigned macOS archives from the first list and artifact pattern; any unlisted file fails the step.

Outputs: `status` (`staged` or `dry-run`), `version`, `tag`, `release-url`, and `files` (complete checksum list including the packslip, for `release-publish`). Re-running after a failure cleans up any incomplete draft and recreates it.

### `release-publish`

Compile crates in an unprivileged job with `release-crates`, then publish crates and the staged draft in `release-publish`:

```yaml
  crates:
    needs: plan
    runs-on: ubuntu-latest
    permissions:
      contents: read
    outputs:
      sums: ${{ steps.pack.outputs.sums }}
    steps:
      - uses: jdx/communique/release-crates@v1.19.0
        id: pack
        with:
          commit: ${{ needs.plan.outputs.commit }}

  publish:
    needs: [plan, test, crates, stage]
    # Shared with release-start so this release isn't replaced mid-publish.
    concurrency:
      group: release-branch
      cancel-in-progress: false
      queue: max # a waiting job is never pushed out
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write # crates.io trusted publishing
    steps:
      - uses: jdx/communique/release-publish@v1.19.0
        with:
          token: ${{ secrets.RELEASE_TOKEN }}
          branch: ${{ inputs.branch }}
          commit: ${{ needs.plan.outputs.commit }}
          crates: ${{ needs.crates.outputs.sums }}
          files: ${{ needs.stage.outputs.files }}
          signer: .github/workflows/release.yml@refs/heads/main
```

`release-crates` checks out the commit, runs `cargo package --locked`, and emits crate checksums (defaulting to the root crate or workspace default members; pass `packages: one two` when only specific crates bumped). Keep that job dedicated so dependency build scripts never share an environment with secrets.

Because `.crate` digests depend on the cargo version, `release-crates` embeds its cargo version in a comment and `release-publish` installs that exact version via rustup if the runner has moved on. Nightly toolchains aren't recorded, so pin them explicitly in both jobs.

Pass checksums via job outputs so any later tampering is caught before publication.

**Token and permissions:** `token` needs write access to contents and permission to create tags under your tag rules. Using the built-in token prevents the published release from triggering follow-up workflows. `id-token: write` is needed only for [crates.io trusted publishing](https://crates.io/docs/trusted-publishing) and is requested only after all checks pass and only if a crate is not yet on crates.io.

| Input | Description |
|-------|-------------|
| `token` | Token that publishes the GitHub Release and tag. Required |
| `branch` | Release branch. Required |
| `commit` | Full hash of the tested commit (checked out by the action). Required |
| `crates` | `sha256sum`-formatted checksums from `release-crates`, or `none`. Required |
| `files` | `sha256sum`-formatted checksums from `release-stage`, or `none`. Required |
| `signer` | Workflow and ref that must have signed the packslip (defaults to any workflow in the repo) |
| `notes` | Workflow artifact with `title.txt` and `notes.md`. Defaults to the draft body; required if there is no draft |
| `crates-io-token` | crates.io API token (for crates not yet configured for trusted publishing) |
| `version` | Exact communiqué version. Defaults to the action's version |
| `dry-run` | `true` checks everything without publishing |

Outputs: `status` (`published`, `already-published`, or `dry-run`), `version`, `tag`, and `release-url`. Re-running after a partial failure resumes safely and skips anything already public.

### `release-finish`

Merge the release branch back into `main` as the final job of your publishing workflow:

```yaml
  finish:
    needs: publish
    runs-on: ubuntu-latest
    permissions:
      contents: write
      pull-requests: write
      checks: read # for wait
      statuses: read # for wait
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: jdx/communique/release-finish@v1.19.0
        with:
          token: ${{ github.token }}
          wait: true
```

**Token and permissions:** `token` needs write access to contents and pull requests, plus read access to checks and statuses when `wait: true`. The built-in token works, though its merge commit won't trigger workflows on `main` (so `release-start` won't cut a subsequent release from that merge commit until another commit lands). Pass a GitHub App token or PAT if you want checks to run on the merge commit.

| Input | Description |
|-------|-------------|
| `token` | Token for the GitHub API. Required |
| `version` | Exact communiqué version. Defaults to the action's version |
| `tested-commit` | Full hash of the commit that passed checks; fails if the release branch moved. Defaults to the workflow run's commit when running on a release branch |
| `wait` | `true` waits for [checks required by `main`](./release-branches.md#wait-for-the-checks) on the PR |
| `wait-minutes` | Timeout in minutes (default: `30`). Give the job a longer `timeout-minutes` |
| `release` | Version or tag to merge back (auto-detected when one published release is waiting) |
| `dry-run` | `true` checks without merging |

**Commit safety:** on a release branch, the action merges only `github.sha`, so a later push starts its own run and untested commits never reach `main`. When running from another branch (such as `main`), pass `tested-commit` explicitly.

Outputs: `status` (`merged`, `already-merged`, `nothing`, or `dry-run`), `version`, `tag`, `branch`, `source`, `commit`, `pull-request`, and `merge-commit`.

## Standalone AI release notes workflows

If you only want AI-generated release notes without communiqué's release branches, use `communique generate` directly in a workflow.

### Basic: Update release on tag push

Run communiqué whenever a version tag is pushed:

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
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: jdx/mise-action@v5
      - run: mise use communique
      - name: Generate release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          # Use whichever provider you've configured:
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
          # OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
        run: communique generate "${{ github.ref_name }}" --github-release
```

`fetch-depth: 0` is required so communiqué can compare the full git history between tags.

### With GitHub Copilot

Use Copilot with the built-in Actions token in an organization-owned repository. The organization must have Copilot access and enable **Allow use of Copilot CLI billed to the organization** (see [GitHub's authentication guide](https://github.com/github/copilot-sdk/blob/main/docs/auth/server-to-server-tokens.md#github-actions)). The permission is named `copilot-requests: write` (plural).

```yaml
name: Copilot Release Notes

on:
  push:
    tags:
      - v[0-9]+.*

permissions: {}

concurrency:
  group: copilot-release-${{ github.ref }}
  cancel-in-progress: false

jobs:
  release-notes:
    runs-on: ubuntu-latest
    timeout-minutes: 20
    permissions:
      contents: write
      pull-requests: read
      copilot-requests: write
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: jdx/mise-action@v5
      - run: mise use communique
      - name: Generate release notes with Copilot
        env:
          RELEASE_TAG: ${{ github.ref_name }}
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          OPENAI_API_KEY: ${{ secrets.GITHUB_TOKEN }}
          OPENAI_BASE_URL: https://api.githubcopilot.com
        run: |
          communique generate "$RELEASE_TAG" --github-release \
            --provider openai --model gpt-4.1 \
            --header 'copilot-integration-id: copilot-developer-cli'
```

Choose a model available on your organization's Copilot plan. You can replace `--header` with `OPENAI_CUSTOM_HEADERS: '{"copilot-integration-id":"copilot-developer-cli"}'`.

### With release-plz

If you use [release-plz](https://release-plz.ieni.dev/) for versioning and crate publishing, communiqué can replace its auto-generated release notes right after a release is created.

#### Enhancing release notes {#enhancing-release-notes}

```yaml
name: Release-plz

on:
  push:
    branches: [main]

jobs:
  release:
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
      - uses: dtolnay/rust-toolchain@stable
      - uses: Swatinem/rust-cache@v2
      - name: Run release-plz
        id: release-plz
        uses: release-plz/action@main
        with:
          command: release
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}
      - name: Fetch new tags
        if: steps.release-plz.outputs.releases_created == 'true'
        run: git fetch --tags
      - uses: jdx/mise-action@v5
        if: steps.release-plz.outputs.releases_created == 'true'
      - name: Enhance release notes
        if: steps.release-plz.outputs.releases_created == 'true'
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
        run: |
          mise use communique
          for tag in $(echo '${{ steps.release-plz.outputs.releases }}' | jq -r '.[].tag'); do
            communique generate "$tag" --github-release
          done
```

::: info Note
`git fetch --tags` is required because release-plz creates tags via the GitHub API rather than pushing them to the local checkout.
:::

#### Release PRs and CHANGELOG.md {#release-prs-and-changelog-md}

Let release-plz manage the release PR description and `CHANGELOG.md` as commits land, and run communiqué only after release-plz creates the tag — avoiding regenerating notes on every push to the release PR.

### Dry run in PRs

Preview release notes in pull requests without publishing (note: `--dry-run` still invokes the LLM and incurs API usage):

```yaml
name: Preview Release Notes

on:
  pull_request:
    branches: [main]

jobs:
  preview:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: jdx/mise-action@v5
      - run: mise use communique
      - name: Preview release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
        run: |
          TAG="v$(cargo metadata --format-version=1 --no-deps | jq -r '.packages[0].version')"
          communique generate "$TAG" --dry-run
```

## Anthropic workload identity federation {#anthropic-workload-identity-federation}

Instead of storing a long-lived `ANTHROPIC_API_KEY` secret, a workflow can prove its identity to Anthropic with the OIDC token GitHub issues to each job. communiqué exchanges that token for a short-lived Anthropic access token, so there is no API key to leak or rotate.

First, in the Claude Console, [connect a GitHub Actions workload](https://platform.claude.com/docs/en/manage-claude/wif-providers/github-actions) to register GitHub as an issuer and create a service account and federation rule. Restrict the rule to the repository and branch or tag that publishes your releases.

Then grant the job `id-token: write` and pass the non-secret Console identifiers via workflow variables:

```yaml
permissions:
  contents: write
  id-token: write # lets the job request a GitHub OIDC token

jobs:
  release-notes:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: jdx/mise-action@v5
      - run: mise use communique
      - name: Generate release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_FEDERATION_RULE_ID: fdrl_...
          ANTHROPIC_ORGANIZATION_ID: 00000000-0000-0000-0000-000000000000
          ANTHROPIC_SERVICE_ACCOUNT_ID: svac_...
        run: communique generate "${{ github.ref_name }}" --github-release
```

No extra token-exchange step is needed: when federation variables are set and `ANTHROPIC_API_KEY` is unset, communiqué requests the OIDC token from the runner (audience `https://api.anthropic.com`), exchanges it at `/v1/oauth/token`, and renews it if a long run outlives the access token.

- `ANTHROPIC_API_KEY` takes precedence when non-empty — remove it from the job when switching to federation.
- Set `ANTHROPIC_WORKSPACE_ID` (`wrkspc_...`) when the federation rule spans multiple workspaces.
- Set `COMMUNIQUE_ANTHROPIC_IDENTITY_TOKEN_AUDIENCE` if your rule matches a custom audience.
- Outside GitHub Actions, set `ANTHROPIC_IDENTITY_TOKEN_FILE` to a file holding the JWT (reread on each exchange) or `ANTHROPIC_IDENTITY_TOKEN` to the literal JWT. Either takes precedence over the runner's token. Because identity tokens are usually single-use, prefer the runner's token for long GitHub Actions runs.
- Denied exchanges return `Authentication failed`; check the reason on the [authentication history page](https://platform.claude.com/settings/workload-identity-federation?tab=history) in the Claude Console.

## Environment variables {#environment-variables}

| Variable | Description |
|----------|-------------|
| `ANTHROPIC_API_KEY` | API key for Anthropic (Claude models) |
| `ANTHROPIC_AUTH_TOKEN` | Bearer token for Anthropic, used when neither an API key nor federation is configured |
| `ANTHROPIC_PROFILE` | `ant` profile for [Claude Console login](./getting-started.md#claude-console-login) |
| `ANTHROPIC_FEDERATION_RULE_ID` | Federation rule (`fdrl_...`) for [workload identity federation](#anthropic-workload-identity-federation) |
| `ANTHROPIC_ORGANIZATION_ID` | Anthropic organization UUID, required with the federation rule |
| `ANTHROPIC_SERVICE_ACCOUNT_ID` | Optional service account (`svac_...`) targeted by the federation rule |
| `ANTHROPIC_WORKSPACE_ID` | Workspace (`wrkspc_...`), required when the federation rule covers several |
| `ANTHROPIC_IDENTITY_TOKEN_FILE` | Path to an OIDC identity token to exchange instead of GitHub Actions' token |
| `ANTHROPIC_IDENTITY_TOKEN` | Literal OIDC identity token to exchange |
| `COMMUNIQUE_ANTHROPIC_IDENTITY_TOKEN_AUDIENCE` | Audience for the GitHub Actions OIDC token (default: `https://api.anthropic.com`) |
| `COMMUNIQUE_CLAUDE` | Comma-separated Claude billing order (`api`, `subscription`, or both) |
| `CLAUDE_CODE_OAUTH_TOKEN` | Subscription OAuth token from `claude setup-token` for headless/CI runs |
| `OPENAI_API_KEY` | API key for OpenAI-compatible providers (`generate` only) |
| `OPENAI_BASE_URL` | Custom OpenAI-compatible API endpoint |
| `OPENAI_CUSTOM_HEADERS` | JSON object of HTTP headers; repeatable `--header` flags take precedence |
| `GITHUB_TOKEN` | Token for GitHub API access (PR details, release branches, releases) |

The provider is auto-detected from the model name: `claude-*` models use Anthropic, everything else uses OpenAI-compatible endpoints.
