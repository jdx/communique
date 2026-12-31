//! What the changelog of the next release says, from the commits since the last one.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::iter;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::entry::{self, Entry, Kind, Section, Source};
use super::files::{self, File};
use super::history::{self, Commit};
use super::{ADVISORY, REVERTED_COMMIT, REVERTED_NUMBER, TITLE, is_dependency_file};
use crate::error::Result;
use crate::forge::{ForgeKind, Repo, encode_path};

const ONLY_DEPENDENCIES: &str = "only dependencies were updated";

static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(#([0-9]+)\)$").unwrap());
static MERGED_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)\AMerge pull request #([0-9]+) from |^See merge request \S*!([0-9]+)\s*$")
        .unwrap()
});

/// An entry together with where it comes from.
#[derive(Debug, Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub entry: Entry,
    /// Pull requests, the one with the entry first.
    pub changes: Vec<u64>,
    pub commits: Vec<String>,
    /// The change has no entry, so this is its title.
    pub from_title: bool,
    /// The file in `changes/` that has the entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// A change that isn't in the changelog.
#[derive(Debug, Serialize)]
pub struct LeftOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<u64>,
    pub commit: String,
    pub title: String,
    pub reason: String,
}

/// A deprecated thing that may be gone by now.
#[derive(Debug, Serialize)]
pub struct DueRemoval {
    pub change: u64,
    pub text: String,
    pub removal: String,
}

#[derive(Debug, Serialize)]
pub struct Preview {
    /// The version, if this is a release that exists already.
    pub version: Option<String>,
    pub date: Option<String>,
    /// The last release before it, or nothing for the first one.
    pub from: Option<String>,
    pub to: String,
    pub entries: Vec<Item>,
    pub left_out: Vec<LeftOut>,
    pub removals_due: Vec<DueRemoval>,
    pub problems: Vec<String>,
    /// Files for changes that aren't here yet.
    #[serde(skip)]
    pub unused: Vec<String>,
}

/// What a commit says about itself.
struct Change<'a> {
    commit: &'a Commit,
    number: Option<u64>,
    title: &'a str,
    /// Type, scope and `!` of a conventional title, and the text after them.
    kind: Option<&'a str>,
    scope: &'a str,
    breaking: bool,
    text: &'a str,
}

impl<'a> Change<'a> {
    fn new(commit: &'a Commit) -> Self {
        let message = commit.message.trim();
        let subject = message.lines().next().unwrap_or_default().trim();
        let found = NUMBER.captures(subject);
        let title = found
            .as_ref()
            .map_or(subject, |c| &subject[..c.get(0).unwrap().start()]);
        let number = found.and_then(|c| c[1].parse().ok()).or_else(|| {
            let found = MERGED_NUMBER.captures(message)?;
            found.get(1).or(found.get(2))?.as_str().parse().ok()
        });
        let parts = TITLE.captures(title);
        let part = |i| {
            parts
                .as_ref()
                .and_then(|p| p.get(i))
                .map(|m| &title[m.range()])
        };
        Self {
            commit,
            number,
            title,
            kind: part(1),
            scope: part(2).unwrap_or_default(),
            breaking: part(3).is_some(),
            text: part(0).map_or(title, |all| title[all.len()..].trim()),
        }
    }

    fn is_revert(&self) -> bool {
        super::is_revert(self.title, self.kind, &self.commit.message)
    }

    /// How a message names this change.
    fn name(&self) -> String {
        match self.number {
            Some(number) => format!("#{number}"),
            None => short(&self.commit.sha).to_string(),
        }
    }

    fn left_out(&self, reason: impl Into<String>) -> LeftOut {
        LeftOut {
            change: self.number,
            commit: self.commit.sha.clone(),
            title: self.title.into(),
            reason: reason.into(),
        }
    }

    fn item(&self, entry: Entry, from_title: bool) -> Item {
        Item {
            entry,
            changes: self.number.into_iter().collect(),
            commits: vec![self.commit.sha.clone()],
            from_title,
            file: None,
        }
    }

    /// Whether only versions of other software changed.
    fn is_dependency_update(&self, root: &Path) -> Result<bool> {
        if !matches!(self.scope, "deps" | "deps-dev") {
            return Ok(false);
        }
        let files = history::commit_files(root, &self.commit.sha)?;
        Ok(!files.is_empty() && files.iter().all(|f| is_dependency_file(f)))
    }

    /// The title as an entry, or why it isn't one.
    fn title_entry(&self, root: &Path) -> Result<std::result::Result<Item, String>> {
        if !self.breaking && self.is_dependency_update(root)? {
            if ADVISORY.is_match(self.title) {
                return Ok(Ok(self.titled(Kind::Security)));
            }
            return Ok(Err(ONLY_DEPENDENCIES.into()));
        }
        let kind = match self.kind.map(str::to_ascii_lowercase).as_deref() {
            _ if self.breaking => Kind::Breaking,
            Some("feat") => Kind::Added,
            Some("fix") => Kind::Fixed,
            Some("security") => Kind::Security,
            // Without a conventional title, nobody knows whether users notice it.
            Some("perf") | None => Kind::Changed,
            Some(kind) => {
                return Ok(Err(format!(
                    "users normally don't notice the type `{kind}`"
                )));
            }
        };
        Ok(Ok(self.titled(kind)))
    }

