//! Changelog entries that are written with the change.
//!
//! Every pull request says in a `## Changelog` section of its description what
//! changes for users. `changelog check` reads that section. It calls no model and
//! needs no token.

mod bump;
mod entry;
mod files;
mod history;
mod preview;
mod write;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
pub use bump::{Bump, bump, is_for_users};
use entry::{Entry, Kind, Section, Source};
pub use files::edit;
pub use history::version as version_of_tag;
pub use preview::preview;
pub use write::write;

/// The skill for agents is also the guide for everybody else.
const SKILL: &str = include_str!("../../skills/communique-pr/SKILL.md");

/// Types of changes that users normally notice.
const TYPES_WITH_ENTRY: [&str; 4] = ["feat", "fix", "perf", "security"];

const EXAMPLE: &str = "\
Add a section like this to the description of the pull request:

```md
## Changelog

- Fixed: `example run` no longer stops when the config file is empty.
```

If users don't notice the change, write `None` instead of the list. \
`communique changelog guide` explains the format.";

/// The guide as plain Markdown, without the skill's metadata.
pub fn guide() -> &'static str {
    SKILL
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .map_or(SKILL, |(_, text)| text.trim_start())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Serialize)]
pub struct Problem {
    pub level: Level,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Failed,
}

/// The result, printed as JSON with `--json`.
#[derive(Debug, Serialize)]
pub struct Report {
    pub status: Status,
    pub message: String,
    pub entries: Vec<Entry>,
    pub part_of: Vec<u64>,
    pub problems: Vec<Problem>,
}

impl Report {
    /// Report the errors, but don't fail because of them.
    pub fn only_warn(&mut self) {
        self.status = Status::Ok;
        for problem in &mut self.problems {
            problem.level = Level::Warning;
        }
    }

    pub fn print(&self, json: bool) -> Result<()> {
        if json {
            println!("{}", serde_json::to_string(self)?);
            return Ok(());
        }
        for Problem {
            level,
            message,
            help,
        } in &self.problems
        {
            let level = match level {
                Level::Error => "error",
                Level::Warning => "warning",
            };
            println!("{level}: {message}");
            if let Some(help) = help {
                println!("\n{help}\n");
            }
        }
        println!("{}", self.message);
        Ok(())
    }
}

/// A pull request, or one that is about to be opened.
#[derive(Debug, Default)]
pub struct Change {
    pub number: Option<u64>,
    /// Without a title, only the section itself is checked.
    pub title: Option<String>,
    pub description: String,
    /// Commits between which the changed files are looked up.
    pub range: Option<(String, String)>,
}

#[derive(Deserialize)]
struct Event {
    pull_request: Option<EventPullRequest>,
}

#[derive(Deserialize)]
struct EventPullRequest {
    number: u64,
    title: String,
    body: Option<String>,
    base: EventCommit,
    head: EventCommit,
}

#[derive(Deserialize)]
struct EventCommit {
    sha: String,
}

impl Change {
    /// Read the pull request of a GitHub Actions run, or `None` if the run
    /// belongs to something else, such as a merge queue.
    fn from_event(json: &str) -> Result<Option<Self>> {
        let event: Event = serde_json::from_str(json)?;
        Ok(event.pull_request.map(|pr| Self {
            number: Some(pr.number),
            title: Some(pr.title),
            description: pr.body.unwrap_or_default(),
            range: Some((pr.base.sha, pr.head.sha)),
        }))
    }
}

/// Run `changelog check`. `event` is the file with the event of a GitHub Actions
/// run. A description that is passed directly comes first.
pub fn run_check(
    root: &Path,
    description: Option<PathBuf>,
    title: Option<String>,
    event: Option<PathBuf>,
) -> Result<Report> {
    let change = match (description, event) {
        (Some(path), _) => {
            let description = if path == Path::new("-") {
                let mut text = String::new();
                std::io::stdin().read_to_string(&mut text)?;
                text
            } else {
                xx::file::read_to_string(&path)?
            };
            Change {
                title,
                description,
                range: crate::git::verify_ref(root, "origin/HEAD")
                    .ok()
                    .map(|base| (base, "HEAD".into())),
                ..Default::default()
            }
        }
        (None, Some(path)) => match Change::from_event(&xx::file::read_to_string(&path)?)? {
            Some(change) => change,
            None => {
                return Ok(Report {
                    status: Status::Ok,
                    message:
                        "This run doesn't belong to a pull request, so there is nothing to check."
                            .into(),
                    entries: Vec::new(),
                    part_of: Vec::new(),
                    problems: Vec::new(),
                });
            }
        },
        (None, None) => {
            return Err(Error::Config(
                "name a file with the description of the pull request, or `-` for standard input"
                    .into(),
            ));
        }
    };
    check(root, &change)
}

static TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z]+)(?:\(([^)]*)\))?(!)?: ").unwrap());
static ADVISORY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(RUSTSEC-|GHSA-|CVE-)[0-9A-Za-z]").unwrap());
static MAJOR_UPDATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bto v?[0-9]+(\.0)*$").unwrap());
static REVERTED_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*Reverts (?:[\w.-]+/[\w.-]+)?#([0-9]+)").unwrap());
static REVERTED_COMMIT: LazyLock<Regex> =
    // For a merge, git also names the parent that stays.
    LazyLock::new(|| {
        Regex::new(
            r"This reverts commit ([0-9a-f]{7,64})(?:,\s+reversing\s+changes\s+made\s+to\s+([0-9a-f]{7,64}))?",
        )
        .unwrap()
    });
/// Phrases that seldom appear unless users have to act.
static SIGNS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:(no |not a |non-)?(breaking change)|behaviou?r change|(?:old|previous) behaviou?r|now (?:fails?|rejects?|requires?|refuses?))\b",
    )
    .unwrap()
});

/// Whether a pull request needs a section, and why.
enum Need {
    Yes(String),
    No(String),
}

pub fn check(root: &Path, change: &Change) -> Result<Report> {
    let title = change.title.as_deref().map(str::trim);
    let parts = title.and_then(|t| TITLE.captures(t));
    let part = |i| parts.as_ref().and_then(|p| p.get(i)).map(|m| m.as_str());
    let scope = part(2).unwrap_or_default();
    let breaking = part(3).is_some();

    let mut unknown_files = None;
    let files = match &change.range {
        Some((base, head)) => match history::changed_files(root, base, head) {
            Ok(files) => Some(files),
            // Only these need them to decide anything.
            Err(error) if matches!(scope, "deps" | "deps-dev") => return Err(error),
            Err(error) => {
                unknown_files = Some(error);
                None
            }
        },
        None => None,
    };
    let all_files = |matches: &dyn Fn(&str) -> bool| {
        files
            .as_ref()
            .is_some_and(|f| !f.is_empty() && f.iter().all(|f| matches(f)))
    };
    let only_dependencies =
        matches!(scope, "deps" | "deps-dev") && all_files(&|f| is_dependency_file(f));
    let only_entries = all_files(&files::is_file);
    let need = if only_entries {
        Need::No("No entry is needed, because only files in `changes/` changed.".into())
    } else {
        need(root, change, part(1), only_dependencies)?
    };
    let in_files = files::InPullRequest::find(root, change, files.as_deref().unwrap_or_default())?;

    let mut problems = Vec::new();
    let mut add = |level, message: String, help| {
        problems.push(Problem {
            level,
            message,
            help,
        });
    };
    let mut section = None;
    let mut readable = true;
    let mut found = entry::parse(&change.description, Source::Description);
    for file in in_files.own {
        match file.section {
            Err(problem) => {
                readable = false;
                add(Level::Error, format!("{problem}."), None);
            }
            // It's named after this pull request, so it counts instead of the description.
            Ok(section) if file.number.is_some() => found = Ok(Some(section)),
            Ok(section) => {
                if let Ok(found) = &mut found {
                    let found = found.get_or_insert_default();
                    found.none = false;
                    found.entries.extend(section.entries);
                }
            }
        }
    }
    for file in in_files.others {
        let messages = match &file.section {
            Err(problem) => vec![format!("{problem}.")],
            Ok(section) => {
                let released = match file.number {
                    Some(number) => files::already_released(root, number)?,
                    None => {
                        let base = change.range.as_ref().map_or("HEAD", |(base, _)| base);
                        files::released_in(root, base, &file.path)?.map(|release| {
                            format!(
                                "it belongs to {release}. Correct the section of that release in \
                                 the changelog instead."
                            )
                        })
                    }
                };
                match released {
                    Some(reason) => vec![format!("`{}` isn't possible: {reason}", file.path)],
                    None => check_history(root, file.number, section)?,
                }
            }
        };
        for message in messages {
            add(Level::Error, message, None);
        }
    }
    match found {
        Ok(found) => {
            // A file that can't be read is reported already.
            if found.is_none() && !readable {
            } else if found.is_none()
                && let Need::Yes(reason) = &need
            {
                add(
                    Level::Error,
                    format!("The description has no `## Changelog` section. {reason}"),
                    Some(EXAMPLE),
                );
                if let Some(error) = unknown_files {
                    add(
                        Level::Warning,
                        format!("Files in `changes/` couldn't be looked up: {error}"),
                        None,
                    );
                }
            } else if !only_entries {
                let says_breaking = found.as_ref().is_some_and(|s| {
                    s.entries
                        .iter()
                        .any(|e| e.kind == Kind::Breaking && !e.experimental)
                });
                if breaking && !says_breaking {
                    add(
                        Level::Error,
                        "The title has a `!`, but no entry is `Breaking`. Add one with an `Upgrade:` \
                         line, or remove the `!`. Changes of experimental features have none."
                            .into(),
                        None,
                    );
                } else if says_breaking && !breaking && title.is_some() {
                    add(
                        Level::Error,
                        "An entry is `Breaking`, but the title has no `!` before the colon, as in \
                         `feat!: `. If users only need to adjust something, use `Changed` with an \
                         `Upgrade:` line instead."
                            .into(),
                        None,
                    );
                }
            }
            section = found;
        }
        // The release notes of a dependency can have a heading of the same name. An
        // entry that is needed has to be right all the same, and so has the
        // `Breaking` one that belongs to a `!`.
        Err(found) => {
            let level = if only_dependencies && !breaking && matches!(need, Need::No(_)) {
                Level::Warning
            } else {
                Level::Error
            };
            readable = false;
            for message in found {
                add(level, message, None);
            }
        }
    }
    if let Some(section) = &section {
        for message in check_history(root, change.number, section)? {
            add(Level::Error, message, None);
        }
    }

    let tells_users = section.as_ref().is_some_and(|s| {
        !s.part_of.is_empty()
            || s.entries
                .iter()
                .any(|e| e.upgrade.is_some() || e.kind == Kind::Removed)
    });
    if readable && !tells_users && (section.is_some() || matches!(need, Need::Yes(_))) {
        let prose = entry::prose(&change.description);
        let sign = SIGNS
            .captures_iter(&prose)
            .find(|c| c.get(1).is_none())
            .map(|c| {
                c.get(2)
                    .unwrap_or_else(|| c.get(0).unwrap())
                    .as_str()
                    .to_string()
            });
        if let Some(sign) = sign {
            add(
                Level::Warning,
                format!(
                    "The description says \"{sign}\", but no entry tells users what to do. If they \
                     have to act, add an `Upgrade:` line. If something stops working, the entry is \
                     `Breaking`."
                ),
                None,
            );
        }
    }
    if only_dependencies
        && section.is_none()
        && title.is_some_and(|t| MAJOR_UPDATE.is_match(t))
        && files.iter().flatten().any(|f| !f.starts_with(".github/"))
    {
        add(
            Level::Warning,
            "This is a major update of a dependency. If users notice it, add a `## Changelog` section."
                .into(),
            None,
        );
    }

    let failed = problems.iter().any(|p| p.level == Level::Error);
    let message = match (&section, &need) {
        _ if failed => "The changelog section needs a change.".into(),
        (Some(s), _) if s.none => "Users don't notice this change, says the description.".into(),
        (Some(s), _) if s.entries.is_empty() => {
            "This belongs to a change that isn't released yet.".into()
        }
        (Some(s), _) if s.entries.len() == 1 => "Found 1 changelog entry.".into(),
        (Some(s), _) => format!("Found {} changelog entries.", s.entries.len()),
        (None, Need::Yes(reason) | Need::No(reason)) => reason.clone(),
    };
    let section = section.unwrap_or_default();
    Ok(Report {
        status: if failed { Status::Failed } else { Status::Ok },
        message,
        entries: section.entries,
        part_of: section.part_of,
        problems,
    })
}

