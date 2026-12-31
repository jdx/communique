//! `communique release finish`

use std::time::Duration;

use super::api::{Check, CheckState, Merge};
use super::{Context, Outcome, PublishedRelease, Status, branch_for, is_version, short};
use crate::error::{Error, Result};

const MERGE_ATTEMPTS: usize = 5;
const POLL: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 30_000 });

#[derive(Debug, Default)]
pub struct FinishOptions {
    /// Version or tag. Found by itself when only one release is waiting.
    pub version: Option<String>,
    /// Merge only this commit, not one that was pushed later.
    pub tested_commit: Option<String>,
    /// How long to wait for the checks that the pull request needs.
    pub wait: Option<Duration>,
    pub dry_run: bool,
}

pub async fn finish(ctx: &Context, opts: &FinishOptions) -> Result<Outcome> {
    let tested = opts.tested_commit.as_deref();
    // An empty or a short value must not turn the check off.
    if let Some(sha) = tested
        && !(matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(Error::Config(format!(
            "the tested commit has to be a full commit hash, got '{sha}'"
        )));
    }
    ctx.repo.fetch(&ctx.base)?;
    let release = match &opts.version {
        Some(name) => {
            let release = named_release(ctx, name)?;
            if ctx
                .repo
                .is_ancestor(&release.commit, &ctx.repo.base_ref(&ctx.base))?
            {
                return Ok(Outcome {
                    status: Status::AlreadyMerged,
                    message: format!("{} is already part of {}", release.tag, ctx.base),
                    ..describe(&release)
                });
            }
            release
        }
        None => {
            let mut waiting = ctx.unmerged_releases()?;
            if waiting.len() > 1 {
                let tags: Vec<_> = waiting.iter().map(|r| r.tag.as_str()).collect();
                return Err(Error::Git(format!(
                    "more than one release isn't merged back yet. Name one of them: {}",
                    tags.join(", ")
                )));
            }
            match waiting.pop() {
                Some(release) => release,
                None => {
                    return Ok(Outcome::new(
                        Status::Nothing,
                        format!(
                            "No published release is waiting to be merged into {}",
                            ctx.base
                        ),
                    ));
                }
            }
        }
    };

    let branch = branch_for(&release.version);
    let pr = ctx
        .api
        .pull_requests_for(&branch, &ctx.base)
        .await?
        .into_iter()
        .find(|pr| pr.state == "open")
        .ok_or_else(|| {
            Error::GitHub(format!(
                "{} isn't part of {} yet, and there is no open pull request from {branch}. \
                 Reopen it, or open a new one from that branch",
                release.tag, ctx.base
            ))
        })?;
    let head = ctx.repo.remote_branch(&branch)?.ok_or_else(|| {
        Error::Git(format!(
            "the branch {branch} is gone. Push {} to it again",
            release.tag
        ))
    })?;
    if let Some(sha) = tested
        && !sha.eq_ignore_ascii_case(&head)
    {
        return Err(untested_error(&release, &branch, sha, &head));
    }
    if head != pr.head.sha {
        return Err(Error::Git(format!(
            "{branch} changed while this command ran. Run it again"
        )));
    }
    if !ctx.repo.is_ancestor(&release.commit, &head)? {
        return Err(Error::Git(format!(
            "{} points to {}, which isn't on {branch}. The branch was replaced after publishing, \
             or the tag is wrong. Nothing was merged",
            release.tag,
            short(&release.commit)
        )));
    }

    let conflicts = ctx.repo.conflicts(&ctx.repo.base_ref(&ctx.base), &head)?;
    if !conflicts.is_empty() {
        return Err(conflict_error(ctx, &release, &branch, &conflicts));
    }

    let mut outcome = Outcome {
        pull_request: Some(pr.html_url.clone()),
        ..describe(&release)
    };
    if opts.dry_run {
        outcome.status = Status::DryRun;
        outcome.message = format!(
            "Dry run, nothing was merged.\nWould merge {branch} into {}: {}",
            ctx.base, pr.html_url
        );
        return Ok(outcome);
    }

    if let Some(limit) = opts.wait {
        wait_for_checks(ctx, &release, &head, &pr.html_url, limit).await?;
    }

    let title = format!("{} (#{})", merge_title(&release.tag, &ctx.base), pr.number);
    let merge_commit = merge(ctx, pr.number, &head, &title, &release, &branch, tested).await?;
    // The tag is only part of the history with a real merge commit.
    if !ctx.api.commit_parents(&merge_commit).await?.contains(&head) {
        return Err(Error::GitHub(format!(
            "{} was merged as {}, but not with a merge commit, so {} isn't part of {}",
            pr.html_url,
            short(&merge_commit),
            release.tag,
            ctx.base
        )));
    }
    outcome.message = format!(
        "Merged {} back into {} as {}",
        release.tag,
        ctx.base,
        short(&merge_commit)
    );
    outcome.merge_commit = Some(merge_commit);
    Ok(outcome)
}

