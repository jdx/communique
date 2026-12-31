//! `version = "cargo"` and `version = "tag"`: the next version, without a script.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use semver::{Version, VersionReq};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::crates::{Cargo, Package};
use super::repo::Worktree;
use super::settings::reader::Source;
use super::{Context, VersionRule, start};
use crate::changelog::{self, Bump};
use crate::error::{Error, Result};

const MANIFEST: &str = "Cargo.toml";
const LOCK: &str = "Cargo.lock";

static JSON_VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""version"\s*:\s*"([^"]*)""#).unwrap());

/// Set the next version in a checkout and write its changelog. Returns the version and
/// the new section of the changelog, or nothing if no commit calls for a release.
pub fn set(
    ctx: &Context,
    worktree: &Worktree<'_>,
    rule: VersionRule,
) -> Result<Option<(String, String)>> {
    let root = worktree.path();
    let set = match rule {
        VersionRule::Cargo => set_crates(ctx, worktree)?,
        VersionRule::Tag => after_tag(ctx, worktree)?,
    };
    let Some((current, next)) = set else {
        return Ok(None);
    };
    for file in &ctx.config.version_files {
        write_file(root, file, &current, &next)?;
    }
    let next_tag = ctx.config.tag_for(&next);
    // Only the remote knows what the last release is.
    let tag = ctx.config.tag_for(&current);
    let written = changelog::write(root, &next_tag, Some(&tag), ctx.links.as_ref())?;
    for note in written.preview.iter().flat_map(|p| p.notes(false)) {
        eprintln!("{note}");
    }
    Ok(Some((next, written.section)))
}

/// Set the next version of all crates. Returns the one before and the new one.
fn set_crates(ctx: &Context, worktree: &Worktree<'_>) -> Result<Option<(String, String)>> {
    let root = worktree.path();
    let lock = root.join(LOCK);
    // Cargo makes one if it is missing.
    let has_lock = lock.exists();
    let cargo = Cargo::new(root.to_path_buf());
    let crates = Crates::read(root, &cargo)?;
    let current = finished(&crates.version)?;

    let tag = ctx.config.tag_for(&crates.version);
    let Some(released) = ctx.repo.remote_tag(&tag)? else {
        return Err(Error::Git(format!(
            "{MANIFEST} has version {current}, but there is no tag {tag}. `version = \"cargo\"` \
             counts the commits since that release, so make the first one by hand"
        )));
    };
    let head = worktree.head()?;
    if !ctx.repo.is_ancestor(&released, &head)? {
        return Err(Error::Git(format!(
            "{MANIFEST} has version {current}, but {tag} isn't in the history of {}",
            super::short(&head)
        )));
    }
    check_local_tag(root, &tag, &released)?;

    // A commit can also delete a file that only the last release had.
    let mut files = files(&crates.root, &cargo, &crates.packages)?;
    let before = ctx.repo.worktree(&released)?;
    let before = before.path().canonicalize()?;
    let cargo_before = Cargo::new(before.clone());
    // That release may have been made in another way, so its versions don't matter.
    let mut packages = packages(&cargo_before)?;
    packages.retain(|p| p.is_public() || p.version == crates.version);
    files.extend(self::files(&before, &cargo_before, &packages)?);
    let is_ours = |_: &str, changed: &[String]| changed.iter().any(|file| files.contains(file));
    let Some(bump) = changelog::bump(root, &released, false, is_ours)? else {
        return Ok(None);
    };

    let next = after(&current, bump);
    crates.write(&current, &next)?;
    if has_lock {
        cargo.update_lock()?;
    } else if lock.exists() {
        std::fs::remove_file(&lock)?;
    }
    Ok(Some((crates.version, next.to_string())))
}

/// The last release and the version after it, by the types of the commits.
fn after_tag(ctx: &Context, worktree: &Worktree<'_>) -> Result<Option<(String, String)>> {
    let Some((tag, released)) = start::last_tag(ctx)? else {
        return Err(Error::Git(format!(
            "there is no release in {} yet. `version = \"tag\"` counts the commits since the \
             last one, so make the first one by hand",
            ctx.base
        )));
    };
    let current = ctx.config.version_of_tag(&tag).unwrap_or_default();
    let version = finished(current)?;
    check_local_tag(worktree.path(), &tag, &released)?;
    let counts = |message: &str, _: &[String]| changelog::is_for_users(message);
    let bump = changelog::bump(worktree.path(), &released, true, counts)?;
    Ok(bump.map(|bump| (current.to_string(), after(&version, bump).to_string())))
}

fn finished(version: &str) -> Result<Version> {
    let parsed = Version::parse(version)
        .map_err(|err| Error::Parse(format!("the last version, {version}: {err}")))?;
    if !parsed.pre.is_empty() || !parsed.build.is_empty() {
        return Err(Error::Config(format!(
            "`release.version` only works after a finished version, not after {version}. Use \
             `version_command` or --version-command for this release"
        )));
    }
    Ok(parsed)
}

/// The changelog is made from the tag here.
fn check_local_tag(root: &Path, tag: &str, released: &str) -> Result<()> {
    if crate::git::verify_ref(root, &format!("refs/tags/{tag}"))? != released {
        return Err(Error::Git(format!(
            "the tag {tag} is on another commit here than on the remote. Delete the one here with \
             `git tag -d {tag}`"
        )));
    }
    Ok(())
}

/// The crates of a repository that have the version of its releases.
struct Crates {
    root: PathBuf,
    version: String,
    packages: Vec<Package>,
    /// The manifests of the whole workspace, which can depend on them.
    manifests: Vec<PathBuf>,
}

impl Crates {
    fn read(root: &Path, cargo: &Cargo) -> Result<Self> {
        let root = root.canonicalize()?;
        let packages = packages(cargo)?;
        let top = root.join(MANIFEST);
        let mut manifests: Vec<_> = packages.iter().map(|p| p.manifest_path.clone()).collect();
        if !manifests.contains(&top) {
            manifests.push(top.clone());
        }
        let shared = shared_version(&read(&top)?)?;
        let version = match (&shared, &packages[..]) {
            (Some(version), _) => version.clone(),
            (None, [package]) if package.manifest_path == top => package.version.clone(),
            (None, [_]) => {
                return Err(Error::Config(format!(
                    "`version = \"cargo\"` needs a package in the {MANIFEST} at the top of the \
                     repository"
                )));
            }
            (None, _) => {
                return Err(Error::Config(format!(
                    "`version = \"cargo\"` needs one version for all crates of a workspace. Set it \
                     under [workspace.package] in {MANIFEST}, and write `version.workspace = true` \
                     in the crates. Or use `version_command` instead"
                )));
            }
        };
        let (ours, others): (Vec<_>, Vec<_>) =
            packages.into_iter().partition(|p| p.version == version);
        let others: Vec<_> = others.iter().filter(|p| p.is_public()).collect();
        if !others.is_empty() || ours.is_empty() {
            let others: Vec<_> = others
                .iter()
                .map(|p| format!("{} {}", p.name, p.version))
                .collect();
            return Err(Error::Config(format!(
                "`version = \"cargo\"` gives all crates the version under [workspace.package], \
                 which is {version}. These have another one: {}. Write `version.workspace = true` \
                 or `publish = false` there, or use `version_command` instead",
                others.join(", ")
            )));
        }
        Ok(Self {
            root,
            version,
            packages: ours,
            manifests,
        })
    }

    /// Set the version, also where one of the crates needs another.
    fn write(&self, current: &Version, next: &Version) -> Result<()> {
        let folders = self
            .packages
            .iter()
            .filter_map(|p| p.manifest_path.parent());
        let folders: HashSet<_> = folders.collect();
        let mut has_version = false;
        for path in &self.manifests {
            let mut source = read(path)?;
            let mut edits = Vec::new();
            {
                let manifest = source.parse()?;
                let manifest = manifest.get_ref();
                let is_ours = self.packages.iter().any(|p| p.manifest_path == *path);
                if is_ours || *path == self.root.join(MANIFEST) {
                    let places = version_places(manifest);
                    let places = places.filter(|(_, old)| *old == self.version);
                    edits.extend(places.map(|(place, _)| (place, next.to_string())));
                    has_version |= !edits.is_empty();
                }
                for (place, name, folder, old) in requirements(manifest) {
                    // Another one can have the same name.
                    let folder = path.parent().unwrap_or(&self.root).join(folder);
                    let folder = folder.canonicalize().unwrap_or(folder);
                    if !folders.contains(folder.as_path()) {
                        continue;
                    }
                    let new = requirement(old, current, next).ok_or_else(|| {
                        source.error(
                            &place,
                            format!("{name} {next} doesn't fit this requirement"),
                            "communique only changes simple ones, such as \"1.2.3\" or \"=1.2.3\"",
                        )
                    })?;
                    if new != old {
                        edits.push((place, new));
                    }
                }
            }
            edits.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
            for (place, new) in edits {
                source.text.replace_range(place, &format!("\"{new}\""));
            }
            std::fs::write(path, source.text)?;
        }
        if !has_version {
            return Err(Error::Config(format!(
                "found no version under [package] or [workspace.package] in {MANIFEST}"
            )));
        }
        Ok(())
    }
}

fn packages(cargo: &Cargo) -> Result<Vec<Package>> {
    let mut packages = cargo.packages()?;
    for package in &mut packages {
        package.manifest_path = package.manifest_path.canonicalize()?;
    }
    Ok(packages)
}

/// All files that the packages contain, from the top of the repository.
fn files(root: &Path, cargo: &Cargo, packages: &[Package]) -> Result<HashSet<String>> {
    // It can have the version and the dependencies of the others.
    let mut files = HashSet::from([MANIFEST.to_string()]);
    for package in packages {
        let folder = package.manifest_path.parent().unwrap_or(root);
        // Cargo puts these at the top of the crate, wherever they are.
        for file in package.named_files() {
            if let Ok(file) = folder.join(file).canonicalize()
                && let Ok(file) = file.strip_prefix(root)
            {
                files.insert(file.to_string_lossy().replace('\\', "/"));
            }
        }
        let folder = folder.strip_prefix(root).unwrap_or(folder);
        let folder = folder.to_string_lossy().replace('\\', "/");
        for file in cargo.files(package)? {
            files.insert(match file.as_str() {
                // A workspace has only one.
                LOCK => file,
                _ if folder.is_empty() => file,
                _ => format!("{folder}/{file}"),
            });
        }
    }
    Ok(files)
}

fn read(path: &Path) -> Result<Source> {
    Ok(Source {
        path: path.display().to_string(),
        text: xx::file::read_to_string(path)?,
    })
}

/// The next version by cargo's rules: before 1.0.0, a breaking change raises the second
/// number and a feature the third one. In 0.0.x every release may break something.
fn after(current: &Version, bump: Bump) -> Version {
    let Version {
        major,
        minor,
        patch,
        ..
    } = *current;
    match (major, minor, bump) {
        (0, 0, _) => Version::new(0, 0, patch + 1),
        (0, _, Bump::Breaking) => Version::new(0, minor + 1, 0),
        (0, ..) | (_, _, Bump::Fix) => Version::new(major, minor, patch + 1),
        (_, _, Bump::Feature) => Version::new(major, minor + 1, 0),
        (_, _, Bump::Breaking) => Version::new(major + 1, 0, 0),
    }
}

/// The version that the crates of a workspace share.
fn shared_version(manifest: &Source) -> Result<Option<String>> {
    let manifest = manifest.parse()?;
    let shared = table(manifest.get_ref(), &["workspace", "package"]);
    let version = shared.and_then(|package| package.get("version")?.get_ref().as_str());
    Ok(version.map(String::from))
}

/// Where the version of a package or a workspace is, with its quotes.
fn version_places<'a>(manifest: &'a DeTable<'_>) -> impl Iterator<Item = (Range<usize>, &'a str)> {
    let tables: [&[&str]; 2] = [&["package"], &["workspace", "package"]];
    tables.into_iter().filter_map(|path| {
        let version = table(manifest, path)?.get("version")?;
        // `version.workspace = true` is no text.
        Some((version.span(), version.get_ref().as_str()?))
    })
}

fn table<'a, 'b>(table: &'a DeTable<'b>, path: &[&str]) -> Option<&'a DeTable<'b>> {
    path.iter()
        .try_fold(table, |table, key| table.get(*key)?.get_ref().as_table())
}

/// The versions that a manifest needs of crates in the same repository: where each is,
/// the name and the folder of the crate, and the requirement.
fn requirements<'a>(manifest: &'a DeTable<'_>) -> Vec<(Range<usize>, &'a str, &'a str, &'a str)> {
    let mut parents = vec![manifest];
    parents.extend(table(manifest, &["workspace"]));
    if let Some(targets) = table(manifest, &["target"]) {
        parents.extend(targets.values().filter_map(|t| t.get_ref().as_table()));
    }
    let kinds = ["dependencies", "dev-dependencies", "build-dependencies"];
    let tables = parents
        .into_iter()
        .flat_map(|parent| kinds.map(|kind| table(parent, &[kind])));
    let mut found = Vec::new();
    for (key, value) in tables.flatten().flatten() {
        let text = |key: &str| -> Option<(&'a Spanned<DeValue<'_>>, &'a str)> {
            let value = value.get_ref().as_table()?.get(key)?;
            Some((value, value.get_ref().as_str()?))
        };
        if let (Some((_, path)), Some((value, version))) = (text("path"), text("version")) {
            let name = text("package").map_or(key.get_ref().as_ref(), |(_, name)| name);
            found.push((value.span(), name, path, version));
        }
    }
    found
}