fn need(root: &Path, change: &Change, kind: Option<&str>, only_dependencies: bool) -> Result<Need> {
    let Some(title) = change.title.as_deref().map(str::trim) else {
        return Ok(Need::Yes(String::new()));
    };
    if is_revert(title, kind, &change.description) {
        let released = if let Some(found) = REVERTED_NUMBER.captures(&change.description)
            && let Ok(number) = found[1].parse()
        {
            Some(history::released_pull_request(root, number)?.is_some())
        } else if let Some(found) = REVERTED_COMMIT.captures(&change.description) {
            history::is_released(root, &found[1])?
        } else {
            None
        };
        return Ok(match released {
            Some(false) => Need::No(
                "No entry is needed, because the reverted change was never released.".into(),
            ),
            Some(true) => Need::Yes(
                "The reverted change is already released, so users notice that it's gone.".into(),
            ),
            None => Need::Yes("It isn't clear whether the reverted change was released.".into()),
        });
    }
    let Some(kind) = kind else {
        return Ok(Need::Yes(
            "The title isn't a conventional commit, so it doesn't say whether users notice the change."
                .into(),
        ));
    };
    if only_dependencies && ADVISORY.is_match(title) {
        return Ok(Need::Yes(
            "The title names a security advisory, so users need to know about the update.".into(),
        ));
    }
    if !TYPES_WITH_ENTRY
        .iter()
        .any(|t| t.eq_ignore_ascii_case(kind))
    {
        return Ok(Need::No(format!(
            "No entry is needed for the type `{kind}`."
        )));
    }
    if only_dependencies {
        return Ok(Need::No(
            "No entry is needed, because only dependencies were updated.".into(),
        ));
    }
    Ok(Need::Yes(format!(
        "A change of the type `{kind}` needs one."
    )))
}

