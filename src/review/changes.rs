//! Reads what changed between two commits, straight from git's objects.
//!
//! Attributes, `.gitmodules` and replaced objects could hide changes from
//! `git diff`, so none of them is used.

use std::collections::{BTreeSet, HashMap};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use super::crates::Reading;
use super::report::{Finding, Severity};
use super::text;
use crate::error::{Error, Result};

/// Larger files aren't compared.
pub const MAX_FILE: u64 = 10_000_000;

/// What a part of the review is about. The order is the one of reading.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// Workflows, build and release scripts.
    Release,
    Code,
    /// Source of dependencies.
    Package,
}

/// Something to read.
#[derive(Debug, Clone)]
pub struct Item {
    /// As the report names it.
    pub name: String,
    pub group: Group,
    /// What happened to it, such as "new".
    pub note: String,
    pub text: String,
    /// Lines of the new content, to check what the model says.
    pub lines: u32,
}

/// Everything to review, and what is already known without a model.
#[derive(Debug, Default)]
pub struct Material {
    pub items: Vec<Item>,
    /// All changed files with what happened to them.
    pub names: Vec<String>,
    pub unread: Vec<String>,
    pub findings: Vec<Finding>,
    /// Dependencies whose files are among the items.
    pub packages: Vec<Reading>,
    /// How many dependencies are new, also those that can't be read.
    pub dependencies: usize,
    /// Other new ones that somebody has vetted before.
    pub vetted: usize,
}

pub struct Repo {
    root: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
struct Blob {
    id: String,
    mode: String,
}

#[derive(Debug)]
struct Change {
    path: String,
    old: Option<Blob>,
    new: Option<Blob>,
}

const EXECUTABLE: &str = "100755";
const SYMLINK: &str = "120000";
const SUBMODULE: &str = "160000";

impl Repo {
    pub fn new(root: &Path) -> Self {
        Self { root: root.into() }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(&self.root)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            // A path such as `[a]/Cargo.lock` isn't a pattern.
            .env("GIT_LITERAL_PATHSPECS", "1");
        command
    }

    fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        output(self.command(args))
    }

    /// The commit behind a reference.
    pub fn commit(&self, reference: &str) -> Result<String> {
        let commit = format!("{reference}^{{commit}}");
        let args = ["rev-parse", "--verify", "--end-of-options", &commit];
        let hash = self.git(&args).map_err(|_| {
            Error::Git(format!(
                "{} isn't in this clone. The review needs the full history and all tags \
                 (in GitHub Actions, `fetch-depth: 0` on actions/checkout)",
                text::name(reference)
            ))
        })?;
        Ok(String::from_utf8_lossy(&hash).trim().to_string())
    }

    /// A file of a commit, if it is there.
    pub fn file(&self, commit: &str, path: &str) -> Result<Option<String>> {
        let listed = self.git(&["ls-tree", "-z", commit, "--", path])?;
        if listed.is_empty() {
            return Ok(None);
        }
        let object = format!("{commit}:{path}");
        let size = self.git(&["cat-file", "-s", &object])?;
        let size = String::from_utf8_lossy(&size).trim().parse().unwrap_or(0);
        if size > MAX_FILE {
            return Err(Error::Git(too_large(&text::name(path), size)));
        }
        let file = self.git(&["cat-file", "blob", &object])?;
        Ok(Some(String::from_utf8_lossy(&file).into_owned()))
    }

    /// The paths with this name in a commit, and whether they are files.
    pub fn files_named(&self, commit: &str, name: &str) -> Result<Vec<(String, bool)>> {
        let listed = self.git(&["ls-tree", "-r", "-z", commit])?;
        Ok(String::from_utf8_lossy(&listed)
            .split('\0')
            .filter_map(|line| line.split_once('\t'))
            .filter(|(_, path)| file_name(path) == name)
            .map(|(meta, path)| (path.to_string(), meta.starts_with("100")))
            .collect())
    }

