//! What git knows about releases.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use crate::error::{Error, Result};

static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+(?:\.[0-9]+)+").unwrap());

/// A version after a `v` that reaches the end of the tag.
static V_VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[^0-9A-Za-z])v[0-9]+(?:\.[0-9]+)+$").unwrap());

/// Build metadata after a version, as in `v1.0.0+build.5`.
static BUILD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9])\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*$").unwrap());

/// Whether a tag is a finished version, such as `v1.2.3` or `cli/v1.2.3`. A moving
/// tag such as `v1` is none, and neither is a prerelease such as `v2.0.0-1.2`,
/// because people who wait for the release never saw it. The name in front can have
/// a dotted number of its own, as in `python3.12-v1.2.3`.
fn is_version_tag(tag: &str) -> bool {
    let tag = &*BUILD.replace(tag, "$1");
    V_VERSION.is_match(tag) || VERSION.find(tag).is_some_and(|v| v.end() == tag.len())
}

/// The commit of a pull request, if a release contains it.
pub fn released_pull_request(root: &Path, number: u64) -> Result<Option<Commit>> {
    full_history(root)?;
    let tags = release_tags(root)?;
    if tags.is_empty() {
        return Ok(None);
    }
    pull_request(root, &tags, number)
}

/// The commit of a pull request among those that `revisions` lists, one in each line.
pub fn pull_request(root: &Path, revisions: &str, number: u64) -> Result<Option<Commit>> {
    let commits = log(
        root,
        &[
            "--stdin",
            "--fixed-strings",
            &format!("--grep=(#{number})"),
            &format!("--grep=Merge pull request #{number} from "),
            &format!("--grep=!{number}"),
        ],
        Some(revisions),
    )?;
    // Other commits can mention the number too, such as a revert.
    Ok(commits
        .into_iter()
        .find(|commit| super::preview::number(commit) == Some(number)))
}

/// All releases, one in each line, as `git log --stdin` reads them.
pub fn release_tags(root: &Path) -> Result<String> {
    Ok(version_tags(&git(root, &["tag", "--list"], None)?))
}

/// The first release with this commit.
pub fn first_release(root: &Path, commit: &str) -> Result<Option<String>> {
    let tags = git(root, &["tag", "--contains", commit], None)?;
    let releases = releases(&tags);
    let first = releases
        .iter()
        .min_by_key(|(name, tag)| (!name.is_empty(), version(tag).map(numbers)));
    Ok(first.map(|(_, tag)| tag.to_string()))
}

/// Whether a release contains this commit, or `None` if git doesn't know it.
pub fn is_released(root: &Path, commit: &str) -> Result<Option<bool>> {
    full_history(root)?;
    if crate::git::verify_ref(root, commit).is_err() {
        return Ok(None);
    }
    let tags = git(root, &["tag", "--contains", commit], None)?;
    Ok(Some(!version_tags(&tags).is_empty()))
}

/// The files that differ between the branch and the place where it started.
pub fn changed_files(root: &Path, base: &str, head: &str) -> Result<Vec<String>> {
    full_history(root)?;
    let base = crate::git::verify_ref(root, base)?;
    let head = crate::git::verify_ref(root, head)?;
    let range = format!("{base}...{head}");
    // Without renames, git doesn't need the content of the files.
    let args = ["diff", "--name-only", "--no-renames", "-z", &range, "--"];
    Ok(git(root, &args, None)?
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(String::from)
        .collect())
}

#[derive(Debug)]
pub struct Commit {
    pub sha: String,
    pub is_merge: bool,
    pub message: String,
}

fn log(root: &Path, args: &[&str], input: Option<&str>) -> Result<Vec<Commit>> {
    let mut all = vec!["log", "-z", "--format=%H%n%P%n%B"];
    all.extend(args);
    Ok(git(root, &all, input)?
        .split('\0')
        .filter_map(|commit| {
            let mut lines = commit.splitn(3, '\n');
            Some(Commit {
                sha: lines.next().filter(|sha| !sha.is_empty())?.into(),
                is_merge: lines.next()?.contains(' '),
                message: lines.next()?.into(),
            })
        })
        .collect())
}

