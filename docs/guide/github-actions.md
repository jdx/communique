# GitHub Actions

communiqué integrates naturally into CI/CD pipelines. This guide covers the most common GitHub Actions patterns.

## Prerequisites

Add your LLM provider secret to your repository (Settings > Secrets and variables > Actions):

| Secret | Purpose |
|--------|---------|
| `ANTHROPIC_API_KEY` | API key for Claude models |
| `OPENAI_API_KEY` | API key for OpenAI-compatible providers |
| `GITHUB_TOKEN` | PR and release access (provided automatically by Actions) |

You only need one of `ANTHROPIC_API_KEY` or `OPENAI_API_KEY`, depending on which provider you use. For Claude models you can skip the stored API key entirely and use [workload identity federation](#anthropic-workload-identity-federation) instead.

## Basic: Update release on tag push

The simplest setup runs communiqué whenever you push a version tag:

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
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install communique
      - name: Generate release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          # Use whichever provider you've configured:
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
          # OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
        run: communique generate "${{ github.ref_name }}" --github-release
```

`fetch-depth: 0` is required so communiqué can read the full git history between tags.

## With GitHub Copilot

Use Copilot with the built-in Actions token in an organization-owned repository.
The organization must have Copilot access and enable **Allow use of Copilot CLI
billed to the organization**, as described in
[GitHub's authentication guide](https://github.com/github/copilot-sdk/blob/main/docs/auth/server-to-server-tokens.md#github-actions).
The permission is named `copilot-requests: write` (plural).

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
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install communique --locked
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

This sends the Actions token and Copilot integration header to the
OpenAI-compatible Copilot endpoint, then publishes the generated release notes.
Choose a model available to your organization's Copilot plan.
Alternatively, replace `--header` with an environment variable:

```yaml
OPENAI_CUSTOM_HEADERS: '{"copilot-integration-id":"copilot-developer-cli"}'
```

## With release-plz

[release-plz](https://release-plz.ieni.dev/) automates versioning, changelogs, and crate publishing. communiqué can enhance the release notes it creates.

### Enhancing release notes

After release-plz creates a release, communiqué replaces the auto-generated notes with editorialized ones:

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
      - uses: actions/checkout@v6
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
      - name: Enhance release notes
        if: steps.release-plz.outputs.releases_created == 'true'
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
        run: |
          cargo install communique
          for tag in $(echo '${{ steps.release-plz.outputs.releases }}' | jq -r '.[].tag'); do
            communique generate "$tag" --github-release
          done
```

> **Note:** The `git fetch --tags` step is required because release-plz creates tags via the GitHub API, so they're not present in the local checkout.

### Release PRs and CHANGELOG.md

Let release-plz maintain the release PR description and `CHANGELOG.md` as commits
land. Run Communiqué in the `enhance-release` job above after release-plz creates
the release tag. This avoids paying to regenerate notes on every release PR
update and then generating them again for the published release.

If you want AI-generated changelog entries before merging, run
`communique generate <TAG> --changelog` explicitly when the release is ready for
review. This invokes the LLM and updates the changelog; it should not run on every
push to the release PR.

## Changelog entries in pull requests

The action `changelog-check` checks that a pull request says in its description what
changes for users. It calls no model. The guide "Changelog Entries" shows the
workflow and the format.

## Release branches

`communique release start` makes a release on a branch of its own,
`communique release stage` prepares its draft, `communique release publish` publishes
its crates and that draft, and
`communique release finish` merges it back. The guide "Release
Branches" describes them. There is an action for each, and `release-notes` writes the
notes in between. Each installs one exact, released communiqué version. Two more do small
steps of a publishing workflow without communiqué: `release-commit` and `release-crates`.

If your project only publishes crates, [shared workflows](./shared-workflows.md) put all of
these actions together for you.

### `release-start`

Start a release every day, and whenever you press the button:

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
      - uses: jdx/communique/release-start@v1.16.0
        with:
          token: ${{ steps.app.outputs.token }}
          if-due: ${{ github.event_name == 'schedule' }}
          publish-workflow: release.yml
```

Every day this looks whether a release is due, by
[`every` and `types`](./release-branches.md#release-on-a-schedule) in
`communique.toml`. Starting it by hand always makes a release. Then it starts
`release.yml`, which tests and publishes the release branch.

**Token and permissions:** without `publish-workflow`, the job itself only needs
`contents: read`. The `token`
has to come from a GitHub App, or be a personal access token. For what the built-in `GITHUB_TOKEN`
pushes, GitHub
[starts no workflows](https://docs.github.com/actions/using-workflows/triggering-a-workflow#triggering-a-workflow-from-a-workflow),
so the release would never get its checks. The GitHub App needs write access to
contents and pull requests, and read access to checks and commit statuses. If the
release changes files in `.github/workflows`, it also needs write access to
workflows.

| Input | Description |
|-------|-------------|
| `token` | Token for the API and for pushing. Required |
| `version` | Exact communiqué version. The default is the version of the action, so pinning the action pins both |
| `version-command` | Overrides `release.version` and `release.version_command` |
| `replace` | `true` replaces an unpublished release even if none of its checks failed |
| `if-due` | `true` does nothing unless a release is due |
| `publish-workflow` | File in `.github/workflows` to start for the release branch. Needs `actions: write` |
| `dry-run` | `true` changes nothing on GitHub |

The outputs are `status`, `version`, `tag`, `branch`, `source`, `commit` and
`pull-request`. `status` is `started`, `replaced`, `exists`, `nothing`, `not-due` or
`dry-run`.

**The workflow that publishes** needs the trigger `workflow_dispatch` with an input
called `branch`:

```yaml
on:
  workflow_dispatch:
    inputs:
      branch:
        description: Release branch, such as release/1.3.0
        required: true
        type: string
```

It runs on the branch that the starting workflow runs on, usually `main`. The action uses the
built-in token for this, so the `token` needs no access to actions. The workflow is started

- when the release was started or replaced
- when the release exists already, but only if you started the workflow by hand or
  repeated its run. That continues a release whose publishing never started. The
  workflow must not publish anything twice.

### `release-commit`

The first job of a workflow that publishes a release branch. It finds the commit, says
whether there is anything to publish, and tells your [release site](./release-site.md) about
it, if you have one:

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
      - uses: jdx/communique/release-commit@v1.18.0
        id: release
        with:
          branch: ${{ inputs.branch }}
          site: https://releases.example.org
```

Let all other jobs need this one and use its `commit`, because the branch can move. Give the
jobs that publish `if: needs.plan.outputs.publish == 'true'`. It is `false` once the tag
exists, for example after somebody resolved a conflict on the branch. Such a run only has to
test the branch and merge it back.

The step fails if the newest commit of the branch isn't the one that `release start` made, or
if the site refuses it. So it doesn't fit if your release adds a commit of its own to the
branch.

| Input | Description |
|-------|-------------|
| `branch` | The release branch. Required |
| `site` | Address of the release site, without a path. Needs `id-token: write` |
| `tag` | Name of the tag, if `release.tag` isn't the default. Write the version as `{version}` |
| `token` | Token for reading the branch and the tags. The default is the built-in one |

The outputs are `version`, `tag`, `commit` and `publish`.

### `release-notes`

Write the notes before the release is published, and save them for the job that
publishes:

```yaml
  notes:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      issues: read
      pull-requests: read
      id-token: write # signs in to Claude without a stored key
    steps:
      - uses: jdx/communique/release-notes@v1.16.0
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

The action checks out the commit with its whole history, so the job needs no
`actions/checkout`. It would replace the files of an earlier checkout. The artifact holds
`title.txt` and `notes.md` for 35 days. The run's summary shows the notes, and which
commits they leave out.

**Keep this job for the notes alone.** With `id-token: write`, everything that runs in it
can sign in as your workflow. The action therefore runs only a released communiqué
and never compiles anything.

**Signing in:** set the variables of your provider with `env`, as in the
[list below](#environment-variables). With `ANTHROPIC_API_KEY` or `OPENAI_API_KEY`, leave
out `id-token: write`.

| Input | Description |
|-------|-------------|
| `tag` | Tag of the release. It doesn't have to exist yet. Required |
| `commit` | Full hash of the release commit. The default is the commit of the workflow run. If the tag exists on another commit, the step fails |
| `package` | [Package](./configuration.md#package-releases) to write the notes for |
| `site` | Address of your [release site](./release-site.md), which then shows the notes. Needs `id-token: write` |
| `footer` | Markdown file from the release commit to add at the end, such as a note about sponsors. If the model copied it from earlier notes, everything from its first heading on is removed first |
| `artifact` | Name of the artifact. The default is `notes` |
| `token` | Token for reading commits, issues and pull requests. The default is the built-in one |
| `version` | Exact communiqué version. The default is the version of the action |

The outputs are `title`, and `path` for the folder with both files.

Communiqué searches the repository with [ripgrep](https://github.com/BurntSushi/ripgrep).
Without `rg` on the runner it still writes notes, but the model can't search. Install it
in a step before the action if you want that.

### `release-review`

Let Claude look for obvious malware in the changes since the last release, before you
publish. [Release Review](./review.md#in-a-workflow) shows the job.

### `release-stage`

Fill the draft and sign the packslip, while nothing is public yet:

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
    # Shared with release-publish: this deletes older drafts of the same release.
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
      - uses: jdx/communique/release-stage@v1.17.0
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

The [packslip](https://packslip.dev) is a signed list of the files, their checksums and
the programs in them. Installers such as mise check it. The action makes it with
[`jdx/packslip`](https://github.com/jdx/packslip), and the workflow file that contains
the job becomes its signer. No code of your repository runs in this action, so don't
build anything in the same job: whatever runs there could sign too.

| Input | Description |
|-------|-------------|
| `branch` | The release branch. Required |
| `commit` | Full hash of the tested commit. The action checks it out itself. Required |
| `artifacts` | Name or pattern of the workflow artifacts with the files. Required |
| `files` | Checksums of exactly these files in the format of `sha256sum`. Required |
| `notes` | Name of a workflow artifact with `title.txt` and `notes.md`. Without it, `release-publish` needs them |
| `packslip` | `false` makes no packslip |
| `signer` | Workflow and branch that must have signed. The default is any workflow of the repository |
| `archives` | Files with programs in them. The default is `*.tar.gz *.tgz *.tar.xz *.tar.zst *.zip` |
| `bin`, `resources`, `require`, `manifest`, `variants` | Passed to `jdx/packslip`. In `resources`, `asset:` takes the name of a file in the release |
| `attest` | `false` skips GitHub's own attestation of the archives, which private repositories may not have |
| `token` | Token for the draft. The default is the built-in one |
| `version` | Exact communiqué version. The default is the version of the action |
| `dry-run` | `true` checks the files and the branch, but signs nothing and makes no draft |

**Files from several jobs:** put their lists below each other. This is also how signed
macOS archives come in, which another job has made from unsigned ones:

```yaml
          artifacts: release-*
          files: |
            ${{ needs.build.outputs.sums }}
            ${{ needs.sign.outputs.files }}
```

Each file may be in only one of the lists. Leave the unsigned macOS archives out of the
first one, and give their artifact a name that `artifacts` doesn't match. A file that is in
no list stops the step, so an empty list is noticed too.

The outputs are `status`, `version`, `tag`, `release-url` and `files`. `files` is the
list of everything in the draft, with the packslip. Pass it to `release-publish`.
`status` is `staged` or `dry-run`.

If the step fails, repeat the job. It deletes the incomplete draft and makes a new one.

### `release-publish`

Publish the crates and then the draft, once everything else is ready. The crates are
compiled in a job without any secrets:

```yaml
  crates:
    needs: plan
    runs-on: ubuntu-latest
    permissions:
      contents: read
    outputs:
      sums: ${{ steps.pack.outputs.sums }}
    steps:
      - uses: jdx/communique/release-crates@v1.18.0
        id: pack
        with:
          commit: ${{ needs.plan.outputs.commit }}

  publish:
    needs: [plan, test, crates, stage]
    # Shared with release-start, so that this release isn't replaced meanwhile.
    concurrency:
      group: release-branch
      cancel-in-progress: false
      queue: max # a waiting job is never pushed out
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write # crates.io
    steps:
      - uses: jdx/communique/release-publish@v1.17.0
        with:
          token: ${{ secrets.RELEASE_TOKEN }}
          branch: ${{ inputs.branch }}
          commit: ${{ needs.plan.outputs.commit }}
          crates: ${{ needs.crates.outputs.sums }}
          files: ${{ needs.stage.outputs.files }}
          signer: .github/workflows/release.yml@refs/heads/main
```

`release-crates` checks out the commit, runs `cargo package --locked`, and gives out the
checksums. Without `packages`, cargo takes the package at the top of the repository, or the
default members of a workspace. If only some crates have a new version, name those:
`packages: one two`. Keep the job for this alone, because the build scripts of all
dependencies run in it.

The checksums only fit crates that the same version of cargo packs. `release-crates` therefore
adds a comment with its version, and `release-publish` installs that one with rustup if the
runner has another by then. A nightly isn't named, so pin it in both jobs.

`plan` is the job with [`release-commit`](#release-commit), and `test` stands for a job of
your own that tests the commit. `stage` is the job from above. Pass checksums as job
outputs, as here. A file that was replaced later is noticed that way.

**Token and permissions:** the `token` needs write access to contents. It makes the
tag, so the tag rules have to allow it. With the built-in token, the release starts no
other workflows. `id-token: write` is only needed for
[trusted publishing](https://crates.io/docs/trusted-publishing). The action gets that
token after all checks have passed, and only if a crate is missing on crates.io.

| Input | Description |
|-------|-------------|
| `token` | Token that publishes the release. Required |
| `branch` | The release branch. Required |
| `commit` | Full hash of the tested commit. The action checks it out itself. Required |
| `crates` | Checksums of the compiled crates in the format of `sha256sum`, or `none`. Required |
| `files` | Checksums of all files of the draft in the same format, or `none`. Required |
| `signer` | Workflow and branch that must have signed the packslip. The default is any workflow of the repository |
| `notes` | Name of a workflow artifact with `title.txt` and `notes.md`. The default is the text of the draft. Required if there is no draft |
| `crates-io-token` | Token for crates.io, for example for a crate that was never published before. The default is trusted publishing |
| `version` | Exact communiqué version. The default is the version of the action |
| `dry-run` | `true` checks everything and publishes nothing |

The outputs are `status`, `version`, `tag` and `release-url`. `status` is `published`,
`already-published` or `dry-run`.

If the step fails, repeat the job. It skips what is public already.

### `release-finish`

Merge the release back as the last job of the workflow that publishes it:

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
      - uses: jdx/communique/release-finish@v1.16.0
        with:
          token: ${{ github.token }}
          wait: true
```

**Token and permissions:** the `token` needs write access to contents and pull
requests. For `wait`, it also needs read access to checks and commit statuses. The built-in one works with the permissions above. Then the merge starts
no workflows on `main`, so the merge commit gets no checks and `release-start` can't
release it. Use the other token if nothing else is merged soon.

| Input | Description |
|-------|-------------|
| `token` | Token for the API. Required |
| `version` | Exact communiqué version. The default is the version of the action |
| `tested-commit` | Full hash of the commit whose checks passed. If the release branch is at another one, nothing is merged and the step fails. On a release branch, the default is the commit of the workflow run. Needs a communiqué newer than 1.13.0 |
| `wait` | `true` waits until the [checks that `main` requires](./release-branches.md#wait-for-the-checks) have finished on the pull request |
| `wait-minutes` | Give up waiting after this time. The default is 30. Give the job a longer `timeout-minutes` |
| `release` | Version or tag to merge back. Found by itself when one release is waiting |
| `dry-run` | `true` changes nothing on GitHub |

**Which commit it merges:** in a workflow that runs on the release branch, the action
only merges the commit of that run (`github.sha`). Let the job need the checks, and
nothing untested reaches `main`: a newer push gets its own run. On another branch,
for example on a schedule on `main`, the action can't know what was tested and
merges the newest commit of the release branch, unless you set `tested-commit`.

The outputs are the same, and `merge-commit`. `status` is `merged`,
`already-merged`, `nothing` or `dry-run`.

The actions run on Linux and on macOS with Apple silicon. They check the download
against the file list that GitHub signed for the release.

### `release-sign`

Sign the macOS programs in finished archives and have Apple check them, in a job
without your build. See [Signing for macOS](./signing-macos.md).

## Dry run in PRs

Run communiqué in `--dry-run` mode on pull requests to preview release notes without publishing. This still invokes the LLM and incurs API charges on each run:

```yaml
name: Preview Release Notes

on:
  pull_request:
    branches: [main]

jobs:
  preview:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install communique
      - name: Preview release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_API_KEY: ${{ secrets.ANTHROPIC_API_KEY }}
        run: |
          TAG="v$(cargo metadata --format-version=1 --no-deps | jq -r '.packages[0].version')"
          communique generate "$TAG" --dry-run
```

## Anthropic workload identity federation

Instead of storing a long-lived `ANTHROPIC_API_KEY` secret, a workflow can prove its identity to Anthropic with the OIDC token GitHub issues to each job. communiqué exchanges that token for an Anthropic access token that expires on its own, so there is no key to leak or rotate.

First, in the Claude Console, [connect a GitHub Actions workload](https://platform.claude.com/docs/en/manage-claude/wif-providers/github-actions): this registers GitHub as an issuer and creates a service account and a federation rule. Restrict the rule to the repository and branch or tag that publishes your releases.

Then grant the job `id-token: write` and set the IDs from the Console. They are identifiers, not secrets, so they can live in the workflow file or in repository variables:

```yaml
permissions:
  contents: write
  id-token: write # lets the job request a GitHub OIDC token

jobs:
  release-notes:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo install communique
      - name: Generate release notes
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          ANTHROPIC_FEDERATION_RULE_ID: fdrl_...
          ANTHROPIC_ORGANIZATION_ID: 00000000-0000-0000-0000-000000000000
          ANTHROPIC_SERVICE_ACCOUNT_ID: svac_...
        run: communique generate "${{ github.ref_name }}" --github-release
```

No step is needed to fetch or exchange the token: when the federation variables are set and `ANTHROPIC_API_KEY` is not, communiqué requests the OIDC token from the runner (audience `https://api.anthropic.com`), exchanges it at `/v1/oauth/token`, and renews the access token if a run outlives it.

- `ANTHROPIC_API_KEY` takes precedence when it is set to a non-empty value, so remove it from the job when switching to federation.
- Set `ANTHROPIC_WORKSPACE_ID` (`wrkspc_...`) when the federation rule covers more than one workspace.
- Set `COMMUNIQUE_ANTHROPIC_IDENTITY_TOKEN_AUDIENCE` if your federation rule matches a different audience.
- Outside GitHub Actions, or to supply the identity token yourself, set `ANTHROPIC_IDENTITY_TOKEN_FILE` to a file holding the JWT (reread on every exchange) or `ANTHROPIC_IDENTITY_TOKEN` to the JWT itself. Either one takes precedence over the runner's token. Identity tokens are usually single-use, so whatever writes the file must put a fresh JWT there before each exchange; a literal `ANTHROPIC_IDENTITY_TOKEN` is sent every time and cannot renew an access token, so it only suits runs shorter than the access token's lifetime. Prefer the runner's token for long GitHub Actions jobs.
- If the exchange is denied, Anthropic returns only `Authentication failed`; the reason is shown on the [authentication history page](https://platform.claude.com/settings/workload-identity-federation?tab=history) in the Claude Console.

## Environment variables

| Variable | Description |
|----------|-------------|
| `ANTHROPIC_API_KEY` | API key for Anthropic (Claude models) |
| `ANTHROPIC_AUTH_TOKEN` | Bearer token for Anthropic, used when neither an API key nor federation is configured |
| `ANTHROPIC_PROFILE` | `ant` profile for the [Claude Console login](./getting-started#claude-console-login) |
| `ANTHROPIC_FEDERATION_RULE_ID` | Federation rule (`fdrl_...`) for [workload identity federation](#anthropic-workload-identity-federation) |
| `ANTHROPIC_ORGANIZATION_ID` | Anthropic organization UUID, required with the federation rule |
| `ANTHROPIC_SERVICE_ACCOUNT_ID` | Optional service account (`svac_...`) the federation rule targets |
| `ANTHROPIC_WORKSPACE_ID` | Workspace (`wrkspc_...`), required when the federation rule covers several |
| `ANTHROPIC_IDENTITY_TOKEN_FILE` | Path to an OIDC identity token to exchange, instead of the GitHub Actions one |
| `ANTHROPIC_IDENTITY_TOKEN` | OIDC identity token to exchange, as a literal value |
| `COMMUNIQUE_ANTHROPIC_IDENTITY_TOKEN_AUDIENCE` | Audience for the GitHub Actions OIDC token (default `https://api.anthropic.com`) |
| `OPENAI_API_KEY` | API key for OpenAI-compatible providers |
| `OPENAI_BASE_URL` | Custom OpenAI-compatible API endpoint |
| `OPENAI_CUSTOM_HEADERS` | JSON object of HTTP headers; repeatable `--header` flags take precedence |
| `GITHUB_TOKEN` | Token for GitHub API access (PR details, releases) |

The provider is auto-detected from the model name: `claude-*` models use Anthropic, everything else uses OpenAI-compatible endpoints.
