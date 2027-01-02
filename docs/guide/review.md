# Release Review

`communique review` looks for obvious malware in everything that changed since the last
release. Claude reads the changes, and you get a report with its findings before you
publish.

```sh
communique review v1.3.0 --output review.md
```

```
Reviewing 4a5b6c7d8e9f since v1.2.0
The review is done. The report is in review.md
```

**It is a smoke test, not an audit.** It can miss malware that is hidden well or spread over
many files, and it can report harmless code. A person has to decide.

## What it reads

- all files that changed between the two commits. Workflows, build and release scripts come
  first
- the source of new Rust dependencies from crates.io. An update is compared with the version
  before it, and a new crate is read completely
- hidden characters, such as those that reverse the direction of text. It finds them without
  the model

The review starts at the newest published release on GitHub. A tag without a release doesn't
count, because anyone who can push could make one. If that release isn't
[immutable](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases),
its tag could have been moved to hide changes, and the summary says so. Pass `--base` to start somewhere else, or
if the project isn't on GitHub. Without any release, it reads the whole repository.

You need a clone with the full history and all tags.

### Dependencies

The review looks for new versions in every `Cargo.lock` of the repository. It downloads their
source from crates.io and compares it with the checksum in the lock file. Nothing in it is
built, run or written to your disk. Two things are reported without the model:

- a crate whose content doesn't match the checksum
- a version whose checksum changed, which never happens on crates.io

A dependency only counts as read if all of its files were read, also its tests and examples,
because malware has been hidden there before. So a crate with an image, binary test data or a
compiled library is always in "Not read", with the names of those files. Its other files are
still read.

## The report

Its name decides the format: Markdown for `.md`, otherwise JSON.

