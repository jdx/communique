# Release Site

The release site is a small web page that asks you before a release goes out. A job that
publishes waits until you have confirmed its release with a passkey, for example on your
phone. Someone who can push to your repository, or who has stolen a token of yours, can't
confirm it. [What it can't do](#limits) names what it doesn't protect against.

It runs as a [Cloudflare Worker](https://developers.cloudflare.com/workers/) in your own
account. Its source is in
[`release-site`](https://github.com/jdx/communique/tree/main/release-site). It works for
any project that publishes with GitHub Actions, also if it doesn't use communiqué
otherwise.

For each release that waits, the site shows:

- **a light**: red, yellow or green, with the reason in a sentence or two. The
  [review](./review.md#the-verdict) gives it after it has read the changes
- **a prompt** that you copy into an agent of your choice, which then tells you GO or NO-GO
- the release notes

You can confirm or reject several at once.

<img src="./release-site.png" alt="The page of a release on a phone, with made-up data. The light of example/widget 3.8.0 is red, because its publish script runs a download without checking its checksum. Below it are the button that copies the prompt, the release notes, and the buttons to reject and to confirm." width="390">

## What you need

- A Cloudflare account with a domain and [Access](https://developers.cloudflare.com/cloudflare-one/access-controls/)
- A device with a passkey
- Repositories that may use custom deployment protection rules. GitHub calls them a
  [public preview](https://docs.github.com/actions/how-tos/deploy/configure-and-manage-deployments/configure-custom-protection-rules),
  and on the Free, Pro and Team plans they only work in public repositories
- [mise](https://mise.jdx.dev), [rustup](https://rustup.rs) and [Node.js](https://nodejs.org) with npm on your computer

The examples use the address `https://releases.example.org` and the repository
`example/widget`.

## What a confirmation covers

GitHub asks the site whenever a job reaches the environment `release`. The site answers
after you have decided, or at once if you have already confirmed that release. A
confirmation lets further jobs through for 24 hours if all of this is the same:

- the repository
- the released commit
- the version. `release/1.2.3`, `v1.2.3` and `1.2.3` are the same version
- the commit that the workflow comes from. The released commit itself counts too

Any other commit waits again. **Reject** refuses the jobs that wait now, and ends an
earlier confirmation of that release. If somebody repeats a rejected job, it waits for you
again.

While a job waits, its run on GitHub links to the page where you decide. The link is in the
column **Comment** of the box **Deployment protection rules**. The site posts it once for each
run and environment, and it still works if the run is repeated. Everybody who can see the run
can see the link, but only you can open it. If GitHub doesn't take it, the job waits just the
same, and you find it on the first page of the site.

**Confirm** is only there for releases with a finished review. For all others, the button
says **Confirm without review**. The review has to come from the run that waits. If several
runs wait for the same release, each needs one of its own.

## The light and the prompt

| Light | |
|-------|---|
| Red | Don't release this yet |
| Yellow | Check something first |
| Green | Nothing has to be checked first |
| Gray | There is no finished review |

**The light is the opinion of a model, and not a decision.** It changes nothing about what you
can confirm. If several runs wait for the same release, the worst of their lights counts.

A review from an older version of communiqué has no verdict of its own. Then the worst finding
counts: high is red, and medium is yellow. It is also yellow if the review skipped changed files, or
if there are dependencies that nobody has vetted and the review hasn't read. A green verdict
next to a high finding doesn't count either.

**Copy prompt** copies everything that an agent needs to look into the release: the commits and
links, what to check, the findings, what the review hasn't read, and what the site itself noticed.
That is, for example, changed workflows and release scripts, new dependencies, commits without a
pull request and an earlier release that you never confirmed. **Show prompt** shows it on the page.
Paste it into an agent that can read the repository.

The prompt quotes findings, file names and release notes, and an attacker can have written some of
that. It says so to the agent, but use one that can't confirm or publish anything.

## Set it up

### 1. Deploy the Worker

```bash
git clone https://github.com/jdx/communique
cd communique
mise run build-site
cd release-site
cp wrangler.jsonc wrangler.local.jsonc
```

Git ignores `wrangler.local.jsonc`. Add your address and settings to it:

```jsonc
{
  // … what is already there
  "routes": [{ "pattern": "releases.example.org", "custom_domain": true }],
  "vars": {
    "ORIGIN": "https://releases.example.org",
    "OWNER": "you@example.org",
    "ACCOUNTS": "example",
    "APP_ID": "123456"
  }
}
```

You get the number for `APP_ID` in step 3. Then deploy it:

```bash
npx wrangler@4.177.0 deploy --config wrangler.local.jsonc
```

The site answers `Not available` until the next step is done.

### 2. Protect it with Cloudflare Access

Create a self-hosted Access application for `releases.example.org` with a policy that only
allows your own email address, the one in `OWNER`.

GitHub and your jobs can't sign in there. In the application, open **Destinations** →
**Public path overrides** → **Manage public paths**, and make only these two public:

- `/webhook`, where the site checks GitHub's signature
- `/api/*`, where it checks a token for each request

Open the site. It now lists the settings that are missing.

### 3. Create the GitHub App

[Create a GitHub App](https://github.com/settings/apps/new) with:

| Field | Value |
|-------|-------|
| Webhook URL | `https://releases.example.org/webhook` |
| Webhook secret | A new random one, such as from `openssl rand -hex 32` |
| Actions | Read-only |
| Contents | Read-only |
| Deployments | Read and write |
| Pull requests | Read-only |
| Subscribe to events | Deployment protection rule |

If your repositories are in more than one account, allow any account to install it. The site
ignores all installations outside `ACCOUNTS`.

The site needs to write deployments to answer for a waiting job, and to put its link next to it.

Put the App's number into `APP_ID` and deploy again. Then generate a private key, and save
the key and the webhook secret as secrets of the Worker:

```bash
openssl pkcs8 -topk8 -nocrypt -in your-app.private-key.pem -outform DER | openssl base64 -A | npx wrangler@4.177.0 secret put APP_KEY --config wrangler.local.jsonc
```

```bash
npx wrangler@4.177.0 secret put WEBHOOK_SECRET --config wrangler.local.jsonc
```

Delete the downloaded key file afterwards. **Whoever has this key can let every job
through.** Keep it nowhere else.

### 4. Add your passkey

Only this program can add a passkey, the site itself can't:

```bash
cargo run --release --bin enroll https://releases.example.org
```

Open the link that it prints on the device with the passkey, and paste the answer into the
terminal within two minutes. Save the line that it prints:

```bash
npx wrangler@4.177.0 secret put PASSKEY --config wrangler.local.jsonc
```

There is one passkey. Adding another one replaces it. Use a passkey that is synced or
backed up; if you lose it, run these two commands again.

### 5. Turn it on in a repository

1. Install the App in the repository.
2. Open **Settings** → **Environments** and create `release`, or open it.
3. Under **Deployment protection rules**, enable your App.
4. Turn off **Allow administrators to bypass configured protection rules**. Otherwise a
   stolen admin login can skip the site with one click.
5. Limit **Deployment branches and tags** to those that your workflows run from. GitHub
   compares the branch of the run, and not what you type into its inputs: a workflow that
   you start on `main` to publish `release/1.2.3` needs `main` here.
6. Move the secrets for publishing from the repository into this environment. With trusted
   publishing, require the environment `release` at the registry.

If the repository already has a release, you can now add a [starting point](#starting-point), so
that its first review doesn't read every dependency.

Every job that publishes needs `environment: release`. A job without it isn't asked about.
The rule doesn't work with `deployment: false`.

## Get an email

The site can email you when a release starts to wait, with its repository, version and commit, the
state of its review, and the link to the page where you decide. Cloudflare sends it, so there is
no key for a mail provider. Sending to your own verified address is free.

1. In Cloudflare, set up a
   [sending domain](https://developers.cloudflare.com/email-service/configuration/domains/), best a
   subdomain only for this, and
   [verify the address](https://developers.cloudflare.com/email-service/configuration/destination-addresses/)
   that gets the emails.
2. Add the sender and the binding to `wrangler.local.jsonc`, and deploy again:

```jsonc
{
  // … what is already there
  "vars": {
    // … what is already there
    "MAIL_FROM": "releases@mail.example.org"
  },
  "send_email": [{
    "name": "EMAIL",
    "destination_address": "you@example.org",
    "allowed_sender_addresses": ["releases@mail.example.org"]
  }]
}
```

The emails go to `OWNER`. To get them somewhere else, set `MAIL_TO` and use the same address as
`destination_address`.

There is one email for each run that waits, and another one if it is repeated and waits again.
Releases that you have already confirmed don't send any. If Cloudflare doesn't take an email, the
site tries it up to three times and then says so on its first page. The release waits just the
same.

## Say what a run publishes

A workflow that runs on a push, a published release or a schedule needs nothing more: it
publishes the commit that it runs on.

If you start a workflow with a button, GitHub only tells the site which commit the workflow
comes from, and not what you typed into its inputs. So the first job says which commit the
run publishes:

```yaml
on:
  workflow_dispatch:
    inputs:
      branch:
        description: Release branch, such as release/1.2.3
        required: true

permissions: {}

jobs:
  plan:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write
    outputs:
      commit: ${{ steps.release.outputs.commit }}
    steps:
      - uses: jdx/communique/release-commit@v1.19.0
        id: release
        with:
          branch: ${{ inputs.branch }}
          site: https://releases.example.org

  publish:
    needs: plan
    runs-on: ubuntu-latest
    permissions:
      contents: read
    environment: release
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          ref: ${{ needs.plan.outputs.commit }}
```

Two things matter here:

- **The run has to stop if the site refuses the statement.** `needs: plan` does that.
- **Every later job has to use this exact commit,** and not the branch, which can move.

The site only accepts it if the branch or tag is at that commit right now, and only from
[some workflows](#which-workflows-can-send-something). They need no entry in the settings.

The action takes branches that [`release start`](./release-branches.md) made. For anything
else, send the statement yourself:

```sh
token=$(curl -fsS --retry 3 -H "Authorization: Bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" \
  "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$SITE" | jq -r .value)
jq -n --arg commit "$COMMIT" --arg ref "refs/heads/$BRANCH" '{commit: $commit, ref: $ref}' |
  curl --fail-with-body -sS --retry 3 -H "Authorization: Bearer $token" \
    --data-binary @- "$SITE/api/v1/releases"
```

A run can't change what it has said, also if you repeat it. If the branch has moved, start
a new run. Make the statement in the first job, and let all others need it: any job of this
workflow with `id-token: write` could make it otherwise.

A run that hasn't said anything can still be confirmed. The page says that it isn't known
what it publishes, and the confirmation only counts for that one attempt.

## Send notes and a review

For a review by Claude, use the action
[`release-review`](./review.md#in-a-workflow), and for notes
[`release-notes`](./github-actions.md#release-notes). With the input `site`, both send
everything below by themselves.

Jobs can send release notes and a review. They are only shown to you. **Nothing that a job
sends can confirm a release.**

Get a token as above. Every request needs `Authorization: Bearer <token>`, with the
site's address as the token's audience.

| Request | What it does |
|---------|--------------|
| `POST /api/v1/releases` | Says what this run publishes. Send `commit` and `ref` |
| `GET /api/v1/releases/<commit>` | Says where a review should begin, and what it still has to read |
| `POST /api/v1/reports` | Sends notes or a review |

### Which workflows can send something

A workflow can state a release and send reports if all of this is true:

- **The App is installed in its repository,** and the account is in `ACCOUNTS`.
- **It comes from the default branch** of this repository. If one workflow calls another, that
  goes for both, and both have to come from the same commit. A shared workflow of another
  repository can only send something if that repository belongs to an account in `ACCOUNTS`, and
  if it is called by its full commit, not by a branch or a tag. Then the run may not call any
  other workflow by a branch or a tag either.
- **A push, a schedule or the button started it** (`push`, `schedule` or `workflow_dispatch`).
  The site refuses all other events. Strangers can cause some of them, such as
  `pull_request_target`, `issue_comment` and `workflow_run`.

A workflow that runs on a tag or a published release doesn't come from the default branch, so
it can't send anything. It can still wait for you, and an earlier confirmation of the same
commit lets it through.

What a job sends only counts for its own run. So the review has to be a job of the workflow that
publishes, and not of another one. If you want to allow fewer workflows, use the setting
[`REPORTERS`](#settings).

### What to read

`GET /api/v1/releases/<commit>` answers with the last confirmed or published release in
`base`, or `null`. `packages` are the dependencies that aren't on your list of vetted
versions:

```json
{
  "name": "1.2.3",
  "commit": "1111111111111111111111111111111111111111",
  "base": { "name": "1.2.2", "commit": "2222222222222222222222222222222222222222", "kind": "confirmed" },
  "complete": true,
  "verdict": true,
  "packages": [
    { "name": "left-padding", "version": "0.1.0", "checksum": "<SHA-256 from Cargo.lock>" }
  ]
}
```

`kind` is `confirmed` if you confirmed that release here. If it is `published`, the site only
knows it from the tag of the newest release on GitHub, which somebody could have moved.

If `complete` isn't `true`, the site couldn't read every `Cargo.lock` of this commit, because
one has an unexpected form or there are more than 30. Then a dependency that is missing in
`packages` isn't necessarily vetted, and a review has to read all of them.

Dependencies without a checksum, such as those from Git, can't be on the list of vetted
versions, and they aren't in this answer either. A review has to look for them in
`Cargo.lock`. The site shows them on the page of the release.

### Notes

```json
{
  "kind": "notes",
  "commit": "1111111111111111111111111111111111111111",
  "state": "done",
  "title": "1.2.3: smaller fixes",
  "text": "- Say which file couldn't be read"
}
```

### Review

```json
{
  "kind": "review",
  "commit": "1111111111111111111111111111111111111111",
  "state": "done",
  "summary": "Read all changed files. One thing deserves a look.",
  "verdict": { "light": "yellow", "text": "A download isn't checked.", "model": "claude-haiku-5-5" },
  "findings": [
    {
      "severity": "medium",
      "path": "scripts/publish.sh",
      "line": 12,
      "text": "The script downloads a file and doesn't check its checksum."
    }
  ],
  "read": ["src/", "scripts/"],
  "unread": ["tests/archive.bin (not text)"],
  "packages": [
    { "name": "left-padding", "version": "0.1.0", "checksum": "<SHA-256 from Cargo.lock>" }
  ]
}
```

| Field | |
|-------|---|
| `state` | `running`, `done` or `failed`. Send `running` first, so that the page can say so |
| `text`, `summary` | Required if `state` is `done`. Up to 200,000 characters |
| `verdict` | Optional: a `light` that is `red`, `yellow` or `green`, and the reason as `text` with up to 2,000 characters. `model` says who gave it. Only send it if the answer about the release has `"verdict": true`, because older sites refuse it |
| `findings` | Up to 500. `severity` is `high`, `medium` or `low`, and `text` is required |
| `read`, `unread` | What the review has read, and what it couldn't. Up to 5,000 entries each |
| `packages` | The dependencies that the review has read. Up to 10,000 |

A request can have up to 1 MB. Unknown fields are refused. A newer report replaces an older
one of the same kind, commit and run. If a job ends while its report still says `running`, the
page says that it stopped.

### How a report is tied to its commit

For each request, the site checks that:

1. GitHub signed the token for this site, and it hasn't expired
2. the App is installed in its repository, and
   [its workflow can send something](#which-workflows-can-send-something)
3. GitHub knows that run, with the same repository, workflow, event, commit and attempt, and
   it is still going
4. the run has stated this commit, or runs on it

So a report can't be for another commit than the one that its run publishes. The page only
counts reports of the runs that wait. If another
run states the same commit, its reports don't appear there. After your decision, the page
keeps showing the reports of the runs that waited then.

If several runs wait for one release, one confirmation lets all of them through. So the prompt
has the findings of all their reviews, and a dependency only counts as read if each review has
read it.

A report is still only as honest as its workflow: whoever can change that can also change what
it says.

An error comes as `{"error": "…"}`:

| Status | Meaning |
|--------|---------|
| 400, 422 | The body has an unexpected form |
| 401 | The token isn't valid or has expired |
| 403 | This job may not send that. The text says why |
| 409 | The branch or tag isn't at this commit, the run has already stated something else, or it was started by a push, a release or a schedule and publishes its own commit |
| 413 | The body is too long |
| 502, 503 | GitHub didn't answer. Try again |

## Vetted versions

The site keeps a list of dependency versions that a review doesn't need to read again. An
entry is the name, version and checksum of a crate.

- A version gets on the list when you confirm a release whose review names it in
  `packages`. The site checks that it is really in the `Cargo.lock` of that release.
- **Confirm without review** adds nothing.
- A [starting point](#starting-point) adds what the newest release of a repository contains.
  Those entries are marked as not reviewed.
- Your own crates count as vetted if a run that you confirmed after a review published them.
- You can take a version off. The page then says which confirmed releases contain it.

### Starting point

Without one, the first review of a repository reads all of its dependencies. To begin with those
of its newest release as known, open **Vetted versions** → **Add a starting point**, type any
part of the repository's name and choose it. Or open its own address:

```text
https://releases.example.org/vetted/start/example/widget
```

The page says which release it is, and how many versions it would add. Nothing changes until you
press the button and use your passkey, so you can link to this address from anywhere. As long as
a repository has neither a starting point nor a confirmed release, the page of a release that
waits links to it too, if there is an earlier published one.

There can only be a starting point if the repository has a published release with dependencies in a
`Cargo.lock`. Drafts and prereleases don't count. Versions that you took off the list stay off.

**No review has read these versions.** If that release already contained something bad, later
reviews skip it.

## Show it on another page

Set the secret `STATUS_KEY` to what `openssl rand -hex 32` prints. A key needs at least 32
characters, and only letters, digits and `-._~+/=`. Another page can then ask what waits.
To try it, paste the same key after the first command:

```bash
read -rs STATUS_KEY
curl -H "Authorization: Bearer $STATUS_KEY" https://releases.example.org/api/v1/waiting
```

```json
{
  "waiting": [
    {
      "repository": "example/widget",
      "name": "1.2.3",
      "commit": "1111111111111111111111111111111111111111",
      "since": "2026-01-31T12:00:00.000Z",
      "jobs": 1,
      "waits": [{ "run": 7, "attempt": 2, "environment": "release" }],
      "review": "done",
      "url": "https://releases.example.org/release?key=…"
    }
  ]
}
```

Each entry in `waits` identifies a workflow run ID, attempt number and environment waiting
for this release. Match all three within the repository to find the confirmation `url`.
Several runs can share a release, and one run can wait on multiple environments.
The release commit can differ from the workflow head.

`review` is `none`, `running`, `done` or `failed`. The key can only read this. It doesn't
show reports.

## Settings

| Name | |
|------|---|
| `ORIGIN` | The address of the site, without a slash at the end |
| `OWNER` | The email address that you sign in with at Cloudflare Access |
| `ACCOUNTS` | GitHub accounts whose repositories count, separated by commas |
| `APP_ID` | The number of the GitHub App |
| `ENVIRONMENTS` | Environments that wait for you, separated by commas. Default: `release` |
| `REPORTERS` | Optional. Allows fewer workflows to state releases and send reports, as JSON: `{"example/widget":{"workflows":["release.yml"],"refs":["refs/heads/main"]}}`. Repositories that aren't in it can't send anything then, and `{}` stops all. If one workflow calls another, list both files. It can't allow more than [these rules](#which-workflows-can-send-something), so another branch than the default one has no effect |
| `MAIL_FROM` | Optional sender of [emails](#get-an-email) about releases that wait. Without it, none are sent |
| `MAIL_TO` | Optional address that gets them. Default: `OWNER` |
| `BACK_URL` | Optional link to another page of yours |
| `APP_KEY` | Secret. The private key of the App, as in step 3 |
| `WEBHOOK_SECRET` | Secret. At least 32 characters |
| `PASSKEY` | Secret. The line that `enroll` prints |
| `STATUS_KEY` | Optional secret for `/api/v1/waiting` |

## Limits

- **It trusts your Cloudflare account and the App's key.** Whoever can change the Worker,
  its secrets or its Access application can let jobs through.
- **It can't see what a workflow does.** A changed workflow can state one commit and publish
  something else. The prompt names changed workflows and release scripts, but you or your
  agent have to read them.
- **Every workflow of your default branch can speak for its own run,** if one of its jobs has
  `id-token: write`. If it also has a job that waits for you, it can say what that run publishes
  and send a review for it. After a confirmation, any such workflow of the same commit can state
  that release and goes through for 24 hours. `REPORTERS` can limit this to the workflows that
  you name.
- **Warnings go by file names.** Any other file can do harm too.
- **It can't see other inputs.** If your workflow has more inputs than the branch, such as a
  channel, the page doesn't show them. Within the 24 hours, anybody who may start the
  workflow can run it again for the same commit with other values. Work such values out from
  the commit instead.
- **It can't pin what you don't pin.** Actions and workflows of others that you use by a
  branch or tag, such as `@v1`, can change while your own commit stays the same. The site
  warns about such workflows, but GitHub doesn't tell it about actions. Use complete commits
  for both.
- **Admins can go around it.** Somebody with admin rights in a repository can take the rule
  off its environment. Whoever is signed in as the owner of the GitHub App may be able to
  create a new key for it. Protect these accounts with passkeys too.
- Dependencies are only compared for `Cargo.lock`. Other lock files are listed as changed.
  If a folder is a Cargo workspace of its own without a `Cargo.lock`, but there is one further
  up, the site doesn't notice that its dependencies are missing.

## Update it

Run this in the folder `communique`, not in `release-site`:

```bash
git pull
mise run build-site
cd release-site
npx wrangler@4.177.0 deploy --config wrangler.local.jsonc
```

What the site has saved stays, and so do its secrets.

To see the site with made-up releases on your own computer, run `mise run demo-site` and
open `http://localhost:8896`.

## If something doesn't work

| | |
|---|---|
| The site says `Not available` | You aren't signed in through Access, `OWNER` is another address, or `ORIGIN` isn't the address in your browser |
| A job waits but isn't listed | Load the page again. It then also asks GitHub itself, about repositories that stated a release in the last 35 days or are in the App's newest webhooks. If it still isn't there, repeat the webhook in the App's settings under **Advanced**. GitHub keeps it for 3 days, so after that, cancel the run and start it again. Also check that the App is installed in this repository, its account is in `ACCOUNTS`, and the environment is in `ENVIRONMENTS` |
| GitHub shows failed webhooks | `403`: the secrets don't match. A page of Cloudflare: `/webhook` isn't public in Access. You can see and repeat them in the App's settings under **Advanced** |
| A repository is missing in the box for a starting point | The site keeps the list of repositories for up to a day, and reads it again in the background when you open a page. Type the complete name, such as `example/widget`, and choose **Look for example/widget on GitHub**: then it looks again, at most once a minute. If it still isn't there, the App isn't installed in it, or its account isn't in `ACCOUNTS` |
| A job can't state its release | The answer says why. Usually [the workflow can't send anything](#which-workflows-can-send-something), such as one of another branch, the App isn't installed in the repository, or the job has no `id-token: write` |
| The page shows no review, but one was sent | Another run has sent it. The review has to be a job of the workflow that waits |
| A job waits again after you confirmed | The commit, version or workflow is another one, or 24 hours are over |
