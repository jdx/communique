//! Reads the source of new dependencies from crates.io.
//!
//! Everything stays in memory. Nothing of a crate is run or written to disk
//! under a name that it chose.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::ops::Range;
use std::time::Duration;

use futures_util::{StreamExt, stream};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::changes::{Group, MAX_FILE, Material, Repo, too_large};
use super::report::{Finding, Severity};
use super::text;
use crate::error::{Error, Result};
use crate::retry::{RetryConfig, retry_request_with_config};

pub const CRATES_IO: &str = "https://static.crates.io/crates";
const MAX_DOWNLOAD: usize = 20_000_000;
const MAX_UNPACKED: u64 = 100_000_000;
/// What to read of one crate, at most.
const MAX_TEXT: usize = 2_000_000;
/// Longer paths are cut and their files not read. Findings keep them in memory.
const MAX_PATH: usize = 1000;
/// How many findings the check for hidden characters lists for one crate.
const MAX_FINDINGS: usize = 100;
/// The same as `MAX_TEXT` for all crates together, which are kept in memory.
const MAX_ALL: usize = 100_000_000;
const TIMEOUT: Duration = Duration::from_secs(120);
const DOWNLOADS_AT_ONCE: usize = 8;

/// A version of a crate, with the SHA-256 of its archive.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub checksum: String,
}

/// A package that the review reads.
#[derive(Debug)]
pub struct Reading {
    pub package: Package,
    /// As the report names it.
    pub name: String,
    /// The places of its files in the material.
    pub items: Range<usize>,
    /// Whether there is something in it that can't be read.
    pub incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Locked {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
}

impl Locked {
    /// The crate, if it is from crates.io.
    fn package(&self) -> Option<Package> {
        let source = self.source.as_deref()?;
        let known = [
            "registry+https://github.com/rust-lang/crates.io-index",
            "sparse+https://index.crates.io/",
        ];
        let checksum = self.checksum.clone()?;
        let safe = |text: &str| {
            !text.is_empty()
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
        };
        let valid = checksum.len() == 64
            && checksum.bytes().all(|b| b.is_ascii_hexdigit())
            && safe(&self.name)
            && safe(&self.version);
        (known.contains(&source) && valid).then(|| Package {
            name: self.name.clone(),
            version: self.version.clone(),
            checksum: checksum.to_ascii_lowercase(),
        })
    }
}

/// All packages of every `Cargo.lock` in a commit, with the first file that has
/// them. The second value names the files that couldn't be understood.
fn locked(repo: &Repo, commit: &str) -> Result<(BTreeMap<Locked, String>, Vec<String>)> {
    #[derive(Deserialize)]
    struct Lock {
        #[serde(default)]
        package: Vec<Locked>,
    }
    let mut packages = BTreeMap::new();
    let mut broken = Vec::new();
    for (path, is_file) in repo.files_named(commit, "Cargo.lock")? {
        // Git paths are bytes. One that isn't valid text can't be looked up.
        let readable = is_file && !path.contains(char::REPLACEMENT_CHARACTER);
        let text = match repo.file(commit, &path) {
            Ok(Some(text)) if readable => text,
            _ => {
                broken.push(path);
                continue;
            }
        };
        match toml::from_str::<Lock>(&text) {
            Ok(lock) => {
                for package in lock.package {
                    packages.entry(package).or_insert_with(|| path.clone());
                }
            }
            Err(_) => broken.push(path),
        }
    }
    Ok((packages, broken))
}

/// What to compare a package with: the newest version that isn't newer, or
/// otherwise the oldest one.
fn before<'a>(package: &Package, old: &'a [Package]) -> Option<&'a Package> {
    let version = Version::parse(&package.version).ok()?;
    let mut versions: Vec<_> = old
        .iter()
        .filter(|p| p.name == package.name)
        .filter_map(|p| Some((Version::parse(&p.version).ok()?, p)))
        .collect();
    versions.sort();
    let older = versions.iter().rfind(|(found, _)| *found <= version);
    older.or(versions.first()).map(|(_, package)| *package)
}

