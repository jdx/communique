//! Releases on a branch of their own.
//!
//! `release start` cuts `release/<version>` from a fixed commit of the base
//! branch, `release sign` signs the macOS programs in the finished archives,
//! `release stage` prepares the draft, `release publish` makes it public, and
//! `release finish` merges it back. No command calls a model.

mod api;
mod compare;
mod crates;
mod draft;
mod due;
mod files;
mod finish;
mod local;
pub mod plan;
mod publish;
mod repo;
pub mod settings;
mod sign;
mod stage;
mod start;
mod version;

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::forge::{self, ForgeKind};
use crate::github::GitHubClient;
use repo::ReleaseRepo;

pub use files::list_option;
pub use finish::{FinishOptions, finish};
pub use publish::{PublishOptions, publish};
pub use sign::{SignOptions, sign};
pub use stage::{StageOptions, stage};
pub use start::{StartOptions, start};

/// Release branches are named `release/<version>`.
const BRANCH_PREFIX: &str = "release/";
/// `refs/communique/publishing/<version>` exists while the crates of a release go
/// out. There is no tag yet then, so nothing else shows that the version can't
/// be made again from another commit.
const PUBLISHING: &str = "refs/communique/publishing/";
/// Commit trailer naming the base commit that a release was made from.
const SOURCE_TRAILER: &str = "Release-source";

/// The `[release]` table of `communique.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseConfig {
    /// Version of the format of everything below. See `settings`.
    pub format: Option<i64>,
    /// Condition instead of `every` and `types`.
    #[serde(rename = "if")]
    pub condition: Option<String>,
    /// Lets communique choose and set the version, instead of `version_command`.
    pub version: Option<VersionRule>,
    /// Files besides `Cargo.toml` in which `version` replaces the version.
    #[serde(default)]
    pub version_files: Vec<String>,
    /// Shell command that runs after `version` has changed the files.
    pub after_version: Option<String>,
    /// Shell command that updates the version, changelog and generated files.
    pub version_command: Option<String>,
    /// Branch that releases start from and are merged back into.
    pub base: Option<String>,
    /// Release tag, with `{version}` as the placeholder.
    pub tag: Option<String>,
    /// Tags such as `v{major}` that follow the newest release.
    #[serde(default)]
    pub moving_tags: Vec<String>,
    /// Commit and pull request title, with `{version}` as the placeholder.
    pub title: Option<String>,
    /// Labels for the release pull request.
    #[serde(default)]
    pub labels: Vec<String>,
    /// Checks a base commit must have passed, instead of the branch's required checks.
    pub checks: Option<Vec<String>>,
    /// Shortest time between two scheduled releases, such as `7d`.
    pub every: Option<String>,
    /// A scheduled release needs at least one commit of these types.
    pub types: Option<Vec<String>>,
}

/// How `release start` gets the next version without a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VersionRule {
    /// From the commits that change the crates, for `Cargo.toml` and `Cargo.lock`.
    Cargo,
    /// From the last tag and the types of the commits since then.
    Tag,
}

