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
        #[derive(Deserialize)]
        struct Metadata {
            packages: Vec<Package>,
        }
        #[derive(Deserialize)]
        struct Package {
            name: String,
            version: String,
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
        let packages = serde_json::from_slice::<Metadata>(&output.stdout)?.packages;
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

    /// The crates that crates.io doesn't have yet. A version that it has with
    /// other content is an error, because a version can't be published twice.
    pub async fn missing(&self, crates: &[Crate]) -> Result<Vec<Crate>> {
        let (missing, different) = self.compare(crates).await?;
        if !different.is_empty() {
            return Err(conflict(&different));
        }
        Ok(missing)
    }

    /// The crates that crates.io doesn't have, and a line for each one that it
    /// has with other content.
    async fn compare(&self, crates: &[Crate]) -> Result<(Vec<Crate>, Vec<String>)> {
        let mut missing = Vec::new();
        let mut different = Vec::new();
        for krate in crates {
            match self.published(krate).await? {
                None => missing.push(krate.clone()),
                Some(sum) if sum == krate.sha256 => {}
                Some(sum) => different.push(format!(
                    "{krate}: crates.io has {sum}, but {} was compiled",
                    krate.sha256
                )),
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
            status => Err(Error::Config(format!(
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
        let mut missing = crates.to_vec();
        for attempt in 0..LOOKUPS {
            if attempt > 0 {
                tokio::time::sleep(self.lookup_delay).await;
            }
            let different;
            (missing, different) = self.compare(&missing).await.map_err(|err| {
                Error::Config(format!(
                    "{}. It is unknown which of the crates are public, because the lookup \
                     failed: {err}",
                    match &result {
                        Err(err) => err.to_string(),
                        Ok(()) => "cargo publish succeeded".into(),
                    }
                ))
            })?;
            if !different.is_empty() {
                return Err(conflict(&different));
            }
            if missing.is_empty() || result.is_err() {
                break;
            }
        }
        if missing.is_empty() {
            if let Err(err) = result {
                log::warn!("{err}, but crates.io has all crates");
            }
            return Ok(());
        }
        let done: Vec<_> = crates
            .iter()
            .filter(|c| !missing.contains(c))
            .cloned()
            .collect();
        Err(Error::Config(format!(
            "{}. Missing on crates.io: {}.{}",
            match result {
                Err(err) => err.to_string(),
                Ok(()) => "cargo publish finished, but not all crates arrived".into(),
            },
            join(&missing),
            if done.is_empty() {
                String::new()
            } else {
                format!(" Already public: {}.", join(&done))
            }
        )))
    }
}

fn select(command: &mut Command, crates: &[Crate]) {
    for krate in crates {
        command.arg("--package").arg(&krate.name);
    }
}

fn conflict(different: &[String]) -> Error {
    Error::Config(format!(
        "crates.io already has other crates under these versions:\n  {}\n\
         A version can't be published twice. List only crates whose version is new in \
         this release, or make a release with a new version",
        different.join("\n  ")
    ))
}

fn cannot_run(err: std::io::Error) -> Error {
    Error::Config(format!("could not run cargo: {err}"))
}

/// Run cargo. Its messages go to stderr, where ours go too.
fn run(command: &mut Command, what: &str) -> Result<()> {
    let status = command.stdout(Stdio::null()).status().map_err(cannot_run)?;
    if !status.success() {
        return Err(Error::Config(format!("{what} failed with {status}")));
    }
    Ok(())
}