/// Adds the source of the dependencies that are new since the base. With
/// `unvetted`, only of those that are in it.
pub async fn add(
    material: &mut Material,
    repo: &Repo,
    base: Option<&str>,
    commit: &str,
    unvetted: Option<&BTreeSet<Package>>,
    url: &str,
) -> Result<()> {
    let (new, broken) = locked(repo, commit)?;
    for path in broken {
        let path = text::name(&path);
        material.unread.push(format!(
            "the packages in {path} (a link, too large, or not a valid lock file)"
        ));
    }
    let (old, broken) = match base {
        Some(base) => locked(repo, base)?,
        None => Default::default(),
    };
    for path in broken {
        // Its packages are read whole, but a changed checksum isn't noticed.
        let path = text::name(&path);
        material.unread.push(format!(
            "the earlier packages in {path} (a link, too large, or not a valid lock file)"
        ));
    }
    let mut packages = Vec::new();
    for (locked, path) in new.iter().filter(|(locked, _)| !old.contains_key(locked)) {
        // Crates of the repository itself are read as its code.
        let Some(source) = &locked.source else {
            continue;
        };
        material.dependencies += 1;
        let name = text::name(&format!("crate {} {}", locked.name, locked.version));
        let Some(package) = locked.package() else {
            let source = text::name(source);
            material.unread.push(format!(
                "{name} (from {source}, not from crates.io with a checksum)"
            ));
            continue;
        };
        let replaced = old.keys().filter_map(Locked::package).any(|old| {
            old.name == package.name
                && old.version == package.version
                && old.checksum != package.checksum
        });
        if replaced {
            material.findings.push(in_lock_file(path, format!(
                "The checksum of {name} is another one than before, although the version is the \
                 same. A version on crates.io never changes."
            )));
        }
        if unvetted.is_none_or(|unvetted| unvetted.contains(&package)) {
            packages.push((package, path));
        } else {
            material.dependencies -= 1;
            material.vetted += 1;
        }
    }

    let old: Vec<Package> = old.keys().filter_map(Locked::package).collect();
    let client = reqwest::Client::builder()
        .user_agent("communique")
        .timeout(TIMEOUT)
        .build()?;
    let mut results = stream::iter(packages)
        .map(|(package, path)| {
            let (client, old) = (&client, &old);
            async move {
                let name = format!("crate {} {}", package.name, package.version);
                let found = read(client, url, &name, &package, before(&package, old)).await;
                (name, path, package, found)
            }
        })
        .buffered(DOWNLOADS_AT_ONCE);

    let mut readings = Vec::new();
    let mut total = 0;
    while let Some((name, path, package, found)) = results.next().await {
        match found {
            Ok(found) => {
                let size = size(&found);
                total += size;
                readings.push((size, name, package, found));
                drop_largest(&mut readings, &mut total, MAX_ALL);
            }
            Err(Problem::Checksum) => {
                material.findings.push(in_lock_file(
                    path,
                    format!(
                        "What crates.io has for {name} doesn't match the checksum in the lock file."
                    ),
                ));
                material.unread.push(format!("{name} (wrong checksum)"));
            }
            Err(Problem::Unreadable(reason)) => {
                material.unread.push(format!("{name} ({reason})"));
            }
            Err(Problem::Other(err)) => return Err(err),
        }
    }
    // Small ones first, so that a large crate doesn't use up the limit for many
    // others.
    readings.sort_by_key(|(size, ..)| *size);
    for (_, name, package, mut found) in readings {
        let start = material.items.len();
        material.items.append(&mut found.items);
        material.packages.push(Reading {
            package,
            name,
            items: start..material.items.len(),
            incomplete: !found.unread.is_empty(),
        });
        material.names.append(&mut found.names);
        material.unread.append(&mut found.unread);
        material.findings.append(&mut found.findings);
    }
    Ok(())
}

/// About how much memory this takes. Files without any text have names too.
fn size(found: &Material) -> usize {
    let items = found.items.iter();
    let items = items.map(|item| item.text.len() + item.name.len() + item.note.len() + 100);
    let unread = found.unread.iter().map(|name| name.len() + 100);
    items.chain(unread).sum()
}

