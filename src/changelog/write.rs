//! Writes the section of a new release into `CHANGELOG.md`.

use std::collections::BTreeSet;
use std::path::Path;

use super::files::{self, CHANGELOG};
use super::history::{self, git};
use super::preview::{Preview, preview};
use crate::error::{Error, Result};
use crate::forge::Repo;
use crate::generate::{find_version_header, read_changelog_entry_at};

#[derive(Debug)]
pub struct Written {
    pub version: String,
    /// The section as it is in the changelog.
    pub section: String,
    /// What it was made from, or nothing if it was there already.
    pub preview: Option<Preview>,
    /// The files with entries that aren't needed any more.
    pub deleted: Vec<String>,
}

/// `version` can be the tag of the release too. `from` is the release before it, and is
/// looked up if it isn't given.
pub fn write(
    root: &Path,
    version: &str,
    from: Option<&str>,
    repo: Option<&Repo>,
) -> Result<Written> {
    history::full_history(root)?;
    let given = version.strip_prefix("refs/tags/").unwrap_or(version);
    let Some(version) = history::version(given) else {
        return Err(Error::Config(format!(
            "`{given}` isn't a finished version such as 1.2.3 or a tag such as v1.2.3"
        )));
    };
    let path = root.join(CHANGELOG);
    if let Some(section) = read_changelog_entry_at(&path, version) {
        return Ok(Written {
            version: version.into(),
            section: section + "\n",
            preview: None,
            deleted: Vec::new(),
        });
    }

    // Nobody could get back what isn't committed, and the release wouldn't know it either.
    // Git doesn't name the files that it ignores, so look for those too.
    let files = files::on_disk(root)?;
    // What is staged can differ from the file, and would be lost too.
    let mut args = vec!["diff", "--name-only", "--no-renames", "-z", "HEAD"];
    args.extend(["--", files::DIR]);
    let mut changed = git(root, &args, None)?;
    args.insert(1, "--cached");
    changed += &git(root, &args, None)?;
    let mut changed: BTreeSet<&str> = changed.split('\0').filter(|p| files::is_file(p)).collect();
    let committed = files::names(root, "HEAD")?;
    let new = files.iter().map(|file| file.path.as_str());
    changed.extend(new.filter(|path| !committed.iter().any(|name| name == path)));
    if !changed.is_empty() {
        let changed: Vec<String> = changed.iter().map(|path| format!("`{path}`")).collect();
        return Err(Error::Config(format!(
            "commit or undo the changes of {} first, because this deletes the files that it uses",
            changed.join(", ")
        )));
    }
    let unreadable = files.iter().filter_map(|f| f.section.as_ref().err());
    let unreadable: Vec<&str> = unreadable.map(String::as_str).collect();
    if !unreadable.is_empty() {
        return Err(Error::Config(unreadable.join("\n")));
    }

    let from = from.map(|from| from.strip_prefix("refs/tags/").unwrap_or(from));
    let tag_like = |last: &str| {
        let prefix = last.strip_suffix(history::version(last)?)?;
        Some(format!("{prefix}{version}"))
    };
    let named = if given == version {
        from.and_then(tag_like)
    } else {
        Some(given.to_string())
    };
    // `from` can be an older one.
    let last = history::release_before(root, "HEAD", named.as_deref())?;
    let tag = named
        .or_else(|| tag_like(last.as_deref()?))
        .unwrap_or_else(|| format!("v{version}"));
    if history::is_tag(root, &tag) {
        return Err(Error::Config(format!("{tag} is released already")));
    }
    if let Some(last) = &last
        && let Some(old) = history::version(last)
        && history::numbers(version) <= history::numbers(old)
    {
        return Err(Error::Config(format!(
            "{version} doesn't come after {last}, the last release of this branch"
        )));
    }
    let mut preview = preview(root, None, from.or(last.as_deref()))?;
    preview.version = Some(version.into());
    preview.date = Some(crate::generate::today());
    preview.to = tag;
    let section = preview.markdown(repo);

    let old = match path.exists() {
        true => Some(xx::file::read_to_string(&path)?),
        false => None,
    };
    let text = old.as_deref().unwrap_or("# Changelog\n");
    // Newest first, below what isn't released.
    let (above, below) = text.split_at(find_version_header(text).unwrap_or(text.len()));
    let mut new = above.trim_end().to_string();
    if !new.is_empty() {
        new.push_str("\n\n");
    }
    new.push_str(&section);
    if !below.is_empty() {
        new.push('\n');
        new.push_str(below);
    }

    // A second run takes a section for a finished one, so it comes last.
    let mut deleted = Vec::new();
    let result = (|| {
        for file in files {
            if !preview.unused.contains(&file.path) {
                std::fs::remove_file(root.join(&file.path))
                    .map_err(|error| format!("can't delete `{}`: {error}", file.path))?;
                deleted.push(file.path);
            }
        }
        std::fs::write(&path, new).map_err(|error| format!("can't write `{CHANGELOG}`: {error}"))
    })();
    if let Err(error) = result {
        // It can have written a part.
        let is_same = || std::fs::read_to_string(&path).ok() == old;
        if !is_same() {
            let _ = match &old {
                Some(old) => std::fs::write(&path, old),
                None => std::fs::remove_file(&path),
            };
        }
        let mut args = vec!["restore", "--source=HEAD", "--worktree", "--"];
        args.extend(deleted.iter().map(String::as_str));
        let is_restored = deleted.is_empty() || git(root, &args, None).is_ok();
        return Err(Error::Config(if is_same() && is_restored {
            format!("{error}. Nothing changed")
        } else {
            format!("{error}. Not everything could be restored, so look at `git status`")
        }));
    }
    // Git doesn't have empty directories. This fails if something is left.
    let _ = std::fs::remove_dir(root.join(files::DIR));
    Ok(Written {
        version: version.into(),
        section,
        preview: Some(preview),
        deleted,
    })
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;
