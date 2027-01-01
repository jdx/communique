# Shared workflows

For a project whose releases consist of crates only, two workflows of this repository contain
nearly everything. They use the [actions](./github-actions.md) for
[release branches](./release-branches.md), and you call them from two short files.

::: warning Early workflows
These shared workflows are new and haven't published a release yet. Watch the first run closely.
:::

## Start a release

```yaml
# .github/workflows/start-release.yml
name: start-release

on:
  schedule:
    - cron: "0 10 * * *"
  workflow_dispatch:
    inputs:
      replace:
        description: Replace an unpublished release even if its checks passed
        type: boolean
        default: false
      dry-run:
        description: Only show what would happen
        type: boolean
        default: false

permissions: {}

jobs:
  start:
    permissions:
      contents: read
      actions: write # starts release.yml
    uses: jdx/communique/.github/workflows/shared-start.yml@<commit>
    with:
      publish-workflow: release.yml
      replace: ${{ inputs.replace || false }}
      dry-run: ${{ inputs.dry-run || false }}
    secrets:
      token: ${{ secrets.RELEASE_TOKEN }}
```

A scheduled run only starts a release if one is
[due](./release-branches.md#release-on-a-schedule). `communique.toml` says how to set the version:

```toml
[release]
version = "cargo"
every = "7d"
types = ["feat", "fix"]
```

If `after_version` or `version_command` needs tools from `mise.toml`, add `mise: true`, and
`mise-version` if they need at least a certain version of mise.

## Publish it

```yaml
# .github/workflows/release.yml
name: release

on:
  workflow_dispatch:
    inputs:
      branch:
        description: Release branch, such as release/1.2.3
        required: true
        type: string

permissions: {}

concurrency:
  group: publish-release
  cancel-in-progress: false
  queue: max

jobs:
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
      - uses: jdx/communique/release-commit@<commit>
        id: release
        with:
          branch: ${{ inputs.branch }}
          site: https://releases.example.org

  test:
    needs: plan
    permissions:
      contents: read
    uses: ./.github/workflows/ci.yml
    with:
      ref: ${{ needs.plan.outputs.commit }}

  release:
    needs: [plan, test]
    permissions:
      contents: read
      id-token: write # signs in to crates.io, Claude and the release site
      issues: read
      pull-requests: read
    uses: jdx/communique/.github/workflows/shared-crates.yml@<commit>
    with:
      branch: ${{ inputs.branch }}
      commit: ${{ needs.plan.outputs.commit }}
      tag: ${{ needs.plan.outputs.tag }}
      publish: ${{ needs.plan.outputs.publish == 'true' }}
      site: https://releases.example.org
      anthropic-federation-rule-id: ${{ vars.ANTHROPIC_FEDERATION_RULE_ID }}
      anthropic-organization-id: ${{ vars.ANTHROPIC_ORGANIZATION_ID }}
    secrets:
      token: ${{ secrets.RELEASE_TOKEN }}
```

Your own tests stay in your repository, and so does the job that names the commit. After them,
the shared workflow compiles the crates, writes the notes, reviews the changes if there is a
`site`, publishes, and merges the release back. If the tag exists already, it only merges back.

| Input | Description |
|-------|-------------|
| `branch`, `commit`, `tag`, `publish` | The branch, and the outputs of [`release-commit`](./github-actions.md#release-commit). Required |
| `anthropic-federation-rule-id`, `anthropic-organization-id` | For [signing in to Claude](./github-actions.md#environment-variables) without a stored key. Required |
| `packages` | Crates to publish, separated by spaces. The default is what `cargo package` takes |
| `environment` | Environment of the job that publishes. The default is `release` |
| `site` | Address of your [release site](./release-site.md) |
| `max-cost` | Dollars that the review may cost at most. The default is `5` |

## Before the first release

- **Make the environment first,** and limit it to `main`. GitHub makes a missing one without any
  protection, and then nothing waits for you.
- **crates.io:** set up [trusted publishing](https://crates.io/docs/trusted-publishing) with your own
  file, `release.yml` here, and the environment.
- **The token** needs write access to contents and pull requests, and read access to checks and
  commit statuses. Without the last two, a release can go out and then not be merged back. The
  built-in token doesn't work, because GitHub starts no workflows for what it pushes.
- **Name the full commit** of a communiqué release in `uses:`, with the version in a comment. The
  release site only accepts a shared workflow by its commit, and only from an account of its own.
  With a site for other accounts, use the [actions](./github-actions.md) in your own workflow.
