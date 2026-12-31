//! `communique release publish`

use std::path::PathBuf;

use super::api::{NO_NOTES, ReleaseInfo, ReleaseText};
use super::crates::{Cargo, join};
use super::draft::{self, Packslip, State, is_packslip};
use super::files::FileList;
use super::{Access, Outcome, PUBLISHING, Status, Target, short};
use crate::error::{Error, Result};
use crate::github::GitHubClient;

#[derive(Debug, Default)]
pub struct PublishOptions {
    /// Version, tag or release branch.
    pub release: String,
    /// The tested commit.
    pub commit: String,
    /// List of the crates that were compiled, or `None` to publish no crate.
    pub crates: Option<PathBuf>,
    /// List of the files that the draft must have, or `None` for no files.
    pub files: Option<PathBuf>,
    pub signer: Option<String>,
    pub title: Option<String>,
    pub notes_file: Option<PathBuf>,
    pub dry_run: bool,
}

pub async fn publish(access: &Access, opts: &PublishOptions) -> Result<Outcome> {
    let cargo = Cargo::new(access.root.clone());
    let packslip = Packslip::new(access.api.full_name(), opts.signer.clone())?;
    publish_with(access, opts, &cargo, &packslip).await
}

/// Everything is checked before the first crate goes out, because neither a
/// crate nor an immutable release can be taken back.
pub(super) async fn publish_with(
    access: &Access,
    opts: &PublishOptions,
    cargo: &Cargo,
    packslip: &Packslip,
) -> Result<Outcome> {
    let api = &access.api;
    let target = Target::new(&access.config, &opts.release, &opts.commit)?;
    let list = |path: &Option<PathBuf>| path.as_deref().map(FileList::read).transpose();
    let crate_files = list(&opts.crates)?;
    let files = list(&opts.files)?.unwrap_or_default();
    let text = ReleaseText::read(opts.title.as_deref(), opts.notes_file.as_deref())?;

    let mut moving = moving_tags(access, &target)?;

    let state = draft::state(api, &target).await?;
    match &state {
        // A later push to the branch, for example to resolve a conflict,
        // doesn't change what is public.
        State::Public(release) => {
            // Somebody can also say so on GitHub, whatever the version is.
            if release.prerelease {
                moving.clear();
            }
            draft::check_files(release, &files)?;
            check_packslips(api, &state, &files, &target, opts, packslip).await?;
        }
        State::Draft(release) => {
            draft::check_branch(api, &target).await?;
            check_draft(release, &files, &target)?;
            check_packslips(api, &state, &files, &target, opts, packslip).await?;
            if text.notes.is_none() && release.body.as_deref() == Some(NO_NOTES) {
                return Err(Error::Config(format!(
                    "the draft of {} has no release notes yet. Pass them with --notes-file",
                    target.tag
                )));
            }
        }
        State::Nothing if files.len() > 0 => {
            return Err(Error::GitHub(format!(
                "there is no draft for {} with its files. Drafts are only visible to a token \
                 that may write contents",
                target.tag
            )));
        }
        // Without files, there was nothing to prepare.
        State::Nothing => {
            draft::check_branch(api, &target).await?;
            check_packslips(api, &state, &files, &target, opts, packslip).await?;
            if text.notes.is_none() {
                return Err(Error::Config(format!(
                    "there is no draft for {} yet, so the release notes are needed. Pass them \
                     with --notes-file",
                    target.tag
                )));
            }
        }
    }

    let missing = match &crate_files {
        Some(list) => {
            check_checkout(access, &target)?;
            let missing = cargo.missing(&cargo.find(list)?).await?;
            cargo.check_packed(&missing)?;
            missing
        }
        None => Vec::new(),
    };
    let public = matches!(state, State::Public(_));
    // Also without crates: then a tag here would name another commit than the
    // one of the public crates.
    let marked = api.publishing(&target.version).await?;
    if let Some(other) = marked.as_ref().filter(|c| !public && **c != target.commit) {
        return Err(Error::GitHub(format!(
            "crates of {} may be public already, made from {}, not from {}. Repeat the run for \
             that commit, or delete {PUBLISHING}{} if none of them is on crates.io",
            target.version,
            short(other),
            short(&target.commit),
            target.version
        )));
    }
    let mut outcome = target.outcome(Status::Published, "");
    outcome.missing_crates = Some(missing.iter().map(|c| c.name.clone()).collect());
    if let State::Draft(release) | State::Public(release) = &state {
        outcome.release_url = Some(release.html_url.clone());
    }

    if public && missing.is_empty() {
        if marked.is_some() && !opts.dry_run {
            unmark(api, &target).await;
        }
        outcome.status = Status::AlreadyPublished;
        outcome.message = format!("{} is already published", target.tag);
        // An earlier run may have stopped right before this.
        if !opts.dry_run {
            outcome.message += &move_tags(access, &target, &moving).await?;
        }
        return Ok(outcome);
    }
    if opts.dry_run {
        outcome.status = Status::DryRun;
        outcome.message = format!(
            "Dry run, nothing was published.\nCrates to publish: {}\nRelease: {} on {}{}",
            if missing.is_empty() {
                "none".into()
            } else {
                join(&missing)
            },
            target.tag,
            short(&target.commit),
            if public { ", already public" } else { "" }
        );
        return Ok(outcome);
    }

    let draft = match state {
        State::Public(_) => None,
        State::Draft(release) => Some(release),
        // Before the crates, so that a token without the right to do this
        // fails while nothing is public.
        State::Nothing => Some(api.create_draft(&target.tag, &target.commit, &text).await?),
    };
    // Without a tag, only this keeps `release start` from making the version
    // again from another commit.
    if draft.is_some() && !missing.is_empty() {
        if marked.is_none() {
            api.mark_publishing(&target.version, &target.commit).await?;
        }
        // It may have replaced the branch right before.
        if let Err(err) = draft::check_branch(api, &target).await {
            if marked.is_none() {
                unmark(api, &target).await;
            }
            return Err(err);
        }
    }
    // From here on, something may be public, so every error says what.
    let mut crates_are_out = false;
    let result = async {
        cargo.publish(&missing).await?;
        crates_are_out = crate_files.is_some();
        match &draft {
            Some(draft) => publish_draft(api, draft.id, &files, &target, &text)
                .await
                .map(Some),
            None => Ok(None),
        }
    }
    .await;
    match result {
        Ok(Some(release)) => outcome.release_url = Some(release.html_url),
        Ok(None) => {}
        Err(err) => {
            let release = match &draft {
                None => "The GitHub release is public.",
                Some(draft) => match api.release(draft.id).await {
                    Ok(release) if release.draft => "The GitHub release is still a draft.",
                    Ok(_) => "The GitHub release is public.",
                    Err(_) => "It is unknown whether the GitHub release is public.",
                },
            };
            return Err(Error::Publish(format!(
                "{err}\n{}{release} Once the cause is fixed, repeat the command to go on from here",
                if crates_are_out {
                    "The crates are public. "
                } else {
                    ""
                }
            )));
        }
    }
    if marked.is_some() || !public && !missing.is_empty() {
        unmark(api, &target).await;
    }
    outcome.message = format!(
        "Published {}{}: {}",
        target.tag,
        if missing.is_empty() {
            String::new()
        } else {
            format!(" with {}", join(&missing))
        },
        outcome.release_url.as_deref().unwrap_or_default()
    );
    outcome.message += &move_tags(access, &target, &moving).await?;
    Ok(outcome)
}