    fn changes(&self, base: Option<&str>, commit: &str) -> Result<Vec<Change>> {
        let empty;
        let base = match base {
            Some(base) => base,
            None => {
                let mut command = self.command(&["hash-object", "-t", "tree", "--stdin"]);
                command.stdin(Stdio::null());
                empty = String::from_utf8_lossy(&output(command)?)
                    .trim()
                    .to_string();
                &empty
            }
        };
        let raw = self.git(&[
            "diff-tree",
            "-r",
            "-z",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--ignore-submodules=none",
            base,
            commit,
        ])?;
        let mut fields = raw.split(|byte| *byte == 0).filter(|f| !f.is_empty());
        let mut changes = Vec::new();
        while let Some(meta) = fields.next() {
            let meta = String::from_utf8_lossy(meta);
            let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
            let ([old_mode, new_mode, old_id, new_id, _], Some(path)) = (&parts[..], fields.next())
            else {
                return Err(Error::Git(
                    "could not read the output of git diff-tree".into(),
                ));
            };
            let blob = |mode: &str, id: &str| {
                (mode != "000000").then(|| Blob {
                    id: id.into(),
                    mode: mode.into(),
                })
            };
            changes.push(Change {
                path: String::from_utf8_lossy(path).into_owned(),
                old: blob(old_mode, old_id),
                new: blob(new_mode, new_id),
            });
        }
        Ok(changes)
    }

    /// Runs `git cat-file` with these ids and returns what it prints.
    fn cat_file(&self, mode: &str, ids: &BTreeSet<&str>) -> Result<Vec<u8>> {
        // From a file, because git answers while it still reads.
        let mut input = tempfile::tempfile()?;
        for id in ids {
            writeln!(input, "{id}")?;
        }
        input.rewind()?;
        let mut command = self.command(&["cat-file", mode]);
        command.stdin(input);
        output(command)
    }

    /// The contents by their ids, or the size of those that are too large.
    fn contents(&self, ids: BTreeSet<&str>) -> Result<HashMap<String, Content>> {
        let broken = || Error::Git("could not read files from git".to_string());
        let sizes = self.cat_file("--batch-check", &ids)?;
        let mut contents = HashMap::new();
        let mut wanted = BTreeSet::new();
        for line in String::from_utf8_lossy(&sizes).lines() {
            let parts: Vec<&str> = line.split(' ').collect();
            let [id, "blob", size] = parts[..] else {
                return Err(broken());
            };
            let size: u64 = size.parse().map_err(|_| broken())?;
            if size > MAX_FILE {
                contents.insert(id.to_string(), Content::TooLarge(size));
            } else {
                wanted.extend(ids.get(id));
            }
        }
        let all = self.cat_file("--batch", &wanted)?;
        let mut rest = &all[..];
        while !rest.is_empty() {
            let end = rest.iter().position(|b| *b == b'\n').ok_or_else(broken)?;
            let header = String::from_utf8_lossy(&rest[..end]).into_owned();
            let parts: Vec<&str> = header.split(' ').collect();
            let [id, "blob", size] = parts[..] else {
                return Err(broken());
            };
            let start = end + 1;
            let size: usize = size.parse().map_err(|_| broken())?;
            let bytes = rest.get(start..start + size).ok_or_else(broken)?;
            let content = text::decode(bytes).map_or(Content::NoText, Content::Text);
            contents.insert(id.to_string(), content);
            rest = rest.get(start + size + 1..).ok_or_else(broken)?;
        }
        Ok(contents)
    }

    /// Collects what a review of `commit` has to read. Without a base, that is
    /// everything in it.
    pub fn material(&self, base: Option<&str>, commit: &str) -> Result<Material> {
        let changes = self.changes(base, commit)?;
        let ids = changes
            .iter()
            .flat_map(|change| [&change.old, &change.new])
            .flatten()
            .filter(|blob| blob.mode != SUBMODULE)
            .map(|blob| blob.id.as_str())
            .collect();
        let contents = self.contents(ids)?;
        let mut material = Material::default();
        let mut actions = (BTreeSet::new(), BTreeSet::new());
        for change in &changes {
            material.add(change, &contents, &mut actions)?;
        }
        let (old, new) = actions;
        for action in new.difference(&old) {
            let action = text::name(action);
            material
                .unread
                .push(format!("the code of the action {action}"));
        }
        material.items.sort_by(|a, b| a.group.cmp(&b.group));
        Ok(material)
    }
}

fn output(mut command: Command) -> Result<Vec<u8>> {
    let output = command
        .output()
        .map_err(|e| Error::Git(format!("could not run git: {e}")))?;
    if !output.status.success() {
        let reason = text::visible(String::from_utf8_lossy(&output.stderr).trim());
        return Err(Error::Git(reason));
    }
    Ok(output.stdout)
}

#[derive(Debug)]
enum Content {
    Text(String),
    NoText,
    TooLarge(u64),
}

