//! Git operations for the release commands.
//!
//! Everything read from the remote goes to `refs/communique/`, so stale local
//! branches and tags can't influence a release, and none of them are changed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use base64::Engine;

use super::{BRANCH_PREFIX, PUBLISHING, SOURCE_TRAILER};
use crate::error::{Error, Result};

const HEADS: &str = "refs/communique/heads/";
const TAGS: &str = "refs/communique/tags/";

pub struct ReleaseRepo {
    root: PathBuf,
    token: Option<String>,
}

impl ReleaseRepo {
    pub fn new(root: PathBuf, token: Option<String>) -> Self {
        Self { root, token }
    }

    pub fn base_ref(&self, base: &str) -> String {
        format!("{HEADS}{base}")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null());
        command
    }

    fn output(&self, args: &[&str]) -> Result<Output> {
        Ok(self.command(args).output()?)
    }

    fn read(&self, args: &[&str]) -> Result<String> {
        read_output(args, self.output(args)?)
    }

    /// Run a git command that talks to the remote. With a token and an HTTPS
    /// remote on github.com it uses that token, whatever credentials the
    /// checkout has: workflows only start for a push made with the right one.
    fn read_remote(&self, args: &[&str]) -> Result<String> {
        let mut command = self.command(args);
        command.env("GIT_TERMINAL_PROMPT", "0");
        // Git only sends the header to github.com over HTTPS, see its key below.
        if let Some(token) = &self.token {
            let credentials =
                base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
            let count: usize = std::env::var("GIT_CONFIG_COUNT")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            // Through the environment, since arguments are visible to other
            // processes. The empty value drops a header set by the checkout.
            for (i, value) in [String::new(), format!("AUTHORIZATION: basic {credentials}")]
                .into_iter()
                .enumerate()
            {
                command
                    .env(
                        format!("GIT_CONFIG_KEY_{}", count + i),
                        "http.https://github.com/.extraheader",
                    )
                    .env(format!("GIT_CONFIG_VALUE_{}", count + i), value);
            }
            command.env("GIT_CONFIG_COUNT", (count + 2).to_string());
        }
        read_output(args, command.output()?)
    }

    /// Mirror the base branch, the release branches, all tags, and the refs of
    /// releases that are going out.
    pub fn fetch(&self, base: &str) -> Result<()> {
        self.read_remote(&[
            "fetch",
            "--quiet",
            "--prune",
            "--no-tags",
            "origin",
            &format!("+refs/heads/{base}:{HEADS}{base}"),
            &format!("+refs/heads/{BRANCH_PREFIX}*:{HEADS}{BRANCH_PREFIX}*"),
            &format!("+refs/tags/*:{TAGS}*"),
            &format!("+{PUBLISHING}*:{PUBLISHING}*"),
        ])
        .map(drop)
    }

    /// Add the remote's tags that are missing locally, as `git fetch` does. The
    /// version command sees the local tags, and may work out the version from them.
    pub fn add_missing_tags(&self) -> Result<()> {
        const LOCAL: &str = "refs/tags/";
        let list = |prefix: &str| {
            self.read(&["for-each-ref", "--format=%(objectname) %(refname)", prefix])
        };
        let local = list(LOCAL)?;
        let local: std::collections::HashMap<_, _> = local
            .lines()
            .filter_map(|line| {
                let (object, name) = line.split_once(' ')?;
                Some((name.strip_prefix(LOCAL)?, object))
            })
            .collect();
        for line in list(TAGS)?.lines() {
            if let Some((object, name)) = line.split_once(' ')
                && let Some(name) = name.strip_prefix(TAGS)
            {
                match local.get(name) {
                    None => {
                        self.read(&["update-ref", &format!("{LOCAL}{name}"), object, ""])?;
                    }
                    // Not ours to change, like `git fetch`.
                    Some(local) if *local != object => log::warn!(
                        "the tag {name} is different here than on the remote. The version \
                         command sees the one from here"
                    ),
                    Some(_) => {}
                }
            }
        }
        Ok(())
    }

    /// The commit that is checked out.
    pub fn head(&self) -> Result<String> {
        Ok(self.read(&["rev-parse", "HEAD"])?.trim().to_string())
    }

    /// Commit of a remote branch, as of the last fetch.
    pub fn remote_branch(&self, branch: &str) -> Result<Option<String>> {
        self.commit_of(&format!("{HEADS}{branch}"))
    }

    /// Commit of a remote tag, as of the last fetch.
    pub fn remote_tag(&self, tag: &str) -> Result<Option<String>> {
        self.commit_of(&format!("{TAGS}{tag}"))
    }

    fn commit_of(&self, reference: &str) -> Result<Option<String>> {
        let output = self.output(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{reference}^{{commit}}"),
        ])?;
        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string()))
    }

    /// Versions whose crates were going out at the last fetch.
    pub fn publishing(&self) -> Result<Vec<String>> {
        let out = self.read(&["for-each-ref", "--format=%(refname)", PUBLISHING])?;
        Ok(out
            .lines()
            .filter_map(|line| line.strip_prefix(PUBLISHING))
            .map(String::from)
            .collect())
    }

    /// Ask the remote whether it has a ref right now.
    pub fn exists_on_remote(&self, reference: &str) -> Result<bool> {
        Ok(!self
            .read_remote(&["ls-remote", "origin", reference])?
            .trim()
            .is_empty())
    }

    /// Tags that aren't reachable from the base branch, with their commits.
    pub fn unmerged_tags(&self, base: &str) -> Result<Vec<(String, String)>> {
        self.tags(&[&format!("--no-merged={HEADS}{base}")])
    }

    /// Tags that are reachable from the base branch, highest version first.
    pub fn merged_tags(&self, base: &str) -> Result<Vec<(String, String)>> {
        self.tags(&[&format!("--merged={HEADS}{base}")])
    }

    /// Tags of the base branch that contain a commit.
    pub fn merged_tags_since(&self, base: &str, commit: &str) -> Result<Vec<(String, String)>> {
        self.tags(&[
            &format!("--merged={HEADS}{base}"),
            &format!("--contains={commit}"),
        ])
    }

    fn tags(&self, filters: &[&str]) -> Result<Vec<(String, String)>> {
        let mut args = vec!["for-each-ref"];
        args.extend(filters);
        args.extend([
            "--sort=-v:refname",
            "--format=%(refname) %(objectname) %(*objectname)",
            TAGS,
        ]);
        let out = self.read(&args)?;
        Ok(out
            .lines()
            .filter_map(|line| {
                let mut fields = line.split(' ');
                let tag = fields.next()?.strip_prefix(TAGS)?;
                let object = fields.next()?;
                // An annotated tag is an object of its own that names the commit.
                let commit = fields.next().filter(|s| !s.is_empty()).unwrap_or(object);
                Some((tag.to_string(), commit.to_string()))
            })
            .collect())
    }

    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool> {
        let args = ["merge-base", "--is-ancestor", ancestor, descendant];
        let output = self.output(&args)?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => read_output(&args, output).map(|_| false),
        }
    }

    /// Whether git accepts a tag or branch with this full name.
    pub fn is_valid_ref(&self, reference: &str) -> Result<bool> {
        Ok(self
            .output(&["check-ref-format", reference])?
            .status
            .success())
    }

    /// The newest `limit` commits of the base branch itself, newest first.
    pub fn base_commits(&self, base: &str, limit: usize) -> Result<Vec<String>> {
        let out = self.read(&[
            "rev-list",
            "--first-parent",
            &format!("--max-count={limit}"),
            &self.base_ref(base),
        ])?;
        Ok(out.lines().map(String::from).collect())
    }

    /// Number of commits in a range, without merge commits.
    pub fn count_commits(&self, from: &str, to: &str) -> Result<usize> {
        let out = self.read(&[
            "rev-list",
            "--count",
            "--no-merges",
            &format!("{from}..{to}"),
        ])?;
        out.trim()
            .parse()
            .map_err(|_| Error::Git(format!("unexpected rev-list output: {out}")))
    }

    /// When a commit was made, in seconds since 1970.
    pub fn commit_time(&self, commit: &str) -> Result<u64> {
        let out = self.read(&["show", "--no-patch", "--format=%ct", commit])?;
        out.trim()
            .parse()
            .map_err(|_| Error::Git(format!("unexpected commit time: {out}")))
    }

    /// First lines of the commits in `to` that aren't in `from`. A repository can
    /// have its conventional titles on the merge commits.
    pub fn subjects(&self, from: Option<&str>, to: &str) -> Result<Vec<String>> {
        let range = match from {
            Some(from) => format!("{from}..{to}"),
            None => to.to_string(),
        };
        let out = self.read(&["log", "--format=%s", &range])?;
        Ok(out.lines().map(String::from).collect())
    }

    /// The base commit a release commit was made from. `None` unless the commit
    /// has a single parent and names exactly that one in its trailer.
    pub fn release_source(&self, commit: &str) -> Result<Option<String>> {
        let releases = self.release_commits(&["--max-count=1", commit])?;
        Ok(releases.into_iter().next().map(|(_, source)| source))
    }

    /// The release commits that `git log` finds, with the commits they were made
    /// from.
    fn release_commits(&self, args: &[&str]) -> Result<Vec<(String, String)>> {
        let format = format!("--format=%H%x1f%P%x1f%(trailers:key={SOURCE_TRAILER},valueonly)%x1e");
        let mut all = vec!["log", "--no-show-signature", &format];
        all.extend(args);
        let out = self.read(&all)?;
        Ok(out
            .split('\x1e')
            .filter_map(|entry| {
                let mut fields = entry.split('\x1f').map(str::trim);
                let (commit, parents, recorded) = (fields.next()?, fields.next()?, fields.next()?);
                (!parents.is_empty() && !parents.contains(' ') && parents == recorded)
                    .then(|| (commit.to_string(), parents.to_string()))
            })
            .collect())
    }

    /// The base commit that a published commit was released from. The release
    /// commit can be an earlier one: some releases add another commit before the
    /// tag, for example with the checksums of what they built. `None` when none
    /// of the commits next to `base` was made by `release start`.
    pub fn published_source(&self, commit: &str, base: &str) -> Result<Option<String>> {
        let base = self.base_ref(base);
        // Once merged back, all of them are part of the base. Then only the
        // base branch's own commits tell where the release branch began.
        let own: HashSet<String> = if self.is_ancestor(commit, &base)? {
            let out = self.read(&["rev-list", "--first-parent", &base])?;
            out.lines().map(String::from).collect()
        } else {
            HashSet::new()
        };
        // Only a release that the base branch was fast-forwarded to is among them.
        if own.contains(commit) {
            return self.release_source(commit);
        }
        // One call for all of them: a maintenance branch can have a long history.
        // As plain text, since `grep.patternType` can change what a pattern means.
        let grep = format!("--grep={SOURCE_TRAILER}: ");
        let not_base = format!("^{base}");
        let mut args = vec!["--first-parent", "--fixed-strings", grep.as_str(), commit];
        if own.is_empty() {
            args.push(&not_base);
        }
        for (release, source) in self.release_commits(&args)? {
            if own.contains(&release) {
                break;
            }
            // A later commit may name its own parent, which isn't in the base.
            if (own.is_empty() || own.contains(&source)) && self.is_ancestor(&source, &base)? {
                return Ok(Some(source));
            }
        }
        Ok(None)
    }

    /// The base commit that an open release was made from. Unlike a published
    /// release, it also counts when the base branch was rewritten since then:
    /// otherwise nothing would notice that a new release lacks that commit.
    pub fn open_source(&self, head: &str, base: &str) -> Result<Option<String>> {
        match self.published_source(head, base)? {
            Some(source) => Ok(Some(source)),
            None => self.release_source(head),
        }
    }

    /// Merge two commits in memory. Returns the files that conflict.
    pub fn conflicts(&self, ours: &str, theirs: &str) -> Result<Vec<String>> {
        let args = [
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            ours,
            theirs,
        ];
        let output = self.output(&args)?;
        match output.status.code() {
            Some(0) => Ok(Vec::new()),
            Some(1) => {
                let out = String::from_utf8_lossy(&output.stdout).into_owned();
                // The first entry is the merged tree.
                let files: Vec<_> = out
                    .split('\0')
                    .skip(1)
                    .filter(|f| !f.is_empty())
                    .map(String::from)
                    .collect();
                Ok(files)
            }
            _ => read_output(&args, output).map(|_| Vec::new()),
        }
    }

    /// Check out a commit in a temporary folder next to the user's own checkout.
    pub fn worktree(&self, commit: &str) -> Result<Worktree<'_>> {
        let dir = tempfile::Builder::new()
            .prefix("communique-release-")
            .tempdir()?;
        // Git wants to create the folder itself.
        let path = dir.path().join("checkout");
        self.read(&[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            &path.to_string_lossy(),
            commit,
        ])?;
        Ok(Worktree {
            repo: self,
            path,
            _dir: dir,
        })
    }

    /// Push a commit to a branch, if the branch still is what was seen before.
    pub fn push(&self, commit: &str, branch: &str, expected: Option<&str>) -> Result<()> {
        self.read_remote(&[
            "push",
            "--quiet",
            "--no-verify",
            &format!(
                "--force-with-lease=refs/heads/{branch}:{}",
                expected.unwrap_or_default()
            ),
            "origin",
            &format!("{commit}:refs/heads/{branch}"),
        ])
        .map(drop)
    }
}