/// The `moving_tags` of this release, each with its template.
fn moving_tags<'a>(access: &'a Access, target: &Target) -> Result<Vec<(&'a str, String)>> {
    let templates = &access.config.moving_tags;
    if templates.is_empty() || target.is_prerelease() {
        return Ok(Vec::new());
    }
    if semver::Version::parse(&target.version).is_err() {
        return Err(Error::Config(format!(
            "release.moving_tags needs a version such as 1.2.3, not {}",
            target.version
        )));
    }
    templates
        .iter()
        .map(|t| Ok((t.as_str(), access.config.moving_tag(t, &target.version)?)))
        .collect()
}

/// Put the moving tags at the newest public release, which can be another one. Returns
/// what to add to the message.
async fn move_tags(access: &Access, target: &Target, moving: &[(&str, String)]) -> Result<String> {
    if moving.is_empty() {
        return Ok(String::new());
    }
    let api = &access.api;
    let failed = |err: Error| {
        Error::Publish(format!(
            "{err}\n{} is public, but the tags in release.moving_tags may not follow it yet. Once \
             the cause is fixed, repeat the command",
            target.tag
        ))
    };
    let mut message = String::new();
    for (template, name) in moving {
        let mut placed = None;
        // Another release can come out while this one moves the tag. Then look again.
        let newest = loop {
            let newest = newest_with(access, target, template, name)
                .await
                .map_err(failed)?;
            if placed.as_ref() == Some(&newest) {
                break newest;
            }
            let commit = if newest == target.tag {
                target.commit.clone()
            } else {
                api.tag_commit(&newest).await.map_err(failed)?
            };
            if api.tag_head(name).await.map_err(failed)?.as_deref() == Some(&commit) {
                break newest;
            }
            api.move_tag(name, &commit).await.map_err(failed)?;
            placed = Some(newest);
        };
        message += &if newest == target.tag {
            format!("\nThe tag {name} is at {newest}")
        } else {
            format!("\nThe tag {name} is at a newer release, {newest}")
        };
    }
    Ok(message)
}

