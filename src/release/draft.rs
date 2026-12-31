//! Checks of a GitHub release before it becomes public.

use std::path::PathBuf;

use base64::Engine;
use serde_json::Value;

use super::api::ReleaseInfo;
use super::crates::without_secrets;
use super::files::FileList;
use super::{Target, short};
use crate::error::{Error, Result};
use crate::github::GitHubClient;

const ISSUER: &str = "https://token.actions.githubusercontent.com";

/// What GitHub has for the tag of a release.
#[derive(Debug, Clone)]
pub enum State {
    Nothing,
    Draft(ReleaseInfo),
    Public(ReleaseInfo),
}

pub async fn state(api: &GitHubClient, target: &Target) -> Result<State> {
    let tag = &target.tag;
    let head = api.tag_head(tag).await?;
    let mut releases = api.releases_for(tag).await?;
    if let Some(head) = head {
        if head != target.commit {
            return Err(Error::Git(format!(
                "the tag {tag} exists already and points to {}, not to {}",
                short(&head),
                short(&target.commit)
            )));
        }
        return match releases.into_iter().find(|r| !r.draft) {
            Some(release) => Ok(State::Public(release)),
            None => Err(Error::GitHub(format!(
                "the tag {tag} exists, but there is no public release for it. Publishing the \
                 draft makes the tag, so something else made this one. Delete it if it is a \
                 mistake"
            ))),
        };
    }
    if releases.iter().any(|r| !r.draft) {
        return Err(Error::GitHub(format!(
            "there is a public release for {tag}, but the tag is gone"
        )));
    }
    match releases.len() {
        0 => Ok(State::Nothing),
        1 => Ok(State::Draft(releases.remove(0))),
        n => Err(Error::GitHub(format!(
            "there are {n} drafts for {tag}. Delete the wrong ones"
        ))),
    }
}

/// The branch may have moved since the commit was tested.
pub async fn check_branch(api: &GitHubClient, target: &Target) -> Result<()> {
    match api.branch_head(&target.branch).await? {
        Some(head) if head == target.commit => Ok(()),
        Some(head) => Err(Error::Git(format!(
            "{} is now at {}, not at the tested commit {}. This run published nothing",
            target.branch,
            short(&head),
            short(&target.commit)
        ))),
        None => Err(Error::Git(format!(
            "the branch {} doesn't exist. This run published nothing",
            target.branch
        ))),
    }
}

