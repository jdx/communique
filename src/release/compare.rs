//! `communique release compare`: the planned file names next to those of an
//! earlier release.

use std::collections::BTreeSet;
use std::fmt::{self, Display, Write};
use std::path::Path;

use reqwest::{Method, StatusCode};
use serde::Serialize;

use super::plan::Plan;
use crate::error::{Error, Result};
use crate::github::GitHubClient;

#[cfg(test)]
mod tests;

const PAGE: usize = 100;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Comparison {
    pub tag: String,
    pub same: Vec<String>,
    /// In the plan, but not in that release.
    pub added: Vec<String>,
    /// In that release, but not in the plan.
    pub missing: Vec<String>,
}

impl Comparison {
    pub fn new(plan: &Plan, tag: &str, assets: &BTreeSet<String>) -> Self {
        let planned: BTreeSet<String> = plan.published().into_iter().map(String::from).collect();
        let list = |names: Vec<&String>| names.into_iter().cloned().collect();
        Self {
            tag: tag.to_string(),
            same: list(planned.intersection(assets).collect()),
            added: list(planned.difference(assets).collect()),
            missing: list(assets.difference(&planned).collect()),
        }
    }

    pub fn is_same(&self) -> bool {
        self.added.is_empty() && self.missing.is_empty()
    }
}

impl Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_same() {
            return write!(
                f,
                "The plan and {} have the same files ({})",
                self.tag,
                self.same.len()
            );
        }
        let mut out = match self.same.len() {
            0 => format!("No file is in both the plan and {}", self.tag),
            1 => format!("1 file is in both the plan and {}", self.tag),
            same => format!("{same} files are in both the plan and {}", self.tag),
        };
        for (sign, names, what) in [
            ('+', &self.added, "Only in the plan"),
            ('-', &self.missing, "Only in the earlier release"),
        ] {
            if !names.is_empty() {
                let _ = write!(out, "\n\n{what} ({})", names.len());
                for name in names {
                    let _ = write!(out, "\n  {sign} {name}");
                }
            }
        }
        f.write_str(&out)
    }
}

/// The commit of an earlier release, which file names can have in them.
pub async fn commit(api: &GitHubClient, root: &Path, tag: &str) -> Result<String> {
    if let Ok(commit) = crate::git::verify_ref(root, &format!("refs/tags/{tag}")) {
        return Ok(commit);
    }
    let path = format!("/commits/tags/{}", crate::forge::encode_path(tag, true));
    let (status, body) = api.request(Method::GET, &path, None).await?;
    match body["sha"].as_str().filter(|_| status.is_success()) {
        Some(sha) => Ok(sha.to_string()),
        None => Err(Error::GitHub(format!(
            "can't read the commit of {tag}: {status} {}",
            body["message"].as_str().unwrap_or_default()
        ))),
    }
}

/// File names of a published release.
pub async fn assets(api: &GitHubClient, tag: &str) -> Result<BTreeSet<String>> {
    let failure = |status: StatusCode, body: &serde_json::Value| {
        let message = body["message"].as_str().unwrap_or_default();
        let hint = if matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        ) {
            ". Without GITHUB_TOKEN, GitHub allows only a few requests an hour"
        } else {
            ""
        };
        Error::GitHub(format!(
            "can't read the release {tag}: {status} {message}{hint}"
        ))
    };
    let path = format!("/releases/tags/{}", crate::forge::encode_path(tag, true));
    let (status, release) = api.request(Method::GET, &path, None).await?;
    if status == StatusCode::NOT_FOUND {
        return Err(Error::GitHub(format!(
            "{} has no published release {tag}. A private repository also needs GITHUB_TOKEN",
            api.full_name()
        )));
    }
    let Some(id) = release["id"].as_u64().filter(|_| status.is_success()) else {
        return Err(failure(status, &release));
    };
    let mut names = BTreeSet::new();
    for page in 1.. {
        let path = format!("/releases/{id}/assets?per_page={PAGE}&page={page}");
        let (status, assets) = api.request(Method::GET, &path, None).await?;
        let Some(assets) = assets.as_array().filter(|_| status.is_success()) else {
            return Err(failure(status, &assets));
        };
        names.extend(
            assets
                .iter()
                .filter_map(|asset| asset["name"].as_str())
                .map(String::from),
        );
        if assets.len() < PAGE {
            break;
        }
    }
    Ok(names)
}
