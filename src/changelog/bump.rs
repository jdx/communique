//! Which part of the version the commits since the last release change.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::TITLE;
use super::entry::{self, Kind, Source};
use super::history::{self, Commit};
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

/// The biggest change since `from` among the commits that changed a file for which
/// `counts` is true, or nothing if there is no such commit.
pub fn bump(root: &Path, from: &str, counts: impl Fn(&str) -> bool) -> Result<Option<Bump>> {
    let mut biggest = None;
    for Commit {
        sha,
        is_merge,
        message,
    } in history::commits(root, Some(from), "HEAD")?
    {
        // What a merge brought in has commits of its own.
        if !is_merge && history::commit_files(root, &sha)?.iter().any(|f| counts(f)) {
            biggest = biggest.max(Some(Bump::of(&message)));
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
