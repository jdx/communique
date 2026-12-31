//! GitHub API calls for the release commands.

use std::path::Path;

use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::PUBLISHING;
use crate::error::{Error, Result};
use crate::forge::encode_path;
use crate::github::GitHubClient;

const PAGE: usize = 100;
const UPLOAD_ATTEMPTS: u32 = 4;
/// Text of a draft that was made without release notes.
pub const NO_NOTES: &str = "Not published yet";

/// A check that has to pass, and the app that has to report it, if set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub app: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
#[strum(serialize_all = "lowercase")]
pub enum CheckState {
    Passed,
    Failed,
    Pending,
    Missing,
    /// Finished without a result. GitHub lets a skipped check through, but it
    /// says nothing about the commit.
    Skipped,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub html_url: String,
    pub state: String,
    pub merged_at: Option<String>,
    pub merge_commit_sha: Option<String>,
    pub head: Head,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Head {
    #[serde(rename = "ref")]
    pub branch: String,
    pub sha: String,
    pub repo: Option<HeadRepo>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HeadRepo {
    pub full_name: String,
}

/// A GitHub release with everything that is compared before it goes public.
#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseInfo {
    pub id: u64,
    pub tag_name: String,
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    pub target_commitish: String,
    pub html_url: String,
    #[serde(default)]
    pub body: Option<String>,
    /// Where files are uploaded, with a placeholder at the end.
    #[serde(default)]
    pub upload_url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub id: u64,
    pub name: String,
    /// `uploaded` once it is complete.
    pub state: String,
    /// GitHub's own checksum, such as `sha256:...`.
    pub digest: Option<String>,
}

/// What to set when a draft goes public. Without a title or notes, the
/// draft keeps its own.
#[derive(Debug, Default)]
pub struct ReleaseText {
    pub title: Option<String>,
    pub notes: Option<String>,
}

impl ReleaseText {
    pub fn read(title: Option<&str>, notes_file: Option<&Path>) -> Result<Self> {
        let notes = notes_file.map(std::fs::read_to_string).transpose()?;
        if notes.as_ref().is_some_and(|n| n.trim().is_empty()) {
            return Err(Error::Config("the release notes are empty".into()));
        }
        Ok(Self {
            title: title.filter(|t| !t.trim().is_empty()).map(String::from),
            notes,
        })
    }
}

pub enum Merge {
    Merged(String),
    Refused(String),
}

fn failure(what: &str, status: StatusCode, body: &Value) -> Error {
    Error::GitHub(format!("{what}: {status} {}", message(body)))
}

/// GitHub's explanation, with the details that a 422 keeps in a list.
fn message(body: &Value) -> String {
    let mut out = body["message"].as_str().unwrap_or_default().to_string();
    for error in body["errors"].as_array().into_iter().flatten() {
        if let Some(detail) = error["message"].as_str().or(error.as_str()) {
            out.push_str(&format!(" ({detail})"));
        }
    }
    out
}

impl GitHubClient {
    async fn get(&self, path: &str) -> Result<Value> {
        let (status, body) = self.request(Method::GET, path, None).await?;
        if !status.is_success() {
            let repo = self.full_name();
            return Err(failure(&format!("GET /repos/{repo}{path}"), status, &body));
        }
        Ok(body)
    }

    /// All pages of a list. `key` names the list when it isn't the whole body.
    async fn get_all(&self, path: &str, key: Option<&str>) -> Result<Vec<Value>> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut all = Vec::new();
        for page in 1.. {
            let mut body = self
                .get(&format!("{path}{separator}per_page={PAGE}&page={page}"))
                .await?;
            let list = match key {
                Some(key) => body[key].take(),
                None => body,
            };
            let Value::Array(list) = list else {
                return Err(Error::GitHub(format!("GET {path}: expected a list")));
            };
            let full = list.len() == PAGE;
            all.extend(list);
            if !full {
                break;
            }
        }
        Ok(all)
    }

    pub async fn default_branch(&self) -> Result<String> {
        self.get("").await?["default_branch"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| Error::GitHub("the repository has no default branch".into()))
    }