impl ReleaseConfig {
    pub fn validate(&self) -> Result<()> {
        if self.version.is_some() && self.version_command.is_some() {
            return Err(Error::Config(
                "release.version and release.version_command can't be used together. Keep one of \
                 them"
                    .into(),
            ));
        }
        if self.version.is_none() {
            for (key, is_set) in [
                ("version_files", !self.version_files.is_empty()),
                ("after_version", self.after_version.is_some()),
            ] {
                if is_set {
                    return Err(Error::Config(format!(
                        "release.{key} only works with release.version"
                    )));
                }
            }
        }
        // The changelog reads the version from the tag.
        if self.version.is_some()
            && crate::changelog::version_of_tag(&self.tag_for("1.2.3")) != Some("1.2.3")
        {
            return Err(Error::Config(format!(
                "release.version needs a tag that ends with the version, and with a `v` before it \
                 if there is another number in front, so that the changelog finds the last \
                 release. release.tag is '{}'",
                self.tag_template()
            )));
        }
        for template in &self.moving_tags {
            self.moving_tag(template, "1.2.3")?;
        }
        if self.format.is_none() && self.condition.is_some() {
            return Err(Error::Config(
                "release.if needs `format = 0` under [release]".into(),
            ));
        }
        for (key, value) in [("tag", &self.tag), ("title", &self.title)] {
            // With `format`, the title is a template that was checked before.
            if let Some(value) = value
                && (key == "tag" || self.format.is_none())
                && value.matches("{version}").count() != 1
            {
                return Err(Error::Config(format!(
                    "release.{key} must contain {{version}} exactly once, got '{value}'"
                )));
            }
        }
        if let Some(title) = &self.title
            && title.contains('\n')
        {
            return Err(Error::Config("release.title must be a single line".into()));
        }
        if let Some(every) = &self.every {
            due::parse_every(every)?;
        }
        if self.types.as_ref().is_some_and(Vec::is_empty) {
            return Err(Error::Config(
                "release.types must name at least one type of commit".into(),
            ));
        }
        Ok(())
    }

    fn tag_for(&self, version: &str) -> String {
        self.tag_template().replace("{version}", version)
    }

    /// The name of one of the `moving_tags` for a version.
    fn moving_tag(&self, template: &str, version: &str) -> Result<String> {
        let values = settings::text::Values::version(version, "", "");
        let name = if self.format.is_some() {
            settings::text::render(template, &values)
                .map_err(|(message, _)| Error::Config(format!("release.moving_tags: {message}")))?
        } else {
            template.replace("{major}", values.get("major"))
        };
        // A template can have conditions, so one version says nothing about the others.
        if !is_tag_name(&name) || self.version_of_tag(&name).is_some() {
            return Err(Error::Config(format!(
                "release.moving_tags: '{template}' has to be a tag such as `{}`, and not one of \
                 a release. For {version} it is '{name}'",
                if self.format.is_some() {
                    "v{{ major }}"
                } else {
                    "v{major}"
                }
            )));
        }
        Ok(name)
    }

    /// Whether a tag is one of the `moving_tags`, for any version.
    pub fn is_moving_tag(&self, tag: &str) -> bool {
        // Only the first number of the version can be in the name.
        // Other digits can be next to it.
        let mut numbers = vec!["0"];
        for digits in tag.split(|c: char| !c.is_ascii_digit()) {
            let starts = 0..digits.len();
            numbers.extend(starts.flat_map(|a| (a + 1..=digits.len()).map(move |b| &digits[a..b])));
        }
        self.moving_tags.iter().any(|template| {
            numbers.iter().any(|major| {
                let name = self.moving_tag(template, &format!("{major}.0.0"));
                name.is_ok_and(|name| name == tag)
            })
        })
    }

    fn title_for(&self, version: &str) -> Result<String> {
        let title = match &self.title {
            Some(title) if self.format.is_some() => {
                let values = settings::text::Values::version(version, &self.tag_for(version), "");
                settings::text::render(title, &values)
                    .map_err(|(message, _)| Error::Config(format!("release.title: {message}")))?
            }
            Some(title) => title.replace("{version}", version),
            None => format!("chore: release {version}"),
        };
        if title.contains('\n') {
            return Err(Error::Config("release.title must be a single line".into()));
        }
        Ok(title)
    }

    /// With `format`, the tag is written `v{{ version }}`. Everything else here
    /// works with the older spelling.
    pub fn use_old_tag_spelling(&mut self) {
        if self.format.is_some()
            && let Some((before, after)) = self.tag.as_deref().and_then(settings::tag_parts)
        {
            self.tag = Some(format!("{before}{{version}}{after}"));
        }
    }

    fn tag_template(&self) -> &str {
        self.tag.as_deref().unwrap_or("v{version}")
    }

