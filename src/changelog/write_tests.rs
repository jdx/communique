use super::super::preview::preview;
use super::*;
use crate::test_helpers::TempRepo;

const OLD: &str = "\
# Changelog

Everything that changed.

## [Unreleased]

- By hand.

## [1.0.0] - 2026-01-01

- Old.
";

fn repo() -> TempRepo {
    let repo = TempRepo::new();
    repo.write_file("CHANGELOG.md", OLD);
    repo.commit("feat: start");
    repo.tag("v1.0.0");
    repo
}

fn run(repo: &TempRepo, args: &[&str]) -> String {
    git(repo.path(), args, None).unwrap()
}

/// Commit a change of the program.
fn commit(repo: &TempRepo, message: &str) {
    let old = std::fs::read_to_string(repo.path().join("code")).unwrap_or_default();
    repo.write_file("code", &format!("{old}{message}\n"));
    repo.commit(message);
}

fn changelog(repo: &TempRepo) -> String {
    std::fs::read_to_string(repo.path().join(CHANGELOG)).unwrap()
}

fn error(repo: &TempRepo, version: &str) -> String {
    write(repo.path(), version, None, None)
        .unwrap_err()
        .to_string()
}

/// A section without its heading, which has the date.
fn body(section: &str) -> &str {
    section.split_once('\n').unwrap().1
}

#[test]
fn the_section_goes_above_the_last_release() {
    let repo = repo();
    commit(
        &repo,
        "feat: a (#1)\n\n## Changelog\n\n- Added: `run --watch`.\n",
    );
    commit(&repo, "fix: b (#2)");
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    let today = crate::generate::today();
    let section = format!(
        "## 1.1.0 - {today}\n\n### Added\n\n- `run --watch`. (#1)\n\n### Fixed\n\n- B (#2)\n"
    );
    assert_eq!(written.section, section);
    let (above, below) = OLD.split_once("## [1.0.0]").unwrap();
    let expected = format!("{above}{section}\n## [1.0.0]{below}");
    assert_eq!(changelog(&repo), expected);

    // Again, and with the tag.
    for version in ["1.1.0", "v1.1.0"] {
        let again = write(repo.path(), version, None, None).unwrap();
        assert!(again.preview.is_none());
        assert_eq!(again.section, section);
        assert_eq!(changelog(&repo), expected);
    }
}

#[test]
fn a_repository_can_start_without_a_changelog() {
    let repo = TempRepo::new();
    commit(&repo, "feat: a (#1)");
    write(repo.path(), "0.1.0", None, None).unwrap();
    let text = changelog(&repo);
    assert!(text.starts_with("# Changelog\n\n## 0.1.0 - "), "{text}");
    assert!(text.ends_with("\n\n### Added\n\n- A (#1)\n"), "{text}");
}

#[test]
fn the_link_has_the_tag() {
    let github = Repo::github("example/app");
    for (last, version, tag) in [
        ("v1.0.0", "1.1.0", "v1.1.0"),
        ("1.0.0", "1.1.0", "1.1.0"),
        ("app-v1.0.0", "1.1.0", "app-v1.1.0"),
        ("cli/v1.0.0", "cli/v1.1.0", "cli/v1.1.0"),
    ] {
        let repo = TempRepo::new();
        commit(&repo, "feat: start");
        repo.tag(last);
        commit(&repo, "feat: a (#1)");
        let written = write(repo.path(), version, None, Some(&github)).unwrap();
        let link = format!("## [1.1.0](https://github.com/example/app/compare/{last}...{tag}) - ");
        assert!(written.section.starts_with(&link), "{}", written.section);
    }
}

#[test]
fn a_release_uses_up_the_files() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    commit(&repo, "feat: b (#2)");
    repo.write_file("changes/README.md", "Entries.\n");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/2.md", "None\n");
    repo.write_file("changes/9.md", "- Added: Not merged yet.\n");
    repo.write_file("changes/topic.md", "- Fixed: Topic.\n");
    repo.commit("docs: entries (#3)");
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    assert_eq!(
        body(&written.section),
        "\n### Added\n\n- One. (#1)\n\n### Fixed\n\n- Topic. (#3)\n"
    );
    assert_eq!(
        written.deleted,
        ["changes/1.md", "changes/2.md", "changes/topic.md"]
    );
    let left = files::on_disk(repo.path()).unwrap();
    let left: Vec<&str> = left.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(left, ["changes/9.md"]);
    assert!(repo.path().join("changes/README.md").exists());
}

