//! Publishing crates on crates.io.
//!
//! The crates were compiled in an earlier job that has no secrets. Here they are
//! only packed again and compared, so no build script runs next to the token.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Deserialize;

use super::files::{FileList, sha256};
use crate::error::{Error, Result};

const REGISTRY: &str = "https://crates.io";
/// The workspace or cargo's settings can name another registry.
const CRATES_IO: [&str; 2] = ["--registry", "crates-io"];
/// How often to look for a crate that cargo has just uploaded.
const LOOKUPS: usize = 10;

/// Variables that let a process publish or sign something.
const SECRETS: [&str; 7] = [
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "ACTIONS_ID_TOKEN_REQUEST_URL",
    "ACTIONS_RUNTIME_TOKEN",
    "CARGO_REGISTRY_TOKEN",
    "CARGO_REGISTRIES_CRATES_IO_TOKEN",
];

/// A command without any of the tokens in the environment.
pub fn without_secrets(program: &Path) -> Command {
    let mut command = Command::new(program);
    for name in SECRETS {
        command.env_remove(name);
    }
    command.stdin(Stdio::null());
    command
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crate {
    pub name: String,
    pub version: String,
    /// Checksum of the crate that was compiled.
    sha256: String,
}

impl std::fmt::Display for Crate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.name, self.version)
    }
}

/// A package of the workspace.
#[derive(Debug, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub manifest_path: PathBuf,
    /// Where it may be published, or anywhere.
    publish: Option<Vec<String>>,
    readme: Option<PathBuf>,
    license_file: Option<PathBuf>,
}

impl Package {
    pub fn is_public(&self) -> bool {
        self.publish.as_ref().is_none_or(|to| !to.is_empty())
    }

    /// Files that the manifest names, which can be outside of the package's folder.
    pub fn named_files(&self) -> impl Iterator<Item = &Path> {
        [&self.readme, &self.license_file]
            .into_iter()
            .filter_map(|file| file.as_deref())
    }
}

pub fn join(crates: &[Crate]) -> String {
    let names: Vec<_> = crates.iter().map(Crate::to_string).collect();
    names.join(", ")
}

pub struct Cargo {
    root: PathBuf,
    program: PathBuf,
    registry: String,
    lookup_delay: Duration,
}

