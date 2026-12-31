//! What `release plan` and `release compare` read from the checkout. Nothing
//! here needs a token or changes anything.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::plan::{self, Manifest, Manifests, Plan, Release};
use super::settings::reader::Source;
use super::settings::text::plain_path;
use super::settings::{self, BuildKind, PublishKind, Settings};
use super::{BRANCH_PREFIX, ReleaseConfig, is_version};
use crate::config::{Config, Defaults};
use crate::error::{Error, Result};

#[cfg(test)]
mod tests;

pub struct Checkout {
    pub root: PathBuf,
    pub config: ReleaseConfig,
    pub defaults: Defaults,
    pub settings: Settings,
}

/// A path in a manifest, from the top of the repository. Windows also allows `\`,
/// which is part of a name elsewhere.
fn cargo_path(folder: &str, path: &str) -> String {
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    plain_path(&format!("{folder}/{path}"))
}

fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .output()?;
    Ok(output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string()))
}

impl Checkout {
    pub fn load(config_path: Option<&Path>) -> Result<Self> {
        let root = crate::git::repo_root()?;
        Self::load_from(root, config_path)
    }

    pub fn load_from(root: PathBuf, config_path: Option<&Path>) -> Result<Self> {
        let path = config_path.map_or_else(|| root.join("communique.toml"), Path::to_path_buf);
        let Some(config) = Config::load_from(&path)? else {
            return Err(Error::Config(format!(
                "{} doesn't exist. It says what a release contains",
                path.display()
            )));
        };
        let source = Source {
            path: path.display().to_string(),
            text: xx::file::read_to_string(&path)?,
        };
        let settings = settings::read(source)?.ok_or_else(|| {
            Error::Config(format!(
                "{} doesn't say what a release contains. Add `format = 0` under [release], and \
                 then sections such as [build.*] and [publish.*]: \
                 https://communique.jdx.dev/guide/release-plan",
                path.display()
            ))
        })?;
        Ok(Self {
            root,
            config: config.release.unwrap_or_default(),
            defaults: config.defaults.unwrap_or_default(),
            settings,
        })
    }

    /// The release for a version: the given one, the one of the release branch
    /// that is checked out, or the last tag's with `-dev`.
    pub fn release(&self, version: Option<&str>) -> Result<Release> {
        let version = match version {
            Some(name) => self.version(name)?,
            None => self.current_version()?,
        };
        Ok(Release {
            project: self.project(),
            tag: self.config.tag_for(&version),
            version,
            commit: crate::git::verify_ref(&self.root, "HEAD")?,
        })
    }

    /// Accepts a version or its tag.
    pub fn version(&self, name: &str) -> Result<String> {
        if let Some(version) = self.config.version_of_tag(name) {
            return Ok(version.to_string());
        }
        if is_version(name) {
            return Ok(name.to_string());
        }
        Err(Error::Config(format!(
            "'{name}' is neither a version nor a tag such as {}",
            self.config.tag_for("1.2.3")
        )))
    }

    fn current_version(&self) -> Result<String> {
        if let Some(branch) = git(&self.root, &["symbolic-ref", "--quiet", "--short", "HEAD"])?
            && let Some(version) = branch.strip_prefix(BRANCH_PREFIX)
            && is_version(version)
        {
            return Ok(version.to_string());
        }
        let tags = git(
            &self.root,
            &["tag", "--merged", "HEAD", "--sort=-v:refname"],
        )?
        .unwrap_or_default();
        let last = tags
            .lines()
            .find_map(|tag| self.config.version_of_tag(tag))
            .unwrap_or("0.0.0");
        let numbers = last.split(['-', '+']).next().unwrap_or(last);
        Ok(format!("{numbers}-dev"))
    }