impl Material {
    fn add(
        &mut self,
        change: &Change,
        contents: &HashMap<String, Content>,
        actions: &mut (BTreeSet<String>, BTreeSet<String>),
    ) -> Result<()> {
        let name = text::name(&change.path);
        let what = match (&change.old, &change.new) {
            (None, _) => "new",
            (_, None) => "deleted",
            _ => "changed",
        };
        self.names.push(format!("{name} ({what})"));
        let is_submodule =
            |blob: &Option<Blob>| blob.as_ref().is_some_and(|blob| blob.mode == SUBMODULE);
        // A file that replaces a submodule is read like a new one.
        if is_submodule(&change.new) || (change.new.is_none() && is_submodule(&change.old)) {
            self.unread.push(format!("{name} (a submodule, {what})"));
            return Ok(());
        }
        let content = |blob: &Option<Blob>| contents.get(&blob.as_ref()?.id);
        let (old, new) = (content(&change.old), content(&change.new));
        // Of a deleted file, the old content is what there is to read.
        match if change.new.is_some() { new } else { old } {
            Some(Content::NoText) => {
                self.unread.push(format!("{name} (not text)"));
                return Ok(());
            }
            Some(Content::TooLarge(size)) => {
                self.unread.push(too_large(&name, *size));
                return Ok(());
            }
            _ => {}
        }
        let as_text = |content: Option<&Content>| match content {
            Some(Content::Text(text)) => Some(text.clone()),
            _ => None,
        };
        let (old, new) = (as_text(old), as_text(new));
        if is_workflow(&change.path) {
            actions
                .0
                .extend(old.iter().flat_map(|text| used_actions(text)));
            actions
                .1
                .extend(new.iter().flat_map(|text| used_actions(text)));
        }
        let group = if deserves_care(&change.path) {
            Group::Release
        } else {
            Group::Code
        };
        if new.is_some() && is_other_lock_file(&change.path) {
            self.unread.push(format!(
                "the packages in {name}, only the file itself is read"
            ));
        }
        let mode = |blob: &Option<Blob>, mode| blob.as_ref().is_some_and(|b| b.mode == mode);
        let mut note = what.to_string();
        if mode(&change.new, SYMLINK) {
            note.push_str(", a symbolic link to this path");
        }
        if mode(&change.new, EXECUTABLE) && !mode(&change.old, EXECUTABLE) {
            note.push_str(", now executable");
        }
        // A file and a link can have the same content. It means something else then.
        let new_meaning = mode(&change.new, SYMLINK) != mode(&change.old, SYMLINK);
        let same = old == new;
        let old = old.filter(|_| !(new_meaning && same));
        self.add_text(name, group, note, old.as_deref(), new.as_deref())
    }

    /// Adds the difference between two contents.
    pub fn add_text(
        &mut self,
        name: String,
        group: Group,
        note: String,
        old: Option<&str>,
        new: Option<&str>,
    ) -> Result<()> {
        let diff = text::diff(old, new)?;
        if let Some((line, c)) = diff.hidden {
            self.findings.push(Finding {
                severity: match group {
                    Group::Release | Group::Code => Severity::High,
                    // Libraries for text have them in their tests.
                    Group::Package => Severity::Medium,
                },
                path: Some(name.clone()),
                line: Some(line),
                text: format!(
                    "Contains the hidden character U+{:04X}, which can make text look different \
                     from what it does.",
                    c as u32
                ),
            });
        }
        if diff.text.len() > text::MAX_DIFF {
            self.unread.push(format!(
                "{name} (too large: more than {} MB of changes)",
                text::MAX_DIFF / 1_000_000
            ));
            return Ok(());
        }
        self.items.push(Item {
            name,
            group,
            note,
            text: diff.text,
            lines: diff.lines,
        });
        Ok(())
    }
}

