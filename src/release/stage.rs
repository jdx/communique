//! `communique release stage`

use std::path::{Path, PathBuf};

use super::api::ReleaseText;
use super::draft::{self, Packslip, is_packslip};
use super::files::{FileList, sha256};
use super::{Access, Outcome, Status, Target};
use crate::error::{Error, Result};

#[derive(Debug, Default)]
pub struct StageOptions {
    /// Version, tag or release branch.
    pub release: String,
    /// The tested commit.
    pub commit: String,
    /// Folder with the files of the release.
    pub dir: PathBuf,
    /// List of these files.
    pub files: PathBuf,
    /// The signed packslip, or `None` for a release without one.
    pub packslip: Option<PathBuf>,
    pub signer: Option<String>,
    pub title: Option<String>,
    pub notes_file: Option<PathBuf>,
    pub dry_run: bool,
}

pub async fn stage(access: &Access, opts: &StageOptions) -> Result<Outcome> {
    let packslip = Packslip::new(access.api.full_name(), opts.signer.clone())?;
    stage_with(access, opts, &packslip).await
}

pub(super) async fn stage_with(
    access: &Access,
    opts: &StageOptions,
    packslip: &Packslip,
) -> Result<Outcome> {
    let api = &access.api;
    let target = Target::new(&access.config, &opts.release, &opts.commit)?;
    let text = ReleaseText::read(opts.title.as_deref(), opts.notes_file.as_deref())?;
    let mut files = FileList::read(&opts.files)?;
    check_folder(&opts.dir, &files)?;
    if let Some((name, _)) = files.iter().find(|(name, _)| is_packslip(name)) {
        return Err(Error::Config(format!(
            "{name} is in the list of files. Pass the packslip with --packslip instead"
        )));
    }
    // Where each file is. Read again for the upload, and compared again then.
    let mut paths: Vec<(String, PathBuf)> = files
        .iter()
        .map(|(name, _)| (name.to_string(), opts.dir.join(name)))
        .collect();
    if let Some(path) = &opts.packslip {
        let bundle = std::fs::read(path)?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| is_packslip(n))
            .ok_or_else(|| {
                Error::Config(format!(
                    "{} has to be called packslip.sigstore.json, so that installers find it",
                    path.display()
                ))
            })?;
        files.add(name, sha256(&bundle))?;
        let signed = packslip.check(name, &bundle, &files, &target)?;
        draft::print_unsigned(&files, &signed);
        paths.push((name.to_string(), path.clone()));
    } else if opts.signer.is_some() && !opts.dry_run {
        return Err(Error::Config(
            "a signer is given, but there is no packslip".into(),
        ));
    }

    let existing = api.releases_for(&target.tag).await?;
    if existing.iter().any(|r| !r.draft) {
        return Err(Error::GitHub(format!(
            "{} is already public, so there is nothing to prepare",
            target.tag
        )));
    }
    if api.tag_head(&target.tag).await?.is_some() {
        return Err(Error::GitHub(format!(
            "the tag {} exists, but there is no public release for it. Publishing the draft \
             makes the tag, so something else made this one. Delete it if it is a mistake",
            target.tag
        )));
    }
    draft::check_branch(api, &target).await?;

    let mut outcome = target.outcome(Status::Staged, "");
    outcome.files = Some(files.to_string());
    if opts.dry_run {
        outcome.status = Status::DryRun;
        outcome.message = format!(
            "Dry run, nothing was changed on GitHub.\nFiles of {}:\n{files}\nOld drafts to \
             delete: {}",
            target.tag,
            existing.len()
        );
        return Ok(outcome);
    }

    // A run that failed halfway may have left one. Its files can come from
    // another build, so nothing of it is kept.
    for old in &existing {
        eprintln!("Deleting the old draft {}", old.html_url);
        api.delete_draft(old.id).await?;
    }
    let release = api.create_draft(&target.tag, &target.commit, &text).await?;
    for (name, path) in &paths {
        let content = std::fs::read(path)?;
        if files.get(name) != Some(sha256(&content).as_str()) {
            return Err(Error::Config(format!(
                "{} changed while this command ran",
                path.display()
            )));
        }
        api.upload_asset(&release, name, content).await?;
    }

    // This run makes only one, so another one isn't ours to delete.
    let all = api.releases_for(&target.tag).await?;
    if let Some(other) = all.iter().find(|r| r.id != release.id) {
        return Err(Error::GitHub(format!(
            "something else made another release for {} meanwhile: {}",
            target.tag, other.html_url
        )));
    }
    let release = api.release(release.id).await?;
    draft::check_files(&release, &files)?;
    // Somebody can change the draft by hand while the files are uploaded.
    if !release.draft || release.tag_name != target.tag || release.target_commitish != target.commit
    {
        return Err(Error::GitHub(format!(
            "{} isn't a draft for {} on {} anymore",
            release.html_url, target.tag, target.commit
        )));
    }
    outcome.message = format!(
        "The draft of {} is complete, with {} files. Nothing is public yet: {}",
        target.tag,
        files.len(),
        release.html_url
    );
    outcome.release_url = Some(release.html_url);
    Ok(outcome)
}

/// The folder has to hold exactly the listed files.
fn check_folder(dir: &Path, files: &FileList) -> Result<()> {
    let cannot_read =
        |err: std::io::Error| Error::Config(format!("could not read {}: {err}", dir.display()));
    let mut problems = Vec::new();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(cannot_read)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // A link could point anywhere.
        if !entry.file_type()?.is_file() {
            problems.push(format!("{name} isn't a file"));
        } else if let Some(sum) = files.get(&name) {
            let content = std::fs::read(entry.path())?;
            let actual = sha256(&content);
            if content.is_empty() {
                problems.push(format!("{name} is empty"));
            } else if actual != sum {
                problems.push(format!("{name} has the checksum {actual}, expected {sum}"));
            }
        } else {
            problems.push(format!("{name} isn't in the list"));
        }
        found.push(name);
    }
    for (name, _) in files.iter() {
        if !found.iter().any(|f| f == name) {
            problems.push(format!("{name} is missing"));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    problems.sort();
    Err(Error::Config(format!(
        "the files in {} aren't the expected ones:\n  {}",
        dir.display(),
        problems.join("\n  ")
    )))
}