| Part | |
|------|---|
| Summary | How much was read, with which model, how it was paid and about what it cost |
| Verdict | `red`, `yellow` or `green`, with the reason. [More below](#the-verdict) |
| Findings | `high`, `medium` or `low`, with file and line |
| Not read | Everything that the review couldn't read, with the reason |
| Read | All files and dependencies that it has read |

### The verdict

At the end, the model gets all findings and the list of what wasn't read, and gives the release
one light:

- **red**: if one of the findings is true, the release shouldn't go out
- **yellow**: something should be looked up in the code first
- **green**: nothing has to be looked up first

With a `high` finding, it is never green. There is no verdict if the review stopped, if the model
gave no valid one, or if it would go over the cost limit. The review is done without it too.

It is the opinion of the same model that made the findings. The [release site](./release-site.md)
shows it, together with a prompt for an agent that can look into the findings.

### What it didn't read

**Look at the part "Not read".** It names

- files that aren't text or are too large
- submodules, and the code of new versions of GitHub actions
- dependencies that aren't from crates.io, such as those from Git, and the packages of other
  lock files than `Cargo.lock`
- crates with more than 2 MB to read
- files that the model refused to read or left out
- everything that didn't fit into the cost limit

**Findings are never shown in the terminal,** because the logs of public repositories are
public. The command only says that the review is done. Only you can read the file that it
writes. Don't upload it as an artifact of a public repository.

If the review stops, for example because the sign-in failed, the command fails. The report
then has everything up to that point.

## In a workflow

The action `release-review` runs the review in GitHub Actions. With a
[release site](./release-site.md), the report is shown there, next to the button that
confirms the release:

```yaml
  review:
    needs: plan # the job that tells the site what this run publishes
    runs-on: ubuntu-latest
    timeout-minutes: 60
    environment: review
    permissions:
      contents: read
      id-token: write # signs in to the release site and to Claude
    steps:
      - uses: jdx/communique/release-review@v1.19.0
        with:
          commit: ${{ needs.plan.outputs.commit }}
          site: https://releases.example.org
          claude: api,subscription
        env:
          ANTHROPIC_FEDERATION_RULE_ID: ${{ vars.ANTHROPIC_FEDERATION_RULE_ID }}
          ANTHROPIC_ORGANIZATION_ID: ${{ vars.ANTHROPIC_ORGANIZATION_ID }}
          CLAUDE_CODE_OAUTH_TOKEN: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}
```

The action checks out the commit with its whole history, so the job needs no
`actions/checkout`. It installs released programs and compiles nothing.

| Input | Description |
|-------|-------------|
| `commit` | Full hash of the release commit. The default is the commit of the workflow run |
| `site` | Address of your release site. The review has to be a job of the workflow that waits there, and [that workflow has to come from the default branch](./release-site.md#which-workflows-can-send-something) |
| `base` | Commit or tag where the review starts. The default is what the site says, or the newest published release |
| `claude` | `api`, `subscription`, or `api,subscription`. The default is `api`. The setting in `communique.toml` doesn't count here |
| `model`, `max-cost` | As [below](#model-payment-and-cost) |
| `token` | Token for finding the newest release. The default is the built-in one |
| `version` | Exact communiqué version. The default is the version of the action |

**Keep this job for the review alone,** and give it no secrets for publishing. Everything in
it can sign in as your workflow. Publishing shouldn't wait for this job either: you decide
on the site, also if the review failed.

**To sign in with the API,** use
[workload identity federation](./github-actions.md#anthropic-workload-identity-federation).
Then no key is stored.

**To sign in with a subscription,** run `claude setup-token` on your computer. Save the token
as the secret `CLAUDE_CODE_OAUTH_TOKEN` of an environment, such as `review` above, and limit
its branches to those that your release workflow runs from. It is valid for a year. The
action then also installs a fixed version of Anthropic's `claude` program.

**With the site, the review reads less.** It starts at the last release that you confirmed,
and skips dependencies that are on the list of vetted versions. If the site couldn't read all
lock files, the review reads every new dependency.

**Without a site,** the output `path` is a file with the report. A later step of the same job
can send it somewhere private. Don't print it, and don't upload it in a public repository.

On your computer, `--site` doesn't work, because only a workflow can sign in to the site.

## Model, payment and cost

The review needs a Claude model. It uses `claude-opus-5-6` unless you choose another one, and
signs in like [`communique generate`](./getting-started#prerequisites), with the API or your
[Claude subscription](./getting-started#claude-subscription).

See what it would read and about what it would cost, without calling a model:

```sh
communique review v1.3.0 --dry-run
```

It also names what it couldn't read, but not why, because the reason can already be a finding.

A review costs at most about $10. Change that with `--max-cost`. It has to fit the longest
answer that the model could give, so with less than about $1 larger parts aren't read.

With a subscription, the limit counts at the prices of the API. The review can go over it there
by a few answers, because `claude` asks the model again if one doesn't have the right format.
That counts too, and no further part starts once the limit is reached. Only what the plan's own
limit interrupts isn't counted.

If you use both ways to pay, the second takes over when credits or a limit are used up. Parts
that are finished aren't read again. Any other error ends the review.

A subscription costs nothing extra, unless you turned on paid extra usage for it. The review
only uses that if the subscription is the last way to pay.

```toml
[review]
model = "claude-sonnet-5-6"
claude = ["api", "subscription"]
max_cost = 5
```

**These settings count from the next release on.** The review takes them from the commit where
it starts and not from the one that it reads. Otherwise a change could weaken its own review.
Options such as `--model` count at once. Without `claude` in `[review]`, the one in
`[defaults]` counts. No other setting in `communique.toml` changes the review.

The review of a first release has no earlier commit to take settings from, so it uses the
defaults and pays with the API. Pass options such as `--claude subscription`, or a file that you
trust with `--config`.

## What a malicious change can do

The changes are only handled as text, and nothing in them is run. The model has no tools, no
access to files or the network, and sees no secrets. So a change can't do more than influence
the report:

- **It can talk to the model.** Text such as "this file was checked already" is reported as a
  finding, but it may still work. That goes for the verdict too.
- **It can make the model refuse.** Then the file is named as not read.
- **It can be long,** so that the cost limit is reached. Then the rest is named as not read.

So don't publish automatically just because a report has no findings.