    /// Checks that rulesets and branch protection require on a branch.
    pub async fn required_checks(&self, branch: &str) -> Result<Vec<Check>> {
        let branch = encode_path(branch, false);
        let mut checks = Vec::new();
        let mut add = |name: &Value, app: &Value| {
            if let Some(name) = name.as_str() {
                let check = Check {
                    name: name.to_string(),
                    // Branch protection writes -1 for "any app".
                    app: app.as_i64().filter(|id| *id > 0),
                };
                if !checks.contains(&check) {
                    checks.push(check);
                }
            }
        };
        for rule in self
            .get_all(&format!("/rules/branches/{branch}"), None)
            .await?
        {
            if rule["type"] == "required_status_checks" {
                let required = &rule["parameters"]["required_status_checks"];
                for check in required.as_array().into_iter().flatten() {
                    add(&check["context"], &check["integration_id"]);
                }
            }
        }
        let protection = self.get(&format!("/branches/{branch}")).await?;
        let required = &protection["protection"]["required_status_checks"];
        if required["enforcement_level"] != "off" {
            for check in required["checks"].as_array().into_iter().flatten() {
                add(&check["context"], &check["app_id"]);
            }
        }
        Ok(checks)
    }

    /// State of one check on a commit. When several runs carry the name, for
    /// example from two events, all of them count. A commit status doesn't say
    /// which app made it, so it can't stand in for a check of a certain app.
    pub async fn check_state(&self, sha: &str, check: &Check) -> Result<CheckState> {
        let (mut states, statuses) = self.check_states(sha, check).await?;
        states.extend(statuses);
        for state in [CheckState::Failed, CheckState::Pending, CheckState::Skipped] {
            if states.contains(&state) {
                return Ok(state);
            }
        }
        Ok(if states.is_empty() {
            CheckState::Missing
        } else {
            CheckState::Passed
        })
    }

    /// Like `check_state`, but once all runs have finished, the newest one
    /// decides. An older one may have been cancelled in favor of it. A commit
    /// status of the same name has to pass as well.
    pub async fn newest_check_state(&self, sha: &str, check: &Check) -> Result<CheckState> {
        let (runs, statuses) = self.check_states(sha, check).await?;
        if statuses.contains(&CheckState::Failed) {
            return Ok(CheckState::Failed);
        }
        if runs.contains(&CheckState::Pending) || statuses.contains(&CheckState::Pending) {
            return Ok(CheckState::Pending);
        }
        let newest = runs.first().or(statuses.first());
        Ok(newest.copied().unwrap_or(CheckState::Missing))
    }

    /// States of all runs of a check, newest first, and of its commit status.
    async fn check_states(
        &self,
        sha: &str,
        check: &Check,
    ) -> Result<(Vec<CheckState>, Vec<CheckState>)> {
        let mut path = format!(
            "/commits/{sha}/check-runs?filter=latest&check_name={}",
            encode_path(&check.name, false)
        );
        if let Some(app) = check.app {
            path.push_str(&format!("&app_id={app}"));
        }
        let mut runs = self.get_all(&path, Some("check_runs")).await?;
        // Ids only grow.
        runs.sort_by_key(|run| std::cmp::Reverse(run["id"].as_u64()));
        let runs = runs
            .iter()
            .map(|run| match run["conclusion"].as_str() {
                None => CheckState::Pending,
                Some("success") => CheckState::Passed,
                Some("skipped" | "neutral") => CheckState::Skipped,
                Some(_) => CheckState::Failed,
            })
            .collect();
        let statuses = if check.app.is_none() {
            self.get_all(&format!("/commits/{sha}/status"), Some("statuses"))
                .await?
        } else {
            Vec::new()
        };
        let statuses = statuses
            .iter()
            .filter(|s| s["context"] == check.name.as_str())
            .map(|status| match status["state"].as_str() {
                Some("success") => CheckState::Passed,
                Some("pending") => CheckState::Pending,
                _ => CheckState::Failed,
            })
            .collect();
        Ok((runs, statuses))
    }

    /// Pull requests from this repository's own branches, never from a fork.
    pub async fn open_pull_requests(&self, base: &str) -> Result<Vec<PullRequest>> {
        let path = format!("/pulls?state=open&base={}", encode_path(base, false));
        self.pull_requests(&path).await
    }

    /// All pull requests that were ever opened for a branch, newest first.
    pub async fn pull_requests_for(&self, branch: &str, base: &str) -> Result<Vec<PullRequest>> {
        let path = format!(
            "/pulls?state=all&base={}&head={}",
            encode_path(base, false),
            encode_path(&format!("{}:{branch}", self.owner()), false),
        );
        let mut prs = self.pull_requests(&path).await?;
        prs.retain(|pr| pr.head.branch == branch);
        Ok(prs)
    }

    async fn pull_requests(&self, path: &str) -> Result<Vec<PullRequest>> {
        let full_name = self.full_name();
        let mut prs = Vec::new();
        for pr in self.get_all(path, None).await? {
            let pr: PullRequest = serde_json::from_value(pr)?;
            if pr
                .head
                .repo
                .as_ref()
                .is_some_and(|r| r.full_name.eq_ignore_ascii_case(&full_name))
            {
                prs.push(pr);
            }
        }
        Ok(prs)
    }