#[test]
fn nothing_changes_if_something_is_wrong() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    for version in ["next", "2", "2.0.0-rc.1"] {
        assert!(error(&repo, version).contains("isn't a finished version"));
    }
    assert!(error(&repo, "0.9.0").contains("doesn't come after v1.0.0"));

    // What isn't committed can't be brought back.
    repo.write_file("changes/1.md", "- Added: One.\n");
    assert!(error(&repo, "1.1.0").contains("commit or undo the changes of `changes/1.md`"));
    repo.write_file("changes/1.md", "Added One\n");
    repo.commit("docs: entries (#2)");
    assert!(error(&repo, "1.1.0").contains("`changes/1.md` can't be read"));

    git(
        repo.path(),
        &["switch", "-q", "-c", "other", "v1.0.0"],
        None,
    )
    .unwrap();
    commit(&repo, "feat: c (#3)");
    repo.tag("v1.1.0");
    git(repo.path(), &["switch", "-q", "-"], None).unwrap();
    std::fs::remove_file(repo.path().join("changes/1.md")).unwrap();
    repo.commit("docs: no entries (#4)");
    assert!(error(&repo, "1.1.0").contains("v1.1.0 is released already"));
    assert_eq!(changelog(&repo), OLD);
}

/// Like `release start` and `release finish`, with the tag on the release commit or later.
#[test]
fn a_release_still_knows_the_files_that_it_used() {
    for is_later in [false, true] {
        let repo = repo();
        let old = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.1.0\n";
        commit(&repo, "feat: a (#1)");
        commit(&repo, "feat: b (#2)");
        repo.write_file("changes/1.md", old);
        repo.write_file("changes/topic.md", "- Fixed: Topic.\n");
        repo.write_file("changes/wrong.md", "- Fixed: Wrong.\n");
        repo.commit("docs: entries (#3)");
        std::fs::remove_file(repo.path().join("changes/wrong.md")).unwrap();
        repo.commit("docs: no such thing (#4)");
        let main = run(&repo, &["branch", "--show-current"]);

        run(&repo, &["switch", "-q", "-c", "release/1.1.0"]);
        let written = write(repo.path(), "1.1.0", None, None).unwrap();
        repo.commit("chore: release v1.1.0");
        if is_later {
            repo.write_file("ci", "fixed");
            repo.commit("ci: fix the release");
            repo.write_file("ci", "fixed again");
            repo.commit("ci: fix the release again");
        }
        repo.tag("v1.1.0");
        let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
        assert_eq!(
            body(&release.markdown(None)),
            body(&written.section),
            "later: {is_later}"
        );
        assert!(!written.section.contains("Wrong"));
        assert!(release.problems.is_empty(), "{:?}", release.problems);

        // The next release starts from nothing, and knows what the last one announced.
        run(&repo, &["switch", "-q", main.trim()]);
        commit(&repo, "fix: c (#5)");
        run(
            &repo,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                "chore: merge v1.1.0",
                "release/1.1.0",
            ],
        );
        let next = preview(repo.path(), None, None).unwrap();
        assert_eq!(body(&next.markdown(None)), "\n### Fixed\n\n- C (#5)\n");
        assert_eq!(next.removals_due.len(), 1, "later: {is_later}");
        assert!(next.problems.is_empty(), "{:?}", next.problems);

        write(repo.path(), "1.2.0", None, None).unwrap();
        repo.commit("chore: release v1.2.0");
        repo.tag("v1.2.0");
        let release = preview(repo.path(), Some("v1.2.0"), None).unwrap();
        assert_eq!(body(&release.markdown(None)), "\n### Fixed\n\n- C (#5)\n");
        let headings = changelog(&repo);
        let headings: Vec<&str> = headings.lines().filter(|l| l.starts_with("## ")).collect();
        assert!(headings[1].starts_with("## 1.2.0 - "), "{headings:?}");
        assert!(headings[2].starts_with("## 1.1.0 - "), "{headings:?}");
    }
}