fn describe(release: &PublishedRelease) -> Outcome {
    Outcome {
        version: Some(release.version.clone()),
        tag: Some(release.tag.clone()),
        branch: Some(branch_for(&release.version)),
        source: Some(release.source.clone()),
        commit: Some(release.commit.clone()),
        ..Outcome::new(Status::Merged, "")
    }
}

/// Look up a release by version or tag, and check that it comes from
/// `release start`.
fn named_release(ctx: &Context, name: &str) -> Result<PublishedRelease> {
    let version = ctx
        .config
        .version_of_tag(name)
        .or(Some(name).filter(|v| is_version(v)))
        .ok_or_else(|| Error::Config(format!("'{name}' is neither a version nor a release tag")))?
        .to_string();
    let tag = ctx.config.tag_for(&version);
    let commit = ctx.repo.remote_tag(&tag)?.ok_or_else(|| {
        Error::Git(format!(
            "the tag {tag} doesn't exist, so {version} isn't published yet. \
             A release is merged back after publishing"
        ))
    })?;
    let source = ctx
        .repo
        .published_source(&commit, &ctx.base)?
        .ok_or_else(|| {
            Error::Git(format!(
                "{tag} points to {}, which isn't a commit made by `communique release start` \
             or a later one on top of it",
                short(&commit)
            ))
        })?;
    Ok(PublishedRelease {
        version,
        tag,
        commit,
        source,
    })
}

/// Title of the commit that merges a release back, without the pull request number.
pub(super) fn merge_title(tag: &str, base: &str) -> String {
    format!("chore: merge {tag} back into {base}")
}

/// Wait until the checks that the base branch requires have finished on `head`.
///
/// If a newer commit is pushed meanwhile, GitHub refuses to merge this one.
async fn wait_for_checks(
    ctx: &Context,
    release: &PublishedRelease,
    head: &str,
    url: &str,
    limit: Duration,
) -> Result<()> {
    let mut waiting = String::new();
    // Also ends a request that GitHub answers too late.
    let failed = tokio::time::timeout(limit, failed_checks(ctx, head, &mut waiting)).await;
    let (tag, version) = (&release.tag, &release.version);
    match failed {
        Ok(failed) => {
            let failed = failed?;
            if failed.is_empty() {
                return Ok(());
            }
            Err(Error::GitHub(format!(
                "{tag} is published, but these checks failed on its pull request: {}\n\
                 Nothing was merged. Repeat them, and then run `communique release finish \
                 {version}` again: {url}",
                failed.join(", "),
            )))
        }
        Err(_) => {
            if waiting.is_empty() {
                waiting.push_str("an answer from GitHub");
            }
            Err(Error::GitHub(format!(
                "{tag} is published, but its pull request still waits for: {waiting}\n\
                 Nothing was merged. Run `communique release finish {version}` again once they \
                 have passed: {url}",
            )))
        }
    }
}