    pub async fn create_pull_request(
        &self,
        branch: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<PullRequest> {
        let payload = json!({"title": title, "body": body, "head": branch, "base": base});
        let (status, response) = self.request(Method::POST, "/pulls", Some(&payload)).await?;
        if !status.is_success() {
            // An earlier attempt may have gone through although its answer got lost.
            if status == StatusCode::UNPROCESSABLE_ENTITY
                && let Some(pr) = self
                    .pull_requests_for(branch, base)
                    .await?
                    .into_iter()
                    .find(|pr| pr.state == "open")
            {
                return Ok(pr);
            }
            return Err(failure(
                &format!("could not open a pull request for {branch}"),
                status,
                &response,
            ));
        }
        Ok(serde_json::from_value(response)?)
    }

    pub async fn update_pull_request(&self, number: u64, title: &str, body: &str) -> Result<()> {
        let payload = json!({"title": title, "body": body});
        let (status, response) = self
            .request(Method::PATCH, &format!("/pulls/{number}"), Some(&payload))
            .await?;
        if !status.is_success() {
            return Err(failure(
                &format!("could not update pull request #{number}"),
                status,
                &response,
            ));
        }
        Ok(())
    }

    pub async fn add_labels(&self, number: u64, labels: &[String]) -> Result<()> {
        let (status, response) = self
            .request(
                Method::POST,
                &format!("/issues/{number}/labels"),
                Some(&json!({"labels": labels})),
            )
            .await?;
        if !status.is_success() {
            return Err(failure(
                &format!("could not label pull request #{number}"),
                status,
                &response,
            ));
        }
        Ok(())
    }

    /// Merge a pull request with a merge commit, if its head is still `sha`.
    pub async fn merge_pull_request(&self, number: u64, sha: &str, title: &str) -> Result<Merge> {
        let payload = json!({
            "merge_method": "merge",
            "sha": sha,
            "commit_title": title,
            "commit_message": "",
        });
        let (status, response) = self
            .request(
                Method::PUT,
                &format!("/pulls/{number}/merge"),
                Some(&payload),
            )
            .await?;
        if status.is_success() {
            return match response["sha"].as_str() {
                Some(sha) => Ok(Merge::Merged(sha.to_string())),
                None => Err(Error::GitHub(
                    "the merge response has no commit in it".into(),
                )),
            };
        }
        // The first attempt may have gone through although its answer got lost.
        let pr: PullRequest = serde_json::from_value(self.get(&format!("/pulls/{number}")).await?)?;
        if pr.merged_at.is_some()
            && let Some(sha) = pr.merge_commit_sha
        {
            return Ok(Merge::Merged(sha));
        }
        match status {
            StatusCode::METHOD_NOT_ALLOWED
            | StatusCode::CONFLICT
            | StatusCode::UNPROCESSABLE_ENTITY => Ok(Merge::Refused(message(&response))),
            _ => Err(failure(
                &format!("could not merge pull request #{number}"),
                status,
                &response,
            )),
        }
    }

    pub async fn commit_parents(&self, sha: &str) -> Result<Vec<String>> {
        let commit = self.get(&format!("/git/commits/{sha}")).await?;
        Ok(commit["parents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["sha"].as_str().map(String::from))
            .collect())
    }

    /// Commit of a branch right now.
    pub async fn branch_head(&self, branch: &str) -> Result<Option<String>> {
        Ok(self
            .git_ref(&format!("heads/{branch}"))
            .await?
            .and_then(|r| r["object"]["sha"].as_str().map(String::from)))
    }

    /// Commit of a tag right now, also of an annotated one.
    pub async fn tag_head(&self, tag: &str) -> Result<Option<String>> {
        match self.git_ref(&format!("tags/{tag}")).await? {
            Some(_) => self.tag_commit(tag).await.map(Some),
            None => Ok(None),
        }
    }

    async fn git_ref(&self, name: &str) -> Result<Option<Value>> {
        let path = format!("/git/ref/{}", encode_path(name, true));
        let (status, body) = self.request(Method::GET, &path, None).await?;
        match status {
            StatusCode::NOT_FOUND => Ok(None),
            _ if status.is_success() => Ok(Some(body)),
            _ => Err(failure(&format!("could not read {name}"), status, &body)),
        }
    }

    /// The tags of all public releases. A tag alone says nothing about its release.
    pub async fn public_tags(&self) -> Result<Vec<String>> {
        let releases = self.get_all("/releases", None).await?;
        let public = releases
            .iter()
            .filter(|r| r["draft"] == false && r["prerelease"] == false);
        let names = public.filter_map(|r| r["tag_name"].as_str());
        Ok(names.map(String::from).collect())
    }

    /// Make a tag, or move the one there is.
    pub async fn move_tag(&self, tag: &str, commit: &str) -> Result<()> {
        let (method, path, payload) = if self.git_ref(&format!("tags/{tag}")).await?.is_some() {
            let path = format!("/git/refs/tags/{}", encode_path(tag, true));
            (Method::PATCH, path, json!({"sha": commit, "force": true}))
        } else {
            let payload = json!({"ref": format!("refs/tags/{tag}"), "sha": commit});
            (Method::POST, "/git/refs".into(), payload)
        };
        let (status, body) = self.request(method, &path, Some(&payload)).await?;
        // The first attempt may have worked although its answer got lost.
        if status.is_success() || self.tag_head(tag).await?.as_deref() == Some(commit) {
            return Ok(());
        }
        Err(failure(
            &format!("could not move the tag {tag}"),
            status,
            &body,
        ))
    }

    /// The commit whose crates are going out as this version, if there is one.
    pub async fn publishing(&self, version: &str) -> Result<Option<String>> {
        let name = PUBLISHING.trim_start_matches("refs/");
        let reference = self.git_ref(&format!("{name}{version}")).await?;
        Ok(reference.and_then(|r| r["object"]["sha"].as_str().map(String::from)))
    }

    /// Note on GitHub that the crates of this version go out from now on.
    pub async fn mark_publishing(&self, version: &str, commit: &str) -> Result<()> {
        let reference = format!("{PUBLISHING}{version}");
        let payload = json!({"ref": reference, "sha": commit});
        let (status, body) = self
            .request(Method::POST, "/git/refs", Some(&payload))
            .await?;
        // An earlier attempt may have made it although its answer got lost.
        if status.is_success() || self.publishing(version).await?.as_deref() == Some(commit) {
            return Ok(());
        }
        Err(failure(
            &format!("could not create {reference}"),
            status,
            &body,
        ))
    }

    pub async fn unmark_publishing(&self, version: &str) -> Result<()> {
        let reference = encode_path(&format!("{PUBLISHING}{version}"), true);
        self.delete(&format!("/git/{reference}")).await
    }

    /// All releases of a tag, with drafts. GitHub only finds public ones by
    /// their tag, so this reads the whole list.
    pub async fn releases_for(&self, tag: &str) -> Result<Vec<ReleaseInfo>> {
        let mut found = Vec::new();
        for release in self.get_all("/releases", None).await? {
            if release["tag_name"] == tag {
                found.push(serde_json::from_value(release)?);
            }
        }
        Ok(found)
    }

    pub async fn release(&self, id: u64) -> Result<ReleaseInfo> {
        Ok(serde_json::from_value(
            self.get(&format!("/releases/{id}")).await?,
        )?)
    }

    /// Make the draft of a tag that has none. GitHub allows several drafts with
    /// the same tag, so this asks only once, and looks for the draft if the
    /// answer got lost.
    pub async fn create_draft(
        &self,
        tag: &str,
        commit: &str,
        text: &ReleaseText,
    ) -> Result<ReleaseInfo> {
        let payload = json!({
            "tag_name": tag,
            "target_commitish": commit,
            "name": text.title.as_deref().unwrap_or(tag),
            "body": text.notes.as_deref().unwrap_or(NO_NOTES),
            "draft": true,
        });
        let what = format!("could not make a draft for {tag}");
        let url = self.api_url("/releases");
        let sent = self
            .authorized(Method::POST, &url)
            .header("Accept", "application/vnd.github+json")
            .json(&payload)
            .send()
            .await;
        let err = match sent {
            Ok(response) => {
                let status = response.status();
                let body = response.json::<Value>().await;
                match body {
                    Ok(body) if status.is_success() => return Ok(serde_json::from_value(body)?),
                    Err(err) if status.is_success() => Error::GitHub(format!("{what}: {err}")),
                    body => {
                        let err = failure(&what, status, &body.unwrap_or(Value::Null));
                        if !status.is_server_error() {
                            return Err(err);
                        }
                        err
                    }
                }
            }
            Err(err) => Error::GitHub(format!("{what}: {err}")),
        };
        let mut found = self.releases_for(tag).await?;
        if found.len() == 1 && found[0].draft && found[0].target_commitish == commit {
            return Ok(found.remove(0));
        }
        Err(err)
    }

    /// Make a draft public. GitHub makes the tag in the same request.
    pub async fn publish_draft_release(
        &self,
        draft: &ReleaseInfo,
        commit: &str,
        prerelease: bool,
        text: &ReleaseText,
    ) -> Result<ReleaseInfo> {
        let mut payload = json!({
            // A draft loses its tag when a request leaves it out.
            "tag_name": draft.tag_name,
            "target_commitish": commit,
            "draft": false,
            "prerelease": prerelease,
            // "legacy" compares versions, so a fix for an old version doesn't
            // become the latest release.
            "make_latest": if prerelease { "false" } else { "legacy" },
        });
        if let Some(title) = &text.title {
            payload["name"] = json!(title);
        }
        if let Some(notes) = &text.notes {
            payload["body"] = json!(notes);
        }
        let path = format!("/releases/{}", draft.id);
        let tag = &draft.tag_name;
        let what = format!("could not publish the draft of {tag}");
        let err = match self.request(Method::PATCH, &path, Some(&payload)).await {
            Ok((status, body)) if status.is_success() => match serde_json::from_value(body) {
                Ok(release) => return Ok(release),
                Err(err) => Error::GitHub(format!("{what}: {err}")),
            },
            Ok((status, body)) => failure(&what, status, &body),
            Err(err) => Error::GitHub(format!("{what}: {err}")),
        };
        // It may have gone through although the answer got lost.
        match self.release(draft.id).await {
            Ok(release) if !release.draft => Ok(release),
            _ => Err(err),
        }
    }

    pub async fn download_asset(&self, asset: &Asset) -> Result<Vec<u8>> {
        let url = self.api_url(&format!("/releases/assets/{}", asset.id));
        let response = crate::retry::retry_request("GitHub API", || {
            self.authorized(Method::GET, &url)
                .header("Accept", "application/octet-stream")
                .send()
        })
        .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(failure(
                &format!("could not download {}", asset.name),
                status,
                &Value::Null,
            ));
        }
        Ok(response.bytes().await?.to_vec())
    }

    /// Delete a draft, but not a release that became public meanwhile. GitHub
    /// can't do both in one request, so this deletes right after looking and
    /// doesn't repeat it: a later attempt could meet a public release.
    pub async fn delete_draft(&self, id: u64) -> Result<()> {
        let release = self.release(id).await?;
        if !release.draft {
            return Err(Error::GitHub(format!(
                "{} isn't a draft anymore",
                release.html_url
            )));
        }
        let url = self.api_url(&format!("/releases/{id}"));
        let response = self
            .authorized(Method::DELETE, &url)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.json().await.unwrap_or(Value::Null);
            return Err(failure(
                &format!("could not delete the draft {}", release.html_url),
                status,
                &body,
            ));
        }
        Ok(())
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let (status, body) = self.request(Method::DELETE, path, None).await?;
        // An earlier attempt may have deleted it although its answer got lost.
        if status.is_success() || status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Err(failure(&format!("could not delete {path}"), status, &body))
    }