/// Leaves out the largest crates until all others fit.
fn drop_largest(
    readings: &mut [(usize, String, Package, Material)],
    total: &mut usize,
    max: usize,
) {
    while *total > max {
        let Some((size, name, _, found)) = readings.iter_mut().max_by_key(|(size, ..)| *size)
        else {
            return;
        };
        *total -= std::mem::take(size);
        found.items = Vec::new();
        found.unread = vec![format!(
            "{name} (over the limit for all dependencies together)"
        )];
    }
}

fn in_lock_file(path: &str, text: String) -> Finding {
    Finding {
        severity: Severity::High,
        path: Some(text::name(path)),
        line: None,
        text,
    }
}

/// The content of an archive.
struct Files {
    files: BTreeMap<String, Vec<u8>>,
    /// Paths that can't be read, and why.
    odd: Vec<(String, &'static str)>,
    version: String,
}

/// What was found in one crate, within its limits.
struct Collected {
    name: String,
    material: Material,
    size: usize,
}

impl Collected {
    /// Takes over what a single file gave. Beyond the limits, only what matters
    /// is kept, so that a crate can't use up the memory.
    fn add(&mut self, mut file: Material) {
        self.size += size(&file);
        let left = (MAX_FINDINGS + 1).saturating_sub(self.material.findings.len());
        file.findings.truncate(left);
        self.material.findings.append(&mut file.findings);
        if self.size <= MAX_TEXT {
            self.material.items.append(&mut file.items);
            self.material.unread.append(&mut file.unread);
        } else {
            self.material.items = Vec::new();
            self.material.unread = Vec::new();
        }
    }

    fn unread(&mut self, name: String) {
        self.add(Material {
            unread: vec![name],
            ..Material::default()
        });
    }

    fn finish(self) -> Material {
        let mut found = self.material;
        if self.size > MAX_TEXT {
            found.unread.push(too_large(&self.name, self.size as u64));
        }
        if found.findings.len() > MAX_FINDINGS {
            found.findings.truncate(MAX_FINDINGS);
            // A finding, because the names of unread files can be dropped later.
            found.findings.push(Finding {
                severity: Severity::Medium,
                path: None,
                line: None,
                text: format!(
                    "More than {MAX_FINDINGS} files of {} have hidden characters. The others \
                     aren't listed.",
                    self.name
                ),
            });
        }
        found
    }
}

/// Collects what differs between two versions of a crate.
fn compare(name: &str, new: Files, old: Option<Files>) -> Result<Material> {
    let note = match &old {
        Some(old) => format!("changes since {}", old.version),
        None => "a new dependency".into(),
    };
    let mut found = Collected {
        name: name.into(),
        material: Material {
            names: vec![format!("{name} ({note})")],
            ..Material::default()
        },
        size: 0,
    };
    let in_crate = |path: &str| text::name(&format!("{name}: {path}"));
    let difference = |path, note, old: Option<&str>, new: Option<&str>| {
        let mut file = Material::default();
        file.add_text(path, Group::Package, note, old, new)?;
        Ok::<_, Error>(file)
    };
    for (path, reason) in &new.odd {
        let path = in_crate(path);
        found.unread(format!("{path} ({reason})"));
    }
    let mut old = old.map(|old| old.files).unwrap_or_default();
    for (path, new) in &new.files {
        let old = old.remove(path);
        let same = old.as_ref() == Some(new);
        let path = in_crate(path);
        if new.len() as u64 > MAX_FILE {
            found.unread(too_large(&path, new.len() as u64));
            continue;
        }
        let Some(new) = text::decode(new) else {
            // Also if it is unchanged, because nobody has read it before either.
            found.unread(format!("{path} (not text)"));
            continue;
        };
        if same {
            continue;
        }
        // Without a huge old version, all of the new one is read.
        let old = old.filter(|old| old.len() as u64 <= MAX_FILE);
        let old = old.and_then(|old| text::decode(&old));
        found.add(difference(path, note.clone(), old.as_deref(), Some(&new))?);
    }
    for (path, old) in &old {
        let path = in_crate(path);
        if old.len() as u64 > MAX_FILE {
            found.unread(too_large(&path, old.len() as u64));
            continue;
        }
        // The new version doesn't have it, so only text can tell something.
        if let Some(old) = text::decode(old) {
            let note = format!("{note}, deleted");
            found.add(difference(path, note, Some(&old), None)?);
        }
    }
    Ok(found.finish())
}

enum Problem {
    /// The archive isn't the one that the lock file means.
    Checksum,
    Unreadable(String),
    /// The review itself doesn't work.
    Other(Error),
}

impl From<reqwest::Error> for Problem {
    fn from(_: reqwest::Error) -> Self {
        Self::Unreadable("the download failed".into())
    }
}

async fn files(
    client: &reqwest::Client,
    url: &str,
    package: &Package,
) -> std::result::Result<Files, Problem> {
    unpack(&download(client, url, package).await?, package)
}

async fn read(
    client: &reqwest::Client,
    url: &str,
    name: &str,
    package: &Package,
    before: Option<&Package>,
) -> std::result::Result<Material, Problem> {
    let new = files(client, url, package).await?;
    let old = match before {
        // Without the old version, all of the new one is read.
        Some(before) => files(client, url, before).await.ok(),
        None => None,
    };
    compare(name, new, old).map_err(Problem::Other)
}

async fn download(
    client: &reqwest::Client,
    url: &str,
    package: &Package,
) -> std::result::Result<Vec<u8>, Problem> {
    let encode = |text: &str| crate::forge::encode_path(text, false);
    let (name, version) = (encode(&package.name), encode(&package.version));
    let url = format!("{url}/{name}/{name}-{version}.crate");
    let config = RetryConfig {
        max_retries: 3,
        ..RetryConfig::default()
    };
    let resp = retry_request_with_config("crates.io", &config, || client.get(&url).send())
        .await
        .map_err(|_| Problem::Unreadable("the download failed".into()))?;
    // crates.io answers 403 for what it doesn't have.
    if matches!(resp.status().as_u16(), 403 | 404 | 410) {
        return Err(Problem::Unreadable("not on crates.io".into()));
    }
    let mut chunks = resp.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.chunk().await? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_DOWNLOAD {
            return Err(Problem::Unreadable("the archive is too large".into()));
        }
    }
    let sum: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if sum != package.checksum {
        return Err(Problem::Checksum);
    }
    Ok(bytes)
}