/// The commits of `head` that `base` doesn't have. A commit comes before its parents.
pub fn commits(root: &Path, base: Option<&str>, head: &str) -> Result<Vec<Commit>> {
    let without = base.map(|base| format!("^{base}"));
    let mut args = vec!["--topo-order", head];
    args.extend(without.as_deref());
    args.push("--");
    log(root, &args, None)
}

/// The commits up to `head` with a line that matches `pattern`.
pub fn commits_with_line(root: &Path, head: &str, pattern: &str) -> Result<Vec<Commit>> {
    let pattern = format!("--grep={pattern}");
    log(root, &["-E", "-i", &pattern, head, "--"], None)
}

/// The commits that a merge brought into one of its parents, which is the first one
/// unless `parent` names another.
pub fn merged_commits(root: &Path, merge: &str, parent: Option<&str>) -> Result<HashSet<String>> {
    let parents = parents(root, merge)?;
    let named = parent.and_then(|parent| parents.iter().find(|p| p.starts_with(parent)));
    let without = named.or(parents.first()).map_or(merge, |p| p);
    let without = format!("^{without}");
    let commits = git(root, &["rev-list", merge, &without, "--"], None)?;
    Ok(commits.lines().map(String::from).collect())
}

/// The commit on the main line of `head` that merged this one, if it isn't on it itself.
pub fn merged_by(root: &Path, commit: &str, head: &str) -> Result<Option<String>> {
    let main = git(root, &["rev-list", "--first-parent", head, "--"], None)?;
    if main.lines().any(|sha| sha == commit) {
        return Ok(None);
    }
    let range = format!("{commit}..{head}");
    let later = git(root, &["rev-list", "--ancestry-path", &range, "--"], None)?;
    let later: HashSet<&str> = later.lines().collect();
    let mut merges = main.lines().filter(|sha| later.contains(sha));
    // The oldest is the last one.
    Ok(merges.next_back().map(String::from))
}

/// Whether a commit is `head` or came before it.
pub fn contains(root: &Path, head: &str, commit: &str) -> Result<bool> {
    let missing = git(
        root,
        &["rev-list", "-1", commit, &format!("^{head}"), "--"],
        None,
    )?;
    Ok(missing.trim().is_empty())
}

/// The commits that changed files in a directory, the newest first, with the letter that
/// git uses for the kind of change. With a pattern, only those count that add or remove a
/// line that matches it.
///
/// Usually git leaves out branches whose files a merge didn't take, so this is where the
/// files come from. `is_full` includes those too, such as a release branch that added and
/// used a file.
#[allow(clippy::type_complexity)]
pub fn touched(
    root: &Path,
    revisions: &str,
    directory: &str,
    pattern: Option<&str>,
    is_full: bool,
) -> Result<Vec<(String, Vec<(char, String)>)>> {
    if revisions.trim().is_empty() {
        return Ok(Vec::new());
    }
    let pattern = pattern.map(|pattern| format!("-G{pattern}"));
    let mut args = vec![
        "log",
        "--stdin",
        "--topo-order",
        "--no-renames",
        // For a merge, this only has what none of its parents has.
        "-c",
        "--name-status",
        "-z",
        "--format=%H",
    ];
    if is_full {
        args.push("--full-history");
    }
    if let Some(pattern) = &pattern {
        args.extend(["-i", pattern]);
    }
    args.extend(["--", directory]);
    let log = git(root, &args, Some(revisions))?;
    let mut commits: Vec<(String, Vec<(char, String)>)> = Vec::new();
    let mut parts = log.split('\0').map(str::trim).filter(|p| !p.is_empty());
    while let Some(part) = parts.next() {
        // A merge has a letter for each parent.
        let first = part.chars().next().filter(char::is_ascii_uppercase);
        let Some(first) = first else {
            commits.push((part.into(), Vec::new()));
            continue;
        };
        let status = if part.chars().all(|c| c == first) {
            first
        } else {
            'M'
        };
        let path = parts.next().unwrap_or_default().to_string();
        if let Some((_, files)) = commits.last_mut() {
            files.push((status, path));
        }
    }
    Ok(commits)
}

pub fn parents(root: &Path, commit: &str) -> Result<Vec<String>> {
    let parents = git(root, &["rev-parse", &format!("{commit}^@")], None)?;
    Ok(parents.lines().map(String::from).collect())
}

