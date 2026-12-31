//! `communique release start`

use std::path::Path;
use std::process::{Command, Stdio};

use super::api::{Check, CheckState, PullRequest};
use super::due::{not_due_yet, nothing_worth_releasing};
use super::repo::Worktree;
use super::{
    BRANCH_PREFIX, Context, Outcome, PUBLISHING, Status, VersionRule, branch_for, is_version,
    short, version,
};
use crate::error::{Error, Result};

/// How many commits of the base branch to look at for one that passed.
const MAX_CANDIDATES: usize = 200;
/// GitHub refuses a pull request body above 65,536 characters.
const MAX_NOTES: usize = 60_000;

#[derive(Debug, Default)]
pub struct StartOptions {
    pub version_command: Option<String>,
    /// Replace an unpublished release even though none of its checks failed.
    pub replace: bool,
    /// Do nothing unless `release.every` and `release.types` allow a release.
    pub if_due: bool,
    pub dry_run: bool,
}

/// An open release pull request that isn't published yet.
struct OpenRelease {
    version: String,
    pr: PullRequest,
}

/// What sets the version.
enum How {
    Command(String),
    Rule(VersionRule),
}

/// The next release, committed but not pushed.
struct Prepared {
    version: String,
    notes: String,
    commit: String,
    files: Vec<String>,
}