#[test]
fn only_committed_files_are_deleted() {
    // Git's own list doesn't have what it ignores.
    let ignored = repo();
    commit(&ignored, "feat: a (#1)");
    ignored.write_file("changes/local.md", "- Fixed: Local.\n");
    ignored.write_file(".git/info/exclude", "changes/local.md\n");
    assert!(error(&ignored, "1.1.0").contains("the changes of `changes/local.md` first"));

    // A new name counts as two changes, and so does one that is only staged.
    let renamed = repo();
    commit(&renamed, "feat: a (#1)");
    renamed.write_file(
        "changes/old.md",
        "- Fixed: Something with a long description.\n",
    );
    renamed.commit("docs: entry (#2)");
    run(&renamed, &["mv", "changes/old.md", "changes/new.md"]);
    assert!(
        error(&renamed, "1.1.0")
            .contains("the changes of `changes/new.md`, `changes/old.md` first")
    );
    run(&renamed, &["reset", "-q", "--hard"]);
    run(&renamed, &["mv", "changes/old.md", "elsewhere.md"]);
    assert!(error(&renamed, "1.1.0").contains("the changes of `changes/old.md` first"));

    // The file itself is as it was committed.
    run(&renamed, &["reset", "-q", "--hard"]);
    renamed.write_file("changes/old.md", "- Fixed: Something else.\n");
    run(&renamed, &["add", "changes"]);
    run(
        &renamed,
        &["restore", "--source=HEAD", "--worktree", "changes"],
    );
    assert!(error(&renamed, "1.1.0").contains("the changes of `changes/old.md` first"));

    for repo in [ignored, renamed] {
        assert_eq!(changelog(&repo), OLD);
    }
}

#[test]
fn an_example_in_an_entry_is_no_heading() {
    let repo = repo();
    commit(
        &repo,
        "feat: a (#1)\n\n## Changelog\n\n- Changed: The changelog has another format.\n  \
         Upgrade: Write it like this:\n\n  ```md\n  ## 2.0.0\n\n  - New.\n  ```\n- Fixed: Another one.\n",
    );
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    assert!(written.section.contains("## 2.0.0"), "{}", written.section);
    assert!(
        written.section.contains("Another one"),
        "{}",
        written.section
    );
    let again = write(repo.path(), "1.1.0", None, None).unwrap();
    assert!(again.preview.is_none());
    assert_eq!(again.section, written.section);

    repo.commit("chore: release v1.1.0");
    repo.tag("v1.1.0");
    commit(&repo, "feat: b (#2)");
    write(repo.path(), "1.2.0", None, None).unwrap();
    let text = changelog(&repo);
    let place = |heading: &str| text.find(heading).unwrap();
    assert!(place("## 1.2.0 - ") < place("## 1.1.0 - "));
}

#[test]
fn the_version_is_newer_than_the_last_release_whatever_from_says() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    let sha = run(&repo, &["rev-parse", "HEAD"]);
    repo.tag("v2.0.0");
    commit(&repo, "feat: b (#2)");
    for from in ["v1.0.0", "refs/tags/v1.0.0", sha.trim(), "HEAD~1"] {
        let error = write(repo.path(), "1.5.0", Some(from), None).unwrap_err();
        assert!(
            error.to_string().contains("doesn't come after v2.0.0"),
            "{from}: {error}"
        );
    }
    assert_eq!(changelog(&repo), OLD);
    let written = write(repo.path(), "2.1.0", Some("v1.0.0"), None).unwrap();
    assert_eq!(
        body(&written.section),
        "\n### Added\n\n- B (#2)\n- A (#1)\n"
    );
}

#[test]
fn the_first_release_of_another_program_can_have_any_version() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    write(repo.path(), "cli/v0.1.0", None, None).unwrap();
}

