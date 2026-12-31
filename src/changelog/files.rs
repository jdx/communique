//! Entries in files, for corrections after the merge and for projects whose commits
//! don't have the descriptions of their pull requests.
//!
//! `changes/123.md` replaces the entries of #123. Any other name adds entries.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use super::entry::{self, Entry, Section};
use super::history::{self, Commit, git};
use super::{Change, preview};
use crate::error::{Error, Result};

pub const DIR: &str = "changes/";

pub const CHANGELOG: &str = "CHANGELOG.md";

#[derive(Debug)]
pub struct File {
    pub path: String,
    /// The pull request whose entries it replaces.
    pub number: Option<u64>,
    /// The error says what is wrong, and names the file.
    pub section: std::result::Result<Section, String>,
    /// If the release used and deleted it, the last commits that had it, one on each line.
    /// Nobody has to do anything about it.
    pub deleted_after: Option<String>,
}

impl File {
    fn new(path: &str, text: &str) -> Self {
        let number = number(path);
        let section = match entry::parse_file(text) {
            _ if number.is_none() && is_only_digits(path) => {
                Err("To correct a pull request, name the file after its number without zeros in front, such as `changes/123.md`.".into())
            }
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
            deleted_after: None,
        }
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted_after.is_some()
    }
}

fn name(path: &str) -> Option<&str> {
    path.strip_prefix(DIR)?.strip_suffix(".md")
}

fn is_only_digits(path: &str) -> bool {
    name(path).is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit()))
}

/// Each pull request has only one possible name, so two files can't contradict each other.
fn number(path: &str) -> Option<u64> {
    let name = name(path)?;
    let number: u64 = name.parse().ok()?;
    (number > 0 && number.to_string() == name).then_some(number)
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

/// The commit that deletes the files that a release used.
pub struct Cleanup {
    pub commit: String,
    /// The commits before it, which still have the files. Only a merge has several.
    pub before: Vec<String>,
}

/// The commit that wrote the section of a release into the changelog, and deleted the files
/// that it used. The tag can be on a later commit, and a merge can have brought it. Later
/// changes of the section don't count, because nobody knows whether they used a file.
pub fn cleanup(root: &Path, release: &str) -> Result<Option<Cleanup>> {
    let tag = match history::is_tag(root, release) {
        true => Some(release.to_string()),
        false => history::release_at(root, release)?,
    };
    let mut newest = None;
    if let Some(tag) = &tag {
        // The heading has no name in front, as in `app-v1.2.3`.
        let version = history::version(tag).unwrap_or(tag);
        let has_section = |commit: &str| {
            git(root, &["show", &format!("{commit}:{CHANGELOG}")], None)
                .is_ok_and(|text| crate::generate::changelog_entry(&text, version).is_some())
        };
        let last = history::release_before(root, release, Some(tag))?;
        for commit in history::changes_of(root, last.as_deref(), release, CHANGELOG)? {
            let before = history::parents(root, &commit)?;
            if !has_section(&commit) || before.iter().any(|parent| has_section(parent)) {
                continue;
            }
            // If somebody removed the section and put it back, an older one used the files.
            let kept = names(root, &commit)?;
            let mut deletes = false;
            for parent in &before {
                deletes = deletes || names(root, parent)?.iter().any(|file| !kept.contains(file));
            }
            let cleanup = Cleanup { commit, before };
            if deletes {
                return Ok(Some(cleanup));
            }
            newest.get_or_insert(cleanup);
        }
    }
    if newest.is_some() {
        return Ok(newest);
    }
    // Without a section in the changelog, only the tagged commit can say it.
    let before = crate::git::verify_ref(root, &format!("{release}^1")).ok();
    Ok(before.map(|before| Cleanup {
        commit: release.into(),
        before: vec![before],
    }))
}

/// The files of a release, with those that it used and deleted.
pub fn in_release(root: &Path, commit: &str) -> Result<Vec<File>> {
    let mut files = in_commit(root, commit)?;
    let Some(Cleanup { commit, before }) = cleanup(root, commit)? else {
        return Ok(files);
    };
    let kept = names(root, &commit)?;
    let last = before.join("\n");
    // Both sides of a merge can have a file, but the release used the merged one.
    let states = match &before[..] {
        [one, other] => history::merged_tree(root, one, other).map(|tree| vec![tree]),
        _ => None,
    };
    for state in states.unwrap_or(before) {
        for path in names(root, &state)? {
            if kept.contains(&path) || files.iter().any(|f| f.is_deleted() && f.path == path) {
                continue;
            }
            // One that has the name again before the tag came too late for the release.
            files.retain(|file| file.path != path);
            files.push(File {
                deleted_after: Some(last.clone()),
                ..read(root, &state, &path)?
            });
        }
    }
    Ok(files)
}

/// The commit that added a file.
#[derive(Debug)]
pub struct Added {
    pub path: String,
    pub commit: String,
}

impl Added {
    pub fn number(&self) -> Option<u64> {
        number(&self.path)
    }
}

/// All files that some commits ever added, the newest first. A name is there again if it
/// was used again.
pub fn added(root: &Path, revisions: &str) -> Result<Vec<Added>> {
    let mut added = Vec::new();
    for (sha, files) in history::touched(root, revisions, DIR, None, true)? {
        for (status, path) in files {
            if status == 'A' && is_file(&path) {
                added.push(Added {
                    path,
                    commit: sha.clone(),
                });
            }
        }
    }
    Ok(added)
}

/// The commits that added these files, by path. Without one, a file is older than `base`.
/// Others can have had the same name, before it, after it or on another branch.
pub fn origins<'a>(
    root: &Path,
    files: impl Iterator<Item = &'a File>,
    head: &str,
    base: Option<&str>,
) -> Result<HashMap<String, String>> {
    let mut by_start: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for file in files {
        let start = file.deleted_after.as_deref().unwrap_or(head);
        by_start.entry(start).or_default().push(&file.path);
    }
    let mut origins = HashMap::new();
    for (start, paths) in by_start {
        let mut revisions = format!("{start}\n");
        if let Some(base) = base {
            let _ = writeln!(revisions, "^{base}");
        }
        let all = history::touched(root, &revisions, DIR, None, true)?;
        let find = |commits: &[(String, Vec<(char, String)>)], path: &str, kinds: &[char]| {
            let is_one = |(kind, p): &(char, String)| kinds.contains(kind) && p == path;
            let found = commits.iter().filter(|(_, files)| files.iter().any(is_one));
            found.map(|(sha, _)| sha.clone()).collect::<Vec<_>>()
        };
        for path in paths {
            let mut added = find(&all, path, &['A']);
            // Only git knows which one it is then.
            if find(&all, path, &['A', 'D']).len() > 1 {
                let only = format!(":(literal){path}");
                let own = history::touched(root, &revisions, &only, None, false)?;
                added = find(&own, path, &['A']);
            }
            if let Some(commit) = added.into_iter().next() {
                origins.insert(path.to_string(), commit);
            }
        }
    }
    Ok(origins)
}