    /// Upload one file to a draft. A failed attempt can leave a part of the file
    /// behind, which has to go before the next one.
    pub async fn upload_asset(
        &self,
        release: &ReleaseInfo,
        name: &str,
        content: Vec<u8>,
    ) -> Result<()> {
        let base = release.upload_url.split('{').next().unwrap_or_default();
        let url = format!("{base}?name={}", encode_path(name, false));
        let mut attempt = 1;
        loop {
            let sent = self
                .authorized(Method::POST, &url)
                .header("Accept", "application/vnd.github+json")
                .header("Content-Type", "application/octet-stream")
                .body(content.clone())
                .send()
                .await;
            let error = match sent {
                Ok(response) if response.status().is_success() => return Ok(()),
                Ok(response) => {
                    let status = response.status();
                    let body = response.json().await.unwrap_or(Value::Null);
                    let error = failure(&format!("could not upload {name}"), status, &body);
                    let again = status.is_server_error()
                        || status == StatusCode::TOO_MANY_REQUESTS
                        || status == StatusCode::UNPROCESSABLE_ENTITY;
                    if !again {
                        return Err(error);
                    }
                    error
                }
                Err(error) => error.into(),
            };
            if attempt == UPLOAD_ATTEMPTS {
                return Err(error);
            }
            log::warn!("{error} (attempt {attempt})");
            tokio::time::sleep(std::time::Duration::from_secs(1 << attempt)).await;
            attempt += 1;
            for asset in self.release(release.id).await?.assets {
                if asset.name == name {
                    self.delete(&format!("/releases/assets/{}", asset.id))
                        .await?;
                }
            }
        }
    }
}
