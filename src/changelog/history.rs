//! What git knows about releases.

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

/// The commit message of a pull request, if a release contains it.
pub fn released_pull_request(root: &Path, number: u64) -> Result<Option<String>> {
    full_history(root)?;
    let tags = version_tags(&git(root, &["tag", "--list"], None)?);
    if tags.is_empty() {
        return Ok(None);
    }
    let reference = format!("(#{number})");
    let log = git(
        root,
        &[
            "log",
            "--stdin",
            "-z",
            "--format=%B",
            "--fixed-strings",
            &format!("--grep={reference}"),
            &format!("--grep=Merge pull request #{number} from "),
        ],
        Some(&tags),
    )?;
    let merged = format!("Merge pull request #{number} from ");
    // Other commits can mention the number too, such as a revert.
    Ok(log
        .split('\0')
        .map(str::trim)
        .find(|message| {
            let subject = message.lines().next().unwrap_or_default().trim_end();
            subject.ends_with(&reference) || subject.starts_with(&merged)
        })
        .map(String::from))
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

fn version_tags(tags: &str) -> String {
    tags.lines()
        .filter(|tag| is_version_tag(tag))
        .map(|tag| format!("refs/tags/{tag}\n"))
        .collect()
}

fn full_history(root: &Path) -> Result<()> {
    if crate::git::is_shallow(root)? {
        return Err(Error::Git(
            "this check needs the full history and this is a shallow clone. \
             In GitHub Actions, set `fetch-depth: 0` on actions/checkout"
                .into(),
        ));
    }
    Ok(())
}

fn git(root: &Path, args: &[&str], input: Option<&str>) -> Result<String> {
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
    use super::is_version_tag;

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
}