pub struct Worktree<'a> {
    repo: &'a ReleaseRepo,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl Worktree<'_> {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self, args: &[&str]) -> Result<String> {
        read_output(
            args,
            self.repo.command(args).current_dir(&self.path).output()?,
        )
    }

    pub fn head(&self) -> Result<String> {
        Ok(self.read(&["rev-parse", "HEAD"])?.trim().to_string())
    }

    /// Stage everything that isn't ignored. Returns the changed files.
    pub fn stage(&self) -> Result<Vec<String>> {
        self.read(&["add", "--all"])?;
        let out = self.read(&["diff", "--cached", "--name-only", "--no-renames", "-z"])?;
        Ok(out
            .split('\0')
            .filter(|f| !f.is_empty())
            .map(String::from)
            .collect())
    }

    /// Commit what is staged, without running the repository's commit hooks.
    /// One of them could change the files or the trailer.
    pub fn commit(&self, title: &str, source: &str) -> Result<String> {
        self.read(&[
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--quiet",
            "--no-verify",
            "--cleanup=verbatim",
            "-m",
            title,
            "-m",
            &format!("{SOURCE_TRAILER}: {source}"),
        ])?;
        let commit = self.head()?;
        if self.repo.release_source(&commit)?.as_deref() != Some(source) {
            return Err(Error::Git(format!(
                "the release commit doesn't record {source} as its source"
            )));
        }
        Ok(commit)
    }
}

impl Drop for Worktree<'_> {
    fn drop(&mut self) {
        let path = self.path.to_string_lossy();
        if let Err(err) = self
            .repo
            .read(&["worktree", "remove", "--force", "--force", &path])
        {
            log::warn!("could not remove {path}: {err}");
        }
    }
}

fn read_output(args: &[&str], output: Output) -> Result<String> {
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    // Only the subcommand: the full command line adds nothing readable.
    let subcommand = args
        .iter()
        .find(|a| !a.starts_with('-') && !a.contains('='));
    Err(Error::Git(format!(
        "git {} failed: {}",
        subcommand.unwrap_or(&""),
        redact(String::from_utf8_lossy(&output.stderr).trim())
    )))
}

/// Remove credentials from remote URLs, which git repeats in its errors.
pub(super) fn redact(message: &str) -> String {
    regex::Regex::new(r"(https?://)[^/@\s]+@")
        .unwrap()
        .replace_all(message, "$1")
        .into_owned()
}