    /// The version a tag stands for, or `None` for tags of something else.
    fn version_of_tag<'a>(&self, tag: &'a str) -> Option<&'a str> {
        let (prefix, suffix) = self.tag_template().split_once("{version}")?;
        let version = tag.strip_prefix(prefix)?.strip_suffix(suffix)?;
        is_version(version).then_some(version)
    }
}

/// Whether git allows a tag of this name, and no command takes it for an option. Braces
/// are left over from something that isn't known.
fn is_tag_name(name: &str) -> bool {
    let is_part =
        |part: &str| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock");
    name.split('/').all(is_part)
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && name != "@"
        && !name.contains(|c: char| c.is_control() || " ~^:?*[\\{}".contains(c))
}

/// Accepts versions such as `1.2.3`, `2026.12.22` and `2.0.0-beta.1`. The
/// version becomes part of branch and tag names, so nothing else is allowed.
pub(crate) fn is_version(s: &str) -> bool {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[0-9]+(\.[0-9]+)+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$")
            .unwrap()
    });
    VERSION.is_match(s) && !s.ends_with(".lock")
}

fn branch_for(version: &str) -> String {
    format!("{BRANCH_PREFIX}{version}")
}

/// What a command did. Printed as JSON with `--json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// A new release branch and pull request.
    Started,
    /// An unpublished release branch was replaced.
    Replaced,
    /// The release branch was there already and stays as it is.
    Exists,
    /// There is nothing to release or to merge back.
    Nothing,
    /// A scheduled release isn't due yet.
    NotDue,
    /// The release was merged back.
    Merged,
    /// The release had been merged back before.
    AlreadyMerged,
    /// The draft is complete, and nothing is public.
    Staged,
    /// The crates and the release are public.
    Published,
    /// Everything was public before.
    AlreadyPublished,
    /// A dry run got to the point where it would have changed something.
    DryRun,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Base commit that the release was made from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The release commit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
    /// Page of the release on GitHub.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_url: Option<String>,
    /// Crates that crates.io didn't have when the command started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_crates: Option<Vec<String>>,
    /// Files of the draft with their checksums, as `sha256sum` writes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<String>,
    #[serde(skip)]
    pub message: String,
}

impl Outcome {
    fn new(status: Status, message: impl Into<String>) -> Self {
        Self {
            status,
            version: None,
            tag: None,
            branch: None,
            source: None,
            commit: None,
            merge_commit: None,
            pull_request: None,
            release_url: None,
            missing_crates: None,
            files: None,
            message: message.into(),
        }
    }

    /// The message goes to stderr, so stdout holds nothing but the JSON.
    pub fn print(&self, json: bool) -> Result<()> {
        eprintln!("{}", self.message);
        if json {
            println!("{}", serde_json::to_string(self)?);
        }
        Ok(())
    }
}

/// Print what a release would contain. Reads only the checkout.
pub fn print_plan(config: Option<&Path>, version: Option<&str>, json: bool) -> Result<()> {
    let checkout = local::Checkout::load(config)?;
    let plan = checkout.plan(&checkout.release(version)?)?;
    if json {
        println!("{}", serde_json::to_string(&plan)?);
    } else {
        println!("{plan}");
    }
    Ok(())
}

/// Print how the planned file names differ from those of an earlier release.
pub async fn print_comparison(
    config: Option<&Path>,
    version: &str,
    repo: Option<String>,
    json: bool,
) -> Result<()> {
    let checkout = local::Checkout::load(config)?;
    let mut release = checkout.release(Some(version))?;
    let forge = forge::resolve_repo(
        forge::RepoSettings {
            repo: repo.or(checkout.defaults.repo),
            forge: checkout.defaults.forge,
            forge_url: checkout.defaults.forge_url,
            remote_url: crate::git::remote_url(&checkout.root),
        },
        |name| std::env::var(name).ok(),
    )?;
    if forge.kind != ForgeKind::GitHub {
        return Err(Error::Config(
            "the release commands only support GitHub".into(),
        ));
    }
    let api = GitHubClient::new(
        std::env::var("GITHUB_TOKEN").unwrap_or_default(),
        &forge.path,
    )?;
    let assets = compare::assets(&api, &release.tag).await?;
    release.commit = compare::commit(&api, &release.tag).await?;
    // Only the names matter, so the crates of today's checkout don't.
    let plan = plan::Plan::new(&checkout.settings, &release, &None)?;
    let comparison = compare::Comparison::new(&plan, &release.tag, &assets);
    if json {
        println!("{}", serde_json::to_string(&comparison)?);
    } else {
        println!("{comparison}");
    }
    Ok(())
}