/// What happens on the release branch after the release was written.
#[test]
fn later_commits_dont_hide_the_files_of_a_release() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/README.md", "Entries.\n");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/9.md", "- Added: Not merged yet.\n");
    repo.commit("docs: entries (#2)");
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    repo.commit("chore: release v1.1.0");

    // A correction of the section, together with other files of the directory.
    repo.write_file(
        CHANGELOG,
        &changelog(&repo).replace("One.", "The first one."),
    );
    std::fs::remove_file(repo.path().join("changes/README.md")).unwrap();
    std::fs::remove_file(repo.path().join("changes/9.md")).unwrap();
    repo.commit("docs: fix the changelog");
    // Something that the release never had.
    for is_corrected in [false, true] {
        repo.write_file("changes/wrong.md", "- Fixed: Wrong.\n");
        repo.commit("docs: add an entry");
        std::fs::remove_file(repo.path().join("changes/wrong.md")).unwrap();
        if is_corrected {
            repo.write_file(CHANGELOG, &changelog(&repo).replace("first one", "one"));
        }
        repo.commit("docs: no such thing");
    }
    repo.tag("v1.1.0");

    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(body(&release.markdown(None)), body(&written.section));
    assert!(release.problems.is_empty(), "{:?}", release.problems);
}

#[test]
fn a_tag_with_a_name_finds_the_files_too() {
    for name in ["app-v", "cli/v", "app-", "v", ""] {
        let repo = TempRepo::new();
        commit(&repo, "feat: start");
        repo.tag(&format!("{name}1.0.0"));
        commit(&repo, "feat: a (#1)");
        repo.write_file("changes/1.md", "- Added: One.\n");
        repo.commit("docs: entry (#2)");
        let tag = format!("{name}1.1.0");
        let written = write(repo.path(), &tag, None, None).unwrap();
        repo.commit("chore: release");
        commit(&repo, "ci: b (#3)");
        repo.tag(&tag);
        let release = preview(repo.path(), Some(&tag), None).unwrap();
        assert_eq!(body(&written.section), "\n### Added\n\n- One. (#1)\n");
        assert_eq!(
            body(&release.markdown(None)),
            body(&written.section),
            "{tag}"
        );
    }
}