/// The requirement after a release, as exact as before.
fn requirement(old: &str, current: &Version, next: &Version) -> Option<String> {
    let numbers = old.trim_start_matches(['=', '^', '~', ' ']);
    let parts = numbers.split('.').count();
    let cut = |v: &Version| {
        let all = [v.major, v.minor, v.patch].map(|n| n.to_string());
        all[..parts.min(3)].join(".")
    };
    if numbers == cut(current) {
        let operator = &old[..old.len() - numbers.len()];
        return Some(format!("{operator}{}", cut(next)));
    }
    let fits = VersionReq::parse(old).is_ok_and(|old| old.matches(next));
    fits.then(|| old.to_string())
}

/// Replace the version in one of `release.version_files`.
fn write_file(root: &Path, file: &str, current: &str, next: &str) -> Result<()> {
    let wrong = |what: String| Error::Config(format!("release.version_files: {file} {what}"));
    let path = root.join(file);
    let is_inside = path.canonicalize().ok().zip(root.canonicalize().ok());
    if !is_inside.is_some_and(|(path, root)| path.starts_with(root)) {
        return Err(wrong("isn't in the repository".into()));
    }
    let text = xx::file::read_to_string(&path)?;
    let new = if path.extension().is_some_and(|e| e == "json") {
        json_with_version(&text, current, next)
    } else {
        (text.trim() == current).then(|| text.replacen(current, next, 1))
    };
    let new = new.ok_or_else(|| {
        wrong(format!(
            "doesn't have the version {current}. It has to be a JSON file with `version` at its \
             top, such as package.json, or a file with nothing but the version. For others, use \
             `after_version`"
        ))
    })?;
    std::fs::write(path, new)?;
    Ok(())
}