/// The repository on this computer and on GitHub.
pub struct Access {
    config: ReleaseConfig,
    api: GitHubClient,
    root: PathBuf,
    token: String,
    forge: forge::Repo,
}

/// Everything that `start` and `finish` need to know about the repository.
pub struct Context {
    config: ReleaseConfig,
    api: GitHubClient,
    repo: ReleaseRepo,
    base: String,
    /// The repository that the changelog links to.
    links: Option<forge::Repo>,
}

/// The API and git have to work on the same repository. Git can fetch from one
/// URL and push to another.
fn check_origin(root: &Path, repo: &str, push: bool) -> Result<()> {
    for url in crate::git::origin_urls(root, push)? {
        if !names_repo(&url, repo) {
            return Err(Error::Config(format!(
                "the origin remote {} {}, but the release is for {repo}. Run this in a clone \
                 whose origin is that repository",
                if push { "pushes to" } else { "is" },
                without_credentials(&url),
            )));
        }
    }
    Ok(())
}

/// Whether a remote URL ends in this `owner/repo`. Only the path counts, since
/// the host can be an alias from the SSH or git configuration.
fn names_repo(url: &str, path: &str) -> bool {
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let mut parts = url.rsplit(['/', ':']);
    let (repo, owner) = (parts.next(), parts.next());
    matches!((owner, repo), (Some(owner), Some(repo))
        if path.eq_ignore_ascii_case(&format!("{owner}/{repo}")))
}

/// A remote URL that is safe to print.
fn without_credentials(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = host.rsplit('@').next().unwrap_or(host);
            format!("{scheme}://{host}/{path}")
        }
        None => url.to_string(),
    }
}

impl Access {
    /// Read the configuration and find the repository on GitHub.
    pub fn load(config_path: Option<&Path>, repo: Option<String>, pushes: bool) -> Result<Self> {
        let root = crate::git::repo_root()?;
        let config = match config_path {
            Some(path) => Config::load_from(path)?,
            None => Config::load(&root)?,
        }
        .unwrap_or_default();
        let defaults = config.defaults.unwrap_or_default();
        let forge = forge::resolve_repo(
            forge::RepoSettings {
                repo: repo.or(defaults.repo),
                forge: defaults.forge,
                forge_url: defaults.forge_url,
                remote_url: crate::git::remote_url(&root),
            },
            |name| std::env::var(name).ok(),
        )?;
        if forge.kind != ForgeKind::GitHub {
            return Err(Error::Config(
                "the release commands only support GitHub".into(),
            ));
        }
        check_origin(&root, &forge.path, false)?;
        if pushes {
            check_origin(&root, &forge.path, true)?;
        }
        let token = std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                Error::Config("GITHUB_TOKEN is required for the release commands".into())
            })?;
        let api = GitHubClient::new(token.clone(), &forge.path)?;
        Ok(Self {
            config: config.release.unwrap_or_default(),
            api,
            root,
            token,
            forge,
        })
    }
}

impl Context {
    pub async fn load(
        config_path: Option<&Path>,
        repo: Option<String>,
        pushes: bool,
    ) -> Result<Self> {
        let access = Access::load(config_path, repo, pushes)?;
        let mut context =
            Self::new(access.config, access.api, access.root, Some(access.token)).await?;
        context.links = Some(access.forge);
        Ok(context)
    }