/// The files of an archive, and what in it isn't an ordinary file.
fn unpack(archive: &[u8], package: &Package) -> std::result::Result<Files, Problem> {
    let broken = |_: std::io::Error| Problem::Unreadable("a broken or too large archive".into());
    // Like cargo, which ignores what follows the first gzip stream.
    let limited = flate2::read::GzDecoder::new(archive).take(MAX_UNPACKED);
    let folder = format!("{}-{}/", package.name, package.version);
    let mut files = BTreeMap::new();
    let mut names = BTreeSet::new();
    let mut odd = Vec::new();
    let mut archive = tar::Archive::new(limited);
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        let path = entry.path_bytes();
        if let Some((start, _)) = path.split_at_checked(MAX_PATH) {
            let path = String::from_utf8_lossy(start) + "…";
            odd.push((path.into_owned(), "the path is too long"));
            continue;
        }
        // Different names can mean the same file when cargo unpacks them.
        let path = String::from_utf8_lossy(&path);
        let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
        let path = parts.collect::<Vec<_>>().join("/");
        if path.split(['/', '\\']).any(|part| part == "..") || path.contains('\\') {
            odd.push((path, "an unusual path"));
            continue;
        }
        let Some(path) = path.strip_prefix(&folder).map(String::from) else {
            odd.push((path, "outside the folder of the crate"));
            continue;
        };
        if !kind.is_file() {
            odd.push((path, "not an ordinary file"));
            continue;
        }
        let mut content = Vec::new();
        entry.read_to_end(&mut content).map_err(broken)?;
        // Some systems don't tell upper and lower case apart.
        if !names.insert(path.to_lowercase()) {
            odd.push((path.clone(), "twice in the archive"));
        }
        files.insert(path, content);
    }
    // The limit can fall between two files, which looks like the end.
    if archive.into_inner().limit() == 0 {
        return Err(broken(std::io::ErrorKind::FileTooLarge.into()));
    }
    Ok(Files {
        files,
        odd,
        version: package.version.clone(),
    })
}

#[cfg(test)]
mod tests;