/// The highest public release that a moving tag stands for, at least this one.
async fn newest_with(
    access: &Access,
    target: &Target,
    template: &str,
    name: &str,
) -> Result<String> {
    let parse = |version: &str| {
        let version = semver::Version::parse(version).ok();
        version.filter(|v| v.pre.is_empty())
    };
    let mut newest = (parse(&target.version), target.tag.clone());
    for tag in access.api.public_tags().await? {
        let Some(version) = access.config.version_of_tag(&tag) else {
            continue;
        };
        let theirs = access.config.moving_tag(template, version);
        if theirs.is_ok_and(|theirs| theirs == name) && parse(version) > newest.0 {
            newest = (parse(version), tag);
        }
    }
    Ok(newest.1)
}

/// Once the tag exists, a ref that stays behind doesn't matter to anything.
async fn unmark(api: &GitHubClient, target: &Target) {
    if let Err(err) = api.unmark_publishing(&target.version).await {
        log::warn!("{PUBLISHING}{} is left behind: {err}", target.version);
    }
}

/// The crates took a while, so the draft is checked once more. The packslip
/// needs no second look, because the checksums cover it.
async fn publish_draft(
    api: &GitHubClient,
    id: u64,
    files: &FileList,
    target: &Target,
    text: &ReleaseText,
) -> Result<ReleaseInfo> {
    let mut release = api.release(id).await?;
    check_draft(&release, files, target)?;
    // Otherwise somebody has published it by hand meanwhile.
    if release.draft {
        // GitHub would keep the tag and publish whatever it points to.
        if let Some(head) = api.tag_head(&target.tag).await? {
            return Err(Error::GitHub(format!(
                "something else made the tag {} at {} while this command ran. Delete the tag \
                 if it is a mistake",
                target.tag,
                short(&head)
            )));
        }
        release = api
            .publish_draft_release(&release, &target.commit, target.is_prerelease(), text)
            .await?;
    }
    let tagged = api.tag_head(&target.tag).await?;
    if tagged.as_deref() != Some(&target.commit) {
        return Err(Error::GitHub(format!(
            "the tag {} points to {}, not to {}",
            target.tag,
            tagged.as_deref().unwrap_or("nothing"),
            target.commit
        )));
    }
    Ok(release)
}

fn check_draft(release: &ReleaseInfo, files: &FileList, target: &Target) -> Result<()> {
    if release.tag_name != target.tag {
        return Err(Error::GitHub(format!(
            "the draft of {} is now called {}",
            target.tag, release.tag_name
        )));
    }
    if release.target_commitish != target.commit {
        return Err(Error::GitHub(format!(
            "the draft of {} is for {}, not for {}",
            target.tag, release.target_commitish, target.commit
        )));
    }
    draft::check_files(release, files)
}

/// cargo packs what is checked out, not what the commit option says.
fn check_checkout(access: &Access, target: &Target) -> Result<()> {
    let repo = super::repo::ReleaseRepo::new(access.root.clone(), None);
    let head = repo.head()?;
    if head != target.commit {
        return Err(Error::Git(format!(
            "{} is checked out, but the crates have to be packed from {}",
            short(&head),
            short(&target.commit)
        )));
    }
    Ok(())
}

async fn check_packslips(
    api: &GitHubClient,
    state: &State,
    files: &FileList,
    target: &Target,
    opts: &PublishOptions,
    packslip: &Packslip,
) -> Result<()> {
    let mut found = false;
    let mut signed = Vec::new();
    if let State::Draft(release) | State::Public(release) = state {
        for asset in release.assets.iter().filter(|a| is_packslip(&a.name)) {
            found = true;
            let bundle = api.download_asset(asset).await?;
            // The check must not see another file than the one in the list.
            if files.get(&asset.name) != Some(super::files::sha256(&bundle).as_str()) {
                return Err(Error::GitHub(format!(
                    "{} was downloaded with a wrong checksum",
                    asset.name
                )));
            }
            signed.extend(packslip.check(&asset.name, &bundle, files, target)?);
        }
    }
    if !found && opts.signer.is_some() {
        return Err(Error::Config(
            "a signer is given, but the release has no packslip".into(),
        ));
    }
    draft::print_unsigned(files, &signed);
    Ok(())
}