/// What two commits have together, unless they conflict.
pub fn merged_tree(root: &Path, one: &str, other: &str) -> Option<String> {
    let tree = git(root, &["merge-tree", "--write-tree", one, other], None).ok()?;
    Some(tree.lines().next()?.into())
}

/// The commits of `head` that changed a file, the newest first. A merge is one of them if
/// none of its parents has the same content.
pub fn changes_of(root: &Path, base: Option<&str>, head: &str, file: &str) -> Result<Vec<String>> {
    let without = base.map(|base| format!("^{base}"));
    let mut args = vec!["log", "--topo-order", "--format=%H", head];
    args.extend(without.as_deref());
    args.extend(["--", file]);
    Ok(git(root, &args, None)?.lines().map(String::from).collect())
}

/// The files that a commit changed. A merge has none.
pub fn commit_files(root: &Path, commit: &str) -> Result<Vec<String>> {
    let args = [
        "diff-tree",
        "--root",
        "--no-commit-id",
        "--no-renames",
        "--name-only",
        "-r",
        "-z",
        commit,
        "--",
    ];
    Ok(names(&git(root, &args, None)?))
}

/// The files that a commit changed itself. For a merge, these are the ones that are
/// different from what they were in each of its parents.
pub fn own_files(root: &Path, commit: &str) -> Result<Vec<String>> {
    let args = ["diff-tree", "--root", "--no-commit-id", "--no-renames"];
    let args = [&args[..], &["--name-only", "-r", "-c", "-z", commit, "--"]].concat();
    Ok(names(&git(root, &args, None)?))
}

/// The files that a commit changed. For a merge, these are the ones that it changed on
/// the branch that it was made on.
pub fn files_since_parent(root: &Path, commit: &str) -> Result<Vec<String>> {
    let parents = parents(root, commit)?;
    let Some(parent) = parents.first() else {
        return commit_files(root, commit);
    };
    let args = ["diff-tree", "--no-renames", "--name-only", "-r", "-z"];
    let args = [&args[..], &[parent, commit, "--"]].concat();
    Ok(names(&git(root, &args, None)?))
}

fn names(output: &str) -> Vec<String> {
    let names = output.split('\0').filter(|name| !name.is_empty());
    names.map(String::from).collect()
}

pub fn commit_date(root: &Path, commit: &str) -> Result<String> {
    let args = ["show", "--no-patch", "--format=%cs", commit, "--"];
    Ok(git(root, &args, None)?.trim().into())
}

pub fn is_tag(root: &Path, name: &str) -> bool {
    // `rev-parse` would also accept `v1.0.0~1`.
    let tag = format!("refs/tags/{name}");
    git(root, &["show-ref", "--verify", "--quiet", "--", &tag], None).is_ok()
}

/// The version at the end of a release's tag, without a `v`.
pub fn version(tag: &str) -> Option<&str> {
    split_tag(tag).map(|(_, version)| version)
}

/// The name in front of the version, and the version.
fn split_tag(tag: &str) -> Option<(&str, &str)> {
    if !is_version_tag(tag) {
        return None;
    }
    let end = BUILD.find(tag).map_or(tag.len(), |m| m.start() + 1);
    let start = tag[..end]
        .rfind(|c: char| !c.is_ascii_digit() && c != '.')
        .map_or(0, |i| i + tag[i..].chars().next().map_or(1, char::len_utf8));
    let name = &tag[..start];
    Some((name.strip_suffix('v').unwrap_or(name), &tag[start..]))
}

/// The parts of a version, to compare it with another one.
pub fn numbers(version: &str) -> Vec<u64> {
    let version = version.trim_start_matches('v');
    // A finished release comes after its prereleases.
    let version = version.split(['-', '+']).next().unwrap_or_default();
    let mut numbers: Vec<u64> = version
        .split(|c: char| !c.is_ascii_digit())
        .map_while(|part| part.parse().ok())
        .collect();
    // 3.0 and 3.0.0 are the same version.
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    numbers
}