/// Change the version at the top of a JSON file and nothing else. npm's lock file has it
/// a second time.
fn json_with_version(text: &str, current: &str, next: &str) -> Option<String> {
    let mut wanted: serde_json::Value = serde_json::from_str(text).ok()?;
    let set = |place: Option<&mut serde_json::Value>| {
        let place = place.filter(|version| **version == current);
        place.map(|version| *version = next.into()).is_some()
    };
    if !set(wanted.get_mut("version")) {
        return None;
    }
    set(wanted.pointer_mut("/packages//version"));
    // Something else can have the same version, so the result decides which ones to change.
    let places = JSON_VERSION.captures_iter(text).filter_map(|c| c.get(1));
    let places: Vec<_> = places.filter(|m| m.as_str() == current).collect();
    let with = |places: &[&regex::Match<'_>]| {
        let mut new = text.to_string();
        for place in places.iter().rev() {
            new.replace_range(place.range(), next);
        }
        let is_right = serde_json::from_str(&new).is_ok_and(|new: serde_json::Value| new == wanted);
        is_right.then_some(new)
    };
    (0..places.len()).find_map(|i| {
        let rest = i + 1..places.len();
        with(&[&places[i]]).or_else(|| {
            let mut pairs = rest.map(|j| with(&[&places[i], &places[j]]));
            pairs.find_map(|new| new)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_follow_cargos_rules() {
        for (current, fix, feature, breaking) in [
            ("1.2.3", "1.2.4", "1.3.0", "2.0.0"),
            ("0.2.3", "0.2.4", "0.2.4", "0.3.0"),
            ("0.0.3", "0.0.4", "0.0.4", "0.0.4"),
        ] {
            let current = Version::parse(current).unwrap();
            let next = |bump| after(&current, bump).to_string();
            assert_eq!(next(Bump::Fix), fix);
            assert_eq!(next(Bump::Feature), feature);
            assert_eq!(next(Bump::Breaking), breaking);
        }
    }

    #[test]
    fn requirements_stay_as_exact_as_they_were() {
        let version = |v| Version::parse(v).unwrap();
        for (old, next, new) in [
            ("1.2.3", "1.3.0", Some("1.3.0")),
            ("=1.2.3", "1.3.0", Some("=1.3.0")),
            ("^1.2", "1.3.0", Some("^1.3")),
            ("1", "1.3.0", Some("1")),
            ("1", "2.0.0", Some("2")),
            ("1.0.0", "1.3.0", Some("1.0.0")),
            (">=1, <3", "2.0.0", Some(">=1, <3")),
            ("1.0.0", "2.0.0", None),
            (">=1, <2", "2.0.0", None),
        ] {
            let result = requirement(old, &version("1.2.3"), &version(next));
            assert_eq!(result.as_deref(), new, "{old} for {next}");
        }
    }

    #[test]
    fn only_the_version_at_the_top_of_a_json_file_changes() {
        let package = r#"{
  "engines": { "version": "1.0.0" },
  "version" : "1.0.0",
  "dependencies": { "x": "1.0.0" }
}
"#;
        let new = json_with_version(package, "1.0.0", "1.1.0").unwrap();
        let expected = package.replace(r#""version" : "1.0.0""#, r#""version" : "1.1.0""#);
        assert_eq!(new, expected);

        let lock = r#"{"name": "a", "version": "1.0.0", "packages": {
  "": {"version": "1.0.0"}, "node_modules/x": {"version": "1.0.0"}}}"#;
        let new = json_with_version(lock, "1.0.0", "1.1.0").unwrap();
        assert_eq!(new, lock.replacen("1.0.0", "1.1.0", 2));

        assert!(json_with_version(package, "1.0.1", "1.1.0").is_none());
        assert!(json_with_version("[]", "1.0.0", "1.1.0").is_none());
    }
}
