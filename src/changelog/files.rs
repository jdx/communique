//! Entries in files, for corrections after the merge and for projects whose commits
//! don't have the descriptions of their pull requests.
//!
//! `changes/123.md` replaces the entries of #123. Any other name adds entries.

use std::collections::HashSet;
use std::path::Path;

use super::entry::{self, Entry, Section};
use super::history::{self, Commit, git};
use super::{Change, preview};
use crate::error::{Error, Result};

pub const DIR: &str = "changes/";

#[derive(Debug)]
pub struct File {
    pub path: String,
    /// The pull request whose entries it replaces.
    pub number: Option<u64>,
    /// The error says what is wrong, and names the file.
    pub section: std::result::Result<Section, String>,
    /// The commit of the release deleted it, so nobody has to do anything about it.
    pub is_deleted: bool,
}

impl File {
    fn new(path: &str, text: &str) -> Self {
        let number = number(path);
        let section = match entry::parse_file(text) {
            Ok(section) if number.is_none() && (section.none || !section.part_of.is_empty()) => {
                Err("`None` and `Part of` are only possible in a file that is named after a pull request, such as `changes/123.md`.".into())
            }
            Ok(section) => Ok(section),
            Err(problems) => Err(problems.join(" ")),
        };
        Self {
            path: path.into(),
            number,
            section: section.map_err(|problem| format!("`{path}` can't be read: {problem}")),
            is_deleted: false,
        }
    }
}

fn number(path: &str) -> Option<u64> {
    let name = path.strip_prefix(DIR)?.strip_suffix(".md")?;
    let digits = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| name.parse().ok()).flatten()
}

/// Whether a path is a file with entries. A README can explain the directory.
pub fn is_file(path: &str) -> bool {
    path.strip_prefix(DIR).is_some_and(|name| {
        !name.contains('/') && name.ends_with(".md") && !name.eq_ignore_ascii_case("README.md")
    })
}