/// Wait until no check is unfinished or one has failed. Returns the failed ones,
/// and keeps `shown` at what it is waiting for.
async fn failed_checks(ctx: &Context, head: &str, shown: &mut String) -> Result<Vec<String>> {
    let mut checks = ctx.api.required_checks(&ctx.base).await?;
    if checks.is_empty() {
        checks = ctx.configured_checks().unwrap_or_default();
    }
    if checks.is_empty() {
        eprintln!(
            "{} requires no checks, so there is nothing to wait for",
            ctx.base
        );
    }
    loop {
        let (failed, waiting) = unfinished(ctx, head, &checks).await?;
        if !failed.is_empty() || waiting.is_empty() {
            return Ok(failed);
        }
        let waiting = waiting.join(", ");
        if waiting != *shown {
            eprintln!("Waiting for {waiting}");
            *shown = waiting;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The checks that failed, and those that have no result yet.
async fn unfinished(
    ctx: &Context,
    sha: &str,
    checks: &[Check],
) -> Result<(Vec<String>, Vec<String>)> {
    let (mut failed, mut waiting) = (Vec::new(), Vec::new());
    for check in checks {
        match ctx.api.newest_check_state(sha, check).await? {
            CheckState::Failed => failed.push(check.name.clone()),
            state @ (CheckState::Pending | CheckState::Missing) => {
                waiting.push(format!("{} ({state})", check.name));
            }
            // GitHub lets a skipped check through.
            CheckState::Passed | CheckState::Skipped => {}
        }
    }
    Ok((failed, waiting))
}

async fn merge(
    ctx: &Context,
    number: u64,
    head: &str,
    title: &str,
    release: &PublishedRelease,
    branch: &str,
    tested: Option<&str>,
) -> Result<String> {
    let mut attempt = 1;
    loop {
        match ctx.api.merge_pull_request(number, head, title).await? {
            Merge::Merged(sha) => return Ok(sha),
            // Something else was merged at the same moment, or GitHub is still
            // working out what git already said: that there is no conflict.
            Merge::Refused(reason)
                if (reason.contains("Base branch was modified")
                    || reason.contains("not mergeable"))
                    && attempt < MERGE_ATTEMPTS =>
            {
                log::info!("{reason} (attempt {attempt})");
                attempt += 1;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Merge::Refused(reason) => {
                // The base branch may have gained a conflict since the first look.
                ctx.repo.fetch(&ctx.base)?;
                let now = ctx.repo.remote_branch(branch)?;
                if now.as_deref() != Some(head) {
                    return Err(match (tested, now) {
                        (Some(sha), Some(now)) => untested_error(release, branch, sha, &now),
                        _ => Error::Git(format!(
                            "{branch} changed while this command ran. Run it again"
                        )),
                    });
                }
                let conflicts = ctx.repo.conflicts(&ctx.repo.base_ref(&ctx.base), head)?;
                if !conflicts.is_empty() {
                    return Err(conflict_error(ctx, release, branch, &conflicts));
                }
                return Err(Error::GitHub(format!(
                    "GitHub refused to merge {} back: {reason}\n\
                     Nothing was merged. The required checks have to pass on the release pull \
                     request, and the repository and its rules have to allow merge commits",
                    release.tag
                )));
            }
        }
    }
}

fn untested_error(release: &PublishedRelease, branch: &str, tested: &str, head: &str) -> Error {
    Error::Git(format!(
        "{branch} is at {}, but the tested commit is {}. Nothing was merged. \
         {} stays published. When the checks of the newest commit have passed, \
         run `communique release finish {}` for that one",
        short(head),
        short(tested),
        release.tag,
        release.version,
    ))
}

fn conflict_error(
    ctx: &Context,
    release: &PublishedRelease,
    branch: &str,
    files: &[String],
) -> Error {
    let base = &ctx.base;
    Error::Git(format!(
        "{tag} is published, but it conflicts with {base} in:\n  {files}\n\
         Nothing was merged. Resolve it on the release branch with a merge, not a rebase, so that \
         {tag} stays in its history:\n  \
         git fetch origin\n  \
         git switch {branch}\n  \
         git merge origin/{base}\n\
         Push the result, and run `communique release finish {version}` again when the checks \
         have passed",
        tag = release.tag,
        files = files.join("\n  "),
        version = release.version,
    ))
}