#[test]
fn a_merge_can_bring_the_release() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.commit("docs: entry (#2)");
    let main = run(&repo, &["branch", "--show-current"]);
    run(&repo, &["switch", "-q", "-c", "release"]);
    // Main never has these.
    repo.write_file("changes/1.md", "- Added: The first one.\n");
    repo.write_file("changes/topic.md", "- Fixed: Topic.\n");
    repo.commit("docs: more entries");
    write(repo.path(), "1.1.0", None, None).unwrap();
    repo.commit("chore: release v1.1.0");
    run(&repo, &["switch", "-q", main.trim()]);
    commit(&repo, "ci: b (#3)");
    run(
        &repo,
        &[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "chore: release (#4)",
            "release",
        ],
    );
    for is_later in [false, true] {
        if is_later {
            run(&repo, &["tag", "-d", "v1.1.0"]);
            commit(&repo, "ci: c (#5)");
        }
        repo.tag("v1.1.0");
        let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
        // The entry without a number belongs to the pull request that brought it.
        assert_eq!(
            body(&release.markdown(None)),
            "\n### Added\n\n- The first one. (#1)\n\n### Fixed\n\n- Topic. (#4)\n"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_run_that_fails_leaves_everything_as_it_was() {
    use std::os::unix::fs::PermissionsExt;

    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/topic.md", "- Fixed: Topic.\n");
    repo.commit("docs: entries (#2)");
    for (protected, mode, normal, what) in [
        ("changes", 0o555, 0o755, "can't delete "),
        (CHANGELOG, 0o444, 0o644, "can't write "),
    ] {
        let path = repo.path().join(protected);
        let set = |mode| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        set(mode);
        let result = write(repo.path(), "1.1.0", None, None);
        set(normal);
        if let Ok(written) = &result {
            // Nothing is protected from root.
            assert!(written.preview.is_some());
            run(&repo, &["restore", CHANGELOG, "changes"]);
            continue;
        }
        let error = result.unwrap_err().to_string();
        assert!(error.contains(what), "{error}");
        assert!(error.ends_with("Nothing changed"), "{error}");
        assert_eq!(run(&repo, &["status", "--porcelain"]), "", "{protected}");
    }
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    assert_eq!(written.deleted, ["changes/1.md", "changes/topic.md"]);
}

/// With `git commit --amend`, for example.
#[test]
fn a_merge_can_write_the_release() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.commit("docs: entry (#2)");
    let main = run(&repo, &["branch", "--show-current"]);
    run(&repo, &["switch", "-q", "-c", "topic"]);
    repo.write_file("changes/topic.md", "- Fixed: Topic.\n");
    repo.write_file("changes/1.md", "- Added: The first one.\n");
    repo.commit("docs: another entry");
    run(&repo, &["switch", "-q", main.trim()]);
    commit(&repo, "ci: b (#3)");
    let message = "docs: topic (#4)";
    run(&repo, &["merge", "-q", "--no-ff", "-m", message, "topic"]);
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    run(&repo, &["add", "-A"]);
    run(&repo, &["commit", "-q", "--amend", "--no-edit"]);
    assert_eq!(history::parents(repo.path(), "HEAD").unwrap().len(), 2);
    commit(&repo, "ci: c (#5)");
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(
        body(&written.section),
        "\n### Added\n\n- The first one. (#1)\n\n### Fixed\n\n- Topic. (#4)\n"
    );
    assert_eq!(body(&release.markdown(None)), body(&written.section));
}

#[test]
fn a_section_can_be_removed_and_come_back() {
    for is_written_again in [false, true] {
        let repo = repo();
        commit(&repo, "feat: a (#1)");
        repo.write_file("changes/1.md", "- Added: One.\n");
        repo.commit("docs: entry (#2)");
        let mut written = write(repo.path(), "1.1.0", None, None).unwrap();
        repo.commit("chore: release v1.1.0");
        let text = changelog(&repo);
        if is_written_again {
            run(&repo, &["revert", "--no-edit", "HEAD"]);
            repo.write_file("changes/1.md", "- Added: The first one.\n");
            repo.commit("docs: better entry (#3)");
            written = write(repo.path(), "1.1.0", None, None).unwrap();
            assert!(written.section.contains("The first one."));
        } else {
            repo.write_file(CHANGELOG, OLD);
            repo.commit("docs: remove the release");
            repo.write_file(CHANGELOG, &text);
        }
        repo.commit("docs: add the release again");
        commit(&repo, "ci: b (#4)");
        repo.tag("v1.1.0");
        let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
        let release = release.markdown(None);
        assert_eq!(
            body(&release),
            body(&written.section),
            "again: {is_written_again}"
        );
    }
}

#[test]
fn a_name_can_be_used_again_before_the_tag() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/1.md", "- Added: One.\n");
    repo.write_file("changes/topic.md", "- Fixed: Topic.\n");
    repo.commit("docs: entries (#2)");
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    repo.commit("chore: release v1.1.0 (#3)");
    repo.write_file("changes/1.md", "- Added: Too late.\n");
    repo.write_file("changes/topic.md", "- Fixed: Too late.\n");
    repo.commit("docs: more entries (#4)");
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(
        body(&written.section),
        "\n### Added\n\n- One. (#1)\n\n### Fixed\n\n- Topic. (#2)\n"
    );
    assert_eq!(body(&release.markdown(None)), body(&written.section));
}