/// The files as they are on disk, with what isn't committed yet.
pub fn on_disk(root: &Path) -> Result<Vec<File>> {
    let entries = match std::fs::read_dir(root.join(DIR)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = format!("{DIR}{}", entry.file_name().to_string_lossy());
        if is_file(&path) && entry.file_type()?.is_file() {
            files.push(File::new(&path, &xx::file::read_to_string(entry.path())?));
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// The names of the files in a commit.
pub fn names(root: &Path, commit: &str) -> Result<Vec<String>> {
    let names = git(root, &["ls-tree", "-z", "--name-only", commit, DIR], None)?;
    Ok(names
        .split('\0')
        .filter(|path| is_file(path))
        .map(String::from)
        .collect())
}

pub fn read(root: &Path, commit: &str, path: &str) -> Result<File> {
    let text = git(root, &["show", &format!("{commit}:{path}")], None)?;
    Ok(File::new(path, &text))
}

pub fn in_commit(root: &Path, commit: &str) -> Result<Vec<File>> {
    names(root, commit)?
        .iter()
        .map(|path| read(root, commit, path))
        .collect()
}

/// The files of a release. Its commit can delete the ones that it used.
pub fn in_release(root: &Path, commit: &str) -> Result<Vec<File>> {
    let mut files = in_commit(root, commit)?;
    if let Ok(parent) = crate::git::verify_ref(root, &format!("{commit}^1")) {
        let kept: HashSet<String> = files.iter().map(|file| file.path.clone()).collect();
        for path in names(root, &parent)? {
            if !kept.contains(&path) {
                files.push(File {
                    is_deleted: true,
                    ..read(root, &parent, &path)?
                });
            }
        }
    }
    Ok(files)
}

/// A file from the time it was added until it was deleted.
#[derive(Debug)]
pub struct Past {
    pub path: String,
    pub added_in: String,
    /// The commit with its last content.
    pub last: String,
}

impl Past {
    pub fn number(&self) -> Option<u64> {
        number(&self.path)
    }

    /// Its content in the first release that had it. An edit after that came too late.
    pub fn read(&self, root: &Path) -> Result<File> {
        if self.last != self.added_in
            && let Some(release) = history::first_release(root, &self.added_in)?
        {
            // The name can belong to another file later, so only the same one counts.
            let released = past(root, &format!("{release}\n"))?;
            let is_same = |file: &&Self| file.path == self.path && file.added_in == self.added_in;
            if let Some(file) = released.iter().find(is_same) {
                return read(root, &file.last, &file.path);
            }
        }
        read(root, &self.last, &self.path)
    }
}

/// All files that some commits ever had, the newest first. It doesn't matter whether
/// they still exist, because a release deletes what it used.
pub fn past(root: &Path, revisions: &str) -> Result<Vec<Past>> {
    let mut past = Vec::new();
    let mut open: Vec<(String, String)> = Vec::new();
    for (sha, files) in history::touched(root, revisions, DIR)? {
        for (status, path) in files {
            if !is_file(&path) || status == 'D' {
                continue;
            }
            let known = open.iter().position(|(p, _)| *p == path);
            if status != 'A' {
                if known.is_none() {
                    open.push((path, sha.clone()));
                }
                continue;
            }
            let last = known.map_or_else(|| sha.clone(), |i| open.swap_remove(i).1);
            past.push(Past {
                path,
                added_in: sha.clone(),
                last,
            });
        }
    }
    Ok(past)
}

/// The entries of a released pull request, from its commit message and from files.
pub fn released_entries(root: &Path, number: u64, commit: &Commit) -> Result<Vec<Entry>> {
    let mut commits = HashSet::from([commit.sha.clone()]);
    if commit.is_merge {
        commits.extend(history::merged_commits(root, &commit.sha, None)?);
    }
    let mut corrected = None;
    let mut is_newest = true;
    let mut entries = Vec::new();
    // What a later release has doesn't belong to the announcement.
    let release = history::first_release(root, &commit.sha)?.unwrap_or_default();
    for past in past(root, &format!("{release}\n"))? {
        if past.number() == Some(number) {
            // If the newest one doesn't count, the message does, and not an older file.
            if std::mem::take(&mut is_newest)
                && let Ok(section) = past.read(root)?.section
                && !preview::is_undone(root, &release, &past.added_in)?
            {
                corrected = Some(section.entries);
            }
        } else if past.number().is_none()
            && commits.contains(&past.added_in)
            && let Ok(section) = past.read(root)?.section
        {
            entries.extend(section.entries);
        }
    }
    let own = corrected.or_else(|| {
        let section = entry::parse(&commit.message, entry::Source::Commit);
        Some(section.ok()??.entries)
    });
    entries.extend(own.into_iter().flatten());
    Ok(entries)
}

/// The files that a pull request adds or changes.
#[derive(Debug, Default)]
pub struct InPullRequest {
    /// The ones that belong to this pull request.
    pub own: Vec<File>,
    /// Corrections of others.
    pub others: Vec<File>,
}

impl InPullRequest {
    pub fn find(root: &Path, change: &Change, changed: &[String]) -> Result<Self> {
        let mut found = Self::default();
        let Some((base, head)) = &change.range else {
            return Ok(found);
        };
        if !changed.iter().any(|path| is_file(path)) {
            return Ok(found);
        }
        let old: HashSet<String> = names(root, base)?.into_iter().collect();
        for path in names(root, head)? {
            if !changed.contains(&path) {
                continue;
            }
            let file = read(root, head, &path)?;
            let own = match file.number {
                Some(number) => match change.number {
                    Some(own) => own == number,
                    // Before the pull request is known, a new file for one that isn't
                    // merged can only be its own.
                    None => {
                        !old.contains(&path)
                            && history::pull_request(root, &format!("{base}\n"), number)?.is_none()
                    }
                },
                None => !old.contains(&path),
            };
            if own {
                found.own.push(file);
            } else {
                found.others.push(file);
            }
        }
        // The one that replaces the description comes first, and the others add to it.
        found.own.sort_by_key(|file| file.number.is_none());
        Ok(found)
    }
}

/// The release that a file with a name of its own belongs to, by what `base` has.
pub fn released_in(root: &Path, base: &str, path: &str) -> Result<Option<String>> {
    let past = past(root, &format!("{base}\n"))?;
    match past.iter().find(|past| past.path == path) {
        Some(past) => history::first_release(root, &past.added_in),
        None => Ok(None),
    }
}

/// The files that already have the entries of a commit, instead of its message.
fn describing(root: &Path, commit: &Commit) -> Result<Vec<String>> {
    let mut commits = HashSet::from([commit.sha.clone()]);
    if commit.is_merge {
        commits.extend(history::merged_commits(root, &commit.sha, None)?);
    }
    let past = past(root, "HEAD\n")?;
    let files = on_disk(root)?.into_iter().filter(|file| {
        let added = past.iter().find(|past| past.path == file.path);
        file.number.is_none() && added.is_some_and(|past| commits.contains(&past.added_in))
    });
    Ok(files.map(|file| file.path).collect())
}

/// Why a file can't correct this pull request, if it's released.
pub fn already_released(root: &Path, number: u64) -> Result<Option<String>> {
    let Some(commit) = history::released_pull_request(root, number)? else {
        return Ok(None);
    };
    let release = history::first_release(root, &commit.sha)?.unwrap_or_default();
    Ok(Some(format!(
        "#{number} is already in {release}. Correct the section of that release in the changelog instead."
    )))
}

/// What `changelog edit` did.
#[derive(Debug)]
pub struct Edit {
    /// More than one if several files have the entries already.
    pub path: String,
    pub existed: bool,
    pub warning: Option<String>,
}

/// Create the file that corrects a merged pull request, with its present entries.
pub fn edit(root: &Path, number: &str) -> Result<Edit> {
    history::full_history(root)?;
    let Ok(number) = number.trim_start_matches(['#', '!']).parse::<u64>() else {
        return Err(Error::Config(format!(
            "`{number}` isn't the number of a pull request. To add an entry that belongs to none, create a file with another name in `{DIR}`"
        )));
    };
    if let Some(reason) = already_released(root, number)? {
        return Err(Error::Config(reason));
    }
    let path = format!("{DIR}{number}.md");
    let file = root.join(&path);
    if file.symlink_metadata().is_ok() {
        return Ok(Edit {
            path,
            existed: true,
            warning: None,
        });
    }
    let Some(commit) = history::pull_request(root, "HEAD\n", number)? else {
        return Err(Error::Config(format!(
            "no commit of this branch belongs to #{number}. If it isn't merged yet, edit its description instead"
        )));
    };
    if let Ok(None) = entry::parse(&commit.message, entry::Source::Commit) {
        let files = describing(root, &commit)?;
        if !files.is_empty() {
            return Ok(Edit {
                path: files.join(", "),
                existed: true,
                warning: None,
            });
        }
    }
    let (text, warning) = match entry::parse(&commit.message, entry::Source::Commit) {
        Ok(Some(section)) => (section.to_string(), None),
        Ok(None) => (preview::title_as_section(root, &commit)?, None),
        Err(problems) => (
            preview::title_as_section(root, &commit)?,
            Some(format!(
                "the entries of #{number} can't be read, so the file starts with its title: {}",
                problems.join(" ")
            )),
        ),
    };
    std::fs::create_dir_all(root.join(DIR))?;
    xx::file::write(&file, text)?;
    Ok(Edit {
        path,
        existed: false,
        warning,
    })
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