    async fn new(
        config: ReleaseConfig,
        api: GitHubClient,
        root: PathBuf,
        token: Option<String>,
    ) -> Result<Self> {
        if crate::git::is_shallow(&root)? {
            return Err(Error::Git(
                "the release commands need the full history and this is a shallow clone. \
                 In GitHub Actions, set `fetch-depth: 0` on actions/checkout"
                    .into(),
            ));
        }
        let base = match &config.base {
            Some(base) => base.clone(),
            None => api.default_branch().await?,
        };
        Ok(Self {
            config,
            api,
            repo: ReleaseRepo::new(root, token),
            base,
            links: None,
        })
    }

    /// The checks named in the configuration.
    fn configured_checks(&self) -> Option<Vec<api::Check>> {
        let names = self.config.checks.as_ref()?;
        let checks = names.iter().map(|name| api::Check {
            name: name.clone(),
            app: None,
        });
        Some(checks.collect())
    }

    /// Published releases that aren't part of the base branch yet.
    ///
    /// Only tags on a commit made by `release start`, or on a later one on top of
    /// it, count. Another tag next to the base branch, for example of a
    /// maintenance release, has nothing to merge back.
    fn unmerged_releases(&self) -> Result<Vec<PublishedRelease>> {
        let mut releases = Vec::new();
        for (tag, commit) in self.repo.unmerged_tags(&self.base)? {
            let Some(version) = self.config.version_of_tag(&tag) else {
                continue;
            };
            if let Some(source) = self.repo.published_source(&commit, &self.base)? {
                releases.push(PublishedRelease {
                    version: version.to_string(),
                    tag,
                    commit,
                    source,
                });
            }
        }
        Ok(releases)
    }
}

#[derive(Debug, Clone)]
struct PublishedRelease {
    version: String,
    tag: String,
    commit: String,
    source: String,
}

/// A release that is about to be published, as named on the command line.
#[derive(Debug, Clone)]
struct Target {
    version: String,
    tag: String,
    branch: String,
    /// The tested commit. It gets the tag.
    commit: String,
}

impl Target {
    /// `name` is a version, a tag or a release branch.
    fn new(config: &ReleaseConfig, name: &str, commit: &str) -> Result<Self> {
        let version = name
            .strip_prefix(BRANCH_PREFIX)
            .filter(|v| is_version(v))
            .or_else(|| config.version_of_tag(name))
            .or(Some(name).filter(|v| is_version(v)))
            .ok_or_else(|| {
                Error::Config(format!(
                    "'{name}' is neither a version nor a release tag or branch"
                ))
            })?;
        check_full_hash("the commit", commit)?;
        Ok(Self {
            version: version.to_string(),
            tag: config.tag_for(version),
            branch: branch_for(version),
            commit: commit.to_ascii_lowercase(),
        })
    }

    fn is_prerelease(&self) -> bool {
        // Build metadata may have a hyphen too.
        self.version
            .split('+')
            .next()
            .is_some_and(|v| v.contains('-'))
    }

    fn outcome(&self, status: Status, message: impl Into<String>) -> Outcome {
        Outcome {
            version: Some(self.version.clone()),
            tag: Some(self.tag.clone()),
            branch: Some(self.branch.clone()),
            commit: Some(self.commit.clone()),
            ..Outcome::new(status, message)
        }
    }
}

/// An empty or a short hash must not turn a check off.
fn check_full_hash(what: &str, sha: &str) -> Result<()> {
    if matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(());
    }
    Err(Error::Config(format!(
        "{what} has to be a full commit hash, got '{sha}'"
    )))
}

/// A commit hash short enough to read.
fn short(sha: &str) -> &str {
    sha.get(..10).unwrap_or(sha)
}

#[cfg(test)]
mod tests;

#[cfg(all(test, unix))]
mod publish_tests;

#[cfg(all(test, unix))]
mod stage_tests;