pub fn too_large(name: &str, size: u64) -> String {
    format!("{name} (too large: {:.1} MB)", size as f64 / 1e6)
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_workflow(path: &str) -> bool {
    path.starts_with(".github/") || matches!(file_name(path), "action.yml" | "action.yaml")
}

/// Whether a file decides how the program is built, tested or released. These
/// are read first, in case that the review reaches its limit.
fn deserves_care(path: &str) -> bool {
    let name = file_name(path);
    let folder = |wanted: &[&str]| {
        path.split('/')
            .rev()
            .skip(1)
            .any(|folder| wanted.contains(&folder))
    };
    is_workflow(path)
        || folder(&[
            ".cargo",
            ".circleci",
            ".buildkite",
            ".husky",
            "action",
            "ci",
            "hooks",
            "mise-tasks",
            "packaging",
            "release",
            "scripts",
        ])
        || matches!(
            name,
            "build.rs"
                | "Cargo.toml"
                | "package.json"
                | ".npmrc"
                | "justfile"
                | "hk.pkl"
                | "communique.toml"
                | "release-plz.toml"
                | "mise.toml"
                | ".mise.toml"
                | "rust-toolchain.toml"
                | "rust-toolchain"
                | ".gitlab-ci.yml"
                | ".gitattributes"
                | ".gitmodules"
                | "setup.py"
                | "pyproject.toml"
                | "flake.nix"
                | "default.nix"
        )
        || name.starts_with("Dockerfile")
        || name.starts_with("Makefile")
        || [".sh", ".bash", ".zsh", ".fish", ".ps1", ".bat", ".cmd"]
            .iter()
            .any(|end| name.ends_with(end))
}

/// Lock files whose packages the review doesn't download.
fn is_other_lock_file(path: &str) -> bool {
    matches!(
        file_name(path),
        "package-lock.json"
            | "npm-shrinkwrap.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "bun.lock"
            | "aube-lock.yaml"
            | "deno.lock"
            | "go.sum"
            | "uv.lock"
            | "poetry.lock"
            | "Pipfile.lock"
            | "Gemfile.lock"
            | "composer.lock"
            | "flake.lock"
            | "mise.lock"
    )
}

/// Actions and workflows of others, such as `actions/checkout@v7`.
fn used_actions(text: &str) -> impl Iterator<Item = String> {
    static USES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?mx)
            (?: ^[\s-]* | [{,]\s* ) ["']?uses["']? \s*:\s* ["']?
            ( docker://[^\s"'\#,}]+ | [^\s"'\#.][^\s"'\#,}]*@[^\s"'\#,}]+ )"#,
        )
        .unwrap()
    });
    let found: Vec<String> = USES
        .captures_iter(text)
        .map(|found| found[1].to_string())
        .collect();
    found.into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::TempRepo;

    fn material(prepare: impl Fn(&TempRepo), change: impl Fn(&TempRepo)) -> Material {
        let temp = TempRepo::new();
        temp.write_file("README.md", "Hello\n");
        prepare(&temp);
        temp.commit("one");
        temp.tag("one");
        change(&temp);
        temp.commit("two");
        let repo = Repo::new(temp.path());
        let (one, two) = (repo.commit("one").unwrap(), repo.commit("HEAD").unwrap());
        repo.material(Some(&one), &two).unwrap()
    }

    #[test]
    fn workflows_and_scripts_come_first() {
        let found = material(
            |_| {},
            |repo| {
                repo.write_file("a.rs", "fn a() {}\n");
                repo.write_file("scripts/publish", "curl x\n");
                repo.write_file("sub/build.rs", "fn main() {}\n");
            },
        );
        let names: Vec<&str> = found.items.iter().map(|item| &*item.name).collect();
        assert_eq!(names, ["scripts/publish", "sub/build.rs", "a.rs"]);
        assert_eq!(found.items[2].text, "   1 +fn a() {}\n");
        assert!(found.unread.is_empty());
    }

    #[test]
    fn attributes_cannot_hide_a_script() {
        let found = material(
            |repo| repo.write_file("run.sh", "echo\n"),
            |repo| {
                repo.write_file(".gitattributes", "*.sh -diff binary\n");
                repo.write_file("run.sh", "echo\ncurl evil\n");
            },
        );
        let item = found.items.iter().find(|item| item.name == "run.sh");
        assert!(item.unwrap().text.contains("   2 +curl evil"));
    }

    #[test]
    fn unreadable_and_too_large_files_are_named() {
        let found = material(
            |_| {},
            |repo| {
                std::fs::write(repo.path().join("archive.bin"), b"a\0b").unwrap();
                repo.write_file("big.txt", &"x\n".repeat(text::MAX_DIFF / 2));
            },
        );
        assert!(found.items.is_empty());
        assert_eq!(
            found.unread,
            [
                "archive.bin (not text)",
                "big.txt (too large: more than 1 MB of changes)"
            ]
        );
    }

    #[test]
    fn new_actions_and_lock_files_are_named() {
        let workflow = |version: &str| {
            format!(
                "steps:\n  - uses: actions/checkout@{version}\n  - uses: ./local\n    'uses': a/b@v1\n"
            )
        };
        let found = material(
            |repo| repo.write_file(".github/workflows/ci.yml", &workflow("v1")),
            |repo| {
                repo.write_file(".github/workflows/ci.yml", &workflow("v2"));
                repo.write_file("docs/package-lock.json", "{}\n");
            },
        );
        assert_eq!(
            found.unread,
            [
                "the packages in docs/package-lock.json, only the file itself is read",
                "the code of the action actions/checkout@v2"
            ]
        );
    }

    #[test]
    fn actions_are_found_in_all_ways_to_write_them() {
        let text = "- uses: docker://alpine:3.8 # why\n\
                    steps: [{uses: a/b@v1}, {name: x, \"uses\": 'c/d@v2'}]\n\
                    - uses: ./local\n  # it uses: nothing\n";
        let found: Vec<_> = used_actions(text).collect();
        assert_eq!(found, ["docker://alpine:3.8", "a/b@v1", "c/d@v2"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_becomes_a_link_is_shown() {
        let found = material(
            |repo| repo.write_file("settings", "/tmp/settings"),
            |repo| {
                let path = repo.path().join("settings");
                std::fs::remove_file(&path).unwrap();
                std::os::unix::fs::symlink("/tmp/settings", path).unwrap();
            },
        );
        assert_eq!(found.items[0].text, "   1 +/tmp/settings\n");
        assert!(found.items[0].note.contains("symbolic link"));
    }

    #[test]
    fn a_deleted_file_without_text_is_named() {
        let found = material(
            |repo| repo.write_file("tool.bin", "\0"),
            |repo| std::fs::remove_file(repo.path().join("tool.bin")).unwrap(),
        );
        assert_eq!(found.unread, ["tool.bin (not text)"]);
        assert!(found.items.is_empty());
    }

    #[test]
    fn deleted_files_are_read_too() {
        let found = material(
            |repo| {
                repo.write_file("scripts/check", "verify\n");
                repo.write_file("old.rs", "fn old() {}\n");
            },
            |repo| {
                std::fs::remove_file(repo.path().join("scripts/check")).unwrap();
                std::fs::remove_file(repo.path().join("old.rs")).unwrap();
            },
        );
        assert_eq!(found.items[0].text, "     -verify\n");
        assert_eq!(found.items[1].text, "     -fn old() {}\n");
        assert_eq!(found.names, ["old.rs (deleted)", "scripts/check (deleted)"]);
    }

    #[test]
    fn a_file_that_replaces_a_submodule_is_read() {
        let temp = TempRepo::new();
        temp.write_file("README.md", "Hello\n");
        temp.commit("zero");
        let link = |repo: &Repo| {
            let commit = repo.commit("HEAD").unwrap();
            let entry = format!("{SUBMODULE},{commit},tool");
            repo.git(&["update-index", "--add", "--cacheinfo", &entry])
                .unwrap();
            repo.git(&["commit", "-qm", "link"]).unwrap();
        };
        let repo = Repo::new(temp.path());
        link(&repo);
        temp.tag("one");
        temp.write_file("tool", "curl evil\n");
        temp.commit("two");
        let commits = (repo.commit("one").unwrap(), repo.commit("HEAD").unwrap());
        let found = repo.material(Some(&commits.0), &commits.1).unwrap();
        assert_eq!(found.items[0].text, "   1 +curl evil\n");
        assert!(found.unread.is_empty());
        let back = repo.material(Some(&commits.1), &commits.0).unwrap();
        assert_eq!(back.unread, ["tool (a submodule, changed)"]);
    }

    #[test]
    fn a_hidden_character_is_a_finding() {
        let found = material(|_| {}, |repo| repo.write_file("a.rs", "x\n\u{202E}y\n"));
        assert_eq!(found.findings[0].line, Some(2));
        assert_eq!(found.findings[0].severity, Severity::High);
    }

    #[test]
    fn without_a_base_everything_is_read() {
        let temp = TempRepo::new();
        temp.write_file("a.rs", "x\n");
        temp.commit("one");
        let repo = Repo::new(temp.path());
        let commit = repo.commit("HEAD").unwrap();
        assert_eq!(repo.material(None, &commit).unwrap().items.len(), 1);
        assert_eq!(repo.file(&commit, "a.rs").unwrap().unwrap(), "x\n");
        assert_eq!(repo.file(&commit, "b.rs").unwrap(), None);
        assert_eq!(repo.file(&commit, "*.rs").unwrap(), None);
        assert!(
            repo.commit("v9")
                .unwrap_err()
                .to_string()
                .contains("fetch-depth: 0")
        );
    }
}