/// The release has to hold exactly these files, by GitHub's own checksums.
pub fn check_files(release: &ReleaseInfo, files: &FileList) -> Result<()> {
    let mut problems = Vec::new();
    for (name, sum) in files.iter() {
        match release.assets.iter().find(|a| a.name == name) {
            None => problems.push(format!("{name} is missing")),
            Some(asset) if asset.state != "uploaded" => {
                problems.push(format!("{name} was not uploaded completely"));
            }
            Some(asset) => match asset.digest.as_deref() {
                Some(digest) if digest == format!("sha256:{sum}") => {}
                Some(digest) => problems.push(format!(
                    "{name} has the checksum {digest}, expected sha256:{sum}"
                )),
                None => problems.push(format!("GitHub has no checksum for {name}")),
            },
        }
    }
    for asset in &release.assets {
        if files.get(&asset.name).is_none() {
            problems.push(format!("{} isn't expected", asset.name));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(Error::GitHub(format!(
        "the files of the release {} aren't the expected ones:\n  {}",
        release.tag_name,
        problems.join("\n  ")
    )))
}

pub fn is_packslip(name: &str) -> bool {
    name.starts_with("packslip.") && name.ends_with(".sigstore.json")
}

/// Checks the signed list of files with the `packslip` command.
pub struct Packslip {
    program: PathBuf,
    /// `owner/repo` on GitHub.
    repo: String,
    /// Workflow and branch, such as `.github/workflows/release.yml@refs/heads/main`.
    signer: Option<String>,
}

impl Packslip {
    pub fn new(repo: String, signer: Option<String>) -> Result<Self> {
        if let Some(signer) = &signer
            && !(signer.starts_with(".github/workflows/")
                && signer
                    .split_once('@')
                    .is_some_and(|(_, r)| r.starts_with("refs/")))
        {
            return Err(Error::Config(format!(
                "the signer has to look like .github/workflows/release.yml@refs/heads/main, \
                 got '{signer}'"
            )));
        }
        Ok(Self {
            program: "packslip".into(),
            repo,
            signer,
        })
    }

    #[cfg(test)]
    pub fn with_program(mut self, program: PathBuf) -> Self {
        self.program = program;
        self
    }

    /// Check the signature, the signer, and that it describes files of this list
    /// from this commit. Returns the names of the files that it signs.
    pub fn check(
        &self,
        name: &str,
        bundle: &[u8],
        files: &FileList,
        target: &Target,
    ) -> Result<Vec<String>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(name);
        std::fs::write(&path, bundle)?;
        let mut command = without_secrets(&self.program);
        command.arg("verify").arg(&path).args(["--issuer", ISSUER]);
        let repo = format!("https://github.com/{}", self.repo);
        match &self.signer {
            Some(signer) => command.arg("--identity").arg(format!("{repo}/{signer}")),
            None => command.arg("--source-repository").arg(repo),
        };
        let output = command.output().map_err(|err| {
            Error::Config(format!(
                "could not run packslip, which checks {name}: {err}. Install it from \
                 https://packslip.dev"
            ))
        })?;
        if !output.status.success() {
            return Err(Error::Config(format!(
                "{name} isn't valid: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        check_statement(name, &statement(bundle)?, files, target)
    }
}

/// The signed statement inside a Sigstore bundle.
fn statement(bundle: &[u8]) -> Result<Value> {
    let bundle: Value = serde_json::from_slice(bundle)?;
    let payload = bundle["dsseEnvelope"]["payload"]
        .as_str()
        .ok_or_else(|| Error::Parse("the packslip has no signed statement".into()))?;
    let payload = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .map_err(|err| Error::Parse(format!("the packslip can't be decoded: {err}")))?;
    Ok(serde_json::from_slice(&payload)?)
}

/// Files that no packslip signs. A release may have some on purpose, such as
/// packages for other tools, so this is no error. But nobody should have to guess.
pub fn unsigned<'a>(files: &'a FileList, signed: &[String]) -> Vec<&'a str> {
    files
        .iter()
        .map(|(name, _)| name)
        .filter(|name| !is_packslip(name) && !signed.iter().any(|s| s == name))
        .collect()
}

pub fn print_unsigned(files: &FileList, signed: &[String]) {
    let unsigned = unsigned(files, signed);
    if !unsigned.is_empty() {
        eprintln!("Not signed by the packslip: {}", unsigned.join(", "));
    }
}

fn check_statement(
    name: &str,
    statement: &Value,
    files: &FileList,
    target: &Target,
) -> Result<Vec<String>> {
    let source = &statement["predicate"]["source"];
    if source["commit"].as_str() != Some(&target.commit) {
        return Err(Error::Config(format!(
            "{name} is for the commit {}, not for {}",
            source["commit"], target.commit
        )));
    }
    // It may leave out the tag.
    if let Some(tag) = source["tag"].as_str()
        && tag != target.tag
    {
        return Err(Error::Config(format!(
            "{name} is for {tag}, not for {}",
            target.tag
        )));
    }
    let subjects = statement["subject"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if subjects.is_empty() {
        return Err(Error::Config(format!("{name} lists no files")));
    }
    let mut signed = Vec::new();
    for subject in subjects {
        let file = subject["name"].as_str().unwrap_or_default();
        if files.get(file).is_none() || files.get(file) != subject["digest"]["sha256"].as_str() {
            return Err(Error::Config(format!(
                "{name} lists {file}, but the release has no such file with that checksum"
            )));
        }
        signed.push(file.to_string());
    }
    Ok(signed)
}