pub async fn start(ctx: &Context, opts: &StartOptions) -> Result<Outcome> {
    let given = |command: &'_ Option<String>| {
        let command = command.as_deref().filter(|c| !c.trim().is_empty());
        command.map(|c| How::Command(c.to_string()))
    };
    let how = given(&opts.version_command)
        .or(ctx.config.version.map(How::Rule))
        .or_else(|| given(&ctx.config.version_command))
        .ok_or_else(|| {
            Error::Config(
                "nothing says how to set the version. Set `version = \"cargo\"`, \
                 `version = \"tag\"` or `version_command` under [release] in communique.toml, or pass --version-command"
                    .into(),
            )
        })?;

    ctx.repo.fetch(&ctx.base)?;
    if let Some(release) = ctx.unmerged_releases()?.first() {
        return Err(Error::Git(format!(
            "{} is published but not merged back into {} yet. \
             Run `communique release finish {}` first",
            release.tag, ctx.base, release.version
        )));
    }
    // Once its tag exists, the check above and the tag itself are enough.
    for version in ctx.repo.publishing()? {
        if ctx
            .repo
            .remote_tag(&ctx.config.tag_for(&version))?
            .is_none()
        {
            return Err(going_out(&version));
        }
    }
    let last = last_release(ctx)?;
    if opts.if_due {
        let mut reason = not_due_yet(ctx, last.as_deref())?;
        if reason.is_none() {
            let newest = ctx.repo.base_ref(&ctx.base);
            reason = nothing_worth_releasing(ctx, last.as_deref(), &newest)?;
        }
        if let Some(reason) = reason {
            return Ok(Outcome::new(Status::NotDue, reason));
        }
    }
    // Git can't store `release` and `release/1.2.3` next to each other.
    let blocker = BRANCH_PREFIX.trim_end_matches('/');
    if ctx
        .repo
        .exists_on_remote(&format!("refs/heads/{blocker}"))?
    {
        return Err(Error::Git(format!(
            "the remote has a branch named `{blocker}`, so `{BRANCH_PREFIX}<version>` can't be \
             created. Delete or rename that branch first"
        )));
    }

    let existing = open_release(ctx).await?;
    let mut failed = false;
    if let Some(open) = &existing {
        failed = has_failed(ctx, &open.pr.head.sha).await?;
        if !failed && !opts.replace {
            add_labels(ctx, opts, open.pr.number).await?;
            return existing_outcome(
                ctx,
                open,
                "is already started. Pass --replace to make it again from a newer commit",
            );
        }
    }

    let source = match newest_passing_commit(ctx, last.as_deref()).await? {
        Newest::Passed(source) => source,
        Newest::NoCommits => {
            return Ok(Outcome::new(
                Status::Nothing,
                format!("Nothing to release: {} has no new commits", ctx.base),
            ));
        }
        // The next scheduled run looks again.
        Newest::NonePassed {
            running: true,
            reason,
        } if opts.if_due => {
            return Ok(Outcome::new(
                Status::NotDue,
                format!("No release is due while checks are running: {reason}"),
            ));
        }
        Newest::NonePassed { reason, .. } => return Err(Error::GitHub(reason)),
    };
    // The commit that makes a release due may not have passed its checks yet.
    if opts.if_due
        && let Some(reason) = nothing_worth_releasing(ctx, last.as_deref(), &source)?
    {
        return Ok(Outcome::new(Status::NotDue, reason));
    }
    // Checks can fail later on, for example when somebody repeats them. The
    // release must not lose commits because of that.
    let previous_source = match &existing {
        Some(open) => ctx.repo.open_source(&open.pr.head.sha, &ctx.base)?,
        None => None,
    };
    if let (Some(open), Some(previous)) = (&existing, &previous_source)
        && *previous != source
        && !ctx.repo.is_ancestor(previous, &source)?
    {
        return Err(Error::Git(format!(
            "the newest commit that passed its checks is {}, but release {} was made from the \
             newer {}. Close its pull request to start from the older one: {}",
            short(&source),
            open.version,
            short(previous),
            open.pr.html_url
        )));
    }
    if let Some(open) = &existing
        && failed
        && !opts.replace
        && previous_source.as_ref() == Some(&source)
    {
        add_labels(ctx, opts, open.pr.number).await?;
        return existing_outcome(
            ctx,
            open,
            "failed its checks, and no newer commit has passed yet. \
             Fix the problem on the base branch, or repeat the checks",
        );
    }

    eprintln!("Preparing a release from {}", short(&source));
    ctx.repo.add_missing_tags()?;
    let Some(prepared) = prepare(ctx, &source, &how)? else {
        return Ok(Outcome::new(
            Status::Nothing,
            match how {
                How::Command(_) => "Nothing to release: the version command changed no files",
                How::Rule(VersionRule::Cargo) => {
                    "Nothing to release: no commit since the last release changed a crate"
                }
                How::Rule(VersionRule::Tag) => {
                    "Nothing to release: no commit since the last release is a feature or a fix"
                }
            },
        ));
    };
    let Prepared {
        version,
        notes,
        commit,
        files,
    } = prepared;
    let tag = ctx.config.tag_for(&version);
    let branch = branch_for(&version);
    for reference in [format!("refs/tags/{tag}"), format!("refs/heads/{branch}")] {
        if !ctx.repo.is_valid_ref(&reference)? {
            return Err(Error::Config(format!(
                "git doesn't accept the name {reference}. Change `tag` under [release] in \
                 communique.toml, or the version"
            )));
        }
    }

    if let Some(open) = &existing
        && open.version != version
    {
        return Err(Error::Git(format!(
            "the next version is {version}, but release {} is still open: {}. \
             Close that pull request to give up on it",
            open.version, open.pr.html_url
        )));
    }

    // The version command can take long enough for a release to come out. The ref
    // goes away after the tag was made, so it has to be looked at first.
    let publishing = ctx
        .repo
        .exists_on_remote(&format!("{PUBLISHING}{version}"))?;
    if ctx.repo.exists_on_remote(&format!("refs/tags/{tag}"))? {
        return Err(Error::Git(format!(
            "the tag {tag} exists already. The next release needs a newer version"
        )));
    }

    if publishing {
        return Err(going_out(&version));
    }

    let title = ctx.config.title_for(&version)?;
    let previous = ctx.repo.remote_branch(&branch)?;
    let status = if previous.is_some() {
        Status::Replaced
    } else {
        Status::Started
    };
    let mut outcome = Outcome {
        version: Some(version.clone()),
        tag: Some(tag),
        branch: Some(branch.clone()),
        source: Some(source.clone()),
        commit: Some(commit.clone()),
        ..Outcome::new(status, "")
    };
    if opts.dry_run {
        outcome.status = Status::DryRun;
        outcome.commit = None;
        outcome.message = format!(
            "Dry run, nothing was pushed.\n\
             Would {} {branch} with one commit on top of {}: {title}\n\
             Changed files:\n  {}",
            if previous.is_some() {
                "replace"
            } else {
                "create"
            },
            short(&source),
            files.join("\n  ")
        );
        return Ok(outcome);
    }

    ctx.repo.push(&commit, &branch, previous.as_deref())?;
    let body = pull_request_body(ctx, &version, &source, &notes);
    let (number, url) = match existing {
        Some(open) => {
            ctx.api
                .update_pull_request(open.pr.number, &title, &body)
                .await?;
            (open.pr.number, open.pr.html_url)
        }
        None => {
            let pr = ctx
                .api
                .create_pull_request(&branch, &ctx.base, &title, &body)
                .await?;
            (pr.number, pr.html_url)
        }
    };
    add_labels(ctx, opts, number).await?;
    outcome.message = format!(
        "{} {branch} from {}: {url}",
        if previous.is_some() {
            "Replaced"
        } else {
            "Started"
        },
        short(&source)
    );
    outcome.pull_request = Some(url);
    Ok(outcome)
}