impl Cargo {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            program: std::env::var_os("CARGO").map_or_else(|| "cargo".into(), PathBuf::from),
            registry: REGISTRY.into(),
            lookup_delay: Duration::from_secs(3),
        }
    }

    #[cfg(test)]
    pub fn for_test(root: PathBuf, program: PathBuf, registry: String) -> Self {
        Self {
            root,
            program,
            registry,
            lookup_delay: Duration::ZERO,
        }
    }

    fn command(&self) -> Command {
        let mut command = without_secrets(&self.program);
        command.current_dir(&self.root);
        command
    }

    /// Find the crates of a list such as `mytool-1.2.3.crate` in the workspace.
    pub fn find(&self, list: &FileList) -> Result<Vec<Crate>> {
        let packages = self.packages()?;
        list.iter()
            .map(|(file, sum)| {
                let package = packages
                    .iter()
                    .find(|p| file == format!("{}-{}.crate", p.name, p.version))
                    .ok_or_else(|| {
                        Error::Config(format!(
                            "{file} isn't a crate of this commit. Crates here: {}",
                            packages
                                .iter()
                                .map(|p| format!("{} {}", p.name, p.version))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))
                    })?;
                Ok(Crate {
                    name: package.name.clone(),
                    version: package.version.clone(),
                    sha256: sum.to_string(),
                })
            })
            .collect()
    }

    /// The packages of the workspace.
    pub fn packages(&self) -> Result<Vec<Package>> {
        #[derive(Deserialize)]
        struct Metadata {
            packages: Vec<Package>,
        }
        let output = self
            .command()
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .stderr(Stdio::inherit())
            .output()
            .map_err(cannot_run)?;
        if !output.status.success() {
            return Err(Error::Config("cargo couldn't read the workspace".into()));
        }
        Ok(serde_json::from_slice::<Metadata>(&output.stdout)?.packages)
    }

    /// The files that a package contains, from its own folder.
    pub fn files(&self, package: &Package) -> Result<Vec<String>> {
        // Not every repository ignores `target`.
        let target = tempfile::tempdir()?;
        let output = self
            .command()
            // Cargo may write another Cargo.lock first, and then call that dirty.
            .args(["package", "--list", "--allow-dirty", "--target-dir"])
            .arg(target.path())
            .args(["--package", &package.name])
            .stderr(Stdio::inherit())
            .output()
            .map_err(cannot_run)?;
        if !output.status.success() {
            return Err(Error::Config(
                "cargo couldn't list the files of the crate".into(),
            ));
        }
        let files = String::from_utf8_lossy(&output.stdout);
        Ok(files.lines().map(|file| file.replace('\\', "/")).collect())
    }

    /// Write the version from `Cargo.toml` into `Cargo.lock`.
    pub fn update_lock(&self) -> Result<()> {
        run(
            self.command().args(["update", "--workspace", "--quiet"]),
            "cargo update --workspace",
        )
    }

    /// The crates that crates.io doesn't have yet. A version that it has with
    /// other content is an error, because a version can't be published twice.
    pub async fn missing(&self, crates: &[Crate]) -> Result<Vec<Crate>> {
        let (missing, different) = self.compare(crates).await?;
        if !different.is_empty() {
            return Err(conflict(&different));
        }
        Ok(missing)
    }

    /// The crates that crates.io doesn't have, and the ones that it has with
    /// another checksum.
    async fn compare(&self, crates: &[Crate]) -> Result<(Vec<Crate>, Vec<(Crate, String)>)> {
        let mut missing = Vec::new();
        let mut different = Vec::new();
        for krate in crates {
            match self.published(krate).await? {
                None => missing.push(krate.clone()),
                Some(sum) if sum == krate.sha256 => {}
                Some(sum) => different.push((krate.clone(), sum)),
            }
        }
        Ok((missing, different))
    }

    /// Checksum of a crate on crates.io, or `None` if it isn't there.
    async fn published(&self, krate: &Crate) -> Result<Option<String>> {
        let url = format!(
            "{}/api/v1/crates/{}/{}",
            self.registry, krate.name, krate.version
        );
        let client = reqwest::Client::builder()
            .user_agent("communique (https://github.com/jdx/communique)")
            .timeout(Duration::from_secs(60))
            .build()?;
        let response = crate::retry::retry_request("crates.io", || client.get(&url).send()).await?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => {
                let body: serde_json::Value = response.json().await?;
                let sum = body["version"]["checksum"].as_str().ok_or_else(|| {
                    Error::Parse(format!("crates.io gave no checksum for {krate}"))
                })?;
                Ok(Some(sum.to_ascii_lowercase()))
            }
            // An outage must never look like "not published yet".
            status => Err(Error::Publish(format!(
                "crates.io answered {status} for {krate}"
            ))),
        }
    }

    /// Pack the crates without compiling them, and compare the result with what
    /// was compiled.
    pub fn check_packed(&self, crates: &[Crate]) -> Result<()> {
        if crates.is_empty() {
            return Ok(());
        }
        let target = tempfile::tempdir()?;
        let mut command = self.command();
        command
            .args(["package", "--locked", "--no-verify"])
            .args(CRATES_IO)
            .arg("--target-dir")
            .arg(target.path());
        select(&mut command, crates);
        run(&mut command, "cargo package")?;
        for krate in crates {
            let file = format!("{}-{}.crate", krate.name, krate.version);
            let sum = sha256(&std::fs::read(target.path().join("package").join(&file))?);
            if sum != krate.sha256 {
                return Err(Error::Config(format!(
                    "{krate} packs to {sum} here, but {} was compiled. Both jobs have to use the \
                     same commit, the same cargo version and the same kind of runner. This is {}",
                    krate.sha256,
                    self.version()
                )));
            }
        }
        Ok(())
    }

    fn version(&self) -> String {
        self.command()
            .arg("--version")
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .unwrap_or_default()
    }

    /// Upload the crates. cargo sorts them by what depends on what.
    pub async fn publish(&self, crates: &[Crate]) -> Result<()> {
        if crates.is_empty() {
            return Ok(());
        }
        let mut command = self.command();
        command
            .args(["publish", "--locked", "--no-verify"])
            .args(CRATES_IO);
        for name in ["CARGO_REGISTRY_TOKEN", "CARGO_REGISTRIES_CRATES_IO_TOKEN"] {
            if let Some(token) = std::env::var_os(name) {
                command.env(name, token);
            }
        }
        select(&mut command, crates);
        let result = run(&mut command, "cargo publish");

        // What counts is what crates.io has now. An upload can go through
        // although cargo fails, and the other way round.
        let how = match &result {
            Err(err) => err.to_string(),
            Ok(()) => "cargo publish succeeded".into(),
        };
        let mut missing = crates.to_vec();
        let mut different = Vec::new();
        for attempt in 0..LOOKUPS {
            if attempt > 0 {
                tokio::time::sleep(self.lookup_delay).await;
            }
            (missing, different) = self.compare(&missing).await.map_err(|err| {
                Error::Publish(format!(
                    "{how}. It is unknown which of the crates are public, because the lookup \
                     failed: {err}"
                ))
            })?;
            if missing.is_empty() || !different.is_empty() || result.is_err() {
                break;
            }
        }
        if missing.is_empty() && different.is_empty() {
            if result.is_err() {
                log::warn!("{how}, but crates.io has all crates");
            }
            return Ok(());
        }
        let done: Vec<_> = crates
            .iter()
            .filter(|c| !missing.contains(c) && !different.iter().any(|(d, _)| d == *c))
            .cloned()
            .collect();
        let mut text = format!("{how}.");
        if !missing.is_empty() {
            text.push_str(&format!(" Missing on crates.io: {}.", join(&missing)));
        }
        if !done.is_empty() {
            text.push_str(&format!(" Already public: {}.", join(&done)));
        }
        if !different.is_empty() {
            text.push_str(&format!("\n{}", conflict(&different)));
        }
        Err(Error::Publish(text))
    }
}

fn select(command: &mut Command, crates: &[Crate]) {
    for krate in crates {
        command.arg("--package").arg(&krate.name);
    }
}

fn conflict(different: &[(Crate, String)]) -> Error {
    let lines: Vec<_> = different
        .iter()
        .map(|(krate, sum)| {
            format!(
                "{krate}: crates.io has {sum}, but {} was compiled",
                krate.sha256
            )
        })
        .collect();
    Error::Publish(format!(
        "crates.io already has other crates under these versions:\n  {}\n\
         A version can't be published twice. List only crates whose version is new in \
         this release, or make a release with a new version",
        lines.join("\n  ")
    ))
}

fn cannot_run(err: std::io::Error) -> Error {
    Error::Config(format!("could not run cargo: {err}"))
}

/// Run cargo. Its messages go to stderr, where ours go too.
fn run(command: &mut Command, what: &str) -> Result<()> {
    let status = command.stdout(Stdio::null()).status().map_err(cannot_run)?;
    if !status.success() {
        return Err(Error::Publish(format!("{what} failed with {status}")));
    }
    Ok(())
}
