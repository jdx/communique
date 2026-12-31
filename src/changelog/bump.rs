//! Which part of the version the commits since the last release change.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::entry::{self, Kind, Source};
use super::{TITLE, files, history, preview};
use crate::error::Result;

static BREAKING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^BREAKING[ -]CHANGE: ").unwrap());

/// The smallest one comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Bump {
    Fix,
    Feature,
    Breaking,
}

impl Bump {
    fn of(message: &str) -> Self {
        let message = message.trim();
        let title = message.lines().next().unwrap_or_default();
        let parts = TITLE.captures(title);
        let kind = parts.as_ref().map(|parts| &parts[1]);
        let says_breaking = || {
            entry::parse(message, Source::Commit).is_ok_and(|section| {
                section.is_some_and(|section| {
                    let mut entries = section.entries.iter();
                    entries.any(|e| e.kind == Kind::Breaking && !e.experimental)
                })
            })
        };
        if parts.as_ref().is_some_and(|parts| parts.get(3).is_some())
            || BREAKING.is_match(message)
            || says_breaking()
        {
            return Self::Breaking;
        }
        match kind {
            Some(kind) if kind.eq_ignore_ascii_case("feat") => Self::Feature,
            _ => Self::Fix,
        }
    }
}

/// Whether the title of a commit says that users notice it.
pub fn is_for_users(message: &str) -> bool {
    let title = message.trim().lines().next().unwrap_or_default();
    let kind = TITLE.captures(title).map(|parts| parts[1].to_lowercase());
    let kinds = ["feat", "fix", "perf", "revert", "security"];
    Bump::of(message) == Bump::Breaking || kind.is_some_and(|kind| kinds.contains(&&*kind))
}

/// The biggest change since `from` among the commits for which `counts` is true, or
/// nothing if there is no such commit. It gets the message and the changed files.
/// With `every_entry`, a breaking entry in `changes/` counts whatever it is about.
pub fn bump(
    root: &Path,
    from: &str,
    every_entry: bool,
    counts: impl Fn(&str, &[String]) -> bool,
) -> Result<Option<Bump>> {
    let commits = history::commits(root, Some(from), "HEAD")?;
    let mut counted = HashSet::new();
    for commit in &commits {
        let files = history::own_files(root, &commit.sha)?;
        if counts(&commit.message, &files) {
            counted.insert(commit.sha.as_str());
        }
    }
    // The message of a merge can say more than those of the commits that it brought in.
    // Commits that are released already don't count, as when a release is merged back.
    let mut merges = HashSet::new();
    for commit in commits.iter().filter(|commit| commit.is_merge) {
        let merged = history::merged_commits(root, &commit.sha, None)?;
        if merged.iter().any(|sha| counted.contains(sha.as_str())) {
            merges.insert(commit.sha.as_str());
        }
    }
    counted.extend(merges);

    let counted_commits = commits.iter().filter(|c| counted.contains(c.sha.as_str()));
    let biggest = counted_commits.map(|c| Bump::of(&c.message)).max();
    if biggest == Some(Bump::Breaking) || biggest.is_none() && !every_entry {
        return Ok(biggest);
    }
    // An entry in `changes/` can say that a change breaks something after all.
    for item in preview(root, None, Some(from))?.entries {
        if item.entry.kind != Kind::Breaking || item.entry.experimental {
            continue;
        }
        let mut is_counted =
            every_entry || item.commits.iter().any(|c| counted.contains(c.as_str()));
        if !is_counted && item.file.is_some() {
            // Nothing says what an entry is about if it was added on its own.
            for commit in &item.commits {
                let files = history::files_since_parent(root, commit)?;
                is_counted |= !files.is_empty() && files.iter().all(|file| files::is_file(file));
            }
        }
        if is_counted {
            return Ok(Some(Bump::Breaking));
        }
    }
    Ok(biggest)
}

#[cfg(test)]
mod tests {
    use super::Bump;

    #[test]
    fn the_message_says_how_big_a_change_is() {
        for (message, bump) in [
            ("fix: x", Bump::Fix),
            ("Update x", Bump::Fix),
            ("revert: feat: x", Bump::Fix),
            ("revert!: x", Bump::Breaking),
            ("feature: x", Bump::Fix),
            ("feat: x (#1)", Bump::Feature),
            ("feat(api): x", Bump::Feature),
            ("feat!: x", Bump::Breaking),
            ("chore(deps)!: x", Bump::Breaking),
            ("fix: x\n\nText\n\nBREAKING CHANGE: y", Bump::Breaking),
            ("fix: x\n\nBREAKING-CHANGE: y", Bump::Breaking),
            ("fix: x\n\nThis is no BREAKING CHANGE: y", Bump::Fix),
            (
                "fix: x\n\n## Changelog\n\n- Breaking: x\n  Upgrade: y",
                Bump::Breaking,
            ),
            (
                "feat: x\n\n## Changelog\n\n- Breaking (experimental): x\n  Upgrade: y",
                Bump::Feature,
            ),
        ] {
            assert_eq!(Bump::of(message), bump, "{message}");
        }
    }
}