/// Another commit would give the crates other checksums, and crates.io never
/// takes a version twice. So this version could never be finished.
fn going_out(version: &str) -> Error {
    Error::Git(format!(
        "crates of {version} may be public already, so this release can't be replaced. Repeat \
         the run that publishes it. To give up on {version} instead, close its pull request, \
         delete {PUBLISHING}{version} from the remote, and pass a --version-command that \
         sets a newer version"
    ))
}

fn existing_outcome(ctx: &Context, open: &OpenRelease, state: &str) -> Result<Outcome> {
    let head = &open.pr.head.sha;
    let source = ctx.repo.open_source(head, &ctx.base)?;
    // Not a later one, for example with the checksums of the files.
    let is_release_commit = source.is_some() && ctx.repo.release_source(head)? == source;
    Ok(Outcome {
        version: Some(open.version.clone()),
        tag: Some(ctx.config.tag_for(&open.version)),
        branch: Some(open.pr.head.branch.clone()),
        commit: is_release_commit.then(|| head.clone()),
        source,
        pull_request: Some(open.pr.html_url.clone()),
        ..Outcome::new(
            Status::Exists,
            format!("Release {} {state}: {}", open.version, open.pr.html_url),
        )
    })
}

/// The release pull request that is under way, if there is one.
async fn open_release(ctx: &Context) -> Result<Option<OpenRelease>> {
    let mut open = Vec::new();
    for pr in ctx.api.open_pull_requests(&ctx.base).await? {
        let Some(version) = pr
            .head
            .branch
            .strip_prefix(BRANCH_PREFIX)
            .filter(|v| is_version(v))
        else {
            continue;
        };
        let version = version.to_string();
        let tag = ctx.config.tag_for(&version);
        if ctx.repo.remote_tag(&tag)?.is_some() {
            return Err(Error::Git(format!(
                "the tag {tag} exists, but its release pull request is still open and the tag \
                 isn't on a release commit: {}",
                pr.html_url
            )));
        }
        open.push(OpenRelease { version, pr });
    }
    if open.len() > 1 {
        let urls: Vec<_> = open.iter().map(|o| o.pr.html_url.as_str()).collect();
        return Err(Error::Git(format!(
            "more than one release is open. Close all but one of them: {}",
            urls.join(", ")
        )));
    }
    Ok(open.pop())
}

