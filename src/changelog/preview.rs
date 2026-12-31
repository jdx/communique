//! What the changelog of the next release says, from the commits since the last one.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::entry::{self, Entry, Kind, Source};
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
    };
    let date = history::commit_date(root, &head)?;
    preview.collect(root, &changes)?;
    preview.find_due_removals(root, &head, &date)?;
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
    /// Reverts of nothing but these changes.
    complete: HashSet<usize>,
}

impl Reverts {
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
                reverts.undone.insert(target, i);
                // What a merge brought in is gone with it.
                let commit = changes[target].commit;
                if commit.is_merge {
                    for sha in history::merged_commits(root, &commit.sha, parent)? {
                        match by_sha.get(sha.as_str()) {
                            Some(merged) => {
                                reverts.undone.insert(*merged, i);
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

impl Preview {
    /// `changes` starts with the newest one.
    fn collect(&mut self, root: &Path, changes: &[Change<'_>]) -> Result<()> {
        let reverts = Reverts::find(root, changes)?;
        // Commits without a section that a merge describes, and the merge.
        let mut described: HashMap<usize, usize> = HashMap::new();
        // Which entries came from a change, and which changes it names in `Part of`.
        let mut items: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut parts: Vec<(usize, u64)> = Vec::new();

        for (i, change) in changes.iter().enumerate() {
            if let Some(revert) = reverts.undone.get(&i) {
                let name = changes[*revert].name();
                self.left_out
                    .push(change.left_out(format!("{name} reverted it before a release")));
                continue;
            }
            if let Some(merge) = described.get(&i) {
                let name = changes[*merge].name();
                self.left_out
                    .push(change.left_out(format!("{name} describes it")));
                continue;
            }
            let section = match entry::parse(&change.commit.message, Source::Commit) {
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
                if section.is_none() {
                    self.left_out
                        .push(change.left_out("the merged commits speak for themselves"));
                    continue;
                }
                // The section speaks for the commits that this one merged, unless they
                // have one of their own.
                let merged = history::merged_commits(root, &change.commit.sha, None)?;
                for (j, other) in changes.iter().enumerate().skip(i + 1) {
                    if merged.contains(&other.commit.sha)
                        && matches!(
                            entry::parse(&other.commit.message, Source::Commit),
                            Ok(None)
                        )
                    {
                        described.entry(j).or_insert(i);
                    }
                }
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
                self.left_out
                    .push(change.left_out("users don't notice it, says its description"));
            }
            for entry in section.entries {
                items.entry(i).or_default().push(self.entries.len());
                self.entries.push(change.item(entry, false));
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

    /// Look for announced removals whose time has come, so that nobody forgets them.
    fn find_due_removals(&mut self, root: &Path, head: &str, date: &str) -> Result<()> {
        let last = self.version.as_deref();
        let last = last.or_else(|| self.from.as_deref().and_then(history::version));
        let mut due = Vec::new();
        for commit in history::commits_with_line(root, head, "^[[:space:]]*Removal:")? {
            // `Removed #123` needs the number, so a reminder without one would stay forever.
            let Some(change) = Change::new(&commit).number else {
                continue;
            };
            let Ok(Some(section)) = entry::parse(&commit.message, Source::Commit) else {
                continue;
            };
            for entry in section.entries {
                let Some(removal) = entry.removal else {
                    continue;
                };
                let reached = if entry::DATE.is_match(&removal) {
                    removal.as_str() <= date
                } else {
                    last.is_some_and(|last| history::numbers(&removal) <= history::numbers(last))
                };
                if reached {
                    let text = entry.text;
                    due.push((
                        commit.sha.clone(),
                        DueRemoval {
                            change,
                            text,
                            removal,
                        },
                    ));
                }
            }
        }
        if due.is_empty() {
            return Ok(());
        }

        // Announcements and removals can be undone at any time, also after a release.
        let commits = history::commits(root, None, head)?;
        let changes: Vec<Change<'_>> = commits.iter().map(Change::new).collect();
        let reverts = Reverts::find(root, &changes)?;
        let undone: HashSet<&str> = reverts
            .undone
            .keys()
            .map(|i| changes[*i].commit.sha.as_str())
            .collect();
        let mut removed = HashSet::new();
        for commit in history::commits_with_line(root, head, "^[[:space:]]*[-*+] Removed.*#[0-9]")?
        {
            if !undone.contains(commit.sha.as_str())
                && let Ok(Some(section)) = entry::parse(&commit.message, Source::Commit)
            {
                removed.extend(section.entries.iter().filter_map(|e| e.announced_in));
            }
        }
        self.removals_due = due
            .into_iter()
            .filter(|(sha, due)| !undone.contains(sha.as_str()) && !removed.contains(&due.change))
            .map(|(_, due)| due)
            .collect();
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

    fn notes(&self, explain: bool) -> Vec<String> {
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
            Some(code) if code.starts_with("```") || code.starts_with("~~~") => ("", code),
            Some(upgrade) => upgrade.split_once("\n\n").unwrap_or((upgrade, "")),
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
        let _ = writeln!(out, " ({})", self.references(repo));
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