    fn titled(&self, kind: Kind) -> Item {
        let entry = Entry {
            kind,
            experimental: false,
            text: sentence(self.text),
            upgrade: None,
            announced_in: None,
            removal: None,
            package: None,
        };
        self.item(entry, true)
    }
}

/// Collect the changelog of `to`, which is `HEAD` for the next release. `from` is the
/// release before it, and is looked up if it isn't given.
pub fn preview(root: &Path, to: Option<&str>, from: Option<&str>) -> Result<Preview> {
    history::full_history(root)?;
    let to = to.unwrap_or("HEAD");
    let tag = to.strip_prefix("refs/tags/").unwrap_or(to);
    let tag = history::is_tag(root, tag).then_some(tag);
    let head = match tag {
        Some(tag) => crate::git::verify_ref(root, &format!("refs/tags/{tag}"))?,
        None => crate::git::verify_ref(root, to)?,
    };
    let (from, base) = match from {
        Some(from) => {
            let name = from.strip_prefix("refs/tags/").unwrap_or(from);
            let is_tag = history::is_tag(root, name);
            let base = crate::git::verify_ref(
                root,
                &if is_tag {
                    format!("refs/tags/{name}")
                } else {
                    from.into()
                },
            )?;
            // The forge doesn't know a local name such as `origin/main`, and only a
            // release's tag has a version.
            let from = if is_tag && history::version(name).is_some() {
                name.into()
            } else if let Some(release) = history::release_at(root, &base)? {
                release
            } else if is_tag {
                name.into()
            } else {
                base.clone()
            };
            (Some(from), Some(base))
        }
        None => {
            let from = history::release_before(root, &head, tag)?;
            let base = from
                .as_deref()
                .map(|from| crate::git::verify_ref(root, &format!("refs/tags/{from}")))
                .transpose()?;
            (from, base)
        }
    };
    let files = match (tag, to) {
        (Some(tag), _) => files::in_release(root, tag)?,
        // What isn't committed yet shows up too, so that people can try it.
        (None, "HEAD") => files::on_disk(root)?,
        _ => files::in_commit(root, &head)?,
    };
    let commits = history::commits(root, base.as_deref(), &head)?;
    let changes: Vec<Change<'_>> = commits.iter().map(Change::new).collect();

    let mut preview = Preview {
        version: tag.map(|tag| history::version(tag).unwrap_or(tag).to_string()),
        date: None,
        from,
        to: tag.unwrap_or(if to == "HEAD" { to } else { &head }).into(),
        entries: Vec::new(),
        left_out: Vec::new(),
        removals_due: Vec::new(),
        problems: Vec::new(),
        unused: Vec::new(),
    };
    let date = history::commit_date(root, &head)?;
    let files = preview.assign(root, &changes, files, base.as_deref(), &head)?;
    // For one that can't be read, the commit message still counts.
    let readable = files
        .corrections
        .iter()
        .filter(|(_, file)| file.section.is_ok());
    let replaced = readable.map(|(i, _)| *i).collect();
    preview.collect(root, &changes, files)?;
    preview.find_due_removals(root, &changes, &replaced, &head, &date)?;
    if tag.is_some() {
        preview.date = Some(date);
    }
    Ok(preview)
}

/// What the reverts among some changes did to the others.
#[derive(Default)]
struct Reverts {
    /// Changes that are undone, and the change that did it.
    undone: HashMap<usize, usize>,
    /// The same changes with every revert that counts, because there can be several.
    all: HashMap<usize, Vec<usize>>,
    /// Reverts of nothing but these changes.
    complete: HashSet<usize>,
}

impl Reverts {
    fn add(&mut self, target: usize, revert: usize) {
        self.undone.insert(target, revert);
        self.all.entry(target).or_default().push(revert);
    }