/// Whether a check that the release needs has failed: one that its pull request
/// requires, or one from the configuration.
async fn has_failed(ctx: &Context, sha: &str) -> Result<bool> {
    let mut checks = ctx.api.required_checks(&ctx.base).await?;
    checks.extend(ctx.configured_checks().unwrap_or_default());
    for check in checks {
        if ctx.api.check_state(sha, &check).await? == CheckState::Failed {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Label the pull request. An earlier run may have stopped before this, and
/// adding a label twice changes nothing.
async fn add_labels(ctx: &Context, opts: &StartOptions, number: u64) -> Result<()> {
    if opts.dry_run || ctx.config.labels.is_empty() {
        return Ok(());
    }
    ctx.api.add_labels(number, &ctx.config.labels).await
}

/// Commit of the last release in the base branch.
fn last_release(ctx: &Context) -> Result<Option<String>> {
    Ok(last_tag(ctx)?.map(|(_, commit)| commit))
}

/// Tag and commit of the last release in the base branch. The history decides, not
/// the version: a prerelease can sort after its release.
pub(super) fn last_tag(ctx: &Context) -> Result<Option<(String, String)>> {
    let is_release = |tag: &str| ctx.config.version_of_tag(tag).is_some();
    let mut last: Option<(String, String)> = None;
    let mut tags = ctx.repo.merged_tags(&ctx.base)?;
    while let Some(found) = tags.into_iter().find(|(tag, commit)| {
        is_release(tag) && last.as_ref().is_none_or(|(_, last)| last != commit)
    }) {
        tags = ctx.repo.merged_tags_since(&ctx.base, &found.1)?;
        // A release can be on the commit of its last prerelease.
        let is_final = |tag: &str| {
            let version = ctx.config.version_of_tag(tag);
            version.is_some_and(|version| !version.contains('-'))
        };
        let same = tags.iter().find(|(tag, c)| *c == found.1 && is_final(tag));
        last = Some(same.cloned().unwrap_or(found));
    }
    Ok(last)
}

/// The newest base commit whose checks passed.
enum Newest {
    Passed(String),
    /// Nothing was merged since the last release.
    NoCommits,
    NonePassed {
        /// A check of one of the commits is still running.
        running: bool,
        reason: String,
    },
}

async fn newest_passing_commit(ctx: &Context, last: Option<&str>) -> Result<Newest> {
    let checks = match ctx.configured_checks() {
        Some(checks) => checks,
        None => {
            let checks = ctx.api.required_checks(&ctx.base).await?;
            if checks.is_empty() {
                return Err(Error::Config(format!(
                    "{} has no required checks. List the checks a commit must pass as `checks` \
                     under [release] in communique.toml, or set `checks = []` to take the newest \
                     commit",
                    ctx.base
                )));
            }
            checks
        }
    };

    // Older commits don't contain the last release, neither its version nor
    // its changelog.
    let mut skipped = Vec::new();
    let mut running = false;
    for sha in ctx.repo.base_commits(&ctx.base, MAX_CANDIDATES)? {
        if let Some(last) = last
            && (!ctx.repo.is_ancestor(last, &sha)? || ctx.repo.count_commits(last, &sha)? == 0)
        {
            break;
        }
        match first_unpassed(ctx, &sha, &checks).await? {
            None => return Ok(Newest::Passed(sha)),
            Some((name, state)) => {
                log::info!("{}: {name} is {state}", short(&sha));
                skipped.push(format!("{}: {name} is {state}", short(&sha)));
                running = running
                    || state == CheckState::Pending
                    || is_running(ctx, &sha, &checks).await?;
            }
        }
    }
    if skipped.is_empty() {
        return Ok(Newest::NoCommits);
    }
    let total = skipped.len();
    // Older commits are not looked at.
    let since = if total == MAX_CANDIDATES {
        "that were checked, the newest ones,"
    } else if last.is_some() {
        "since the last release"
    } else {
        "so far"
    };
    skipped.truncate(10);
    if total > skipped.len() {
        skipped.push("...".into());
    }
    Ok(Newest::NonePassed {
        running,
        reason: format!(
            "none of the {total} commits on {} {since} has passed its checks:\n  {}",
            ctx.base,
            skipped.join("\n  ")
        ),
    })
}

/// Whether any check of a commit is still running, whatever the others say.
async fn is_running(ctx: &Context, sha: &str, checks: &[Check]) -> Result<bool> {
    for check in checks {
        if ctx.api.check_state(sha, check).await? == CheckState::Pending {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn first_unpassed<'a>(
    ctx: &Context,
    sha: &str,
    checks: &'a [Check],
) -> Result<Option<(&'a str, CheckState)>> {
    for check in checks {
        let state = ctx.api.check_state(sha, check).await?;
        if state != CheckState::Passed {
            return Ok(Some((&check.name, state)));
        }
    }
    Ok(None)
}

/// Set the version in a clean checkout of `source` and commit what that changed.
/// `None` when it changed nothing.
fn prepare(ctx: &Context, source: &str, how: &How) -> Result<Option<Prepared>> {
    let worktree = ctx.repo.worktree(source)?;
    let (version, notes) = match how {
        How::Command(command) => run_version_command(&worktree, source, command)?,
        How::Rule(rule) => {
            let Some((version, notes)) = version::set(ctx, &worktree, *rule)? else {
                return Ok(None);
            };
            if let Some(command) = &ctx.config.after_version {
                let mut command = shell(command);
                command.env("COMMUNIQUE_VERSION", &version);
                run_in(&worktree, source, command, "release.after_version")?;
            }
            (version, notes)
        }
    };
    let files = worktree.stage()?;
    if files.is_empty() {
        return Ok(None);
    }
    if !is_version(&version) {
        return Err(Error::Config(if version.is_empty() {
            "the version command changed files but wrote no version to \
             $COMMUNIQUE_VERSION_FILE"
                .into()
        } else {
            format!("the version command wrote an invalid version: '{version}'")
        }));
    }
    let commit = worktree.commit(&ctx.config.title_for(&version)?, source)?;
    Ok(Some(Prepared {
        notes,
        version,
        commit,
        files,
    }))
}

/// The version and the notes that the command wrote. Both can be empty.
fn run_version_command(
    worktree: &Worktree<'_>,
    source: &str,
    command: &str,
) -> Result<(String, String)> {
    let answers = tempfile::Builder::new()
        .prefix("communique-answers-")
        .tempdir()?;
    let version_file = answers.path().join("version");
    let notes_file = answers.path().join("notes.md");

    let mut command = shell(command);
    command
        .env("COMMUNIQUE_VERSION_FILE", &version_file)
        .env("COMMUNIQUE_NOTES_FILE", &notes_file);
    run_in(worktree, source, command, "the version command")?;
    let version = read_optional(&version_file)?.trim().to_string();
    Ok((version, read_optional(&notes_file)?))
}

/// Run a command of the repository in the checkout. `name` is for errors.
fn run_in(worktree: &Worktree<'_>, source: &str, mut command: Command, name: &str) -> Result<()> {
    let status = command
        .current_dir(worktree.path())
        .env("COMMUNIQUE_RELEASE_SOURCE", source)
        .stdin(Stdio::null())
        // Keep stdout for --json.
        .stdout(std::io::stderr())
        .status()?;
    if !status.success() {
        return Err(Error::Git(format!("{name} failed: {status}")));
    }
    if worktree.head()? != source {
        return Err(Error::Git(format!(
            "{name} made a commit. It should only change files; communique makes the release \
             commit"
        )));
    }
    Ok(())
}

fn read_optional(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => Ok(contents),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err.into()),
    }
}

fn shell(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut shell = Command::new("cmd");
        shell.arg("/C").raw_arg(command);
        shell
    }
    #[cfg(not(windows))]
    {
        let mut shell = Command::new("sh");
        shell.args(["-c", command]);
        shell
    }
}

fn pull_request_body(ctx: &Context, version: &str, source: &str, notes: &str) -> String {
    let mut notes = notes.trim().to_string();
    if notes.chars().count() > MAX_NOTES {
        notes = notes.chars().take(MAX_NOTES).collect();
        notes.push_str("\n\n(shortened)");
    }
    if !notes.is_empty() {
        notes.push_str("\n\n---\n\n");
    }
    format!(
        "{notes}This release was made from {source}. Later merges to `{}` don't change it.\n\n\
         It is published from this branch first. Then `communique release finish {version}` merges \
         it back with a merge commit. Don't squash or rebase it: `{}` has to stay part of the \
         history.\n",
        ctx.base,
        ctx.config.tag_for(version),
    )
}