/// Whether this undoes another change. Git calls the revert of a revert `Reapply`, but
/// people also use that word for something new.
fn is_revert(title: &str, kind: Option<&str>, message: &str) -> bool {
    title.starts_with("Revert \"")
        || kind.is_some_and(|k| k.eq_ignore_ascii_case("revert"))
        || (title.starts_with("Reapply \"")
            && (REVERTED_COMMIT.is_match(message) || REVERTED_NUMBER.is_match(message)))
}

/// Compare the pull requests that a section names with the releases in git.
fn check_history(root: &Path, own_number: Option<u64>, section: &Section) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    for number in &section.part_of {
        if own_number == Some(*number) {
            problems.push(format!(
                "`Part of #{number}` names this pull request itself. Name the one with the entry."
            ));
        } else if history::released_pull_request(root, *number)?.is_some() {
            problems.push(format!(
                "`Part of #{number}` isn't possible, because #{number} is already released. Users have \
                 seen it without this change, so write an entry of its own."
            ));
        }
    }
    for entry in &section.entries {
        let Some(number) = entry.announced_in else {
            continue;
        };
        let Some(commit) = history::released_pull_request(root, number)? else {
            problems.push(format!(
                "`Removed #{number}` isn't possible, because no release contains #{number}. Users have \
                 to know about a removal in time. Otherwise it's `Breaking`."
            ));
            continue;
        };
        let announced = files::released_entries(root, number, &commit)?
            .iter()
            .any(|e| e.kind == Kind::Deprecated && e.removal.is_some());
        if !announced {
            problems.push(format!(
                "`Removed #{number}` isn't possible, because #{number} has no `Deprecated` entry with a \
                 `Removal:` line. Without an announcement, it's `Breaking`."
            ));
        }
    }
    Ok(problems)
}

/// Files that only say which versions of other software are used. CI doesn't
/// reach users either.
fn is_dependency_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.starts_with(".github/workflows/")
        || matches!(
            name,
            "Cargo.toml"
                | "Cargo.lock"
                | "package.json"
                | "package-lock.json"
                | "npm-shrinkwrap.json"
                | "pnpm-lock.yaml"
                | "pnpm-workspace.yaml"
                | "aube-lock.yaml"
                | "yarn.lock"
                | "bun.lock"
                | "bun.lockb"
                | "deno.lock"
                | "go.mod"
                | "go.sum"
                | "go.work.sum"
                | "Gemfile"
                | "Gemfile.lock"
                | "pyproject.toml"
                | "poetry.lock"
                | "uv.lock"
                | "requirements.txt"
                | "composer.json"
                | "composer.lock"
                | "flake.lock"
                | "mise.toml"
                | "mise.lock"
                | ".tool-versions"
        )
}

#[cfg(test)]
mod tests;