/// The next release only knows who announced a removal from the files.
#[test]
fn an_announcement_belongs_to_who_added_the_file_first() {
    use super::super::{Change, Status, check};

    let can_be_removed = |repo: &TempRepo, number: u64| {
        let change = Change {
            number: Some(99),
            title: Some("feat: x".into()),
            description: format!("## Changelog\n\n- Removed #{number}: Gone.\n"),
            range: Some(("HEAD".into(), "HEAD".into())),
        };
        check(repo.path(), &change).unwrap().status == Status::Ok
    };
    let old = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.1.0\n";
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/topic.md", old);
    commit(&repo, "feat: b (#2)");
    write(repo.path(), "1.1.0", None, None).unwrap();
    repo.commit("chore: release v1.1.0 (#3)");
    // Another file of that name, which is also gone before the tag.
    for is_left in [true, false] {
        if is_left {
            repo.write_file("changes/topic.md", "- Fixed: Too late.\n");
            commit(&repo, "fix: c (#4)");
        } else {
            run(&repo, &["tag", "-d", "v1.1.0"]);
            std::fs::remove_file(repo.path().join("changes/topic.md")).unwrap();
            repo.commit("docs: no entry (#5)");
        }
        repo.tag("v1.1.0");
        let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
        let release = release.markdown(None);
        assert!(
            release.contains("Removal planned for 1.1.0. (#2)"),
            "{release}"
        );
        assert!(!release.contains("Too late"), "{release}");
        commit(&repo, "ci: later");
        let next = preview(repo.path(), None, None).unwrap();
        let due: Vec<u64> = next.removals_due.iter().map(|r| r.change).collect();
        assert_eq!(due, [2]);
        assert!(can_be_removed(&repo, 2));
        assert!(!can_be_removed(&repo, 4));
        run(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
    }
}

/// Git's usual history leaves out a branch whose files look as if nothing happened.
#[test]
fn a_release_branch_can_add_and_use_a_file() {
    let text = "- Deprecated: Old.\n  Upgrade: Use the new one.\n  Removal: 1.1.0\n";
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    run(&repo, &["checkout", "-q", "-b", "release"]);
    repo.write_file("changes/topic.md", text);
    commit(&repo, "feat: b (#2)");
    let written = write(repo.path(), "1.1.0", None, None).unwrap();
    repo.commit("chore: release v1.1.0");
    run(&repo, &["checkout", "-q", "-"]);
    repo.write_file("other.txt", "c");
    repo.commit("ci: c (#3)");
    let message = "chore: merge v1.1.0";
    run(&repo, &["merge", "-q", "--no-ff", "-m", message, "release"]);
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    let release = release.markdown(None);
    assert!(
        release.contains("Removal planned for 1.1.0. (#2)"),
        "{release}"
    );
    assert_eq!(body(&release), body(&written.section));
    commit(&repo, "ci: later");
    let next = preview(repo.path(), None, None).unwrap();
    let due: Vec<u64> = next.removals_due.iter().map(|r| r.change).collect();
    assert_eq!(due, [2]);
}

#[test]
fn a_file_belongs_to_the_branch_that_a_merge_took_it_from() {
    let repo = repo();
    commit(&repo, "feat: a (#1)");
    repo.write_file("changes/topic.md", "- Added: Topic.\n");
    commit(&repo, "feat: b (#2)");
    run(&repo, &["checkout", "-q", "-b", "side"]);
    std::fs::remove_file(repo.path().join("changes/topic.md")).unwrap();
    commit(&repo, "ci: c (#3)");
    repo.write_file("changes/topic.md", "- Added: Not taken.\n");
    repo.write_file("changes/other.md", "- Added: Other.\n");
    commit(&repo, "feat: d (#4)");
    run(&repo, &["checkout", "-q", "-"]);
    run(&repo, &["merge", "-q", "-s", "ours", "--no-commit", "side"]);
    // So the merge has the files of neither side.
    run(&repo, &["checkout", "-q", "side", "--", "changes/other.md"]);
    repo.commit("chore: merge side");
    let expected = "\n### Added\n\n- Other. (#4)\n- Topic. (#2)\n- A (#1)\n";
    let next = preview(repo.path(), None, None).unwrap();
    assert_eq!(body(&next.markdown(None)), expected);
    write(repo.path(), "1.1.0", None, None).unwrap();
    repo.commit("chore: release v1.1.0");
    repo.tag("v1.1.0");
    let release = preview(repo.path(), Some("v1.1.0"), None).unwrap();
    assert_eq!(body(&release.markdown(None)), expected);
}