/// The last release that `head` contains. It belongs to the same program as `tag`.
/// Without a tag, it's the one whose tags have no name in front, if there is one.
pub fn release_before(root: &Path, head: &str, tag: Option<&str>) -> Result<Option<String>> {
    let args = ["tag", "--merged", head, "--no-contains", head];
    let mut args = args.to_vec();
    if !tag.is_some_and(|tag| is_tag(root, tag)) {
        // A release of `head` itself leaves nothing for the next one.
        args.truncate(3);
    }
    let tags = git(root, &args, None)?;
    let mut releases = releases(&tags);
    // `git tag --sort` compares the whole tag, so `v1.0.0` would come after `1.1.0`.
    releases.sort_by_cached_key(|(_, tag)| Reverse(version(tag).map(numbers)));
    let find = |name: &str| releases.iter().find(|(n, _)| *n == name);
    if let Some((name, _)) = tag.and_then(split_tag) {
        return Ok(find(name).map(|(_, tag)| tag.to_string()));
    }
    if let Some((_, tag)) = find("") {
        return Ok(Some(tag.to_string()));
    }
    let Some((name, tag)) = releases.first() else {
        return Ok(None);
    };
    if releases.iter().any(|(other, _)| other != name) {
        return Err(Error::Git(
            "the releases of this repository have different names, so it isn't clear which one \
             was the last. Name its tag with `--from`"
                .into(),
        ));
    }
    Ok(Some(tag.to_string()))
}

/// The release whose tag is on this commit, if that is clear.
pub fn release_at(root: &Path, commit: &str) -> Result<Option<String>> {
    let tags = git(root, &["tag", "--points-at", commit], None)?;
    let releases = releases(&tags);
    let unnamed = releases.iter().find(|(name, _)| name.is_empty());
    let only = releases.first().filter(|_| releases.len() == 1);
    Ok(unnamed.or(only).map(|(_, tag)| tag.to_string()))
}

/// The tags that are releases, each with the name in front of its version.
fn releases(tags: &str) -> Vec<(&str, &str)> {
    tags.lines()
        .filter_map(|tag| Some((split_tag(tag)?.0, tag)))
        .collect()
}

fn version_tags(tags: &str) -> String {
    tags.lines()
        .filter(|tag| is_version_tag(tag))
        .map(|tag| format!("refs/tags/{tag}\n"))
        .collect()
}

pub fn full_history(root: &Path) -> Result<()> {
    if crate::git::is_shallow(root)? {
        return Err(Error::Git(
            "this needs the full history and this is a shallow clone. \
             In GitHub Actions, set `fetch-depth: 0` on actions/checkout"
                .into(),
        ));
    }
    Ok(())
}

pub fn git(root: &Path, args: &[&str], input: Option<&str>) -> Result<String> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Git reads all of it before it writes anything.
    let written = child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(input.unwrap_or_default().as_bytes());
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output()?;
    if !status.success() {
        return Err(Error::Git(format!(
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&stderr).trim()
        )));
    }
    written?;
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::{is_version_tag, split_tag};

    #[test]
    fn only_finished_versions_are_releases() {
        for tag in [
            "v1.2.3",
            "1.2",
            "cli/v1.2.3",
            "aube-codes-v2.13.0",
            "vfox-2026.12.1",
            "python3.12-v1.2.3",
            "v1.0.0+build.5",
            "1.0.0+20261230",
            "c++-v1.2.3",
        ] {
            assert!(is_version_tag(tag), "{tag}");
        }
        for tag in [
            "v1",
            "nightly",
            "v2.0.0-beta.1",
            "v2.0.0-1.2",
            "v2.0.0-rc1",
            "cli/v2.0.0-1.2.3",
            "v2.0.0-beta.1.2",
            "v2.0.0-1.2+build.5",
            "v2.0.0-rc1+1.2",
        ] {
            assert!(!is_version_tag(tag), "{tag}");
        }
    }

    #[test]
    fn a_tag_has_a_name_and_a_version() {
        for (tag, name, version) in [
            ("v1.2.3", "", "1.2.3"),
            ("1.2", "", "1.2"),
            ("cli/v1.2.3", "cli/", "1.2.3"),
            ("vfox-2026.12.1", "vfox-", "2026.12.1"),
            ("python3.12-v1.2.3", "python3.12-", "1.2.3"),
            ("v1.0.0+build.5", "", "1.0.0+build.5"),
        ] {
            assert_eq!(split_tag(tag), Some((name, version)), "{tag}");
        }
        assert_eq!(split_tag("v2.0.0-beta.1"), None);
    }
}