    fn project(&self) -> String {
        let repo = self
            .defaults
            .repo
            .clone()
            .or_else(|| crate::git::remote_url(&self.root));
        let name = repo
            .as_deref()
            .map(|repo| repo.trim_end_matches('/').trim_end_matches(".git"))
            .and_then(|repo| repo.rsplit(['/', ':']).next())
            .filter(|name| !name.is_empty());
        match name {
            Some(name) => name.to_string(),
            None => self
                .root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }

    pub fn plan(&self, release: &Release) -> Result<Plan> {
        let mut plan = Plan::new(&self.settings, release, &self.manifests()?)?;
        plan::check_files(&self.settings, &self.root, &mut plan)?;
        Ok(plan)
    }

    /// The crates in the repository, when the settings need any.
    fn manifests(&self) -> Result<Manifests> {
        let needed = self
            .settings
            .builds
            .iter()
            .any(|build| build.kind == BuildKind::Rust)
            || self
                .settings
                .publishes
                .iter()
                .any(|publish| matches!(publish.kind, PublishKind::Crates(_)));
        if !needed {
            return Ok(None);
        }
        let files = git(&self.root, &["ls-files", "-z", "--", "*Cargo.toml"])?.unwrap_or_default();
        let mut paths: Vec<_> = files
            .split('\0')
            .filter(|path| path.rsplit('/').next() == Some("Cargo.toml"))
            .collect();
        paths.sort_by_key(|path| path.matches('/').count());
        let mut tables: BTreeMap<PathBuf, toml::Table> = BTreeMap::new();
        for path in &paths {
            // A broken manifest can be test data, too.
            if let Ok(text) = std::fs::read_to_string(self.root.join(path))
                && let Ok(table) = text.parse()
            {
                let folder = Path::new(path).parent().unwrap_or(Path::new(""));
                tables.insert(folder.to_path_buf(), table);
            }
        }
        // A crate in a test folder can have the same name as a real one, so the
        // members of the workspace come first, and what it excludes last. A
        // workspace below another manifest is a test's, not the project's.
        let depth = |path: &str| path.matches('/').count();
        let top = paths.first().map_or(0, |path| depth(path));
        let workspace = paths.iter().copied().find_map(|path| {
            let folder = path.strip_suffix("Cargo.toml")?;
            let table = tables.get(Path::new(folder))?;
            (depth(path) == top).then_some((folder, table.get("workspace")?))
        });
        if let Some((root, workspace)) = workspace {
            let list = |key: &str| -> Vec<String> {
                let list = workspace.get(key).and_then(|list| list.as_array());
                list.into_iter()
                    .flatten()
                    .filter_map(|path| path.as_str())
                    .map(|path| cargo_path(root, path))
                    .collect()
            };
            let members = list("members");
            // Cargo reads these literally, without wildcards.
            let excluded = list("exclude");
            let mut found = BTreeSet::new();
            for member in &members {
                // Git reads the wildcards like cargo does.
                let pattern = format!(":(top,glob){}", plain_path(&format!("{member}/Cargo.toml")));
                let files = git(&self.root, &["ls-files", "-z", "--", &pattern])?;
                found.extend(files.unwrap_or_default().split('\0').map(String::from));
            }
            paths.sort_by_cached_key(|path| {
                let folder = Path::new(path).parent().unwrap_or(Path::new(""));
                let named = members.iter().any(|member| Path::new(member) == folder);
                if !named && excluded.iter().any(|path| folder.starts_with(path)) {
                    2
                } else if folder == Path::new(root) || found.contains(*path) {
                    0
                } else {
                    1
                }
            });
        }
        let mut manifests = BTreeMap::new();
        for path in &paths {
            let folder = Path::new(path).parent().unwrap_or(Path::new(""));
            let Some(package) = tables.get(folder).and_then(|t| t.get("package")) else {
                continue;
            };
            let Some(name) = package.get("name").and_then(|name| name.as_str()) else {
                continue;
            };
            // `version.workspace = true` takes it from the workspace above, or
            // from the one that the crate names.
            let named = package.get("workspace").and_then(|path| path.as_str());
            let named = named.map(|path| cargo_path(&folder.to_string_lossy(), path));
            let inherited = |key: &str| {
                let value = package.get(key)?;
                if value.get("workspace").is_none() {
                    return Some(value);
                }
                // An absolute path isn't found, but mostly means one above.
                let named = named.iter().map(Path::new);
                named.chain(folder.ancestors()).find_map(|folder| {
                    tables
                        .get(folder)?
                        .get("workspace")?
                        .get("package")?
                        .get(key)
                })
            };
            let publish = match inherited("publish") {
                Some(toml::Value::Boolean(publish)) => *publish,
                Some(toml::Value::Array(registries)) => registries
                    .iter()
                    .any(|name| name.as_str() == Some("crates-io")),
                _ => true,
            };
            let version = inherited("version")
                .and_then(|version| version.as_str())
                .unwrap_or("0.0.0")
                .to_string();
            manifests
                .entry(name.to_string())
                .or_insert(Manifest { version, publish });
        }
        Ok(Some(manifests))
    }
}