    /// `changes` starts with the newest one, so a revert that is itself undone is known
    /// before its turn.
    fn find(root: &Path, changes: &[Change<'_>]) -> Result<Self> {
        let by_number = by_number(changes);
        let by_sha: HashMap<&str, usize> = changes
            .iter()
            .enumerate()
            .map(|(i, change)| (change.commit.sha.as_str(), i))
            .collect();
        let find_commit = |sha: &str| {
            by_sha.get(sha).copied().or_else(|| {
                changes
                    .iter()
                    .position(|change| change.commit.sha.starts_with(sha))
            })
        };
        let mut reverts = Self::default();
        for (i, change) in changes.iter().enumerate() {
            if !change.is_revert() || reverts.undone.contains_key(&i) {
                continue;
            }
            let message = &change.commit.message;
            // The commit says more than the number, so it comes first.
            let commits = REVERTED_COMMIT
                .captures_iter(message)
                .map(|c| (find_commit(&c[1]), c.get(2).map(|parent| parent.as_str())));
            let numbers = REVERTED_NUMBER
                .captures_iter(message)
                .map(|c| (by_number.get(&c[1].parse().unwrap_or(0)).copied(), None));
            let targets: Vec<(Option<usize>, Option<&str>)> = commits.chain(numbers).collect();
            let mut complete = !targets.is_empty();
            let mut seen = HashSet::new();
            for (target, parent) in targets {
                let Some(target) = target.filter(|target| *target > i) else {
                    complete = false;
                    continue;
                };
                if !seen.insert(target) {
                    continue;
                }
                reverts.add(target, i);
                // What a merge brought in is gone with it.
                let commit = changes[target].commit;
                if commit.is_merge {
                    for sha in history::merged_commits(root, &commit.sha, parent)? {
                        match by_sha.get(sha.as_str()) {
                            Some(merged) => {
                                reverts.add(*merged, i);
                            }
                            None => complete = false,
                        }
                    }
                }
            }
            if complete {
                reverts.complete.insert(i);
            }
        }
        Ok(reverts)
    }
}

fn by_number(changes: &[Change<'_>]) -> HashMap<u64, usize> {
    changes
        .iter()
        .enumerate()
        .filter_map(|(i, change)| Some((change.number?, i)))
        .collect()
}

/// The entries that a change belongs to: its own, or else those of the changes that it
/// is a part of, in whatever order they were merged.
fn entries_of(
    change: usize,
    items: &HashMap<usize, Vec<usize>>,
    parts: &HashMap<usize, Vec<usize>>,
    seen: &mut HashSet<usize>,
) -> Vec<usize> {
    if !seen.insert(change) {
        return Vec::new();
    }
    if let Some(own) = items.get(&change) {
        return own.clone();
    }
    let wholes = parts.get(&change).into_iter().flatten();
    wholes
        .flat_map(|whole| entries_of(*whole, items, parts, seen))
        .collect()
}

/// Whether a commit message has no section at all.
fn is_silent(change: &Change<'_>) -> bool {
    matches!(
        entry::parse(&change.commit.message, Source::Commit),
        Ok(None)
    )
}

/// The pull request that a commit belongs to, by its message.
pub fn number(commit: &Commit) -> Option<u64> {
    Change::new(commit).number
}

/// What a file starts with that corrects a change without a section.
pub fn title_as_section(root: &Path, commit: &Commit) -> Result<String> {
    let change = Change::new(commit);
    let item = if change.is_revert() {
        Ok(change.titled(Kind::Changed))
    } else {
        change.title_entry(root)?
    };
    Ok(match item {
        Ok(item) => {
            let mut entry = item.entry;
            if entry.kind == Kind::Breaking {
                // It's required, and nobody but the author knows it.
                entry.upgrade = Some(String::new());
            }
            entry.to_string()
        }
        Err(_) => Section {
            none: true,
            ..Default::default()
        }
        .to_string(),
    })
}

/// The change that a commit belongs to. For a commit without a number, that's the merge
/// of its pull request.
fn owner(root: &Path, changes: &[Change<'_>], commit: &str, head: &str) -> Result<Option<usize>> {
    let find = |sha: &str| changes.iter().position(|c| c.commit.sha == sha);
    let Some(own) = find(commit) else {
        return Ok(None);
    };
    if changes[own].number.is_none()
        && let Some(merge) = history::merged_by(root, commit, head)?.and_then(|sha| find(&sha))
        && changes[merge].number.is_some()
    {
        return Ok(Some(merge));
    }
    Ok(Some(own))
}

/// Leave out corrections that were taken back. The original entries count then.
fn drop_withdrawn(
    root: &Path,
    head: &str,
    corrections: &mut HashMap<usize, File>,
    is_new: impl Fn(&File) -> bool,
) -> Result<()> {
    if corrections.values().all(&is_new) {
        return Ok(());
    }
    let added = files::added(root, &format!("{head}\n"))?;
    let committed = corrections.values().filter(|file| !is_new(file));
    let committed: Vec<(&str, &str)> = committed
        .filter_map(|file| {
            let added = added.iter().find(|added| added.path == file.path)?;
            Some((added.path.as_str(), added.commit.as_str()))
        })
        .collect();
    let withdrawn = withdrawn(root, head, &committed)?;
    corrections.retain(|_, file| !withdrawn.contains(&file.path));
    Ok(())
}

/// Where an entry comes from.
#[derive(Clone)]
enum Belongs {
    Number(u64),
    Commit(String),
}

/// The ones of these commits that a later one reverted, or the merge that brought them.
pub fn undone(root: &Path, head: &str, shas: &[&str]) -> Result<HashSet<String>> {
    let commits = history::commits(root, None, head)?;
    let changes: Vec<Change<'_>> = commits.iter().map(Change::new).collect();
    let reverts = Reverts::find(root, &changes)?;
    let mut undone = HashSet::new();
    for sha in shas {
        if is_undone_in(root, &changes, &reverts, sha, head)? {
            undone.insert(sha.to_string());
        }
    }
    Ok(undone)
}

/// The corrections whose own commit was reverted, by the path and that commit.
pub fn withdrawn(root: &Path, head: &str, added: &[(&str, &str)]) -> Result<HashSet<String>> {
    let commits = history::commits(root, None, head)?;
    let changes: Vec<Change<'_>> = commits.iter().map(Change::new).collect();
    let reverts = Reverts::find(root, &changes)?;
    let mut withdrawn = HashSet::new();
    for (path, sha) in added {
        if is_withdrawn_in(root, &changes, &reverts, path, sha, (head, head))? {
            withdrawn.insert(path.to_string());
        }
    }
    Ok(withdrawn)
}

/// A revert that leaves the file doesn't withdraw the correction. Merging the revert can
/// change what it leaves. If the release still has the file, no revert before it did. The
/// release itself can delete the file, because it used it.
fn is_withdrawn_in(
    root: &Path,
    changes: &[Change<'_>],
    reverts: &Reverts,
    path: &str,
    commit: &str,
    (release, head): (&str, &str),
) -> Result<bool> {
    let has_file = |commit: &str| -> Result<bool> {
        let names = files::names(root, commit)?;
        Ok(names.iter().any(|name| name == path))
    };
    let own = changes.iter().position(|c| c.commit.sha == commit);
    let owner = owner(root, changes, commit, head)?;
    for change in own.iter().chain(&owner) {
        for revert in reverts.all.get(change).into_iter().flatten() {
            let revert = &changes[*revert].commit.sha;
            let merge = history::merged_by(root, revert, head)?;
            if has_file(merge.as_ref().unwrap_or(revert))? {
                continue;
            }
            let mut is_left = false;
            let before = files::cleanup(root, release)?;
            for state in iter::once(release.into()).chain(before.into_iter().flat_map(|c| c.before))
            {
                is_left = is_left || history::contains(root, &state, revert)? && has_file(&state)?;
            }
            if !is_left {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn is_undone_in(
    root: &Path,
    changes: &[Change<'_>],
    reverts: &Reverts,
    commit: &str,
    head: &str,
) -> Result<bool> {
    let own = changes.iter().position(|c| c.commit.sha == commit);
    let owner = owner(root, changes, commit, head)?;
    Ok(own
        .iter()
        .chain(&owner)
        .any(|i| reverts.undone.contains_key(i)))
}

/// The files with entries, by the change that they belong to.
#[derive(Default)]
struct Files {
    /// These replace the section of a change.
    corrections: HashMap<usize, File>,
    /// These add entries. They aren't committed yet if there is no change.
    added: HashMap<Option<usize>, Vec<File>>,
    /// Changes of nothing but such files.
    only: HashSet<usize>,
}

impl Preview {
    /// Find out which change each file belongs to.
    fn assign(
        &mut self,
        root: &Path,
        changes: &[Change<'_>],
        files: Vec<File>,
        base: Option<&str>,
        head: &str,
    ) -> Result<Files> {
        let mut found = Files::default();
        let mut revisions = format!("{head}\n");
        if let Some(base) = base {
            let _ = writeln!(revisions, "^{base}");
        }
        let touched = history::touched(root, &revisions, files::DIR, None)?;
        for (sha, _) in &touched {
            let own = history::commit_files(root, sha)?;
            if !own.is_empty()
                && own.iter().all(|path| files::is_file(path))
                && let Some(i) = changes.iter().position(|c| c.commit.sha == *sha)
            {
                found.only.insert(i);
            }
        }
        if files.is_empty() {
            return Ok(found);
        }

        let old = match base {
            Some(base) => files::names(root, base)?,
            None => Vec::new(),
        };
        // One that isn't committed yet is new, even if its name was used before.
        let committed: HashSet<String> = files::names(root, head)?.into_iter().collect();
        let is_new = |file: &File| !file.is_deleted && !committed.contains(&file.path);
        let by_number = by_number(changes);
        for file in files {
            let path = &file.path;
            if let Some(number) = file.number {
                if let Some(i) = by_number.get(&number) {
                    found.corrections.insert(*i, file);
                } else if file.is_deleted {
                    // It was left from an earlier release.
                } else if let Some(reason) = files::already_released(root, number)? {
                    self.problems
                        .push(format!("`{path}` can be deleted: {reason}"));
                } else {
                    self.problems.push(format!(
                        "`{path}` isn't used, because #{number} isn't one of these changes."
                    ));
                    self.unused.push(path.clone());
                }
                continue;
            }
            // A name can be used again after a release. A deleted file was added before that.
            let has = |files: &[(char, String)], kind: char| {
                files.iter().any(|(status, p)| *status == kind && p == path)
            };
            let deleted = touched.iter().position(|(_, files)| has(files, 'D'));
            let deleted = deleted.filter(|_| file.is_deleted).unwrap_or_default();
            let added = touched[deleted..]
                .iter()
                .filter(|_| !is_new(&file))
                .find(|(_, files)| has(files, 'A'));
            if added.is_none() && file.is_deleted {
                // It was left from an earlier release.
            } else if added.is_none() && !is_new(&file) && old.contains(path) {
                self.problems.push(format!(
                    "`{path}` can be deleted: it belongs to {}. Correct the section of that release \
                     in the changelog instead.",
                    self.from.as_deref().unwrap_or("an earlier release")
                ));
            } else if let Err(problem) = &file.section {
                self.problems.push(format!("{problem}."));
            } else {
                let owner = match added {
                    Some((sha, _)) => owner(root, changes, sha, head)?,
                    None => None,
                };
                found.added.entry(owner).or_default().push(file);
            }
        }
        drop_withdrawn(root, head, &mut found.corrections, is_new)?;
        Ok(found)
    }

    /// `changes` starts with the newest one.
    fn collect(&mut self, root: &Path, changes: &[Change<'_>], mut files: Files) -> Result<()> {
        let reverts = Reverts::find(root, changes)?;
        // Commits without a section, and what describes them.
        let mut described: HashMap<usize, String> = HashMap::new();
        // Which entries came from a change, and which changes it names in `Part of`.
        let mut items: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut parts: Vec<(usize, u64)> = Vec::new();

        for file in files.added.remove(&None).into_iter().flatten() {
            self.add_file(file, None);
        }
        for (i, change) in changes.iter().enumerate() {
            let correction = files.corrections.remove(&i);
            let mut described_by = described.remove(&i);
            let added = files.added.remove(&Some(i)).unwrap_or_default();
            if let Some(revert) = reverts.undone.get(&i) {
                let name = changes[*revert].name();
                for file in correction.iter().chain(&added).filter(|f| !f.is_deleted) {
                    self.problems.push(format!(
                        "`{}` can be deleted, because {name} reverted {} before a release.",
                        file.path,
                        change.name()
                    ));
                }
                self.left_out
                    .push(change.left_out(format!("{name} reverted it before a release")));
                continue;
            }
            for file in added {
                if is_silent(change) {
                    described_by = Some(format!("`{}`", file.path));
                }
                let start = self.entries.len();
                self.add_file(file, Some(change));
                items
                    .entry(i)
                    .or_default()
                    .extend(start..self.entries.len());
            }
            let mut file = None;
            let corrected = match correction {
                Some(File { path, section, .. }) => match section {
                    Ok(section) => {
                        file = Some(path);
                        Some(section)
                    }
                    Err(problem) => {
                        self.problems.push(format!("{problem}."));
                        None
                    }
                },
                None => None,
            };
            let is_corrected = corrected.is_some();
            if let Some(by) = &described_by
                && !is_corrected
            {
                self.left_out
                    .push(change.left_out(format!("{by} describes it")));
            }
            let section = match entry::parse(&change.commit.message, Source::Commit) {
                _ if is_corrected => corrected,
                Ok(section) => section,
                // The release notes of a dependency can have a heading of the same name.
                Err(_) if change.is_dependency_update(root)? => None,
                Err(problems) => {
                    self.problems.push(format!(
                        "The `## Changelog` section of {} can't be read, so its title is used: {}",
                        change.name(),
                        problems.join(" ")
                    ));
                    None
                }
            };

            if change.commit.is_merge {
                // A section or a file speaks for the commits that this one merged, unless
                // they have a section of their own.
                let by = match &described_by {
                    Some(by) if section.is_none() => Some(by.clone()),
                    _ => section.is_some().then(|| change.name()),
                };
                if let Some(by) = by {
                    let merged = history::merged_commits(root, &change.commit.sha, None)?;
                    for (j, other) in changes.iter().enumerate().skip(i + 1) {
                        if merged.contains(&other.commit.sha) && is_silent(other) {
                            described.entry(j).or_insert_with(|| by.clone());
                        }
                    }
                } else {
                    self.left_out
                        .push(change.left_out("the merged commits speak for themselves"));
                    continue;
                }
            }
            if described_by.is_some() && !is_corrected {
                continue;
            }
            if section.is_none() && files.only.contains(&i) {
                self.left_out
                    .push(change.left_out(format!("it only changes files in `{}`", files::DIR)));
                continue;
            }

            // A release contains nothing of either.
            let written = section.as_ref().is_some_and(|s| !s.entries.is_empty());
            if !written && reverts.complete.contains(&i) {
                self.left_out
                    .push(change.left_out("it reverts a change that was never released"));
                continue;
            }

            let Some(section) = section else {
                let item = if change.is_revert() {
                    self.problems.push(format!(
                        "{} reverts a change that may be released, but has no entry.",
                        change.name()
                    ));
                    Ok(change.titled(Kind::Changed))
                } else {
                    change.title_entry(root)?
                };
                match item {
                    Ok(item) => {
                        items.entry(i).or_default().push(self.entries.len());
                        self.entries.push(item);
                    }
                    Err(reason) => self.left_out.push(change.left_out(reason)),
                }
                continue;
            };
            if section.none {
                self.left_out.push(change.left_out(format!(
                        "users don't notice it, says {}",
                        file.as_ref()
                            .map_or("its description".into(), |path| format!("`{path}`"))
                    )));
            }
            for entry in section.entries {
                items.entry(i).or_default().push(self.entries.len());
                self.entries.push(Item {
                    file: file.clone(),
                    ..change.item(entry, false)
                });
            }
            parts.extend(section.part_of.into_iter().map(|number| (i, number)));
        }

        let by_number = by_number(changes);
        let mut wholes: HashMap<usize, Vec<usize>> = HashMap::new();
        for (part, number) in &parts {
            if let Some(whole) = by_number.get(number)
                && !reverts.undone.contains_key(whole)
            {
                wholes.entry(*part).or_default().push(*whole);
            }
        }
        // The numbers of an entry start with the oldest.
        for (part, number) in parts.into_iter().rev() {
            let change = &changes[part];
            let Some(whole) = by_number.get(&number) else {
                self.problems.push(format!(
                    "{} says that it's part of #{number}, but #{number} isn't one of these changes.",
                    change.name()
                ));
                self.left_out
                    .push(change.left_out(format!("part of #{number}")));
                continue;
            };
            if let Some(revert) = reverts.undone.get(whole) {
                let name = changes[*revert].name();
                self.left_out.push(change.left_out(format!(
                    "part of #{number}, which {name} reverted before a release"
                )));
                continue;
            }
            let found = entries_of(*whole, &items, &wholes, &mut HashSet::from([part]));
            if found.is_empty() {
                self.left_out
                    .push(change.left_out(format!("part of #{number}, which has no entry")));
            }
            for item in found {
                let item = &mut self.entries[item];
                if let Some(number) = change.number
                    && !item.changes.contains(&number)
                {
                    item.changes.push(number);
                }
                if !item.commits.contains(&change.commit.sha) {
                    item.commits.push(change.commit.sha.clone());
                }
            }
        }
        Ok(())
    }

    /// List the entries of a file. Without a change, it isn't committed yet.
    fn add_file(&mut self, file: File, change: Option<&Change<'_>>) {
        for entry in file.section.into_iter().flat_map(|s| s.entries) {
            self.entries.push(Item {
                entry,
                changes: change.and_then(|c| c.number).into_iter().collect(),
                commits: change.map(|c| c.commit.sha.clone()).into_iter().collect(),
                from_title: false,
                file: Some(file.path.clone()),
            });
        }
    }

    /// Look for announced removals whose time has come, so that nobody forgets them.
    /// `replaced` has the changes whose message doesn't count, because a file corrects it.
    fn find_due_removals(
        &mut self,
        root: &Path,
        changes: &[Change<'_>],
        replaced: &HashSet<usize>,
        head: &str,
        date: &str,
    ) -> Result<()> {
        let last = self.version.as_deref();
        let last = last.or_else(|| self.from.as_deref().and_then(history::version));
        let is_due = |entry: &Entry| {
            entry.removal.as_deref().is_some_and(|removal| {
                if entry::DATE.is_match(removal) {
                    removal <= date
                } else {
                    last.is_some_and(|last| history::numbers(removal) <= history::numbers(last))
                }
            })
        };

        // Entries of the whole history, by the commit or the pull request they belong to.
        let mut entries: Vec<(Belongs, Entry)> = Vec::new();
        let unreleased: HashSet<&str> = changes.iter().map(|c| c.commit.sha.as_str()).collect();
        let unreleased_numbers: HashSet<u64> = changes.iter().filter_map(|c| c.number).collect();
        let replaced: HashSet<u64> = replaced.iter().filter_map(|i| changes[*i].number).collect();
        for item in self.entries.iter().filter(|item| item.file.is_some()) {
            let belongs = match item.changes.first() {
                Some(number) => Belongs::Number(*number),
                None => Belongs::Commit(item.commits.first().cloned().unwrap_or_default()),
            };
            entries.push((belongs, item.entry.clone()));
        }
        let mut messages = Vec::new();
        for pattern in entry::REMOVAL_LINES {
            for commit in history::commits_with_line(root, head, pattern)? {
                let number = number(&commit);
                if !number.is_some_and(|number| replaced.contains(&number))
                    && let Ok(Some(section)) = entry::parse(&commit.message, Source::Commit)
                {
                    messages.push((number, commit.sha, section.entries));
                }
            }
        }

        // Files of earlier releases. Those of unreleased changes are known already.
        let revisions = format!("{head}\n");
        let about_removals = files::about_removals(root, &revisions)?;
        let mut corrected = HashSet::new();
        let mut added = Vec::new();
        for file in files::added(root, &revisions)? {
            let is_about_removals = about_removals.contains(&file.path);
            match file.number() {
                Some(number) if unreleased_numbers.contains(&number) => {}
                Some(number)
                    if is_about_removals || messages.iter().any(|(n, ..)| *n == Some(number)) =>
                {
                    corrected.insert(number);
                }
                None if is_about_removals && !unreleased.contains(file.commit.as_str()) => {
                    added.push(file);
                }
                _ => {}
            }
        }
        let known = entries.iter().map(|(_, entry)| entry);
        let mut known = known.chain(messages.iter().flat_map(|(.., entries)| entries));
        if corrected.is_empty() && added.is_empty() && !known.any(is_due) {
            return Ok(());
        }

        // Announcements and removals can be undone at any time, also after a release.
        let commits = history::commits(root, None, head)?;
        let changes: Vec<Change<'_>> = commits.iter().map(Change::new).collect();
        let reverts = Reverts::find(root, &changes)?;
        let by_number = by_number(&changes);
        let mut releases: HashMap<String, Vec<(File, String)>> = HashMap::new();
        let mut published = |commit: &str,
                             is_wanted: &dyn Fn(&File) -> bool|
         -> Result<Option<(Vec<Entry>, String)>> {
            let Some(release) = history::first_release(root, commit)? else {
                return Ok(None);
            };
            if !releases.contains_key(&release) {
                releases.insert(release.clone(), files::published(root, &release)?);
            }
            let found = releases[&release].iter().find(|(file, _)| is_wanted(file));
            Ok(found.and_then(|(file, added_in)| {
                Some((
                    file.section.as_ref().ok()?.entries.clone(),
                    added_in.clone(),
                ))
            }))
        };
        for number in corrected {
            let Some(own) = by_number.get(&number) else {
                continue;
            };
            let own = &changes[*own].commit.sha;
            let path = format!("{}{number}.md", files::DIR);
            if let Some(release) = history::first_release(root, own)?
                && let Some((own, added_in)) = published(own, &|f| f.path == path)?
                && !is_withdrawn_in(root, &changes, &reverts, &path, &added_in, (&release, head))?
            {
                messages.retain(|(n, ..)| *n != Some(number));
                entries.extend(own.into_iter().map(|e| (Belongs::Number(number), e)));
            }
        }
        for file in added {
            // The name can belong to another file by the time of the release.
            if let Some((own, added_in)) = published(&file.commit, &|f| f.path == file.path)?
                && added_in == file.commit
            {
                entries.extend(
                    own.into_iter()
                        .map(|e| (Belongs::Commit(added_in.clone()), e)),
                );
            }
        }
        for (_, sha, own) in messages {
            entries.extend(own.into_iter().map(|e| (Belongs::Commit(sha.clone()), e)));
        }

        let mut present = Vec::new();
        for (belongs, entry) in entries {
            let is_undone = |i: &usize| reverts.undone.contains_key(i);
            let (change, undone) = match belongs {
                Belongs::Number(number) => {
                    (Some(number), by_number.get(&number).is_some_and(is_undone))
                }
                Belongs::Commit(sha) => {
                    let own = changes.iter().position(|c| c.commit.sha == sha);
                    let owner = match entry.removal {
                        Some(_) => owner(root, &changes, &sha, head)?,
                        None => own,
                    };
                    (
                        owner.and_then(|i| changes[i].number),
                        own.iter().chain(&owner).any(is_undone),
                    )
                }
            };
            if !undone {
                present.push((change, entry));
            }
        }
        let removed: HashSet<u64> = present.iter().filter_map(|(_, e)| e.announced_in).collect();
        let mut seen = HashSet::new();
        for (change, entry) in present {
            // `Removed #123` needs the number, so a reminder without one would stay forever.
            if let Some(change) = change
                && is_due(&entry)
                && !removed.contains(&change)
                && seen.insert((change, entry.text.clone()))
            {
                self.removals_due.push(DueRemoval {
                    change,
                    text: entry.text,
                    removal: entry.removal.unwrap_or_default(),
                });
            }
        }
        Ok(())
    }

    /// Print the changelog, and what else the reader should know to standard error.
    pub fn print(&self, repo: Option<&Repo>, explain: bool, json: bool) -> Result<()> {
        if json {
            println!("{}", serde_json::to_string(self)?);
            return Ok(());
        }
        print!("{}", self.markdown(repo));
        for note in self.notes(explain) {
            eprintln!("{note}");
        }
        Ok(())
    }

    pub fn notes(&self, explain: bool) -> Vec<String> {
        let mut notes: Vec<String> = self
            .problems
            .iter()
            .map(|problem| format!("warning: {problem}"))
            .collect();
        for DueRemoval {
            change,
            text,
            removal,
        } in &self.removals_due
        {
            notes.push(format!(
                "note: #{change} announced a removal for {removal}, which can happen now: {text}"
            ));
        }
        let titles = self.entries.iter().filter(|item| item.from_title).count();
        if titles > 0 {
            notes.push(format!(
                "note: {titles} of {} entries are only titles, because their changes have no entry",
                self.entries.len()
            ));
        }
        if explain {
            for left_out in &self.left_out {
                let name = match left_out.change {
                    Some(number) => format!("#{number}"),
                    None => short(&left_out.commit).to_string(),
                };
                notes.push(format!(
                    "left out: {name} {} ({})",
                    left_out.title, left_out.reason
                ));
            }
        } else if !self.left_out.is_empty() {
            notes.push(format!(
                "note: {} changes are left out, `--explain` lists them",
                self.left_out.len()
            ));
        }
        notes
    }

    pub fn markdown(&self, repo: Option<&Repo>) -> String {
        let mut out = String::from("## ");
        let name = self.version.as_deref().unwrap_or("Unreleased");
        match (repo, &self.from) {
            (Some(repo), Some(from)) => {
                let route = match repo.kind {
                    ForgeKind::GitHub => "",
                    ForgeKind::GitLab => "/-",
                };
                let _ = write!(
                    out,
                    "[{name}]({}{route}/compare/{}...{})",
                    repo.web_url(),
                    encode_path(from, true),
                    encode_path(&self.to, true)
                );
            }
            _ => out.push_str(name),
        }
        if let Some(date) = &self.date {
            let _ = write!(out, " - {date}");
        }
        out.push('\n');

        for (i, title) in Place::TITLES.iter().enumerate() {
            let mut items: Vec<&Item> = self
                .entries
                .iter()
                .filter(|item| Place::of(&item.entry).section == i)
                .collect();
            if items.is_empty() {
                continue;
            }
            items.sort_by_key(|item| Place::of(&item.entry).rank);
            // A code block at the end of a section has an empty line already.
            out.truncate(out.trim_end().len());
            let _ = write!(out, "\n\n### {title}\n\n");
            for item in items {
                item.write(repo, &mut out);
            }
        }
        out.truncate(out.trim_end().len());
        out.push('\n');
        if self.entries.is_empty() {
            let only_dependencies = self.left_out.iter().any(|l| l.reason == ONLY_DEPENDENCIES);
            out.push_str(if only_dependencies {
                "\n_Only dependency updates._\n"
            } else {
                "\n_No changes that users notice._\n"
            });
        }
        out
    }
}

/// Where an entry stands in the changelog.
struct Place {
    section: usize,
    rank: u8,
}

impl Place {
    const TITLES: [&'static str; 6] = [
        "Before you upgrade",
        "Security",
        "Added",
        "Changed",
        "Deprecated",
        "Fixed",
    ];

    fn of(entry: &Entry) -> Self {
        let acts = entry.upgrade.is_some() && entry.kind != Kind::Deprecated;
        let section = match entry.kind {
            Kind::Breaking | Kind::Removed => 0,
            _ if acts => 0,
            Kind::Security => 1,
            Kind::Added => 2,
            Kind::Changed => 3,
            Kind::Deprecated => 4,
            Kind::Fixed => 5,
        };
        let rank = match entry.kind {
            _ if section != 0 => 0,
            _ if entry.experimental => 3,
            Kind::Breaking => 0,
            Kind::Removed => 1,
            _ => 2,
        };
        Self { section, rank }
    }
}

impl Item {
    fn write(&self, repo: Option<&Repo>, out: &mut String) {
        let Entry {
            kind,
            experimental,
            text,
            upgrade,
            removal,
            package,
            ..
        } = &self.entry;
        out.push_str("- ");
        if *experimental {
            out.push_str("**Experimental:** ");
        } else if matches!(kind, Kind::Breaking | Kind::Removed) {
            let _ = write!(out, "**{kind}:** ");
        }
        if let Some(package) = package {
            let _ = write!(out, "`{package}`: ");
        }
        let (step, code) = match upgrade.as_deref() {
            Some(upgrade) => entry::split_code(upgrade),
            None => ("", ""),
        };
        let removal = removal
            .as_ref()
            .map(|r| format!("Removal planned for {r}."));
        let sentences = [text.as_str(), step, removal.as_deref().unwrap_or_default()];
        let sentences: Vec<&str> = sentences.into_iter().filter(|s| !s.is_empty()).collect();
        for (i, sentence) in sentences.iter().enumerate() {
            out.push_str(sentence);
            if i + 1 < sentences.len() {
                out.push_str(if sentence.ends_with(['.', '!', '?', ':']) {
                    " "
                } else {
                    ". "
                });
            }
        }
        let references = self.references(repo);
        if !references.is_empty() {
            let _ = write!(out, " ({references})");
        }
        out.push('\n');
        if !code.is_empty() {
            out.push('\n');
            for line in code.lines() {
                let _ = writeln!(out, "{}", format!("  {line}").trim_end());
            }
            out.push('\n');
        }
    }

    fn references(&self, repo: Option<&Repo>) -> String {
        let link = |name: String, url: Option<String>| match url {
            Some(url) => format!("[{name}]({url})"),
            None => name,
        };
        if self.changes.is_empty() {
            let commits = self.commits.iter().map(|sha| {
                let name = short(sha).to_string();
                link(name, repo.map(|repo| repo.commit_url(sha)))
            });
            return commits.collect::<Vec<_>>().join(", ");
        }
        let changes = self.changes.iter().map(|number| {
            let name = repo.map_or(ForgeKind::GitHub, |repo| repo.kind);
            link(
                name.change_ref(*number),
                repo.map(|repo| repo.change_request_url(*number)),
            )
        });
        changes.collect::<Vec<_>>().join(", ")
    }
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// Make a title look like the text of an entry. It isn't Markdown, but people write
/// code in it.
fn sentence(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    // A name such as `hk.pkl` stays as it is.
    let first = title.split(' ').next().unwrap_or_default();
    let mut rest = title;
    if first.chars().all(|c| c.is_alphabetic() || c == '\'')
        && let Some(c) = first.chars().next()
    {
        out.extend(c.to_uppercase());
        rest = &title[c.len_utf8()..];
    }
    while let Some(c) = rest.chars().next() {
        let length = match c {
            '`' => {
                let ticks = rest.len() - rest.trim_start_matches('`').len();
                ticks + code_length(&rest[ticks..], ticks).unwrap_or(0)
            }
            // Otherwise a website takes it for HTML or emphasis.
            '<' | '*' => {
                out.push('\\');
                1
            }
            _ => c.len_utf8(),
        };
        out.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    out
}

/// The length of code up to and including its end, which has as many backticks as its
/// beginning.
fn code_length(text: &str, ticks: usize) -> Option<usize> {
    let mut end = 0;
    while let Some(start) = text[end..].find('`') {
        let run = &text[end + start..];
        let length = run.len() - run.trim_start_matches('`').len();
        end += start + length;
        if length == ticks {
            return Some(end);
        }
    }
    None
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;
