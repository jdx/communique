//! `version = "cargo"`: the next version of a crate, without a script.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use semver::Version;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::Context;
use super::crates::{Cargo, Package};
use super::repo::Worktree;
use super::settings::reader::Source;
use crate::changelog::{self, Bump};
use crate::error::{Error, Result};

const MANIFEST: &str = "Cargo.toml";
const LOCK: &str = "Cargo.lock";

/// Set the next version in a checkout and write its changelog. Returns the version and
/// the new section of the changelog, or nothing if no commit changed the crate.
pub fn set(ctx: &Context, worktree: &Worktree<'_>) -> Result<Option<(String, String)>> {
    let root = worktree.path();
    let lock = root.join(LOCK);
    // Cargo makes one if it is missing.
    let has_lock = lock.exists();
    let cargo = Cargo::new(root.to_path_buf());
    let package = only_package(root, cargo.packages()?)?;
    let current = Version::parse(&package.version)
        .map_err(|err| Error::Parse(format!("version {} of the crate: {err}", package.version)))?;
    if !current.pre.is_empty() || !current.build.is_empty() {
        return Err(Error::Config(format!(
            "`version = \"cargo\"` only works after a finished version, not after {current}. Use \
             `version_command` or --version-command for this release"
        )));
    }

    let tag = ctx.config.tag_for(&package.version);
    let head = worktree.head()?;
    let Some(released) = ctx.repo.remote_tag(&tag)? else {
        return Err(Error::Git(format!(
            "{MANIFEST} has version {current}, but there is no tag {tag}. `version = \"cargo\"` \
             counts the commits since that release, so make the first one by hand"
        )));
    };
    if !ctx.repo.is_ancestor(&released, &head)? {
        return Err(Error::Git(format!(
            "{MANIFEST} has version {current}, but {tag} isn't in the history of {}",
            super::short(&head)
        )));
    }

    // The changelog is made from the tag here.
    if crate::git::verify_ref(root, &format!("refs/tags/{tag}"))? != released {
        return Err(Error::Git(format!(
            "the tag {tag} is on another commit here than on the remote. Delete the one here with \
             `git tag -d {tag}`"
        )));
    }

    // A commit can also delete a file that only the last release had.
    let mut files: HashSet<String> = cargo.files()?.into_iter().collect();
    let before = ctx.repo.worktree(&released)?;
    files.extend(Cargo::new(before.path().to_path_buf()).files()?);
    let Some(bump) = changelog::bump(root, &released, |file| files.contains(file))? else {
        return Ok(None);
    };

    let next = after(&current, bump).to_string();
    write_manifest(&root.join(MANIFEST), &next)?;
    if has_lock {
        cargo.update_lock()?;
    } else if lock.exists() {
        std::fs::remove_file(&lock)?;
    }
    let next_tag = ctx.config.tag_for(&next);
    // Only the remote knows what the last release is.
    let written = changelog::write(root, &next_tag, Some(&tag), ctx.links.as_ref())?;
    for note in written.preview.iter().flat_map(|p| p.notes(false)) {
        eprintln!("{note}");
    }
    Ok(Some((next, written.section)))
}

fn only_package(root: &Path, mut packages: Vec<Package>) -> Result<Package> {
    let package = packages.pop();
    if !packages.is_empty() {
        return Err(Error::Config(
            "`version = \"cargo\"` doesn't work in a workspace with several packages yet. Use \
             `version_command` instead"
                .into(),
        ));
    }
    let is_here = |p: &Package| {
        let folder = p.manifest_path.parent().and_then(|p| p.canonicalize().ok());
        folder.is_some() && folder == root.canonicalize().ok()
    };
    package.filter(is_here).ok_or_else(|| {
        Error::Config(format!(
            "`version = \"cargo\"` needs a package in the {MANIFEST} at the top of the repository"
        ))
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

/// Replace the version and nothing else, so that comments and the order stay.
fn write_manifest(path: &Path, version: &str) -> Result<()> {
    let mut source = Source {
        path: path.display().to_string(),
        text: xx::file::read_to_string(path)?,
    };
    let place = version_place(source.parse()?.get_ref()).ok_or_else(|| {
        Error::Config(format!(
            "found no version under [package] or [workspace.package] in {MANIFEST}"
        ))
    })?;
    source.text.replace_range(place, &format!("\"{version}\""));
    std::fs::write(path, source.text)?;
    Ok(())
}

/// Where the version is, with its quotes.
fn version_place(manifest: &DeTable<'_>) -> Option<Range<usize>> {
    let version = |table: &Spanned<DeValue<'_>>| {
        let version = table.get_ref().as_table()?.get("version")?;
        version.get_ref().as_str().map(|_| version.span())
    };
    manifest.get("package").and_then(version).or_else(|| {
        // `version.workspace = true`
        let workspace = manifest.get("workspace")?.get_ref().as_table()?;
        version(workspace.get("package")?)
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
    fn only_the_version_of_the_package_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MANIFEST);
        for (before, after) in [
            (
                "[dependencies]\na = { version = \"1.0.0\" }\n\n[package]\nname = \"b\"\nversion   = '1.0.0' # x\n",
                "[dependencies]\na = { version = \"1.0.0\" }\n\n[package]\nname = \"b\"\nversion   = \"1.1.0\" # x\n",
            ),
            (
                "[package]\nversion.workspace = true\n[workspace.package]\nversion = \"1.0.0\"\n",
                "[package]\nversion.workspace = true\n[workspace.package]\nversion = \"1.1.0\"\n",
            ),
        ] {
            std::fs::write(&path, before).unwrap();
            write_manifest(&path, "1.1.0").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), after);
        }
        std::fs::write(&path, "[package]\nname = \"b\"\n").unwrap();
        assert!(write_manifest(&path, "1.1.0").is_err());
    }
}