/// The files that ever announced a removal or had one.
pub fn about_removals(root: &Path, revisions: &str) -> Result<HashSet<String>> {
    let pattern = entry::REMOVAL_LINES.join("|");
    let commits = history::touched(root, revisions, DIR, Some(&pattern), true)?;
    let files = commits.into_iter().flat_map(|(_, files)| files);
    Ok(files
        .map(|(_, path)| path)
        .filter(|path| is_file(path))
        .collect())
}

/// The files that a release had, each with the commit that added it. Whatever happened to
/// them before or after that isn't part of the release.
pub fn published(root: &Path, release: &str) -> Result<Vec<(File, String)>> {
    let files = in_release(root, release)?;
    let origins = origins(root, files.iter(), release, None)?;
    Ok(files
        .into_iter()
        .filter_map(|file| {
            let commit = origins.get(&file.path)?.clone();
            Some((file, commit))
        })
        .collect())
}

/// The entries of a released pull request, from its commit message and from files.
pub fn released_entries(root: &Path, number: u64, commit: &Commit) -> Result<Vec<Entry>> {
    let Some(release) = history::first_release(root, &commit.sha)? else {
        return Ok(Vec::new());
    };
    let mut commits = HashSet::from([commit.sha.clone()]);
    if commit.is_merge {
        commits.extend(history::merged_commits(root, &commit.sha, None)?);
    }
    let files: Vec<(File, String)> = published(root, &release)?
        .into_iter()
        .filter(|(file, added_in)| match file.number {
            Some(corrected) => corrected == number,
            None => commits.contains(added_in),
        })
        .collect();
    // The release says nothing about what was reverted before it.
    let mut shas = vec![commit.sha.as_str()];
    let named = files.iter().filter(|(file, _)| file.number.is_none());
    shas.extend(named.map(|(_, added_in)| added_in.as_str()));
    let undone = preview::undone(root, &release, &shas)?;
    let corrections = files.iter().filter(|(file, _)| file.number.is_some());
    let corrections: Vec<(&str, &str)> = corrections
        .map(|(file, added_in)| (file.path.as_str(), added_in.as_str()))
        .collect();
    let withdrawn = match corrections.is_empty() {
        true => HashSet::new(),
        false => preview::withdrawn(root, &release, &corrections)?,
    };
    if undone.contains(&commit.sha) {
        return Ok(Vec::new());
    }
    let mut corrected = None;
    let mut entries = Vec::new();
    for (file, added_in) in files {
        let is_gone = match file.number {
            Some(_) => withdrawn.contains(&file.path),
            None => undone.contains(&added_in),
        };
        if is_gone {
            continue;
        }
        let Ok(section) = file.section else {
            continue;
        };
        if file.number.is_some() {
            corrected = Some(section.entries);
        } else {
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
    let file = File::new(path, "");
    match origins(root, [&file].into_iter(), base, None)?.get(path) {
        Some(added_in) => history::first_release(root, added_in),
        None => Ok(None),
    }
}

/// The files that already have the entries of a commit, instead of its message.
fn describing(root: &Path, commit: &Commit) -> Result<Vec<String>> {
    let mut commits = HashSet::from([commit.sha.clone()]);
    if commit.is_merge {
        commits.extend(history::merged_commits(root, &commit.sha, None)?);
    }
    let mut files = on_disk(root)?;
    files.retain(|file| !is_only_digits(&file.path));
    let origins = origins(root, files.iter(), "HEAD", None)?;
    let is_own = |path: &String| origins.get(path).is_some_and(|sha| commits.contains(sha));
    Ok(files
        .into_iter()
        .map(|file| file.path)
        .filter(is_own)
        .collect())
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
